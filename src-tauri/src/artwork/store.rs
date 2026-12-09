use std::collections::HashMap;

use serde::Serialize;
use sqlx::SqlitePool;

use super::local_features::VERSION as MODEL_VERSION;
use crate::core::AppResult;

#[derive(Debug, Clone, PartialEq)]
pub struct NewOrder {
    pub sub_barcode: String,
    pub pw_order_id: Option<String>,
    pub order_name: Option<String>,
    pub product_type: Option<String>,
    pub sku: Option<String>,
    /// `(kind, url)`; the only kind written is `design`.
    pub refs: Vec<(&'static str, String)>,
}

/// Replaces the queue snapshot in one transaction. Downloaded files, vectors and the orders
/// fetched by code are kept.
pub async fn replace_orders(db: &SqlitePool, orders: &[NewOrder]) -> AppResult<()> {
    let mut tx = db.begin().await?;
    sqlx::query("DELETE FROM artwork_orders WHERE pinned = 0")
        .execute(&mut *tx)
        .await?;
    for (position, order) in orders.iter().enumerate() {
        let finished: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM uploaded_orders WHERE pw_order_id=? AND finished=1)",
        )
        .bind(&order.pw_order_id)
        .fetch_one(&mut *tx)
        .await?;
        if finished {
            continue;
        }
        let position = i64::try_from(position).unwrap_or(i64::MAX);
        insert(&mut tx, order, position, false).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Lets orders uploaded from here take media again.
pub async fn reopen_orders(db: &SqlitePool, pw_order_ids: &[&str]) -> AppResult<()> {
    let mut tx = db.begin().await?;
    for pw in pw_order_ids {
        reopen(&mut tx, pw).await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn reopen(tx: &mut sqlx::SqliteConnection, pw_order_id: &str) -> AppResult<()> {
    sqlx::query("UPDATE uploaded_orders SET finished=0 WHERE pw_order_id=?")
        .bind(pw_order_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "DELETE FROM uploaded_media WHERE pw_order_id=? AND media_id IN
        (SELECT id FROM telegram_media WHERE download_status<>'completed')",
    )
    .bind(pw_order_id)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Keeps the items of one order, listed before the queue, the latest fetch first.
pub async fn pin_order(db: &SqlitePool, pw_order_id: &str, items: &[NewOrder]) -> AppResult<()> {
    let mut tx = db.begin().await?;
    // Fetching by code is an explicit request to reopen the order for new media.
    reopen(&mut tx, pw_order_id).await?;
    sqlx::query("DELETE FROM artwork_orders WHERE pinned = 1 AND pw_order_id = ?")
        .bind(pw_order_id)
        .execute(&mut *tx)
        .await?;
    let first: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MIN(position), 0) FROM artwork_orders WHERE pinned = 1",
    )
    .fetch_one(&mut *tx)
    .await?;
    let first = first.min(0) - i64::try_from(items.len()).unwrap_or(0);
    for (position, item) in (first..).zip(items) {
        insert(&mut tx, item, position, true).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn unpin_order(db: &SqlitePool, pw_order_id: &str) -> AppResult<()> {
    sqlx::query("DELETE FROM artwork_orders WHERE pinned = 1 AND pw_order_id = ?")
        .bind(pw_order_id)
        .execute(db)
        .await?;
    Ok(())
}

async fn insert(
    tx: &mut sqlx::SqliteConnection,
    order: &NewOrder,
    position: i64,
    pinned: bool,
) -> AppResult<()> {
    sqlx::query(
        "INSERT OR IGNORE INTO artwork_orders
           (sub_barcode, pw_order_id, order_name, product_type, sku, position, pinned)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&order.sub_barcode)
    .bind(&order.pw_order_id)
    .bind(&order.order_name)
    .bind(&order.product_type)
    .bind(&order.sku)
    .bind(position)
    .bind(pinned)
    .execute(&mut *tx)
    .await?;
    for (kind, url) in &order.refs {
        sqlx::query("INSERT OR IGNORE INTO artwork_refs (sub_barcode, kind, url) VALUES (?, ?, ?)")
            .bind(&order.sub_barcode)
            .bind(kind)
            .bind(url)
            .execute(&mut *tx)
            .await?;
    }
    Ok(())
}

#[derive(Debug, sqlx::FromRow)]
pub struct Wanted {
    pub url: String,
    /// Set when the file was embedded already with the current model.
    pub embedded_sha: Option<String>,
    pub cached_sha: Option<String>,
    pub text_read: bool,
}

/// Every referenced URL, most urgent order first. `unsupported` files are not retried.
pub async fn wanted(db: &SqlitePool) -> AppResult<Vec<Wanted>> {
    Ok(sqlx::query_as(
        "SELECT r.url, e.sha256 AS embedded_sha, f.sha256 AS cached_sha,
                EXISTS (SELECT 1 FROM artwork_texts t WHERE t.sha256 = f.sha256) AS text_read
         FROM artwork_refs r
         JOIN artwork_orders o ON o.sub_barcode = r.sub_barcode
         LEFT JOIN artwork_files f ON f.url = r.url
         LEFT JOIN artwork_embeddings e ON e.sha256 = f.sha256 AND e.model_version = ?
         WHERE COALESCE(f.state, '') <> 'unsupported'
         GROUP BY r.url ORDER BY MIN(o.position)",
    )
    .bind(MODEL_VERSION)
    .fetch_all(db)
    .await?)
}

fn blob<'a>(values: impl Iterator<Item = &'a f32>) -> Vec<u8> {
    values.flat_map(|v| v.to_le_bytes()).collect()
}

fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

fn split(all: &[f32], count: i64) -> Vec<Vec<f32>> {
    let size = (all.len() / (count as usize).max(1)).max(1);
    all.chunks(size).map(<[f32]>::to_vec).collect()
}

pub async fn save_ready(
    db: &SqlitePool,
    url: &str,
    sha: &str,
    views: &[Vec<f32>],
) -> AppResult<()> {
    let bytes = blob(views.iter().flatten());
    let mut tx = db.begin().await?;
    sqlx::query(
        "INSERT OR REPLACE INTO artwork_embeddings (sha256, model_version, vector, view_count)
         VALUES (?, ?, ?, ?)",
    )
    .bind(sha)
    .bind(MODEL_VERSION)
    .bind(bytes)
    .bind(i64::try_from(views.len()).unwrap_or(1))
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT OR REPLACE INTO artwork_files (url, state, sha256) VALUES (?, 'ready', ?)")
        .bind(url)
        .bind(sha)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// `state`: `failed` (tried again next sync) or `unsupported`.
pub async fn save_error(db: &SqlitePool, url: &str, state: &str, code: &str) -> AppResult<()> {
    sqlx::query("INSERT OR REPLACE INTO artwork_files (url, state, error_code) VALUES (?, ?, ?)")
        .bind(url)
        .bind(state)
        .bind(code)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct OrderRef {
    pub sub_barcode: String,
    pub pw_order_id: Option<String>,
    pub order_name: Option<String>,
    pub product_type: Option<String>,
    pub sku: Option<String>,
    /// Fetched by code, not part of the Media queue.
    pub pinned: bool,
}

/// One distinct picture and every waiting order that uses it.
pub struct Reference {
    pub sha256: String,
    /// The picture itself and, when it could be made, the design without its background.
    pub vectors: Vec<Vec<f32>>,
    /// Text read in the picture; empty when none or not read yet.
    pub text: String,
    pub orders: Vec<OrderRef>,
}

pub async fn references(db: &SqlitePool) -> AppResult<Vec<Reference>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        sha256: String,
        vector: Vec<u8>,
        view_count: i64,
        text: String,
        #[sqlx(flatten)]
        order: OrderRef,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT f.sha256, e.vector, e.view_count, COALESCE(t.text, '') AS text, o.sub_barcode, o.pw_order_id,
                o.order_name, o.product_type, o.sku, o.pinned
         FROM artwork_refs r
         JOIN artwork_orders o ON o.sub_barcode = r.sub_barcode
         JOIN artwork_files f ON f.url = r.url AND f.state = 'ready'
         JOIN artwork_embeddings e ON e.sha256 = f.sha256 AND e.model_version = ?
         LEFT JOIN artwork_texts t ON t.sha256 = f.sha256
         ORDER BY o.position",
    )
    .bind(MODEL_VERSION)
    .fetch_all(db)
    .await?;
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Reference> = Vec::new();
    for row in rows {
        let at = *index.entry(row.sha256.clone()).or_insert_with(|| {
            out.push(Reference {
                sha256: row.sha256.clone(),
                vectors: split(&floats(&row.vector), row.view_count),
                text: row.text.clone(),
                orders: Vec::new(),
            });
            out.len() - 1
        });
        let orders = &mut out[at].orders;
        if !orders
            .iter()
            .any(|o| o.sub_barcode == row.order.sub_barcode)
        {
            orders.push(row.order);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub orders: i64,
    pub orders_without_artwork: i64,
    pub pictures_ready: i64,
    pub pictures_failed: i64,
    pub pictures_unsupported: i64,
    pub pictures_waiting: i64,
    pub last_synced_at: Option<String>,
    pub confirmed: i64,
    pub confirmed_top1: i64,
    pub confirmed_top5: i64,
    pub media_total: i64,
    pub media_ready: i64,
    pub media_failed: i64,
    /// Media whose text was read, or could not be.
    pub media_read: i64,
}

pub async fn counts(db: &SqlitePool) -> AppResult<Counts> {
    Ok(sqlx::query_as(
        "WITH urls AS (
           SELECT DISTINCT r.url, f.state, e.sha256 AS embedded
           FROM artwork_refs r
           LEFT JOIN artwork_files f ON f.url = r.url
           LEFT JOIN artwork_embeddings e ON e.sha256 = f.sha256 AND e.model_version = ?1
         )
         SELECT
           (SELECT COUNT(*) FROM artwork_orders WHERE pinned = 0) AS orders,
           (SELECT COUNT(*) FROM artwork_orders o WHERE o.pinned = 0 AND NOT EXISTS
              (SELECT 1 FROM artwork_refs r WHERE r.sub_barcode = o.sub_barcode))
              AS orders_without_artwork,
           (SELECT COUNT(*) FROM urls WHERE embedded IS NOT NULL) AS pictures_ready,
           (SELECT COUNT(*) FROM urls WHERE state = 'failed') AS pictures_failed,
           (SELECT COUNT(*) FROM urls WHERE state = 'unsupported') AS pictures_unsupported,
           (SELECT COUNT(*) FROM urls WHERE state IS NULL OR (state = 'ready' AND embedded IS NULL))
              AS pictures_waiting,
           (SELECT MAX(synced_at) FROM artwork_orders WHERE pinned = 0) AS last_synced_at,
           (SELECT COUNT(*) FROM artwork_confirmations WHERE model_version = ?1) AS confirmed,
           (SELECT COUNT(*) FROM artwork_confirmations WHERE model_version = ?1 AND rank = 1)
              AS confirmed_top1,
           (SELECT COUNT(*) FROM artwork_confirmations WHERE model_version = ?1 AND rank <= 5)
              AS confirmed_top5,
           (SELECT COUNT(*) FROM telegram_media m WHERE m.download_status = 'completed' AND EXISTS (SELECT 1 FROM telegram_chats routing WHERE routing.account_id=m.account_id AND routing.chat_id=m.chat_id AND routing.workflow='media') AND NOT EXISTS(SELECT 1 FROM packaging_results pack WHERE pack.media_id=m.id) AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=m.id)
              AND m.local_file_path IS NOT NULL
              AND (m.mime_type LIKE 'image/%' OR m.mime_type LIKE 'video/%')) AS media_total,
           (SELECT COUNT(*) FROM media_embeddings x JOIN telegram_media m ON m.id = x.media_id
              WHERE m.download_status = 'completed' AND EXISTS (SELECT 1 FROM telegram_chats routing WHERE routing.account_id=m.account_id AND routing.chat_id=m.chat_id AND routing.workflow='media') AND NOT EXISTS(SELECT 1 FROM packaging_results pack WHERE pack.media_id=m.id) AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=m.id) AND x.model_version = ?1 AND x.vectors IS NOT NULL) AS media_ready,
           (SELECT COUNT(*) FROM media_embeddings x JOIN telegram_media m ON m.id = x.media_id
              WHERE m.download_status = 'completed' AND EXISTS (SELECT 1 FROM telegram_chats routing WHERE routing.account_id=m.account_id AND routing.chat_id=m.chat_id AND routing.workflow='media') AND NOT EXISTS(SELECT 1 FROM packaging_results pack WHERE pack.media_id=m.id) AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=m.id) AND x.model_version = ?1 AND x.vectors IS NULL) AS media_failed,
           (SELECT COUNT(*) FROM media_texts x JOIN telegram_media m ON m.id = x.media_id
              WHERE m.download_status = 'completed' AND EXISTS (SELECT 1 FROM telegram_chats routing WHERE routing.account_id=m.account_id AND routing.chat_id=m.chat_id AND routing.workflow='media') AND NOT EXISTS(SELECT 1 FROM packaging_results pack WHERE pack.media_id=m.id) AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=m.id)) AS media_read",
    )
    .bind(MODEL_VERSION)
    .fetch_one(db)
    .await?)
}

