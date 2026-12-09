//! SQLite persistence for monitored chats (checkpoints) and media metadata.

use std::collections::HashSet;

use serde::Serialize;
use sqlx::{Row, SqlitePool};

use super::backend::{ChatInfo, ChatKind, ChatRef, RemoteMessage};
use super::download::download_job;
use super::media_policy::extension_for;
use crate::core::AppResult;
use crate::jobs::{self, now_ms};

pub const MAX_ATTEMPTS: i64 = 5;

fn id_string<S: serde::Serializer>(v: &i64, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&v.to_string())
}

fn opt_id_string<S: serde::Serializer>(v: &Option<i64>, s: S) -> Result<S::Ok, S::Error> {
    match v {
        Some(v) => s.serialize_some(&v.to_string()),
        None => s.serialize_none(),
    }
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct MonitoredChat {
    #[serde(serialize_with = "id_string")]
    pub chat_id: i64,
    pub kind: String,
    pub title: String,
    pub username: Option<String>,
    pub workflow: String,
    pub last_message_id: i64,
    pub backfill_before_id: Option<i64>,
    pub backfill_remaining: i64,
    pub last_synced_at: Option<String>,
    pub last_error_code: Option<String>,
}

impl MonitoredChat {
    pub fn chat_ref(&self) -> ChatRef {
        ChatRef {
            chat_id: self.chat_id,
            kind: ChatKind::parse(&self.kind),
        }
    }
}

#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct MediaItem {
    pub id: String,
    #[serde(serialize_with = "id_string")]
    pub chat_id: i64,
    pub chat_title: String,
    pub message_id: i64,
    #[serde(serialize_with = "opt_id_string")]
    pub grouped_id: Option<i64>,
    #[serde(serialize_with = "opt_id_string")]
    pub sender_id: Option<i64>,
    pub message_date: String,
    pub caption: String,
    pub media_type: String,
    pub mime_type: String,
    pub file_size: Option<i64>,
    pub local_file_path: Option<String>,
    pub download_status: String,
    pub error_code: Option<String>,
}

#[derive(Debug, sqlx::FromRow)]
pub struct DownloadTarget {
    pub id: String,
    pub account_id: i64,
    pub chat_id: i64,
    pub kind: String,
    pub monitored: bool,
    pub workflow: String,
    pub message_id: i64,
    pub mime_type: String,
    pub file_size: Option<i64>,
    pub download_status: String,
}

#[derive(Debug, Default, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct MediaCounts {
    pub pending: i64,
    pub downloading: i64,
    pub completed: i64,
    pub failed: i64,
    pub skipped: i64,
    pub completed_bytes: i64,
}

const CHAT_COLUMNS: &str =
    "chat_id, kind, title, username, workflow, last_message_id, backfill_before_id, \
     backfill_remaining, last_synced_at, last_error_code";

pub async fn monitored_chats(db: &SqlitePool, account: i64) -> AppResult<Vec<MonitoredChat>> {
    let sql = format!(
        "SELECT {CHAT_COLUMNS} FROM telegram_chats WHERE account_id = ? AND monitored = 1 ORDER BY title"
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(account)
        .fetch_all(db)
        .await?)
}

/// Start (or restart) monitoring from `latest_message_id`: nothing posted before is read unless the
/// user asks for history. Calling it for an already monitored chat keeps its checkpoint.
pub async fn monitor_chat(
    db: &SqlitePool,
    account: i64,
    chat: &ChatInfo,
    latest_message_id: i32,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO telegram_chats (account_id, chat_id, kind, title, username, last_message_id)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT (account_id, chat_id) DO UPDATE SET
           kind = excluded.kind, title = excluded.title, username = excluded.username,
           last_message_id = CASE WHEN monitored = 1 THEN last_message_id ELSE excluded.last_message_id END,
           monitored = 1, last_error_code = NULL,
           updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
    )
    .bind(account)
    .bind(chat.chat_id)
    .bind(chat.kind.as_str())
    .bind(&chat.title)
    .bind(&chat.username)
    .bind(latest_message_id)
    .execute(db)
    .await?;
    Ok(())
}

