//! OrderID-based packaging-photo workflow, independent of artwork and Media completion.
pub mod order_id;
pub mod store;
#[cfg(test)]
mod tests;

use crate::core::{AppError, AppResult, AppState};
use crate::industry::token::AccessToken;
use crate::industry::{session, HttpIndustryClient};
use crate::jobs::{self, Category, Job, JobHandler, NewJob, Outcome, Progress};
use async_trait::async_trait;
use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::Manager;

pub static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static STATUS: Mutex<Option<Status>> = Mutex::new(None);
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub running: bool,
    pub phase: String,
    pub scanned: usize,
    pub uploaded: usize,
    pub held: usize,
    pub message: Option<String>,
}
pub fn status() -> Status {
    STATUS.lock().unwrap().clone().unwrap_or_default()
}
fn update(f: impl FnOnce(&mut Status)) {
    f(STATUS.lock().unwrap().get_or_insert_with(Status::default));
}
struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        update(|s| {
            s.running = false;
            if matches!(s.phase.as_str(), "scanning" | "uploading") {
                s.phase = "stopped".into();
            }
        });
    }
}

pub async fn enabled(state: &AppState) -> bool {
    let c = state.config.read().await;
    c.packaging_auto_upload_enabled && !c.dry_run
}
pub async fn connection(state: &AppState) -> AppResult<(String, HttpIndustryClient, AccessToken)> {
    let base = state
        .config
        .read()
        .await
        .industry_base_url
        .clone()
        .ok_or(crate::industry::IndustryError::NotConfigured)?;
    let token = session::token_for(state.secrets.as_ref(), &base)?;
    let client = HttpIndustryClient::new(state.http.clone(), &base)?;
    Ok((base, client, token))
}

pub async fn request(db: &sqlx::SqlitePool) -> AppResult<bool> {
    let mut tx = db.begin().await?;
    let busy:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM jobs WHERE type='packaging.scan' AND state IN ('pending','running'))")
        .fetch_one(&mut *tx).await?;
    if busy {
        return Ok(false);
    }
    let now = jobs::now_ms();
    let job = NewJob {
        category: Category::Upload,
        job_type: "packaging.scan",
        label: "Quét OrderID và upload ảnh đóng gói".into(),
        payload: serde_json::json!({}),
        partition_key: None,
        priority: 0,
        max_attempts: 1,
        timeout_seconds: 3 * 3600,
        idempotency_key: format!("packaging:{}", uuid::Uuid::new_v4()),
    };
    jobs::store::enqueue(&mut tx, &job, now).await?;
    tx.commit().await?;
    Ok(true)
}

pub struct Handler {
    pub app: tauri::AppHandle,
    pub config_file: std::path::PathBuf,
    pub db: sqlx::SqlitePool,
}

async fn scan_one(
    state: &AppState,
    photo: &store::Photo,
) -> AppResult<Result<String, &'static str>> {
    let relative = photo
        .local_file_path
        .as_deref()
        .ok_or_else(|| AppError::Validation("Không còn ảnh trên máy".into()))?;
    let path = crate::storage::safe_join(&state.paths.media_original_dir, relative)?;
    let bytes = tokio::fs::read(path).await?;
    let image = tokio::task::spawn_blocking(move || crate::artwork::frames::decode(&bytes))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
        .ok_or_else(|| AppError::Validation("Không đọc được file ảnh".into()))?;
    order_id::read_with(image, crate::artwork::ocr::read_blocks)
        .await
        .map_err(|_| {
            AppError::Validation("OCR không đọc được ảnh; giữ lại để xử lý thủ công".into())
        })
}