/// Failure codes of the pictures that could not be used, most common first.
pub async fn error_codes(db: &SqlitePool) -> AppResult<Vec<(String, i64)>> {
    Ok(sqlx::query_as(
        "SELECT f.error_code, COUNT(*) FROM artwork_files f
         WHERE f.error_code IS NOT NULL AND EXISTS (SELECT 1 FROM artwork_refs r WHERE r.url = f.url)
         GROUP BY f.error_code ORDER BY COUNT(*) DESC",
    )
    .fetch_all(db)
    .await?)
}

#[derive(Debug, sqlx::FromRow)]
pub struct UnindexedMedia {
    pub id: String,
    pub local_file_path: String,
    pub mime_type: String,
}

/// Downloaded photos and videos without vectors of the current model, newest first.
pub async fn unindexed_media(db: &SqlitePool) -> AppResult<Vec<UnindexedMedia>> {
    Ok(sqlx::query_as(
        "SELECT m.id, m.local_file_path, m.mime_type
         FROM telegram_media m
         LEFT JOIN media_embeddings e ON e.media_id = m.id AND e.model_version = ?
              AND e.vectors IS NOT NULL
         WHERE m.download_status = 'completed' AND EXISTS (SELECT 1 FROM telegram_chats routing WHERE routing.account_id=m.account_id AND routing.chat_id=m.chat_id AND routing.workflow='media') AND NOT EXISTS(SELECT 1 FROM packaging_results pack WHERE pack.media_id=m.id) AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=m.id) AND m.local_file_path IS NOT NULL
           AND (m.mime_type LIKE 'image/%' OR m.mime_type LIKE 'video/%') AND e.media_id IS NULL
         ORDER BY m.message_date DESC, m.message_id DESC",
    )
    .bind(MODEL_VERSION)
    .fetch_all(db)
    .await?)
}

