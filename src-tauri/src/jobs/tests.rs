use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use sqlx::SqlitePool;
use tempfile::TempDir;
use tokio::sync::{Notify, Semaphore};

use super::engine::backoff_ms;
use super::store::{self, Finish};
use super::{now_ms, Category, Job, JobEngine, JobHandler, NewJob, Outcome, Progress};

const C: Category = Category::Download;

async fn db() -> (TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("t.sqlite"))
        .await
        .unwrap();
    (dir, db)
}

fn job(key: &str) -> NewJob {
    NewJob {
        category: C,
        job_type: "test",
        label: key.into(),
        payload: serde_json::json!({}),
        partition_key: None,
        priority: 0,
        max_attempts: 2,
        timeout_seconds: 60,
        idempotency_key: key.into(),
    }
}

async fn add(db: &SqlitePool, job: &NewJob) -> bool {
    store::enqueue(&mut db.acquire().await.unwrap(), job, now_ms())
        .await
        .unwrap()
}

async fn all(db: &SqlitePool) -> Vec<Job> {
    store::list(db, None, None, 200, 0).await.unwrap().0
}

async fn one(db: &SqlitePool) -> Job {
    all(db).await.remove(0)
}

async fn claim(db: &SqlitePool, worker: &str, now: i64) -> Option<Job> {
    store::claim(db, C, None, worker, 1000, now).await.unwrap()
}

/// Returns the scripted outcomes in order; `None` hangs until dropped. `permits` limits finishes.
struct Scripted {
    outcomes: Mutex<Vec<Option<Outcome>>>,
    started: AtomicU32,
    permits: Semaphore,
}

#[async_trait]
impl JobHandler for Scripted {
    fn category(&self) -> Category {
        C
    }

    async fn run(&self, _job: &Job, progress: &Progress) -> Outcome {
        self.started.fetch_add(1, Ordering::SeqCst);
        progress.set(40);
        let next = {
            let mut o = self.outcomes.lock().unwrap();
            if o.is_empty() {
                Some(Outcome::Done)
            } else {
                o.remove(0)
            }
        };
        match next {
            Some(outcome) => {
                self.permits.acquire().await.unwrap().forget();
                outcome
            }
            None => std::future::pending().await,
        }
    }
}

fn engine(
    db: &SqlitePool,
    outcomes: Vec<Option<Outcome>>,
    concurrency: usize,
) -> (Arc<JobEngine>, Arc<Scripted>) {
    let handler = Arc::new(Scripted {
        outcomes: Mutex::new(outcomes),
        started: AtomicU32::new(0),
        permits: Semaphore::new(100),
    });
    let mut engine = JobEngine::new(db.clone(), Arc::new(Notify::new()));
    engine.register(handler.clone(), concurrency);
    (Arc::new(engine), handler)
}

async fn make_due(db: &SqlitePool) {
    sqlx::query("UPDATE jobs SET scheduled_at = 0")
        .execute(db)
        .await
        .unwrap();
}

async fn wait_for(mut check: impl FnMut() -> bool) {
    for _ in 0..500 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("condition not reached");
}

#[tokio::test]
async fn enqueue_is_idempotent_and_claims_are_exclusive_and_ordered() {
    let (_dir, db) = db().await;
    for i in 0..20 {
        assert!(add(&db, &job(&format!("k{i}"))).await);
    }
    assert!(!add(&db, &job("k0")).await);
    let mut urgent = job("urgent");
    urgent.priority = 5;
    add(&db, &urgent).await;

    let first = claim(&db, "w", now_ms()).await.unwrap();
    assert_eq!(first.idempotency_key, "urgent");
    let handles: Vec<_> = (0..30)
        .map(|i| {
            let db = db.clone();
            tokio::spawn(async move { claim(&db, &format!("w{i}"), now_ms()).await })
        })
        .collect();
    let mut ids = Vec::new();
    for h in handles {
        ids.extend(h.await.unwrap().map(|j| j.id));
    }
    assert_eq!(ids.len(), 20);
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 20);
}

#[tokio::test]
async fn expired_lease_is_reclaimed_and_the_old_worker_is_ignored() {
    let (_dir, db) = db().await;
    add(&db, &job("a")).await;
    let now = now_ms();
    let old = claim(&db, "old", now).await.unwrap();
    assert!(store::recover(&db, now, &[], now).await.unwrap().is_empty());
    let active = [old.id.clone()];
    assert!(store::recover(&db, now + 5000, &active, now)
        .await
        .unwrap()
        .is_empty());
    let back = store::recover(&db, now + 5000, &[], now).await.unwrap();
    assert_eq!(back[0].state, "pending");

    let new = claim(&db, "new", now_ms()).await.unwrap();
    assert!(store::finish(&db, &old, Finish::Completed, now_ms())
        .await
        .unwrap()
        .is_none());
    assert!(!store::heartbeat(&db, &old, 10, 1000, now_ms())
        .await
        .unwrap());
    // Second interruption uses up max_attempts = 2.
    let failed = store::recover(&db, i64::MAX, &[], now_ms()).await.unwrap();
    assert_eq!(failed[0].id, new.id);
    assert_eq!(failed[0].state, "failed");
}

