//! The optional ViLao AI: its API key, the models it offers and paid trial runs.

use std::time::Instant;

use base64::Engine;
use serde::Serialize;
use tauri::State;

use crate::artwork::{ai, automation, frames, review, sync};
use crate::core::{AppError, AppResult, AppState};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiTest {
    /// What the model read in the sample artwork.
    pub text: String,
    pub elapsed_ms: u64,
}

/// Largest picture the trial screen accepts, before it is shrunk for the model.
const MAX_PICTURE_BYTES: usize = 15 * 1024 * 1024;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiCost {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub elapsed_ms: u64,
}

impl AiCost {
    fn of(vilao: &ai::Vilao, started: Instant) -> Self {
        let (input_tokens, output_tokens) = vilao.tokens();
        Self {
            input_tokens,
            output_tokens,
            elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct AiPicks {
    /// One per product, in order; `null` when the model gave no usable answer for it.
    pub picks: Vec<Option<ai::Pick>>,
    pub cost: AiCost,
}

/// Largest video the trial screen accepts.
const MAX_VIDEO_BYTES: usize = 200 * 1024 * 1024;

/// The frame of a video the user picked, cut the same way as synced videos. Free: ViLao is not
/// called. The file travels as the raw request body and is deleted right after.
#[tauri::command]
pub async fn ai_video_frames(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> AppResult<Vec<String>> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(AppError::Validation("Không đọc được video đã chọn".into()));
    };
    if bytes.len() > MAX_VIDEO_BYTES {
        return Err(AppError::Validation("Video quá lớn, tối đa 200 MB".into()));
    }
    tokio::fs::create_dir_all(&state.paths.temp_dir).await?;
    let file = state
        .paths
        .temp_dir
        .join(format!("ai-trial-{}", uuid::Uuid::new_v4()));
    tokio::fs::write(&file, bytes).await?;
    let cut = frames::video_still(&file).await;
    if let Err(error) = tokio::fs::remove_file(&file).await {
        tracing::warn!(%error, "cannot remove the trial video");
    }
    let image = cut.map_err(|error| match error {
        frames::FrameError::FfmpegMissing => {
            AppError::Validation("Máy chưa có FFmpeg nên không cắt được khung hình".into())
        }
        _ => AppError::Validation("Không cắt được khung hình từ video này".into()),
    })?;
    Ok(vec![ai::encode(&image).map_err(failed)?])
}

/// A picture the user picked, shrunk the same way as synced files.
fn picked(base64: &str) -> AppResult<String> {
    let invalid = || AppError::Validation("Không đọc được ảnh đã chọn".into());
    if base64.len() / 4 * 3 > MAX_PICTURE_BYTES {
        return Err(AppError::Validation("Ảnh quá lớn, tối đa 15 MB".into()));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(base64)
        .map_err(|_| invalid())?;
    let image = frames::decode(&bytes).ok_or_else(|| {
        // HEIC/AVIF pictures often carry a .jpg name; the window can show them, the decoder cannot.
        let format = if bytes.get(4..8) == Some(b"ftyp") {
            "HEIC/AVIF, hãy đổi sang JPG".to_string()
        } else {
            image::guess_format(&bytes).map_or_else(
                |_| "không nhận ra".to_string(),
                |f| format!("{f:?}, file có thể bị hỏng"),
            )
        };
        AppError::Validation(format!("Không đọc được ảnh đã chọn (định dạng: {format})"))
    })?;
    ai::encode(&image).map_err(failed)
}

/// One paid call asking which of the designs each product was made from, the same question the real
/// run asks. A product is one photo, or the frames of one video. Nothing is saved and no order is
/// touched.
#[tauri::command]
pub async fn ai_pick_design(
    state: State<'_, AppState>,
    model: String,
    designs: Vec<String>,
    products: Vec<Vec<String>>,
) -> AppResult<AiPicks> {
    let pictures: usize = products.iter().map(Vec::len).sum();
    if designs.is_empty()
        || designs.len() > ai::MAX_DESIGNS
        || products.iter().any(Vec::is_empty)
        || !(1..=ai::MAX_PICTURES).contains(&pictures)
    {
        return Err(AppError::Validation("Số ảnh không hợp lệ".into()));
    }
    let shrink = |list: &[String]| {
        list.iter()
            .map(|p| picked(p))
            .collect::<AppResult<Vec<_>>>()
    };
    let designs = shrink(&designs)?;
    let products = products
        .iter()
        .map(|p| shrink(p))
        .collect::<AppResult<Vec<_>>>()?;
    let products: Vec<&[String]> = products.iter().map(Vec::as_slice).collect();
    let vilao = client(&state, model.trim())?;
    let started = Instant::now();
    let picks = vilao.pick(&designs, &products).await.map_err(failed)?;
    Ok(AiPicks {
        picks,
        cost: AiCost::of(&vilao, started),
    })
}

fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::Validation(error.to_string())
}

#[tauri::command]
pub async fn ai_has_key(state: State<'_, AppState>) -> AppResult<bool> {
    Ok(state.secrets.get(ai::KEY_SECRET)?.is_some())
}

/// `""` removes the key. The saved key is never sent back to the window.
#[tauri::command]
pub async fn ai_set_key(state: State<'_, AppState>, key: String) -> AppResult<bool> {
    let key = key.trim();
    if key.is_empty() {
        state.secrets.delete(ai::KEY_SECRET)?;
        return Ok(false);
    }
    if key.len() > 512 || key.chars().any(|c| !c.is_ascii_graphic()) {
        return Err(AppError::Validation("API key không hợp lệ".into()));
    }
    state.secrets.set(ai::KEY_SECRET, key)?;
    // Matching that stopped for a missing or wrong key can go on.
    let config = state.config.read().await.clone();
    if config.active_ai_model().is_some() && config.industry_base_url.is_some() {
        sync::request_follow_up_sync(&state.db).await?;
        state.jobs.wake();
    }
    Ok(true)
}

fn client(state: &AppState, model: &str) -> AppResult<ai::Vilao> {
    ai::Vilao::from_store(state.secrets.as_ref(), model).map_err(failed)
}

#[tauri::command]
pub async fn ai_list_models(state: State<'_, AppState>) -> AppResult<Vec<String>> {
    client(&state, "")?.models().await.map_err(failed)
}

/// One paid pass over the files without an order, with the review model if one is set.
#[tauri::command]
pub async fn ai_review_leftovers(state: State<'_, AppState>) -> AppResult<review::Summary> {
    static RUNNING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _running = RUNNING
        .try_lock()
        .map_err(|_| AppError::Validation("Đang rà soát, hãy chờ xong".into()))?;
    let config = state.config.read().await.clone();
    let model = config
        .active_ai_model()
        .ok_or_else(|| AppError::Validation("Bật AI và chọn model trước".into()))?;
    let reviewer = config.ai_review_model.as_deref().unwrap_or(model);
    let ai = client(&state, reviewer)?;
    // Waits for a scan or upload in progress, so the two do not ask or assign at once.
    let pipeline = automation::PIPELINE.lock().await;
    let summary = review::run(
        &state.db,
        &state.paths.artwork_cache_dir,
        &state.paths.media_original_dir,
        &ai,
        model,
    )
    .await
    .map_err(|error| match error {
        ai::IndexError::Ai(e) => failed(e),
        ai::IndexError::App(e) => e,
    })?;
    drop(pipeline);
    // The next run assigns what now passes, and uploads it when that is on.
    if summary.matched > 0 {
        sync::request_follow_up_sync(&state.db).await?;
        state.jobs.wake();
    }
    Ok(summary)
}

/// Reads one downloaded artwork so the user can judge the speed and accuracy of a model.
#[tauri::command]
pub async fn ai_test(state: State<'_, AppState>, model: String) -> AppResult<AiTest> {
    let sha: Option<String> = sqlx::query_scalar(
        "SELECT sha256 FROM artwork_files WHERE state = 'ready' AND sha256 IS NOT NULL LIMIT 1",
    )
    .fetch_optional(&state.db)
    .await?;
    let sha = sha.ok_or_else(|| {
        AppError::Validation("Chưa có artwork nào để thử. Hãy đồng bộ artwork trước".into())
    })?;
    let cache = &state.paths.artwork_cache_dir;
    let full = sync::full_artwork_path(cache, &sha);
    let path = if full.is_file() {
        full
    } else {
        sync::thumb_path(cache, &sha)
    };
    let bytes = tokio::fs::read(path).await?;
    let picture = image::load_from_memory(&bytes)
        .map_err(|_| AppError::Validation("Không đọc được artwork mẫu".into()))?;
    let picture = ai::encode(&picture).map_err(failed)?;
    let vilao = client(&state, model.trim())?;
    let started = Instant::now();
    // Picking it out for itself also proves the model accepts several images in one question.
    let text = vilao
        .read(std::slice::from_ref(&picture))
        .await
        .map_err(failed)?;
    vilao
        .pick(
            std::slice::from_ref(&picture),
            &[std::slice::from_ref(&picture)],
        )
        .await
        .map_err(failed)?;
    Ok(AiTest {
        // The subject keywords are only for matching.
        text: text.split('\n').next().unwrap_or_default().to_string(),
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    })
}
