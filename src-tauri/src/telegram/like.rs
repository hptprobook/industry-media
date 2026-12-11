//! 👍 on the posts whose files went to Industry: the team's mark for "already handled".
//! `liked_cleanup` then removes their local files, so an album is liked only when nothing of it
//! is still waiting.

use std::collections::HashSet;

use serde::Serialize;

use super::backend::{RemoteMessage, TelegramBackend};
use super::error::TelegramError;
use super::library::DELETED;
use super::monitor::MediaMonitor;
use super::store::{self, MonitoredChat};
use crate::audit::{self, Actor};
use crate::core::AppResult;

// Telegram albums hold at most ten messages.
const ALBUM_REACH: i32 = 9;

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct LikeReport {
    /// Posts (an album is one) that now carry a 👍.
    pub liked: usize,
    /// Why some post was left alone.
    pub notes: Vec<String>,
}

#[derive(sqlx::FromRow)]
struct Post {
    chat_id: i64,
    message_id: i32,
    grouped_id: Option<i64>,
}

enum Skip {
    Waiting(usize),
    Gone,
    Telegram(TelegramError),
}

impl From<TelegramError> for Skip {
    fn from(error: TelegramError) -> Self {
        Self::Telegram(error)
    }
}

/// Likes the posts of the order's files that Industry has approved. A failure is only reported:
/// the upload itself is already done.
pub async fn approved(monitor: &MediaMonitor, pw_order_id: &str) -> AppResult<LikeReport> {
    let Some((account, backend)) = monitor.session().await else {
        return Ok(not_connected());
    };
    let posts: Vec<Post> = sqlx::query_as(
        "SELECT DISTINCT m.chat_id, m.message_id, m.grouped_id
         FROM telegram_media m LEFT JOIN artwork_confirmations a ON a.media_id=m.id
         LEFT JOIN uploaded_media u ON u.media_id=m.id
         WHERE ((a.pw_order_id = ?1 AND a.approved_at IS NOT NULL)
            OR (u.pw_order_id = ?1 AND u.approved=1)) AND m.account_id = ?2
         ORDER BY m.chat_id, m.message_id",
    )
    .bind(pw_order_id)
    .bind(account)
    .fetch_all(&monitor.db)
    .await?;
    like_posts(monitor, backend.as_ref(), account, posts).await
}

/// Likes the post of an uploaded packaging photo once the rest of its album is uploaded too.
/// Videos are never part of packaging, so they do not hold the album back. Telegram is not asked
/// while a photo known here still waits.
pub async fn packaged(monitor: &MediaMonitor, media_id: &str) -> AppResult<LikeReport> {
    let Some((account, backend)) = monitor.session().await else {
        return Ok(not_connected());
    };
    let posts: Vec<Post> = sqlx::query_as(
        "SELECT m.chat_id, m.message_id, m.grouped_id FROM telegram_media m
         WHERE m.id = ?1 AND m.account_id = ?2 AND NOT EXISTS (
           SELECT 1 FROM telegram_media s
           WHERE s.account_id = m.account_id AND s.chat_id = m.chat_id
             AND s.grouped_id = m.grouped_id AND s.mime_type LIKE 'image/%'
             AND NOT (s.download_status = 'skipped' AND IFNULL(s.error_code, '') = ?3)
             AND NOT EXISTS (SELECT 1 FROM packaging_results p
                             WHERE p.media_id = s.id AND p.state = 'uploaded'))",
    )
    .bind(media_id)
    .bind(account)
    .bind(DELETED)
    .fetch_all(&monitor.db)
    .await?;
    like_posts(monitor, backend.as_ref(), account, posts).await
}

fn not_connected() -> LikeReport {
    LikeReport {
        liked: 0,
        notes: vec!["Chưa like: Telegram chưa kết nối".into()],
    }
}

