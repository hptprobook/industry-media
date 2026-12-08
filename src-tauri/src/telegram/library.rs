//! The user's library of downloaded photos and videos: listing and deleting.
//!
//! Deleting removes the files on this machine only; nothing is sent to Telegram. The media row
//! stays, marked [`DELETED`], so a later history sync does not download the same message again.

use std::path::Path;

use serde::Serialize;
use sqlx::SqlitePool;

use crate::core::AppResult;
use crate::storage::safe_join;

/// `error_code` of a media row the user deleted (`download_status` is `skipped`).
pub const DELETED: &str = "MEDIA_DELETED";
pub const UPLOADED: &str = "MEDIA_UPLOADED";

/// What the library shows. `kind` is `all`, `image` or `video`.
const SHOWN: &str = "m.download_status = 'completed' AND m.local_file_path IS NOT NULL
     AND (?1 = 'all' OR m.mime_type LIKE ?1 || '/%')";

#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItem {
    pub id: String,
    pub chat_title: String,
    pub message_date: String,
    pub mime_type: String,
    pub file_size: Option<i64>,
    pub caption: String,
    /// The order the user said this media belongs to.
    pub confirmed: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryPage {
    pub items: Vec<LibraryItem>,
    pub total: i64,
    pub total_bytes: i64,
}

pub async fn list(db: &SqlitePool, kind: &str, limit: u32, offset: u32) -> AppResult<LibraryPage> {
    let (total, total_bytes): (i64, i64) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*), COALESCE(SUM(m.file_size), 0) FROM telegram_media m WHERE {SHOWN}"
    )))
    .bind(kind)
    .fetch_one(db)
    .await?;
    let items = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT m.id, c.title AS chat_title, m.message_date, m.mime_type, m.file_size, m.caption,
                EXISTS (SELECT 1 FROM artwork_confirmations a
                        WHERE a.media_id = m.id AND a.sub_barcode IS NOT NULL) AS confirmed
         FROM telegram_media m
         JOIN telegram_chats c ON c.account_id = m.account_id AND c.chat_id = m.chat_id
         WHERE {SHOWN}
         ORDER BY m.message_date DESC, m.message_id DESC LIMIT ?2 OFFSET ?3"
    )))
    .bind(kind)
    .bind(limit.clamp(1, 96))
    .bind(offset)
    .fetch_all(db)
    .await?;
    Ok(LibraryPage {
        items,
        total,
        total_bytes,
    })
}

/// Every id of the filter, for "select all".
pub async fn ids(db: &SqlitePool, kind: &str) -> AppResult<Vec<String>> {
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT m.id FROM telegram_media m WHERE {SHOWN}
         ORDER BY m.message_date DESC, m.message_id DESC"
    )))
    .bind(kind)
    .fetch_all(db)
    .await?)
}

/// `(relative file path, mime type)` of a downloaded media.
pub async fn file_of(db: &SqlitePool, id: &str) -> AppResult<Option<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT local_file_path, mime_type FROM telegram_media
         WHERE id = ? AND download_status = 'completed' AND local_file_path IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(db)
    .await?)
}

/// A file that is already gone counts as removed.
async fn remove(path: &Path) -> bool {
    match tokio::fs::remove_file(path).await {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Err(e) => {
            tracing::warn!(kind = %e.kind(), "cannot delete media file");
            false
        }
    }
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Deleted {
    pub deleted: u32,
    /// Files the system refused to remove; their rows are unchanged.
    pub failed: u32,
}

pub struct Dirs<'a> {
    pub media: &'a Path,
    pub evidence: &'a Path,
    /// Cached JPEG previews, by media id.
    pub thumbnail: &'a (dyn Fn(&str) -> std::path::PathBuf + Sync),
}

/// Ids that are unknown or not downloaded are ignored. The file goes first: if the app stops
/// half way, the row is still listed and deleting it again finishes the job.
pub async fn delete(db: &SqlitePool, dirs: &Dirs<'_>, ids: &[String]) -> AppResult<Deleted> {
    delete_marked(db, dirs, ids, DELETED).await
}

pub(crate) async fn delete_uploaded(
    db: &SqlitePool,
    dirs: &Dirs<'_>,
    ids: &[String],
) -> AppResult<Deleted> {
    delete_marked(db, dirs, ids, UPLOADED).await
}

async fn delete_marked(
    db: &SqlitePool,
    dirs: &Dirs<'_>,
    ids: &[String],
    reason: &str,
) -> AppResult<Deleted> {
    let mut result = Deleted::default();
    for id in ids {
        let Some((relative, _)) = file_of(db, id).await? else {
            continue;
        };
        if !remove(&safe_join(dirs.media, &relative)?).await {
            result.failed += 1;
            continue;
        }
        let evidence: Option<String> = sqlx::query_scalar(
            "SELECT evidence_path FROM recognition_scans
             WHERE media_id = ? AND evidence_path IS NOT NULL",
        )
        .bind(id)
        .fetch_optional(db)
        .await?;
        if let Some(path) = evidence.and_then(|e| safe_join(dirs.evidence, &e).ok()) {
            remove(&path).await;
        }
        let thumbnail = (dirs.thumbnail)(id);
        remove(&thumbnail).await;
        if let Some(cache) = thumbnail.parent() {
            crate::artwork::detail_cache::remove_media(cache, id).await;
        }
        forget(db, id, reason).await?;
        result.deleted += 1;
    }
    Ok(result)
}

/// Marks the row deleted and drops everything derived from the file.
async fn forget(db: &SqlitePool, id: &str, reason: &str) -> AppResult<()> {
    let mut tx = db.begin().await?;
    sqlx::query(
        "UPDATE telegram_media SET download_status = 'skipped', error_code = ?,
           local_file_path = NULL, file_size = NULL,
           updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?",
    )
    .bind(reason)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    for sql in [
        "DELETE FROM recognition_scans WHERE media_id = ?1",
        "DELETE FROM media_embeddings WHERE media_id = ?1",
        "DELETE FROM artwork_pair_scores WHERE media_id = ?1",
        "DELETE FROM media_texts WHERE media_id = ?1",
        "DELETE FROM artwork_confirmations WHERE media_id = ?1",
        "DELETE FROM jobs WHERE idempotency_key IN ('download:' || ?1, 'recognition:' || ?1)",
    ] {
        sqlx::query(sql).bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}
