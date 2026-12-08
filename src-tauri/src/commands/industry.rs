//! Industry commands (Phase 02): connection test, login/logout, session, read-only queue queries.
//!
//! Upload and `complete` are deliberately **not** exposed as commands yet (Phase 09 adds them with
//! the upload queue, reconciliation and the dry-run / auto-upload gates).

use std::time::Instant;

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::audit::{self, Actor};
use crate::core::{AppResult, AppState};
use crate::industry::dto::{HealthStatus, MediaCapture, PendingMediaPage, PendingMediaQuery};
use crate::industry::session::{self, SessionStatus};
use crate::industry::{HttpIndustryClient, IndustryClient, IndustryError};

async fn configured_base_url(state: &AppState) -> AppResult<String> {
    state
        .config
        .read()
        .await
        .industry_base_url
        .clone()
        .ok_or_else(|| IndustryError::NotConfigured.into())
}

fn client_for(state: &AppState, base_url: &str) -> AppResult<HttpIndustryClient> {
    Ok(HttpIndustryClient::new(state.http.clone(), base_url)?)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTest {
    pub health: HealthStatus,
    pub latency_ms: u64,
}

#[tauri::command]
pub async fn industry_test_connection(state: State<'_, AppState>) -> AppResult<ConnectionTest> {
    let base = configured_base_url(&state).await?;
    let client = client_for(&state, &base)?;
    let started = Instant::now();
    let result = client.health().await;
    let latency_ms = started.elapsed().as_millis() as u64;
    audit::record(
        &state.db,
        Actor::User,
        "industry.connection_tested",
        Some("industry"),
        Some(&match &result {
            Ok(h) => serde_json::json!({ "ok": true, "status": h.status, "latencyMs": latency_ms }),
            Err(e) => serde_json::json!({ "ok": false, "code": e.code() }),
        }),
    )
    .await?;
    Ok(ConnectionTest {
        health: result?,
        latency_ms,
    })
}

/// Login form payload. No `Debug`: it carries the password.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LoginInput {
    pub email: String,
    pub password: String,
}

#[tauri::command]
pub async fn industry_login(
    state: State<'_, AppState>,
    input: LoginInput,
) -> AppResult<SessionStatus> {
    let base = configured_base_url(&state).await?;
    let client = client_for(&state, &base)?;
    let LoginInput { email, password } = input;
    let result = session::login(state.secrets.as_ref(), &client, &base, &email, &password).await;
    drop(password);
    // Audit: user id / error code only. Never the password; the email stays out of the log too.
    let detail = match &result {
        Ok(SessionStatus::Active { user, .. }) => {
            serde_json::json!({ "ok": true, "userId": user.id })
        }
        Ok(_) => serde_json::json!({ "ok": true }),
        Err(e) => serde_json::json!({ "ok": false, "code": e.code() }),
    };
    audit::record(
        &state.db,
        Actor::User,
        "industry.login",
        Some("industry"),
        Some(&detail),
    )
    .await?;
    result
}

#[tauri::command]
pub async fn industry_logout(state: State<'_, AppState>) -> AppResult<SessionStatus> {
    session::clear(state.secrets.as_ref())?;
    audit::record(
        &state.db,
        Actor::User,
        "industry.logout",
        Some("industry"),
        None,
    )
    .await?;
    let base = state.config.read().await.industry_base_url.clone();
    Ok(if base.is_some() {
        SessionStatus::LoggedOut
    } else {
        SessionStatus::NotConfigured
    })
}

#[tauri::command]
pub async fn industry_get_session(
    state: State<'_, AppState>,
    verify: bool,
) -> AppResult<SessionStatus> {
    let base = state.config.read().await.industry_base_url.clone();
    let client = match &base {
        Some(b) => Some(client_for(&state, b)?),
        None => None,
    };
    session::status(
        state.secrets.as_ref(),
        client.as_ref().map(|c| c as &dyn IndustryClient),
        base.as_deref(),
        verify,
    )
    .await
}

/// Runs an authenticated call; a 401 clears the stored session.
pub(crate) async fn with_token<T, F, Fut>(state: &AppState, f: F) -> AppResult<T>
where
    F: FnOnce(HttpIndustryClient, crate::industry::token::AccessToken) -> Fut,
    Fut: std::future::Future<Output = Result<T, IndustryError>>,
{
    let base = configured_base_url(state).await?;
    let token = session::token_for(state.secrets.as_ref(), &base)?;
    let client = client_for(state, &base)?;
    f(client, token).await.map_err(|e| {
        session::on_api_error(state.secrets.as_ref(), &e);
        e.into()
    })
}

#[tauri::command]
pub async fn industry_list_pending_media(
    state: State<'_, AppState>,
    query: PendingMediaQuery,
) -> AppResult<PendingMediaPage> {
    with_token(&state, |c, t| async move {
        c.list_pending_media(&t, &query).await
    })
    .await
}

#[tauri::command]
pub async fn industry_find_media_by_barcode(
    state: State<'_, AppState>,
    sub_barcode: String,
) -> AppResult<Vec<MediaCapture>> {
    let code = sub_barcode.trim().to_string();
    with_token(
        &state,
        |c, t| async move { c.media_by_barcode(&t, &code).await },
    )
    .await
}
