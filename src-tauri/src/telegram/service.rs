//! Telegram login state machine and session lifecycle.
//!
//! `NotConfigured → LoggedOut → AwaitingCode → (AwaitingPassword) → Authorized`, with `Offline`
//! when a stored session exists but Telegram cannot be reached. Wrong OTP/2FA keep the current step.
//!
//! Secrets: the API hash and the session master key live in the OS keychain; OTP and 2FA password
//! are only passed through to the backend (never stored, logged or audited).

use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use super::backend::{BackendFactory, Credentials, SignInOutcome, TelegramBackend, TelegramUser};
use super::crypto::{load_or_create_master_key, SessionCipher};
use super::error::{TelegramError, TelegramResult};
use super::session::EncryptedSession;
use crate::security::SecretStore;

pub const CREDENTIALS_SECRET: &str = "telegram.credentials";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TelegramState {
    NotConfigured,
    LoggedOut,
    AwaitingCode,
    AwaitingPassword,
    Authorized,
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramUserView {
    /// String: Telegram ids can exceed JavaScript's safe integer range.
    pub id: String,
    pub display_name: String,
    pub username: Option<String>,
    pub phone_masked: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramStatus {
    pub state: TelegramState,
    /// API ID is not secret; the API hash is never returned.
    pub api_id: Option<i32>,
    pub phone_masked: Option<String>,
    pub password_hint: Option<String>,
    pub user: Option<TelegramUserView>,
    pub has_stored_session: bool,
    pub error_code: Option<String>,
}

impl TelegramStatus {
    fn base(state: TelegramState, api_id: Option<i32>, stored: bool) -> Self {
        Self {
            state,
            api_id,
            phone_masked: None,
            password_hint: None,
            user: None,
            has_stored_session: stored,
            error_code: None,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct StoredCredentials {
    api_id: i32,
    api_hash: String,
}

#[derive(Clone)]
enum Phase {
    Idle,
    AwaitingCode {
        phone_masked: String,
    },
    AwaitingPassword {
        hint: Option<String>,
        phone_masked: String,
    },
    Authorized(TelegramUser),
    Offline(String),
}

struct Inner {
    initialized: bool,
    credentials: Option<Credentials>,
    phase: Phase,
    backend: Option<Arc<dyn TelegramBackend>>,
    session: Option<Arc<EncryptedSession>>,
}

pub struct TelegramService {
    session_path: PathBuf,
    secrets: Arc<dyn SecretStore>,
    factory: Arc<dyn BackendFactory>,
    /// Serializes operations (held across network calls).
    inner: Mutex<Inner>,
    /// Cheap snapshot so `status()` never waits behind a slow network call.
    snapshot: StdMutex<Option<TelegramStatus>>,
}

pub fn mask_phone(phone: &str) -> String {
    let digits: Vec<char> = phone.chars().filter(char::is_ascii_digit).collect();
    if digits.len() < 6 {
        return "••••".into();
    }
    let head: String = digits[..2].iter().collect();
    let tail: String = digits[digits.len() - 2..].iter().collect();
    format!("+{head}{}{tail}", "•".repeat(digits.len() - 4))
}

/// Accepts `+84 901-234-567`, `(84)901234567`…; returns `+<digits>` with 7–15 digits (E.164).
pub fn normalize_phone(input: &str) -> TelegramResult<String> {
    let cleaned: String = input
        .trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '(' | ')' | '.'))
        .collect();
    let digits = cleaned.strip_prefix('+').unwrap_or(&cleaned);
    if !(7..=15).contains(&digits.len())
        || !digits.chars().all(|c| c.is_ascii_digit())
        || digits.starts_with('0')
    {
        return Err(TelegramError::InvalidPhone);
    }
    Ok(format!("+{digits}"))
}

fn normalize_code(input: &str) -> TelegramResult<String> {
    let code: String = input.chars().filter(|c| !matches!(c, ' ' | '-')).collect();
    if (4..=8).contains(&code.len()) && code.chars().all(|c| c.is_ascii_digit()) {
        Ok(code)
    } else {
        Err(TelegramError::InvalidCode)
    }
}

fn user_view(u: &TelegramUser) -> TelegramUserView {
    TelegramUserView {
        id: u.id.to_string(),
        display_name: u.display_name.clone(),
        username: u.username.clone(),
        phone_masked: u.phone.as_deref().map(mask_phone),
    }
}

impl TelegramService {
    pub fn new(
        session_path: PathBuf,
        secrets: Arc<dyn SecretStore>,
        factory: Arc<dyn BackendFactory>,
    ) -> Self {
        Self {
            session_path,
            secrets,
            factory,
            inner: Mutex::new(Inner {
                initialized: false,
                credentials: None,
                phase: Phase::Idle,
                backend: None,
                session: None,
            }),
            snapshot: StdMutex::new(None),
        }
    }

    pub fn has_stored_session(&self) -> bool {
        self.stored_session_exists()
    }

    fn stored_session_exists(&self) -> bool {
        self.session_path.is_file()
    }

    fn publish(&self, inner: &Inner) {
        let api_id = inner.credentials.as_ref().map(|c| c.api_id);
        let stored = self.stored_session_exists();
        let status = match (&inner.credentials, &inner.phase) {
            (None, _) => TelegramStatus::base(TelegramState::NotConfigured, None, stored),
            (Some(_), Phase::Idle) => {
                TelegramStatus::base(TelegramState::LoggedOut, api_id, stored)
            }
            (Some(_), Phase::AwaitingCode { phone_masked }) => TelegramStatus {
                phone_masked: Some(phone_masked.clone()),
                ..TelegramStatus::base(TelegramState::AwaitingCode, api_id, stored)
            },
            (Some(_), Phase::AwaitingPassword { hint, phone_masked }) => TelegramStatus {
                phone_masked: Some(phone_masked.clone()),
                password_hint: hint.clone(),
                ..TelegramStatus::base(TelegramState::AwaitingPassword, api_id, stored)
            },
            (Some(_), Phase::Authorized(u)) => TelegramStatus {
                user: Some(user_view(u)),
                ..TelegramStatus::base(TelegramState::Authorized, api_id, stored)
            },
            (Some(_), Phase::Offline(code)) => TelegramStatus {
                error_code: Some(code.clone()),
                ..TelegramStatus::base(TelegramState::Offline, api_id, stored)
            },
        };
        *self.snapshot.lock().unwrap() = Some(status);
    }

    async fn init(&self, inner: &mut Inner) -> TelegramResult<()> {
        if inner.initialized {
            return Ok(());
        }
        let raw = self
            .secrets
            .get(CREDENTIALS_SECRET)
            .map_err(|e| TelegramError::SessionStorage(e.to_string()))?;
        inner.credentials = raw
            .and_then(|r| serde_json::from_str::<StoredCredentials>(&r).ok())
            .map(|c| Credentials {
                api_id: c.api_id,
                api_hash: c.api_hash,
            });
        inner.initialized = true;
        self.publish(inner);
        Ok(())
    }

    /// Current state without network I/O. First call reads the keychain once.
    pub async fn status(&self) -> TelegramResult<TelegramStatus> {
        if let Some(s) = self.snapshot.lock().unwrap().clone() {
            return Ok(s);
        }
        let mut inner = self.inner.lock().await;
        self.init(&mut inner).await?;
        Ok(self
            .snapshot
            .lock()
            .unwrap()
            .clone()
            .expect("published by init"))
    }

    pub async fn save_credentials(&self, api_id: i32, api_hash: &str) -> TelegramResult<()> {
        let hash = api_hash.trim();
        if api_id <= 0 || hash.len() != 32 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(TelegramError::InvalidCredentials);
        }
        let mut inner = self.inner.lock().await;
        self.init(&mut inner).await?;
        if matches!(inner.phase, Phase::Authorized(_)) {
            return Err(TelegramError::WrongStep(
                "hãy đăng xuất Telegram trước khi đổi API ID/hash",
            ));
        }
        let json = serde_json::to_string(&StoredCredentials {
            api_id,
            api_hash: hash.to_string(),
        })
        .map_err(|_| TelegramError::Internal("serialize".into()))?;
        self.secrets
            .set(CREDENTIALS_SECRET, &json)
            .map_err(|e| TelegramError::SessionStorage(e.to_string()))?;
        self.drop_backend(&mut inner).await;
        // A session minted for another api_id is useless: discard it.
        let changed = inner
            .credentials
            .as_ref()
            .is_none_or(|c| c.api_id != api_id);
        if changed {
            self.remove_session_file();
        }
        inner.credentials = Some(Credentials {
            api_id,
            api_hash: hash.to_string(),
        });
        inner.phase = Phase::Idle;
        self.publish(&inner);
        Ok(())
    }

    /// Log out (best effort), delete the session and forget the API credentials.
    pub async fn clear_credentials(&self) -> TelegramResult<()> {
        let mut inner = self.inner.lock().await;
        self.init(&mut inner).await?;
        self.logout_locked(&mut inner).await;
        self.secrets
            .delete(CREDENTIALS_SECRET)
            .map_err(|e| TelegramError::SessionStorage(e.to_string()))?;
        inner.credentials = None;
        self.publish(&inner);
        Ok(())
    }

    fn remove_session_file(&self) {
        let _ = std::fs::remove_file(&self.session_path);
        let _ = std::fs::remove_file(self.session_path.with_extension("tmp"));
    }

    async fn drop_backend(&self, inner: &mut Inner) {
        if let Some(b) = inner.backend.take() {
            b.shutdown().await;
        }
        inner.session = None;
    }

    async fn ensure_backend(&self, inner: &mut Inner) -> TelegramResult<Arc<dyn TelegramBackend>> {
        if let Some(b) = &inner.backend {
            return Ok(b.clone());
        }
        let creds = inner
            .credentials
            .clone()
            .ok_or(TelegramError::NotConfigured)?;
        let key = load_or_create_master_key(self.secrets.as_ref())?;
        let (session, _discarded) =
            EncryptedSession::open(&self.session_path, SessionCipher::new(&key));
        let session = Arc::new(session);
        let backend = self.factory.connect(&creds, session.clone()).await?;
        inner.session = Some(session);
        inner.backend = Some(backend.clone());
        Ok(backend)
    }

    /// Restore a stored session (no OTP needed). No-op without credentials or a stored session.
    pub async fn restore(&self) -> TelegramResult<TelegramStatus> {
        let mut inner = self.inner.lock().await;
        self.init(&mut inner).await?;
        if inner.credentials.is_none()
            || !self.stored_session_exists()
            || matches!(
                inner.phase,
                Phase::Authorized(_) | Phase::AwaitingCode { .. } | Phase::AwaitingPassword { .. }
            )
        {
            return Ok(self.snapshot.lock().unwrap().clone().expect("published"));
        }
        let result = async {
            let backend = self.ensure_backend(&mut inner).await?;
            backend.authorized_user().await
        }
        .await;
        match result {
            Ok(Some(user)) => inner.phase = Phase::Authorized(user),
            Ok(None) => {
                // Session on disk is no longer logged in.
                self.drop_backend(&mut inner).await;
                self.remove_session_file();
                inner.phase = Phase::Idle;
            }
            Err(TelegramError::SessionRevoked) => {
                self.drop_backend(&mut inner).await;
                self.remove_session_file();
                inner.phase = Phase::Idle;
            }
            Err(e) => {
                tracing::warn!(code = e.code(), "telegram restore failed; session kept");
                self.drop_backend(&mut inner).await;
                inner.phase = Phase::Offline(e.code().to_string());
            }
        }
        self.publish(&inner);
        Ok(self.snapshot.lock().unwrap().clone().expect("published"))
    }

    pub async fn request_code(&self, phone: &str) -> TelegramResult<TelegramStatus> {
        let phone = normalize_phone(phone)?;
        let mut inner = self.inner.lock().await;
        self.init(&mut inner).await?;
        if inner.credentials.is_none() {
            return Err(TelegramError::NotConfigured);
        }
        if matches!(inner.phase, Phase::Authorized(_)) {
            return Err(TelegramError::WrongStep("đã đăng nhập Telegram"));
        }
        let backend = self.ensure_backend(&mut inner).await?;
        match backend.request_code(&phone).await {
            Ok(()) => {
                inner.phase = Phase::AwaitingCode {
                    phone_masked: mask_phone(&phone),
                };
                self.publish(&inner);
                Ok(self.snapshot.lock().unwrap().clone().expect("published"))
            }
            Err(e) => {
                if matches!(e, TelegramError::Network(_)) {
                    self.drop_backend(&mut inner).await;
                }
                Err(e)
            }
        }
    }

    pub async fn submit_code(&self, code: &str) -> TelegramResult<TelegramStatus> {
        let mut inner = self.inner.lock().await;
        self.init(&mut inner).await?;
        let Phase::AwaitingCode { phone_masked } = inner.phase.clone() else {
            return Err(TelegramError::WrongStep("chưa yêu cầu mã đăng nhập"));
        };
        let code = normalize_code(code)?;
        let backend = inner
            .backend
            .clone()
            .ok_or(TelegramError::WrongStep("mất kết nối, hãy yêu cầu mã lại"))?;
        match backend.sign_in(&code).await? {
            SignInOutcome::Authorized(user) => inner.phase = Phase::Authorized(user),
            SignInOutcome::PasswordRequired { hint } => {
                inner.phase = Phase::AwaitingPassword { hint, phone_masked }
            }
        }
        self.publish(&inner);
        Ok(self.snapshot.lock().unwrap().clone().expect("published"))
    }

    pub async fn submit_password(&self, password: &str) -> TelegramResult<TelegramStatus> {
        let mut inner = self.inner.lock().await;
        self.init(&mut inner).await?;
        if !matches!(inner.phase, Phase::AwaitingPassword { .. }) {
            return Err(TelegramError::WrongStep("chưa ở bước nhập mật khẩu 2FA"));
        }
        if password.is_empty() || password.len() > 256 {
            return Err(TelegramError::InvalidPassword);
        }
        let backend = inner
            .backend
            .clone()
            .ok_or(TelegramError::WrongStep("mất kết nối, hãy đăng nhập lại"))?;
        let user = backend.check_password(password).await?;
        inner.phase = Phase::Authorized(user);
        self.publish(&inner);
        Ok(self.snapshot.lock().unwrap().clone().expect("published"))
    }

    /// Abort an unfinished login. An already authorized session is left alone.
    pub async fn cancel_login(&self) -> TelegramResult<TelegramStatus> {
        let mut inner = self.inner.lock().await;
        self.init(&mut inner).await?;
        if matches!(
            inner.phase,
            Phase::AwaitingCode { .. } | Phase::AwaitingPassword { .. }
        ) {
            self.drop_backend(&mut inner).await;
            self.remove_session_file();
            inner.phase = Phase::Idle;
            self.publish(&inner);
        }
        Ok(self.snapshot.lock().unwrap().clone().expect("published"))
    }

    async fn logout_locked(&self, inner: &mut Inner) {
        if inner.backend.is_none() && inner.credentials.is_some() && self.stored_session_exists() {
            let _ = self.ensure_backend(inner).await; // needed to revoke remotely
        }
        if let Some(b) = &inner.backend {
            if let Err(e) = b.sign_out().await {
                tracing::warn!(
                    code = e.code(),
                    "telegram remote sign-out failed; local session removed anyway"
                );
            }
        }
        self.drop_backend(inner).await;
        self.remove_session_file();
        inner.phase = Phase::Idle;
    }

    /// Revoke the session on Telegram (best effort) and delete the local session file.
    pub async fn logout(&self) -> TelegramResult<TelegramStatus> {
        let mut inner = self.inner.lock().await;
        self.init(&mut inner).await?;
        self.logout_locked(&mut inner).await;
        self.publish(&inner);
        Ok(self.snapshot.lock().unwrap().clone().expect("published"))
    }

    /// Account id and client of the logged-in session, for the media monitor.
    pub async fn active(&self) -> Option<(i64, Arc<dyn TelegramBackend>)> {
        let inner = self.inner.lock().await;
        match (&inner.phase, &inner.backend) {
            (Phase::Authorized(u), Some(b)) => Some((u.id, b.clone())),
            _ => None,
        }
    }

    /// Telegram reported the session as revoked while in use.
    pub async fn mark_revoked(&self) {
        let mut inner = self.inner.lock().await;
        if matches!(inner.phase, Phase::Authorized(_)) {
            self.drop_backend(&mut inner).await;
            self.remove_session_file();
            inner.phase = Phase::Idle;
            self.publish(&inner);
        }
    }

    /// App exit: flush and stop network tasks. Does not log out.
    pub async fn shutdown(&self) {
        let mut inner = self.inner.lock().await;
        if let Some(s) = &inner.session {
            let _ = s.flush();
        }
        self.drop_backend(&mut inner).await;
    }
}
