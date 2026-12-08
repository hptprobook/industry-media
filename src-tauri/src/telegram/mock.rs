//! In-memory fake of the Telegram backend, **for tests only** (`#[cfg(test)]`). It does not talk
//! to Telegram, so passing tests say nothing about real Telegram behaviour.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::backend::{
    BackendFactory, ChatInfo, ChatKind, ChatRef, Credentials, MediaKind, MediaStream, RemoteMedia,
    RemoteMessage, SignInOutcome, TelegramBackend, TelegramUser,
};
use super::error::{TelegramError, TelegramResult};
use super::session::EncryptedSession;

#[derive(Default)]
pub struct MockState {
    pub code: String,
    pub password: Option<String>,
    pub flood_wait_on_request: Option<u32>,
    pub invalid_phone: bool,
    pub network_down: bool,
    pub requested_phones: Vec<String>,
    pub signed_out: bool,
    pub shutdowns: u32,
    pub connects: u32,
    pub authorized: bool,
    pub stage: Stage,
    pub chats: Vec<ChatInfo>,
    /// Messages per chat id.
    pub messages: HashMap<i64, Vec<RemoteMessage>>,
    /// Download content per (chat, message); missing means the media is gone.
    pub files: HashMap<(i64, i32), Vec<u8>>,
    /// Returned once by the next history or download call.
    pub fail_next: Option<TelegramError>,
    /// Every chat whose history or media was read.
    pub read_chats: Vec<i64>,
}

pub fn chat(chat_id: i64, protected: bool) -> ChatInfo {
    ChatInfo {
        chat_id,
        kind: ChatKind::Supergroup,
        title: format!("Chat {chat_id}"),
        username: None,
        protected,
    }
}

pub fn photo(message_id: i32) -> RemoteMessage {
    RemoteMessage {
        message_id,
        grouped_id: Some(9_007_199_254_740_995),
        sender_id: Some(55),
        date: 1_800_000_000 + i64::from(message_id),
        caption: format!("ảnh {message_id}"),
        media: Some(RemoteMedia {
            kind: MediaKind::Photo,
            mime_type: "image/jpeg".into(),
            size: Some(16),
            file_reference: vec![1, 2, 3],
            protected: false,
        }),
        liked: false,
    }
}

pub fn text(message_id: i32) -> RemoteMessage {
    RemoteMessage {
        media: None,
        caption: String::new(),
        ..photo(message_id)
    }
}

pub fn jpeg() -> Vec<u8> {
    let mut v = vec![0xFF, 0xD8, 0xFF, 0xE0];
    v.resize(16, 7);
    v
}

struct MockStream(Vec<Vec<u8>>);

#[async_trait]
impl MediaStream for MockStream {
    async fn next_chunk(&mut self) -> TelegramResult<Option<Vec<u8>>> {
        Ok(if self.0.is_empty() {
            None
        } else {
            Some(self.0.remove(0))
        })
    }
}

#[derive(Default, PartialEq, Eq, Clone, Copy)]
pub enum Stage {
    #[default]
    Idle,
    CodeSent,
    NeedPassword,
}

pub fn me() -> TelegramUser {
    TelegramUser {
        id: 9_007_199_254_740_993, // > JS MAX_SAFE_INTEGER on purpose
        display_name: "Nhân viên Media".into(),
        username: Some("media_staff".into()),
        phone: Some("+84901234567".into()),
    }
}

#[derive(Clone)]
pub struct MockTelegram {
    pub state: Arc<Mutex<MockState>>,
}

impl MockTelegram {
    pub fn new(code: &str, password: Option<&str>) -> Self {
        Self {
            state: Arc::new(Mutex::new(MockState {
                code: code.into(),
                password: password.map(str::to_string),
                ..Default::default()
            })),
        }
    }
}

struct MockBackend(Arc<Mutex<MockState>>, Arc<EncryptedSession>);

