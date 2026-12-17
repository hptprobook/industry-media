//! The `artwork_index` job: read the Media queue from Industry (read only), download the artwork
//! that is new, make the previews of the downloaded photos and videos, then ask the AI which of
//! them belong to which order. This computer recognises nothing itself.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use image::DynamicImage;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

use super::fetch::Fetcher;
use super::frames;
use super::store::{self, NewOrder};
use crate::industry::dto::{PendingMediaItem, PendingMediaQuery};
use crate::industry::token::AccessToken;
use crate::industry::{session, HttpIndustryClient, HttpTransport, IndustryClient, IndustryError};
use crate::jobs::{self, Category, Job, JobHandler, NewJob, Outcome, Progress};
use crate::security::SecretStore;

const PAGE_SIZE: u32 = 100;
const MAX_PAGES: u32 = 30;
const THUMB_SIDE: u32 = 480;
/// Pictures made only to be looked at: kept large enough to judge an order by eye.
const MEDIA_SIDE: u32 = 960;
const FULL_ARTWORK_SIDE: u32 = 2000;
const JOB_TYPE: &str = "artwork.sync";
static QUEUE_REFRESH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Serialize fetch + replacement across background refresh and the heavy indexing job.
pub(super) async fn refresh_queue(
    db: &SqlitePool,
    client: &dyn IndustryClient,
    token: &AccessToken,
) -> crate::core::AppResult<()> {
    let _one = QUEUE_REFRESH.lock().await;
    let orders = read_queue(client, token).await?;
    let rejected: Vec<&str> = orders
        .iter()
        .filter(|o| o.qc_error)
        .filter_map(|o| o.order.pw_order_id.as_deref())
        .collect();
    // An order uploaded from here before and rejected since needs new media.
    store::reopen_orders(db, &rejected).await?;
    // Only finished orders take media; the "QC Lỗi" ones are read just to be reopened above.
    let orders: Vec<NewOrder> = orders
        .into_iter()
        .filter(|o| !o.qc_error)
        .map(|o| o.order)
        .collect();
    store::replace_orders(db, &orders).await?;
    tracing::info!(orders = orders.len(), "artwork queue read");
    Ok(())
}

/// Enqueues a sync unless one is already waiting or running.
pub async fn request_sync(db: &SqlitePool) -> crate::core::AppResult<bool> {
    enqueue_sync(db, &["pending", "running"]).await
}

/// For new orders: a running sync may already be past them, so only a waiting one is enough.
pub async fn request_follow_up_sync(db: &SqlitePool) -> crate::core::AppResult<bool> {
    enqueue_sync(db, &["pending"]).await
}

async fn enqueue_sync(db: &SqlitePool, busy_states: &[&str]) -> crate::core::AppResult<bool> {
    let mut tx = db.begin().await?;
    let busy: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM jobs WHERE type = ?1
           AND state IN (SELECT value FROM json_each(?2)))",
    )
    .bind(JOB_TYPE)
    .bind(serde_json::json!(busy_states).to_string())
    .fetch_one(&mut *tx)
    .await?;
    if busy {
        return Ok(false);
    }
    let now = jobs::now_ms();
    let job = NewJob {
        category: Category::ArtworkIndex,
        job_type: JOB_TYPE,
        label: "Lấy artwork đơn chờ Media và so ảnh".into(),
        payload: serde_json::json!({}),
        partition_key: None,
        priority: 0,
        max_attempts: 3,
        timeout_seconds: 3 * 3600,
        idempotency_key: format!("artwork:{now}"),
    };
    jobs::store::enqueue(&mut tx, &job, now).await?;
    tx.commit().await?;
    Ok(true)
}

/// The design files of an item. `mockup` is a sample listing photo, not the artwork.
fn design_refs(design: Option<&serde_json::Value>) -> Vec<(&'static str, String)> {
    design
        .and_then(|d| d.as_array())
        .into_iter()
        .flatten()
        .filter_map(|design| {
            let media = &design["media"];
            // The thumbnail is a picture even when the design file itself is not (cdr, pdf).
            ["thumb_url", "url"]
                .iter()
                .find_map(|k| media[k].as_str().map(str::trim).filter(|u| !u.is_empty()))
                .map(|url| ("design", url.to_string()))
        })
        .collect()
}

pub(super) fn order_of(item: PendingMediaItem) -> NewOrder {
    NewOrder {
        refs: design_refs(item.design.as_ref()),
        sub_barcode: item.sub_barcode,
        pw_order_id: item.pw_order_id,
        order_name: item.order_name,
        product_type: item.product_type,
        sku: item.sku,
    }
}

