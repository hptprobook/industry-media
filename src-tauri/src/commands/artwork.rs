//! Phase 13 commands: sync, fetch one order by code, list the orders with the photos the AI matched to them, record the user's answer.
//! Pictures go to the webview as data URLs. Nothing here writes to Industry.

use std::path::PathBuf;

use base64::Engine;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::artwork::automation;
use crate::artwork::frames;
use crate::artwork::matching::Matching;
use crate::artwork::notes;
use crate::artwork::reset;
use crate::artwork::service;
use crate::artwork::store::{self, Counts, OrderRef};
use crate::artwork::sync;
use crate::artwork::waiting;
use crate::core::{AppError, AppResult, AppState};
use crate::industry::IndustryClient;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtworkOverview {
    pub ffmpeg_found: bool,
    pub syncing: bool,
    pub sync_error: Option<String>,
    pub counts: Counts,
    pub errors: Vec<(String, i64)>,
    pub automation: crate::artwork::automation::BatchStatus,
    /// Media held back until there is enough to ask the AI about.
    pub ai_waiting: Option<waiting::Waiting>,
}

#[tauri::command]
pub async fn artwork_overview(state: State<'_, AppState>) -> AppResult<ArtworkOverview> {
    let last: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT state, last_error FROM jobs WHERE type = 'artwork.sync'
         ORDER BY created_at DESC LIMIT 1",
    )
    .fetch_optional(&state.db)
    .await?;
    let syncing = last
        .as_ref()
        .is_some_and(|(s, _)| s == "pending" || s == "running");
    Ok(ArtworkOverview {
        ffmpeg_found: frames::find_tool("ffmpeg").is_some()
            && frames::find_tool("ffprobe").is_some(),
        syncing,
        sync_error: last.and_then(|(_, error)| error),
        counts: store::counts(&state.db).await?,
        errors: store::error_codes(&state.db).await?,
        automation: crate::artwork::automation::status(),
        ai_waiting: waiting::current(&state.db).await?,
    })
}

/// Asks the AI about the waiting media without waiting for more.
#[tauri::command]
pub async fn artwork_ask_ai_now(state: State<'_, AppState>) -> AppResult<()> {
    crate::artwork::describe::try_again();
    waiting::ask_now(&state.db).await?;
    sync::request_follow_up_sync(&state.db).await?;
    state.jobs.wake();
    Ok(())
}

/// Clears what is no longer used. Waits for a scan or upload in progress.
#[tauri::command]
pub async fn artwork_clean(state: State<'_, AppState>) -> AppResult<reset::Cleaned> {
    let _pipeline = automation::PIPELINE.lock().await;
    reset::clean(&state.db, &state.paths.artwork_cache_dir).await
}

/// Downloads, reads and compares every artwork again. Paid. Waits like `artwork_clean`.
#[tauri::command]
pub async fn artwork_rescan(state: State<'_, AppState>) -> AppResult<()> {
    crate::artwork::describe::try_again();
    let pipeline = automation::PIPELINE.lock().await;
    reset::forget_artworks(&state.db).await?;
    drop(pipeline);
    sync::request_follow_up_sync(&state.db).await?;
    waiting::ask_now(&state.db).await?;
    state.jobs.wake();
    Ok(())
}

/// Saves the user's note on an order or files and returns the path of the notes file.
#[tauri::command]
pub async fn artwork_note_add(
    state: State<'_, AppState>,
    sub_barcode: Option<String>,
    media_ids: Vec<String>,
    note: String,
) -> AppResult<String> {
    let note = note.trim();
    if note.is_empty() || note.len() > 4000 || media_ids.len() > 50 {
        return Err(AppError::Validation("ghi chú".into()));
    }
    let places = notes::Places {
        data: &state.paths.data_dir,
        cache: &state.paths.artwork_cache_dir,
        media: &state.paths.media_original_dir,
    };
    let file = notes::add(&state.db, places, sub_barcode.as_deref(), &media_ids, note).await?;
    Ok(file.display().to_string())
}

#[tauri::command]
pub async fn artwork_sync(state: State<'_, AppState>) -> AppResult<bool> {
    let queued = sync::request_sync(&state.db).await?;
    state.jobs.wake();
    Ok(queued)
}

/// Fetches one order by its Industry order id, whatever its status, and compares it.
/// Returns the number of items.
#[tauri::command]
pub async fn artwork_add_order(state: State<'_, AppState>, code: String) -> AppResult<usize> {
    let code = code.trim().to_string();
    let wanted = code.clone();
    let detail = super::industry::with_token(&state, |client, token| async move {
        client.get_order_detail(&token, &wanted).await
    })
    .await?;
    let items = sync::items_of_detail(&code, &detail);
    if items.is_empty() {
        return Err(AppError::Validation("Đơn này không có sản phẩm nào".into()));
    }
    store::pin_order(&state.db, &code, &items).await?;
    sync::request_follow_up_sync(&state.db).await?;
    state.jobs.wake();
    Ok(items.len())
}

