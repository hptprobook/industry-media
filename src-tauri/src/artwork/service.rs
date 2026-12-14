//! XFeat summary descriptors shortlist candidates; OCR and geometric evidence decide what is shown.
use super::store::MediaVectors;
use super::text_match::Haystack;
use async_trait::async_trait;
use image::DynamicImage;
use std::path::Path;

pub const TOP_PHOTOS: usize = 8;

#[derive(Debug, thiserror::Error)]
pub enum FeatureError {
    #[error("XFeat: {0}")]
    Model(String),
}
impl FeatureError {
    pub fn code(&self) -> &'static str {
        "ARTWORK_MODEL_FAILED"
    }
}

#[async_trait]
pub trait Embedding: Send + Sync {
    async fn embed(&self, images: Vec<DynamicImage>) -> Result<Vec<Vec<f32>>, FeatureError>;
    async fn cache_and_embed(
        &self,
        images: Vec<DynamicImage>,
        _cache: &Path,
        _id: &str,
    ) -> Result<Vec<Vec<f32>>, FeatureError> {
        self.embed(images).await
    }
}

pub struct LocalFeatures;
impl LocalFeatures {
    pub fn new() -> Self {
        Self
    }
}
#[async_trait]
impl Embedding for LocalFeatures {
    async fn embed(&self, images: Vec<DynamicImage>) -> Result<Vec<Vec<f32>>, FeatureError> {
        let views = super::detail_cache::extract_images(images)
            .await
            .map_err(FeatureError::Model)?;
        Ok(views.iter().map(|f| f.summary()).collect())
    }
    async fn cache_and_embed(
        &self,
        images: Vec<DynamicImage>,
        cache: &Path,
        id: &str,
    ) -> Result<Vec<Vec<f32>>, FeatureError> {
        let views = super::detail_cache::cache_images(cache, id, images)
            .await
            .map_err(FeatureError::Model)?;
        Ok(views.iter().map(|f| f.summary()).collect())
    }
}

fn similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return f32::NEG_INFINITY;
    }
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Lettering here has already passed the independent exact identity gate in Matching::ranked.
/// Verified identity wins over geometry-only candidates; within that class use geometric points.
/// Text length never breaks an equal geometric score between competing orders.
pub fn evidence_strength(detail_matches: Option<usize>, words: &[String]) -> (usize, usize, usize) {
    let points = detail_matches.unwrap_or(0);
    let text = if points == 0 {
        words.iter().map(|w| w.chars().count()).sum()
    } else {
        0
    };
    (usize::from(!words.is_empty()), points, text)
}

pub struct Ranked<'a> {
    pub detail_matches: Option<usize>,
    pub rank: u32,
    pub similarity: Option<f32>,
    /// Artwork words seen in this media; empty when ranked by appearance.
    pub words: Vec<String>,
    pub media: &'a MediaVectors,
}

/// The user's own choice wins over an older "wrong" answer for the same order.
pub(super) fn offered(media: &MediaVectors, sub_barcode: &str) -> bool {
    match media.info.confirmed_sub_barcode.as_deref() {
        Some(code) => code == sub_barcode,
        None => !media.rejected.iter().any(|code| code == sub_barcode),
    }
}

/// Best frame against best artwork picture; `None` while either has no vector.
fn closest(artwork: &[&[f32]], media: &MediaVectors) -> Option<f32> {
    media
        .frames
        .iter()
        .flat_map(|f| artwork.iter().map(move |a| similarity(f, a)))
        .reduce(f32::max)
}

/// One page of orders, those with a media to look at before those without; each group keeps the
/// order it came in.
pub fn matched_first<T>(
    mut orders: Vec<T>,
    unmatched: impl Fn(&T) -> bool,
    limit: usize,
    offset: usize,
) -> Vec<T> {
    orders.sort_by_key(|o| unmatched(o));
    orders.into_iter().skip(offset).take(limit).collect()
}

/// The media closest to any artwork picture of one order, highest first.
/// Media the user gave to another order are left out; media given to this one are always kept.
pub fn rank_media<'a>(
    artwork: &[&[f32]],
    media: &'a [MediaVectors],
    sub_barcode: &str,
) -> Vec<Ranked<'a>> {
    let mut scored: Vec<(f32, &MediaVectors)> = media
        .iter()
        .filter(|m| offered(m, sub_barcode))
        .filter_map(|m| {
            closest(artwork, m)
                .or_else(|| m.info.confirmed_sub_barcode.is_some().then_some(0.0))
                .map(|s| (s, m))
        })
        .filter(|(s, _)| s.is_finite())
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    number(scored.into_iter().map(|(s, m)| (Some(s), Vec::new(), m)))
}

/// Text matches first, followed by appearance candidates for independent geometric verification.
/// One readable photo must not hide other photos or video frames with unreadable lettering.
/// `artwork_words` holds one list per picture; `texts` is parallel to `media`.
pub fn rank_by_text<'a>(
    artwork_words: &[Vec<String>],
    artwork: &[&[f32]],
    media: &'a [MediaVectors],
    texts: &[Haystack],
    sub_barcode: &str,
) -> Vec<Ranked<'a>> {
    let mut found: Vec<(f32, Option<f32>, Vec<String>, &MediaVectors)> = media
        .iter()
        .zip(texts)
        .filter(|(m, _)| offered(m, sub_barcode))
        .filter_map(|(m, text)| {
            let best = artwork_words
                .iter()
                .filter_map(|words| text.find(words))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            let (words, share) = best.unwrap_or_default();
            let appearance = closest(artwork, m).filter(|s| s.is_finite());
            if words.is_empty() && appearance.is_none() && m.info.confirmed_sub_barcode.is_none() {
                return None;
            }
            Some((share, appearance, words, m))
        })
        .collect();
    found.sort_by(|a, b| {
        let appearance = |s: Option<f32>| s.unwrap_or(f32::MIN);
        b.0.total_cmp(&a.0)
            .then(appearance(b.1).total_cmp(&appearance(a.1)))
    });
    number(found.into_iter().map(|(_, s, words, m)| (s, words, m)))
}

/// What one order card lists: the first ones plus any the user confirmed.
pub fn shown(mut ranked: Vec<Ranked<'_>>) -> Vec<Ranked<'_>> {
    ranked
        .retain(|r| r.rank as usize <= TOP_PHOTOS || r.media.info.confirmed_sub_barcode.is_some());
    ranked
}

/// Numbers the ordered candidates.
fn number<'a>(
    ordered: impl Iterator<Item = (Option<f32>, Vec<String>, &'a MediaVectors)>,
) -> Vec<Ranked<'a>> {
    ordered
        .enumerate()
        .map(|(i, (similarity, words, media))| Ranked {
            detail_matches: None,
            rank: u32::try_from(i + 1).unwrap_or(u32::MAX),
            similarity,
            words,
            media,
        })
        .collect()
}
