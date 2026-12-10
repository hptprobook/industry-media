//! The `download` job: fetch one media file of a monitored chat.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

use super::backend::{ChatKind, ChatRef, TelegramBackend};
use super::error::TelegramError;
use super::media_policy::{extension_for, relative_path, signature_matches, SIGNATURE_LEN};
use super::monitor::MediaMonitor;
use super::store::{self, DownloadTarget, DownloadUpdate, MAX_ATTEMPTS};
use crate::jobs::{Category, Gate, Job, JobHandler, NewJob, Outcome, Progress};
use crate::packaging::store as packaging;

const NOT_LOGGED_IN: Duration = Duration::from_secs(30);
const QUOTA_RETRY: Duration = Duration::from_secs(60);
pub const QUOTA_REASON: &str = "MEDIA_QUOTA";

/// The job for a pending media row. The idempotency key makes enqueueing it twice harmless.
pub fn download_job(
    media_id: &str,
    account: i64,
    chat_title: &str,
    message_id: i64,
    priority: i64,
    size: Option<i64>,
) -> NewJob {
    NewJob {
        category: Category::Download,
        job_type: "telegram.media_download",
        label: format!("{chat_title} · tin {message_id}"),
        payload: serde_json::json!({ "mediaId": media_id }),
        partition_key: Some(account.to_string()),
        priority,
        max_attempts: MAX_ATTEMPTS,
        // At least 10 minutes, more for large files (assumes >= 100 KB/s), at most 4 hours.
        timeout_seconds: (size.unwrap_or(0) / 100_000).clamp(600, 14_400),
        idempotency_key: format!("download:{media_id}"),
    }
}

fn media_id(job: &Job) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(&job.payload)
        .ok()?
        .get("mediaId")?
        .as_str()
        .map(str::to_string)
}

pub struct DownloadHandler {
    monitor: Arc<MediaMonitor>,
    /// Bytes promised to downloads in flight, so parallel workers cannot overshoot the quota.
    reserved: AtomicU64,
    admission: Mutex<()>,
}

struct Reservation<'a>(&'a AtomicU64, u64);

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(self.1, Ordering::SeqCst);
    }
}

/// Deletes the partial file unless the download finished, also when the future is dropped.
struct PartFile(Option<PathBuf>);

impl Drop for PartFile {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

enum Failure {
    Telegram(TelegramError),
    /// The content is not acceptable; retrying will not help.
    Rejected(&'static str),
    OverQuota,
    Disk,
}

impl From<TelegramError> for Failure {
    fn from(e: TelegramError) -> Self {
        Self::Telegram(e)
    }
}

impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        tracing::warn!(kind = %e.kind(), "media file write failed");
        Self::Disk
    }
}

fn defer(reason: &str, delay: Duration) -> Outcome {
    Outcome::Defer {
        reason: reason.into(),
        delay,
    }
}

impl DownloadHandler {
    pub fn new(monitor: Arc<MediaMonitor>) -> Self {
        Self {
            monitor,
            reserved: AtomicU64::new(0),
            admission: Mutex::new(()),
        }
    }

    async fn download(&self, job: &Job, progress: &Progress) -> Result<Outcome, String> {
        let db = &self.monitor.db;
        let local = |e: crate::core::AppError| e.code().to_string();
        let Some(id) = media_id(job) else {
            return Ok(Outcome::Fail("JOB_PAYLOAD".into()));
        };
        let Some(item) = store::download_target(db, &id).await.map_err(local)? else {
            return Ok(Outcome::Done); // the media row is gone: nothing to do
        };
        if item.download_status == "completed" {
            return Ok(Outcome::Done);
        }
        if !item.monitored {
            store::mirror_job(db, &id, "skipped", job.attempts, Some("CHAT_UNMONITORED"))
                .await
                .map_err(local)?;
            return Ok(Outcome::Done);
        }
        if item.workflow == "packaging"
            && packaging::stopped(db, packaging::Step::Download)
                .await
                .map_err(local)?
        {
            // Starting again reschedules these at once.
            return Ok(defer(
                packaging::DOWNLOAD_STOPPED,
                Duration::from_secs(24 * 3600),
            ));
        }
        if item.workflow == "packaging" && !item.mime_type.starts_with("image/") {
            store::mirror_job(
                db,
                &id,
                "skipped",
                job.attempts,
                Some("PACKAGING_PHOTOS_ONLY"),
            )
            .await
            .map_err(local)?;
            return Ok(Outcome::Done);
        }
        let session = self.monitor.session().await;
        let Some((account, backend)) = session.filter(|(a, _)| *a == item.account_id) else {
            return Ok(defer("TG_NOT_LOGGED_IN", NOT_LOGGED_IN));
        };

        let (_reservation, budget) = {
            let _admission = self.admission.lock().await;
            let used = store::used_bytes(db).await.map_err(local)?.max(0) as u64;
            let taken = used.saturating_add(self.reserved.load(Ordering::SeqCst));
            let size = item.file_size.unwrap_or(0).max(0) as u64;
            let quota = self.monitor.quota_bytes();
            let over = taken.saturating_add(size) > quota;
            self.monitor.set_quota_exceeded(over);
            if over {
                return Ok(defer(QUOTA_REASON, QUOTA_RETRY));
            }
            self.reserved.fetch_add(size, Ordering::SeqCst);
            (
                Reservation(&self.reserved, size),
                quota.saturating_sub(taken),
            )
        };

        store::mirror_job(db, &id, "downloading", job.attempts, None)
            .await
            .map_err(local)?;
        match self
            .fetch(account, backend.as_ref(), &item, budget, progress)
            .await
        {
            Ok((path, size)) => {
                store::update_download(
                    db,
                    &item.id,
                    DownloadUpdate {
                        status: "completed",
                        attempts: job.attempts,
                        error_code: None,
                        local_file_path: Some(&path),
                        file_size: Some(size),
                    },
                )
                .await
                .map_err(local)?;
                Ok(Outcome::Done)
            }
            Err(Failure::Rejected(code)) => {
                store::mirror_job(db, &item.id, "skipped", job.attempts, Some(code))
                    .await
                    .map_err(local)?;
                Ok(Outcome::Done)
            }
            Err(Failure::OverQuota) => {
                self.monitor.set_quota_exceeded(true);
                Ok(defer(QUOTA_REASON, QUOTA_RETRY))
            }
            Err(Failure::Disk) => Ok(Outcome::Fail("MEDIA_DISK".into())),
            Err(Failure::Telegram(e)) => {
                let code = e.code().to_string();
                Ok(match e {
                    // Waiting or being logged out is not the file's fault.
                    TelegramError::FloodWait(secs) => {
                        self.monitor.note_error(&e).await;
                        defer(&code, Duration::from_secs(u64::from(secs) + 1))
                    }
                    TelegramError::SessionRevoked => {
                        self.monitor.note_error(&e).await;
                        defer(&code, NOT_LOGGED_IN)
                    }
                    TelegramError::Network(_) | TelegramError::Internal(_) => {
                        self.monitor.note_error(&e).await;
                        Outcome::Retry(code)
                    }
                    _ => Outcome::Fail(code),
                })
            }
        }
    }