/// Downloaded photos and videos whose text is not read, newest first.
pub async fn unread_media(db: &SqlitePool) -> AppResult<Vec<UnindexedMedia>> {
    Ok(sqlx::query_as(
        "SELECT m.id, m.local_file_path, m.mime_type
         FROM telegram_media m
         LEFT JOIN media_texts t ON t.media_id = m.id AND t.text IS NOT NULL
         WHERE m.download_status = 'completed' AND EXISTS (SELECT 1 FROM telegram_chats routing WHERE routing.account_id=m.account_id AND routing.chat_id=m.chat_id AND routing.workflow='media') AND NOT EXISTS(SELECT 1 FROM packaging_results pack WHERE pack.media_id=m.id) AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=m.id) AND m.local_file_path IS NOT NULL
           AND (m.mime_type LIKE 'image/%' OR m.mime_type LIKE 'video/%') AND t.media_id IS NULL
         ORDER BY m.message_date DESC, m.message_id DESC",
    )
    .fetch_all(db)
    .await?)
}

/// `Err` keeps the code; the media is tried again by the next sync.
pub async fn save_media_text(
    db: &SqlitePool,
    media_id: &str,
    result: Result<&str, &str>,
) -> AppResult<()> {
    sqlx::query(
        "INSERT OR REPLACE INTO media_texts (media_id, text, error_code)
         SELECT id, ?2, ?3 FROM telegram_media WHERE id = ?1 AND download_status = 'completed' AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=telegram_media.id)",
    )
    .bind(media_id)
    .bind(result.ok())
    .bind(result.err())
    .execute(db)
    .await?;
    Ok(())
}

