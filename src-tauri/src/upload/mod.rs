//! Phase 09: upload of the files the user gave to orders, one order at a time and only on their
//! click. The user works with order codes alone; Industry's upload takes a sub barcode, so the
//! first item of the order that accepts media is looked up behind it.
//!
//! The dry run only reads. An upload checks the order again, sends each file once and never retries.
//! When every chosen file got in, the order is sent for approval as the web does after an upload
//! (`PUT /media/complete`: CRM Pending Approval). Once that is confirmed the command layer likes the
//! posts on Telegram (`telegram::like`).
//!
//! An order in "QC error" is first moved to finish and loses all its media on Industry, then gets the
//! new files. What has to go is written down before the status changes.
//!
//! A file is sent under a name made from its content, so a copy already on the order is recognised
//! on Industry itself, also after a lost response or a crash.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use tokio_util::sync::CancellationToken;

use crate::core::{AppError, AppResult};
use crate::industry::client::{MediaUpload, MAX_MEDIA_FILE_BYTES};
use crate::industry::dto::{permission, MediaCapture, SubItem};
use crate::industry::token::AccessToken;
use crate::industry::{IndustryClient, IndustryError, IndustryResult};
use crate::storage::paths::safe_join;
use crate::telegram::like::LikeReport;
use crate::telegram::media_policy::{extension_for, signature_matches, SIGNATURE_LEN};

pub mod cancel;
pub mod cleanup;
pub mod packaging;
pub mod supplement;
#[cfg(test)]
mod tests;

/// `MEDIA_UPLOAD_READY_STATUSES` of Industry's `media.service.ts`.
const READY_STATUSES: [&str; 7] = [
    "finish", "media", "qc", "packaged", "assize", "labeled", "shipped",
];
/// Industry's `StatusStepType.QC_ERROR`.
const QC_ERROR: &str = "qc-error";
/// Sub items of one order item that are read, in pages of 100.
const MAX_SUB_PAGES: u32 = 20;

/// Worst last, so the worst of two is their maximum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Upload,
    Review,
    Blocked,
    /// This very file is already on the order.
    Done,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilePlan {
    pub media_id: String,
    pub mime_type: String,
    pub size: Option<u64>,
    pub verdict: Verdict,
    pub reasons: Vec<String>,
    /// Set for a file that passed the local checks.
    #[serde(skip)]
    sha256: Option<[u8; 32]>,
    #[serde(skip)]
    path: PathBuf,
}

impl FilePlan {
    /// The name it has on Industry.
    fn upload_name(&self) -> Option<String> {
        let hex: String = self.sha256?[..8]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Some(format!("tele_{hex}.{}", extension_for(&self.mime_type)?))
    }