/// Stops monitoring and cancels undone downloads. Downloaded files and their rows are kept.
pub async fn unmonitor_chat(db: &SqlitePool, account: i64, chat_id: i64) -> AppResult<()> {
    let mut tx = db.begin().await?;
    sqlx::query(
        "UPDATE telegram_chats SET monitored = 0, backfill_remaining = 0, backfill_before_id = NULL,
           updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE account_id = ? AND chat_id = ?",
    )
    .bind(account)
    .bind(chat_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM jobs WHERE idempotency_key IN (
           SELECT 'download:' || id FROM telegram_media WHERE account_id = ? AND chat_id = ?
             AND download_status IN ('pending', 'failed'))",
    )
    .bind(account)
    .bind(chat_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM telegram_media WHERE account_id = ? AND chat_id = ?
           AND download_status IN ('pending', 'failed')",
    )
    .bind(account)
    .bind(chat_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Request `count` messages of history older than what has been covered. `false` if not monitored.
pub async fn request_backfill(
    db: &SqlitePool,
    account: i64,
    chat_id: i64,
    count: u32,
) -> AppResult<bool> {
    let done = sqlx::query(
        "UPDATE telegram_chats SET
           backfill_before_id = COALESCE(backfill_before_id, last_message_id + 1),
           backfill_remaining = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE account_id = ? AND chat_id = ? AND monitored = 1",
    )
    .bind(count)
    .bind(account)
    .bind(chat_id)
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

pub enum Cursor {
    /// New messages: advance the checkpoint.
    Forward { last_message_id: i32 },
    /// History: move the backfill cursor down.
    Backfill { before_id: i32, remaining: i64 },
}

/// Records the media of one page, enqueues their downloads and moves the cursor **in the same
/// transaction**, so a crash can neither lose nor duplicate messages. Returns `false` (and writes nothing) if the chat is no
/// longer monitored.
pub async fn ingest(
    db: &SqlitePool,
    account: i64,
    chat_id: i64,
    messages: &[RemoteMessage],
    cursor: Cursor,
) -> AppResult<bool> {
    let mut tx = db.begin().await?;
    // New messages go ahead of history in the queue.
    let priority = match cursor {
        Cursor::Forward { .. } => 10,
        Cursor::Backfill { .. } => 0,
    };
    let update = match cursor {
        Cursor::Forward { last_message_id } => sqlx::query(
            "UPDATE telegram_chats SET last_message_id = MAX(last_message_id, ?),
               last_synced_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), last_error_code = NULL
             WHERE account_id = ? AND chat_id = ? AND monitored = 1 RETURNING title",
        )
        .bind(last_message_id),
        Cursor::Backfill {
            before_id,
            remaining,
        } => sqlx::query(
            "UPDATE telegram_chats SET backfill_before_id = ?, backfill_remaining = ?,
               last_synced_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), last_error_code = NULL
             WHERE account_id = ? AND chat_id = ? AND monitored = 1 RETURNING title",
        )
        .bind(before_id)
        .bind(remaining),
    };
    let Some(row) = update
        .bind(account)
        .bind(chat_id)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(false);
    };
    let title: String = row.get("title");
    // One like covers the whole album. An album split over two pages is caught when downloading.
    let liked_albums: HashSet<i64> = messages
        .iter()
        .filter(|m| m.liked)
        .filter_map(|m| m.grouped_id)
        .collect();
    for message in messages {
        let Some(media) = &message.media else {
            continue;
        };
        if extension_for(&media.mime_type).is_none() {
            continue;
        }
        let (status, error) = if media.protected {
            ("skipped", Some("MEDIA_PROTECTED"))
        } else if message.liked
            || message
                .grouped_id
                .is_some_and(|g| liked_albums.contains(&g))
        {
            ("skipped", Some("MEDIA_LIKED"))
        } else {
            ("pending", None)
        };
        let id = uuid::Uuid::new_v4().to_string();
        let size = media.size.and_then(|s| i64::try_from(s).ok());
        let inserted = sqlx::query(
            "INSERT INTO telegram_media (id, account_id, chat_id, message_id, grouped_id, sender_id,
               message_date, caption, media_type, mime_type, file_size, file_reference,
               download_status, error_code)
             VALUES (?, ?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%fZ', ?, 'unixepoch'), ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (account_id, chat_id, message_id) DO NOTHING",
        )
        .bind(&id)
        .bind(account)
        .bind(chat_id)
        .bind(message.message_id)
        .bind(message.grouped_id)
        .bind(message.sender_id)
        .bind(message.date)
        .bind(&message.caption)
        .bind(media.kind.as_str())
        .bind(&media.mime_type)
        .bind(size)
        .bind(&media.file_reference)
        .bind(status)
        .bind(error)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            == 1;
        if inserted && status == "pending" {
            let job = download_job(
                &id,
                account,
                &title,
                i64::from(message.message_id),
                priority,
                size,
            );
            jobs::store::enqueue(&mut tx, &job, now_ms()).await?;
        }
    }
    tx.commit().await?;
    Ok(true)
}

