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
                    words,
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
    fn geometry_reranks_without_changing_cosine_or_overriding_text_and_confirmations() {
        let mut m = fixture(Vec::new());
        let ranked = m.ranked(&m.orders[0]);
        assert_eq!(ranked[0].media.info.id, "detail");
        assert_eq!(ranked[0].similarity, None);
        assert_eq!(ranked[0].detail_matches, Some(18));
        m.media[1].info.confirmed_sub_barcode = Some("another-order".into());
        assert_eq!(m.ranked(&m.orders[0]).len(), 0);
        let text = fixture(vec!["MASON".into()]);
        assert_eq!(text.ranked(&text.orders[0])[0].media.info.id, "look-alike");
    }

    #[test]
    fn media_marked_wrong_leaves_that_order_only_unless_chosen_again() {
        let mut m = fixture(vec!["MASON".into()]);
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
        assert_eq!(m.ranked(&m.orders[0])[0].media.info.id, "look-alike");
    }

    #[test]
    fn missing_cache_preserves_baseline() {
        let mut m = fixture(Vec::new());
        m.detail = detail_cache::Scores::default();
        assert!(m.ranked(&m.orders[0]).is_empty());
    }

    #[test]
    fn one_text_match_keeps_verified_photo_and_video_matches() {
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
        let ranked = m.ranked(&m.orders[0]);
        assert_eq!(
            ranked
                .iter()
                .map(|r| r.media.info.id.as_str())
                .collect::<Vec<_>>(),
            ["look-alike", "video", "detail"]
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
    detail: super::detail_cache::Scores,
    /// In the order of `store::orders`.
    pub orders: Vec<OrderArtwork>,
    pub media: Vec<MediaVectors>,
    texts: Vec<Haystack>,
}

impl Matching {
    pub async fn load(db: &SqlitePool) -> AppResult<Self> {
        let mut artwork: HashMap<String, Vec<Picture>> = HashMap::new();
        for reference in store::references(db).await? {
            let picture = Picture {
                words: text_match::words(&reference.text),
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

    /// Only OCR, geometrically verified XFeat matches and the user's confirmations are shown.
    pub fn ranked(&self, order: &OrderArtwork) -> Vec<Ranked<'_>> {
        let mut ranked = self.candidates(order);
        for item in &mut ranked {
            let evidence = order
                .hashes()
                .filter_map(|sha| {
                    self.detail
                        .pairs
                        .get(&super::detail_cache::key(sha, &item.media.info.id))
                })
                .filter(|e| e.verified())
                .map(|e| e.inliers)
                .max();
            item.detail_matches = evidence;
            item.similarity = None;
        }
        ranked.retain(|r| {
            !r.words.is_empty()
                || r.detail_matches.is_some()
                || r.media.info.confirmed_sub_barcode.is_some()
        });
        // Stable sorting preserves the OCR share order; geometry-only matches follow by inliers.
        ranked.sort_by_key(|r| {
            (
                r.words.is_empty(),
                std::cmp::Reverse(if r.words.is_empty() {
                    r.detail_matches.unwrap_or(0)
                } else {
                    0
                }),
            )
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
