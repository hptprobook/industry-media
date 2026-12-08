use std::sync::Arc;

use super::mock::MockTelegram;
use super::service::{
    mask_phone, normalize_phone, TelegramService, TelegramState, CREDENTIALS_SECRET,
};
use super::TelegramError;
use crate::security::{MemorySecretStore, SecretStore};

const HASH: &str = "0123456789abcdef0123456789ABCDEF";

struct Env {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    secrets: Arc<MemorySecretStore>,
    mock: MockTelegram,
}

impl Env {
    fn new(code: &str, password: Option<&str>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("telegram.session");
        Self {
            _dir: dir,
            path,
            secrets: Arc::new(MemorySecretStore::default()),
            mock: MockTelegram::new(code, password),
        }
    }
    /// A new service over the same files/keychain/"server" = an app restart.
    fn service(&self) -> TelegramService {
        TelegramService::new(
            self.path.clone(),
            self.secrets.clone(),
            Arc::new(self.mock.clone()),
        )
    }
}

async fn configured(env: &Env) -> TelegramService {
    let s = env.service();
    s.save_credentials(123456, HASH).await.unwrap();
    s
}

#[tokio::test]
async fn starts_not_configured_and_validates_credentials() {
    let env = Env::new("12345", None);
    let s = env.service();
    assert_eq!(
        s.status().await.unwrap().state,
        TelegramState::NotConfigured
    );
    for (id, hash) in [
        (0, HASH),
        (-1, HASH),
        (1, "short"),
        (1, "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"),
    ] {
        assert_eq!(
            s.save_credentials(id, hash).await,
            Err(TelegramError::InvalidCredentials)
        );
    }
    s.save_credentials(123456, &format!("  {HASH}  "))
        .await
        .unwrap();
    let st = s.status().await.unwrap();
    assert_eq!(st.state, TelegramState::LoggedOut);
    assert_eq!(st.api_id, Some(123456));
    // The API hash must never be exposed through the status payload.
    assert!(!serde_json::to_string(&st).unwrap().contains(HASH));
}

#[tokio::test]
async fn login_without_2fa_persists_encrypted_session() {
    let env = Env::new("12345", None);
    let s = configured(&env).await;
    let st = s.request_code("+84 901-234-567").await.unwrap();
    assert_eq!(st.state, TelegramState::AwaitingCode);
    assert_eq!(st.phone_masked.as_deref(), Some("+84•••••••67"));
    assert_eq!(
        env.mock.state.lock().unwrap().requested_phones,
        vec!["+84901234567"]
    );

    let st = s.submit_code("123-45").await.unwrap();
    assert_eq!(st.state, TelegramState::Authorized);
    let user = st.user.unwrap();
    assert_eq!(user.id, "9007199254740993", "64-bit ids travel as strings");
    assert!(!user.phone_masked.unwrap().contains("901234"));

    let raw = std::fs::read(&env.path).unwrap();
    assert!(raw.starts_with(b"IMS1"), "session file must be encrypted");
    assert!(env.secrets.get("telegram.session_key").unwrap().is_some());
}

#[tokio::test]
async fn login_with_2fa_keeps_step_on_wrong_otp_and_password() {
    let env = Env::new("12345", Some("hunter2"));
    let s = configured(&env).await;
    s.request_code("+84901234567").await.unwrap();

    assert_eq!(
        s.submit_code("99999").await.unwrap_err(),
        TelegramError::InvalidCode
    );
    assert_eq!(s.status().await.unwrap().state, TelegramState::AwaitingCode);
    assert_eq!(
        s.submit_code("12").await.unwrap_err(),
        TelegramError::InvalidCode,
        "format check before network"
    );

    let st = s.submit_code("12345").await.unwrap();
    assert_eq!(st.state, TelegramState::AwaitingPassword);
    assert_eq!(st.password_hint.as_deref(), Some("tên thú cưng"));

    assert_eq!(
        s.submit_password("wrong").await.unwrap_err(),
        TelegramError::InvalidPassword
    );
    assert_eq!(
        s.status().await.unwrap().state,
        TelegramState::AwaitingPassword
    );
    assert_eq!(
        s.submit_password("").await.unwrap_err(),
        TelegramError::InvalidPassword
    );

    let st = s.submit_password("hunter2").await.unwrap();
    assert_eq!(st.state, TelegramState::Authorized);
}

#[tokio::test]
async fn steps_are_enforced() {
    let env = Env::new("12345", None);
    let s = env.service();
    assert_eq!(
        s.request_code("+84901234567").await.unwrap_err(),
        TelegramError::NotConfigured
    );
    s.save_credentials(1, HASH).await.unwrap();
    assert!(matches!(
        s.submit_code("12345").await.unwrap_err(),
        TelegramError::WrongStep(_)
    ));
    assert!(matches!(
        s.submit_password("x").await.unwrap_err(),
        TelegramError::WrongStep(_)
    ));
    assert_eq!(
        s.request_code("abc").await.unwrap_err(),
        TelegramError::InvalidPhone
    );
    s.request_code("+84901234567").await.unwrap();
    s.submit_code("12345").await.unwrap();
    assert!(matches!(
        s.request_code("+84901234567").await.unwrap_err(),
        TelegramError::WrongStep(_)
    ));
    assert!(matches!(
        s.save_credentials(2, HASH).await.unwrap_err(),
        TelegramError::WrongStep(_)
    ));
}

