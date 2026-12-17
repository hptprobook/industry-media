//! A scan uploads as it goes: once `EARLY_BATCH` orders have every file settled (their albums all
//! answered in this run) and verified, they are uploaded while the AI keeps reading other albums.
//! The rest waits for the entire pass to succeed. The existing artwork worker owns the batch, so
//! navigation cannot interrupt it and restarting the app always starts by scanning again. Upload
//! receipts provide remote reconciliation.
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use sqlx::SqlitePool;

use super::{matching::Matching, store};
use crate::audit::{self, Actor};
use crate::core::{AppError, AppResult, AppState};
use crate::jobs::Outcome;
use crate::upload::{self, Verdict};

/// Queue refresh, indexing and batch upload must not change the order universe concurrently.
pub static PIPELINE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static STATUS: Mutex<Option<BatchStatus>> = Mutex::new(None);
/// Orders ready together before they are uploaded in the middle of a scan.
pub const EARLY_BATCH: usize = 5;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchStatus {
    pub phase: String,
    pub planned_orders: usize,
    pub finished_orders: usize,
    pub uploaded_files: usize,
    pub failed_orders: usize,
    pub unmatched_files: usize,
    pub ambiguous_files: usize,
    pub current_order: Option<String>,
    pub message: Option<String>,
}

pub fn status() -> BatchStatus {
    STATUS.lock().unwrap().clone().unwrap_or_default()
}

fn update(f: impl FnOnce(&mut BatchStatus)) {
    f(STATUS
        .lock()
        .unwrap()
        .get_or_insert_with(BatchStatus::default));
}

pub fn set_phase(phase: &str, message: Option<String>) {
    update(|s| {
        s.phase = phase.into();
        s.message = message;
    });
}

/// Cancellation/timeout must not leave the UI reporting an upload that no longer exists.
pub struct RunGuard(bool);
impl RunGuard {
    pub fn new(active: bool) -> Self {
        if active {
            update(|s| *s = BatchStatus::default());
        }
        Self(active)
    }
}
impl Drop for RunGuard {
    fn drop(&mut self) {
        if self.0 {
            update(|s| {
                if matches!(s.phase.as_str(), "scanning" | "assigning" | "uploading") {
                    s.phase = "stopped".into();
                    s.message = Some(
                        "Đợt đã dừng; lượt tiếp theo sẽ quét lại toàn bộ trước khi upload".into(),
                    );
                }
            });
        }
    }
}

pub async fn enabled(state: &AppState) -> bool {
    let c = state.config.read().await;
    // The AI does the recognising, so without it there is nothing to upload.
    c.auto_upload_enabled && !c.dry_run && c.active_ai_model().is_some()
}

pub async fn work_pending(db: &SqlitePool) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM jobs j JOIN telegram_media m ON m.id=json_extract(j.payload,'$.mediaId')
         JOIN telegram_chats c ON c.account_id=m.account_id AND c.chat_id=m.chat_id
         WHERE j.category='download' AND j.state IN ('pending','running') AND c.workflow='media')
         OR EXISTS(SELECT 1 FROM telegram_chats WHERE monitored=1 AND backfill_remaining>0 AND workflow='media')",
    )
    .fetch_one(db)
    .await?)
}

pub async fn downloaded_ids(db: &SqlitePool) -> AppResult<BTreeSet<String>> {
    Ok(sqlx::query_scalar::<_, String>(
        "SELECT m.id FROM telegram_media m JOIN telegram_chats c ON c.account_id=m.account_id AND c.chat_id=m.chat_id
         WHERE m.download_status='completed' AND m.local_file_path IS NOT NULL AND c.workflow='media' AND NOT EXISTS(SELECT 1 FROM packaging_results p WHERE p.media_id=m.id) AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=m.id)",
    ).fetch_all(db).await?.into_iter().collect())
}