/// The items of `GET /orders/detail-order`. It has no sub barcodes, so the key is made here.
pub fn items_of_detail(pw_order_id: &str, detail: &serde_json::Value) -> Vec<NewOrder> {
    let text = |value: &serde_json::Value| value.as_str().map(str::to_string);
    detail["children"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(index, item)| NewOrder {
            sub_barcode: format!("order:{pw_order_id}:{}", index + 1),
            pw_order_id: Some(pw_order_id.to_string()),
            order_name: text(&detail["orderName"]).or_else(|| text(&item["productName"])),
            product_type: text(&item["productType"]),
            sku: text(&item["sku"]),
            refs: design_refs(item.get("design")),
        })
        .collect()
}

pub(super) struct QueueItem {
    pub order: NewOrder,
    pub qc_error: bool,
}

/// The finished orders, then those on the "QC Lỗi" tab; an item in both is listed once.
pub(super) async fn read_queue(
    client: &dyn IndustryClient,
    token: &AccessToken,
) -> Result<Vec<QueueItem>, IndustryError> {
    let mut orders: Vec<QueueItem> = Vec::new();
    let mut seen = HashSet::new();
    for qc_error in [false, true] {
        for page_index in 1..=MAX_PAGES {
            let query = PendingMediaQuery {
                page_index,
                total_item: PAGE_SIZE,
                q: None,
                lookback_days: None,
                qc_error,
            };
            let page = client.list_pending_media(token, &query).await?;
            let last = page.items.len() < PAGE_SIZE as usize;
            for item in page.items {
                if seen.insert(item.sub_barcode.clone()) {
                    orders.push(QueueItem {
                        qc_error: qc_error || item.status.as_deref() == Some("qc-error"),
                        order: order_of(item),
                    });
                }
            }
            if last {
                break;
            }
            if page_index == MAX_PAGES {
                return Err(IndustryError::InvalidInput(
                    "Danh sách đơn vượt giới hạn phân trang; chưa lấy đủ đơn".into(),
                ));
            }
        }
    }
    Ok(orders)
}

pub fn thumb_path(cache_dir: &Path, sha: &str) -> PathBuf {
    cache_dir.join(format!("{sha}.jpg"))
}

/// The copy of an artwork shown on screen; matching keeps using the small one.
pub fn full_artwork_path(cache_dir: &Path, sha: &str) -> PathBuf {
    cache_dir.join(format!("{sha}-full.jpg"))
}

/// An artwork as it is sent to the model at one size (see `ai::artwork_picture`).
pub fn sent_artwork_path(cache_dir: &Path, sha: &str, side: u32) -> PathBuf {
    cache_dir.join(format!("{sha}-{side}.jpg"))
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Never enlarges a picture.
fn write_jpeg(image: &DynamicImage, path: &Path, side: u32) -> std::io::Result<()> {
    let small = if image.width() > side || image.height() > side {
        image.thumbnail(side, side).to_rgb8()
    } else {
        image.to_rgb8()
    };
    let mut bytes = Vec::new();
    small
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Jpeg,
        )
        .map_err(std::io::Error::other)?;
    std::fs::write(path, bytes)
}

/// Downloads and resizes what is missing. A bad picture is recorded and does not stop the rest.
async fn cache_pictures(
    db: &SqlitePool,
    cache_dir: &Path,
    fetcher: &dyn Fetcher,
    progress: &Progress,
) -> Result<(), Outcome> {
    let local = |e: crate::core::AppError| Outcome::Retry(e.code().into());
    let wanted = store::wanted(db).await.map_err(local)?;
    let total = wanted.len().max(1);
    for (done, item) in wanted.into_iter().enumerate() {
        progress.set(u8::try_from(done * 100 / total).unwrap_or(100));
        if item.cached_sha.as_deref().is_some_and(|sha| {
            thumb_path(cache_dir, sha).is_file() && full_artwork_path(cache_dir, sha).is_file()
        }) {
            continue;
        }
        let bytes = match fetcher.fetch(&item.url).await {
            Ok(bytes) => bytes,
            Err(e) => {
                store::save_error(db, &item.url, "failed", e.code())
                    .await
                    .map_err(local)?;
                continue;
            }
        };
        let sha = digest(&bytes);
        let Some(image) = frames::decode(&bytes) else {
            store::save_error(db, &item.url, "unsupported", "ARTWORK_NOT_IMAGE")
                .await
                .map_err(local)?;
            continue;
        };
        write_jpeg(&image, &thumb_path(cache_dir, &sha), THUMB_SIDE)
            .and_then(|()| {
                write_jpeg(
                    &image,
                    &full_artwork_path(cache_dir, &sha),
                    FULL_ARTWORK_SIDE,
                )
            })
            .map_err(|_| Outcome::Retry("ARTWORK_CACHE_IO".into()))?;
        store::save_cached(db, &item.url, &sha)
            .await
            .map_err(local)?;
    }
    progress.set(100);
    Ok(())
}

