//! Settings of the optional local AI: list the models Ollama has and try one on this computer.

use std::time::Instant;

use serde::Serialize;
use tauri::State;

use crate::artwork::{ai, sync};
use crate::core::{AppError, AppResult, AppState};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiTest {
    /// What the model read in the sample artwork.
    pub text: String,
    pub elapsed_ms: u64,
}

fn failed(error: ai::AiError) -> AppError {
    AppError::Validation(error.to_string())
}

#[tauri::command]
pub async fn ai_list_models(url: String) -> AppResult<Vec<String>> {
    ai::Ollama::new(&url, "")?.models().await.map_err(failed)
}

/// Reads one downloaded artwork so the user can judge the speed and accuracy of a model.
#[tauri::command]
pub async fn ai_test(state: State<'_, AppState>, url: String, model: String) -> AppResult<AiTest> {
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
    let ollama = ai::Ollama::new(&url, model.trim())?;
    let started = Instant::now();
    // Comparing the picture with itself also proves the model accepts two images and a verdict.
    let text = ollama
        .read(std::slice::from_ref(&picture))
        .await
        .map_err(failed)?;
    ollama.compare(&picture, &picture).await.map_err(failed)?;
    Ok(AiTest {
        text,
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    })
}
