//! Production backend on `grammers` (pure-Rust MTProto). Network I/O runs in a background task.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use grammers_client::client::UpdateStream;
use grammers_client::client::{LoginToken, PasswordToken, SignInError};
use grammers_client::media::Media;
use grammers_client::message::{InputReactions, Message};
use grammers_client::peer::Peer;
use grammers_client::sender::{
    ConnectionParams, NoRetries, SenderPool, SenderPoolFatHandle, UpdatesConfiguration,
};
use grammers_client::session::types::{PeerId, PeerRef};
use grammers_client::session::updates::UpdatesLike;
use grammers_client::session::Session;
use grammers_client::tl;
use grammers_client::update::Update;
use grammers_client::{Client, InvocationError};
use tokio::sync::{mpsc, watch, Mutex};
use tokio::task::JoinHandle;

use super::backend::{
    BackendFactory, ChatInfo, ChatKind, ChatRef, Credentials, MediaKind, MediaStream, RemoteMedia,
    RemoteMessage, SignInOutcome, TelegramBackend, TelegramUser,
};
use super::error::{TelegramError, TelegramResult};
use super::session::EncryptedSession;

const CALL_TIMEOUT: Duration = Duration::from_secs(30);
const CHUNK_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_DIALOGS: usize = 2000;
/// A Telegram album holds at most 10 messages.
const ALBUM_REACH: i32 = 9;

pub struct GrammersFactory;

#[async_trait]
impl BackendFactory for GrammersFactory {
    async fn connect(
        &self,
        credentials: &Credentials,
        session: Arc<EncryptedSession>,
    ) -> TelegramResult<Arc<dyn TelegramBackend>> {
        // No automatic sleeping: FLOOD_WAIT must reach the monitor, which pauses for that long.
        let params = ConnectionParams {
            retry_policy: Box::new(NoRetries),
            ..Default::default()
        };
        let pool = SenderPool::with_configuration(session.clone(), credentials.api_id, params);
        let client = Client::new(pool.handle.clone());
        let handle = pool.handle.clone();
        let runner = tokio::spawn(pool.runner.run());
        Ok(Arc::new(GrammersBackend {
            client,
            api_hash: credentials.api_hash.clone(),
            session,
            handle,
            runner: Mutex::new(Some(runner)),
            updates: Mutex::new(Updates::Idle(pool.updates)),
            closed: watch::Sender::new(false),
            login: Mutex::new(None),
            password: Mutex::new(None),
        }))
    }
}

enum Updates {
    Idle(mpsc::Receiver<UpdatesLike>),
    Streaming(Box<UpdateStream>),
    Closed,
}

pub struct GrammersBackend {
    client: Client,
    api_hash: String,
    session: Arc<EncryptedSession>,
    handle: SenderPoolFatHandle,
    runner: Mutex<Option<JoinHandle<()>>>,
    updates: Mutex<Updates>,
    closed: watch::Sender<bool>,
    login: Mutex<Option<LoginToken>>,
    password: Mutex<Option<PasswordToken>>,
}

async fn timed<T>(fut: impl Future<Output = Result<T, InvocationError>>) -> TelegramResult<T> {
    match tokio::time::timeout(CALL_TIMEOUT, fut).await {
        Ok(r) => r.map_err(map_invocation),
        Err(_) => Err(TelegramError::Network("hết thời gian chờ".into())),
    }
}

pub fn map_invocation(err: InvocationError) -> TelegramError {
    match err {
        InvocationError::Rpc(rpc) => map_rpc(&rpc.name, rpc.value, rpc.code),
        InvocationError::Io(e) => TelegramError::Network(e.kind().to_string()),
        InvocationError::Session(_) => TelegramError::SessionStorage("không ghi được phiên".into()),
        other => TelegramError::Internal(kind_only(&other)),
    }
}

/// Only the variant name is surfaced: arbitrary error text could embed request data.
fn kind_only(e: &InvocationError) -> String {
    match e {
        InvocationError::Rpc(_) => "rpc",
        InvocationError::Io(_) => "io",
        InvocationError::Session(_) => "session",
        _ => "unexpected error",
    }
    .into()
}