async fn like_posts(
    monitor: &MediaMonitor,
    backend: &dyn TelegramBackend,
    account: i64,
    posts: Vec<Post>,
) -> AppResult<LikeReport> {
    let mut report = LikeReport::default();
    if let Some(wait) = monitor.paused_for() {
        report.notes.push(format!(
            "Chưa like: Telegram yêu cầu chờ {} giây",
            wait.as_secs()
        ));
        return Ok(report);
    }
    let chats = store::monitored_chats(&monitor.db, account).await?;
    let mut albums = HashSet::new();
    for post in posts {
        if let Some(album) = post.grouped_id {
            if !albums.insert((post.chat_id, album)) {
                continue;
            }
        }
        let Some(chat) = chats.iter().find(|c| c.chat_id == post.chat_id) else {
            report
                .notes
                .push("Chưa like: chat không còn được theo dõi".into());
            continue;
        };
        match like_post(monitor, backend, account, chat, &post).await? {
            Ok(()) => report.liked += 1,
            Err(Skip::Waiting(n)) => report.notes.push(format!(
                "Chưa like một nhóm ảnh: còn {n} file trong nhóm chưa upload và duyệt"
            )),
            Err(Skip::Gone) => report
                .notes
                .push("Chưa like: tin nhắn không còn trên Telegram".into()),
            Err(Skip::Telegram(error)) => {
                monitor.note_error(&error).await;
                report.notes.push(format!("Không like được: {error}"));
                // Asking again now would only make it worse.
                if matches!(
                    error,
                    TelegramError::FloodWait(_) | TelegramError::SessionRevoked
                ) {
                    break;
                }
            }
        }
    }
    Ok(report)
}

async fn like_post(
    monitor: &MediaMonitor,
    backend: &dyn TelegramBackend,
    account: i64,
    chat: &MonitoredChat,
    post: &Post,
) -> AppResult<Result<(), Skip>> {
    let reach = if post.grouped_id.is_some() {
        ALBUM_REACH
    } else {
        0
    };
    let ids: Vec<i32> = (post.message_id.saturating_sub(reach).max(1)
        ..=post.message_id.saturating_add(reach))
        .collect();
    let found = match backend.messages_by_id(chat.chat_ref(), &ids).await {
        Ok(found) => found,
        Err(error) => return Ok(Err(error.into())),
    };
    let mut members: Vec<&RemoteMessage> = found
        .iter()
        .filter(|m| {
            m.message_id == post.message_id
                || (post.grouped_id.is_some() && m.grouped_id == post.grouped_id)
        })
        .collect();
    members.sort_by_key(|m| m.message_id);
    if !members.iter().any(|m| m.message_id == post.message_id) {
        return Ok(Err(Skip::Gone));
    }
    if members.iter().any(|m| m.liked) {
        return Ok(Ok(()));
    }
    let mut waiting = 0;
    for member in members.iter().filter(|m| m.media.is_some()) {
        // Handled: approved on Industry, uploaded as a packaging photo, or deleted here by the user. A file this app never saw
        // or could not download still waits for someone.
        let handled: bool = sqlx::query_scalar(
            "SELECT EXISTS (
               SELECT 1 FROM telegram_media m
               LEFT JOIN artwork_confirmations a ON a.media_id = m.id
               LEFT JOIN uploaded_media u ON u.media_id = m.id
               LEFT JOIN packaging_results p ON p.media_id = m.id
               WHERE m.account_id = ?1 AND m.chat_id = ?2 AND m.message_id = ?3
                 AND (a.approved_at IS NOT NULL OR u.approved=1 OR p.state = 'uploaded'
                      OR (m.download_status = 'skipped' AND m.error_code = ?4)
                      OR (m.mime_type NOT LIKE 'image/%' AND EXISTS (
                            SELECT 1 FROM telegram_media s
                            JOIN packaging_results r ON r.media_id = s.id
                            WHERE s.account_id = m.account_id AND s.chat_id = m.chat_id
                              AND s.grouped_id = m.grouped_id))))",
        )
        .bind(account)
        .bind(chat.chat_id)
        .bind(member.message_id)
        .bind(DELETED)
        .fetch_one(&monitor.db)
        .await?;
        waiting += usize::from(!handled);
    }
    if waiting > 0 {
        return Ok(Err(Skip::Waiting(waiting)));
    }
    // An album shows the reaction of its first message.
    let first = members[0].message_id;
    if let Err(error) = backend.like(chat.chat_ref(), first).await {
        return Ok(Err(error.into()));
    }
    audit::record(
        &monitor.db,
        Actor::User,
        "telegram.liked",
        Some(&chat.chat_id.to_string()),
        Some(&serde_json::json!({ "messageId": first })),
    )
    .await?;
    Ok(Ok(()))
}
