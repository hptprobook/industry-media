//! Dispatcher and workers: bounded concurrency per category, lease heartbeat, timeout,
//! cancellation, exponential backoff and graceful shutdown.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use sqlx::SqlitePool;
use tokio::sync::Notify;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::store::{self, Finish, Job};
use super::{now_ms, Category};
use crate::core::AppResult;

const LEASE: Duration = Duration::from_secs(60);
const HEARTBEAT: Duration = Duration::from_secs(1);
const IDLE: Duration = Duration::from_secs(2);
const GATE_CLOSED: Duration = Duration::from_secs(15);
const HOUSEKEEPING: Duration = Duration::from_secs(30);
const SHUTDOWN_WAIT: Duration = Duration::from_secs(5);
const BACKOFF_BASE_MS: i64 = 5_000;
const BACKOFF_MAX_MS: i64 = 300_000;

/// Delay before the next attempt after `attempts` used ones: 5s, 10s, 20s… capped at 5 minutes.
pub fn backoff_ms(attempts: i64) -> i64 {
    let exp = u32::try_from(attempts.saturating_sub(1).clamp(0, 16)).unwrap_or(0);
    (BACKOFF_BASE_MS << exp).min(BACKOFF_MAX_MS)
}

/// Whether a handler can take work right now.
pub enum Gate {
    Closed,
    /// Optionally only jobs of one partition.
    Open(Option<String>),
}

#[derive(Debug)]
pub enum Outcome {
    Done,
    /// Transient failure: retried with backoff until `max_attempts`.
    Retry(String),
    /// Permanent failure.
    Fail(String),
    /// External condition (rate limit, quota, logged out): try later, attempt not counted.
    Defer {
        reason: String,
        delay: Duration,
    },
}

/// Steps of running jobs, by job id. Kept in memory only: a step means nothing after a restart.
static STEPS: std::sync::LazyLock<Mutex<HashMap<String, String>>> =
    std::sync::LazyLock::new(Mutex::default);

/// What a running job is doing now, if it said so.
pub fn step_of(job_id: &str) -> Option<String> {
    STEPS.lock().ok()?.get(job_id).cloned()
}

#[derive(Default)]
pub struct Progress {
    percent: AtomicU8,
    job_id: Option<String>,
}

impl Progress {
    fn for_job(job_id: &str) -> Self {
        Self {
            percent: AtomicU8::new(0),
            job_id: Some(job_id.to_owned()),
        }
    }

    pub fn set(&self, percent: u8) {
        self.percent.store(percent.min(100), Ordering::Relaxed);
    }

    pub fn get(&self) -> u8 {
        self.percent.load(Ordering::Relaxed)
    }

    /// Names the step the job is in, for people watching it; the percentage stays per step.
    pub fn step(&self, text: impl Into<String>) {
        self.set(0);
        if let (Some(id), Ok(mut steps)) = (&self.job_id, STEPS.lock()) {
            steps.insert(id.clone(), text.into());
        }
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        if let (Some(id), Ok(mut steps)) = (&self.job_id, STEPS.lock()) {
            steps.remove(id);
        }
    }
}

#[async_trait]
pub trait JobHandler: Send + Sync {
    fn category(&self) -> Category;

    async fn gate(&self) -> Gate {
        Gate::Open(None)
    }

    /// The future may be dropped at any await (cancel, timeout, shutdown): it must clean up
    /// through `Drop` and be safe to run again.
    async fn run(&self, job: &Job, progress: &Progress) -> Outcome;

    /// The queue changed a job's state; keep domain records in step.
    async fn state_changed(&self, _job: &Job) {}

    /// Called periodically to enqueue recurring work.
    async fn schedule(&self) {}
}

struct Registered {
    handler: Arc<dyn JobHandler>,
    concurrency: usize,
}

pub struct JobEngine {
    db: SqlitePool,
    handlers: HashMap<Category, Registered>,
    /// Jobs executing in this process, with their cancellation handle.
    active: Mutex<HashMap<String, (Category, CancellationToken)>>,
    closed_until: Mutex<HashMap<Category, Instant>>,
    signal: Arc<Notify>,
    shutdown: CancellationToken,
}

/// Removes the job from `active` however the execution ends.
struct ActiveGuard(Arc<JobEngine>, String);

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.active.lock().unwrap().remove(&self.1);
        self.0.signal.notify_one();
    }
}