pub fn map_rpc(name: &str, value: Option<u32>, code: i32) -> TelegramError {
    match name {
        "FLOOD_WAIT" | "FLOOD_PREMIUM_WAIT" | "SLOWMODE_WAIT" => {
            TelegramError::FloodWait(value.unwrap_or(60))
        }
        "PHONE_NUMBER_INVALID"
        | "PHONE_NUMBER_BANNED"
        | "PHONE_NUMBER_FLOOD"
        | "PHONE_NUMBER_UNOCCUPIED" => TelegramError::InvalidPhone,
        "API_ID_INVALID" | "API_ID_PUBLISHED_FLOOD" => TelegramError::InvalidCredentials,
        "PHONE_CODE_INVALID" | "PHONE_CODE_EXPIRED" | "PHONE_CODE_EMPTY" => {
            TelegramError::InvalidCode
        }
        "PASSWORD_HASH_INVALID" => TelegramError::InvalidPassword,
        "AUTH_KEY_UNREGISTERED"
        | "SESSION_REVOKED"
        | "SESSION_EXPIRED"
        | "USER_DEACTIVATED"
        | "USER_DEACTIVATED_BAN" => TelegramError::SessionRevoked,
        _ if code == 401 => TelegramError::SessionRevoked,
        _ => TelegramError::Rejected(name.to_string()),
    }
}

fn user_of(u: &grammers_client::peer::User) -> TelegramUser {
    let first = u.first_name().unwrap_or_default();
    let last = u.last_name().unwrap_or_default();
    let name = format!("{first} {last}").trim().to_string();
    TelegramUser {
        id: u.id().bare_id().unwrap_or(0),
        display_name: if name.is_empty() {
            "(không tên)".into()
        } else {
            name
        },
        username: u.username().map(str::to_string),
        phone: u.phone().map(str::to_string),
    }
}

/// Supergroup/channel dialog ids are `-(10^12 + id)`, small groups `-id`.
const CHANNEL_ID_OFFSET: i64 = 1_000_000_000_000;

impl GrammersBackend {
    /// Access hashes live in the (encrypted) session; listing dialogs refreshes them.
    async fn peer_ref(&self, chat: ChatRef) -> TelegramResult<PeerRef> {
        let id = match chat.kind {
            ChatKind::Group => PeerId::chat(-chat.chat_id),
            ChatKind::Supergroup | ChatKind::Channel => {
                PeerId::channel(-chat.chat_id - CHANNEL_ID_OFFSET)
            }
        }
        .ok_or_else(|| TelegramError::Rejected("PEER_ID_INVALID".into()))?;
        let cached = |r| async move {
            self.session
                .peer_ref(r)
                .await
                .map_err(|_| TelegramError::SessionStorage("không đọc được phiên".into()))
        };
        if let Some(peer) = cached(id).await? {
            return Ok(peer);
        }
        self.list_chats().await?;
        cached(id)
            .await?
            .ok_or_else(|| TelegramError::Rejected("PEER_NOT_FOUND".into()))
    }
}

struct GrammersStream(grammers_client::client::DownloadIter);

#[async_trait]
impl MediaStream for GrammersStream {
    async fn next_chunk(&mut self) -> TelegramResult<Option<Vec<u8>>> {
        match tokio::time::timeout(CHUNK_TIMEOUT, self.0.next()).await {
            Ok(r) => r.map_err(map_invocation),
            Err(_) => Err(TelegramError::Network("hết thời gian chờ".into())),
        }
    }
}

