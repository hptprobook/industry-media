//! Which downloaded media could belong to which order, from what is already stored.

use std::collections::HashMap;

use sqlx::SqlitePool;

use super::service::{self, Ranked};
use super::store::{self, MediaVectors, OrderRef};
use super::text_match::{self, Haystack};
use crate::core::AppResult;

/// One artwork picture of an order.
#[derive(Clone)]
struct Picture {
    sha: String,
    vectors: Vec<Vec<f32>>,
    words: Vec<String>,
    variants: Option<Vec<String>>,
    raw_text: String,
}

impl Picture {
    fn identity_words(&self, media: &str) -> Option<Vec<String>> {
        let variants = self
            .variants
            .clone()
            .unwrap_or_else(|| vec![self.raw_text.clone()]);
        let needs_text =
            super::personalization::meaningful(&super::personalization::tokens(&self.raw_text))
                || variants.iter().any(|v| {
                    super::personalization::meaningful(&super::personalization::tokens(v))
                });
        if needs_text {
            // For one design the original full-resolution reading is authoritative. A later crop
            // may lose a letter (OPEN -> PEN), and must not overwrite that complete identity.
            if variants.len() <= 1
                && super::personalization::meaningful(&super::personalization::tokens(
                    &self.raw_text,
                ))
            {
                super::personalization::verify(&[self.raw_text.clone()], media)
            } else {
                super::personalization::verify(&variants, media)
            }
        } else {
            Some(Vec::new())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::store::MediaInfo;
    use super::super::{detail_cache, local_features::Evidence};
    use super::*;

    fn fixture(words: Vec<String>) -> Matching {
        let media = |id: &str, score: f32, text: &str| MediaVectors {
            info: MediaInfo {
                id: id.into(),
                chat_title: String::new(),
                message_date: String::new(),
                media_type: "photo".into(),
                mime_type: "image/jpeg".into(),
                caption: String::new(),
                confirmed_sub_barcode: None,
            },
            frames: vec![vec![score, (1.0 - score * score).sqrt()]],
            text: text.into(),
            rejected: Vec::new(),
        };
        Matching {
            ai: None,
            rechecks: Default::default(),
            orders: vec![OrderArtwork {
                order: OrderRef {
                    sub_barcode: "order".into(),
                    pw_order_id: None,
                    order_name: None,
                    product_type: None,
                    sku: None,
                    pinned: false,
                },
                pictures: vec![Picture {
                    sha: "sha".into(),
                    vectors: vec![vec![1.0, 0.0]],
                    raw_text: words.join(" "),
                    words,
                    variants: None,
                }],
            }],
            media: vec![media("look-alike", 0.95, "MASON"), media("detail", 0.8, "")],
            texts: vec![Haystack::new("MASON"), Haystack::new("")],
            detail: detail_cache::Scores {
                pairs: HashMap::from([(
                    detail_cache::key("sha", "detail"),
                    Evidence {
                        matches: 20,
                        inliers: 18,
                        coverage: 0.5,
                    },
                )]),
            },
        }
    }

    #[test]
    fn single_panel_crop_cannot_replace_open_with_pen_or_cooper_with_coopers() {
        let mut m = fixture(vec![
            "We".into(),
            "are".into(),
            "OPEN".into(),
            "WELCOME".into(),
        ]);
        m.orders[0].pictures[0].variants = Some(vec!["We are PEN WELCOME".into()]);
        m.media[0].text = "We are O PEN WELCOME".into();
        assert!(m.identity_verified("order", "look-alike"));
        m.media[0].text = "We are PEN WELCOME".into();
        assert!(!m.identity_verified("order", "look-alike"));
        m.orders[0].pictures[0].raw_text = "Cooper".into();
        m.orders[0].pictures[0].variants = Some(vec!["Coopers".into()]);
        m.media[0].text = "Coopers".into();
        assert!(!m.identity_verified("order", "look-alike"));
    }

    #[test]
    fn cooper_recheck_restores_strong_pair_but_does_not_waive_changed_name_or_geometry() {
        let mut m = fixture(vec!["Cooper".into()]);
        m.media[0].text = "loopes".into();
        m.media[1].text = String::new();
        m.orders[0].pictures[0].variants = Some(vec!["Coopers".into()]);
        m.detail.pairs.insert(
            detail_cache::key("sha", "look-alike"),
            Evidence {
                matches: 108,
                inliers: 103,
                coverage: 0.234,
            },
        );
        assert!(m.ranked(&m.orders[0]).is_empty());
        let display = m.display_candidates(&m.orders[0]);
        assert_eq!(display.len(), 2);
        assert!(display.iter().all(|(_, review)| *review));
        assert!(m.ranked(&m.orders[0]).is_empty());
        let review = m.lettering_review(&m.orders[0]);
        assert_eq!(review.len(), 2);
        assert_eq!(review[0].media.info.id, "look-alike");
        assert!(!m.identity_verified("order", "look-alike"));
        let picture = &m.orders[0].pictures[0];
        m.rechecks = super::super::identity_recheck::Rechecks::fixture(
            "sha",
            "look-alike",
            super::super::identity_recheck::digest(
                &picture.raw_text,
                picture.variants.as_deref(),
                &m.media[0].text,
            ),
            vec!["cooper".into()],
        );
        assert_eq!(m.ranked(&m.orders[0])[0].detail_matches, Some(103));
        assert!(m.identity_verified("order", "look-alike"));
        assert!(!m.identity_verified("order", "detail"));
        m.media[0].text = "Carter".into();
        assert!(m.ranked(&m.orders[0]).is_empty());
        assert!(!m.identity_verified("order", "look-alike"));
        m.media[0].text = "loopes".into();
        m.detail
            .pairs
            .get_mut(&detail_cache::key("sha", "look-alike"))
            .unwrap()
            .inliers = 17;
        assert!(m.ranked(&m.orders[0]).is_empty());
        assert!(!m.identity_verified("order", "look-alike"));
    }

    #[test]
    fn geometry_points_take_priority_while_text_and_manual_ownership_remain_available() {
        let mut m = fixture(Vec::new());
        let ranked = m.ranked(&m.orders[0]);
        assert_eq!(ranked[0].media.info.id, "detail");
        assert_eq!(ranked[0].similarity, None);
        assert_eq!(ranked[0].detail_matches, Some(18));
        m.media[1].info.confirmed_sub_barcode = Some("another-order".into());
        assert_eq!(m.ranked(&m.orders[0]).len(), 0);
        let text = fixture(vec!["MASON".into()]);
        assert_eq!(text.ranked(&text.orders[0])[0].media.info.id, "look-alike");
        assert_eq!(text.ranked(&text.orders[0]).len(), 1);
    }

    #[test]
    fn media_marked_wrong_leaves_that_order_only_unless_chosen_again() {
        let mut m = fixture(vec!["MASON".into()]);
        m.media[1].text = "MASON".into();
        m.media[0].rejected = vec!["another-order".into()];
        assert_eq!(m.ranked(&m.orders[0]).len(), 2);
        m.media[0].rejected = vec!["order".into()];
        // Nothing else carries the words, so the look-alike check takes over.
        let ids: Vec<_> = m
            .ranked(&m.orders[0])
            .iter()
            .map(|r| r.media.info.id.clone())
            .collect();
        assert_eq!(ids, ["detail"]);
        m.media[0].info.confirmed_sub_barcode = Some("order".into());
        assert!(m
            .ranked(&m.orders[0])
            .iter()
            .any(|r| r.media.info.id == "look-alike"));
    }

    #[test]
    fn wrong_personalization_cannot_use_high_geometry_or_manual_ownership_for_auto_upload() {
        let mut m = fixture(vec![
            "Dan".into(),
            "Feist".into(),
            "Adam".into(),
            "Cogdill".into(),
            "MAB".into(),
            "Jeff".into(),
            "Haidex".into(),
        ]);
        m.orders[0].pictures[0].variants = Some(vec![
            "Dan Feist Extra Mile Award 2026 Adam Cogdill".into(),
            "MAB Associate of the Year 2026 Jeff Haidex".into(),
        ]);
        m.media[0].text = "Dan Feist Extra Mile Award 2026 Jeff Haidex".into();
        m.media[1].text = "MAB Associate of the Year 2026 Jeff Haidex".into();
        m.texts = m
            .media
            .iter()
            .map(|media| Haystack::new(&media.text))
            .collect();
        m.detail.pairs.insert(
            detail_cache::key("sha", "look-alike"),
            Evidence {
                matches: 110,
                inliers: 100,
                coverage: 0.5,
            },
        );
        let ranked = m.ranked(&m.orders[0]);
        assert_eq!(
            ranked.len(),
            1,
            "a cap is not a reason to fill with a wrong recipient"
        );
        assert_eq!(ranked[0].media.info.id, "detail");
        assert!(!m.identity_verified("order", "look-alike"));
        assert!(m.identity_verified("order", "detail"));
        m.media[0].info.confirmed_sub_barcode = Some("order".into());
        assert_eq!(
            m.ranked(&m.orders[0]).len(),
            2,
            "manual ownership remains visible for review"
        );
        assert!(
            !m.identity_verified("order", "look-alike"),
            "manual ownership cannot bypass automatic name verification"
        );
    }

    #[test]
    fn a_generic_family_word_cannot_confirm_an_unrelated_shape() {
        let mut m = fixture(vec!["family".into()]);
        m.media[0].text = "family".into();
        m.media[1].text = "PEYTON FAMILY".into();
        m.detail = detail_cache::Scores::default();
        assert!(m.ranked(&m.orders[0]).is_empty());
        assert!(!m.identity_verified("order", "look-alike"));
        m.orders[0].pictures[0].raw_text = "P\nH\nA\nM\n-family-".into();
        assert!(m.ranked(&m.orders[0]).is_empty());
        m.media[0].text = "PHAM FAMILY".into();
        assert_eq!(m.ranked(&m.orders[0])[0].media.info.id, "look-alike");
    }

    #[test]
    fn elite_bodies_cannot_match_strength_power_video_with_39_inliers() {
        let mut m = fixture(vec!["ELITE".into(), "BODIES".into()]);
        m.media[1].text = "STRENGTH\nPIWER\nSTRENGTH\nPOWER\nWER\nMAAUTA".into();
        m.detail.pairs.insert(
            detail_cache::key("sha", "detail"),
            Evidence {
                matches: 50,
                inliers: 39,
                coverage: 0.5,
            },
        );
        assert!(m.ranked(&m.orders[0]).is_empty());
        assert!(!m.identity_verified("order", "detail"));
        m.media[1].text = "ELITE BODIES".into();
        assert_eq!(m.ranked(&m.orders[0])[0].media.info.id, "detail");
    }

    #[test]
    fn missing_cache_preserves_baseline() {
        let mut m = fixture(Vec::new());
        m.detail = detail_cache::Scores::default();
        assert!(m.ranked(&m.orders[0]).is_empty());
    }

    #[test]
    fn personalized_media_needs_text_even_when_geometry_is_verified() {
        let mut m = fixture(vec!["MASON".into()]);
        let mut video_info = m.media[1].info.clone();
        video_info.id = "video".into();
        video_info.media_type = "video".into();
        video_info.mime_type = "video/mp4".into();
        m.media.push(MediaVectors {
            info: video_info,
            frames: m.media[1].frames.clone(),
            text: String::new(),
            rejected: Vec::new(),
        });
        m.texts.push(Haystack::new(""));
        m.detail.pairs.insert(
            detail_cache::key("sha", "video"),
            Evidence {
                matches: 24,
                inliers: 22,
                coverage: 0.5,
            },
        );
        let mut unverified_info = m.media[1].info.clone();
        unverified_info.id = "unverified".into();
        m.media.push(MediaVectors {
            info: unverified_info,
            frames: m.media[1].frames.clone(),
            text: String::new(),
            rejected: Vec::new(),
        });
        m.texts.push(Haystack::new(""));
        assert_eq!(
            m.ranked(&m.orders[0])
                .iter()
                .map(|r| r.media.info.id.as_str())
                .collect::<Vec<_>>(),
            ["look-alike"]
        );
        assert!(!m.identity_verified("order", "video"));
        m.media[1].text = "MASON".into();
        m.media[2].text = "MASON".into();
        let ranked = m.ranked(&m.orders[0]);
        assert_eq!(
            ranked
                .iter()
                .map(|r| r.media.info.id.as_str())
                .collect::<Vec<_>>(),
            ["video", "detail", "look-alike"]
        );
        assert_eq!(ranked.iter().map(|r| r.rank).collect::<Vec<_>>(), [1, 2, 3]);
        assert!(ranked
            .iter()
            .all(|r| r.media.info.confirmed_sub_barcode.is_none()));

        // Existing ownership and per-order rejection rules still apply to geometry matches.
        m.media[1].rejected.push("order".into());
        m.media[2].info.confirmed_sub_barcode = Some("another-order".into());
        assert_eq!(m.ranked(&m.orders[0]).len(), 1);
        m.media[3].info.confirmed_sub_barcode = Some("order".into());
        assert_eq!(m.ranked(&m.orders[0]).len(), 2);
    }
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
    rechecks: super::identity_recheck::Rechecks,
    detail: super::detail_cache::Scores,
    /// In the order of `store::orders`.
    pub orders: Vec<OrderArtwork>,
    pub media: Vec<MediaVectors>,
    texts: Vec<Haystack>,
    /// Set while a local AI model is active; its answers replace the built-in matches.
    ai: Option<super::ai::Scores>,
}

impl Matching {
    pub async fn load(db: &SqlitePool) -> AppResult<Self> {
        let mut artwork: HashMap<String, Vec<Picture>> = HashMap::new();
        let variant_rows: Vec<(String, String)> =
            sqlx::query_as("SELECT sha256,variants FROM artwork_text_variants")
                .fetch_all(db)
                .await?;
        let variants: HashMap<String, Vec<String>> = variant_rows
            .into_iter()
            .filter_map(|(sha, json)| serde_json::from_str(&json).ok().map(|v| (sha, v)))
            .collect();
        for reference in store::references(db).await? {
            let picture = Picture {
                words: text_match::words(&reference.text),
                raw_text: reference.text.clone(),
                variants: variants.get(&reference.sha256).cloned(),
                sha: reference.sha256,
                vectors: reference.vectors,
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
        let media = store::media_vectors(db).await?;
        let texts = media.iter().map(|m| Haystack::new(&m.text)).collect();
        Ok(Self {
            ai: super::ai::load(db).await?,
            rechecks: super::identity_recheck::load(db).await?,
            detail: super::detail_cache::load(db).await?,
            orders,
            media,
            texts,
        })
    }

    /// Cheap XFeat summary shortlist. Its score is internal, not a match confidence.
    pub fn candidates(&self, order: &OrderArtwork) -> Vec<Ranked<'_>> {
        let vectors: Vec<&[f32]> = order
            .pictures
            .iter()
            .flat_map(|p| p.vectors.iter().map(Vec::as_slice))
            .collect();
        let searched = order.searched();
        if searched.is_empty() {
            service::rank_media(&vectors, &self.media, &order.order.sub_barcode)
        } else {
            service::rank_by_text(
                &searched,
                &vectors,
                &self.media,
                &self.texts,
                &order.order.sub_barcode,
            )
        }
    }

    fn identity_words(&self, picture: &Picture, media: &MediaVectors) -> Option<Vec<String>> {
        picture.identity_words(&media.text).or_else(|| {
            let evidence = *self
                .detail
                .pairs
                .get(&super::detail_cache::key(&picture.sha, &media.info.id))?;
            self.rechecks.get(
                &picture.sha,
                &media.info.id,
                &super::identity_recheck::digest(
                    &picture.raw_text,
                    picture.variants.as_deref(),
                    &media.text,
                ),
                evidence,
            )
        })
    }

    /// Names/lettering must be verified independently, including for a previously confirmed file
    /// before automatic upload. Keeping manual ownership does not waive this upload requirement.
    pub fn identity_verified(&self, sub_barcode: &str, media_id: &str) -> bool {
        // A model can misread a name, so its suggestions always wait for the user.
        if self.ai.is_some() {
            return false;
        }
        let Some(order) = self
            .orders
            .iter()
            .find(|o| o.order.sub_barcode == sub_barcode)
        else {
            return false;
        };
        let Some(media) = self.media.iter().find(|m| m.info.id == media_id) else {
            return false;
        };
        order.pictures.iter().any(|picture| {
            self.identity_words(picture, media).is_some_and(|words| {
                words.is_empty()
                    || super::personalization::distinctive(&words)
                    || self
                        .detail
                        .pairs
                        .get(&super::detail_cache::key(&picture.sha, media_id))
                        .is_some_and(|e| e.verified())
            })
        })
    }

    /// Album-only review candidates. These must never feed automatic ownership or upload.
    pub(crate) fn lettering_review(&self, order: &OrderArtwork) -> Vec<Ranked<'_>> {
        if self.ai.is_some() {
            return Vec::new();
        }
        let mut found = self.candidates(order);
        found.retain_mut(|item| {
            if self.identity_verified(&order.order.sub_barcode, &item.media.info.id) {
                return false;
            }
            let best = order
                .pictures
                .iter()
                .filter(|p| self.identity_words(p, item.media).is_none())
                .filter_map(|p| {
                    self.detail
                        .pairs
                        .get(&super::detail_cache::key(&p.sha, &item.media.info.id))
                })
                .filter(|e| e.verified())
                .map(|e| e.inliers)
                .max();
            item.detail_matches = best;
            item.words.clear();
            item.similarity = None;
            best.is_some() && item.media.info.confirmed_sub_barcode.is_none()
        });
        found.sort_by_key(|r| std::cmp::Reverse(r.detail_matches));
        found
    }

    /// UI-only merge. Automatic matching continues to consume ranked() exclusively.
    pub(crate) fn display_candidates(&self, order: &OrderArtwork) -> Vec<(Ranked<'_>, bool)> {
        let mut shown: Vec<_> = service::shown(self.ranked(order))
            .into_iter()
            .map(|r| {
                let review = !order.pictures.is_empty()
                    && !self.identity_verified(&order.order.sub_barcode, &r.media.info.id);
                (r, review)
            })
            .collect();
        let existing: std::collections::HashSet<_> =
            shown.iter().map(|(r, _)| r.media.info.id.clone()).collect();
        shown.extend(
            service::shown(self.lettering_review(order))
                .into_iter()
                .filter(|r| !existing.contains(&r.media.info.id))
                .map(|r| (r, true)),
        );
        for (i, (r, _)) in shown.iter_mut().enumerate() {
            r.rank = (i + 1) as u32;
        }
        shown
    }

    /// Only OCR, geometrically verified XFeat matches and the user's confirmations are shown.
    pub fn ranked(&self, order: &OrderArtwork) -> Vec<Ranked<'_>> {
        if let Some(ai) = &self.ai {
            return self.ai_ranked(order, ai);
        }
        let mut ranked = self.candidates(order);
        for item in &mut ranked {
            let mut best = None;
            let mut matched_words = Vec::new();
            for picture in &order.pictures {
                let Some(words) = self.identity_words(picture, item.media) else {
                    continue;
                };
                if super::personalization::distinctive(&words)
                    && words.iter().map(String::len).sum::<usize>()
                        > matched_words.iter().map(String::len).sum()
                {
                    matched_words = words;
                }
                if let Some(e) = self
                    .detail
                    .pairs
                    .get(&super::detail_cache::key(&picture.sha, &item.media.info.id))
                    .filter(|e| e.verified())
                {
                    best = Some(best.unwrap_or(0).max(e.inliers));
                }
            }
            item.detail_matches = best;
            item.words = matched_words;
            item.similarity = None;
        }
        ranked.retain(|r| {
            !r.words.is_empty()
                || r.detail_matches.is_some()
                || r.media.info.confirmed_sub_barcode.is_some()
        });
        // The same score drives per-order display, cross-order ownership and album suggestions.
        ranked.sort_by_key(|r| {
            std::cmp::Reverse(service::evidence_strength(r.detail_matches, &r.words))
        });
        for (index, item) in ranked.iter_mut().enumerate() {
            item.rank = (index + 1) as u32;
        }
        ranked
    }

    /// Why the local AI model suggested this media for this order; `None` when it did not.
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

    /// The model's matches and the user's confirmations, most confident first. `similarity` holds
    /// the confidence the model reported.
    fn ai_ranked(&self, order: &OrderArtwork, ai: &super::ai::Scores) -> Vec<Ranked<'_>> {
        let mut ranked: Vec<Ranked<'_>> = self
            .media
            .iter()
            .filter(|m| service::offered(m, &order.order.sub_barcode))
            .filter_map(|media| {
                let id = &media.info.id;
                let best = order
                    .pictures
                    .iter()
                    .filter_map(|p| {
                        ai.verdict(&p.sha, id)
                            .filter(|v| v.matched)
                            .map(|v| (p, v.confidence))
                    })
                    .max_by(|a, b| a.1.total_cmp(&b.1));
                if best.is_none() && media.info.confirmed_sub_barcode.is_none() {
                    return None;
                }
                Some(Ranked {
                    detail_matches: None,
                    rank: 0,
                    similarity: best.map(|(_, confidence)| confidence),
                    words: best.map_or_else(Vec::new, |(picture, _)| {
                        super::ai::shared_words(&picture.raw_text, ai.media_text(id))
                    }),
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

    pub async fn load_with_details(db: &SqlitePool, _cache: &std::path::Path) -> AppResult<Self> {
        Self::load(db).await
    }
}