async fn pass(state: &AppState, progress: &Progress) -> AppResult<Outcome> {
    let _one = LOCK.lock().await;
    update(|s| {
        *s = Status {
            running: true,
            phase: "scanning".into(),
            ..Default::default()
        }
    });
    let _guard = Guard;
    let automatic = enabled(state).await;
    let account = state
        .telegram
        .active()
        .await
        .map(|(id, _)| id)
        .ok_or_else(|| AppError::Validation("Chưa đăng nhập Telegram".into()))?;
    if store::busy(&state.db, account).await? {
        update(|s| {
            s.phase = "waiting".into();
            s.message = Some("Chờ tải xong ảnh trong group đóng gói".into());
        });
        return Ok(Outcome::Defer {
            reason: "PACKAGING_DOWNLOAD_PENDING".into(),
            delay: Duration::from_secs(5),
        });
    }
    let photos = store::pending(&state.db, account).await?;
    let snapshot: std::collections::BTreeSet<_> =
        photos.iter().map(|p| p.media_id.clone()).collect();
    let total = photos.len().max(1);
    for (i, photo) in photos.iter().enumerate() {
        if automatic && !enabled(state).await {
            return Ok(Outcome::Done);
        }
        progress.set((i * 60 / total) as u8);
        if photo.scan_version.as_deref() != Some(order_id::VERSION) {
            match scan_one(state, photo).await {
                Ok(result) => store::scan_result(&state.db, &photo.media_id, result).await?,
                Err(error) => {
                    store::scan_result(&state.db, &photo.media_id, Err(&error.to_string())).await?
                }
            }
        }
        update(|s| s.scanned += 1);
    }
    let pending = store::pending(&state.db, account).await?;
    if store::busy(&state.db, account).await?
        || pending.iter().any(|p| !snapshot.contains(&p.media_id))
    {
        return Ok(Outcome::Defer {
            reason: "PACKAGING_NEW_PHOTOS".into(),
            delay: Duration::from_secs(5),
        });
    }
    if automatic && enabled(state).await {
        // Every photo was scanned before this first remote mutation.
        update(|s| s.phase = "uploading".into());
        let (base, client, token) = connection(state).await?;
        for (i, photo) in pending.iter().enumerate() {
            if !enabled(state).await
                || !state
                    .telegram
                    .active()
                    .await
                    .is_some_and(|(id, _)| id == account)
            {
                break;
            }
            let Some(code) = photo.code() else {
                update(|s| s.held += 1);
                continue;
            };
            if photo.last_attempt_ms > jobs::now_ms() - 120_000 {
                continue;
            }
            let _upload = crate::commands::upload::UPLOADING.lock().await;
            if !enabled(state).await
                || !state
                    .telegram
                    .active()
                    .await
                    .is_some_and(|(id, _)| id == account)
            {
                break;
            }
            let result = crate::upload::packaging::send(
                &state.db,
                &state.paths.media_original_dir,
                &client,
                &token,
                &base,
                account,
                &photo.media_id,
                code,
            )
            .await;
            match result {
                Ok(_) => update(|s| s.uploaded += 1),
                Err(error) => {
                    if let AppError::Industry(ref e) = error {
                        session::on_api_error(state.secrets.as_ref(), e);
                    }
                    store::hold(&state.db, &photo.media_id, &error.to_string()).await?;
                    update(|s| {
                        s.held += 1;
                        s.message = Some(error.to_string());
                    });
                }
            }
            progress.set((60 + i * 40 / total) as u8);
        }
    }
    let remaining = store::pending(&state.db, account).await?.len();
    update(|s| {
        s.phase = "done".into();
        s.held = remaining;
    });
    progress.set(100);
    Ok(Outcome::Done)
}

#[async_trait]
impl JobHandler for Handler {
    fn category(&self) -> Category {
        Category::Upload
    }
    async fn run(&self, _job: &Job, progress: &Progress) -> Outcome {
        let state = self.app.state::<AppState>();
        match pass(&state, progress).await {
            Ok(o) => o,
            Err(e) => {
                update(|s| {
                    s.running = false;
                    s.phase = "error".into();
                    s.message = Some(e.to_string());
                });
                Outcome::Fail(e.code().into())
            }
        }
    }
    async fn schedule(&self) {
        if crate::config::store::load_or_init(&self.config_file)
            .is_ok_and(|c| c.packaging_auto_upload_enabled && !c.dry_run)
        {
            if let Err(e) = request(&self.db).await {
                tracing::warn!(code = e.code(), "cannot schedule packaging scan");
            }
        }
    }
}