pub async fn ready(db: &SqlitePool, before: &BTreeSet<String>) -> AppResult<bool> {
    // New media downloaded while scanning needs a new complete pass.
    if work_pending(db).await? || downloaded_ids(db).await? != *before {
        return Ok(false);
    }
    let counts = store::counts(db).await?;
    if counts.pictures_waiting > 0
        || counts.pictures_failed > 0
        || counts.pictures_unsupported > 0
        || counts.orders_without_artwork > 0
    {
        return Err(AppError::Validation(
            "Có artwork chưa tải thành công; chưa upload đợt này".into(),
        ));
    }
    Ok(true)
}

pub fn defer() -> Outcome {
    set_phase(
        "waiting",
        Some("Chờ tải xong để chốt các đơn còn lại".into()),
    );
    // The next run scans again (answers are kept), so it need not come too soon.
    Outcome::Defer {
        reason: "AUTOMATION_WAITING_FOR_MEDIA".into(),
        delay: Duration::from_secs(20),
    }
}

/// The upload future is never polled when any download, late arrival or scan error remains.
pub async fn after_scan(
    db: &SqlitePool,
    before: &BTreeSet<String>,
    upload: impl std::future::Future<Output = AppResult<()>>,
) -> AppResult<bool> {
    if !ready(db, before).await? {
        return Ok(false);
    }
    upload.await?;
    Ok(true)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    media_id: String,
    sub_barcode: String,
    pw_order_id: String,
    rank: u32,
    words: Vec<String>,
    /// Confidence of the model, in percent.
    confidence: u32,
}

impl Candidate {
    fn strength(&self) -> (u32, usize) {
        (self.confidence, word_chars(&self.words))
    }
}

fn word_chars(words: &[String]) -> usize {
    words.iter().map(|w| w.chars().count()).sum()
}

/// Resolve across ALL orders, not the first order/card/page that has a match. Equal strongest
/// evidence for different remote orders is undecidable; never choose by iteration order.
fn choose(candidates: Vec<Candidate>) -> Option<Candidate> {
    let best = candidates.iter().max_by(|a, b| {
        a.strength()
            .cmp(&b.strength())
            .then_with(|| b.sub_barcode.cmp(&a.sub_barcode))
    })?;
    if candidates
        .iter()
        .any(|c| c.pw_order_id != best.pw_order_id && c.strength() == best.strength())
    {
        return None;
    }
    Some(best.clone())
}

