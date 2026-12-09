//! Media monitor: keeps the selected chats in sync and downloads their media.
//!
//! There is a single ingestion path driven by persistent checkpoints. Real-time updates only mark a
//! chat as "has news", so live messages and messages missed while offline are handled identically
//! and a dropped update loses nothing (a periodic poll picks it up).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde::Serialize;
use sqlx::SqlitePool;
use tokio::sync::{Mutex, Notify};
use tokio::time::Instant;

use super::backend::{ChatKind, ChatRef, TelegramBackend};
use super::error::{TelegramError, TelegramResult};
use super::service::{TelegramService, TelegramState};
use super::store::{self, Cursor, MonitoredChat};
use crate::core::{AppError, AppResult};

const PAGE: usize = 100;
pub const MAX_HISTORY: u32 = 2000;
const POLL_INTERVAL: Duration = Duration::from_secs(120);
const MIN_BACKOFF: Duration = Duration::from_secs(5);
const MAX_BACKOFF: Duration = Duration::from_secs(300);

#[derive(Default)]
struct Runtime {
    /// Chats with real-time news. Bounded by the number of monitored chats.
    dirty: HashSet<i64>,
    /// FLOOD_WAIT: no Telegram calls before this instant.
    paused_until: Option<Instant>,
    last_error_code: Option<&'static str>,
    quota_exceeded: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineStatus {
    pub paused_seconds: u64,
    pub last_error_code: Option<&'static str>,
    pub quota_exceeded: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatListItem {
    /// String: Telegram ids exceed JavaScript's safe integer range.
    pub chat_id: String,
    pub kind: ChatKind,
    pub title: String,
    pub username: Option<String>,
    pub protected: bool,
    pub monitored: bool,
    pub workflow: String,
}

pub struct MediaMonitor {
    pub(super) db: SqlitePool,
    telegram: Arc<TelegramService>,
    pub(super) media_dir: PathBuf,
    quota_mb: AtomicU64,
    runtime: StdMutex<Runtime>,
    sync_signal: Notify,
    /// Wakes the job queue after download jobs were enqueued.
    queue_signal: Arc<Notify>,
    /// One sync pass at a time.
    sync_lock: Mutex<()>,
}

/// Local errors surface as a code only.
fn local(e: AppError) -> TelegramError {
    TelegramError::Internal(e.code().to_string())
}

impl MediaMonitor {
    pub fn new(
        db: SqlitePool,
        telegram: Arc<TelegramService>,
        media_dir: PathBuf,
        quota_mb: u64,
        queue_signal: Arc<Notify>,
    ) -> Self {
        Self {
            db,
            telegram,
            media_dir,
            quota_mb: AtomicU64::new(quota_mb),
            runtime: StdMutex::default(),
            sync_signal: Notify::new(),
            queue_signal,
            sync_lock: Mutex::new(()),
        }
    }

    pub fn set_quota_mb(&self, mb: u64) {
        self.quota_mb.store(mb, Ordering::Relaxed);
        self.set_quota_exceeded(false);
    }

    pub(super) fn set_quota_exceeded(&self, over: bool) {
        self.runtime.lock().unwrap().quota_exceeded = over;
    }

    /// Time left of a FLOOD_WAIT.
    pub(super) fn paused_for(&self) -> Option<Duration> {
        let until = self.runtime.lock().unwrap().paused_until?;
        Some(until.saturating_duration_since(Instant::now())).filter(|d| !d.is_zero())
    }

    #[cfg(test)]
    pub(super) fn clear_pause(&self) {
        self.runtime.lock().unwrap().paused_until = None;
    }

    pub fn quota_bytes(&self) -> u64 {
        self.quota_mb.load(Ordering::Relaxed) * 1024 * 1024
    }

    pub fn status(&self) -> EngineStatus {
        let rt = self.runtime.lock().unwrap();
        EngineStatus {
            paused_seconds: rt
                .paused_until
                .map_or(0, |t| t.saturating_duration_since(Instant::now()).as_secs()),
            last_error_code: rt.last_error_code,
            quota_exceeded: rt.quota_exceeded,
        }
    }

    /// Wake the sync worker and the queue (after the user changed something).
    pub fn wake(&self) {
        self.sync_signal.notify_one();
        self.queue_signal.notify_one();
    }

    /// The logged-in session; reconnects a stored one that is currently offline.
    pub async fn session(&self) -> Option<(i64, Arc<dyn TelegramBackend>)> {
        if let Some(s) = self.telegram.active().await {
            return Some(s);
        }
        // Nothing stored: do not touch the keychain or the network.
        if !self.telegram.has_stored_session() {
            return None;
        }
        let status = self.telegram.status().await.ok()?;
        if status.state == TelegramState::Offline {
            let _ = self.telegram.restore().await;
        }
        self.telegram.active().await
    }

    async fn require_session(&self) -> TelegramResult<(i64, Arc<dyn TelegramBackend>)> {
        self.session()
            .await
            .ok_or(TelegramError::WrongStep("chưa đăng nhập Telegram"))
    }

    /// Groups and channels of the account, flagged with whether they are monitored.
    pub async fn list_chats(&self) -> AppResult<Vec<ChatListItem>> {
        let (account, backend) = self.require_session().await?;
        let chats = backend.list_chats().await?;
        let monitored: HashSet<i64> = store::monitored_chats(&self.db, account)
            .await?
            .iter()
            .map(|c| c.chat_id)
            .collect();
        let workflows: std::collections::HashMap<i64, String> =
            store::monitored_chats(&self.db, account)
                .await?
                .into_iter()
                .map(|c| (c.chat_id, c.workflow))
                .collect();
        Ok(chats
            .into_iter()
            .map(|c| ChatListItem {
                monitored: monitored.contains(&c.chat_id),
                workflow: workflows
                    .get(&c.chat_id)
                    .cloned()
                    .unwrap_or_else(|| "media".into()),
                chat_id: c.chat_id.to_string(),
                kind: c.kind,
                title: c.title,
                username: c.username,
                protected: c.protected,
            })
            .collect())
    }

    /// Enabling requires the user's confirmation that they may use the chat's media, and only
    /// accepts a group/channel the account actually belongs to.
    pub async fn set_monitored(
        &self,
        chat_id: i64,
        monitored: bool,
        rights_confirmed: bool,
    ) -> AppResult<()> {
        let (account, backend) = self.require_session().await?;
        if !monitored {
            store::unmonitor_chat(&self.db, account, chat_id).await?;
            return Ok(());
        }
        if !rights_confirmed {
            return Err(AppError::Validation(
                "Cần xác nhận bạn có quyền sử dụng media của chat này".into(),
            ));
        }
        let chat = backend
            .list_chats()
            .await?
            .into_iter()
            .find(|c| c.chat_id == chat_id)
            .ok_or_else(|| AppError::Validation("Không tìm thấy group/channel".into()))?;
        if chat.protected {
            return Err(AppError::Validation(
                "Chat này chặn lưu/chuyển tiếp nội dung nên không được theo dõi".into(),
            ));
        }
        let latest = backend
            .latest_message_id(ChatRef {
                chat_id,
                kind: chat.kind,
            })
            .await?;
        store::monitor_chat(&self.db, account, &chat, latest).await?;
        self.wake();
        Ok(())
    }

    pub async fn sync_history(&self, chat_id: i64, count: u32) -> AppResult<()> {
        if !(1..=MAX_HISTORY).contains(&count) {
            return Err(AppError::Validation(format!(
                "Số tin lịch sử phải từ 1 đến {MAX_HISTORY}"
            )));
        }
        let (account, _) = self.require_session().await?;
        if !store::request_backfill(&self.db, account, chat_id, count).await? {
            return Err(AppError::Validation("Chat chưa được theo dõi".into()));
        }
        self.wake();
        Ok(())
    }

    /// Records what went wrong and applies the global reactions.
    pub(super) async fn note_error(&self, e: &TelegramError) {
        {
            let mut rt = self.runtime.lock().unwrap();
            rt.last_error_code = Some(e.code());
            if let TelegramError::FloodWait(secs) = e {
                rt.paused_until = Some(Instant::now() + Duration::from_secs(u64::from(*secs) + 1));
            }
        }
        if *e == TelegramError::SessionRevoked {
            self.telegram.mark_revoked().await;
        }
        tracing::warn!(code = e.code(), "telegram monitor");
    }

    async fn wait_if_paused(&self) {
        let until = self.runtime.lock().unwrap().paused_until;
        if let Some(until) = until {
            tokio::time::sleep_until(until).await;
            self.runtime.lock().unwrap().paused_until = None;
        }
    }

    /// Sync new and requested history messages of the monitored chats (`only` limits the set).
    /// Errors about a single chat are stored on it; connection-wide errors abort the pass.
    pub async fn sync_once(&self, only: Option<&HashSet<i64>>) -> TelegramResult<()> {
        let _guard = self.sync_lock.lock().await;
        let Some((account, backend)) = self.session().await else {
            return Ok(());
        };
        let chats = store::monitored_chats(&self.db, account)
            .await
            .map_err(local)?;
        for chat in chats {
            if only.is_some_and(|set| !set.contains(&chat.chat_id)) {
                continue;
            }
            match self.sync_chat(account, backend.as_ref(), &chat).await {
                Ok(()) => {}
                Err(e @ TelegramError::Rejected(_)) => {
                    store::set_chat_error(&self.db, account, chat.chat_id, e.code())
                        .await
                        .map_err(local)?;
                    tracing::warn!(code = e.code(), chat_id = chat.chat_id, "chat sync failed");
                }
                Err(e) => return Err(e),
            }
        }
        self.runtime.lock().unwrap().last_error_code = None;
        Ok(())
    }

    async fn sync_chat(
        &self,
        account: i64,
        backend: &dyn TelegramBackend,
        chat: &MonitoredChat,
    ) -> TelegramResult<()> {
        let target = chat.chat_ref();
        let mut checkpoint = i32::try_from(chat.last_message_id).unwrap_or(i32::MAX);
        loop {
            let page = backend.messages_after(target, checkpoint, PAGE).await?;
            let Some(newest) = page.iter().map(|m| m.message_id).max() else {
                break;
            };
            if newest <= checkpoint {
                break;
            }
            checkpoint = newest;
            let cursor = Cursor::Forward {
                last_message_id: newest,
            };
            if !store::ingest(&self.db, account, chat.chat_id, &page, cursor)
                .await
                .map_err(local)?
            {
                return Ok(());
            }
            self.queue_signal.notify_one();
            if page.len() < PAGE {
                break;
            }
        }

        let mut remaining = chat.backfill_remaining;
        let mut before = chat
            .backfill_before_id
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(0);
        while remaining > 0 {
            // Nothing is older than message 1.
            let page = if before > 1 {
                let want = PAGE.min(usize::try_from(remaining).unwrap_or(PAGE));
                backend.messages_before(target, before, want).await?
            } else {
                Vec::new()
            };
            match page.iter().map(|m| m.message_id).min() {
                Some(oldest) if oldest < before => {
                    before = oldest;
                    remaining = if before > 1 {
                        (remaining - page.len() as i64).max(0)
                    } else {
                        0
                    };
                }
                _ => remaining = 0, // reached the beginning of the chat
            }
            let cursor = Cursor::Backfill {
                before_id: before,
                remaining,
            };
            if !store::ingest(&self.db, account, chat.chat_id, &page, cursor)
                .await
                .map_err(local)?
            {
                return Ok(());
            }
            self.queue_signal.notify_one();
        }
        Ok(())
    }

    /// Bring media rows and download jobs in line after a restart. Run before the queue starts.
    pub async fn prepare(&self) -> AppResult<()> {
        store::reset_interrupted(&self.db).await?;
        store::reconcile_jobs(&self.db).await
    }

    /// Spawn the sync workers. They idle until a Telegram session exists.
    pub fn start(self: Arc<Self>) {
        let this = self.clone();
        tokio::spawn(async move { this.sync_loop().await });
        tokio::spawn(async move { self.activity_loop().await });
    }

    async fn sync_loop(&self) {
        let mut backoff = MIN_BACKOFF;
        let mut full_at = Instant::now(); // first pass recovers everything missed while closed
        loop {
            self.wait_if_paused().await;
            let full = Instant::now() >= full_at;
            let dirty = std::mem::take(&mut self.runtime.lock().unwrap().dirty);
            let result = if full {
                self.sync_once(None).await
            } else if dirty.is_empty() {
                Ok(())
            } else {
                self.sync_once(Some(&dirty)).await
            };
            match result {
                Ok(()) => {
                    backoff = MIN_BACKOFF;
                    if full {
                        full_at = Instant::now() + POLL_INTERVAL;
                    }
                    tokio::select! {
                        () = self.sync_signal.notified() => {
                            // A user action (history sync, new chat) asks for a full pass.
                            if self.runtime.lock().unwrap().dirty.is_empty() {
                                full_at = Instant::now();
                            }
                        }
                        () = tokio::time::sleep_until(full_at) => {}
                    }
                }
                Err(e) => {
                    self.note_error(&e).await;
                    full_at = Instant::now(); // retry everything: nothing was lost
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(MAX_BACKOFF);
                }
            }
        }
    }

    async fn activity_loop(&self) {
        loop {
            let Some((account, backend)) = self.telegram.active().await else {
                tokio::time::sleep(MIN_BACKOFF).await;
                continue;
            };
            match backend.next_activity().await {
                Ok(chat_id) => {
                    let monitored = store::monitored_chats(&self.db, account)
                        .await
                        .is_ok_and(|c| c.iter().any(|c| c.chat_id == chat_id));
                    if monitored {
                        self.runtime.lock().unwrap().dirty.insert(chat_id);
                        self.sync_signal.notify_one();
                    }
                }
                Err(e) => {
                    self.note_error(&e).await;
                    tokio::time::sleep(MIN_BACKOFF).await;
                }
            }
        }
    }
}
