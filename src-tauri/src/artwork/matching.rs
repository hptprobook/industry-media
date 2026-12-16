//! Which downloaded media could belong to which order, from the answers of the AI model.

use std::collections::HashMap;

use sqlx::SqlitePool;

use super::service::{self, Ranked};
use super::store::{self, MediaItem, OrderRef};
use super::{ai, personalization, text_match};
use crate::core::AppResult;

/// Automatic upload takes a match only when the model is at least this sure of it.
pub const AUTO_CONFIDENCE: f32 = 0.9;

/// One artwork picture of an order.
#[derive(Clone)]
struct Picture {
    sha: String,
    words: Vec<String>,
}

pub struct OrderArtwork {
    pub order: OrderRef,
    pictures: Vec<Picture>,
}

impl OrderArtwork {
    /// Names of the cached artwork thumbnails.
    pub fn hashes(&self) -> impl Iterator<Item = &str> {
        self.pictures.iter().map(|p| p.sha.as_str())
    }

    /// Words of each artwork picture that has enough of them to be searched for.
    pub fn searched(&self) -> Vec<Vec<String>> {
        self.pictures
            .iter()
            .map(|p| p.words.clone())
            .filter(|words| text_match::searchable(words))
            .collect()
    }
}

pub struct Matching {
    /// In the order of `store::orders`.
    pub orders: Vec<OrderArtwork>,
    pub media: Vec<MediaItem>,
    /// `None` while the AI is off: only the user's own choices are listed.
    ai: Option<ai::Scores>,
}

impl Matching {
    pub async fn load(db: &SqlitePool) -> AppResult<Self> {
        let ai = ai::load(db).await?;
        let mut artwork: HashMap<String, Vec<Picture>> = HashMap::new();
        for reference in store::references(db).await? {
            let picture = Picture {
                words: text_match::words(
                    ai.as_ref()
                        .map_or("", |ai| ai.artwork_text(&reference.sha256)),
                ),
                sha: reference.sha256,
            };
            for order in &reference.orders {
                artwork
                    .entry(order.sub_barcode.clone())
                    .or_default()
                    .push(picture.clone());
            }
        }
        let orders = store::orders(db)
            .await?
            .into_iter()
            .map(|order| OrderArtwork {
                pictures: artwork.remove(&order.sub_barcode).unwrap_or_default(),
                order,
            })
            .collect();
        Ok(Self {
            orders,
            media: store::media_items(db).await?,
            ai,
        })
    }

    /// Whether a match is sure enough to be uploaded without the user looking at it: the model is
    /// confident and, when the artwork carries names or other lettering, it read the same on the
    /// product, give or take one letter of one name. A previously confirmed file has to pass too.
    pub fn identity_verified(&self, sub_barcode: &str, media_id: &str) -> bool {
        let Some(ai) = &self.ai else {
            return false;
        };
        let Some(order) = self
            .orders
            .iter()
            .find(|o| o.order.sub_barcode == sub_barcode)
        else {
            return false;
        };
        order.pictures.iter().any(|picture| {
            ai.verdict(&picture.sha, media_id)
                .is_some_and(|v| v.matched && v.confidence >= AUTO_CONFIDENCE)
                && ai.artwork_read(&picture.sha)
                && ai.media_read(media_id)
                && {
                    let art = ai.artwork_text(&picture.sha);
                    let product = ai.media_text(media_id);
                    // With the pictures this alike, one letter is taken as a reading slip.
                    same_lettering(art, product)
                        || personalization::one_letter_off(art, product).is_some()
                }
        })
    }

    /// A sure match whose lettering differs by one letter of one word, as (artwork, product).
    /// It is accepted, and the difference is still shown.
    pub fn near_miss(&self, sub_barcode: &str, media_id: &str) -> Option<(String, String)> {
        let ai = self.ai.as_ref()?;
        let order = self
            .orders
            .iter()
            .find(|o| o.order.sub_barcode == sub_barcode)?;
        order.pictures.iter().find_map(|picture| {
            let sure = ai
                .verdict(&picture.sha, media_id)
                .is_some_and(|v| v.matched && v.confidence >= AUTO_CONFIDENCE);
            if !sure || !ai.artwork_read(&picture.sha) || !ai.media_read(media_id) {
                return None;
            }
            personalization::one_letter_off(ai.artwork_text(&picture.sha), ai.media_text(media_id))
        })
    }

