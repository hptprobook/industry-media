//! The library of downloaded photos and videos.

use base64::Engine;
use serde::Deserialize;
use tauri::State;
use tokio::sync::Semaphore;

use crate::artwork::sync;
use crate::audit::{self, Actor};
use crate::core::{AppError, AppResult, AppState};
use crate::storage::safe_join;
use crate::telegram::library::{self, Deleted, Dirs, LibraryPage};

const KINDS: [&str; 3] = ["all", "image", "video"];
const MAX_DELETE: usize = 5_000;
/// The whole file is held in memory while it plays.
const MAX_PLAYABLE_BYTES: u64 = 200 * 1024 * 1024;
/// A photo larger than this is shown through its preview instead.
const MAX_PHOTO_BYTES: u64 = 20 * 1024 * 1024;
/// A video preview runs FFmpeg, so only a few are made at once.
static PREVIEWS: Semaphore = Semaphore::const_new(2);

fn checked(kind: &str) -> AppResult<&str> {
    KINDS
        .contains(&kind)
        .then_some(kind)
        .ok_or_else(|| AppError::Validation("loại không hợp lệ".into()))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListLibraryInput {
    pub kind: String,
    pub limit: u32,
    pub offset: u32,
}

#[tauri::command]
pub async fn library_list(
    state: State<'_, AppState>,
    query: ListLibraryInput,
) -> AppResult<LibraryPage> {
    library::list(&state.db, checked(&query.kind)?, query.limit, query.offset).await
}

#[tauri::command]
pub async fn library_ids(state: State<'_, AppState>, kind: String) -> AppResult<Vec<String>> {
    library::ids(&state.db, checked(&kind)?).await
}

fn data_url(mime: &str, bytes: &[u8]) -> String {
    format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

/// The photo as downloaded, or a JPEG of a video's first frame. `None` when it cannot be made.
#[tauri::command]
pub async fn library_thumbnail(
    state: State<'_, AppState>,
    media_id: String,
) -> AppResult<Option<String>> {
    let Some((relative, mime)) = library::file_of(&state.db, &media_id).await? else {
        return Ok(None);
    };
    if ["image/jpeg", "image/png", "image/webp"].contains(&mime.as_str()) {
        let path = safe_join(&state.paths.media_original_dir, &relative)?;
        let small_enough = tokio::fs::metadata(&path)
            .await
            .is_ok_and(|m| m.len() <= MAX_PHOTO_BYTES);
        if small_enough {
            return Ok(Some(data_url(&mime, &tokio::fs::read(path).await?)));
        }
    }
    let _permit = PREVIEWS.acquire().await.ok();
    let Some(path) = sync::ensure_media_thumb(
        &state.paths.media_original_dir,
        &state.paths.artwork_cache_dir,
        &media_id,
        &relative,
        &mime,
    )
    .await
    else {
        return Ok(None);
    };
    Ok(Some(data_url("image/jpeg", &tokio::fs::read(path).await?)))
}

/// The bytes of one downloaded video, for playing it inside the app. Only a file the library
/// knows, looked up by id: the window never names a path.
#[tauri::command]
pub async fn library_video(
    state: State<'_, AppState>,
    media_id: String,
) -> AppResult<tauri::ipc::Response> {
    let video = library::file_of(&state.db, &media_id)
        .await?
        .filter(|(_, mime)| mime.starts_with("video/"));
    let Some((relative, _)) = video else {
        return Err(AppError::Validation("không còn video này".into()));
    };
    let path = safe_join(&state.paths.media_original_dir, &relative)?;
    if tokio::fs::metadata(&path).await?.len() > MAX_PLAYABLE_BYTES {
        return Err(AppError::Validation(
            "video quá lớn để xem trong app".into(),
        ));
    }
    Ok(tauri::ipc::Response::new(tokio::fs::read(path).await?))
}

#[tauri::command]
pub async fn library_delete(state: State<'_, AppState>, ids: Vec<String>) -> AppResult<Deleted> {
    if ids.is_empty() || ids.len() > MAX_DELETE {
        return Err(AppError::Validation(format!(
            "chọn từ 1 đến {MAX_DELETE} mục"
        )));
    }
    let cache = &state.paths.artwork_cache_dir;
    let thumbnail = |id: &str| sync::media_thumb_path(cache, id);
    let dirs = Dirs {
        media: &state.paths.media_original_dir,
        thumbnail: &thumbnail,
    };
    let result = library::delete(&state.db, &dirs, &ids).await?;
    audit::record(
        &state.db,
        Actor::User,
        "media.deleted",
        None,
        Some(&serde_json::json!({ "deleted": result.deleted, "failed": result.failed })),
    )
    .await?;
    Ok(result)
}

/// Binary IPC keeps selected image bytes out of JSON; the window never submits a disk path.
#[tauri::command]
pub async fn library_import(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> AppResult<library::import::Imported> {
    static IMPORTS: Semaphore = Semaphore::const_new(1);
    let bytes = match request.body() {
        tauri::ipc::InvokeBody::Raw(bytes) if bytes.len() <= library::import::MAX_IMAGE_BYTES => {
            bytes
        }
        _ => {
            return Err(AppError::Validation(
                "Chọn ảnh có dung lượng tối đa 20 MB".into(),
            ))
        }
    };
    let encoded_name = request
        .headers()
        .get("x-file-name")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| AppError::Validation("Thiếu tên ảnh".into()))?;
    let query = format!("name={encoded_name}");
    let name = url::form_urlencoded::parse(query.as_bytes())
        .next()
        .map(|(_, name)| name.into_owned())
        .unwrap_or_default();
    let _permit = IMPORTS
        .acquire()
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let imported = library::import::image(
        &state.db,
        &state.paths.media_original_dir,
        &name,
        bytes.clone(),
    )
    .await?;
    if let Err(error) = audit::record(
        &state.db,
        Actor::User,
        "media.imported",
        Some(&imported.media_id),
        None,
    )
    .await
    {
        tracing::warn!(
            code = error.code(),
            "cannot record local image import audit"
        );
    }
    Ok(imported)
}