fn chat_of(peer: &Peer) -> Option<ChatInfo> {
    let (kind, protected) = match peer {
        Peer::Group(g) => {
            let protected = match &g.raw {
                tl::enums::Chat::Chat(c) if c.left || c.deactivated => return None,
                tl::enums::Chat::Chat(c) => c.noforwards,
                tl::enums::Chat::Channel(c) if c.left => return None,
                tl::enums::Chat::Channel(c) => c.noforwards,
                _ => return None,
            };
            let kind = if g.is_megagroup() {
                ChatKind::Supergroup
            } else {
                ChatKind::Group
            };
            (kind, protected)
        }
        Peer::Channel(c) if !c.raw.left => (ChatKind::Channel, c.raw.noforwards),
        _ => return None,
    };
    Some(ChatInfo {
        chat_id: peer.id().bot_api_dialog_id()?,
        kind,
        title: peer.name().unwrap_or("(không tên)").to_string(),
        username: peer.username().map(str::to_string),
        protected,
    })
}

fn remote_message(m: &Message) -> RemoteMessage {
    let (date, protected) = match &m.raw {
        tl::enums::Message::Message(raw) => (i64::from(raw.date), raw.noforwards),
        tl::enums::Message::Service(raw) => (i64::from(raw.date), false),
        tl::enums::Message::Empty(_) => (0, false),
    };
    let media = m.media().and_then(remote_media).map(|mut media| {
        media.protected |= protected;
        media
    });
    RemoteMessage {
        message_id: m.id(),
        grouped_id: m.grouped_id(),
        sender_id: m.sender_id().and_then(PeerId::bot_api_dialog_id),
        date,
        // Captions are kept only for messages that carry media.
        caption: if media.is_some() {
            m.text().to_string()
        } else {
            String::new()
        },
        media,
        liked: is_liked(&m.raw),
    }
}

/// A 👍 from anyone, with or without a skin tone. Other reactions do not count.
fn is_liked(message: &tl::enums::Message) -> bool {
    let tl::enums::Message::Message(raw) = message else {
        return false;
    };
    let Some(tl::enums::MessageReactions::Reactions(reactions)) = &raw.reactions else {
        return false;
    };
    reactions.results.iter().any(|result| {
        let tl::enums::ReactionCount::Count(result) = result;
        result.count > 0
            && matches!(&result.reaction, tl::enums::Reaction::Emoji(e) if e.emoticon.starts_with('👍'))
    })
}

/// Photos and files only. Stickers, GIF animations, polls, web previews… are ignored.
fn remote_media(media: Media) -> Option<RemoteMedia> {
    match media {
        Media::Photo(photo) => {
            let Some(tl::enums::Photo::Photo(raw)) = &photo.raw.photo else {
                return None;
            };
            Some(RemoteMedia {
                kind: MediaKind::Photo,
                mime_type: "image/jpeg".into(),
                size: photo.size().map(|s| s as u64),
                file_reference: raw.file_reference.clone(),
                protected: photo.raw.ttl_seconds.is_some(),
            })
        }
        Media::Document(doc) => {
            let Some(tl::enums::Document::Document(raw)) = &doc.raw.document else {
                return None;
            };
            if doc.is_animated() {
                return None;
            }
            let is_video = raw
                .attributes
                .iter()
                .any(|a| matches!(a, tl::enums::DocumentAttribute::Video(_)));
            Some(RemoteMedia {
                kind: if is_video {
                    MediaKind::Video
                } else {
                    MediaKind::Document
                },
                mime_type: raw.mime_type.to_ascii_lowercase(),
                size: u64::try_from(raw.size).ok(),
                file_reference: raw.file_reference.clone(),
                protected: doc.raw.ttl_seconds.is_some(),
            })
        }
        _ => None,
    }
}

#[async_trait]
impl TelegramBackend for GrammersBackend {
    async fn authorized_user(&self) -> TelegramResult<Option<TelegramUser>> {
        if !timed(self.client.is_authorized()).await? {
            return Ok(None);
        }
        let me = timed(self.client.get_me()).await?;
        Ok(Some(user_of(&me)))
    }

    async fn request_code(&self, phone: &str) -> TelegramResult<()> {
        let token = timed(self.client.request_login_code(phone, &self.api_hash)).await?;
        *self.login.lock().await = Some(token);
        *self.password.lock().await = None;
        Ok(())
    }

