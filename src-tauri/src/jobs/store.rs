//! SQL of the queue. Every state change is a single statement (or transaction), and results of a
//! worker are accepted only while it still owns the job (`worker_id` + `running`).

use serde::Serialize;
use sqlx::{SqliteConnection, SqlitePool};

use super::Category;
use crate::core::AppResult;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub category: String,
    #[sqlx(rename = "type")]
    pub job_type: String,
    pub label: String,
    /// Internal; never sent to the UI.
    #[serde(skip)]
    pub payload: String,
    #[serde(skip)]
    pub partition_key: Option<String>,
    pub priority: i64,
    pub state: String,
    pub attempts: i64,
    pub max_attempts: i64,
    pub timeout_seconds: i64,
    pub progress: i64,
    pub scheduled_at: i64,
    #[serde(skip)]
    pub locked_at: Option<i64>,
    #[serde(skip)]
    pub lease_until: Option<i64>,
    #[serde(skip)]
    pub worker_id: Option<String>,
    pub last_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(skip)]
    pub idempotency_key: String,
    /// The step a running job reported (`Progress::step`); not stored.
    #[sqlx(skip)]
    pub step: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewJob {
    pub category: Category,
    pub job_type: &'static str,
    pub label: String,
    pub payload: serde_json::Value,
    pub partition_key: Option<String>,
    pub priority: i64,
    pub max_attempts: i64,
    pub timeout_seconds: i64,
    pub idempotency_key: String,
}

/// Insert unless a job with the same idempotency key exists. Takes a connection so callers can
/// enqueue inside the transaction that creates the work.
pub async fn enqueue(conn: &mut SqliteConnection, job: &NewJob, now: i64) -> AppResult<bool> {
    let done = sqlx::query(
        "INSERT INTO jobs (id, category, type, label, payload, partition_key, priority, max_attempts,
           timeout_seconds, scheduled_at, created_at, updated_at, idempotency_key)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, ?10, ?11)
         ON CONFLICT (idempotency_key) DO NOTHING",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(job.category.as_str())
    .bind(job.job_type)
    .bind(&job.label)
    .bind(job.payload.to_string())
    .bind(&job.partition_key)
    .bind(job.priority)
    .bind(job.max_attempts)
    .bind(job.timeout_seconds)
    .bind(now)
    .bind(&job.idempotency_key)
    .execute(conn)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Whether a job could be claimed now (cheap pre-check before asking the handler's gate).
pub async fn has_due(db: &SqlitePool, category: Category, now: i64) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM jobs WHERE category = ?1 AND state = 'pending' AND scheduled_at <= ?2)
           AND NOT EXISTS (SELECT 1 FROM job_pauses WHERE category = ?1)",
    )
    .bind(category.as_str())
    .bind(now)
    .fetch_one(db)
    .await?)
}

/// Atomically take the most urgent due job. SQLite serialises writers, so two callers can never
/// receive the same row.
pub async fn claim(
    db: &SqlitePool,
    category: Category,
    partition: Option<&str>,
    worker_id: &str,
    lease_ms: i64,
    now: i64,
) -> AppResult<Option<Job>> {
    Ok(sqlx::query_as(
        "UPDATE jobs SET state = 'running', attempts = attempts + 1, worker_id = ?1,
           locked_at = ?2, lease_until = ?2 + ?3, progress = 0, updated_at = ?2
         WHERE id = (
           SELECT id FROM jobs
           WHERE category = ?4 AND state = 'pending' AND scheduled_at <= ?2
             AND (?5 IS NULL OR partition_key = ?5)
             AND NOT EXISTS (SELECT 1 FROM job_pauses WHERE category = ?4)
           ORDER BY priority DESC, scheduled_at, created_at, rowid LIMIT 1)
         RETURNING *",
    )
    .bind(worker_id)
    .bind(now)
    .bind(lease_ms)
    .bind(category.as_str())
    .bind(partition)
    .fetch_optional(db)
    .await?)
}