impl JobEngine {
    /// `signal` wakes the dispatcher; producers keep a clone and notify after enqueueing.
    pub fn new(db: SqlitePool, signal: Arc<Notify>) -> Self {
        Self {
            db,
            handlers: HashMap::new(),
            active: Mutex::default(),
            closed_until: Mutex::default(),
            signal,
            shutdown: CancellationToken::new(),
        }
    }

    pub fn register(&mut self, handler: Arc<dyn JobHandler>, concurrency: usize) {
        self.handlers.insert(
            handler.category(),
            Registered {
                handler,
                concurrency: concurrency.max(1),
            },
        );
    }

    /// `None` when no handler exists for the category.
    pub fn concurrency(&self, category: Category) -> Option<usize> {
        self.handlers.get(&category).map(|r| r.concurrency)
    }

    pub fn wake(&self) {
        self.closed_until.lock().unwrap().clear();
        self.signal.notify_one();
    }

    async fn changed(&self, job: &Job) {
        if let Some(r) = Category::parse(&job.category).and_then(|c| self.handlers.get(&c)) {
            r.handler.state_changed(job).await;
        }
    }

    /// Return interrupted jobs to the queue. `expired_before = i64::MAX` at startup.
    pub async fn recover(&self, expired_before: i64) -> AppResult<usize> {
        let active: Vec<String> = self.active.lock().unwrap().keys().cloned().collect();
        let jobs = store::recover(&self.db, expired_before, &active, now_ms()).await?;
        for job in &jobs {
            tracing::warn!(job = %job.id, category = %job.category, "job recovered");
            self.changed(job).await;
        }
        Ok(jobs.len())
    }

    /// Claim one job if the handler is ready and has a free slot.
    async fn claim(&self, category: Category) -> AppResult<Option<(Job, CancellationToken)>> {
        let Some(registered) = self.handlers.get(&category) else {
            return Ok(None);
        };
        if self.shutdown.is_cancelled() {
            return Ok(None);
        }
        let running = self
            .active
            .lock()
            .unwrap()
            .values()
            .filter(|(c, _)| *c == category)
            .count();
        let closed = self
            .closed_until
            .lock()
            .unwrap()
            .get(&category)
            .is_some_and(|t| *t > Instant::now());
        if running >= registered.concurrency
            || closed
            || !store::has_due(&self.db, category, now_ms()).await?
        {
            return Ok(None);
        }
        let partition = match registered.handler.gate().await {
            Gate::Closed => {
                self.closed_until
                    .lock()
                    .unwrap()
                    .insert(category, Instant::now() + GATE_CLOSED);
                return Ok(None);
            }
            Gate::Open(partition) => partition,
        };
        let worker = uuid::Uuid::new_v4().to_string();
        let lease = LEASE.as_millis() as i64;
        let Some(job) = store::claim(
            &self.db,
            category,
            partition.as_deref(),
            &worker,
            lease,
            now_ms(),
        )
        .await?
        else {
            return Ok(None);
        };
        let token = self.shutdown.child_token();
        self.active
            .lock()
            .unwrap()
            .insert(job.id.clone(), (category, token.clone()));
        Ok(Some((job, token)))
    }

    /// Renews the lease until the job is no longer ours.
    async fn heartbeat(&self, job: &Job, progress: &Progress) {
        loop {
            tokio::time::sleep(HEARTBEAT).await;
            let lease = LEASE.as_millis() as i64;
            match store::heartbeat(&self.db, job, progress.get(), lease, now_ms()).await {
                Ok(true) => {}
                Ok(false) => return,
                Err(e) => tracing::warn!(code = e.code(), job = %job.id, "heartbeat failed"),
            }
        }
    }

