//! Abstraction over the Telegram MTProto client so the auth state machine is testable
//! without network access. Production: [`super::grammers_backend`]; tests: [`super::mock`].

use std::sync::Arc;

use async_trait::async_trait;

use super::error::TelegramResult;
use super::session::EncryptedSession;

/// API credentials from my.telegram.org. No `Debug`: carries the API hash.
#[derive(Clone)]
pub struct Credentials {
    pub api_id: i32,
    pub api_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramUser {
    /// Telegram ids are 64-bit; they reach the frontend only as strings.
    pub id: i64,
    pub display_name: String,
    pub username: Option<String>,
    pub phone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInOutcome {
    Authorized(TelegramUser),
    PasswordRequired { hint: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatKind {
    /// Small group.
    Group,
    Supergroup,
    /// Broadcast channel.
    Channel,
}

impl ChatKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Group => "group",
            Self::Supergroup => "supergroup",
            Self::Channel => "channel",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "group" => Self::Group,
            "supergroup" => Self::Supergroup,
            _ => Self::Channel,
        }
    }
}

/// A group or channel of the account. Private 1-1 chats are never listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatInfo {
    pub chat_id: i64,
    pub kind: ChatKind,
    pub title: String,
    pub username: Option<String>,
    /// The chat forbids saving/forwarding content: it must not be monitored.
    pub protected: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct ChatRef {
    pub chat_id: i64,
    pub kind: ChatKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Photo,
    Video,
    Document,
}

impl MediaKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Photo => "photo",
            Self::Video => "video",
            Self::Document => "document",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RemoteMedia {
    pub kind: MediaKind,
    pub mime_type: String,
    pub size: Option<u64>,
    pub file_reference: Vec<u8>,
    /// Protected or self-destructing content: recorded as skipped, never downloaded.
    pub protected: bool,
}

#[derive(Debug, Clone)]
pub struct RemoteMessage {
    pub message_id: i32,
    pub grouped_id: Option<i64>,
    pub sender_id: Option<i64>,
    /// Unix seconds.
    pub date: i64,
    pub caption: String,
    pub media: Option<RemoteMedia>,
    /// Someone reacted 👍: the team's mark for "already handled", so it is not downloaded.
    pub liked: bool,
}

/// Chunked download so large videos are never held in memory.
#[async_trait]
pub trait MediaStream: Send {
    async fn next_chunk(&mut self) -> TelegramResult<Option<Vec<u8>>>;
}

#[async_trait]
pub trait TelegramBackend: Send + Sync {
    /// `Some(user)` when the stored session is still logged in.
    async fn authorized_user(&self) -> TelegramResult<Option<TelegramUser>>;
    /// Ask Telegram to send the login code (OTP) to the phone's Telegram app / SMS.
    async fn request_code(&self, phone: &str) -> TelegramResult<()>;
    async fn sign_in(&self, code: &str) -> TelegramResult<SignInOutcome>;
    async fn check_password(&self, password: &str) -> TelegramResult<TelegramUser>;
    /// Revoke the session on Telegram's side.
    async fn sign_out(&self) -> TelegramResult<()>;
    async fn list_chats(&self) -> TelegramResult<Vec<ChatInfo>>;
    /// `0` for an empty chat.
    async fn latest_message_id(&self, chat: ChatRef) -> TelegramResult<i32>;
    /// Messages with id > `after_id`, oldest first, at most `limit` (<= 100).
    async fn messages_after(
        &self,
        chat: ChatRef,
        after_id: i32,
        limit: usize,
    ) -> TelegramResult<Vec<RemoteMessage>>;
    /// Messages with id < `before_id`, newest first, at most `limit` (<= 100).
    async fn messages_before(
        &self,
        chat: ChatRef,
        before_id: i32,
        limit: usize,
    ) -> TelegramResult<Vec<RemoteMessage>>;
    /// Fresh messages/reactions, at most 100 ids. Missing messages are omitted, never treated as liked.
    async fn messages_by_id(
        &self,
        chat: ChatRef,
        ids: &[i32],
    ) -> TelegramResult<Vec<RemoteMessage>>;
    /// Refetches the message (fresh file reference) and opens its media. Fails with `MediaLiked`
    /// when the message, or another one of its album, has been liked since it was recorded.
    async fn open_media(
        &self,
        chat: ChatRef,
        message_id: i32,
    ) -> TelegramResult<Box<dyn MediaStream>>;
    /// Reacts 👍 as the logged-in account.
    async fn like(&self, chat: ChatRef, message_id: i32) -> TelegramResult<()>;
    /// Waits for the next real-time new message and returns its chat id. Only a hint: content is
    /// always read through the checkpointed history calls above.
    async fn next_activity(&self) -> TelegramResult<i64>;
    /// Stop network tasks. Idempotent.
    async fn shutdown(&self);
}

#[async_trait]
pub trait BackendFactory: Send + Sync {
    async fn connect(
        &self,
        credentials: &Credentials,
        session: Arc<EncryptedSession>,
    ) -> TelegramResult<Arc<dyn TelegramBackend>>;
}
