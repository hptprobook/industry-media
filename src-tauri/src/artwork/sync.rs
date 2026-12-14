//! The `artwork_index` job: read the Media queue from Industry (read only), download the artwork
//! that is new and read its text, then do the same for the downloaded photos and videos: text
//! first (fast), image vectors after (slow).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use image::DynamicImage;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

use super::cutout;
use super::fetch::Fetcher;
use super::frames;
use super::ocr::TextReader;
use super::service::Embedding;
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
    let orders: Vec<NewOrder> = orders.into_iter().map(|o| o.order).collect();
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

/// The pictures followed by the product-only view of those that have one.
#[cfg(test)]
async fn with_media_views(pictures: Vec<DynamicImage>) -> Result<Vec<DynamicImage>, Outcome> {
    tokio::task::spawn_blocking(move || cutout::media_views(pictures))
        .await
        .map_err(|_| Outcome::Retry("ARTWORK_CUTOUT_FAILED".into()))
}

async fn with_artwork_views(image: DynamicImage) -> Result<Vec<DynamicImage>, Outcome> {
    tokio::task::spawn_blocking(move || cutout::artwork_views(image))
        .await
        .map_err(|_| Outcome::Retry("ARTWORK_CUTOUT_FAILED".into()))
}

async fn index_text_variants(
    db: &SqlitePool,
    cache: &Path,
    reader: &dyn TextReader,
) -> Result<(), Outcome> {
    if !reader.available() {
        return Ok(());
    }
    let rows:Vec<(String,String)>=sqlx::query_as("SELECT DISTINCT f.sha256,t.text FROM artwork_files f JOIN artwork_texts t ON t.sha256=f.sha256 LEFT JOIN artwork_text_variants v ON v.sha256=f.sha256 WHERE f.state='ready' AND v.sha256 IS NULL")
        .fetch_all(db).await.map_err(|e|Outcome::Retry(e.to_string()))?;
    for (sha, text) in rows {
        let variants = if super::personalization::meaningful(&super::personalization::tokens(&text))
        {
            let full = full_artwork_path(cache, &sha);
            let file = if full.is_file() {
                full
            } else {
                thumb_path(cache, &sha)
            };
            let bytes = tokio::fs::read(file)
                .await
                .map_err(|_| Outcome::Retry("ARTWORK_CACHE_IO".into()))?;
            let image =
                frames::decode(&bytes).ok_or_else(|| Outcome::Retry("ARTWORK_NOT_IMAGE".into()))?;
            let panels = tokio::task::spawn_blocking(move || cutout::text_panels(&image))
                .await
                .map_err(|e| Outcome::Retry(e.to_string()))?;
            let mut texts = Vec::new();
            for panel in panels {
                texts.push(
                    reader
                        .read_artwork(vec![panel])
                        .await
                        .map_err(|e| Outcome::Retry(e.code().into()))?,
                );
            }
            texts
        } else {
            Vec::new()
        };
        let json = serde_json::to_string(&variants).map_err(|e| Outcome::Retry(e.to_string()))?;
        sqlx::query("INSERT INTO artwork_text_variants(sha256,variants) VALUES(?,?) ON CONFLICT(sha256) DO UPDATE SET variants=excluded.variants")
            .bind(sha).bind(json).execute(db).await.map_err(|e|Outcome::Retry(e.to_string()))?;
    }
    Ok(())
}