    /// Stream into `<name>.part`, verify, then rename. Returns the relative path and size.
    async fn fetch(
        &self,
        account: i64,
        backend: &dyn TelegramBackend,
        item: &DownloadTarget,
        budget: u64,
        progress: &Progress,
    ) -> Result<(String, i64), Failure> {
        let ext = extension_for(&item.mime_type).ok_or(Failure::Rejected("MEDIA_TYPE"))?;
        let relative = relative_path(account, item.chat_id, item.message_id, ext);
        let target = self.monitor.media_dir.join(&relative);
        let chat = ChatRef {
            chat_id: item.chat_id,
            kind: ChatKind::parse(&item.kind),
        };
        let message_id = i32::try_from(item.message_id).map_err(|_| Failure::Disk)?;
        let mut stream = match backend.open_media(chat, message_id).await {
            Err(TelegramError::MediaLiked) => return Err(Failure::Rejected("MEDIA_LIKED")),
            other => other?,
        };
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }

        let mut part = PartFile(Some(target.with_extension(format!("{ext}.part"))));
        let path = part.0.clone().ok_or(Failure::Disk)?;
        let expected = item.file_size.unwrap_or(0).max(0) as u64;
        let mut file = tokio::fs::File::create(&path).await?;
        let mut head: Vec<u8> = Vec::with_capacity(SIGNATURE_LEN);
        let mut size: u64 = 0;
        while let Some(chunk) = stream.next_chunk().await? {
            if head.len() < SIGNATURE_LEN {
                let take = chunk.len().min(SIGNATURE_LEN - head.len());
                head.extend_from_slice(&chunk[..take]);
                if head.len() == SIGNATURE_LEN && !signature_matches(&item.mime_type, &head) {
                    return Err(Failure::Rejected("MEDIA_SIGNATURE"));
                }
            }
            size += chunk.len() as u64;
            if size > budget {
                return Err(Failure::OverQuota);
            }
            file.write_all(&chunk).await?;
            if let Some(percent) = size.saturating_mul(100).checked_div(expected) {
                progress.set(u8::try_from(percent.min(99)).unwrap_or(99));
            }
        }
        if !signature_matches(&item.mime_type, &head) {
            return Err(Failure::Rejected("MEDIA_SIGNATURE"));
        }
        file.sync_all().await?;
        drop(file);
        tokio::fs::rename(&path, &target).await?;
        part.0 = None;
        Ok((
            relative.to_string_lossy().into_owned(),
            i64::try_from(size).unwrap_or(i64::MAX),
        ))
    }
}

#[async_trait]
impl JobHandler for DownloadHandler {
    fn category(&self) -> Category {
        Category::Download
    }

    /// Only the logged-in account's files, and never during a FLOOD_WAIT.
    async fn gate(&self) -> Gate {
        if self.monitor.paused_for().is_some() {
            return Gate::Closed;
        }
        match self.monitor.session().await {
            Some((account, _)) => Gate::Open(Some(account.to_string())),
            None => Gate::Closed,
        }
    }

    async fn run(&self, job: &Job, progress: &Progress) -> Outcome {
        self.download(job, progress)
            .await
            .unwrap_or_else(Outcome::Retry)
    }

    async fn state_changed(&self, job: &Job) {
        let Some(id) = media_id(job) else {
            return;
        };
        let (status, error) = match job.state.as_str() {
            "pending" => ("pending", job.last_error.as_deref()),
            "failed" => ("failed", job.last_error.as_deref()),
            "cancelled" => ("skipped", Some("JOB_CANCELLED")),
            // `running` and `completed` are written by the download itself.
            _ => return,
        };
        if let Err(e) = store::mirror_job(&self.monitor.db, &id, status, job.attempts, error).await
        {
            tracing::warn!(code = e.code(), "cannot update media status");
        }
    }
}