pub async fn save_artwork_text(db: &SqlitePool, sha: &str, text: &str) -> AppResult<()> {
    sqlx::query("INSERT OR REPLACE INTO artwork_texts (sha256, text) VALUES (?, ?)")
        .bind(sha)
        .bind(text)
        .execute(db)
        .await?;
    Ok(())
}

/// `Err` keeps the code; the media is tried again by the next sync.
pub async fn save_media(
    db: &SqlitePool,
    media_id: &str,
    result: Result<&[Vec<f32>], &str>,
) -> AppResult<()> {
    let (vectors, frames, error) = match result {
        Ok(frames) => (Some(blob(frames.iter().flatten())), frames.len(), None),
        Err(code) => (None, 0, Some(code)),
    };
    sqlx::query(
        "INSERT OR REPLACE INTO media_embeddings
           (media_id, model_version, vectors, frame_count, error_code)
         SELECT id, ?2, ?3, ?4, ?5 FROM telegram_media
         WHERE id = ?1 AND download_status = 'completed' AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=telegram_media.id)",
    )
    .bind(media_id)
    .bind(MODEL_VERSION)
    .bind(vectors)
    .bind(i64::try_from(frames).unwrap_or(0))
    .bind(error)
    .execute(db)
    .await?;
    Ok(())
}

