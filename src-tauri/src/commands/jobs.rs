//! Phase 05 commands: inspect and control the local job queue. Payloads stay in the backend.

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::audit::{self, Actor};
use crate::core::{AppError, AppResult, AppState};
use crate::jobs::{store, Category, Job};

const STATES: [&str; 5] = ["pending", "running", "completed", "failed", "cancelled"];

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueSummary {
    pub category: &'static str,
    /// No worker exists yet for categories of later phases.
    pub active: bool,
    pub concurrency: usize,
    pub paused: bool,
    pub pending: i64,
    pub running: i64,
    pub completed: i64,
    pub failed: i64,
    pub cancelled: i64,
}

#[tauri::command]
pub async fn jobs_overview(state: State<'_, AppState>) -> AppResult<Vec<QueueSummary>> {
    let counts = store::counts(&state.db).await?;
    let paused = store::paused(&state.db).await?;
    Ok(Category::ALL
        .into_iter()
        .map(|category| {
            let concurrency = state.jobs.concurrency(category);
            let count = |wanted: &str| {
                counts
                    .iter()
                    .find(|(c, s, _)| c == category.as_str() && s == wanted)
                    .map_or(0, |(_, _, n)| *n)
            };
            QueueSummary {
                category: category.as_str(),
                active: concurrency.is_some(),
                concurrency: concurrency.unwrap_or(0),
                paused: paused.iter().any(|p| p == category.as_str()),
                pending: count("pending"),
                running: count("running"),
                completed: count("completed"),
                failed: count("failed"),
                cancelled: count("cancelled"),
            }
        })
        .collect())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListJobsInput {
    pub category: Option<Category>,
    pub state: Option<String>,
    pub limit: u32,
    pub offset: u32,
}

#[derive(Debug, Serialize)]
pub struct JobPage {
    pub items: Vec<Job>,
    pub total: i64,
}

#[tauri::command]
pub async fn jobs_list(state: State<'_, AppState>, query: ListJobsInput) -> AppResult<JobPage> {
    if query.state.as_deref().is_some_and(|s| !STATES.contains(&s)) {
        return Err(AppError::Validation("state không hợp lệ".into()));
    }
    let (items, total) = store::list(
        &state.db,
        query.category,
        query.state.as_deref(),
        query.limit,
        query.offset,
    )
    .await?;
    let items = items
        .into_iter()
        .map(|mut job| {
            if job.state == "running" {
                job.step = crate::jobs::engine::step_of(&job.id);
            }
            job
        })
        .collect();
    Ok(JobPage { items, total })
}

async fn record(
    state: &AppState,
    action: &str,
    target: &str,
    detail: serde_json::Value,
) -> AppResult<()> {
    audit::record(&state.db, Actor::User, action, Some(target), Some(&detail))
        .await
        .map(|_| ())
}

#[tauri::command]
pub async fn jobs_cancel(state: State<'_, AppState>, id: String) -> AppResult<()> {
    if !state.jobs.cancel(&id).await? {
        return Err(AppError::Validation("Job không còn hủy được".into()));
    }
    record(&state, "jobs.cancelled", &id, serde_json::json!({})).await
}

#[tauri::command]
pub async fn jobs_retry(state: State<'_, AppState>, id: String) -> AppResult<()> {
    if !state.jobs.retry(&id).await? {
        return Err(AppError::Validation(
            "Chỉ thử lại job lỗi hoặc đã hủy".into(),
        ));
    }
    record(&state, "jobs.retried", &id, serde_json::json!({})).await
}

#[tauri::command]
pub async fn jobs_retry_failed(
    state: State<'_, AppState>,
    category: Option<Category>,
) -> AppResult<u64> {
    let count = state.jobs.retry_failed(category, None).await?;
    record(
        &state,
        "jobs.retried_failed",
        category.map_or("all", Category::as_str),
        serde_json::json!({ "count": count }),
    )
    .await?;
    Ok(count)
}

/// Without a category, applies to every queue.
#[tauri::command]
pub async fn jobs_set_paused(
    state: State<'_, AppState>,
    category: Option<Category>,
    paused: bool,
) -> AppResult<()> {
    state.jobs.set_paused(category, paused).await?;
    let action = if paused {
        "jobs.paused"
    } else {
        "jobs.resumed"
    };
    record(
        &state,
        action,
        category.map_or("all", Category::as_str),
        serde_json::json!({}),
    )
    .await
}