/// Renew the lease and store progress. `false`: the worker no longer owns the job.
pub async fn heartbeat(
    db: &SqlitePool,
    job: &Job,
    progress: u8,
    lease_ms: i64,
    now: i64,
) -> AppResult<bool> {
    let done = sqlx::query(
        "UPDATE jobs SET lease_until = ?1 + ?2, progress = ?3, updated_at = ?1
         WHERE id = ?4 AND worker_id = ?5 AND state = 'running'",
    )
    .bind(now)
    .bind(lease_ms)
    .bind(i64::from(progress.min(100)))
    .bind(&job.id)
    .bind(&job.worker_id)
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

pub enum Finish<'a> {
    Completed,
    Failed(&'a str),
    /// Counts as a used attempt; runs again at `at`.
    Retry {
        error: &'a str,
        at: i64,
    },
    /// Not the job's fault: the attempt is given back.
    Defer {
        reason: Option<&'a str>,
        at: i64,
    },
}

/// `None`: the job was cancelled or reclaimed meanwhile, the result is discarded.
pub async fn finish(
    db: &SqlitePool,
    job: &Job,
    finish: Finish<'_>,
    now: i64,
) -> AppResult<Option<Job>> {
    let (state, error, at, refund, done) = match finish {
        Finish::Completed => ("completed", None, now, 0, true),
        Finish::Failed(e) => ("failed", Some(e), now, 0, false),
        Finish::Retry { error, at } => ("pending", Some(error), at, 0, false),
        Finish::Defer { reason, at } => ("pending", reason, at, 1, false),
    };
    Ok(sqlx::query_as(
        "UPDATE jobs SET state = ?1, last_error = ?2, scheduled_at = ?3,
           attempts = MAX(attempts - ?4, 0), progress = CASE WHEN ?5 THEN 100 ELSE 0 END,
           worker_id = NULL, locked_at = NULL, lease_until = NULL, updated_at = ?6
         WHERE id = ?7 AND worker_id = ?8 AND state = 'running'
         RETURNING *",
    )
    .bind(state)
    .bind(error)
    .bind(at)
    .bind(refund)
    .bind(done)
    .bind(now)
    .bind(&job.id)
    .bind(&job.worker_id)
    .fetch_optional(db)
    .await?)
}

/// Take back `running` jobs whose lease ended before `expired_before` (`i64::MAX` at startup: the
/// previous process is gone). `active` are the ids this process is still executing.
pub async fn recover(
    db: &SqlitePool,
    expired_before: i64,
    active: &[String],
    now: i64,
) -> AppResult<Vec<Job>> {
    let active = serde_json::Value::from(active.to_vec()).to_string();
    Ok(sqlx::query_as(
        "UPDATE jobs SET
           state = CASE WHEN attempts >= max_attempts THEN 'failed' ELSE 'pending' END,
           last_error = 'JOB_INTERRUPTED', scheduled_at = ?1, progress = 0,
           worker_id = NULL, locked_at = NULL, lease_until = NULL, updated_at = ?1
         WHERE state = 'running' AND COALESCE(lease_until, 0) < ?2
           AND id NOT IN (SELECT value FROM json_each(?3))
         RETURNING *",
    )
    .bind(now)
    .bind(expired_before)
    .bind(active)
    .fetch_all(db)
    .await?)
}

pub async fn cancel(db: &SqlitePool, id: &str, now: i64) -> AppResult<Option<Job>> {
    Ok(sqlx::query_as(
        "UPDATE jobs SET state = 'cancelled', progress = 0, worker_id = NULL, locked_at = NULL,
           lease_until = NULL, updated_at = ?1
         WHERE id = ?2 AND state IN ('pending', 'running', 'failed')
         RETURNING *",
    )
    .bind(now)
    .bind(id)
    .fetch_optional(db)
    .await?)
}

/// Manual retry of one failed/cancelled job.
pub async fn retry(db: &SqlitePool, id: &str, now: i64) -> AppResult<Option<Job>> {
    Ok(sqlx::query_as(
        "UPDATE jobs SET state = 'pending', attempts = 0, last_error = NULL, scheduled_at = ?1,
           updated_at = ?1
         WHERE id = ?2 AND state IN ('failed', 'cancelled')
         RETURNING *",
    )
    .bind(now)
    .bind(id)
    .fetch_optional(db)
    .await?)
}

pub async fn retry_failed(
    db: &SqlitePool,
    category: Option<Category>,
    partition: Option<&str>,
    now: i64,
) -> AppResult<Vec<Job>> {
    Ok(sqlx::query_as(
        "UPDATE jobs SET state = 'pending', attempts = 0, last_error = NULL, scheduled_at = ?1,
           updated_at = ?1
         WHERE state = 'failed' AND (?2 IS NULL OR category = ?2)
           AND (?3 IS NULL OR partition_key = ?3)
         RETURNING *",
    )
    .bind(now)
    .bind(category.map(Category::as_str))
    .bind(partition)
    .fetch_all(db)
    .await?)
}

/// Make jobs deferred for `reason` due immediately (e.g. the user raised the disk quota).
pub async fn reschedule(
    db: &SqlitePool,
    category: Category,
    reason: &str,
    now: i64,
) -> AppResult<u64> {
    Ok(sqlx::query(
        "UPDATE jobs SET scheduled_at = ?1, updated_at = ?1
         WHERE category = ?2 AND state = 'pending' AND last_error = ?3",
    )
    .bind(now)
    .bind(category.as_str())
    .bind(reason)
    .execute(db)
    .await?
    .rows_affected())
}

pub async fn set_paused(db: &SqlitePool, categories: &[Category], paused: bool) -> AppResult<()> {
    let sql = if paused {
        "INSERT INTO job_pauses (category) VALUES (?) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM job_pauses WHERE category = ?"
    };
    let mut tx = db.begin().await?;
    for category in categories {
        sqlx::query(sql)
            .bind(category.as_str())
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn paused(db: &SqlitePool) -> AppResult<Vec<String>> {
    Ok(sqlx::query_scalar("SELECT category FROM job_pauses")
        .fetch_all(db)
        .await?)
}

/// `(category, state, count)`.
pub async fn counts(db: &SqlitePool) -> AppResult<Vec<(String, String, i64)>> {
    Ok(
        sqlx::query_as("SELECT category, state, COUNT(*) FROM jobs GROUP BY category, state")
            .fetch_all(db)
            .await?,
    )
}

/// Running first, then waiting, then failed; paginated.
pub async fn list(
    db: &SqlitePool,
    category: Option<Category>,
    state: Option<&str>,
    limit: u32,
    offset: u32,
) -> AppResult<(Vec<Job>, i64)> {
    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM jobs WHERE (?1 IS NULL OR category = ?1) AND (?2 IS NULL OR state = ?2)",
    )
    .bind(category.map(Category::as_str))
    .bind(state)
    .fetch_one(db)
    .await?;
    let items = sqlx::query_as(
        "SELECT * FROM jobs WHERE (?1 IS NULL OR category = ?1) AND (?2 IS NULL OR state = ?2)
         ORDER BY CASE state WHEN 'running' THEN 0 WHEN 'pending' THEN 1 WHEN 'failed' THEN 2 ELSE 3 END,
           CASE WHEN state IN ('completed', 'cancelled', 'failed') THEN -updated_at ELSE scheduled_at END,
           created_at, rowid
         LIMIT ?3 OFFSET ?4",
    )
    .bind(category.map(Category::as_str))
    .bind(state)
    .bind(limit.clamp(1, 200))
    .bind(offset)
    .fetch_all(db)
    .await?;
    Ok((items, total))
}

/// Retention: finished jobs older than `before`. Failed jobs are kept for the user to handle.
pub async fn purge_finished(db: &SqlitePool, before: i64) -> AppResult<u64> {
    Ok(
        sqlx::query(
            "DELETE FROM jobs WHERE state IN ('completed', 'cancelled') AND updated_at < ?",
        )
        .bind(before)
        .execute(db)
        .await?
        .rows_affected(),
    )
}