/// Downloads, reads and embeds what is missing. A bad picture is recorded and does not stop the rest.
pub(super) async fn index_pictures(
    db: &SqlitePool,
    cache_dir: &Path,
    fetcher: &dyn Fetcher,
    embedding: &dyn Embedding,
    reader: &dyn TextReader,
    progress: &Progress,
) -> Result<(), Outcome> {
    let local = |e: crate::core::AppError| Outcome::Retry(e.code().into());
    let wanted = store::wanted(db).await.map_err(local)?;
    let total = wanted.len().max(1);
    for (done, item) in wanted.into_iter().enumerate() {
        progress.set(u8::try_from(done * 100 / total).unwrap_or(100));
        // Artwork cached before the full copy existed gets one; a failure keeps the small one.
        if let Some(sha) = item.embedded_sha.as_deref().or(item.cached_sha.as_deref()) {
            let full = full_artwork_path(cache_dir, sha);
            if thumb_path(cache_dir, sha).is_file() && !full.is_file() {
                if let Ok(bytes) = fetcher.fetch(&item.url).await {
                    if digest(&bytes) == sha {
                        if let Some(image) = frames::decode(&bytes) {
                            let _ = write_jpeg(&image, &full, FULL_ARTWORK_SIDE);
                        }
                    }
                }
            }
        }
        // Embedded and read already, thumbnail still cached: nothing to download.
        if (item.text_read || !reader.available())
            && item
                .embedded_sha
                .as_deref()
                .is_some_and(|sha| thumb_path(cache_dir, sha).is_file())
        {
            continue;
        }
        // Reuse cached artwork when changing feature models; keep already-read text.
        if item.text_read || !reader.available() {
            if let Some(sha) = &item.cached_sha {
                let full = full_artwork_path(cache_dir, sha);
                let source = if full.is_file() {
                    full
                } else {
                    thumb_path(cache_dir, sha)
                };
                if let Ok(bytes) = tokio::fs::read(source).await {
                    if let Some(image) = frames::decode(&bytes) {
                        let views = with_artwork_views(image).await?;
                        match embedding
                            .cache_and_embed(views, cache_dir, &format!("art:{sha}"))
                            .await
                        {
                            Ok(vectors) => store::save_ready(db, &item.url, sha, &vectors)
                                .await
                                .map_err(local)?,
                            Err(error) => store::save_error(db, &item.url, "failed", error.code())
                                .await
                                .map_err(local)?,
                        }
                        continue;
                    }
                }
            }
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
        if write_jpeg(&image, &thumb_path(cache_dir, &sha), THUMB_SIDE)
            .and_then(|()| {
                write_jpeg(
                    &image,
                    &full_artwork_path(cache_dir, &sha),
                    FULL_ARTWORK_SIDE,
                )
            })
            .is_err()
        {
            return Err(Outcome::Retry("ARTWORK_CACHE_IO".into()));
        }
        // The full download is read, not the thumbnail: small lettering matters.
        if reader.available() {
            match reader.read_artwork(vec![image.clone()]).await {
                Ok(text) => store::save_artwork_text(db, &sha, &text)
                    .await
                    .map_err(local)?,
                Err(e) => tracing::warn!(code = e.code(), "artwork text not read"),
            }
        }
        let pictures = with_artwork_views(image).await?;
        match embedding
            .cache_and_embed(pictures, cache_dir, &format!("art:{sha}"))
            .await
        {
            Ok(vectors) => {
                store::save_ready(db, &item.url, &sha, &vectors)
                    .await
                    .map_err(local)?;
            }
            Err(e) => {
                store::save_error(db, &item.url, "failed", e.code())
                    .await
                    .map_err(local)?;
            }
        }
    }
    index_text_variants(db, cache_dir, reader).await?;
    progress.set(100);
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

/// Deletion can happen while a frame/OCR/model worker is running. Do not leave its late preview.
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
    let item = store::UnindexedMedia {
        id: media_id.into(),
        local_file_path: local_file_path.into(),
        mime_type: mime.into(),
    };
    let image = if mime.starts_with("video/") {
        // One frame is enough to show; reading all of them keeps the other previews waiting.
        let file = crate::storage::safe_join(media_dir, &item.local_file_path).ok()?;
        frames::video_still(&file).await.ok()?
    } else {
        pictures_of(media_dir, &item)
            .await
            .ok()?
            .into_iter()
            .next()?
    };
    write_jpeg(&image, &path, MEDIA_SIDE).ok()?;
    Some(path)
}

async fn pictures_of(
    media_dir: &Path,
    item: &store::UnindexedMedia,
) -> Result<Vec<DynamicImage>, &'static str> {
    match crate::storage::safe_join(media_dir, &item.local_file_path) {
        Ok(path) => frames::media_images(&path, &item.mime_type)
            .await
            .map_err(frames::FrameError::code),
        Err(_) => Err(frames::FrameError::Unreadable.code()),
    }
}

fn write_media_thumb(
    images: &[DynamicImage],
    cache_dir: &Path,
    media_id: &str,
) -> Result<(), Outcome> {
    match images.first() {
        Some(first) => write_jpeg(first, &media_thumb_path(cache_dir, media_id), MEDIA_SIDE)
            .map_err(|_| Outcome::Retry("ARTWORK_CACHE_IO".into())),
        None => Ok(()),
    }
}

