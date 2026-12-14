//! Label-layout packaging-photo workflow, independent of artwork and Media completion.
pub mod order_id;
pub mod store;
#[cfg(test)]
mod tests;

use crate::artwork::ai::{self, AiError, Vilao};
use crate::core::{AppError, AppResult, AppState};
use crate::industry::token::AccessToken;
use crate::industry::{session, HttpIndustryClient};
use crate::jobs::{self, Category, Job, JobHandler, NewJob, Outcome, Progress};
use crate::telegram::library::{self, Deleted, Dirs};
use async_trait::async_trait;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;
use tauri::Manager;

pub static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static STATUS: Mutex<Option<Status>> = Mutex::new(None);
static QUEUE: Mutex<Vec<Queued>> = Mutex::new(Vec::new());
static SENDING: Mutex<Option<String>> = Mutex::new(None);
/// Held while a photo is taken for sending or cancelled, so only one of the two can happen.
pub static CLAIM: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A photo uploaded by hand that Industry has not answered for yet.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Queued {
    pub media_id: String,
    pub album_key: String,
    pub order_code: String,
    pub sending: bool,
}

pub fn queue() -> Vec<Queued> {
    let mut items = QUEUE.lock().unwrap().clone();
    for item in &mut items {
        item.sending = is_sending(&item.media_id);
    }
    items
}

/// Refuses the whole selection when any photo of it is already waiting.
pub fn enqueue(items: Vec<Queued>) -> bool {
    let mut queue = QUEUE.lock().unwrap();
    if items
        .iter()
        .any(|new| queue.iter().any(|q| q.media_id == new.media_id))
    {
        return false;
    }
    queue.extend(items);
    true
}

pub fn dequeue(media_id: &str) {
    QUEUE.lock().unwrap().retain(|q| q.media_id != media_id);
}

pub fn is_queued(media_id: &str) -> bool {
    QUEUE.lock().unwrap().iter().any(|q| q.media_id == media_id)
}

pub fn is_sending(media_id: &str) -> bool {
    SENDING.lock().unwrap().as_deref() == Some(media_id)
}

/// Marks the photo on its way to Industry, which is too late to cancel. Take it while holding
/// `CLAIM` and the shared upload lock.
pub struct Sending;
impl Sending {
    pub fn start(media_id: &str) -> Self {
        *SENDING.lock().unwrap() = Some(media_id.into());
        Self
    }
}
impl Drop for Sending {
    fn drop(&mut self) {
        *SENDING.lock().unwrap() = None;
    }
}
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub running: bool,
    pub phase: String,
    /// Photos in this pass.
    pub total: usize,
    pub scanned: usize,
    /// Read photos that have a code and are to be uploaded automatically.
    pub ready: usize,
    pub uploaded: usize,
    pub failed: usize,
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

/// Removes the local copy of every photo Industry has confirmed. The Telegram message stays.
pub async fn delete_uploaded(db: &sqlx::SqlitePool, dirs: &Dirs<'_>) -> AppResult<Deleted> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT p.media_id FROM packaging_results p JOIN telegram_media m ON m.id=p.media_id
         WHERE p.state='uploaded' AND m.download_status='completed'",
    )
    .fetch_all(db)
    .await?;
    library::delete_uploaded(db, dirs, &ids).await
}

/// 👍 on the album once all of it is uploaded. A failure never turns a finished upload into an error.
pub async fn like(state: &AppState, media_id: &str) {
    match crate::telegram::like::packaged(&state.monitor, media_id).await {
        Ok(report) => {
            for note in report.notes {
                tracing::warn!(note, "packaging album not liked");
            }
        }
        Err(e) => tracing::warn!(code = e.code(), "cannot like packaging album"),
    }
}