#[tauri::command]
pub async fn artwork_remove_order(state: State<'_, AppState>, code: String) -> AppResult<()> {
    store::unpin_order(&state.db, &code).await
}

/// Far above what one order card can list.
const MAX_PICKS: usize = 100;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Photo {
    pub needs_review: bool,
    pub media_id: String,
    pub rank: u32,
    /// Confidence the AI reported, 0 to 1.
    pub similarity: Option<f32>,
    /// Words of the artwork read in this media.
    pub words: Vec<String>,
    pub picture: Option<String>,
    pub chat_title: String,
    pub message_date: String,
    pub media_type: String,
    pub mime_type: String,
    pub caption: String,
    pub confirmed: bool,
    /// The AI's reason, when it suggested this photo.
    pub ai_note: Option<String>,
    /// The word read differently by one letter: (on the artwork, on the product).
    pub near_miss: Option<(String, String)>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtworkOrderMatch {
    pub order: OrderRef,
    /// Small pictures for the list; the full one is read with `artwork_full` when opened.
    pub artwork: Vec<String>,
    /// The key of each picture in `artwork`, for `artwork_full`.
    pub artwork_keys: Vec<String>,
    /// Words the AI read in the artwork.
    pub words: Vec<String>,
    pub photos: Vec<Photo>,
    /// Media the user marked as wrong for this order.
    pub rejected: usize,
}

#[derive(Debug, Serialize)]
pub struct ArtworkOrderPage {
    pub items: Vec<ArtworkOrderMatch>,
    pub total: i64,
    /// Orders with at least one media to show. They come first, so later pages have none.
    pub suggested: i64,
}

/// The full-size artwork picture of a key from `ArtworkOrderMatch::artwork_keys`.
#[tauri::command]
pub async fn artwork_full(state: State<'_, AppState>, key: String) -> AppResult<Option<String>> {
    // The key names a file in the cache: only a SHA-256 in hex is accepted.
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::Validation("Mã artwork không hợp lệ".into()));
    }
    let cache = &state.paths.artwork_cache_dir;
    Ok(match data_url(sync::full_artwork_path(cache, &key)).await {
        Some(full) => Some(full),
        None => data_url(sync::thumb_path(cache, &key)).await,
    })
}

pub(super) async fn data_url(path: PathBuf) -> Option<String> {
    let jpeg = tokio::fs::read(path).await.ok()?;
    Some(format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(jpeg)
    ))
}

