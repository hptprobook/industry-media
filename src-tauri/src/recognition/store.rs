//! SQL for scans and the barcodes found in them.

use serde::Serialize;
use sqlx::SqlitePool;

use super::engine::{Scan, ENGINE_VERSION};
use super::parser::parse;
use crate::core::AppResult;
use crate::jobs::now_ms;

pub const SUPPORTED_MIME: [&str; 4] = ["image/jpeg", "image/png", "image/webp", "image/tiff"];

#[derive(sqlx::FromRow)]
pub struct Target {
    pub mime_type: String,
    pub local_file_path: String,
}

pub async fn target(db: &SqlitePool, media_id: &str) -> AppResult<Option<Target>> {
    Ok(sqlx::query_as(
        "SELECT mime_type, local_file_path FROM telegram_media
         WHERE id = ? AND download_status = 'completed' AND local_file_path IS NOT NULL",
    )
    .bind(media_id)
    .fetch_optional(db)
    .await?)
}

/// Downloaded images with neither a scan nor a job yet: `(media id, job label)`.
pub async fn waiting(db: &SqlitePool, limit: u32) -> AppResult<Vec<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT m.id, c.title || ' · tin ' || m.message_id
         FROM telegram_media m
         JOIN telegram_chats c ON c.account_id = m.account_id AND c.chat_id = m.chat_id
         WHERE m.download_status = 'completed' AND m.mime_type LIKE 'image/%'
           AND NOT EXISTS (SELECT 1 FROM recognition_scans s WHERE s.media_id = m.id)
           AND NOT EXISTS (SELECT 1 FROM jobs j WHERE j.idempotency_key = 'recognition:' || m.id)
         ORDER BY m.message_date DESC LIMIT ?",
    )
    .bind(limit)
    .fetch_all(db)
    .await?)
}

