use crate::core::{AppError, AppResult};
use serde::Serialize;
use sqlx::SqlitePool;
use std::collections::BTreeMap;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Photo {
    pub media_id: String,
    pub mime_type: String,
    pub download_status: String,
    pub state: String,
    pub ignored: bool,
    pub detected_code: Option<String>,
    pub manual_code: Option<String>,
    pub reason: Option<String>,
    #[serde(skip)]
    pub local_file_path: Option<String>,
    #[serde(skip)]
    pub scan_version: Option<String>,
    #[serde(skip)]
    pub last_attempt_ms: i64,
    /// Telegram album the photo belongs to; only filled by `pending`.
    #[serde(skip)]
    #[sqlx(default)]
    pub album: String,
}
impl Photo {
    pub fn code(&self) -> Option<&str> {
        self.manual_code
            .as_deref()
            .or(self.detected_code.as_deref())
    }
}
#[derive(sqlx::FromRow)]
struct Row {
    account_id: i64,
    chat_id: i64,
    grouped_id: Option<i64>,
    message_id: i64,
    chat_title: String,
    message_date: String,
    monitored: bool,
    #[sqlx(flatten)]
    photo: Photo,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Album {
    pub key: String,
    pub chat_title: String,
    pub message_date: String,
    pub monitored: bool,
    pub photos: Vec<Photo>,
}
#[derive(Serialize)]
pub struct Page {
    pub items: Vec<Album>,
    pub total: usize,
}

pub async fn albums(
    db: &SqlitePool,
    account: i64,
    filter: &str,
    limit: u32,
    offset: u32,
) -> AppResult<Page> {
    let rows:Vec<Row>=sqlx::query_as(
        "SELECT m.account_id,m.chat_id,m.grouped_id,m.message_id,c.title AS chat_title,m.message_date,(c.monitored=1 AND c.workflow='packaging') AS monitored,
           m.id AS media_id,m.mime_type,m.download_status,m.local_file_path,
           COALESCE(p.state,'pending') AS state,COALESCE(p.ignored,0) AS ignored,p.detected_code,p.manual_code,p.reason,p.scan_version,
           COALESCE(p.last_attempt_ms,0) AS last_attempt_ms
         FROM telegram_media m JOIN telegram_chats c ON c.account_id=m.account_id AND c.chat_id=m.chat_id
         LEFT JOIN packaging_results p ON p.media_id=m.id
         WHERE m.account_id=? AND (c.workflow='packaging' OR p.media_id IS NOT NULL) AND m.mime_type LIKE 'image/%'
           AND m.download_status<>'skipped'
         ORDER BY m.message_date DESC,m.message_id DESC")
        .bind(account).fetch_all(db).await?;
    let mut items: Vec<Album> = Vec::new();
    let mut indexes = BTreeMap::new();
    for row in rows {
        let key = format!(
            "{}:{}:{}",
            row.account_id,
            row.chat_id,
            row.grouped_id
                .map(|g| format!("g{g}"))
                .unwrap_or_else(|| format!("m{}", row.message_id))
        );
        let index = *indexes.entry(key.clone()).or_insert_with(|| {
            items.push(Album {
                key,
                chat_title: row.chat_title,
                message_date: row.message_date,
                monitored: row.monitored,
                photos: Vec::new(),
            });
            items.len() - 1
        });
        items[index].photos.push(row.photo);
    }
    items.retain_mut(|album| {
        album.photos.retain(|photo| match filter {
            "uploaded" => photo.state == "uploaded",
            "review" => photo.state != "uploaded" && !photo.ignored,
            "ignored" => photo.ignored,
            _ => true,
        });
        !album.photos.is_empty()
    });
    let total = items.len();
    Ok(Page {
        items: items
            .into_iter()
            .skip(offset as usize)
            .take(limit.clamp(1, 20) as usize)
            .collect(),
        total,
    })
}

pub async fn pending(db: &SqlitePool, account: i64) -> AppResult<Vec<Photo>> {
    sqlx::query("INSERT OR IGNORE INTO packaging_results(media_id)
        SELECT m.id FROM telegram_media m JOIN telegram_chats c ON c.account_id=m.account_id AND c.chat_id=m.chat_id
        WHERE m.account_id=? AND c.workflow='packaging' AND c.monitored=1
          AND m.mime_type LIKE 'image/%' AND m.download_status='completed' AND m.local_file_path IS NOT NULL")
        .bind(account).execute(db).await?;
    Ok(sqlx::query_as("SELECT m.id AS media_id,m.mime_type,m.download_status,m.local_file_path,
        p.state,p.ignored,p.detected_code,p.manual_code,p.reason,p.scan_version,p.last_attempt_ms,
        m.chat_id || ':' || COALESCE('g' || m.grouped_id,'m' || m.message_id) AS album
        FROM telegram_media m JOIN telegram_chats c ON c.account_id=m.account_id AND c.chat_id=m.chat_id
        JOIN packaging_results p ON p.media_id=m.id WHERE m.account_id=? AND c.workflow='packaging'
        AND c.monitored=1 AND m.mime_type LIKE 'image/%' AND m.download_status='completed'
        AND m.local_file_path IS NOT NULL AND p.state<>'uploaded' AND p.ignored=0 ORDER BY m.message_date,m.message_id")
        .bind(account).fetch_all(db).await?)
}

pub async fn scan_result(db: &SqlitePool, id: &str, result: Result<String, &str>) -> AppResult<()> {
    let (code, reason, state) = match result {
        Ok(c) => (Some(c), None, "ready"),
        Err(e) => (None, Some(e), "review"),
    };
    sqlx::query("UPDATE packaging_results SET detected_code=?,reason=?,state=CASE WHEN manual_code IS NULL THEN ? ELSE 'ready' END,
        scan_version=? WHERE media_id=? AND state<>'uploaded' AND ignored=0")
        .bind(code).bind(reason).bind(state).bind(super::order_id::AI_VERSION).bind(id).execute(db).await?;
    Ok(())
}

/// Lets the AI read again what the local OCR found no code on.
pub async fn reread_without_code(db: &SqlitePool) -> AppResult<()> {
    sqlx::query("UPDATE packaging_results SET scan_version=NULL WHERE scan_version=? AND detected_code IS NULL
        AND manual_code IS NULL AND state<>'uploaded' AND ignored=0")
        .bind(super::order_id::LOCAL_VERSION).execute(db).await?;
    Ok(())
}

/// The code to send a photo with, or nothing once it was skipped or uploaded.
pub async fn code_to_send(db: &SqlitePool, id: &str) -> AppResult<Option<String>> {
    let code: Option<Option<String>> = sqlx::query_scalar(
        "SELECT COALESCE(manual_code,detected_code) FROM packaging_results
         WHERE media_id=? AND state<>'uploaded' AND ignored=0",
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    Ok(code.flatten())
}

/// The order an uploaded photo went to.
pub async fn uploaded_code(db: &SqlitePool, id: &str) -> AppResult<Option<String>> {
    let code: Option<Option<String>> = sqlx::query_scalar(
        "SELECT uploaded_code FROM packaging_results WHERE media_id=? AND state='uploaded'",
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    Ok(code.flatten())
}

pub async fn hold(db: &SqlitePool, id: &str, reason: &str) -> AppResult<()> {
    sqlx::query("UPDATE packaging_results SET state='review',reason=?,last_attempt_ms=? WHERE media_id=? AND state<>'uploaded' AND ignored=0")
        .bind(reason).bind(crate::jobs::now_ms()).bind(id).execute(db).await?;
    Ok(())
}

/// A step the user can stop on its own. Uploading is the `packaging_auto_upload_enabled` setting.
#[derive(Debug, Clone, Copy, serde::Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    Download,
    Scan,
}
impl Step {
    fn key(self) -> &'static str {
        match self {
            Self::Download => "packaging:download",
            Self::Scan => "packaging:scan",
        }
    }
}

/// Why a packaging download waits while the user has downloading stopped.
pub const DOWNLOAD_STOPPED: &str = "PACKAGING_DOWNLOAD_STOPPED";

/// Kept with the job pauses so a stopped step stays stopped after a restart.
pub async fn stopped(db: &SqlitePool, step: Step) -> AppResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM job_pauses WHERE category=?)")
            .bind(step.key())
            .fetch_one(db)
            .await?,
    )
}

pub async fn set_stopped(db: &SqlitePool, step: Step, stopped: bool) -> AppResult<()> {
    let sql = if stopped {
        "INSERT INTO job_pauses (category) VALUES (?) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM job_pauses WHERE category=?"
    };
    sqlx::query(sql).bind(step.key()).execute(db).await?;
    Ok(())
}

/// Photos of the monitored packaging groups still waiting at each step.
#[derive(Debug, Default, PartialEq, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub to_download: i64,
    pub to_scan: i64,
    pub to_upload: i64,
}

pub async fn counts(db: &SqlitePool, account: i64) -> AppResult<Counts> {
    Ok(sqlx::query_as(
        "SELECT
           COALESCE(SUM(m.download_status IN ('pending','downloading')),0) AS to_download,
           COALESCE(SUM(m.download_status='completed' AND COALESCE(p.scan_version,'') NOT IN (?1,?3)),0) AS to_scan,
           COALESCE(SUM(m.download_status='completed' AND COALESCE(p.manual_code,p.detected_code) IS NOT NULL),0) AS to_upload
         FROM telegram_media m JOIN telegram_chats c ON c.account_id=m.account_id AND c.chat_id=m.chat_id
         LEFT JOIN packaging_results p ON p.media_id=m.id
         WHERE m.account_id=?2 AND c.workflow='packaging' AND c.monitored=1 AND m.mime_type LIKE 'image/%'
           AND COALESCE(p.ignored,0)=0 AND COALESCE(p.state,'pending')<>'uploaded'",
    )
    .bind(super::order_id::LOCAL_VERSION)
    .bind(account)
    .bind(super::order_id::AI_VERSION)
    .fetch_one(db)
    .await?)
}

pub async fn busy(db: &SqlitePool, account: i64) -> AppResult<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM telegram_chats WHERE account_id=?1
        AND monitored=1 AND workflow='packaging' AND backfill_remaining>0)
        OR EXISTS(SELECT 1 FROM telegram_media m JOIN telegram_chats c ON c.account_id=m.account_id AND c.chat_id=m.chat_id
        WHERE m.account_id=?1 AND c.workflow='packaging' AND c.monitored=1 AND m.mime_type LIKE 'image/%'
        AND m.download_status IN ('pending','downloading')
        AND NOT EXISTS(SELECT 1 FROM packaging_results p WHERE p.media_id=m.id AND p.ignored=1))")
        .bind(account).fetch_one(db).await?)
}