#[tokio::test]
async fn flood_wait_and_invalid_phone_are_reported_without_changing_step() {
    let env = Env::new("12345", None);
    let s = configured(&env).await;
    env.mock.state.lock().unwrap().flood_wait_on_request = Some(420);
    assert_eq!(
        s.request_code("+84901234567").await.unwrap_err(),
        TelegramError::FloodWait(420)
    );
    assert_eq!(s.status().await.unwrap().state, TelegramState::LoggedOut);
    env.mock.state.lock().unwrap().flood_wait_on_request = None;
    env.mock.state.lock().unwrap().invalid_phone = true;
    assert_eq!(
        s.request_code("+84901234567").await.unwrap_err(),
        TelegramError::InvalidPhone
    );
}

#[tokio::test]
async fn restart_restores_session_without_otp() {
    let env = Env::new("12345", None);
    let s = configured(&env).await;
    s.request_code("+84901234567").await.unwrap();
    s.submit_code("12345").await.unwrap();
    s.shutdown().await;
    drop(s);

    let restarted = env.service();
    let st = restarted.status().await.unwrap();
    assert_eq!(
        st.state,
        TelegramState::LoggedOut,
        "status alone never touches the network"
    );
    assert!(st.has_stored_session);
    let st = restarted.restore().await.unwrap();
    assert_eq!(st.state, TelegramState::Authorized);
    assert_eq!(
        env.mock.state.lock().unwrap().requested_phones.len(),
        1,
        "no new OTP requested"
    );
}

#[tokio::test]
async fn offline_keeps_session_and_recovers() {
    let env = Env::new("12345", None);
    let s = configured(&env).await;
    s.request_code("+84901234567").await.unwrap();
    s.submit_code("12345").await.unwrap();
    drop(s);

    let restarted = env.service();
    env.mock.state.lock().unwrap().network_down = true;
    let st = restarted.restore().await.unwrap();
    assert_eq!(st.state, TelegramState::Offline);
    assert_eq!(st.error_code.as_deref(), Some("TG_NETWORK"));
    assert!(
        env.path.exists(),
        "a network failure must not delete the session"
    );

    env.mock.state.lock().unwrap().network_down = false;
    assert_eq!(
        restarted.restore().await.unwrap().state,
        TelegramState::Authorized
    );
}

#[tokio::test]
async fn revoked_session_is_discarded() {
    let env = Env::new("12345", None);
    let s = configured(&env).await;
    s.request_code("+84901234567").await.unwrap();
    s.submit_code("12345").await.unwrap();
    drop(s);
    env.mock.state.lock().unwrap().authorized = false; // revoked on Telegram's side

    let restarted = env.service();
    let st = restarted.restore().await.unwrap();
    assert_eq!(st.state, TelegramState::LoggedOut);
    assert!(!env.path.exists());
}

#[tokio::test]
async fn logout_revokes_remotely_and_removes_local_session() {
    let env = Env::new("12345", None);
    let s = configured(&env).await;
    s.request_code("+84901234567").await.unwrap();
    s.submit_code("12345").await.unwrap();
    let st = s.logout().await.unwrap();
    assert_eq!(st.state, TelegramState::LoggedOut);
    assert!(!env.path.exists());
    assert!(env.mock.state.lock().unwrap().signed_out);
    assert!(env.mock.state.lock().unwrap().shutdowns >= 1);
}

#[tokio::test]
async fn logout_offline_still_clears_local_session() {
    let env = Env::new("12345", None);
    let s = configured(&env).await;
    s.request_code("+84901234567").await.unwrap();
    s.submit_code("12345").await.unwrap();
    env.mock.state.lock().unwrap().network_down = true;
    let st = s.logout().await.unwrap();
    assert_eq!(st.state, TelegramState::LoggedOut);
    assert!(!env.path.exists());
}

#[tokio::test]
async fn cancel_login_discards_partial_session_but_not_authorized_one() {
    let env = Env::new("12345", None);
    let s = configured(&env).await;
    s.request_code("+84901234567").await.unwrap();
    assert_eq!(
        s.cancel_login().await.unwrap().state,
        TelegramState::LoggedOut
    );
    s.request_code("+84901234567").await.unwrap();
    s.submit_code("12345").await.unwrap();
    assert_eq!(
        s.cancel_login().await.unwrap().state,
        TelegramState::Authorized
    );
    assert!(env.path.exists());
}

#[tokio::test]
async fn clear_credentials_logs_out_and_forgets_api() {
    let env = Env::new("12345", None);
    let s = configured(&env).await;
    s.request_code("+84901234567").await.unwrap();
    s.submit_code("12345").await.unwrap();
    s.clear_credentials().await.unwrap();
    assert_eq!(
        s.status().await.unwrap().state,
        TelegramState::NotConfigured
    );
    assert!(env.secrets.get(CREDENTIALS_SECRET).unwrap().is_none());
    assert!(!env.path.exists());
}

#[test]
fn phone_helpers() {
    assert_eq!(normalize_phone("(84) 901.234.567").unwrap(), "+84901234567");
    assert_eq!(normalize_phone("+1 415 555 0132").unwrap(), "+14155550132");
    for bad in [
        "",
        "+",
        "123",
        "+0123456789",
        "+84abc901234",
        "+1234567890123456",
    ] {
        assert_eq!(
            normalize_phone(bad),
            Err(TelegramError::InvalidPhone),
            "{bad}"
        );
    }
    assert_eq!(mask_phone("+84901234567"), "+84•••••••67");
    assert_eq!(mask_phone("12"), "••••");
}