/// One downloaded media with what is known of it: image vectors, text, or both.
pub struct MediaVectors {
    pub info: MediaInfo,
    /// Empty until the media is embedded.
    pub frames: Vec<Vec<f32>>,
    pub text: String,
    /// Orders the user said this media does not belong to.
    pub rejected: Vec<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MediaInfo {
    pub id: String,
    pub chat_title: String,
    pub message_date: String,
    pub media_type: String,
    pub mime_type: String,
    pub caption: String,
    /// The order the user said this media belongs to.
    pub confirmed_sub_barcode: Option<String>,
}

pub async fn media_vectors(db: &SqlitePool) -> AppResult<Vec<MediaVectors>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        #[sqlx(flatten)]
        info: MediaInfo,
        vectors: Option<Vec<u8>>,
        frame_count: i64,
        text: String,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT m.id, c.title AS chat_title, m.message_date, m.media_type, m.mime_type, m.caption,
                a.sub_barcode AS confirmed_sub_barcode, e.vectors,
                COALESCE(e.frame_count, 0) AS frame_count, COALESCE(t.text, '') AS text
         FROM telegram_media m
         LEFT JOIN media_embeddings e ON e.media_id = m.id AND e.model_version = ?
         LEFT JOIN media_texts t ON t.media_id = m.id
         JOIN telegram_chats c ON c.account_id = m.account_id AND c.chat_id = m.chat_id
         LEFT JOIN artwork_confirmations a ON a.media_id = m.id
         WHERE m.download_status = 'completed' AND EXISTS (SELECT 1 FROM telegram_chats routing WHERE routing.account_id=m.account_id AND routing.chat_id=m.chat_id AND routing.workflow='media') AND NOT EXISTS(SELECT 1 FROM packaging_results pack WHERE pack.media_id=m.id) AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=m.id) AND (e.vectors IS NOT NULL OR t.text IS NOT NULL OR a.media_id IS NOT NULL)
         ORDER BY m.message_date DESC, m.message_id DESC",
    )
    .bind(MODEL_VERSION)
    .fetch_all(db)
    .await?;
    let mut rejected: std::collections::HashMap<String, Vec<String>> = Default::default();
    let pairs: Vec<(String, String)> =
        sqlx::query_as("SELECT media_id, sub_barcode FROM artwork_rejections")
            .fetch_all(db)
            .await?;
    for (media_id, sub_barcode) in pairs {
        rejected.entry(media_id).or_default().push(sub_barcode);
    }
    Ok(rows
        .into_iter()
        .map(|row| {
            let all = floats(row.vectors.as_deref().unwrap_or_default());
            MediaVectors {
                rejected: rejected.remove(&row.info.id).unwrap_or_default(),
                info: row.info,
                frames: split(&all, row.frame_count),
                text: row.text,
            }
        })
        .collect())
}