pub async fn set_chat_error(
    db: &SqlitePool,
    account: i64,
    chat_id: i64,
    code: &str,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE telegram_chats SET last_error_code = ? WHERE account_id = ? AND chat_id = ?",
    )
    .bind(code)
    .bind(account)
    .bind(chat_id)
    .execute(db)
    .await?;
    Ok(())
}

/// Crash recovery: a download interrupted by exit starts over.
pub async fn reset_interrupted(db: &SqlitePool) -> AppResult<u64> {
    Ok(sqlx::query(
        "UPDATE telegram_media SET download_status = 'pending' WHERE download_status = 'downloading'",
    )
    .execute(db)
    .await?
    .rows_affected())
}

/// Every undone media row has a download job, and rows agree with finished jobs. Covers media
/// recorded before the queue existed and a crash between the two updates.
pub async fn reconcile_jobs(db: &SqlitePool) -> AppResult<()> {
    let mut tx = db.begin().await?;
    let undone: Vec<(String, i64, String, i64, Option<i64>, String)> = sqlx::query_as(
        "SELECT m.id, m.account_id, c.title, m.message_id, m.file_size, m.download_status
         FROM telegram_media m
         JOIN telegram_chats c ON c.account_id = m.account_id AND c.chat_id = m.chat_id
         WHERE c.monitored = 1 AND m.download_status IN ('pending', 'failed')
           AND NOT EXISTS (SELECT 1 FROM jobs j WHERE j.idempotency_key = 'download:' || m.id)
         ORDER BY m.created_at, m.message_id",
    )
    .fetch_all(&mut *tx)
    .await?;
    for (id, account, title, message_id, size, status) in undone {
        let job = download_job(&id, account, &title, message_id, 0, size);
        jobs::store::enqueue(&mut tx, &job, now_ms()).await?;
        if status == "failed" {
            sqlx::query(
                "UPDATE jobs SET state = 'failed', last_error =
                   (SELECT error_code FROM telegram_media WHERE id = ?1)
                 WHERE idempotency_key = ?2",
            )
            .bind(&id)
            .bind(&job.idempotency_key)
            .execute(&mut *tx)
            .await?;
        }
    }
    sqlx::query(
        "UPDATE telegram_media SET
           download_status = CASE j.state WHEN 'failed' THEN 'failed' ELSE 'skipped' END,
           error_code = CASE j.state WHEN 'failed' THEN j.last_error ELSE 'JOB_CANCELLED' END
         FROM jobs j
         WHERE j.idempotency_key = 'download:' || telegram_media.id
           AND telegram_media.download_status = 'pending' AND j.state IN ('failed', 'cancelled')",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn download_target(db: &SqlitePool, id: &str) -> AppResult<Option<DownloadTarget>> {
    Ok(sqlx::query_as(
        "SELECT m.id, m.account_id, m.chat_id, c.kind, c.monitored, c.workflow, m.message_id, m.mime_type,
           m.file_size, m.download_status
         FROM telegram_media m
         JOIN telegram_chats c ON c.account_id = m.account_id AND c.chat_id = m.chat_id
         WHERE m.id = ? AND m.error_code IS NOT 'MEDIA_DELETED'",
    )
    .bind(id)
    .fetch_optional(db)
    .await?)
}

pub struct DownloadUpdate<'a> {
    pub status: &'a str,
    pub attempts: i64,
    pub error_code: Option<&'a str>,
    pub local_file_path: Option<&'a str>,
    pub file_size: Option<i64>,
}

