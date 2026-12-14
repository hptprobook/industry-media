//! Holds media back until there is enough to fill the AI questions, because ViLao charges by the
//! request: matching starts at `FULL` waiting pictures, after `LONGEST`, or when the user says so.
//! The wait is kept in `app_kv`, so it goes on after a restart.

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use sqlx::SqlitePool;

use crate::core::AppResult;
use crate::jobs::{self, JobEngine};

/// Waiting pictures that are asked about at once.
pub const FULL: usize = 30;
/// Longest a picture waits for others.
const LONGEST: Duration = Duration::from_secs(10 * 60);
const CHECK_EVERY: Duration = Duration::from_secs(30);
const KEY: &str = "ai.waiting";

#[derive(Debug, Clone, Copy, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Waiting {
    pub pictures: i64,
    /// Unix milliseconds of the first picture of this wait; 0 once the user asked not to wait.
    pub since: i64,
}

pub async fn current(db: &SqlitePool) -> AppResult<Option<Waiting>> {
    Ok(sqlx::query_as(
        "SELECT json_extract(value, '$.pictures') AS pictures,
                json_extract(value, '$.since') AS since
         FROM app_kv WHERE key = ?",
    )
    .bind(KEY)
    .fetch_optional(db)
    .await?)
}

/// Records how many pictures wait and says whether to ask about them now.
pub async fn ready(db: &SqlitePool, pictures: usize) -> AppResult<bool> {
    if pictures == 0 {
        clear(db).await?;
        return Ok(false);
    }
    // An existing start time is kept, so that `ask_now` and earlier pictures are not overwritten.
    sqlx::query(
        "INSERT INTO app_kv (key, value)
         VALUES (?1, json_object('pictures', ?2, 'since', ?3))
         ON CONFLICT (key) DO UPDATE SET
           value = json_set(value, '$.pictures', ?2),
           updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
    )
    .bind(KEY)
    .bind(i64::try_from(pictures).unwrap_or(i64::MAX))
    .bind(jobs::now_ms())
    .execute(db)
    .await?;
    Ok(pictures >= FULL
        || current(db)
            .await?
            .is_some_and(|w| due(w.since, jobs::now_ms())))
}

/// Ends the wait, once its pictures were asked about.
pub async fn clear(db: &SqlitePool) -> AppResult<()> {
    sqlx::query("DELETE FROM app_kv WHERE key = ?")
        .bind(KEY)
        .execute(db)
        .await?;
    Ok(())
}

/// The next matching run does not wait.
pub async fn ask_now(db: &SqlitePool) -> AppResult<()> {
    sqlx::query("UPDATE app_kv SET value = json_set(value, '$.since', 0) WHERE key = ?")
        .bind(KEY)
        .execute(db)
        .await?;
    Ok(())
}

fn due(since: i64, now: i64) -> bool {
    now.saturating_sub(since) >= i64::try_from(LONGEST.as_millis()).unwrap_or(i64::MAX)
}

/// Queues the matching run of a wait that has lasted long enough. One run per wait, so that a
/// failing one is not repeated every check.
pub async fn watch(db: SqlitePool, jobs: Arc<JobEngine>) {
    let mut queued_for = None;
    loop {
        tokio::time::sleep(CHECK_EVERY).await;
        let queued = async {
            let Some(waiting) = current(&db).await? else {
                return AppResult::Ok(None);
            };
            if queued_for == Some(waiting.since) || !due(waiting.since, jobs::now_ms()) {
                return Ok(None);
            }
            super::sync::request_follow_up_sync(&db).await?;
            jobs.wake();
            Ok(Some(waiting.since))
        };
        match queued.await {
            Ok(Some(since)) => queued_for = Some(since),
            Ok(None) => {}
            Err(error) => tracing::warn!(code = error.code(), "waiting media were not queued"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_ends_after_the_longest_time() {
        assert!(!due(1_000, 600_999));
        assert!(due(1_000, 601_000));
        assert!(due(0, 1_800_000_000_000));
    }
}