/// Only explicit files of this account and Telegram album may change. No remote mutations.
pub async fn set_ignored(
    db: &SqlitePool,
    account: i64,
    album_key: &str,
    ids: &[String],
    ignored: bool,
) -> AppResult<usize> {
    if ids.is_empty()
        || ids.len() > 10
        || ids.iter().collect::<std::collections::HashSet<_>>().len() != ids.len()
    {
        return Err(AppError::Validation("Chọn 1–10 ảnh khác nhau".into()));
    }
    let mut tx = db.begin().await?;
    for id in ids {
        let row: Option<(i64, Option<i64>, i64, String)> = sqlx::query_as(
            "SELECT m.chat_id,m.grouped_id,m.message_id,COALESCE(p.state,'pending')
             FROM telegram_media m JOIN telegram_chats c ON c.account_id=m.account_id AND c.chat_id=m.chat_id
             LEFT JOIN packaging_results p ON p.media_id=m.id
             WHERE m.id=? AND m.account_id=? AND (c.workflow='packaging' OR p.media_id IS NOT NULL)
             AND m.mime_type LIKE 'image/%' AND m.download_status<>'skipped'")
            .bind(id).bind(account).fetch_optional(&mut *tx).await?;
        let Some((chat, group, message, state)) = row else {
            return Err(AppError::Validation(
                "Ảnh không thuộc tài khoản/album đóng gói".into(),
            ));
        };
        let key = format!(
            "{account}:{chat}:{}",
            group
                .map(|g| format!("g{g}"))
                .unwrap_or_else(|| format!("m{message}"))
        );
        if key != album_key || state == "uploaded" {
            return Err(AppError::Validation(
                "Ảnh không thuộc album hoặc đã upload; tải lại danh sách".into(),
            ));
        }
        sqlx::query(
            "INSERT INTO packaging_results(media_id,ignored) VALUES(?,?)
            ON CONFLICT(media_id) DO UPDATE SET ignored=excluded.ignored,last_attempt_ms=0",
        )
        .bind(id)
        .bind(ignored)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(ids.len())
}
