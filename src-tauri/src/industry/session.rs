//! Industry login session.
//!
//! - Only the access token is stored, in the OS keychain (`SecretStore`), bound to the base URL it
//!   was issued for. The password is used for one request and dropped; it is never stored or logged.
//! - Industry has no refresh token and no logout endpoint (contract §A2, §A4): when the token
//!   expires or the server answers 401 the session is cleared and the user logs in again.

use serde::{Deserialize, Serialize};

use super::client::IndustryClient;
use super::dto::{permission, CurrentUser};
use super::error::IndustryError;
use super::token::{now_unix, AccessToken};
use crate::core::AppResult;
use crate::security::SecretStore;

pub const SESSION_KEY: &str = "industry.session";

/// Keychain payload. Deliberately no `Debug` (it holds the token).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredSession {
    base_url: String,
    user_id: String,
    token: String,
}

/// Session state for the UI. Never contains the token.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum SessionStatus {
    /// No Industry base URL configured.
    NotConfigured,
    LoggedOut,
    /// Token past its `exp`; already removed from the keychain.
    Expired,
    #[serde(rename_all = "camelCase")]
    Active {
        user: CurrentUser,
        expires_at: Option<i64>,
        /// Has the Media queue read permission (`PWM-ORDERS-READ` or admin role).
        can_read_orders: bool,
        /// Has a permission accepted by `PUT /media/upload-batch` / `PUT /media/complete`.
        can_upload_media: bool,
    },
    /// A token is stored but Industry could not be reached to verify it.
    #[serde(rename_all = "camelCase")]
    Unverified {
        user_id: String,
        expires_at: Option<i64>,
        error_code: String,
    },
}

fn active(user: CurrentUser, token: &AccessToken) -> SessionStatus {
    SessionStatus::Active {
        can_read_orders: user.has_any_permission(&[permission::ORDERS_READ]),
        can_upload_media: user
            .has_any_permission(&[permission::ORDERS_EDIT, permission::PACKAGE_EDIT]),
        expires_at: token.expires_at(),
        user,
    }
}

fn read(store: &dyn SecretStore) -> AppResult<Option<StoredSession>> {
    let Some(raw) = store.get(SESSION_KEY)? else {
        return Ok(None);
    };
    match serde_json::from_str::<StoredSession>(&raw) {
        Ok(s) => Ok(Some(s)),
        Err(_) => {
            tracing::warn!("stored industry session is unreadable; clearing it");
            store.delete(SESSION_KEY)?;
            Ok(None)
        }
    }
}

pub fn clear(store: &dyn SecretStore) -> AppResult<()> {
    store.delete(SESSION_KEY)
}

/// Token for API calls against `base_url`.
/// `NotLoggedIn` if none (or issued for another base URL); `Unauthorized` if expired (cleared).
pub fn token_for(store: &dyn SecretStore, base_url: &str) -> AppResult<AccessToken> {
    let Some(s) = read(store)? else {
        return Err(IndustryError::NotLoggedIn.into());
    };
    if s.base_url != base_url {
        // Never send a token to a different server than the one that issued it.
        return Err(IndustryError::NotLoggedIn.into());
    }
    let token = AccessToken::new(s.token);
    if token.is_expired_at(now_unix()) {
        clear(store)?;
        return Err(IndustryError::Unauthorized.into());
    }
    Ok(token)
}

/// Call after any API error: a 401 ends the session (stateless JWT, no refresh available).
pub fn on_api_error(store: &dyn SecretStore, err: &IndustryError) {
    if matches!(err, IndustryError::Unauthorized) {
        if let Err(e) = clear(store) {
            tracing::warn!(code = e.code(), "cannot clear industry session after 401");
        }
    }
}

/// Logs in, verifies the token with `GET /auth/me`, then stores only the token.
pub async fn login(
    store: &dyn SecretStore,
    client: &dyn IndustryClient,
    base_url: &str,
    email: &str,
    password: &str,
) -> AppResult<SessionStatus> {
    let outcome = client.login(email, password).await?;
    let user = client.current_user(&outcome.token).await?;
    let stored = StoredSession {
        base_url: base_url.to_string(),
        user_id: outcome.user_id,
        token: outcome.token.expose().to_string(),
    };
    let json = serde_json::to_string(&stored)
        .map_err(|_| crate::core::AppError::Internal("cannot encode session".into()))?;
    store.set(SESSION_KEY, &json)?;
    Ok(active(user, &outcome.token))
}

