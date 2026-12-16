//! The optional ViLao AI: its API key, the models it offers and a paid test of a model.

use std::time::Instant;

use serde::Serialize;
use tauri::State;

use crate::artwork::{ai, automation, review, sync};
use crate::core::{AppError, AppResult, AppState};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiTest {
    /// What the model read in the sample artwork.
    pub text: String,
    pub elapsed_ms: u64,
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
