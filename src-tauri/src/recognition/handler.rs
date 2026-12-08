//! The `recognition` job: scan one downloaded image.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use sqlx::SqlitePool;
use tokio::sync::Semaphore;

use super::engine::{self, ENGINE_VERSION};
use super::store;
use crate::jobs::{self, Category, Job, JobHandler, NewJob, Outcome, Progress};
use crate::storage::safe_join;

const SCAN_BUDGET: Duration = Duration::from_secs(30);
const BACKFILL_BATCH: u32 = 500;
const EVIDENCE_SUBDIR: &str = "recognition";

pub fn recognition_job(media_id: &str, label: String) -> NewJob {
    NewJob {
        category: Category::Recognition,
        job_type: "recognition.image_barcode",
        label,
        payload: serde_json::json!({ "mediaId": media_id }),
        partition_key: None,
        priority: 0,
        max_attempts: 3,
        timeout_seconds: 180,
        idempotency_key: format!("recognition:{media_id}"),
    }
}

fn media_id(job: &Job) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(&job.payload)
        .ok()?
        .get("mediaId")?
        .as_str()
        .map(str::to_string)
}

pub struct RecognitionHandler {
    db: SqlitePool,
    media_dir: PathBuf,
    evidence_dir: PathBuf,
    /// Travels with the blocking thread: a timed out or cancelled job cannot be interrupted, so
    /// the permit is what keeps the number of busy threads bounded.
    slots: Arc<Semaphore>,
}

impl RecognitionHandler {
    pub fn new(
        db: SqlitePool,
        media_dir: PathBuf,
        evidence_dir: PathBuf,
        concurrency: usize,
    ) -> Self {
        Self {
            db,
            media_dir,
            evidence_dir,
            slots: Arc::new(Semaphore::new(concurrency.max(1))),
        }
    }

    async fn recognise(&self, job: &Job) -> Result<Outcome, String> {
        let local = |e: crate::core::AppError| e.code().to_string();
        let Some(id) = media_id(job) else {
            return Ok(Outcome::Fail("JOB_PAYLOAD".into()));
        };
        let Some(target) = store::target(&self.db, &id).await.map_err(local)? else {
            return Ok(Outcome::Done); // the media row is gone or not downloaded
        };
        if !store::SUPPORTED_MIME.contains(&target.mime_type.as_str()) {
            store::save_unscanned(&self.db, &id, "unsupported", "SCAN_UNSUPPORTED")
                .await
                .map_err(local)?;
            return Ok(Outcome::Done);
        }
        let Ok(path) = safe_join(&self.media_dir, &target.local_file_path) else {
            return Ok(Outcome::Fail("SCAN_PATH".into()));
        };
        let permit = self
            .slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| "SCAN_CLOSED".to_string())?;
        // File name from the row id (a UUID we generated), checked anyway.
        let evidence_name = format!("{EVIDENCE_SUBDIR}/{id}.jpg");
        let Ok(evidence_path) = safe_join(&self.evidence_dir, &evidence_name) else {
            return Ok(Outcome::Fail("SCAN_PATH".into()));
        };
        let scanned = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let scan = engine::scan_file(&path, SCAN_BUDGET)?;
            let written = scan.evidence.as_ref().map(|bytes| {
                if let Some(parent) = evidence_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&evidence_path, bytes)
            });
            Ok::<_, engine::ScanError>((scan, written))
        })
        .await;
        let (scan, written) = match scanned {
            Ok(Ok(done)) => done,
            // Reading the same bytes again will not help.
            Ok(Err(e)) => return Ok(Outcome::Fail(e.code().into())),
            Err(_) => return Ok(Outcome::Fail("SCAN_PANIC".into())),
        };
        let evidence = match written {
            Some(Ok(())) => Some(evidence_name.as_str()),
            Some(Err(_)) => return Ok(Outcome::Retry("SCAN_EVIDENCE_IO".into())),
            None => None,
        };
        store::save_scan(&self.db, &id, &scan, evidence)
            .await
            .map_err(local)?;
        if store::target(&self.db, &id).await.map_err(local)?.is_none() {
            if let Some(name) = evidence {
                if let Ok(path) = safe_join(&self.evidence_dir, name) {
                    let _ = tokio::fs::remove_file(path).await;
                }
            }
            return Ok(Outcome::Done);
        }
        tracing::info!(
            media = %id,
            barcodes = scan.barcodes.len(),
            elapsed_ms = u64::try_from(scan.elapsed.as_millis()).unwrap_or(u64::MAX),
            engine = ENGINE_VERSION,
            "image scanned"
        );
        Ok(Outcome::Done)
    }
}

#[async_trait]
impl JobHandler for RecognitionHandler {
    fn category(&self) -> Category {
        Category::Recognition
    }

    async fn run(&self, job: &Job, _progress: &Progress) -> Outcome {
        self.recognise(job).await.unwrap_or_else(Outcome::Retry)
    }

    /// A scan that will not run again is recorded, so the picture does not look "waiting" forever.
    async fn state_changed(&self, job: &Job) {
        let Some(id) = media_id(job) else {
            return;
        };
        let error = match job.state.as_str() {
            "failed" => job.last_error.as_deref().unwrap_or("SCAN_FAILED"),
            "cancelled" => "JOB_CANCELLED",
            _ => return,
        };
        if let Err(e) = store::save_unscanned(&self.db, &id, "failed", error).await {
            tracing::warn!(code = e.code(), "cannot record failed scan");
        }
    }

    /// Pictures downloaded before this phase, or whose enqueue was missed.
    async fn schedule(&self) {
        let enqueue = async {
            let waiting = store::waiting(&self.db, BACKFILL_BATCH).await?;
            if waiting.is_empty() {
                return crate::core::AppResult::Ok(());
            }
            let mut tx = self.db.begin().await?;
            for (id, label) in waiting {
                jobs::store::enqueue(&mut tx, &recognition_job(&id, label), jobs::now_ms()).await?;
            }
            tx.commit().await?;
            Ok(())
        };
        if let Err(e) = enqueue.await {
            tracing::warn!(code = e.code(), "cannot enqueue recognition");
        }
    }
}
