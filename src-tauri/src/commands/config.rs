use tauri::State;

use crate::audit::{self, Actor};
use crate::config::{store, AppConfig, ConfigUpdate};
use crate::core::{AppResult, AppState};
use crate::jobs::Category;
use crate::telegram::download::QUOTA_REASON;

#[tauri::command]
pub async fn get_config(state: State<'_, AppState>) -> AppResult<AppConfig> {
    Ok(state.config.read().await.clone())
}

#[tauri::command]
pub async fn update_config(
    state: State<'_, AppState>,
    update: ConfigUpdate,
) -> AppResult<AppConfig> {
    let mut guard = state.config.write().await;
    let next = guard.apply(update)?;
    // Hold this guard through the config write so a scan can never upload results to a new server.
    let _server_change = if guard.industry_base_url != next.industry_base_url {
        Some(
            crate::artwork::automation::PIPELINE
                .try_lock()
                .map_err(|_| {
                    crate::core::AppError::Validation(
                        "Đợi đợt quét/upload dừng trước khi đổi server Industry".into(),
                    )
                })?,
        )
    } else {
        None
    };
    let _packaging_server = if guard.industry_base_url != next.industry_base_url {
        Some(crate::packaging::LOCK.try_lock().map_err(|_| {
            crate::core::AppError::Validation(
                "Đợi lượt ảnh đóng gói dừng trước khi đổi server".into(),
            )
        })?)
    } else {
        None
    };
    let changed = changed_fields(&guard, &next);
    if changed.is_empty() {
        return Ok(next);
    }
    let path = state.paths.config_file.clone();
    let to_save = next.clone();
    tauri::async_runtime::spawn_blocking(move || store::save(&path, &to_save))
        .await
        .map_err(|e| crate::core::AppError::Internal(e.to_string()))??;
    *guard = next.clone();
    drop(guard);
    // The review model is only used on request: nothing to rescan for it.
    if changed
        .iter()
        .any(|f| matches!(*f, "aiEnabled" | "aiModel"))
    {
        crate::artwork::ai::set_active(&state.db, next.active_ai_model()).await?;
        if next.industry_base_url.is_some() {
            crate::artwork::sync::request_follow_up_sync(&state.db).await?;
            state.jobs.wake();
        }
    }
    if next.auto_upload_enabled {
        crate::artwork::sync::request_follow_up_sync(&state.db).await?;
        state.jobs.wake();
    }
    if next.packaging_auto_upload_enabled {
        crate::packaging::request(&state.db).await?;
        state.jobs.wake();
    }
    state.monitor.set_quota_mb(next.disk_quota_mb);
    state
        .jobs
        .reschedule(Category::Download, QUOTA_REASON)
        .await?;

    tracing::info!(fields = ?changed, "config updated");
    // Only field names are audited; values may include internal URLs.
    audit::record(
        &state.db,
        Actor::User,
        "config.updated",
        Some("config"),
        Some(&serde_json::json!({ "fields": changed })),
    )
    .await?;
    Ok(next)
}

fn changed_fields(a: &AppConfig, b: &AppConfig) -> Vec<&'static str> {
    let mut out = Vec::new();
    if a.industry_base_url != b.industry_base_url {
        out.push("industryBaseUrl");
    }
    if a.dry_run != b.dry_run {
        out.push("dryRun");
    }
    if a.auto_upload_enabled != b.auto_upload_enabled {
        out.push("autoUploadEnabled");
    }
    if a.packaging_auto_upload_enabled != b.packaging_auto_upload_enabled {
        out.push("packagingAutoUploadEnabled");
    }
    if a.video_concurrency != b.video_concurrency {
        out.push("videoConcurrency");
    }
    if a.disk_quota_mb != b.disk_quota_mb {
        out.push("diskQuotaMb");
    }
    if a.retention_days != b.retention_days {
        out.push("retentionDays");
    }
    if a.log_level != b.log_level {
        out.push("logLevel");
    }
    if a.ai_enabled != b.ai_enabled {
        out.push("aiEnabled");
    }
    if a.ai_model != b.ai_model {
        out.push("aiModel");
    }
    if a.ai_review_model != b.ai_review_model {
        out.push("aiReviewModel");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_changed_fields() {
        let a = AppConfig::default();
        let mut b = a.clone();
        assert!(changed_fields(&a, &b).is_empty());
        b.retention_days = 3;
        b.dry_run = false;
        assert_eq!(changed_fields(&a, &b), vec!["dryRun", "retentionDays"]);
    }
}
