use serde::Serialize;
use tauri::State;

use crate::audit::{self, Actor, AuditEvent};
use crate::core::{AppError, AppResult, AppState};
use crate::database::{self, DatabaseStatus};
use crate::monitoring::system::{self, SystemInfo};
use crate::security::secret_store;
use crate::storage::AppPaths;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckResult {
    pub ok: bool,
    pub message: Option<String>,
}

impl CheckResult {
    fn from_result<T>(r: AppResult<T>) -> Self {
        match r {
            Ok(_) => Self {
                ok: true,
                message: None,
            },
            Err(e) => Self {
                ok: false,
                message: Some(e.to_string()),
            },
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthReport {
    pub ok: bool,
    pub app_version: String,
    pub uptime_seconds: u64,
    pub database: Option<DatabaseStatus>,
    pub database_check: CheckResult,
    pub storage_check: CheckResult,
    pub config_check: CheckResult,
    pub secure_storage_backend: String,
}

#[tauri::command]
pub async fn health_check(state: State<'_, AppState>) -> AppResult<HealthReport> {
    let db = database::status(&state.db).await;
    let database_check = CheckResult::from_result(db.as_ref().map(|_| ()).map_err(|e| {
        tracing::error!(error = ?e, "database health check failed");
        AppError::Internal(e.to_string())
    }));
    let temp_dir = state.paths.temp_dir.clone();
    let storage_check = CheckResult::from_result(
        tauri::async_runtime::spawn_blocking(move || check_writable(&temp_dir))
            .await
            .map_err(|e| AppError::Internal(e.to_string()))
            .and_then(|r| r),
    );
    let config_check = CheckResult::from_result(state.config.read().await.validate());
    let ok = database_check.ok && storage_check.ok && config_check.ok;
    Ok(HealthReport {
        ok,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        uptime_seconds: state.started_at.elapsed().as_secs(),
        database: db.ok(),
        database_check,
        storage_check,
        config_check,
        secure_storage_backend: state.secrets.backend_name().to_string(),
    })
}

fn check_writable(dir: &std::path::Path) -> AppResult<()> {
    let probe = dir.join(format!(".probe-{}", uuid::Uuid::new_v4()));
    std::fs::write(&probe, b"ok")?;
    std::fs::remove_file(&probe)?;
    Ok(())
}

#[tauri::command]
pub async fn get_system_info(state: State<'_, AppState>) -> AppResult<SystemInfo> {
    let data_dir = state.paths.data_dir.clone();
    let uptime = state.started_at.elapsed().as_secs();
    tauri::async_runtime::spawn_blocking(move || {
        system::collect(env!("CARGO_PKG_VERSION"), &data_dir, uptime)
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))?
}

#[tauri::command]
pub fn get_app_paths(state: State<'_, AppState>) -> AppPaths {
    state.paths.clone()
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecureStorageCheck {
    pub backend: String,
    pub ok: bool,
    pub message: Option<String>,
}

/// Writes, reads back and deletes a random probe entry in the OS keychain.
#[tauri::command]
pub async fn check_secure_storage(state: State<'_, AppState>) -> AppResult<SecureStorageCheck> {
    let store = state.secrets.clone();
    let backend = store.backend_name().to_string();
    let result = tauri::async_runtime::spawn_blocking(move || secret_store::probe(store.as_ref()))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let check = CheckResult::from_result(result);
    audit::record(
        &state.db,
        Actor::User,
        "secure_storage.checked",
        Some(&backend),
        Some(&serde_json::json!({ "ok": check.ok })),
    )
    .await?;
    Ok(SecureStorageCheck {
        backend,
        ok: check.ok,
        message: check.message,
    })
}

#[tauri::command]
pub async fn list_audit_events(
    state: State<'_, AppState>,
    limit: Option<u32>,
    offset: Option<u32>,
) -> AppResult<Vec<AuditEvent>> {
    let limit = limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(AppError::Validation("limit phải từ 1 đến 200".into()));
    }
    audit::list_recent(&state.db, limit, offset.unwrap_or(0)).await
}