/// One page of waiting orders, each with its artwork and the closest downloaded media. Orders with
/// at least one such media come first.
#[tauri::command]
pub async fn artwork_orders(
    state: State<'_, AppState>,
    limit: u32,
    offset: u32,
) -> AppResult<ArtworkOrderPage> {
    let cache = &state.paths.artwork_cache_dir;
    let matching = Matching::load(&state.db).await?;
    let total = i64::try_from(matching.orders.len()).unwrap_or(i64::MAX);
    // Choosing a media must not move its order, so choices play no part in the sorting.
    let matches: Vec<_> = matching
        .orders
        .iter()
        .map(|order| (order, matching.display_candidates(order)))
        .collect();
    let suggested = i64::try_from(matches.iter().filter(|(_, ranked)| !ranked.is_empty()).count())
        .unwrap_or(i64::MAX);
    let page = service::matched_first(
        matches,
        |(_, ranked)| ranked.is_empty(),
        limit.clamp(1, 20) as usize,
        offset as usize,
    );
    let mut items = Vec::new();
    for (order, ranked) in page {
        let mut photos = Vec::new();
        for (found, needs_review) in ranked {
            let info = &found.media.info;
            photos.push(Photo {
                needs_review,
                media_id: info.id.clone(),
                rank: found.rank,
                similarity: found.similarity,
                words: found.words,
                picture: data_url(sync::media_thumb_path(cache, &info.id)).await,
                chat_title: info.chat_title.clone(),
                message_date: info.message_date.clone(),
                media_type: info.media_type.clone(),
                mime_type: info.mime_type.clone(),
                caption: info.caption.clone(),
                confirmed: info.confirmed_sub_barcode.is_some(),
                ai_note: matching.ai_note(order, &info.id).map(str::to_string),
                near_miss: matching.near_miss(&order.order.sub_barcode, &info.id),
            });
        }
        // The list shows the 480 px copy: a page of 2000 px pictures is megabytes to decode on
        // every refresh. The full picture is sent only when someone opens it.
        let mut thumbs = Vec::new();
        let mut keys = Vec::new();
        for sha in order.hashes() {
            let small = match data_url(sync::thumb_path(cache, sha)).await {
                Some(small) => Some(small),
                None => data_url(sync::full_artwork_path(cache, sha)).await,
            };
            if let Some(small) = small {
                thumbs.push(small);
                keys.push(sha.to_owned());
            }
        }
        let rejected = matching
            .media
            .iter()
            .filter(|m| m.rejected.contains(&order.order.sub_barcode))
            .count();
        items.push(ArtworkOrderMatch {
            rejected,
            words: order.searched().concat(),
            order: order.order.clone(),
            artwork: thumbs,
            artwork_keys: keys,
            photos,
        });
    }
    Ok(ArtworkOrderPage { items, total, suggested })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfirmInput {
    pub media_id: String,
    /// Absent: take the confirmation of this media back.
    pub sub_barcode: Option<String>,
    pub rank: Option<u32>,
    pub similarity: Option<f64>,
}

#[tauri::command]
pub async fn artwork_confirm(state: State<'_, AppState>, input: ConfirmInput) -> AppResult<()> {
    let invalid = || AppError::Validation("Xác nhận không hợp lệ".into());
    match (&input.sub_barcode, input.rank) {
        (None, None) => store::unconfirm(&state.db, &input.media_id).await,
        (Some(code), Some(rank)) if rank >= 1 => {
            if !store::order_exists(&state.db, code).await? {
                return Err(invalid());
            }
            if Matching::load(&state.db)
                .await?
                .lettering_conflicts(code, &input.media_id)
            {
                return Err(AppError::Validation(
                    "Chữ trên sản phẩm không khớp artwork; không thể chọn media này".into(),
                ));
            }
            store::confirm(
                &state.db,
                &input.media_id,
                code,
                rank,
                input.similarity.filter(|s| s.is_finite()),
            )
            .await
        }
        _ => Err(invalid()),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RejectInput {
    pub media_id: String,
    pub sub_barcode: String,
}

/// The user's "this is not the product of that order".
#[tauri::command]
pub async fn artwork_reject(state: State<'_, AppState>, input: RejectInput) -> AppResult<()> {
    if !store::order_exists(&state.db, &input.sub_barcode).await? {
        return Err(AppError::Validation("Đơn không còn trong danh sách".into()));
    }
    store::reject(&state.db, &input.media_id, &input.sub_barcode).await
}

/// "Cancel hết": every suggestion of the order the user has not chosen is wrong.
#[tauri::command]
pub async fn artwork_reject_all(
    state: State<'_, AppState>,
    sub_barcode: String,
    media_ids: Vec<String>,
) -> AppResult<()> {
    if media_ids.is_empty() || media_ids.len() > 500 {
        return Err(AppError::Validation("Không có gợi ý nào để bỏ".into()));
    }
    if !store::order_exists(&state.db, &sub_barcode).await? {
        return Err(AppError::Validation("Đơn không còn trong danh sách".into()));
    }
    store::reject_many(&state.db, &media_ids, &sub_barcode).await
}

#[tauri::command]
pub async fn artwork_restore_rejected(
    state: State<'_, AppState>,
    sub_barcode: String,
) -> AppResult<()> {
    store::restore_rejected(&state.db, &sub_barcode).await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Pick {
    pub media_id: String,
    pub rank: u32,
    pub similarity: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfirmAllInput {
    pub sub_barcode: String,
    pub picks: Vec<Pick>,
}

/// The user's "all of these are right" for one order.
#[tauri::command]
pub async fn artwork_confirm_all(
    state: State<'_, AppState>,
    input: ConfirmAllInput,
) -> AppResult<()> {
    let picks_valid = !input.picks.is_empty()
        && input.picks.len() <= MAX_PICKS
        && input.picks.iter().all(|p| p.rank >= 1);
    if !picks_valid || !store::order_exists(&state.db, &input.sub_barcode).await? {
        return Err(AppError::Validation("Xác nhận không hợp lệ".into()));
    }
    let matching = Matching::load(&state.db).await?;
    if input
        .picks
        .iter()
        .any(|p| matching.lettering_conflicts(&input.sub_barcode, &p.media_id))
    {
        return Err(AppError::Validation(
            "Có media không khớp chữ với artwork; chưa chọn media nào".into(),
        ));
    }
    let picks: Vec<_> = input
        .picks
        .iter()
        .map(|p| {
            let similarity = p.similarity.filter(|s| s.is_finite());
            (p.media_id.as_str(), p.rank, similarity)
        })
        .collect();
    store::confirm_all(&state.db, &input.sub_barcode, &picks).await
}
