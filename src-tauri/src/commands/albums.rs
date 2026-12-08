//! Phase 08 commands. Assignments are local; nothing is sent to Industry or Telegram.

use serde::Serialize;
use tauri::State;

use super::artwork::data_url;
use crate::albums::{self, Album};
use crate::artwork::matching::Matching;
use crate::artwork::sync;
use crate::core::{AppError, AppResult, AppState};

/// Telegram albums hold ten files at most.
const MAX_FILES: usize = 100;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderChoice {
    pub sub_barcode: String,
    pub pw_order_id: Option<String>,
    pub picture: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AlbumPage {
    pub items: Vec<Album>,
    pub total: usize,
    /// Every order a file can be given to.
    pub orders: Vec<OrderChoice>,
}

#[tauri::command]
pub async fn album_list(
    state: State<'_, AppState>,
    limit: u32,
    offset: u32,
) -> AppResult<AlbumPage> {
    let (items, total) = albums::list(&state.db, limit, offset).await?;
    let mut orders = Vec::new();
    for entry in Matching::load(&state.db).await?.orders {
        let picture = match entry.hashes().next() {
            Some(sha) => data_url(sync::thumb_path(&state.paths.artwork_cache_dir, sha)).await,
            None => None,
        };
        orders.push(OrderChoice {
            sub_barcode: entry.order.sub_barcode,
            pw_order_id: entry.order.pw_order_id,
            picture,
        });
    }
    Ok(AlbumPage {
        items,
        total,
        orders,
    })
}

fn checked(media_ids: &[String]) -> AppResult<()> {
    if media_ids.is_empty() || media_ids.len() > MAX_FILES {
        return Err(AppError::Validation("Chọn từ 1 đến 100 file".into()));
    }
    Ok(())
}

#[tauri::command]
pub async fn album_assign(
    state: State<'_, AppState>,
    sub_barcode: String,
    media_ids: Vec<String>,
) -> AppResult<()> {
    checked(&media_ids)?;
    albums::assign(&state.db, &sub_barcode, &media_ids).await
}

#[tauri::command]
pub async fn album_unassign(state: State<'_, AppState>, media_ids: Vec<String>) -> AppResult<()> {
    checked(&media_ids)?;
    albums::unassign(&state.db, &media_ids).await
}