    fn mark(&mut self, verdict: Verdict, reason: impl Into<String>) {
        self.verdict = self.verdict.max(verdict);
        self.reasons.push(reason.into());
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderPlan {
    pub key: String,
    pub pw_order_id: Option<String>,
    pub status: Option<String>,
    /// Media the order already has on Industry.
    pub existing: Option<usize>,
    /// Some item is in "QC error": it is moved to finish before the upload.
    pub qc_error: bool,
    /// Media on Industry that the upload removes first.
    pub to_remove: usize,
    #[serde(skip)]
    remove: Vec<MediaCapture>,
    /// Remote files that survive this upload (old QC media never count toward the new set).
    #[serde(skip)]
    retained: Vec<MediaCapture>,
    /// Automatic uploads of neon SKUs require two photos. Refreshed from Industry SKU names.
    #[serde(skip)]
    min_images: usize,
    /// Ids written down by an earlier upload that did not finish removing.
    #[serde(skip)]
    stale: Vec<String>,
    /// Why nothing of this order can be uploaded.
    pub problem: Option<String>,
    pub files: Vec<FilePlan>,
    /// The sub barcode the files are sent with.
    #[serde(skip)]
    target: Option<String>,
    /// Industry's internal id, which approval takes.
    #[serde(skip)]
    order_id: Option<String>,
}

#[derive(Default)]
struct MediaKinds {
    images: usize,
    video: bool,
}

impl MediaKinds {
    fn add(&mut self, mime: &str) {
        let mime = mime
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        self.images += usize::from(mime.starts_with("image/"));
        self.video |= mime.starts_with("video/");
    }

    fn problem(&self, min_images: usize) -> Option<String> {
        if self.images >= min_images && self.video {
            return None;
        }
        if min_images > 1 {
            return Some("Đơn có SKU neon cần ít nhất 2 ảnh và 1 video để tự động upload và gửi Pending Approval".into());
        }
        let missing = match (self.images > 0, self.video) {
            (true, true) => return None,
            (true, false) => "Thiếu video",
            (false, true) => "Thiếu ảnh",
            (false, false) => "Thiếu ảnh và video",
        };
        Some(format!(
            "{missing}: mỗi đơn cần ít nhất 1 ảnh và 1 video để tự động upload và gửi Pending Approval"
        ))
    }
}

/// Count only server files that remain and valid files actually selected, not unrelated local
/// assignments or old QC captures that are about to be deleted. Unknown remote MIME proves neither.
fn media_requirement(
    order: &OrderPlan,
    chosen: Option<&[String]>,
    require_pair: bool,
) -> Option<String> {
    let mut slots = crate::artwork::selection::Slots::default();
    for file in &order.files {
        if chosen.is_none_or(|ids| ids.contains(&file.media_id)) && !slots.add(&file.mime_type) {
            return Some(
                "Bộ artwork mỗi đơn tối đa 4 ảnh và 1 video; bỏ chọn media vượt giới hạn".into(),
            );
        }
    }
    if !require_pair {
        return None;
    }
    let mut kinds = MediaKinds::default();
    for media in &order.retained {
        if let Some(mime) = &media.mime_type {
            kinds.add(mime);
        }
    }
    for file in &order.files {
        if chosen.is_none_or(|ids| ids.contains(&file.media_id))
            && matches!(file.verdict, Verdict::Upload | Verdict::Review)
        {
            kinds.add(&file.mime_type);
        }
    }
    kinds.problem(order.min_images)
}

#[derive(Debug, Serialize)]
pub struct DryRun {
    pub orders: Vec<OrderPlan>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub media_id: String,
    pub reason: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Outcome {
    #[serde(skip)]
    pub(crate) order_id: Option<String>,
    /// The order was moved from "QC error" to finish.
    pub reopened: bool,
    /// Industry media ids removed before the upload.
    pub removed: Vec<String>,
    /// Media ids Industry confirmed.
    pub uploaded: Vec<String>,
    pub failed: Vec<Failure>,
    /// Absent when approval was not asked for: some chosen file did not get in.
    pub approval: Option<Approval>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ApprovalState {
    /// CRM shows the order as Pending Approval.
    Confirmed,
    /// Some product of the order is not finished yet.
    StatusSkipped,
    Failed,
}

#[derive(Debug, Serialize)]
pub struct Approval {
    pub state: ApprovalState,
    pub reason: Option<String>,
    /// The order's files that are on Industry.
    #[serde(skip)]
    pub on_industry: Vec<String>,
    /// What was done on Telegram afterwards.
    pub like: Option<LikeReport>,
}

/// Remembers that approval of these files' order was confirmed.
pub async fn mark_approved(db: &SqlitePool, media_ids: &[String]) -> AppResult<()> {
    let mut tx = db.begin().await?;
    for id in media_ids {
        sqlx::query(
            "UPDATE artwork_confirmations
             SET approved_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE media_id = ?",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Files that were already on the order when it was checked.
fn already_there(order: &OrderPlan) -> impl Iterator<Item = String> + '_ {
    order
        .files
        .iter()
        .filter(|f| f.verdict == Verdict::Done)
        .map(|f| f.media_id.clone())
}

#[derive(sqlx::FromRow)]
struct Row {
    sub_barcode: String,
    pw_order_id: Option<String>,
    id: String,
    mime_type: String,
    file_size: Option<i64>,
    local_file_path: Option<String>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct MediaRef {
    pub media_id: String,
    pub mime_type: String,
}

#[derive(Debug, Serialize)]
pub struct OrderMedia {
    pub assigned: Vec<MediaRef>,
    /// Downloaded, in the same Telegram group as an assigned file, and given to no order.
    pub siblings: Vec<MediaRef>,
}

pub async fn order_media(db: &SqlitePool, pw_order_id: &str) -> AppResult<OrderMedia> {
    let assigned = sqlx::query_as(
        "SELECT m.id AS media_id, m.mime_type
         FROM artwork_confirmations a JOIN telegram_media m ON m.id = a.media_id
         WHERE a.pw_order_id = ?1 AND m.download_status = 'completed' AND NOT EXISTS(SELECT 1 FROM supplement_media s WHERE s.media_id=m.id)
         ORDER BY m.message_date, m.message_id",
    )
    .bind(pw_order_id)
    .fetch_all(db)
    .await?;
    let siblings = sqlx::query_as(
        "SELECT m.id AS media_id, m.mime_type FROM telegram_media m
         WHERE m.download_status = 'completed' AND m.local_file_path IS NOT NULL
           AND NOT EXISTS(SELECT 1 FROM supplement_media s WHERE s.media_id=m.id)
           AND NOT EXISTS (SELECT 1 FROM artwork_confirmations a WHERE a.media_id = m.id)
           AND EXISTS (
             SELECT 1 FROM artwork_confirmations a JOIN telegram_media o ON o.id = a.media_id
             WHERE a.pw_order_id = ?1 AND o.account_id = m.account_id
               AND o.chat_id = m.chat_id AND o.grouped_id = m.grouped_id)
         ORDER BY m.message_date, m.message_id",
    )
    .bind(pw_order_id)
    .fetch_all(db)
    .await?;
    Ok(OrderMedia { assigned, siblings })
}

/// The assigned files by order, each checked on disk. No network.
pub async fn local(db: &SqlitePool, media_dir: &Path) -> AppResult<Vec<OrderPlan>> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT a.sub_barcode, a.pw_order_id, m.id, m.mime_type, m.file_size, m.local_file_path
         FROM artwork_confirmations a
         JOIN telegram_media m ON m.id = a.media_id
         WHERE a.sub_barcode IS NOT NULL AND m.download_status = 'completed'
           AND EXISTS(SELECT 1 FROM telegram_chats c WHERE c.account_id=m.account_id AND c.chat_id=m.chat_id AND c.workflow='media') AND NOT EXISTS(SELECT 1 FROM packaging_results p WHERE p.media_id=m.id) AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=m.id)
         ORDER BY COALESCE(a.pw_order_id, a.sub_barcode), m.message_date, m.message_id",
    )
    .fetch_all(db)
    .await?;

    let mut orders: Vec<OrderPlan> = Vec::new();
    for row in rows {
        let path = row
            .local_file_path
            .as_deref()
            .and_then(|relative| safe_join(media_dir, relative).ok());
        let file = tokio::task::spawn_blocking(move || {
            checked_file(row.id, row.mime_type, row.file_size, path)
        })
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
        let key = row.pw_order_id.clone().unwrap_or(row.sub_barcode);
        match orders.last_mut() {
            Some(order) if order.key == key => order.files.push(file),
            _ => orders.push(OrderPlan {
                key,
                pw_order_id: row.pw_order_id,
                status: None,
                existing: None,
                problem: None,
                files: vec![file],
                target: None,
                order_id: None,
                qc_error: false,
                to_remove: 0,
                remove: Vec::new(),
                retained: Vec::new(),
                min_images: 1,
                stale: Vec::new(),
            }),
        }
    }
    cleanup::add_approval_retries(db, &mut orders).await?;
    for order in &mut orders {
        order.stale =
            sqlx::query_scalar("SELECT media_id FROM qc_stale_media WHERE pw_order_id = ?")
                .bind(&order.pw_order_id)
                .fetch_all(db)
                .await?;
    }
    Ok(orders)
}

fn checked_file(
    media_id: String,
    mime_type: String,
    expected: Option<i64>,
    path: Option<PathBuf>,
) -> FilePlan {
    let mut file = FilePlan {
        media_id,
        mime_type,
        size: None,
        verdict: Verdict::Upload,
        reasons: Vec::new(),
        sha256: None,
        path: path.clone().unwrap_or_default(),
    };
    let Some((path, size)) = path.and_then(|p| {
        let meta = std::fs::metadata(&p).ok().filter(|m| m.is_file())?;
        Some((p, meta.len()))
    }) else {
        file.mark(Verdict::Blocked, "Không còn file trên máy");
        return file;
    };
    file.size = Some(size);
    if size == 0 {
        file.mark(Verdict::Blocked, "File rỗng");
    } else if size > MAX_MEDIA_FILE_BYTES {
        file.mark(Verdict::Blocked, "File lớn hơn 128 MB, Industry không nhận");
    } else if expected.is_some_and(|e| u64::try_from(e).ok() != Some(size)) {
        file.mark(Verdict::Blocked, "Dung lượng khác với lúc tải, hãy tải lại");
    } else {
        match digest(&path) {
            Ok((head, sha256)) if signature_matches(&file.mime_type, &head) => {
                file.sha256 = Some(sha256);
            }
            Ok(_) => file.mark(Verdict::Blocked, "Nội dung file không đúng loại ảnh/video"),
            Err(_) => file.mark(Verdict::Blocked, "Không đọc được file"),
        }
    }
    file
}

/// The first bytes of a file and the hash of all of it.
fn digest(path: &Path) -> std::io::Result<(Vec<u8>, [u8; 32])> {
    use std::io::Read;
    let mut reader = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut head = Vec::with_capacity(SIGNATURE_LEN);
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        let missing = SIGNATURE_LEN.saturating_sub(head.len()).min(read);
        head.extend_from_slice(&buffer[..missing]);
        hasher.update(&buffer[..read]);
    }
    Ok((head, hasher.finalize().into()))
}

/// Checks every order against Industry. An order Industry does not answer for is held back; a
/// failure of the session or the connection ends the run, so a partial answer is never shown.
pub async fn check_remote(
    client: &dyn IndustryClient,
    token: &AccessToken,
    mut orders: Vec<OrderPlan>,
) -> IndustryResult<DryRun> {
    let user = client.current_user(token).await?;
    let may_upload = user.has_any_permission(&[permission::ORDERS_EDIT, permission::PACKAGE_EDIT]);
    let may_finish = user.has_any_permission(&[permission::ORDERS_EDIT]);
    let lookup = Lookup { client, token };

    for order in &mut orders {
        match lookup.order(order).await {
            Ok(()) => {}
            Err(
                e @ (IndustryError::NotFound
                | IndustryError::Rejected(_)
                | IndustryError::InvalidInput(_)),
            ) => order.problem = Some(format!("Không lấy được đơn trên Industry: {e}")),
            Err(e) => return Err(e),
        }
        if order.qc_error && !may_finish {
            order.problem = Some("Tài khoản này không có quyền chuyển đơn khỏi QC Lỗi".into());
        }
        if !may_upload {
            order.problem = Some("Tài khoản này không có quyền upload media".into());
        }
    }

    mark_copies(&mut orders);
    for order in &mut orders {
        if order.problem.is_none() {
            order.problem = media_requirement(order, None, false);
        }
        if let Some(problem) = &order.problem {
            for file in &mut order.files {
                file.mark(Verdict::Blocked, problem.clone());
            }
        }
    }
    Ok(DryRun { orders })
}

/// The same content chosen twice: for one order only the first is sent, for two orders it is a
/// likely mistake.
fn mark_copies(orders: &mut [OrderPlan]) {
    let mut owners: HashMap<[u8; 32], HashSet<&str>> = HashMap::new();
    for order in orders.iter() {
        for sha in order.files.iter().filter_map(|f| f.sha256) {
            owners.entry(sha).or_default().insert(&order.key);
        }
    }
    let shared: HashSet<[u8; 32]> = owners
        .into_iter()
        .filter_map(|(sha, keys)| (keys.len() > 1).then_some(sha))
        .collect();
    for order in orders {
        let mut seen = HashSet::new();
        for file in &mut order.files {
            let Some(sha) = file.sha256 else { continue };
            if !seen.insert(sha) {
                file.mark(Verdict::Blocked, "Trùng nội dung với file khác của đơn này");
            }
            if shared.contains(&sha) {
                file.mark(Verdict::Review, "Cùng nội dung cũng được gán cho đơn khác");
            }
        }
    }
}

struct Lookup<'a> {
    client: &'a dyn IndustryClient,
    token: &'a AccessToken,
}

impl Lookup<'_> {
    /// Finds where the files of this order would go and what the order already holds.
    async fn order(&self, order: &mut OrderPlan) -> IndustryResult<()> {
        let Some(pw) = order.pw_order_id.clone() else {
            order.problem = Some("Không biết mã đơn, hãy gán lại ở trang Album".into());
            return Ok(());
        };
        let detail = self.client.get_order_detail(self.token, &pw).await?;
        order.order_id = detail["orderId"].as_str().map(str::to_owned);
        let mut items = Vec::new();
        for child in detail["children"].as_array().into_iter().flatten() {
            let mut of_child = self.items_of(child).await?;
            of_child.sort_by(|a, b| a.sub_barcode.cmp(&b.sub_barcode));
            items.extend(of_child);
        }
        let neon = |sku: &str| sku.to_ascii_lowercase().contains("neon");
        order.min_images = if detail["children"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|child| child["sku"].as_str())
            .any(neon)
            || items
                .iter()
                .filter_map(|item| item.sku.as_deref())
                .any(neon)
        {
            2
        } else {
            1
        };
        order.qc_error = items.iter().any(|i| i.status.as_deref() == Some(QC_ERROR));
        // A "QC error" item takes media once it has been moved to finish.
        let ready = |i: &&SubItem| {
            i.status
                .as_deref()
                .is_some_and(|s| s == QC_ERROR || READY_STATUSES.contains(&s))
        };
        match items.iter().find(ready) {
            Some(item) => {
                order.target = Some(item.sub_barcode.clone());
                order.status = if order.qc_error {
                    Some(QC_ERROR.into())
                } else {
                    item.status.clone()
                };
            }
            None => {
                order.status = items.first().and_then(|i| i.status.clone());
                order.problem = Some(match &order.status {
                    Some(status) => format!(
                        "Đơn chưa hoàn thiện (trạng thái {status}), Industry chưa nhận media"
                    ),
                    None => "Đơn chưa có sản phẩm nào trên Industry để nhận media".into(),
                });
            }
        }

        // A file may have been put on any item of the order, here or on the web.
        let mut existing = Vec::new();
        for item in &items {
            let media = self
                .client
                .media_by_barcode(self.token, &item.sub_barcode)
                .await?;
            existing.extend(media);
        }
        if order.qc_error || !order.stale.is_empty() {
            if let Some(id) = &order.order_id {
                existing.extend(self.client.media_by_order(self.token, id).await?);
            }
        }
        let mut ids = HashSet::new();
        existing.retain(|m| ids.insert(m.id.clone()));
        order.existing = Some(existing.len());
        // What is about to be removed is no reason to hold a file back.
        let (remove, existing): (Vec<_>, Vec<_>) = existing
            .into_iter()
            .partition(|m| order.qc_error || order.stale.contains(&m.id));
        order.to_remove = remove.len();
        order.remove = remove;
        for media in &mut order.remove {
            media.pw_order_id.get_or_insert_with(|| pw.clone());
        }
        order.retained = existing;
        for file in &mut order.files {
            let name = file.upload_name();
            if name.is_some() && order.retained.iter().any(|m| m.file_name == name) {
                file.mark(Verdict::Done, "Đã upload lên đơn này");
            } else if file.size.is_some() && order.retained.iter().any(|m| m.size == file.size) {
                // Industry keeps no checksum: an equal size is the only trace of a web upload.
                file.mark(
                    Verdict::Review,
                    "Đơn đã có media cùng dung lượng, có thể đã upload rồi",
                );
            }
        }
        Ok(())
    }

    async fn items_of(&self, child: &serde_json::Value) -> IndustryResult<Vec<SubItem>> {
        let Some(id) = child["itemId"].as_str() else {
            return Err(IndustryError::Decode);
        };
        let mut items = Vec::new();
        for page_index in 1..=MAX_SUB_PAGES {
            let page = self
                .client
                .order_sub_items(self.token, id, page_index)
                .await?;
            let empty = page.data.is_empty();
            items.extend(page.data);
            if empty || items.len() as u64 >= page.total {
                break;
            }
        }
        Ok(items)
    }
}

/// Moves a "QC error" order to finish and removes its old media. The list is saved first: after
/// the status change nothing on Industry says which media are old.
async fn replace_old_media(
    db: &SqlitePool,
    client: &dyn IndustryClient,
    token: &AccessToken,
    order: &OrderPlan,
    outcome: &mut Outcome,
) -> Result<(), Replace> {
    let (Some(pw), Some(order_id)) = (&order.pw_order_id, &order.order_id) else {
        return Err(Replace::Industry(IndustryError::Decode));
    };
    let mut tx = db.begin().await?;
    for media in &order.remove {
        sqlx::query("INSERT OR IGNORE INTO qc_stale_media (pw_order_id, media_id) VALUES (?, ?)")
            .bind(pw)
            .bind(&media.id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    if order.qc_error {
        client.finish_qc_error(token, order_id).await?;
        outcome.reopened = true;
    }
    for media in &order.remove {
        client.delete_media(token, media).await?;
        outcome.removed.push(media.id.clone());
    }
    sqlx::query("DELETE FROM qc_stale_media WHERE pw_order_id = ?")
        .bind(pw)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, thiserror::Error)]
enum Replace {
    #[error("{0}")]
    Industry(#[from] IndustryError),
    #[error("{0}")]
    Local(#[from] sqlx::Error),
}

/// Uploads the chosen files of one order, after checking it again. Only files that are still
/// "upload" or "review" are sent, one request each. The first failure stops the rest.
pub async fn upload_order(
    db: &SqlitePool,
    client: &dyn IndustryClient,
    token: &AccessToken,
    order: OrderPlan,
    chosen: &[String],
) -> IndustryResult<Outcome> {
    upload_selected(db, client, token, order, chosen, true).await
}

/// Automatic batches never accept a duplicate that requires a human decision.
pub async fn upload_automatic_order(
    db: &SqlitePool,
    client: &dyn IndustryClient,
    token: &AccessToken,
    order: OrderPlan,
    chosen: &[String],
) -> IndustryResult<Outcome> {
    upload_selected(db, client, token, order, chosen, false).await
}

async fn upload_selected(
    db: &SqlitePool,
    client: &dyn IndustryClient,
    token: &AccessToken,
    order: OrderPlan,
    chosen: &[String],
    allow_review: bool,
) -> IndustryResult<Outcome> {
    // A legacy overfilled assignment must not prevent sending an explicitly reduced valid set.
    let mut order = order;
    order.files.retain(|file| chosen.contains(&file.media_id));
    let mut run = check_remote(client, token, vec![order]).await?;
    let mut outcome = Outcome::default();
    let Some(order) = run.orders.pop() else {
        return Ok(outcome);
    };
    outcome.order_id = order.order_id.clone();
    // Check the exact selection, before uploading, reopening QC or deleting any old file.
    if let Some(reason) = media_requirement(&order, Some(chosen), !allow_review) {
        let reason = order.problem.clone().unwrap_or(reason);
        outcome.failed = chosen
            .iter()
            .map(|id| Failure {
                media_id: id.clone(),
                reason: reason.clone(),
            })
            .collect();
        return Ok(outcome);
    }
    if !allow_review
        && (order.problem.is_some()
            || chosen.iter().any(|id| {
                !order.files.iter().any(|f| {
                    &f.media_id == id && matches!(f.verdict, Verdict::Upload | Verdict::Done)
                })
            }))
    {
        outcome.failed = chosen
            .iter()
            .map(|id| Failure {
                media_id: id.clone(),
                reason: order.problem.clone().unwrap_or_else(|| {
                    "Đợt tự động giữ lại đơn có file bị chặn hoặc cần xem lại".into()
                }),
            })
            .collect();
        return Ok(outcome);
    }
    // Asked again before every step that changes something on Industry.
    let cancelled = || order.pw_order_id.as_deref().is_some_and(cancel::requested);
    if cancelled() {
        outcome.failed = chosen
            .iter()
            .map(|id| Failure {
                media_id: id.clone(),
                reason: cancel::REASON.into(),
            })
            .collect();
        return Ok(outcome);
    }
    let mut stopped = false;
    if order.qc_error || !order.stale.is_empty() {
        // Nothing is removed unless every chosen file can be sent afterwards.
        let sendable = |id: &String| {
            order.files.iter().any(|f| {
                &f.media_id == id && matches!(f.verdict, Verdict::Upload | Verdict::Review)
            })
        };
        if order.problem.is_some() || chosen.is_empty() || !chosen.iter().all(sendable) {
            outcome.failed = chosen
                .iter()
                .map(|id| Failure {
                    media_id: id.clone(),
                    reason: order
                        .problem
                        .clone()
                        .unwrap_or_else(|| "Không gửi: có file đã chọn không gửi được".into()),
                })
                .collect();
            return Ok(outcome);
        }
        if let Err(error) = replace_old_media(db, client, token, &order, &mut outcome).await {
            let refused = matches!(
                error,
                Replace::Industry(IndustryError::Unauthorized | IndustryError::Forbidden)
            );
            // Returned as an error so that a rejected session is dropped.
            match error {
                Replace::Industry(error) if refused && !outcome.reopened => return Err(error),
                error => {
                    outcome.failed = chosen
                        .iter()
                        .map(|id| Failure {
                            media_id: id.clone(),
                            reason: format!(
                                "Chưa gửi vì chưa chuyển trạng thái/xoá hết media cũ: {error}"
                            ),
                        })
                        .collect();
                    return Ok(outcome);
                }
            }
        }
    }
    for file in &order.files {
        if !chosen.contains(&file.media_id) {
            continue;
        }
        if file.verdict == Verdict::Done {
            outcome.uploaded.push(file.media_id.clone());
            continue;
        }
        let fail = |reason: String| Failure {
            media_id: file.media_id.clone(),
            reason,
        };
        let (Some(sub_barcode), Some(file_name), Verdict::Upload | Verdict::Review) =
            (&order.target, file.upload_name(), file.verdict)
        else {
            let reason = file.reasons.join("; ");
            outcome.failed.push(fail(format!("Không gửi: {reason}")));
            continue;
        };
        // A file already on its way finishes; the ones after it are not sent.
        if cancelled() {
            outcome.failed.push(fail(cancel::REASON.into()));
            continue;
        }
        if stopped {
            outcome
                .failed
                .push(fail("Chưa gửi vì file trước bị lỗi".into()));
            continue;
        }
        let upload = MediaUpload {
            sub_barcode: sub_barcode.clone(),
            path: file.path.clone(),
            file_name: file_name.clone(),
            mime_type: file.mime_type.clone(),
        };
        let sent = client
            .upload_media(token, &upload, None, &CancellationToken::new())
            .await;
        let reason = match sent {
            Ok(result) if !result.uploaded.is_empty() => {
                outcome.uploaded.push(file.media_id.clone());
                continue;
            }
            Ok(result) => result
                .failed
                .into_iter()
                .find_map(|f| f.reason)
                .unwrap_or_else(|| "Industry không xác nhận đã nhận file".into()),
            Err(error) => {
                // The response can be lost after the file was saved: ask before saying it failed.
                let saved = client
                    .media_by_barcode(token, sub_barcode)
                    .await
                    .is_ok_and(|m| m.iter().any(|m| m.file_name.as_deref() == Some(&file_name)));
                if saved {
                    outcome.uploaded.push(file.media_id.clone());
                    continue;
                }
                let refused = matches!(
                    error,
                    IndustryError::Unauthorized | IndustryError::Forbidden
                );
                // Returned as an error so that a rejected session is dropped.
                if refused && outcome.uploaded.is_empty() {
                    return Err(error);
                }
                format!("{error}. Chưa rõ Industry đã lưu file chưa: đợi vài phút rồi Chạy thử lại")
            }
        };
        outcome.failed.push(fail(reason));
        stopped = true;
    }
    if !outcome.uploaded.is_empty() && outcome.failed.is_empty() && !cancelled() {
        // The files are in whatever happens here, so a failure is reported beside them.
        outcome.approval = Some(match approve(client, token, &order, !allow_review).await {
            Ok(approval) => approval,
            Err(error) => Approval {
                state: ApprovalState::Failed,
                reason: Some(error.to_string()),
                on_industry: Vec::new(),
                like: None,
            },
        });
        if let Some(approval) = &mut outcome.approval {
            approval.on_industry = already_there(&order)
                .chain(outcome.uploaded.iter().cloned())
                .collect();
        }
    }
    Ok(outcome)
}

/// Asks again for approval of an order that already holds files sent from here.
pub async fn resend_approval(
    client: &dyn IndustryClient,
    token: &AccessToken,
    order: OrderPlan,
) -> IndustryResult<Approval> {
    let run = check_remote(client, token, vec![order]).await?;
    let order = run
        .orders
        .iter()
        .find(|o| {
            o.files.iter().any(|f| f.verdict == Verdict::Done)
                || (o.files.is_empty() && o.order_id.is_some())
        })
        .ok_or_else(|| {
            IndustryError::InvalidInput("Đơn chưa có file nào được upload từ app".into())
        })?;
    let mut approval = approve(client, token, &order, false).await?;
    approval.on_industry = already_there(order).collect();
    Ok(approval)
}

async fn approve(
    client: &dyn IndustryClient,
    token: &AccessToken,
    order: &OrderPlan,
    require_pair: bool,
) -> IndustryResult<Approval> {
    let Some(id) = order.order_id.as_deref() else {
        return Err(IndustryError::Decode);
    };
    // Re-read the order status and, for automatic uploads, verify the pair still exists.
    let mut actual = order.clone();
    actual.files.clear();
    actual.problem = None;
    Lookup { client, token }.order(&mut actual).await?;
    if let Some(reason) = actual
        .problem
        .clone()
        .or_else(|| media_requirement(&actual, Some(&[]), require_pair))
    {
        return Err(IndustryError::InvalidInput(reason));
    }
    if actual.qc_error || !actual.remove.is_empty() {
        return Err(IndustryError::InvalidInput(
            "Đơn cần thay media QC; chưa gửi Pending Approval".into(),
        ));
    }
    let result = client.complete_media(token, &[id.to_owned()]).await?;
    let has = |ids: &[String]| ids.iter().any(|i| i == id);
    let state = if has(&result.completed_order_ids) {
        ApprovalState::Confirmed
    } else if has(&result.status_skipped_order_ids) {
        ApprovalState::StatusSkipped
    } else {
        ApprovalState::Failed
    };
    let reason = result
        .failed_orders
        .into_iter()
        .find(|f| f.order_id == id)
        .and_then(|f| f.reason);
    Ok(Approval {
        state,
        reason,
        on_industry: Vec::new(),
        like: None,
    })
}