/// A failed cleanup never turns a finished upload into an error; the next check retries it.
pub async fn cleanup(state: &AppState) {
    let thumbnail =
        |id: &str| crate::artwork::sync::media_thumb_path(&state.paths.artwork_cache_dir, id);
    let dirs = Dirs {
        media: &state.paths.media_original_dir,
        thumbnail: &thumbnail,
    };
    match delete_uploaded(&state.db, &dirs).await {
        Ok(removed) => {
            if removed.failed > 0 {
                tracing::warn!(
                    failed = removed.failed,
                    "packaging cleanup will retry on next check"
                );
            }
        }
        Err(e) => tracing::warn!(code = e.code(), "cannot clean up uploaded packaging photos"),
    }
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
        label: "Quét mã đơn và upload ảnh đóng gói".into(),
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

/// The AI that reads the codes, or why photos have to wait instead of being marked as read.
async fn reader(state: &AppState) -> Result<Vilao, String> {
    let config = state.config.read().await;
    let model = config
        .active_ai_model()
        .ok_or("Bật AI trong Cài đặt để đọc mã đơn")?;
    Vilao::from_store(state.secrets.as_ref(), model).map_err(|error| error.to_string())
}

/// Photos sent to the AI in one question.
const AI_BATCH: usize = 30;

/// A code, or why this photo is held for review.
type Reading = Result<String, String>;

/// What one request read; `broken` is set when nothing more can be read for now.
#[derive(Default)]
struct Batch {
    read: Vec<(String, Reading)>,
    broken: Option<String>,
}

async fn load(state: &AppState, photo: &store::Photo) -> AppResult<image::DynamicImage> {
    let relative = photo
        .local_file_path
        .as_deref()
        .ok_or_else(|| AppError::Validation("Không còn ảnh trên máy".into()))?;
    let path = crate::storage::safe_join(&state.paths.media_original_dir, relative)?;
    let bytes = tokio::fs::read(path).await?;
    tokio::task::spawn_blocking(move || crate::artwork::frames::decode(&bytes))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
        .ok_or_else(|| AppError::Validation("Không đọc được file ảnh".into()))
}

fn label_reading(read: &ai::LabelRead) -> Reading {
    order_id::from_ai(read.label_found, &read.codes).map_err(str::to_string)
}

/// Asks about all photos at once; the ones left without an answer or code are then asked alone.
async fn read_ai(state: &AppState, ai: &Vilao, photos: &[store::Photo]) -> Batch {
    let mut batch = Batch::default();
    let mut ids = Vec::new();
    let mut pictures = Vec::new();
    for photo in photos {
        let picture = load(state, photo)
            .await
            .map_err(|e| e.to_string())
            .and_then(|image| ai::encode_within(&image, ai::LABEL_SIDE).map_err(|e| e.to_string()));
        match picture {
            Ok(picture) => {
                ids.push(photo.media_id.clone());
                pictures.push(picture);
            }
            Err(reason) => batch.read.push((photo.media_id.clone(), Err(reason))),
        }
    }
    if pictures.is_empty() {
        return batch;
    }
    let answers = match ai.order_codes(&pictures).await {
        Ok(answers) => answers,
        Err(error) if error.of_this_picture() => Vec::new(),
        Err(error) => {
            batch.broken = Some(error.to_string());
            return batch;
        }
    };
    let mut answers = answers.into_iter();
    let grouped = pictures.len() > 1;
    for (id, picture) in ids.into_iter().zip(pictures) {
        if let Some(read) = answers.next().flatten() {
            let reading = label_reading(&read);
            // Small label text is often lost in a group: a label seen but not read is asked alone.
            if !(grouped && read.label_found && reading.is_err()) {
                batch.read.push((id, reading));
                continue;
            }
        }
        let reading = match ai.order_codes(std::slice::from_ref(&picture)).await {
            Ok(alone) => alone
                .first()
                .and_then(Option::as_ref)
                .map_or_else(|| Err(AiError::BadAnswer.to_string()), label_reading),
            Err(error) if error.of_this_picture() => Err(error.to_string()),
            Err(error) => {
                batch.broken = Some(error.to_string());
                break;
            }
        };
        batch.read.push((id, reading));
    }
    batch
}

/// Photos of one Telegram album together, albums in the order their first photo appears.
fn by_album(photos: Vec<store::Photo>) -> Vec<Vec<store::Photo>> {
    let mut albums: Vec<Vec<store::Photo>> = Vec::new();
    let mut indexes = std::collections::HashMap::new();
    for photo in photos {
        let index = *indexes.entry(photo.album.clone()).or_insert_with(|| {
            albums.push(Vec::new());
            albums.len() - 1
        });
        albums[index].push(photo);
    }
    albums
}

/// Photos read plus photos sent, out of everything this pass has to do.
fn report(progress: &Progress) {
    let s = status();
    let done = (s.scanned + s.uploaded + s.failed) * 100 / (s.total + s.ready).max(1);
    progress.set(done.min(100) as u8);
}

async fn same_account(state: &AppState, account: i64) -> bool {
    state
        .telegram
        .active()
        .await
        .is_some_and(|(id, _)| id == account)
}

/// Reads album by album and hands each one over as soon as its last photo is read.
/// While scanning is stopped, photos read earlier still go to the uploader.
async fn scan_albums(
    state: &AppState,
    progress: &Progress,
    albums: Vec<Vec<store::Photo>>,
    uploads: tokio::sync::mpsc::UnboundedSender<Vec<store::Photo>>,
) -> AppResult<()> {
    let reader = reader(state).await;
    // Unread photos in reading order, taken a request at a time across albums.
    let mut unread: VecDeque<store::Photo> = albums
        .iter()
        .flatten()
        .filter(|p| !order_id::is_read(p.scan_version.as_deref()))
        .cloned()
        .collect();
    let mut read: HashMap<String, Reading> = HashMap::new();
    // Set once the AI cannot be used; photos read earlier are still uploaded.
    let mut broken = None;
    for album in albums {
        let mut ready = Vec::new();
        for photo in album {
            if !order_id::is_read(photo.scan_version.as_deref()) {
                if !read.contains_key(&photo.media_id) {
                    if broken.is_some() || store::stopped(&state.db, store::Step::Scan).await? {
                        continue;
                    }
                    while unread.front().is_some_and(|p| p.media_id != photo.media_id) {
                        unread.pop_front();
                    }
                    let next: Vec<_> = unread.drain(..AI_BATCH.min(unread.len())).collect();
                    let batch = match &reader {
                        Ok(ai) => read_ai(state, ai, &next).await,
                        Err(reason) => Batch {
                            broken: Some(reason.clone()),
                            ..Batch::default()
                        },
                    };
                    broken = batch.broken;
                    read.extend(batch.read);
                }
                // Readings already paid for are saved even when scanning was stopped meanwhile.
                let Some(reading) = read.remove(&photo.media_id) else {
                    continue;
                };
                let result = reading.as_ref().map(String::clone).map_err(String::as_str);
                store::scan_result(&state.db, &photo.media_id, result).await?;
            }
            if store::code_to_send(&state.db, &photo.media_id)
                .await?
                .is_none()
            {
                update(|s| s.held += 1);
            } else if enabled(state).await && photo.last_attempt_ms <= jobs::now_ms() - 60_000 {
                update(|s| s.ready += 1);
                ready.push(photo);
            }
            update(|s| s.scanned += 1);
            report(progress);
        }
        if !ready.is_empty() {
            // The uploader only goes away when it stopped; reading the rest is still useful.
            let _ = uploads.send(ready);
        }
    }
    update(|s| {
        if s.ready > 0 {
            s.phase = "uploading".into();
        }
    });
    match broken {
        Some(reason) => Err(AppError::Validation(reason)),
        None => Ok(()),
    }
}

async fn upload_albums(
    state: &AppState,
    progress: &Progress,
    account: i64,
    mut albums: tokio::sync::mpsc::UnboundedReceiver<Vec<store::Photo>>,
) -> AppResult<()> {
    let mut connected = None;
    while let Some(album) = albums.recv().await {
        for photo in album {
            if !same_account(state, account).await {
                return Ok(());
            }
            // Stopped by the user: leave it for a later pass.
            if !enabled(state).await {
                continue;
            }
            if connected.is_none() {
                connected = Some(connection(state).await?);
            }
            let Some((base, client, token)) = connected.as_ref() else {
                return Ok(());
            };
            let _upload = crate::commands::upload::UPLOADING.lock().await;
            if !enabled(state).await || !same_account(state, account).await {
                continue;
            }
            let _sending = {
                let _claim = CLAIM.lock().await;
                Sending::start(&photo.media_id)
            };
            // What the user did since the scan wins: skipped, uploaded or given another code.
            let Some(code) = store::code_to_send(&state.db, &photo.media_id).await? else {
                update(|s| s.ready = s.ready.saturating_sub(1));
                continue;
            };
            let result = crate::upload::packaging::send(
                &state.db,
                &state.paths.media_original_dir,
                client,
                token,
                base,
                account,
                &photo.media_id,
                &code,
            )
            .await;
            match result {
                Ok(_) => {
                    update(|s| s.uploaded += 1);
                    like(state, &photo.media_id).await;
                    cleanup(state).await;
                }
                Err(error) => {
                    if let AppError::Industry(ref e) = error {
                        session::on_api_error(state.secrets.as_ref(), e);
                    }
                    store::hold(&state.db, &photo.media_id, &error.to_string()).await?;
                    update(|s| {
                        s.failed += 1;
                        s.held += 1;
                        s.message = Some(error.to_string());
                    });
                }
            }
            report(progress);
        }
    }
    Ok(())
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
    let account = state
        .telegram
        .active()
        .await
        .map(|(id, _)| id)
        .ok_or_else(|| AppError::Validation("Chưa đăng nhập Telegram".into()))?;
    store::reread_without_code(&state.db).await?;
    let photos = store::pending(&state.db, account).await?;
    let snapshot: std::collections::BTreeSet<_> =
        photos.iter().map(|p| p.media_id.clone()).collect();
    update(|s| s.total = photos.len());
    // Reading and uploading run side by side: an album is sent while the next one is read.
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let (read, sent) = tokio::join!(
        scan_albums(state, progress, by_album(photos), sender),
        upload_albums(state, progress, account, receiver),
    );
    read?;
    sent?;
    let pending = store::pending(&state.db, account).await?;
    let scanning = !store::stopped(&state.db, store::Step::Scan).await?;
    let downloading = !store::stopped(&state.db, store::Step::Download).await?;
    let more = (downloading && store::busy(&state.db, account).await?)
        || pending.iter().any(|p| !snapshot.contains(&p.media_id));
    if more && (scanning || enabled(state).await) {
        update(|s| s.phase = "waiting".into());
        return Ok(Outcome::Defer {
            reason: "PACKAGING_NEW_PHOTOS".into(),
            delay: Duration::from_secs(5),
        });
    }
    update(|s| {
        s.phase = if scanning { "done" } else { "stopped" }.into();
        s.held = pending.len();
    });
    progress.set(100);
    Ok(Outcome::Done)
}

impl Handler {
    async fn has_photos_to_scan(&self) -> bool {
        let Some(state) = self.app.try_state::<AppState>() else {
            return false;
        };
        let Some((account, _)) = state.telegram.active().await else {
            return false;
        };
        // Without the AI nothing can be read, so no pass is queued by itself.
        state.config.read().await.active_ai_model().is_some()
            && matches!(store::stopped(&self.db, store::Step::Scan).await, Ok(false))
            && store::counts(&self.db, account)
                .await
                .is_ok_and(|c| c.to_scan > 0)
    }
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
        // Also covers deletions that failed earlier and photos uploaded by an older version.
        if let Some(state) = self.app.try_state::<AppState>() {
            cleanup(&state).await;
        }
        let uploading = crate::config::store::load_or_init(&self.config_file)
            .is_ok_and(|c| c.packaging_auto_upload_enabled && !c.dry_run);
        if uploading || self.has_photos_to_scan().await {
            if let Err(e) = request(&self.db).await {
                tracing::warn!(code = e.code(), "cannot schedule packaging scan");
            }
        }
    }
}