#[async_trait]
impl TelegramBackend for MockBackend {
    async fn authorized_user(&self) -> TelegramResult<Option<TelegramUser>> {
        let s = self.0.lock().unwrap();
        if s.network_down {
            return Err(TelegramError::Network("down".into()));
        }
        // A restored session counts as authorized only if the persisted file says so.
        Ok((s.authorized && self.1.has_auth_key()).then(me))
    }
    async fn request_code(&self, phone: &str) -> TelegramResult<()> {
        let mut s = self.0.lock().unwrap();
        if let Some(n) = s.flood_wait_on_request {
            return Err(TelegramError::FloodWait(n));
        }
        if s.invalid_phone {
            return Err(TelegramError::InvalidPhone);
        }
        s.requested_phones.push(phone.to_string());
        s.stage = Stage::CodeSent;
        Ok(())
    }
    async fn sign_in(&self, code: &str) -> TelegramResult<SignInOutcome> {
        let mut s = self.0.lock().unwrap();
        if s.stage != Stage::CodeSent {
            return Err(TelegramError::WrongStep("chưa yêu cầu mã"));
        }
        if code != s.code {
            return Err(TelegramError::InvalidCode);
        }
        if s.password.is_some() {
            s.stage = Stage::NeedPassword;
            return Ok(SignInOutcome::PasswordRequired {
                hint: Some("tên thú cưng".into()),
            });
        }
        self.finish(&mut s)
    }
    async fn check_password(&self, password: &str) -> TelegramResult<TelegramUser> {
        let mut s = self.0.lock().unwrap();
        if s.stage != Stage::NeedPassword {
            return Err(TelegramError::WrongStep("chưa ở bước 2FA"));
        }
        if Some(password) != s.password.as_deref() {
            return Err(TelegramError::InvalidPassword);
        }
        match self.finish(&mut s)? {
            SignInOutcome::Authorized(u) => Ok(u),
            _ => unreachable!(),
        }
    }
    async fn sign_out(&self) -> TelegramResult<()> {
        let mut s = self.0.lock().unwrap();
        if s.network_down {
            return Err(TelegramError::Network("down".into()));
        }
        s.signed_out = true;
        s.authorized = false;
        Ok(())
    }
    async fn list_chats(&self) -> TelegramResult<Vec<ChatInfo>> {
        Ok(self.0.lock().unwrap().chats.clone())
    }
    async fn latest_message_id(&self, chat: ChatRef) -> TelegramResult<i32> {
        let s = self.0.lock().unwrap();
        Ok(s.messages
            .get(&chat.chat_id)
            .and_then(|m| m.iter().map(|m| m.message_id).max())
            .unwrap_or(0))
    }
    async fn messages_after(
        &self,
        chat: ChatRef,
        after_id: i32,
        limit: usize,
    ) -> TelegramResult<Vec<RemoteMessage>> {
        let mut page = self.history(chat.chat_id)?;
        page.retain(|m| m.message_id > after_id);
        page.sort_by_key(|m| m.message_id);
        page.truncate(limit);
        Ok(page)
    }
    async fn messages_before(
        &self,
        chat: ChatRef,
        before_id: i32,
        limit: usize,
    ) -> TelegramResult<Vec<RemoteMessage>> {
        let mut page = self.history(chat.chat_id)?;
        page.retain(|m| m.message_id < before_id);
        page.sort_by_key(|m| -m.message_id);
        page.truncate(limit);
        Ok(page)
    }
    async fn messages_by_id(
        &self,
        chat: ChatRef,
        ids: &[i32],
    ) -> TelegramResult<Vec<RemoteMessage>> {
        let mut messages = self.history(chat.chat_id)?;
        messages.retain(|m| ids.contains(&m.message_id));
        Ok(messages)
    }

    async fn open_media(
        &self,
        chat: ChatRef,
        message_id: i32,
    ) -> TelegramResult<Box<dyn MediaStream>> {
        let mut s = self.0.lock().unwrap();
        if let Some(e) = s.fail_next.take() {
            return Err(e);
        }
        s.read_chats.push(chat.chat_id);
        let posted = s.messages.get(&chat.chat_id).cloned().unwrap_or_default();
        if let Some(message) = posted.iter().find(|m| m.message_id == message_id) {
            if posted.iter().any(|m| {
                m.liked
                    && (m.message_id == message_id
                        || (m.grouped_id.is_some() && m.grouped_id == message.grouped_id))
            }) {
                return Err(TelegramError::MediaLiked);
            }
        }
        let bytes = s
            .files
            .get(&(chat.chat_id, message_id))
            .ok_or(TelegramError::MediaUnavailable)?;
        // Tiny chunks exercise the signature check across chunk boundaries.
        Ok(Box::new(MockStream(
            bytes.chunks(5).map(<[u8]>::to_vec).collect(),
        )))
    }
    async fn like(&self, chat: ChatRef, message_id: i32) -> TelegramResult<()> {
        let mut s = self.0.lock().unwrap();
        if let Some(e) = s.fail_next.take() {
            return Err(e);
        }
        s.messages
            .get_mut(&chat.chat_id)
            .and_then(|posted| posted.iter_mut().find(|m| m.message_id == message_id))
            .ok_or(TelegramError::MediaUnavailable)?
            .liked = true;
        Ok(())
    }
    async fn next_activity(&self) -> TelegramResult<i64> {
        std::future::pending().await
    }
    async fn shutdown(&self) {
        self.0.lock().unwrap().shutdowns += 1;
    }
}

impl MockBackend {
    fn history(&self, chat_id: i64) -> TelegramResult<Vec<RemoteMessage>> {
        let mut s = self.0.lock().unwrap();
        if let Some(e) = s.fail_next.take() {
            return Err(e);
        }
        s.read_chats.push(chat_id);
        Ok(s.messages.get(&chat_id).cloned().unwrap_or_default())
    }

    fn finish(&self, s: &mut MockState) -> TelegramResult<SignInOutcome> {
        use grammers_session::types::DcOption;
        use grammers_session::Session;
        use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4, SocketAddrV6};
        // Emulate grammers persisting the new auth key into the session.
        let dc = DcOption {
            id: 4,
            ipv4: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 443),
            ipv6: SocketAddrV6::new(Ipv6Addr::LOCALHOST, 443, 0, 0),
            auth_key: Some([0x5A; 256]),
        };
        let session = self.1.clone();
        // set_* are async only by signature; drive them synchronously.
        futures_util::FutureExt::now_or_never(session.set_dc_option(&dc))
            .unwrap()
            .unwrap();
        futures_util::FutureExt::now_or_never(session.set_home_dc_id(4))
            .unwrap()
            .unwrap();
        s.authorized = true;
        s.stage = Stage::Idle;
        Ok(SignInOutcome::Authorized(me()))
    }
}

#[async_trait]
impl BackendFactory for MockTelegram {
    async fn connect(
        &self,
        _credentials: &Credentials,
        session: Arc<EncryptedSession>,
    ) -> TelegramResult<Arc<dyn TelegramBackend>> {
        let mut s = self.state.lock().unwrap();
        if s.network_down {
            return Err(TelegramError::Network("down".into()));
        }
        s.connects += 1;
        Ok(Arc::new(MockBackend(self.state.clone(), session)))
    }
}