    async fn sign_in(&self, code: &str) -> TelegramResult<SignInOutcome> {
        let guard = self.login.lock().await;
        let token = guard
            .as_ref()
            .ok_or(TelegramError::WrongStep("chưa yêu cầu mã đăng nhập"))?;
        let res = tokio::time::timeout(CALL_TIMEOUT, self.client.sign_in(token, code))
            .await
            .map_err(|_| TelegramError::Network("hết thời gian chờ".into()))?;
        drop(guard);
        match res {
            Ok(user) => {
                *self.login.lock().await = None;
                let _ = self.session.flush();
                Ok(SignInOutcome::Authorized(user_of(&user)))
            }
            Err(SignInError::PasswordRequired(pw)) => {
                let hint = pw.hint().map(str::to_string);
                *self.password.lock().await = Some(pw);
                Ok(SignInOutcome::PasswordRequired { hint })
            }
            Err(SignInError::InvalidCode) => Err(TelegramError::InvalidCode),
            Err(SignInError::SignUpRequired) => Err(TelegramError::SignUpRequired),
            Err(SignInError::InvalidPassword(_)) => Err(TelegramError::InvalidPassword),
            Err(SignInError::Other(e)) => Err(map_invocation(e)),
        }
    }

    async fn check_password(&self, password: &str) -> TelegramResult<TelegramUser> {
        let token = self
            .password
            .lock()
            .await
            .take()
            .ok_or(TelegramError::WrongStep("chưa ở bước nhập mật khẩu 2FA"))?;
        let res = tokio::time::timeout(CALL_TIMEOUT, self.client.check_password(token, password))
            .await
            .map_err(|_| TelegramError::Network("hết thời gian chờ".into()))?;
        match res {
            Ok(user) => {
                *self.login.lock().await = None;
                let _ = self.session.flush();
                Ok(user_of(&user))
            }
            Err(SignInError::InvalidPassword(next)) => {
                // Allow another attempt with the fresh token.
                *self.password.lock().await = Some(next);
                Err(TelegramError::InvalidPassword)
            }
            Err(SignInError::Other(e)) => Err(map_invocation(e)),
            Err(SignInError::InvalidCode) => Err(TelegramError::InvalidCode),
            Err(SignInError::SignUpRequired) => Err(TelegramError::SignUpRequired),
            Err(SignInError::PasswordRequired(_)) => {
                Err(TelegramError::Internal("unexpected 2FA state".into()))
            }
        }
    }

    async fn sign_out(&self) -> TelegramResult<()> {
        timed(self.client.sign_out()).await.map(|_| ())
    }

    async fn list_chats(&self) -> TelegramResult<Vec<ChatInfo>> {
        let mut dialogs = self.client.iter_dialogs();
        let mut chats = Vec::new();
        for _ in 0..MAX_DIALOGS {
            let Some(dialog) = timed(dialogs.next()).await? else {
                break;
            };
            if let Some(chat) = chat_of(dialog.peer()) {
                chats.push(chat);
            }
        }
        Ok(chats)
    }

    async fn latest_message_id(&self, chat: ChatRef) -> TelegramResult<i32> {
        let peer = self.peer_ref(chat).await?;
        let mut it = self.client.iter_messages(peer).limit(1);
        Ok(timed(it.next()).await?.map_or(0, |m| m.id()))
    }

    async fn messages_after(
        &self,
        chat: ChatRef,
        after_id: i32,
        limit: usize,
    ) -> TelegramResult<Vec<RemoteMessage>> {
        let peer = self.peer_ref(chat).await?;
        let mut it = self
            .client
            .iter_messages(peer)
            .reverse(true)
            .offset_id(after_id)
            .limit(limit.min(100));
        let mut out = Vec::new();
        while let Some(m) = timed(it.next()).await? {
            if m.id() > after_id {
                out.push(remote_message(&m));
            }
        }
        out.sort_by_key(|m| m.message_id);
        Ok(out)
    }