/// Replace the result of a media file.
pub async fn save_scan(
    db: &SqlitePool,
    media_id: &str,
    scan: &Scan,
    evidence_path: Option<&str>,
) -> AppResult<()> {
    let mut tx = db.begin().await?;
    // The user may have deleted the file while it was being read.
    let deleted: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM telegram_media WHERE id = ? AND error_code = 'MEDIA_DELETED')",
    )
    .bind(media_id)
    .fetch_one(&mut *tx)
    .await?;
    if deleted {
        return Ok(());
    }
    // Cascades to the old barcodes.
    sqlx::query("DELETE FROM recognition_scans WHERE media_id = ?")
        .bind(media_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO recognition_scans (media_id, status, engine_version, barcode_count, elapsed_ms,
           width, height, incomplete, evidence_path, scanned_at)
         VALUES (?, 'completed', ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(media_id)
    .bind(ENGINE_VERSION)
    .bind(i64::try_from(scan.barcodes.len()).unwrap_or(i64::MAX))
    .bind(i64::try_from(scan.elapsed.as_millis()).unwrap_or(i64::MAX))
    .bind(scan.width)
    .bind(scan.height)
    .bind(scan.incomplete)
    .bind(evidence_path)
    .bind(now_ms())
    .execute(&mut *tx)
    .await?;
    for barcode in &scan.barcodes {
        sqlx::query(
            "INSERT INTO recognition_barcodes (media_id, raw_value, format, kind, x, y, width, height)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(media_id)
        .bind(&barcode.raw_value)
        .bind(barcode.format)
        .bind(parse(&barcode.raw_value, barcode.format).as_str())
        .bind(barcode.rect.x)
        .bind(barcode.rect.y)
        .bind(barcode.rect.width)
        .bind(barcode.rect.height)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// A picture that was not read. Never replaces a successful scan.
pub async fn save_unscanned(
    db: &SqlitePool,
    media_id: &str,
    status: &str,
    error_code: &str,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO recognition_scans (media_id, status, engine_version, error_code, scanned_at)
         SELECT id, ?2, ?3, ?4, ?5 FROM telegram_media WHERE id = ?1 AND error_code IS NOT 'MEDIA_DELETED'
         ON CONFLICT (media_id) DO UPDATE SET status = excluded.status,
           error_code = excluded.error_code, scanned_at = excluded.scanned_at
         WHERE recognition_scans.status <> 'completed'",
    )
    .bind(media_id)
    .bind(status)
    .bind(ENGINE_VERSION)
    .bind(error_code)
    .bind(now_ms())
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub waiting: i64,
    pub scanned: i64,
    pub with_barcode: i64,
    pub multiple: i64,
    pub failed: i64,
    /// Measured on this machine over completed scans.
    pub average_ms: Option<i64>,
    pub max_ms: Option<i64>,
}

pub async fn overview(db: &SqlitePool) -> AppResult<Overview> {
    Ok(sqlx::query_as(
        "SELECT
           (SELECT COUNT(*) FROM telegram_media m
             WHERE m.download_status = 'completed' AND m.mime_type LIKE 'image/%'
               AND NOT EXISTS (SELECT 1 FROM recognition_scans s WHERE s.media_id = m.id)) AS waiting,
           COALESCE(SUM(status = 'completed'), 0) AS scanned,
           COALESCE(SUM(barcode_count > 0), 0) AS with_barcode,
           COALESCE(SUM(barcode_count > 1), 0) AS multiple,
           COALESCE(SUM(status <> 'completed'), 0) AS failed,
           CAST(AVG(elapsed_ms) AS INTEGER) AS average_ms,
           MAX(elapsed_ms) AS max_ms
         FROM recognition_scans",
    )
    .fetch_one(db)
    .await?)
}

#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct FoundBarcode {
    #[serde(skip)]
    pub media_id: String,
    pub raw_value: String,
    pub format: String,
    pub kind: String,
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ScanRow {
    pub media_id: String,
    pub chat_title: String,
    /// A string: Telegram ids may exceed the JavaScript safe integer range.
    pub message_id: String,
    pub message_date: String,
    pub status: String,
    pub engine_version: String,
    pub barcode_count: i64,
    pub elapsed_ms: Option<i64>,
    pub incomplete: bool,
    pub has_evidence: bool,
    pub error_code: Option<String>,
    #[sqlx(skip)]
    pub barcodes: Vec<FoundBarcode>,
}

/// `filter`: `all`, `found`, `none`, `multiple` or `failed` (validated by the command).
pub async fn list(
    db: &SqlitePool,
    filter: &str,
    limit: u32,
    offset: u32,
) -> AppResult<(Vec<ScanRow>, i64)> {
    const FILTER: &str = "(?1 = 'all'
        OR (?1 = 'found' AND s.barcode_count > 0)
        OR (?1 = 'none' AND s.status = 'completed' AND s.barcode_count = 0)
        OR (?1 = 'multiple' AND s.barcode_count > 1)
        OR (?1 = 'failed' AND s.status <> 'completed'))";
    let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM recognition_scans s WHERE {FILTER}"
    )))
    .bind(filter)
    .fetch_one(db)
    .await?;
    let mut rows: Vec<ScanRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT s.media_id, c.title AS chat_title, CAST(m.message_id AS TEXT) AS message_id,
           m.message_date, s.status, s.engine_version, s.barcode_count,
           s.elapsed_ms, s.incomplete, s.evidence_path IS NOT NULL AS has_evidence, s.error_code
         FROM recognition_scans s
         JOIN telegram_media m ON m.id = s.media_id
         JOIN telegram_chats c ON c.account_id = m.account_id AND c.chat_id = m.chat_id
         WHERE {FILTER}
         ORDER BY m.message_date DESC, m.message_id DESC LIMIT ?2 OFFSET ?3"
    )))
    .bind(filter)
    .bind(limit.clamp(1, 100))
    .bind(offset)
    .fetch_all(db)
    .await?;
    for row in &mut rows {
        row.barcodes =
            sqlx::query_as("SELECT * FROM recognition_barcodes WHERE media_id = ? ORDER BY y, x")
                .bind(&row.media_id)
                .fetch_all(db)
                .await?;
    }
    Ok((rows, total))
}

pub async fn evidence_path(db: &SqlitePool, media_id: &str) -> AppResult<Option<String>> {
    Ok(sqlx::query_scalar::<_, Option<String>>(
        "SELECT evidence_path FROM recognition_scans WHERE media_id = ?",
    )
    .bind(media_id)
    .fetch_optional(db)
    .await?
    .flatten())
}
