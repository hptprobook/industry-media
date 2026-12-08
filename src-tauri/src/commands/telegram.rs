//! Telegram commands (Phase 03): API credentials, phone → OTP → 2FA login, restore, logout.
//!
//! Audit entries never contain the phone, OTP, 2FA password or API hash — only the masked phone,
//! the user id (as a string) and result codes.

use serde::Deserialize;
use tauri::State;

use crate::audit::{self, Actor};
use crate::core::{AppResult, AppState};
use crate::telegram::{TelegramResult, TelegramStatus};

async fn audit_tg(state: &AppState, action: &str, detail: serde_json::Value) -> AppResult<()> {
    audit::record(
        &state.db,
        Actor::User,
        action,
        Some("telegram"),
        Some(&detail),
    )
    .await
    .map(|_| ())
}

fn outcome(result: &TelegramResult<TelegramStatus>) -> serde_json::Value {
    match result {
        Ok(s) => {
            let mut v = serde_json::json!({ "ok": true, "state": s.state });
            if let Some(u) = &s.user {
                v["userId"] = serde_json::Value::String(u.id.clone());
            }
            if let Some(p) = &s.phone_masked {
                v["phone"] = serde_json::Value::String(p.clone());
            }
            v
        }
        Err(e) => serde_json::json!({ "ok": false, "code": e.code() }),
    }
}

#[tauri::command]
pub async fn telegram_get_status(state: State<'_, AppState>) -> AppResult<TelegramStatus> {
    Ok(state.telegram.status().await?)
}

/// Reconnects a stored session (used by the "retry" button when offline).
#[tauri::command]
pub async fn telegram_restore(state: State<'_, AppState>) -> AppResult<TelegramStatus> {
    let result = state.telegram.restore().await;
    audit_tg(&state, "telegram.restore", outcome(&result)).await?;
    Ok(result?)
}

/// No `Debug`: carries the API hash.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CredentialsInput {
    pub api_id: i32,
    pub api_hash: String,
}

#[tauri::command]
pub async fn telegram_save_credentials(
    state: State<'_, AppState>,
    input: CredentialsInput,
) -> AppResult<TelegramStatus> {
    let CredentialsInput { api_id, api_hash } = input;
    let saved = state.telegram.save_credentials(api_id, &api_hash).await;
    drop(api_hash);
    audit_tg(
        &state,
        "telegram.credentials_saved",
        match &saved {
            Ok(()) => serde_json::json!({ "ok": true }),
            Err(e) => serde_json::json!({ "ok": false, "code": e.code() }),
        },
    )
    .await?;
    saved?;
    Ok(state.telegram.status().await?)
}

#[tauri::command]
pub async fn telegram_clear_credentials(state: State<'_, AppState>) -> AppResult<TelegramStatus> {
    let cleared = state.telegram.clear_credentials().await;
    audit_tg(
        &state,
        "telegram.credentials_cleared",
        serde_json::json!({ "ok": cleared.is_ok() }),
    )
    .await?;
    cleared?;
    Ok(state.telegram.status().await?)
}

/// No `Debug`: carries the phone number.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PhoneInput {
    pub phone: String,
}

#[tauri::command]
pub async fn telegram_request_code(
    state: State<'_, AppState>,
    input: PhoneInput,
) -> AppResult<TelegramStatus> {
    let result = state.telegram.request_code(&input.phone).await;
    audit_tg(&state, "telegram.code_requested", outcome(&result)).await?;
    Ok(result?)
}

/// No `Debug`: carries the OTP.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeInput {
    pub code: String,
}

#[tauri::command]
pub async fn telegram_submit_code(
    state: State<'_, AppState>,
    input: CodeInput,
) -> AppResult<TelegramStatus> {
    let result = state.telegram.submit_code(&input.code).await;
    audit_tg(&state, "telegram.code_submitted", outcome(&result)).await?;
    Ok(result?)
}

/// No `Debug`: carries the 2FA password.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PasswordInput {
    pub password: String,
}

#[tauri::command]
pub async fn telegram_submit_password(
    state: State<'_, AppState>,
    input: PasswordInput,
) -> AppResult<TelegramStatus> {
    let result = state.telegram.submit_password(&input.password).await;
    audit_tg(&state, "telegram.password_submitted", outcome(&result)).await?;
    Ok(result?)
}

#[tauri::command]
pub async fn telegram_cancel_login(state: State<'_, AppState>) -> AppResult<TelegramStatus> {
    let result = state.telegram.cancel_login().await;
    audit_tg(&state, "telegram.login_cancelled", outcome(&result)).await?;
    Ok(result?)
}

#[tauri::command]
pub async fn telegram_logout(state: State<'_, AppState>) -> AppResult<TelegramStatus> {
    let result = state.telegram.logout().await;
    audit_tg(&state, "telegram.logout", outcome(&result)).await?;
    Ok(result?)
}
