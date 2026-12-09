use crate::core::AppResult;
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
    pub detected_code: Option<String>,
    pub manual_code: Option<String>,
    pub reason: Option<String>,
    #[serde(skip)]
    pub local_file_path: Option<String>,
    #[serde(skip)]
    pub scan_version: Option<String>,
    #[serde(skip)]
    pub last_attempt_ms: i64,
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
           COALESCE(p.state,'pending') AS state,p.detected_code,p.manual_code,p.reason,p.scan_version,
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
    items.retain(|a| match filter {
        "uploaded" => a.photos.iter().all(|p| p.state == "uploaded"),
        "review" => a.photos.iter().any(|p| p.state != "uploaded"),
        _ => true,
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
        p.state,p.detected_code,p.manual_code,p.reason,p.scan_version,p.last_attempt_ms
        FROM telegram_media m JOIN telegram_chats c ON c.account_id=m.account_id AND c.chat_id=m.chat_id
        JOIN packaging_results p ON p.media_id=m.id WHERE m.account_id=? AND c.workflow='packaging'
        AND c.monitored=1 AND m.mime_type LIKE 'image/%' AND m.download_status='completed'
        AND m.local_file_path IS NOT NULL AND p.state<>'uploaded' ORDER BY m.message_date,m.message_id")
        .bind(account).fetch_all(db).await?)
}

pub async fn scan_result(db: &SqlitePool, id: &str, result: Result<String, &str>) -> AppResult<()> {
    let (code, reason, state) = match result {
        Ok(c) => (Some(c), None, "ready"),
        Err(e) => (None, Some(e), "review"),
    };
    sqlx::query("UPDATE packaging_results SET detected_code=?,reason=?,state=CASE WHEN manual_code IS NULL THEN ? ELSE 'ready' END,
        scan_version=? WHERE media_id=? AND state<>'uploaded'")
        .bind(code).bind(reason).bind(state).bind(super::order_id::VERSION).bind(id).execute(db).await?;
    Ok(())
}

pub async fn hold(db: &SqlitePool, id: &str, reason: &str) -> AppResult<()> {
    sqlx::query("UPDATE packaging_results SET state='review',reason=?,last_attempt_ms=? WHERE media_id=? AND state<>'uploaded'")
        .bind(reason).bind(crate::jobs::now_ms()).bind(id).execute(db).await?;
    Ok(())
}

pub async fn busy(db: &SqlitePool, account: i64) -> AppResult<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM telegram_chats WHERE account_id=?1
        AND monitored=1 AND workflow='packaging' AND backfill_remaining>0)
        OR EXISTS(SELECT 1 FROM telegram_media m JOIN telegram_chats c ON c.account_id=m.account_id AND c.chat_id=m.chat_id
        WHERE m.account_id=?1 AND c.workflow='packaging' AND c.monitored=1 AND m.mime_type LIKE 'image/%'
        AND m.download_status IN ('pending','downloading'))")
        .bind(account).fetch_one(db).await?)
}