/// The previews the screens show, without reading anything from them.
async fn cache_media_thumbs(
    db: &SqlitePool,
    media_dir: &Path,
    cache_dir: &Path,
) -> Result<(), Outcome> {
    let local = |e: crate::core::AppError| Outcome::Retry(e.code().into());
    for item in store::downloaded_files(db).await.map_err(local)? {
        ensure_media_thumb(
            media_dir,
            cache_dir,
            &item.id,
            &item.local_file_path,
            &item.mime_type,
        )
        .await;
        discard_removed_thumb(db, cache_dir, &item.id).await?;
    }
    Ok(())
}

/// Thumbnail of a downloaded media, shown next to the order it resembles.
pub fn media_thumb_path(cache_dir: &Path, media_id: &str) -> PathBuf {
    let name: String = media_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    cache_dir.join(format!("media-{name}-hd.jpg"))
}

/// Deletion can happen while a preview is being made. Do not leave its late preview.
async fn discard_removed_thumb(
    db: &SqlitePool,
    cache_dir: &Path,
    media_id: &str,
) -> Result<(), Outcome> {
    let available = crate::telegram::library::file_of(db, media_id)
        .await
        .map_err(|e| Outcome::Retry(e.code().into()))?
        .is_some();
    if !available {
        let _ = tokio::fs::remove_file(media_thumb_path(cache_dir, media_id)).await;
    }
    Ok(())
}

/// The cached preview of a media, made now if there is none.
pub async fn ensure_media_thumb(
    media_dir: &Path,
    cache_dir: &Path,
    media_id: &str,
    local_file_path: &str,
    mime: &str,
) -> Option<PathBuf> {
    let path = media_thumb_path(cache_dir, media_id);
    if path.is_file() {
        return Some(path);
    }
    let file = crate::storage::safe_join(media_dir, local_file_path).ok()?;
    let image = if mime.starts_with("video/") {
        // One frame is enough to show; reading all of them keeps the other previews waiting.
        frames::video_still(&file).await.ok()?
    } else {
        frames::media_images(&file, mime)
            .await
            .ok()?
            .into_iter()
            .next()?
    };
    write_jpeg(&image, &path, MEDIA_SIDE).ok()?;
    Some(path)
}

pub struct ArtworkSyncHandler {
    pub db: SqlitePool,
    pub config_file: PathBuf,
    pub cache_dir: PathBuf,
    pub media_dir: PathBuf,
    pub secrets: Arc<dyn SecretStore>,
    pub http: Arc<HttpTransport>,
    pub fetcher: Arc<dyn Fetcher>,
    pub app: tauri::AppHandle,
}

impl ArtworkSyncHandler {
    async fn sync(
        &self,
        progress: &Progress,
        automatic: bool,
        scan: impl Fn(super::describe::Scan),
    ) -> Result<(), Outcome> {
        let fail = |code: &str| Outcome::Fail(code.into());
        let config =
            crate::config::store::load_or_init(&self.config_file).map_err(|e| fail(e.code()))?;
        let base = config
            .industry_base_url
            .clone()
            .ok_or_else(|| fail(IndustryError::NotConfigured.code()))?;
        let token = session::token_for(self.secrets.as_ref(), &base).map_err(|e| fail(e.code()))?;
        let client =
            HttpIndustryClient::new(self.http.clone(), &base).map_err(|e| fail(e.code()))?;
        progress.step("Đọc hàng chờ Media từ Industry");
        refresh_queue(&self.db, &client, &token)
            .await
            .map_err(|error| {
                if let crate::core::AppError::Industry(ref api_error) = error {
                    session::on_api_error(self.secrets.as_ref(), api_error);
                }
                match error {
                    crate::core::AppError::Industry(IndustryError::Unauthorized) => {
                        fail(error.code())
                    }
                    _ => Outcome::Retry(error.code().into()),
                }
            })?;
        progress.step("Tải artwork của các đơn");
        cache_pictures(&self.db, &self.cache_dir, self.fetcher.as_ref(), progress).await?;
        progress.step("Tạo ảnh nhỏ cho ảnh/video");
        cache_media_thumbs(&self.db, &self.media_dir, &self.cache_dir).await?;
        let Some(model) = config.active_ai_model() else {
            return Ok(());
        };
        let ai = super::ai::Vilao::from_store(self.secrets.as_ref(), model)
            .map_err(|e| fail(e.code()))?;
        super::ai::index(
            &self.db,
            &self.cache_dir,
            &self.media_dir,
            &ai,
            automatic,
            |step| progress.step(step),
            |p| progress.set(p),
            scan,
        )
        .await
        .map_err(|error| {
            tracing::warn!(%error, "AI matching failed");
            fail(error.code())
        })?;
        Ok(())
    }
}

