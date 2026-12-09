//! Rechecks downloaded media for the team's 👍 mark, including likes added while offline.
//! Runs independently of history/downloads; only reads selected chats of the active account.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::error::{TelegramError, TelegramResult};
use super::library::{self, Deleted, Dirs};
use super::monitor::MediaMonitor;
use super::store;
use crate::audit::{self, Actor};
use crate::core::AppError;

const INTERVAL: Duration = Duration::from_secs(120);
const BATCH: usize = 100;
// Same album neighbourhood as open_media: Telegram albums contain at most ten items.
const ALBUM_REACH: i32 = 9;
const REQUEST_GAP: Duration = Duration::from_millis(300);

#[derive(sqlx::FromRow)]
struct Candidate {
    id: String,
    message_id: i32,
    grouped_id: Option<i64>,
}

fn local(error: AppError) -> TelegramError {
    TelegramError::Internal(error.code().into())
}

/// Missing messages and failed requests never count as likes. A like on a sibling applies to
/// every downloaded item of that album, even if the sibling was never downloaded here.
pub(super) async fn run_once(monitor: &MediaMonitor, cache: &Path) -> TelegramResult<Deleted> {
    let mut total = Deleted::default();
    if monitor.paused_for().is_some() {
        return Ok(total);
    }
    let Some((account, backend)) = monitor.session().await else {
        return Ok(total);
    };
    let chats = store::monitored_chats(&monitor.db, account)
        .await
        .map_err(local)?;
    'chats: for chat in chats.into_iter().filter(|c| c.workflow == "media") {
        let candidates: Vec<Candidate> = sqlx::query_as(
            "SELECT id, message_id, grouped_id FROM telegram_media
             WHERE account_id = ? AND chat_id = ? AND download_status = 'completed'
               AND NOT EXISTS(SELECT 1 FROM packaging_results p WHERE p.media_id=telegram_media.id) AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=telegram_media.id)
               AND local_file_path IS NOT NULL
               AND (mime_type LIKE 'image/%' OR mime_type LIKE 'video/%')
             ORDER BY message_id",
        )
        .bind(account)
        .bind(chat.chat_id)
        .fetch_all(&monitor.db)
        .await
        .map_err(AppError::from)
        .map_err(local)?;
        let mut ids = BTreeSet::new();
        for candidate in &candidates {
            ids.insert(candidate.message_id);
            if candidate.grouped_id.is_some() {
                ids.extend(
                    candidate.message_id.saturating_sub(ALBUM_REACH).max(1)
                        ..=candidate.message_id.saturating_add(ALBUM_REACH),
                );
            }
        }
        let ids: Vec<_> = ids.into_iter().collect();
        let mut liked = HashSet::new();
        let mut albums = HashSet::new();
        for batch in ids.chunks(BATCH) {
            if monitor.paused_for().is_some() {
                return Ok(total);
            }
            // Stop this pass if the account logged out/changed while network work was pending.
            if !monitor.session().await.is_some_and(|(id, _)| id == account) {
                return Ok(total);
            }
            let messages = match backend.messages_by_id(chat.chat_ref(), batch).await {
                Ok(messages) => messages,
                Err(error @ TelegramError::Rejected(_)) => {
                    store::set_chat_error(&monitor.db, account, chat.chat_id, error.code())
                        .await
                        .map_err(local)?;
                    tracing::warn!(code = error.code(), "liked media chat check failed");
                    continue 'chats;
                }
                Err(error) => return Err(error),
            };
            for message in messages {
                if message.liked {
                    liked.insert(message.message_id);
                    albums.extend(message.grouped_id);
                }
            }
            tokio::time::sleep(REQUEST_GAP).await;
        }
        let selected: Vec<_> = candidates
            .into_iter()
            .filter(|m| {
                liked.contains(&m.message_id) || m.grouped_id.is_some_and(|id| albums.contains(&id))
            })
            .map(|m| m.id)
            .collect();
        if selected.is_empty() {
            continue;
        }
        if !monitor.session().await.is_some_and(|(id, _)| id == account) {
            return Ok(total);
        }
        // A user may have stopped monitoring while this chat was being checked.
        let still_monitored = store::monitored_chats(&monitor.db, account)
            .await
            .map_err(local)?
            .iter()
            .any(|c| c.chat_id == chat.chat_id);
        if !still_monitored {
            continue;
        }
        let thumbnail = |id: &str| crate::artwork::sync::media_thumb_path(cache, id);
        let dirs = Dirs {
            media: &monitor.media_dir,
            thumbnail: &thumbnail,
        };
        let result = library::delete(&monitor.db, &dirs, &selected)
            .await
            .map_err(local)?;
        total.deleted += result.deleted;
        total.failed += result.failed;
        if result.deleted > 0 {
            monitor.set_quota_exceeded(false);
        }
        audit::record(
            &monitor.db,
            Actor::System,
            "media.liked_cleanup",
            Some(&chat.chat_id.to_string()),
            Some(&serde_json::json!({ "deleted": result.deleted, "failed": result.failed })),
        )
        .await
        .map_err(local)?;
        tracing::info!(
            deleted = result.deleted,
            failed = result.failed,
            "liked media cleanup"
        );
    }
    Ok(total)
}

pub fn start(
    monitor: Arc<MediaMonitor>,
    cache: PathBuf,
    refresh: crate::artwork::refresh::QueueRefresh,
) {
    tokio::spawn(async move {
        loop {
            let (orders, liked) = tokio::join!(refresh.run_once(), run_once(&monitor, &cache),);
            if let Err(error) = orders {
                tracing::warn!(code = error.code(), "pending media refresh failed");
            }
            if let Err(error) = liked {
                // Includes the shared FLOOD_WAIT/session-revoked handling used by downloads.
                monitor.note_error(&error).await;
            }
            tokio::time::sleep(INTERVAL).await;
        }
    });
}
