//! What one order card lists.
use super::store::MediaItem;

pub const TOP_PHOTOS: usize = 8;

pub struct Ranked<'a> {
    pub rank: u32,
    /// Confidence the model reported; `None` for a media only the user tied to the order.
    pub similarity: Option<f32>,
    /// Artwork words the model also read in this media.
    pub words: Vec<String>,
    pub media: &'a MediaItem,
}

/// The user's own choice wins over an older "wrong" answer for the same order.
pub(super) fn offered(media: &MediaItem, sub_barcode: &str) -> bool {
    match media.info.confirmed_sub_barcode.as_deref() {
        Some(code) => code == sub_barcode,
        None => !media.rejected.iter().any(|code| code == sub_barcode),
    }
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

/// The first ones plus any the user confirmed.
pub fn shown(mut ranked: Vec<Ranked<'_>>) -> Vec<Ranked<'_>> {
    ranked
        .retain(|r| r.rank as usize <= TOP_PHOTOS || r.media.info.confirmed_sub_barcode.is_some());
    ranked
}