async fn assign(db: &SqlitePool) -> AppResult<()> {
    let mut tx = db.begin().await?;
    super::selection::lock(&mut tx).await?;
    let replaceable: Vec<String> = sqlx::query_scalar(
        "SELECT a.media_id FROM artwork_confirmations a WHERE a.assignment_source='automatic' AND a.approved_at IS NULL AND NOT EXISTS(SELECT 1 FROM uploaded_media u WHERE u.media_id=a.media_id)")
        .fetch_all(&mut *tx).await?;
    let mut matching = Matching::load(db).await?;
    for media in &mut matching.media {
        if replaceable.contains(&media.info.id) {
            media.info.confirmed_sub_barcode = None;
        }
    }
    let held: Vec<(String, String)> = sqlx::query_as(
        "SELECT COALESCE(a.pw_order_id,a.sub_barcode),m.mime_type FROM artwork_confirmations a
         JOIN telegram_media m ON m.id=a.media_id WHERE a.sub_barcode IS NOT NULL
         AND a.media_id NOT IN (SELECT value FROM json_each(?))",
    )
    .bind(serde_json::json!(replaceable).to_string())
    .fetch_all(&mut *tx)
    .await?;
    let mut capacities: BTreeMap<String, super::selection::Slots> = BTreeMap::new();
    for (key, mime) in held {
        capacities.entry(key).or_default().add(&mime);
    }

    let mut by_media: BTreeMap<String, Vec<Candidate>> = BTreeMap::new();
    let mut unmatched = 0;
    let mut ambiguous = 0;
    for order in &matching.orders {
        // Pinned lookups can be orders in arbitrary states; only the pending queue is automatic.
        if order.order.pinned {
            continue;
        }
        let Some(pw) = &order.order.pw_order_id else {
            continue;
        };
        for found in matching.ranked(order) {
            if found.media.info.confirmed_sub_barcode.is_some() {
                continue;
            }
            by_media
                .entry(found.media.info.id.clone())
                .or_default()
                .push(Candidate {
                    media_id: found.media.info.id.clone(),
                    sub_barcode: order.order.sub_barcode.clone(),
                    pw_order_id: pw.clone(),
                    rank: found.rank,
                    words: found.words,
                    confidence: (found.similarity.unwrap_or(0.0) * 100.0).round() as u32,
                });
        }
    }
    let mut winners = Vec::new();
    for media in &matching.media {
        if media.info.confirmed_sub_barcode.is_some() {
            continue;
        }
        let Some(candidates) = by_media.remove(&media.info.id) else {
            unmatched += 1;
            continue;
        };
        let Some(best) = choose(candidates) else {
            ambiguous += 1;
            continue;
        };
        // A doubtful match stays a suggestion for the user.
        if !matching.identity_verified(&best.sub_barcode, &best.media_id) {
            ambiguous += 1;
            continue;
        }
        winners.push((best, media.info.mime_type.clone()));
    }
    winners.sort_by(|a, b| {
        b.0.strength()
            .cmp(&a.0.strength())
            .then_with(|| {
                replaceable
                    .contains(&b.0.media_id)
                    .cmp(&replaceable.contains(&a.0.media_id))
            })
            .then(a.0.media_id.cmp(&b.0.media_id))
    });
    // Rebuild only unuploaded automatic ownership; losing files stay in their original albums.
    sqlx::query("DELETE FROM artwork_confirmations WHERE media_id IN (SELECT value FROM json_each(?)) AND assignment_source='automatic'")
        .bind(serde_json::json!(replaceable).to_string()).execute(&mut *tx).await?;
    for (best, mime) in winners {
        if !capacities
            .entry(best.pw_order_id.clone())
            .or_default()
            .add(&mime)
        {
            continue;
        }
        let written=sqlx::query(
            "INSERT INTO artwork_confirmations(media_id,sub_barcode,rank,similarity,model_version,pw_order_id,assignment_source,assignment_points,assignment_text)
             SELECT m.id,o.sub_barcode,?3,NULL,?4,o.pw_order_id,'automatic',?5,?6
             FROM telegram_media m JOIN telegram_chats c ON c.account_id=m.account_id AND c.chat_id=m.chat_id AND c.workflow='media'
             JOIN artwork_orders o ON o.sub_barcode=?2 AND o.pinned=0
             WHERE m.id=?1 AND m.download_status='completed' AND NOT EXISTS(SELECT 1 FROM packaging_results p WHERE p.media_id=m.id) AND NOT EXISTS(SELECT 1 FROM supplement_media extra WHERE extra.media_id=m.id) AND NOT EXISTS
                 (SELECT 1 FROM artwork_rejections r WHERE r.media_id=m.id AND r.sub_barcode=o.sub_barcode)
             ON CONFLICT(media_id) DO NOTHING")
            .bind(&best.media_id).bind(&best.sub_barcode).bind(best.rank).bind(store::MODEL_VERSION)
            .bind(best.confidence).bind(word_chars(&best.words) as i64).execute(&mut *tx).await?;
        if written.rows_affected() > 0 {
            sqlx::query("INSERT INTO audit_events(id,actor,action,target,detail) VALUES(?,'system','automation.assigned',?,?)")
                .bind(uuid::Uuid::new_v4().to_string()).bind(&best.media_id).bind(serde_json::to_string(&best).map_err(|e|AppError::Internal(e.to_string()))?).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    update(|s| {
        s.unmatched_files = unmatched;
        s.ambiguous_files = ambiguous;
    });
    Ok(())
}

/// Orders whose files are all verified, downloaded before the scan (`scanned`) and not among
/// `unsettled` (still being asked about), leaving out those already `sent` in this run.
async fn plan(
    state: &AppState,
    scanned: &BTreeSet<String>,
    unsettled: &HashSet<String>,
    sent: &BTreeSet<String>,
) -> AppResult<Vec<(String, Vec<String>)>> {
    let checked = Matching::load(&state.db).await?;
    let identity_ok: HashSet<_> = checked
        .media
        .iter()
        .filter(|m| {
            m.info
                .confirmed_sub_barcode
                .as_deref()
                .is_some_and(|code| checked.identity_verified(code, &m.info.id))
        })
        .map(|m| m.info.id.clone())
        .collect();
    let orders = upload::local(&state.db, &state.paths.media_original_dir).await?;
    let pending: BTreeSet<_> = store::orders(&state.db)
        .await?
        .into_iter()
        .filter(|o| !o.pinned)
        .filter_map(|o| o.pw_order_id)
        .collect();
    let approval_retries: BTreeSet<String> =
        sqlx::query_scalar("SELECT pw_order_id FROM uploaded_orders WHERE approval_confirmed=0")
            .fetch_all(&state.db)
            .await?
            .into_iter()
            .collect();
    Ok(orders
        .into_iter()
        .filter(|o| o.files.iter().all(|f| identity_ok.contains(&f.media_id)))
        .filter(|o| o.files.iter().all(|f| !unsettled.contains(&f.media_id)))
        .filter(|o| o.files.is_empty() || o.files.iter().any(|f| scanned.contains(&f.media_id)))
        .filter_map(|o| {
            o.pw_order_id.map(|pw| {
                (
                    pw,
                    o.files
                        .into_iter()
                        .filter(|f| scanned.contains(&f.media_id))
                        .map(|f| f.media_id)
                        .collect::<Vec<_>>(),
                )
            })
        })
        .filter(|(pw, _)| !sent.contains(pw))
        .filter(|(pw, ids)| {
            (pending.contains(pw) && !ids.is_empty())
                || (approval_retries.contains(pw) && ids.is_empty())
        })
        .collect())
}

/// Uploads the orders one by one; false when automation was turned off on the way.
async fn upload_batch(
    state: &AppState,
    batch: Vec<(String, Vec<String>)>,
    sent: &mut BTreeSet<String>,
) -> AppResult<bool> {
    update(|s| s.planned_orders += batch.len());
    for (pw, ids) in batch {
        if !enabled(state).await {
            set_phase("stopped", None);
            return Ok(false);
        }
        sent.insert(pw.clone());
        if upload::cancel::requested(&pw) {
            update(|s| s.finished_orders += 1);
            continue;
        }
        update(|s| {
            s.phase = "uploading".into();
            s.current_order = Some(pw.clone());
        });
        let result = if ids.is_empty() {
            crate::commands::upload::execute_approval(state, pw.clone(), Actor::System)
                .await
                .map(|approval| upload::Outcome {
                    approval: Some(approval),
                    ..Default::default()
                })
        } else {
            checked_upload(state, &pw, ids).await
        };
        update(|s| {
            s.finished_orders += 1;
            match &result {
                Ok(outcome) => {
                    s.uploaded_files += outcome.uploaded.len();
                    if !outcome.failed.is_empty()
                        || outcome
                            .approval
                            .as_ref()
                            .is_some_and(|a| a.state != upload::ApprovalState::Confirmed)
                    {
                        s.failed_orders += 1;
                    }
                }
                Err(error) => {
                    s.failed_orders += 1;
                    s.message = Some(error.to_string());
                }
            }
        });
        if let Err(error) = result {
            audit::record(
                &state.db,
                Actor::System,
                "automation.upload_failed",
                Some(&pw),
                Some(&serde_json::json!({"message": error.to_string()})),
            )
            .await?;
        }
    }
    update(|s| s.current_order = None);
    Ok(true)
}

/// In the middle of a scan: uploads the settled orders once there are `EARLY_BATCH` of them.
/// Artwork that failed to download stops the whole batch at the end, so nothing goes early then.
pub async fn early(
    state: &AppState,
    scanned: &BTreeSet<String>,
    unsettled: &HashSet<String>,
    sent: &mut BTreeSet<String>,
) -> AppResult<()> {
    if !enabled(state).await {
        return Ok(());
    }
    let counts = store::counts(&state.db).await?;
    if counts.pictures_waiting > 0
        || counts.pictures_failed > 0
        || counts.pictures_unsupported > 0
        || counts.orders_without_artwork > 0
    {
        return Ok(());
    }
    assign(&state.db).await?;
    let batch = plan(state, scanned, unsettled, sent).await?;
    if batch.len() < EARLY_BATCH {
        return Ok(());
    }
    audit::record(
        &state.db,
        Actor::System,
        "automation.early_batch",
        None,
        Some(&serde_json::json!({"orders": batch.len(), "unsettled": unsettled.len()})),
    )
    .await?;
    if upload_batch(state, batch, sent).await? {
        set_phase("scanning", None);
    }
    Ok(())
}

pub async fn finish(
    state: &AppState,
    scanned: &BTreeSet<String>,
    sent: &BTreeSet<String>,
) -> AppResult<()> {
    set_phase("assigning", None);
    assign(&state.db).await?;
    // Freeze the WHOLE upload list before the first request. Later arrivals await the next batch.
    let mut sent = sent.clone();
    let batch = plan(state, scanned, &HashSet::new(), &sent).await?;
    audit::record(
        &state.db,
        Actor::System,
        "automation.scan_completed",
        None,
        Some(&serde_json::json!({"orders": batch.len(), "early": sent.len(), "status": status()})),
    )
    .await?;
    if !upload_batch(state, batch, &mut sent).await? {
        return Ok(());
    }
    update(|s| {
        s.phase = "done".into();
        s.current_order = None;
    });
    audit::record(
        &state.db,
        Actor::System,
        "automation.finished",
        None,
        Some(&serde_json::json!(status())),
    )
    .await?;
    Ok(())
}

async fn checked_upload(
    state: &AppState,
    pw: &str,
    ids: Vec<String>,
) -> AppResult<upload::Outcome> {
    // Preserve the existing automatic-queue behavior: ambiguous remote duplicates are not resent.
    let orders = upload::local(&state.db, &state.paths.media_original_dir)
        .await?
        .into_iter()
        .filter(|o| o.pw_order_id.as_deref() == Some(pw))
        .collect();
    let check = crate::commands::industry::with_token(state, |client, token| async move {
        upload::check_remote(&client, &token, orders).await
    })
    .await?;
    let order = check
        .orders
        .first()
        .ok_or_else(|| AppError::Validation("Đơn không còn file chờ".into()))?;
    if order.problem.is_some()
        || order.files.iter().any(|f| !ids.contains(&f.media_id))
        || ids.iter().any(|id| {
            !order
                .files
                .iter()
                .any(|f| &f.media_id == id && matches!(f.verdict, Verdict::Upload | Verdict::Done))
        })
    {
        return Err(AppError::Validation(order.problem.clone().unwrap_or_else(
            || "Có file bị chặn hoặc trùng chưa xác định; giữ lại để xem".into(),
        )));
    }
    if !enabled(state).await {
        return Err(AppError::Validation("Đã tắt tự động".into()));
    }
    crate::commands::upload::execute_upload(state, pw.into(), ids, Actor::System).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(order: &str, words: &[&str], confidence: u32) -> Candidate {
        Candidate {
            media_id: "m".into(),
            sub_barcode: order.into(),
            pw_order_id: order.into(),
            rank: 1,
            words: words.iter().map(|s| (*s).into()).collect(),
            confidence,
        }
    }

    #[test]
    fn compares_all_orders_and_does_not_resolve_ties_by_iteration_order() {
        let weak = candidate("A", &[], 90);
        let strong = candidate("B", &[], 99);
        assert_eq!(choose(vec![weak, strong.clone()]).unwrap().pw_order_id, "B");
        assert!(choose(vec![strong, candidate("A", &[], 99)]).is_none());
        let named = candidate("A", &["MASON"], 95);
        assert_eq!(
            choose(vec![named, candidate("B", &[], 95)])
                .unwrap()
                .pw_order_id,
            "A"
        );
        assert!(choose(vec![]).is_none());
    }

    #[test]
    fn same_remote_order_is_not_an_ambiguity() {
        let a = candidate("A", &[], 95);
        let mut b = a.clone();
        b.sub_barcode = "other-item".into();
        let expected = a.sub_barcode.clone();
        assert_eq!(
            choose(vec![a.clone(), b.clone()]).unwrap().sub_barcode,
            expected
        );
        assert_eq!(choose(vec![b, a]).unwrap().sub_barcode, expected);
    }

    async fn fixture() -> (tempfile::TempDir, SqlitePool) {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::database::open(&dir.path().join("batch.sqlite"))
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO telegram_chats(account_id,chat_id,kind,title) VALUES(1,2,'group','test')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO ai_state(id, model) VALUES (1, 'test')")
            .execute(&db)
            .await
            .unwrap();
        (dir, db)
    }

    async fn media(db: &SqlitePool, id: &str, n: i64) {
        sqlx::query(
            "INSERT INTO telegram_media(id,account_id,chat_id,message_id,message_date,
            media_type,mime_type,local_file_path,download_status)
            VALUES(?1,1,2,?2,'2026-12-09','photo','image/jpeg',?1,'completed')",
        )
        .bind(id)
        .bind(n)
        .execute(db)
        .await
        .unwrap();
    }

    async fn order(db: &SqlitePool, codes: &[&str]) {
        let orders: Vec<_> = codes
            .iter()
            .map(|code| store::NewOrder {
                sub_barcode: (*code).into(),
                pw_order_id: Some((*code).into()),
                order_name: None,
                product_type: None,
                sku: None,
                refs: vec![("design", format!("https://example.com/{code}.png"))],
            })
            .collect();
        store::replace_orders(db, &orders).await.unwrap();
        for code in codes {
            store::save_cached(db, &format!("https://example.com/{code}.png"), code)
                .await
                .unwrap();
            read(db, &format!("art:{code}"), "").await;
        }
    }

    async fn read(db: &SqlitePool, key: &str, text: &str) {
        sqlx::query("INSERT OR REPLACE INTO ai_reads(key, model, text) VALUES (?, 'test', ?)")
            .bind(key)
            .bind(text)
            .execute(db)
            .await
            .unwrap();
    }

    async fn answer(db: &SqlitePool, sha: &str, id: &str, confidence: f64) {
        sqlx::query(
            "INSERT OR REPLACE INTO ai_pairs(sha256, media_id, model, matched, confidence, reason, elapsed_ms)
             VALUES (?, ?, 'test', 1, ?, '', 0)",
        )
        .bind(sha)
        .bind(id)
        .bind(confidence)
        .execute(db)
        .await
        .unwrap();
    }

    async fn owners(db: &SqlitePool) -> BTreeMap<String, String> {
        sqlx::query_as::<_, (String, String)>(
            "SELECT media_id,sub_barcode FROM artwork_confirmations",
        )
        .fetch_all(db)
        .await
        .unwrap()
        .into_iter()
        .collect()
    }

    #[tokio::test]
    async fn barrier_waits_for_downloads_and_for_a_new_full_pass_after_late_media() {
        let (_dir, db) = fixture().await;
        media(&db, "first", 1).await;
        let before = downloaded_ids(&db).await.unwrap();
        assert!(ready(&db, &before).await.unwrap());
        media(&db, "late", 2).await;
        let called = std::sync::atomic::AtomicUsize::new(0);
        assert!(!after_scan(&db, &before, async {
            called.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        })
        .await
        .unwrap());
        assert_eq!(called.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert!(after_scan(&db, &downloaded_ids(&db).await.unwrap(), async {
            called.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        })
        .await
        .unwrap());
        assert_eq!(called.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn only_sure_answers_are_assigned_and_the_users_choices_are_kept() {
        let (_dir, db) = fixture().await;
        order(&db, &["A", "B"]).await;
        for (n, id) in ["sure", "doubtful", "tie", "manual", "rejected"]
            .into_iter()
            .enumerate()
        {
            media(&db, id, n as i64).await;
            read(&db, &format!("media:{id}"), "").await;
        }
        answer(&db, "A", "sure", 0.92).await;
        answer(&db, "B", "sure", 0.97).await;
        answer(&db, "A", "doubtful", 0.6).await;
        answer(&db, "A", "tie", 0.95).await;
        answer(&db, "B", "tie", 0.95).await;
        answer(&db, "B", "manual", 0.99).await;
        answer(&db, "A", "rejected", 0.95).await;
        answer(&db, "B", "rejected", 0.99).await;
        store::confirm(&db, "manual", "A", 1, None).await.unwrap();
        store::reject(&db, "rejected", "B").await.unwrap();
        assign(&db).await.unwrap();
        let owners = owners(&db).await;
        assert_eq!(owners.len(), 3);
        assert_eq!(owners["sure"], "B");
        assert_eq!(owners["manual"], "A");
        assert_eq!(owners["rejected"], "A");
    }

    #[tokio::test]
    async fn cached_same_theme_match_is_hidden_and_never_assigned() {
        let (_dir, db) = fixture().await;
        order(&db, &["4272040909", "GREG", "NATE", "blank"]).await;
        read(&db, "art:4272040909", "12 3 6 9 sold").await;
        read(&db, "art:GREG", "GREG").await;
        read(&db, "art:NATE", "NATE").await;
        for (n, (code, id, text)) in [
            ("4272040909", "wrong-photo", "SOLID JAMIE SERHANT."),
            ("4272040909", "wrong-video", "SOLD JAMIE SERHANT."),
            ("GREG", "greg", "G GREG"),
            ("NATE", "nate", "N NATE"),
            ("blank", "extra-name", "JAMIE SERHANT"),
        ]
        .into_iter()
        .enumerate()
        {
            media(&db, id, n as i64).await;
            read(&db, &format!("media:{id}"), text).await;
            // Even an overconfident cached answer cannot override contradictory lettering.
            answer(&db, code, id, 1.0).await;
        }
        media(&db, "unread", 5).await;
        answer(&db, "blank", "unread", 1.0).await;
        let matching = Matching::load(&db).await.unwrap();
        let wrong_order = matching
            .orders
            .iter()
            .find(|o| o.order.sub_barcode == "4272040909")
            .unwrap();
        assert!(matching.display_candidates(wrong_order).is_empty());
        for id in ["wrong-photo", "wrong-video"] {
            assert!(matching.lettering_conflicts("4272040909", id));
            assert!(!matching.identity_verified("4272040909", id));
        }
        assert!(matching.lettering_conflicts("blank", "extra-name"));
        assert!(!matching.identity_verified("blank", "unread"));
        assign(&db).await.unwrap();
        let owners = owners(&db).await;
        assert_eq!(owners.len(), 2);
        assert_eq!(owners["greg"], "GREG");
        assert_eq!(owners["nate"], "NATE");
        // Keep an earlier manual choice visible for undo, but block it from automatic upload.
        store::confirm(&db, "wrong-photo", "4272040909", 1, None)
            .await
            .unwrap();
        let matching = Matching::load(&db).await.unwrap();
        let wrong_order = matching
            .orders
            .iter()
            .find(|o| o.order.sub_barcode == "4272040909")
            .unwrap();
        assert_eq!(matching.display_candidates(wrong_order).len(), 1);
        assert!(!matching.identity_verified("4272040909", "wrong-photo"));
    }

    #[tokio::test]
    async fn another_name_on_the_product_is_left_to_the_user() {
        let (_dir, db) = fixture().await;
        order(&db, &["A"]).await;
        let art = "Dan Feist Extra Mile Award 2026 Adam Cogdill";
        read(&db, "art:A", art).await;
        for (n, id) in ["right", "wrong", "unread"].into_iter().enumerate() {
            media(&db, id, n as i64).await;
            answer(&db, "A", id, 0.99).await;
        }
        read(&db, "media:right", art).await;
        read(
            &db,
            "media:wrong",
            "Dan Feist Extra Mile Award 2026 Jeff Haidex",
        )
        .await;
        assign(&db).await.unwrap();
        let owners = owners(&db).await;
        assert_eq!(owners.len(), 1);
        assert_eq!(owners["right"], "A");
    }
}