/// Reads the text of the downloaded media not read yet. A bad file does not stop the rest.
#[cfg(test)]
pub(super) async fn read_media_text(
    db: &SqlitePool,
    media_dir: &Path,
    cache_dir: &Path,
    reader: &dyn TextReader,
    progress: &Progress,
) -> Result<(), Outcome> {
    if !reader.available() {
        return Ok(());
    }
    let local = |e: crate::core::AppError| Outcome::Retry(e.code().into());
    let waiting = store::unread_media(db).await.map_err(local)?;
    let total = waiting.len().max(1);
    for (done, item) in waiting.into_iter().enumerate() {
        progress.set(u8::try_from(done * 100 / total).unwrap_or(100));
        let result = match pictures_of(media_dir, &item).await {
            Ok(images) => {
                write_media_thumb(&images, cache_dir, &item.id)?;
                reader.read(images).await.map_err(|e| e.code())
            }
            Err(code) => Err(code),
        };
        store::save_media_text(db, &item.id, result.as_deref().map_err(|c| *c))
            .await
            .map_err(local)?;
        discard_removed_thumb(db, cache_dir, &item.id).await?;
    }
    progress.set(100);
    Ok(())
}

/// Embeds the downloaded media that have no vectors yet. A bad file does not stop the rest.
#[cfg(test)]
pub(super) async fn index_media(
    db: &SqlitePool,
    media_dir: &Path,
    cache_dir: &Path,
    embedding: &dyn Embedding,
    progress: &Progress,
) -> Result<(), Outcome> {
    let local = |e: crate::core::AppError| Outcome::Retry(e.code().into());
    let waiting = store::unindexed_media(db).await.map_err(local)?;
    let total = waiting.len().max(1);
    for (done, item) in waiting.into_iter().enumerate() {
        progress.set(u8::try_from(done * 100 / total).unwrap_or(100));
        let result = match pictures_of(media_dir, &item).await {
            Ok(images) => {
                write_media_thumb(&images, cache_dir, &item.id)?;
                let images = with_media_views(images).await?;
                match embedding.embed(images).await {
                    Ok(vectors) => Ok(vectors),
                    Err(e) => Err(e.code()),
                }
            }
            Err(code) => Err(code),
        };
        store::save_media(db, &item.id, result.as_deref().map_err(|c| *c))
            .await
            .map_err(local)?;
        discard_removed_thumb(db, cache_dir, &item.id).await?;
    }
    progress.set(100);
    Ok(())
}

pub struct ArtworkSyncHandler {
    pub db: SqlitePool,
    pub config_file: PathBuf,
    pub cache_dir: PathBuf,
    pub media_dir: PathBuf,
    pub secrets: Arc<dyn SecretStore>,
    pub http: Arc<HttpTransport>,
    pub fetcher: Arc<dyn Fetcher>,
    pub embedding: Arc<dyn Embedding>,
    pub reader: Arc<dyn TextReader>,
    pub app: tauri::AppHandle,
}

/// Process each pending media once, publishing OCR and image results immediately. In particular,
/// a video is decoded once for OCR and XFeat rather than once for every separate pass.
async fn process_media(
    db: &SqlitePool,
    media_dir: &Path,
    cache: &Path,
    embedding: &dyn Embedding,
    reader: &dyn TextReader,
    progress: &Progress,
) -> Result<(), Outcome> {
    use std::collections::{HashMap, HashSet};
    let local = |e: crate::core::AppError| Outcome::Retry(e.code().into());
    let unembedded = store::unindexed_media(db).await.map_err(local)?;
    let unread = if reader.available() {
        store::unread_media(db).await.map_err(local)?
    } else {
        Vec::new()
    };
    let needs_vectors: HashSet<_> = unembedded.iter().map(|m| m.id.clone()).collect();
    let needs_text: HashSet<_> = unread.iter().map(|m| m.id.clone()).collect();
    let mut seen = HashSet::new();
    let ordered: Vec<_> = unembedded
        .iter()
        .chain(&unread)
        .map(|m| m.id.clone())
        .filter(|id| seen.insert(id.clone()))
        .collect();
    let mut pending: HashMap<_, _> = unembedded
        .into_iter()
        .chain(unread)
        .map(|m| (m.id.clone(), m))
        .collect();
    let total = ordered.len().max(1);
    for (done, id) in ordered.into_iter().enumerate() {
        progress.set((done * 100 / total) as u8);
        let Some(item) = pending.remove(&id) else {
            continue;
        };
        if crate::telegram::library::file_of(db, &id)
            .await
            .map_err(local)?
            .is_none()
        {
            continue;
        }
        let images = match pictures_of(media_dir, &item).await {
            Ok(images) => images,
            Err(code) => {
                if needs_text.contains(&id) {
                    store::save_media_text(db, &id, Err(code))
                        .await
                        .map_err(local)?;
                }
                if needs_vectors.contains(&id) {
                    store::save_media(db, &id, Err(code)).await.map_err(local)?;
                }
                continue;
            }
        };
        write_media_thumb(&images, cache, &id)?;
        if needs_text.contains(&id) {
            let text = reader.read(images.clone()).await;
            store::save_media_text(db, &id, text.as_deref().map_err(|e| e.code()))
                .await
                .map_err(local)?;
        }
        if needs_vectors.contains(&id) {
            match embedding
                .cache_and_embed(
                    images,
                    cache,
                    &super::detail_cache::media_feature_id(&id, &item.mime_type),
                )
                .await
            {
                Ok(vectors) => store::save_media(db, &id, Ok(&vectors))
                    .await
                    .map_err(local)?,
                Err(e) => store::save_media(db, &id, Err(e.code()))
                    .await
                    .map_err(local)?,
            }
        }
        discard_removed_thumb(db, cache, &id).await?;
        if crate::telegram::library::file_of(db, &id)
            .await
            .map_err(local)?
            .is_none()
        {
            super::detail_cache::remove_media(cache, &id).await;
        } else if let Err(error) = super::detail_cache::index_media(db, cache, media_dir, &id).await
        {
            tracing::warn!(%error,"XFeat pair comparison failed");
        }
    }
    progress.set(100);
    Ok(())
}

