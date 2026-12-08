//! Daily housekeeping: drop old finished jobs and orphaned partial downloads. Media files are
//! never deleted here.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use sqlx::SqlitePool;

use super::{now_ms, store, Category, Job, JobHandler, NewJob, Outcome, Progress};

const DAY_MS: i64 = 86_400_000;
/// A download in progress keeps touching its `.part`, so an hour of silence means orphaned.
const PART_MAX_AGE: Duration = Duration::from_secs(3600);

pub struct CleanupHandler {
    pub db: SqlitePool,
    pub config_file: PathBuf,
    pub media_dir: PathBuf,
}

/// Removes `*.part` files older than `max_age` under `<media>/<account>/<chat>/`. Symlinks are not
/// followed.
pub fn remove_stale_parts(dir: &Path, max_age: Duration, depth: u8) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() && depth > 0 {
            removed += remove_stale_parts(&path, max_age, depth - 1);
        } else if kind.is_file() && path.extension().is_some_and(|e| e == "part") {
            let stale = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .is_some_and(|age| age >= max_age);
            if stale && std::fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

#[async_trait]
impl JobHandler for CleanupHandler {
    fn category(&self) -> Category {
        Category::Cleanup
    }

    async fn run(&self, _job: &Job, _progress: &Progress) -> Outcome {
        let path = self.config_file.clone();
        let media = self.media_dir.clone();
        let blocking = tokio::task::spawn_blocking(move || {
            let config = crate::config::store::load_or_init(&path);
            let parts = remove_stale_parts(&media, PART_MAX_AGE, 2);
            (config, parts)
        });
        let Ok((Ok(config), parts)) = blocking.await else {
            return Outcome::Retry("CLEANUP_IO".into());
        };
        let before = now_ms() - i64::from(config.retention_days) * DAY_MS;
        match store::purge_finished(&self.db, before).await {
            Ok(jobs) => {
                tracing::info!(jobs, parts, "cleanup finished");
                Outcome::Done
            }
            Err(e) => Outcome::Retry(e.code().into()),
        }
    }

    /// One cleanup per (UTC) day.
    async fn schedule(&self) {
        let now = now_ms();
        let job = NewJob {
            category: Category::Cleanup,
            job_type: "cleanup.daily",
            label: "Dọn dẹp hằng ngày".into(),
            payload: serde_json::json!({}),
            partition_key: None,
            priority: 0,
            max_attempts: 3,
            timeout_seconds: 600,
            idempotency_key: format!("cleanup:{}", now / DAY_MS),
        };
        let result = match self.db.acquire().await {
            Ok(mut conn) => store::enqueue(&mut conn, &job, now).await.map(|_| ()),
            Err(e) => Err(e.into()),
        };
        if let Err(e) = result {
            tracing::warn!(code = e.code(), "cannot schedule cleanup");
        }
    }
}