    async fn messages_before(
        &self,
        chat: ChatRef,
        before_id: i32,
        limit: usize,
    ) -> TelegramResult<Vec<RemoteMessage>> {
        let peer = self.peer_ref(chat).await?;
        let mut it = self
            .client
            .iter_messages(peer)
            .offset_id(before_id)
            .limit(limit.min(100));
        let mut out = Vec::new();
        while let Some(m) = timed(it.next()).await? {
            out.push(remote_message(&m));
        }
        Ok(out)
    }

    async fn messages_by_id(
        &self,
        chat: ChatRef,
        ids: &[i32],
    ) -> TelegramResult<Vec<RemoteMessage>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        if ids.len() > 100 {
            return Err(TelegramError::Internal("message batch too large".into()));
        }
        let peer = self.peer_ref(chat).await?;
        Ok(timed(self.client.get_messages_by_id(peer, ids))
            .await?
            .into_iter()
            .flatten()
            .map(|message| remote_message(&message))
            .collect())
    }

    async fn open_media(
        &self,
        chat: ChatRef,
        message_id: i32,
    ) -> TelegramResult<Box<dyn MediaStream>> {
        let peer = self.peer_ref(chat).await?;
        // The like of an album sits on one of its messages, so the neighbours are read too.
        let ids: Vec<i32> = (message_id.saturating_sub(ALBUM_REACH).max(1)
            ..=message_id.saturating_add(ALBUM_REACH))
            .collect();
        let found: Vec<Message> = timed(self.client.get_messages_by_id(peer, &ids))
            .await?
            .into_iter()
            .flatten()
            .collect();
        let message = found
            .iter()
            .find(|m| m.id() == message_id)
            .ok_or(TelegramError::MediaUnavailable)?;
        let album = message.grouped_id();
        let liked = found.iter().any(|m| {
            (m.id() == message_id || (album.is_some() && m.grouped_id() == album))
                && is_liked(&m.raw)
        });
        if liked {
            return Err(TelegramError::MediaLiked);
        }
        // Content protection may have been turned on since the message was recorded.
        if remote_message(message).media.is_none_or(|m| m.protected) {
            return Err(TelegramError::MediaUnavailable);
        }
        let media = message.media().ok_or(TelegramError::MediaUnavailable)?;
        Ok(Box::new(GrammersStream(self.client.iter_download(&media))))
    }

    async fn like(&self, chat: ChatRef, message_id: i32) -> TelegramResult<()> {
        let peer = self.peer_ref(chat).await?;
        timed(
            self.client
                .send_reactions(peer, message_id, InputReactions::emoticon("👍")),
        )
        .await?;
        Ok(())
    }

    async fn next_activity(&self) -> TelegramResult<i64> {
        let mut closed = self.closed.subscribe();
        let closed_error = || TelegramError::Network("đã ngắt kết nối".into());
        let mut guard = self.updates.lock().await;
        if matches!(*guard, Updates::Idle(_)) {
            let Updates::Idle(rx) = std::mem::replace(&mut *guard, Updates::Closed) else {
                return Err(closed_error());
            };
            let stream = self
                .client
                .stream_updates(rx, UpdatesConfiguration { catch_up: false })
                .await
                .map_err(|_| TelegramError::Internal("update stream".into()))?;
            *guard = Updates::Streaming(Box::new(stream));
        }
        let Updates::Streaming(stream) = &mut *guard else {
            return Err(closed_error());
        };
        loop {
            if *closed.borrow() {
                return Err(closed_error());
            }
            let update = tokio::select! {
                u = stream.next() => u.map_err(map_invocation)?,
                _ = closed.changed() => return Err(closed_error()),
            };
            if let Update::NewMessage(message) = update {
                if let Some(id) = message.peer_id().bot_api_dialog_id() {
                    return Ok(id);
                }
            }
        }
    }

    async fn shutdown(&self) {
        self.closed.send_replace(true);
        self.handle.quit();
        if let Some(runner) = self.runner.lock().await.take() {
            let _ = tokio::time::timeout(Duration::from_secs(5), runner).await;
        }
        if let Ok(mut updates) = self.updates.try_lock() {
            *updates = Updates::Closed;
        }
        let _ = self.session.flush();
    }
}