    /// A cached positive AI verdict cannot override lettering read on both sides, except a
    /// `near_miss`. Unknown readings remain reviewable; every artwork must
    /// contradict it before we discard a match.
    pub fn lettering_conflicts(&self, sub_barcode: &str, media_id: &str) -> bool {
        let Some(ai) = &self.ai else {
            return false;
        };
        let Some(order) = self
            .orders
            .iter()
            .find(|o| o.order.sub_barcode == sub_barcode)
        else {
            return false;
        };
        !order.pictures.is_empty()
            && self.near_miss(sub_barcode, media_id).is_none()
            && ai.media_read(media_id)
            && order.pictures.iter().all(|p| {
                ai.artwork_read(&p.sha)
                    && !same_lettering(ai.artwork_text(&p.sha), ai.media_text(media_id))
            })
    }

    /// The model's matches and the user's confirmations, most confident first. `similarity` holds
    /// the confidence the model reported.
    pub fn ranked(&self, order: &OrderArtwork) -> Vec<Ranked<'_>> {
        let mut ranked: Vec<Ranked<'_>> = self
            .media
            .iter()
            .filter(|m| service::offered(m, &order.order.sub_barcode))
            .filter_map(|media| {
                let id = &media.info.id;
                if media.info.confirmed_sub_barcode.is_none()
                    && self.lettering_conflicts(&order.order.sub_barcode, id)
                {
                    return None;
                }
                let best = self.ai.as_ref().and_then(|ai| {
                    order
                        .pictures
                        .iter()
                        .filter_map(|p| {
                            ai.verdict(&p.sha, id)
                                .filter(|v| v.matched)
                                .map(|v| (p, v.confidence))
                        })
                        .max_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(p, confidence)| {
                            let words =
                                ai::shared_words(ai.artwork_text(&p.sha), ai.media_text(id));
                            (confidence, words)
                        })
                });
                if best.is_none() && media.info.confirmed_sub_barcode.is_none() {
                    return None;
                }
                let (similarity, words) = match best {
                    Some((confidence, words)) => (Some(confidence), words),
                    None => (None, Vec::new()),
                };
                Some(Ranked {
                    rank: 0,
                    similarity,
                    words,
                    media,
                })
            })
            .collect();
        ranked.sort_by(|a, b| {
            let score = |r: &Ranked<'_>| r.similarity.unwrap_or(f32::MIN);
            score(b).total_cmp(&score(a))
        });
        for (index, item) in ranked.iter_mut().enumerate() {
            item.rank = (index + 1) as u32;
        }
        ranked
    }

    /// Why the AI model suggested this media for this order; `None` when it did not.
    pub fn ai_note(&self, order: &OrderArtwork, media_id: &str) -> Option<&str> {
        let ai = self.ai.as_ref()?;
        order
            .pictures
            .iter()
            .filter_map(|p| ai.verdict(&p.sha, media_id))
            .filter(|v| v.matched)
            .max_by(|a, b| a.confidence.total_cmp(&b.confidence))
            .map(|v| v.reason.as_str())
    }

    /// What one order card lists, each with whether the user still has to check it.
    pub(crate) fn display_candidates(&self, order: &OrderArtwork) -> Vec<(Ranked<'_>, bool)> {
        service::shown(self.ranked(order))
            .into_iter()
            .map(|r| {
                let needs_review = !order.pictures.is_empty()
                    && !self.identity_verified(&order.order.sub_barcode, &r.media.info.id);
                (r, needs_review)
            })
            .collect()
    }
}

/// Lettering must agree on both sides; a textless design cannot acquire a name on the product.
pub(super) fn same_lettering(artwork: &str, product: &str) -> bool {
    if !personalization::meaningful(&personalization::tokens(artwork)) {
        return !personalization::meaningful(&personalization::tokens(product));
    }
    personalization::verify(&[artwork.to_owned()], product).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_name_on_the_product_is_not_the_same_lettering() {
        let art = "Dan Feist Extra Mile Award 2026 Adam Cogdill";
        assert!(same_lettering(art, art));
        assert!(!same_lettering(
            art,
            "Dan Feist Extra Mile Award 2026 Jeff Haidex"
        ));
        assert!(!same_lettering(art, ""));
        assert!(!same_lettering("", "anything"));
        assert!(same_lettering("", ""));
    }

    #[test]
    fn same_theme_cannot_excuse_missing_or_added_lettering() {
        assert!(!same_lettering("12 3 6 9 sold", "SOLID JAMIE SERHANT."));
        assert!(!same_lettering("12 3 6 9 sold", "SOLD JAMIE SERHANT."));
        assert!(!same_lettering("JAMIE SERHANT SOLD", "SOLD"));
        assert!(same_lettering("GREG", "G GREG"));
        assert!(same_lettering("NATE", "N NATE"));
    }
}
