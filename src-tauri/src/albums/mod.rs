//! Phase 08: downloaded media grouped the way Telegram grouped them, and which order each file is
//! given to.
//!
//! An album is read from the media rows themselves (`grouped_id`), so a late or out-of-order
//! message joins its album with nothing to repair, also after a crash. Messages sent close together
//! are never grouped. One album can hold the products of several orders, so an order is never
//! carried from one file to another: every assignment is the user's.

use std::collections::HashMap;

use serde::Serialize;
use sqlx::SqlitePool;

use crate::artwork::local_features::VERSION as MODEL_VERSION;
use crate::artwork::matching::Matching;
use crate::core::{AppError, AppResult};

#[cfg(test)]
mod tests;

/// Orders proposed under one file.
const MAX_SUGGESTIONS: usize = 3;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Assigned {
    pub sub_barcode: String,
    pub pw_order_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub needs_review: bool,
    pub detail_matches: Option<usize>,
    pub sub_barcode: String,
    /// Cosine similarity, a ranking value and not a probability.
    pub similarity: Option<f32>,
    /// Words of the order's artwork read in the file.
    pub words: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumFile {
    pub media_id: String,
    pub mime_type: String,
    pub assigned: Option<Assigned>,
    /// Empty once assigned.
    pub suggestions: Vec<Suggestion>,
    pub supplement: Option<SupplementInfo>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SupplementInfo {
    pub pw_order_id: String,
    pub state: String,
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Album {
    /// Text: a Telegram `grouped_id` does not fit a JavaScript number.
    pub key: String,
    pub chat_title: String,
    pub message_date: String,
    pub caption: String,
    /// Files of the album still to be downloaded.
    pub downloading: u32,
    pub failed: u32,
    pub files: Vec<AlbumFile>,
}

#[derive(sqlx::FromRow)]
struct Row {
    account_id: i64,
    chat_id: i64,
    grouped_id: Option<i64>,
    message_id: i64,
    id: String,
    chat_title: String,
    message_date: String,
    mime_type: String,
    caption: String,
    download_status: String,
    supplement_pw: Option<String>,
    supplement_state: Option<String>,
    supplement_error: Option<String>,
    sub_barcode: Option<String>,
    pw_order_id: Option<String>,
}

/// One page of albums, newest first, and how many there are. Skipped media (deleted, liked) are not
/// part of an album any more.
pub async fn list(db: &SqlitePool, limit: u32, offset: u32) -> AppResult<(Vec<Album>, usize)> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT m.account_id, m.chat_id, m.grouped_id, m.message_id, m.id, c.title AS chat_title,
                m.message_date, m.mime_type, m.caption, m.download_status,
                a.sub_barcode, a.pw_order_id, s.pw_order_id AS supplement_pw,s.state AS supplement_state,s.error AS supplement_error
         FROM telegram_media m
         JOIN telegram_chats c ON c.account_id = m.account_id AND c.chat_id = m.chat_id
         LEFT JOIN artwork_confirmations a ON a.media_id = m.id
         LEFT JOIN supplement_media s ON s.media_id=m.id
         WHERE m.download_status <> 'skipped' AND c.workflow='media' AND NOT EXISTS(SELECT 1 FROM packaging_results p WHERE p.media_id=m.id)
         ORDER BY m.message_date DESC, m.message_id DESC",
    )
    .fetch_all(db)
    .await?;

    let mut albums: Vec<Vec<Row>> = Vec::new();
    let mut index = HashMap::new();
    for row in rows {
        // A message outside an album is an album of one.
        let alone = row.grouped_id.is_none().then_some(row.message_id);
        let key = (row.account_id, row.chat_id, row.grouped_id, alone);
        let at = *index.entry(key).or_insert_with(|| {
            albums.push(Vec::new());
            albums.len() - 1
        });
        albums[at].push(row);
    }
    // Hide sessions without viewable files before pagination and counting. Keep pending/failed
    // rows inside nonempty albums so their download status remains visible.
    albums.retain(|rows| rows.iter().any(|row| row.download_status == "completed"));
    let total = albums.len();
    let mut page: Vec<Vec<Row>> = albums
        .into_iter()
        .skip(offset as usize)
        .take(limit.clamp(1, 20) as usize)
        .collect();

    let wanted: Vec<&str> = page
        .iter()
        .flatten()
        .filter(|r| r.sub_barcode.is_none() && r.download_status == "completed")
        .map(|r| r.id.as_str())
        .collect();
    let mut suggestions = suggest(db, &wanted).await?;

    let albums = page
        .iter_mut()
        .map(|rows| {
            rows.sort_by_key(|r| r.message_id);
            let first = &rows[0];
            let count = |status: &[&str]| {
                let n = rows
                    .iter()
                    .filter(|r| status.contains(&r.download_status.as_str()))
                    .count();
                u32::try_from(n).unwrap_or(u32::MAX)
            };
            Album {
                key: first.id.clone(),
                chat_title: first.chat_title.clone(),
                message_date: first.message_date.clone(),
                caption: rows
                    .iter()
                    .map(|r| r.caption.as_str())
                    .find(|c| !c.is_empty())
                    .unwrap_or_default()
                    .to_string(),
                downloading: count(&["pending", "downloading"]),
                failed: count(&["failed"]),
                files: rows
                    .iter()
                    .filter(|r| r.download_status == "completed")
                    .map(|r| AlbumFile {
                        media_id: r.id.clone(),
                        mime_type: r.mime_type.clone(),
                        assigned: r.sub_barcode.clone().map(|sub_barcode| Assigned {
                            sub_barcode,
                            pw_order_id: r.pw_order_id.clone(),
                        }),
                        suggestions: suggestions.remove(&r.id).unwrap_or_default(),
                        supplement: r.supplement_pw.as_ref().map(|pw| SupplementInfo {
                            pw_order_id: pw.clone(),
                            state: r.supplement_state.clone().unwrap_or_default(),
                            error: r.supplement_error.clone(),
                        }),
                    })
                    .collect(),
            }
        })
        .collect();
    Ok((albums, total))
}

/// The orders each of these files could belong to: those showing their words first, then the
/// closest looking.
async fn suggest(db: &SqlitePool, wanted: &[&str]) -> AppResult<HashMap<String, Vec<Suggestion>>> {
    let mut found: HashMap<String, Vec<Suggestion>> = HashMap::new();
    if wanted.is_empty() {
        return Ok(found);
    }
    let matching = Matching::load(db).await?;
    for order in &matching.orders {
        for ranked in matching.ranked(order) {
            let id = &ranked.media.info.id;
            if wanted.contains(&id.as_str()) {
                found.entry(id.clone()).or_default().push(Suggestion {
                    needs_review: matching.ai_note(order, id).is_some(),
                    detail_matches: ranked.detail_matches,
                    sub_barcode: order.order.sub_barcode.clone(),
                    similarity: ranked.similarity,
                    words: ranked.words,
                });
            }
        }
    }
    for order in &matching.orders {
        for ranked in matching.lettering_review(order) {
            let id = &ranked.media.info.id;
            if !wanted.contains(&id.as_str()) {
                continue;
            }
            let list = found.entry(id.clone()).or_default();
            if list
                .iter()
                .any(|s| s.sub_barcode == order.order.sub_barcode)
            {
                continue;
            }
            list.push(Suggestion {
                needs_review: true,
                detail_matches: ranked.detail_matches,
                sub_barcode: order.order.sub_barcode.clone(),
                similarity: None,
                words: Vec::new(),
            });
        }
    }
    for list in found.values_mut() {
        list.sort_by(|a, b| {
            let score = |s: &Suggestion| s.similarity.unwrap_or(f32::MIN);
            a.needs_review
                .cmp(&b.needs_review)
                .then_with(|| {
                    crate::artwork::service::evidence_strength(b.detail_matches, &b.words).cmp(
                        &crate::artwork::service::evidence_strength(a.detail_matches, &a.words),
                    )
                })
                .then(score(b).total_cmp(&score(a)))
        });
        list.truncate(MAX_SUGGESTIONS);
    }
    Ok(found)
}

/// Gives these files to one order item, replacing what they had. The rank the file held among that
/// order's suggestions is kept (none: it was not suggested), as the record of how good they are.
pub async fn assign(db: &SqlitePool, sub_barcode: &str, media_ids: &[String]) -> AppResult<()> {
    let invalid = |what: &str| AppError::Validation(what.into());
    ensure_not_supplement(db, media_ids).await?;
    let mut matching = Matching::load(db).await?;
    // Rank them as if still unanswered, or a file moving from another order is never found.
    for media in &mut matching.media {
        if media_ids.contains(&media.info.id) {
            media.info.confirmed_sub_barcode = None;
        }
    }
    let order = matching
        .orders
        .iter()
        .find(|o| o.order.sub_barcode == sub_barcode)
        .ok_or_else(|| invalid("Đơn này không còn trong danh sách"))?;
    let ranked: HashMap<&str, (u32, Option<f32>)> = matching
        .ranked(order)
        .iter()
        .map(|r| (r.media.info.id.as_str(), (r.rank, r.similarity)))
        .collect();

    let mut tx = db.begin().await?;
    crate::artwork::selection::reserve_manual(&mut tx, sub_barcode, media_ids).await?;
    for id in media_ids {
        let held = ranked.get(id.as_str());
        let written = sqlx::query(
            "INSERT OR REPLACE INTO artwork_confirmations
               (media_id, sub_barcode, rank, similarity, model_version, pw_order_id)
             SELECT id, ?2, ?3, ?4, ?5, ?6 FROM telegram_media
             WHERE id = ?1 AND download_status = 'completed' AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=telegram_media.id)",
        )
        .bind(id)
        .bind(sub_barcode)
        .bind(held.map(|h| h.0))
        .bind(held.and_then(|h| h.1))
        .bind(MODEL_VERSION)
        .bind(&order.order.pw_order_id)
        .execute(&mut *tx)
        .await?;
        if written.rows_affected() == 0 {
            return Err(invalid("Có file không còn trên máy, hãy tải lại trang"));
        }
    }
    tx.commit().await?;
    Ok(())
}

pub async fn unassign(db: &SqlitePool, media_ids: &[String]) -> AppResult<()> {
    ensure_not_supplement(db, media_ids).await?;
    let mut tx = db.begin().await?;
    for id in media_ids {
        sqlx::query("DELETE FROM artwork_confirmations WHERE media_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn ensure_not_supplement(db: &SqlitePool, ids: &[String]) -> AppResult<()> {
    let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM supplement_media WHERE media_id IN (SELECT value FROM json_each(?)))")
        .bind(serde_json::json!(ids).to_string()).fetch_one(db).await?;
    if exists {
        return Err(AppError::Validation(
            "Ảnh đang xử lý bổ sung; dùng Upload bổ sung để thử lại".into(),
        ));
    }
    Ok(())
}
