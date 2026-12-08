//! Phase 06 commands: read barcode results. Evidence is returned as a data URL, so the webview needs
//! no file system access.

use base64::Engine;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::core::{AppError, AppResult, AppState};
use crate::recognition::store::{self, Overview, ScanRow};
use crate::storage::safe_join;

const FILTERS: [&str; 5] = ["all", "found", "none", "multiple", "failed"];

#[tauri::command]
pub async fn recognition_overview(state: State<'_, AppState>) -> AppResult<Overview> {
    store::overview(&state.db).await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListScansInput {
    pub filter: String,
    pub limit: u32,
    pub offset: u32,
}

#[derive(Debug, Serialize)]
pub struct ScanPage {
    pub items: Vec<ScanRow>,
    pub total: i64,
}

#[tauri::command]
pub async fn recognition_list(
    state: State<'_, AppState>,
    query: ListScansInput,
) -> AppResult<ScanPage> {
    if !FILTERS.contains(&query.filter.as_str()) {
        return Err(AppError::Validation("filter không hợp lệ".into()));
    }
    let (items, total) = store::list(&state.db, &query.filter, query.limit, query.offset).await?;
    Ok(ScanPage { items, total })
}

#[tauri::command]
pub async fn recognition_evidence(
    state: State<'_, AppState>,
    media_id: String,
) -> AppResult<String> {
    let relative = store::evidence_path(&state.db, &media_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Không có ảnh bằng chứng".into()))?;
    let path = safe_join(&state.paths.evidence_dir, &relative)?;
    let bytes = tokio::fs::read(path).await?;
    Ok(format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}