    async fn execute(self: Arc<Self>, job: Job, token: CancellationToken) {
        let _active = ActiveGuard(self.clone(), job.id.clone());
        let Some(handler) = Category::parse(&job.category)
            .and_then(|c| self.handlers.get(&c))
            .map(|r| r.handler.clone())
        else {
            return;
        };
        handler.state_changed(&job).await;
        let progress = Progress::for_job(&job.id);
        let limit = Duration::from_secs(u64::try_from(job.timeout_seconds).unwrap_or(1));
        let result = tokio::select! {
            biased;
            () = token.cancelled() => None,
            r = tokio::time::timeout(limit, handler.run(&job, &progress)) => Some(r),
            () = self.heartbeat(&job, &progress) => None,
        };
        let now = now_ms();
        let outcome = match result {
            Some(Ok(outcome)) => outcome,
            Some(Err(_)) => Outcome::Retry("JOB_TIMEOUT".into()),
            // Shutting down: give the job back untouched.
            None if self.shutdown.is_cancelled() => Outcome::Defer {
                reason: "JOB_SHUTDOWN".into(),
                delay: Duration::ZERO,
            },
            // Cancelled by the user: the state is already stored.
            None => return,
        };
        let finish = match &outcome {
            Outcome::Done => Finish::Completed,
            Outcome::Fail(e) => Finish::Failed(e),
            Outcome::Retry(e) if job.attempts >= job.max_attempts => Finish::Failed(e),
            Outcome::Retry(e) => Finish::Retry {
                error: e,
                at: now + backoff_ms(job.attempts),
            },
            Outcome::Defer { reason, delay } => Finish::Defer {
                reason: Some(reason),
                at: now.saturating_add(i64::try_from(delay.as_millis()).unwrap_or(i64::MAX)),
            },
        };
        match store::finish(&self.db, &job, finish, now).await {
            Ok(Some(done)) => handler.state_changed(&done).await,
            Ok(None) => {}
            // The lease expires and the job is recovered.
            Err(e) => tracing::error!(code = e.code(), job = %job.id, "cannot store job result"),
        }
    }

    /// Claim and execute one job on the caller's task. `false` when nothing could be claimed.
    pub async fn run_once(self: &Arc<Self>, category: Category) -> AppResult<bool> {
        match self.claim(category).await? {
            Some((job, token)) => {
                self.clone().execute(job, token).await;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Fill every free slot with a spawned worker.
    pub async fn dispatch(self: &Arc<Self>) -> AppResult<()> {
        for category in Category::ALL {
            while let Some((job, token)) = self.claim(category).await? {
                tokio::spawn(self.clone().execute(job, token));
            }
        }
        Ok(())
    }

    /// Crash recovery, then dispatch until shutdown.
    pub async fn start(self: Arc<Self>) -> AppResult<()> {
        self.recover(i64::MAX).await?;
        tokio::spawn(async move {
            let mut housekeeping = Instant::now();
            while !self.shutdown.is_cancelled() {
                if Instant::now() >= housekeeping {
                    housekeeping = Instant::now() + HOUSEKEEPING;
                    for r in self.handlers.values() {
                        r.handler.schedule().await;
                    }
                    if let Err(e) = self.recover(now_ms()).await {
                        tracing::warn!(code = e.code(), "lease recovery failed");
                    }
                }
                if let Err(e) = self.dispatch().await {
                    tracing::warn!(code = e.code(), "job dispatch failed");
                }
                tokio::select! {
                    () = self.signal.notified() => {}
                    () = tokio::time::sleep(IDLE) => {}
                    () = self.shutdown.cancelled() => {}
                }
            }
        });
        Ok(())
    }

    /// Stop claiming, interrupt running jobs and wait (bounded) until they are returned.
    pub async fn shutdown(&self) {
        self.shutdown.cancel();
        let deadline = Instant::now() + SHUTDOWN_WAIT;
        while !self.active.lock().unwrap().is_empty() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    pub async fn cancel(&self, id: &str) -> AppResult<bool> {
        let Some(job) = store::cancel(&self.db, id, now_ms()).await? else {
            return Ok(false);
        };
        if let Some((_, token)) = self.active.lock().unwrap().get(id) {
            token.cancel();
        }
        self.changed(&job).await;
        Ok(true)
    }

    pub async fn retry(&self, id: &str) -> AppResult<bool> {
        let Some(job) = store::retry(&self.db, id, now_ms()).await? else {
            return Ok(false);
        };
        self.changed(&job).await;
        self.wake();
        Ok(true)
    }

    pub async fn retry_failed(
        &self,
        category: Option<Category>,
        partition: Option<&str>,
    ) -> AppResult<u64> {
        let jobs = store::retry_failed(&self.db, category, partition, now_ms()).await?;
        for job in &jobs {
            self.changed(job).await;
        }
        self.wake();
        Ok(jobs.len() as u64)
    }

    /// Pausing stops new claims; jobs already running finish.
    pub async fn set_paused(&self, category: Option<Category>, paused: bool) -> AppResult<()> {
        let all = Category::ALL;
        let one = category.map(|c| [c]);
        let targets: &[Category] = one.as_ref().map_or(&all, |c| c);
        store::set_paused(&self.db, targets, paused).await?;
        self.wake();
        Ok(())
    }

    pub async fn reschedule(&self, category: Category, reason: &str) -> AppResult<()> {
        store::reschedule(&self.db, category, reason, now_ms()).await?;
        self.wake();
        Ok(())
    }
}