/// Every waiting order: fetched-by-code ones first, then the order of the Industry queue. Paging
/// happens after matching, which decides what goes on top.
pub async fn orders(db: &SqlitePool) -> AppResult<Vec<OrderRef>> {
    let mut orders: Vec<OrderRef> = sqlx::query_as(
        "SELECT sub_barcode, pw_order_id, order_name, product_type, sku, pinned
         FROM artwork_orders ORDER BY pinned DESC, position",
    )
    .fetch_all(db)
    .await?;
    // Queue refresh may remove the order while its manually chosen local media are still here.
    // Keep that choice visible, but outside the automatic queue; remote status is not inferred.
    let retained:Vec<OrderRef>=sqlx::query_as(
        "SELECT a.sub_barcode,MAX(a.pw_order_id) AS pw_order_id,NULL AS order_name,NULL AS product_type,NULL AS sku,1 AS pinned
         FROM artwork_confirmations a JOIN telegram_media m ON m.id=a.media_id
         WHERE m.download_status='completed' AND a.sub_barcode IS NOT NULL
         AND NOT EXISTS(SELECT 1 FROM artwork_orders o WHERE o.sub_barcode=a.sub_barcode)
         AND EXISTS(SELECT 1 FROM telegram_chats c WHERE c.account_id=m.account_id AND c.chat_id=m.chat_id AND c.workflow='media')
         AND NOT EXISTS(SELECT 1 FROM supplement_media s WHERE s.media_id=m.id)
         GROUP BY a.sub_barcode ORDER BY MAX(a.confirmed_at) DESC"
    ).fetch_all(db).await?;
    orders.extend(retained);
    Ok(orders)
}

/// Stops offering this media for this order.
pub async fn reject(db: &SqlitePool, media_id: &str, sub_barcode: &str) -> AppResult<()> {
    sqlx::query(
        "INSERT OR IGNORE INTO artwork_rejections (media_id, sub_barcode)
         SELECT id, ?2 FROM telegram_media WHERE id = ?1",
    )
    .bind(media_id)
    .bind(sub_barcode)
    .execute(db)
    .await?;
    Ok(())
}