pub async fn update_download(db: &SqlitePool, id: &str, u: DownloadUpdate<'_>) -> AppResult<()> {
    sqlx::query(
        "UPDATE telegram_media SET download_status = ?, attempts = ?, error_code = ?,
           local_file_path = COALESCE(?, local_file_path), file_size = COALESCE(?, file_size),
           updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?",
    )
    .bind(u.status)
    .bind(u.attempts)
    .bind(u.error_code)
    .bind(u.local_file_path)
    .bind(u.file_size)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

/// Mirror a job state onto its media row. A completed download is never downgraded.
pub async fn mirror_job(
    db: &SqlitePool,
    media_id: &str,
    status: &str,
    attempts: i64,
    error_code: Option<&str>,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE telegram_media SET download_status = ?, attempts = ?, error_code = ?,
           updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ? AND download_status <> 'completed'",
    )
    .bind(status)
    .bind(attempts)
    .bind(error_code)
    .bind(media_id)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn counts(db: &SqlitePool, account: i64) -> AppResult<MediaCounts> {
    Ok(sqlx::query_as(
        "SELECT
           COALESCE(SUM(download_status = 'pending'), 0) AS pending,
           COALESCE(SUM(download_status = 'downloading'), 0) AS downloading,
           COALESCE(SUM(download_status = 'completed'), 0) AS completed,
           COALESCE(SUM(download_status = 'failed'), 0) AS failed,
           COALESCE(SUM(download_status = 'skipped'), 0) AS skipped,
           COALESCE(SUM(CASE WHEN download_status = 'completed' THEN file_size END), 0) AS completed_bytes
         FROM telegram_media WHERE account_id = ? AND error_code IS NOT 'MEDIA_DELETED'",
    )
    .bind(account)
    .fetch_one(db)
    .await?)
}

/// Disk usage across all accounts (the quota is per machine).
pub async fn used_bytes(db: &SqlitePool) -> AppResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(SUM(file_size), 0) FROM telegram_media WHERE download_status = 'completed'",
    )
    .fetch_one(db)
    .await?)
}

/// Newest first, paginated. Returns the page and the total count of the filtered set.
pub async fn list_media(
    db: &SqlitePool,
    account: i64,
    chat_id: Option<i64>,
    status: Option<&str>,
    limit: u32,
    offset: u32,
) -> AppResult<(Vec<MediaItem>, i64)> {
    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM telegram_media WHERE account_id = ?1 AND error_code IS NOT 'MEDIA_DELETED'
           AND (?2 IS NULL OR chat_id = ?2) AND (?3 IS NULL OR download_status = ?3)",
    )
    .bind(account)
    .bind(chat_id)
    .bind(status)
    .fetch_one(db)
    .await?;
    let items = sqlx::query_as(
        "SELECT m.id, m.chat_id, c.title AS chat_title, m.message_id, m.grouped_id, m.sender_id,
           m.message_date, m.caption, m.media_type, m.mime_type, m.file_size, m.local_file_path,
           m.download_status, m.error_code
         FROM telegram_media m
         JOIN telegram_chats c ON c.account_id = m.account_id AND c.chat_id = m.chat_id
         WHERE m.account_id = ?1 AND (?2 IS NULL OR m.chat_id = ?2)
           AND m.error_code IS NOT 'MEDIA_DELETED'
           AND (?3 IS NULL OR m.download_status = ?3)
         ORDER BY m.message_date DESC, m.message_id DESC LIMIT ?4 OFFSET ?5",
    )
    .bind(account)
    .bind(chat_id)
    .bind(status)
    .bind(limit.clamp(1, 200))
    .bind(offset)
    .fetch_all(db)
    .await?;
    Ok((items, total))
}