impl ArtworkSyncHandler {
    async fn sync(&self, progress: &Progress, automatic: bool) -> Result<(), Outcome> {
        let fail = |code: &str| Outcome::Fail(code.into());
        let config =
            crate::config::store::load_or_init(&self.config_file).map_err(|e| fail(e.code()))?;
        let base = config
            .industry_base_url
            .ok_or_else(|| fail(IndustryError::NotConfigured.code()))?;
        let token = session::token_for(self.secrets.as_ref(), &base).map_err(|e| fail(e.code()))?;
        let client =
            HttpIndustryClient::new(self.http.clone(), &base).map_err(|e| fail(e.code()))?;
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
        index_pictures(
            &self.db,
            &self.cache_dir,
            self.fetcher.as_ref(),
            self.embedding.as_ref(),
            self.reader.as_ref(),
            progress,
        )
        .await?;
        process_media(
            &self.db,
            &self.media_dir,
            &self.cache_dir,
            self.embedding.as_ref(),
            self.reader.as_ref(),
            progress,
        )
        .await?;
        if let Some(model) = config.ai_model.as_deref().filter(|_| config.ai_enabled) {
            // Suggestions only, so automation is off and the built-in pair matching is skipped.
            let ai = super::ai::Ollama::new(&config.ai_url, model).map_err(|e| fail(e.code()))?;
            super::ai::index(&self.db, &self.cache_dir, &self.media_dir, &ai, |p| {
                progress.set(p)
            })
            .await
            .map_err(|error| {
                tracing::warn!(%error, "local AI matching failed");
                fail(error.code())
            })?;
            return Ok(());
        }
        let detail = if automatic {
            super::detail_cache::index_all(&self.db, &self.cache_dir, &self.media_dir).await
        } else {
            super::detail_cache::index(&self.db, &self.cache_dir, &self.media_dir).await
        };
        if let Err(error) = detail {
            if automatic {
                tracing::warn!(%error, "full matching failed; batch upload blocked");
                return Err(Outcome::Retry("ARTWORK_FULL_SCAN_FAILED".into()));
            }
            // Optional evidence must not hide baseline matches or fail the entire sync.
            tracing::warn!(%error, "detail matching unavailable; baseline retained");
        }
        // Bounded exact OCR recovery runs after geometric evidence is available, before assignment.
        if let Err(error) = super::identity_recheck::index(
            &self.db,
            &self.cache_dir,
            &self.media_dir,
            self.reader.as_ref(),
        )
        .await
        {
            tracing::warn!(%error, "identity reread unavailable; unverified pairs retained for review");
        }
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
        if automatic {
            match super::automation::work_pending(&self.db).await {
                Ok(true) => return super::automation::defer(),
                Err(error) => return Outcome::Fail(error.code().into()),
                Ok(false) => {}
            }
            super::automation::set_phase("scanning", None);
        }
        let before = match super::automation::downloaded_ids(&self.db).await {
            Ok(ids) => ids,
            Err(error) => return Outcome::Fail(error.code().into()),
        };
        if let Err(outcome) = self.sync(progress, automatic).await {
            if automatic {
                super::automation::set_phase(
                    "error",
                    Some("Quét chưa hoàn tất; chưa upload đợt này".into()),
                );
            }
            return outcome;
        }
        if automatic && super::automation::enabled(&state).await {
            match super::automation::after_scan(
                &self.db,
                &before,
                super::automation::finish(&state, &before),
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