/// Takes back every "wrong" answer of one order.
pub async fn restore_rejected(db: &SqlitePool, sub_barcode: &str) -> AppResult<()> {
    sqlx::query("DELETE FROM artwork_rejections WHERE sub_barcode = ?")
        .bind(sub_barcode)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn unconfirm(db: &SqlitePool, media_id: &str) -> AppResult<()> {
    sqlx::query("DELETE FROM artwork_confirmations WHERE media_id = ?")
        .bind(media_id)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn confirm(
    db: &SqlitePool,
    media_id: &str,
    sub_barcode: &str,
    rank: u32,
    similarity: Option<f64>,
) -> AppResult<()> {
    let mut tx = db.begin().await?;
    super::selection::lock(&mut tx).await?;
    let eligible:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM telegram_media m WHERE m.id=? AND m.download_status='completed' AND NOT EXISTS(SELECT 1 FROM supplement_media s WHERE s.media_id=m.id))")
        .bind(media_id).fetch_one(&mut *tx).await?;
    if !eligible {
        return Ok(());
    }
    super::selection::reserve_manual(&mut tx, sub_barcode, &[media_id.to_owned()]).await?;
    sqlx::query(
        "INSERT OR REPLACE INTO artwork_confirmations
           (media_id, sub_barcode, rank, similarity, model_version, pw_order_id)
         SELECT id, ?2, ?3, ?4, ?5,
                 (SELECT pw_order_id FROM artwork_orders WHERE sub_barcode = ?2)
         FROM telegram_media WHERE id = ?1 AND download_status = 'completed' AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=telegram_media.id)",
    )
    .bind(media_id)
    .bind(sub_barcode)
    .bind(rank)
    .bind(similarity)
    .bind(MODEL_VERSION)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Confirms several media for one order in one transaction. A media that already has an answer
/// keeps it: a list drawn before that answer must not move it to another order.
pub async fn confirm_all(
    db: &SqlitePool,
    sub_barcode: &str,
    picks: &[(&str, u32, Option<f64>)],
) -> AppResult<()> {
    let mut tx = db.begin().await?;
    super::selection::lock(&mut tx).await?;
    let mut ids = Vec::new();
    for &(media_id, _, _) in picks {
        let eligible:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM telegram_media m WHERE m.id=? AND m.download_status='completed' AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=m.id))")
            .bind(media_id).fetch_one(&mut *tx).await?;
        if !eligible {
            continue;
        }
        let held: Option<String> =
            sqlx::query_scalar("SELECT sub_barcode FROM artwork_confirmations WHERE media_id=?")
                .bind(media_id)
                .fetch_optional(&mut *tx)
                .await?
                .flatten();
        if held.as_deref().is_none_or(|code| code == sub_barcode) {
            ids.push(media_id.to_owned());
        }
    }
    super::selection::reserve_manual(&mut tx, sub_barcode, &ids).await?;
    for &(media_id, rank, similarity) in picks {
        sqlx::query(
            "INSERT INTO artwork_confirmations
               (media_id, sub_barcode, rank, similarity, model_version, pw_order_id)
             SELECT id, ?2, ?3, ?4, ?5,
                     (SELECT pw_order_id FROM artwork_orders WHERE sub_barcode = ?2)
             FROM telegram_media WHERE id = ?1 AND download_status = 'completed' AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=telegram_media.id)
             ON CONFLICT (media_id) DO UPDATE SET assignment_source='manual' WHERE artwork_confirmations.sub_barcode=excluded.sub_barcode",
        )
        .bind(media_id)
        .bind(sub_barcode)
        .bind(rank)
        .bind(similarity)
        .bind(MODEL_VERSION)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn order_exists(db: &SqlitePool, sub_barcode: &str) -> AppResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM artwork_orders WHERE sub_barcode = ?)")
            .bind(sub_barcode)
            .fetch_one(db)
            .await?,
    )
}