#[tokio::test]
async fn retries_back_off_then_fail_and_defer_costs_nothing() {
    assert_eq!(
        [1, 2, 3, 100].map(backoff_ms),
        [5_000, 10_000, 20_000, 300_000]
    );
    let (_dir, db) = db().await;
    let (engine, _) = engine(
        &db,
        vec![
            Some(Outcome::Defer {
                reason: "LATER".into(),
                delay: Duration::from_secs(60),
            }),
            Some(Outcome::Retry("NET".into())),
            Some(Outcome::Retry("NET".into())),
        ],
        1,
    );
    add(&db, &job("a")).await;
    assert!(engine.run_once(C).await.unwrap());
    let j = one(&db).await;
    assert_eq!((j.state.as_str(), j.attempts), ("pending", 0));
    assert!(!engine.run_once(C).await.unwrap(), "not due yet");

    make_due(&db).await;
    engine.run_once(C).await.unwrap();
    let j = one(&db).await;
    assert_eq!((j.state.as_str(), j.attempts), ("pending", 1));
    assert!(j.scheduled_at >= now_ms() + 4_000);

    make_due(&db).await;
    engine.run_once(C).await.unwrap();
    let j = one(&db).await;
    assert_eq!(
        (j.state.as_str(), j.last_error.as_deref()),
        ("failed", Some("NET"))
    );

    assert!(engine.retry(&j.id).await.unwrap());
    engine.run_once(C).await.unwrap();
    let j = one(&db).await;
    assert_eq!((j.state.as_str(), j.progress), ("completed", 100));
    assert!(!engine.retry(&j.id).await.unwrap());
    assert!(!engine.cancel(&j.id).await.unwrap());
}

#[tokio::test]
async fn pause_persists_and_blocks_claims() {
    let (_dir, db) = db().await;
    add(&db, &job("a")).await;
    let (first, _) = engine(&db, vec![], 1);
    first.set_paused(None, true).await.unwrap();
    let (second, _) = engine(&db, vec![], 1); // "restart"
    assert!(!second.run_once(C).await.unwrap());
    assert!(claim(&db, "w", now_ms()).await.is_none());
    second.set_paused(Some(C), false).await.unwrap();
    assert!(second.run_once(C).await.unwrap());
}

#[tokio::test]
async fn concurrency_is_bounded_and_cancel_stops_a_running_job() {
    let (_dir, db) = db().await;
    for key in ["a", "b", "c"] {
        add(&db, &job(key)).await;
    }
    let (engine, handler) = engine(&db, vec![None, None], 2);
    engine.dispatch().await.unwrap();
    engine.dispatch().await.unwrap();
    wait_for(|| handler.started.load(Ordering::SeqCst) == 2).await;
    let running: Vec<Job> = all(&db)
        .await
        .into_iter()
        .filter(|j| j.state == "running")
        .collect();
    assert_eq!(running.len(), 2);

    assert!(engine.cancel(&running[0].id).await.unwrap());
    // The freed slot takes the third job.
    for _ in 0..500 {
        engine.dispatch().await.unwrap();
        if handler.started.load(Ordering::SeqCst) == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(handler.started.load(Ordering::SeqCst), 3);
    let cancelled = all(&db)
        .await
        .into_iter()
        .find(|j| j.id == running[0].id)
        .unwrap();
    assert_eq!(cancelled.state, "cancelled");
    engine.shutdown().await;
}

#[tokio::test]
async fn shutdown_returns_running_jobs_without_using_an_attempt() {
    let (_dir, db) = db().await;
    add(&db, &job("a")).await;
    let (engine, handler) = engine(&db, vec![None], 1);
    engine.dispatch().await.unwrap();
    wait_for(|| handler.started.load(Ordering::SeqCst) == 1).await;
    engine.shutdown().await;
    let j = one(&db).await;
    assert_eq!((j.state.as_str(), j.attempts), ("pending", 0));
    assert!(!engine.run_once(C).await.unwrap(), "nothing after shutdown");
}

#[tokio::test]
async fn a_job_over_its_timeout_is_retried() {
    let (_dir, db) = db().await;
    let mut slow = job("a");
    slow.timeout_seconds = 1;
    add(&db, &slow).await;
    let (engine, _) = engine(&db, vec![None], 1);
    engine.run_once(C).await.unwrap();
    let j = one(&db).await;
    assert_eq!(
        (j.state.as_str(), j.last_error.as_deref()),
        ("pending", Some("JOB_TIMEOUT"))
    );
}

#[tokio::test]
async fn cleanup_keeps_failed_jobs_and_fresh_parts() {
    let (dir, db) = db().await;
    for (key, state) in [("a", "completed"), ("b", "failed"), ("c", "pending")] {
        add(&db, &job(key)).await;
        sqlx::query("UPDATE jobs SET state = ?, updated_at = 0 WHERE idempotency_key = ?")
            .bind(state)
            .bind(key)
            .execute(&db)
            .await
            .unwrap();
    }
    assert_eq!(store::purge_finished(&db, now_ms()).await.unwrap(), 1);

    let chat = dir.path().join("media/1/2");
    std::fs::create_dir_all(&chat).unwrap();
    std::fs::write(chat.join("3.jpg"), b"x").unwrap();
    std::fs::write(chat.join("4.jpg.part"), b"x").unwrap();
    let media = dir.path().join("media");
    let remove = super::cleanup::remove_stale_parts;
    assert_eq!(remove(&media, Duration::from_secs(3600), 2), 0);
    assert_eq!(remove(&media, Duration::ZERO, 2), 1);
    assert!(chat.join("3.jpg").exists());
}