/// Current state. With `verify`, calls `GET /auth/me`; a 401 clears the session.
pub async fn status(
    store: &dyn SecretStore,
    client: Option<&dyn IndustryClient>,
    base_url: Option<&str>,
    verify: bool,
) -> AppResult<SessionStatus> {
    let Some(base_url) = base_url else {
        return Ok(SessionStatus::NotConfigured);
    };
    let Some(s) = read(store)? else {
        return Ok(SessionStatus::LoggedOut);
    };
    if s.base_url != base_url {
        return Ok(SessionStatus::LoggedOut);
    }
    let token = AccessToken::new(s.token);
    if token.is_expired_at(now_unix()) {
        clear(store)?;
        return Ok(SessionStatus::Expired);
    }
    let unverified = |code: &str| SessionStatus::Unverified {
        user_id: s.user_id.clone(),
        expires_at: token.expires_at(),
        error_code: code.to_string(),
    };
    let (true, Some(client)) = (verify, client) else {
        return Ok(unverified("NOT_VERIFIED"));
    };
    match client.current_user(&token).await {
        Ok(user) => Ok(active(user, &token)),
        Err(IndustryError::Unauthorized) => {
            clear(store)?;
            Ok(SessionStatus::Expired)
        }
        Err(e) => Ok(unverified(e.code())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::industry::mock::{sample_user, unsigned_jwt, MockIndustryClient};
    use crate::security::MemorySecretStore;

    const BASE: &str = "https://industry.example.test/api/v1";

    fn setup() -> (MemorySecretStore, MockIndustryClient) {
        let m = MockIndustryClient::new();
        m.add_account(
            "media@example.test",
            "secret-pw",
            sample_user(&[permission::ORDERS_READ]),
        );
        (MemorySecretStore::default(), m)
    }

    #[tokio::test]
    async fn login_stores_token_only() {
        let (store, m) = setup();
        let st = login(&store, &m, BASE, "media@example.test", "secret-pw")
            .await
            .unwrap();
        assert!(matches!(
            st,
            SessionStatus::Active {
                can_read_orders: true,
                can_upload_media: false,
                ..
            }
        ));
        let raw = store.get(SESSION_KEY).unwrap().unwrap();
        assert!(!raw.contains("secret-pw"));
        assert!(raw.contains(BASE));
        assert!(token_for(&store, BASE).is_ok());
        // Status serialization carries no token.
        let json = serde_json::to_string(&st).unwrap();
        assert!(!json.contains(token_for(&store, BASE).unwrap().expose()));
    }

    #[tokio::test]
    async fn failed_login_stores_nothing() {
        let (store, m) = setup();
        assert!(login(&store, &m, BASE, "media@example.test", "wrong")
            .await
            .is_err());
        assert!(store.get(SESSION_KEY).unwrap().is_none());
    }

    #[tokio::test]
    async fn token_is_bound_to_base_url() {
        let (store, m) = setup();
        login(&store, &m, BASE, "media@example.test", "secret-pw")
            .await
            .unwrap();
        assert!(token_for(&store, "https://other.example.test/api/v1").is_err());
        let st = status(
            &store,
            Some(&m),
            Some("https://other.example.test/api/v1"),
            true,
        )
        .await
        .unwrap();
        assert_eq!(st, SessionStatus::LoggedOut);
    }

    #[tokio::test]
    async fn status_variants() {
        let (store, m) = setup();
        assert_eq!(
            status(&store, None, None, false).await.unwrap(),
            SessionStatus::NotConfigured
        );
        assert_eq!(
            status(&store, Some(&m), Some(BASE), true).await.unwrap(),
            SessionStatus::LoggedOut
        );

        login(&store, &m, BASE, "media@example.test", "secret-pw")
            .await
            .unwrap();
        m.fail_next(IndustryError::Network);
        assert!(matches!(
            status(&store, Some(&m), Some(BASE), true).await.unwrap(),
            SessionStatus::Unverified { ref error_code, .. } if error_code == "INDUSTRY_NETWORK"
        ));
        assert!(
            store.get(SESSION_KEY).unwrap().is_some(),
            "network error keeps the session"
        );

        m.revoke_all_tokens();
        assert_eq!(
            status(&store, Some(&m), Some(BASE), true).await.unwrap(),
            SessionStatus::Expired
        );
        assert!(
            store.get(SESSION_KEY).unwrap().is_none(),
            "401 clears the session"
        );
    }

    #[tokio::test]
    async fn expired_token_is_cleared() {
        let store = MemorySecretStore::default();
        let stored = serde_json::json!({
            "baseUrl": BASE, "userId": "u1", "token": unsigned_jwt("u1", now_unix() - 10)
        });
        store.set(SESSION_KEY, &stored.to_string()).unwrap();
        assert_eq!(
            status(&store, None, Some(BASE), false).await.unwrap(),
            SessionStatus::Expired
        );
        assert!(store.get(SESSION_KEY).unwrap().is_none());
    }

    #[test]
    fn corrupt_session_is_cleared_and_401_clears() {
        let store = MemorySecretStore::default();
        store.set(SESSION_KEY, "not json").unwrap();
        assert!(token_for(&store, BASE).is_err());
        assert!(store.get(SESSION_KEY).unwrap().is_none());

        store
            .set(
                SESSION_KEY,
                &serde_json::json!({"baseUrl":BASE,"userId":"u","token":"t"}).to_string(),
            )
            .unwrap();
        on_api_error(&store, &IndustryError::Network);
        assert!(store.get(SESSION_KEY).unwrap().is_some());
        on_api_error(&store, &IndustryError::Unauthorized);
        assert!(store.get(SESSION_KEY).unwrap().is_none());
    }
}