#[async_trait]
impl JobHandler for ArtworkSyncHandler {
    fn category(&self) -> Category {
        Category::ArtworkIndex
    }

    async fn run(&self, _job: &Job, progress: &Progress) -> Outcome {
        use tauri::Manager;
        let _pipeline = super::automation::PIPELINE.lock().await;
        let state = self.app.state::<crate::core::AppState>();
        let automatic = super::automation::enabled(&state).await;
        let _status = super::automation::RunGuard::new(automatic);
        // Downloads still running do not hold the scan back: albums not fully downloaded are left
        // for the next run, and only the final batch waits for them (`after_scan`).
        if automatic {
            super::automation::set_phase("scanning", None);
        }
        let before = match super::automation::downloaded_ids(&self.db).await {
            Ok(ids) => ids,
            Err(error) => return Outcome::Fail(error.code().into()),
        };
        // Albums settled during the scan go to `early`, which uploads every `EARLY_BATCH` orders.
        let (settled, mut events) = tokio::sync::mpsc::unbounded_channel();
        let scan = async move {
            self.sync(progress, automatic, |event| {
                let _ = settled.send(event);
            })
            .await
        };
        let feed = async {
            let mut unsettled: Option<HashSet<String>> = None;
            let mut sent = BTreeSet::new();
            let mut failed = None;
            while let Some(first) = events.recv().await {
                let mut next = Some(first);
                // Albums that finished while an upload ran are taken together.
                while let Some(event) = next {
                    match event {
                        super::describe::Scan::Asking(ids) => {
                            unsettled = Some(ids.into_iter().collect())
                        }
                        super::describe::Scan::Answered(ids) => {
                            if let Some(open) = &mut unsettled {
                                ids.iter().for_each(|id| {
                                    open.remove(id);
                                });
                            }
                        }
                    }
                    next = events.try_recv().ok();
                }
                let Some(open) = &unsettled else { continue };
                if !automatic || failed.is_some() {
                    continue;
                }
                if let Err(error) = super::automation::early(&state, &before, open, &mut sent).await
                {
                    tracing::warn!(%error, "early upload stopped");
                    failed = Some(error);
                }
            }
            (sent, failed)
        };
        let (scanned, (sent, early_failed)) = tokio::join!(scan, feed);
        if let Some(error) = early_failed {
            super::automation::set_phase("error", Some(error.to_string()));
            return Outcome::Fail(error.code().into());
        }
        if let Err(outcome) = scanned {
            if automatic {
                super::automation::set_phase(
                    "error",
                    Some("Quét chưa hoàn tất; chưa upload đợt này".into()),
                );
            }
            return outcome;
        }
        // Media still gathering for one AI question: `waiting::watch` queues the run that asks.
        match super::waiting::current(&self.db).await {
            Ok(Some(_)) if automatic => {
                super::automation::set_phase(
                    "waiting",
                    Some("Đang gom ảnh để hỏi AI; chưa upload".into()),
                );
                return Outcome::Done;
            }
            Ok(_) => {}
            Err(error) => return Outcome::Fail(error.code().into()),
        }
        if automatic && super::automation::enabled(&state).await {
            match super::automation::after_scan(
                &self.db,
                &before,
                super::automation::finish(&state, &before, &sent),
            )
            .await
            {
                Ok(false) => return super::automation::defer(),
                Ok(true) => {}
                Err(error) => {
                    super::automation::set_phase("error", Some(error.to_string()));
                    // Once effects can have started, never retry without a new full scan.
                    return Outcome::Fail(error.code().into());
                }
            }
        }
        Outcome::Done
    }
}
