//! A scan is a barrier: no assignment or upload until the entire pass has succeeded.
//! The existing artwork worker owns the batch, so navigation cannot interrupt it and restarting
//! the app always starts by scanning again. Upload receipts provide remote reconciliation.
use std::collections::{BTreeMap, BTreeSet};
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
    // With a local AI model the user confirms every match before anything is uploaded.
    c.auto_upload_enabled && !c.dry_run && !c.ai_enabled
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
    // New media downloaded while scanning needs a new complete pass, including geometry.
    if work_pending(db).await? || downloaded_ids(db).await? != *before {
        return Ok(false);
    }
    let counts = store::counts(db).await?;
    if counts.pictures_waiting > 0
        || counts.pictures_failed > 0
        || counts.pictures_unsupported > 0
        || counts.orders_without_artwork > 0
        || counts.media_failed > 0
        || counts.media_ready < counts.media_total
    {
        return Err(AppError::Validation(
            "Có artwork/media chưa phân tích thành công; chưa upload đợt này".into(),
        ));
    }
    // An OCR error is not the same as successfully finding no text.
    let unread = store::unread_media(db).await?;
    if !unread.is_empty() {
        return Err(AppError::Validation(
            "Có media chưa đọc chữ thành công; chưa upload đợt này".into(),
        ));
    }
    let unread_artwork: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM artwork_refs r
         JOIN artwork_files f ON f.url=r.url
         LEFT JOIN artwork_texts t ON t.sha256=f.sha256
         WHERE t.sha256 IS NULL)",
    )
    .fetch_one(db)
    .await?;
    if unread_artwork {
        return Err(AppError::Validation(
            "Có artwork chưa đọc chữ thành công; chưa upload đợt này".into(),
        ));
    }
    Ok(true)
}

pub fn defer() -> Outcome {
    set_phase(
        "waiting",
        Some("Chờ tải/nhận diện xong rồi quét toàn bộ; chưa upload".into()),
    );
    Outcome::Defer {
        reason: "AUTOMATION_WAITING_FOR_MEDIA".into(),
        delay: Duration::from_secs(5),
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
    detail_matches: usize,
}

impl Candidate {
    fn strength(&self) -> (usize, usize, usize) {
        super::service::evidence_strength(Some(self.detail_matches), &self.words)
    }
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
                    detail_matches: found.detail_matches.unwrap_or(0),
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
            .bind(&best.media_id).bind(&best.sub_barcode).bind(best.rank).bind(super::local_features::VERSION)
            .bind(best.detail_matches as i64).bind(best.words.iter().map(|w|w.chars().count()).sum::<usize>() as i64).execute(&mut *tx).await?;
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

pub async fn finish(state: &AppState, scanned: &BTreeSet<String>) -> AppResult<()> {
    set_phase("assigning", None);
    assign(&state.db).await?;
    // Freeze the WHOLE upload list before the first request. Later arrivals await the next batch.
    let checked = Matching::load(&state.db).await?;
    let identity_ok: std::collections::HashSet<_> = checked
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
    let batch: Vec<_> = orders
        .into_iter()
        .filter(|o| o.files.iter().all(|f| identity_ok.contains(&f.media_id)))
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
        .filter(|(pw, ids)| {
            (pending.contains(pw) && !ids.is_empty())
                || (approval_retries.contains(pw) && ids.is_empty())
        })
        .collect();
    update(|s| s.planned_orders = batch.len());
    audit::record(
        &state.db,
        Actor::System,
        "automation.scan_completed",
        None,
        Some(&serde_json::json!({"orders": batch.len(), "status": status()})),
    )
    .await?;
    for (pw, ids) in batch {
        if !enabled(state).await {
            set_phase("stopped", None);
            return Ok(());
        }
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

    fn candidate(order: &str, words: &[&str], points: usize) -> Candidate {
        Candidate {
            media_id: "m".into(),
            sub_barcode: order.into(),
            pw_order_id: order.into(),
            rank: 1,
            words: words.iter().map(|s| (*s).into()).collect(),
            detail_matches: points,
        }
    }

    #[test]
    fn compares_all_orders_and_does_not_resolve_ties_by_iteration_order() {
        let weak = candidate("A", &[], 12);
        let strong = candidate("B", &[], 60);
        assert_eq!(choose(vec![weak, strong.clone()]).unwrap().pw_order_id, "B");
        assert!(choose(vec![strong, candidate("A", &[], 60)]).is_none());
        assert_eq!(
            choose(vec![candidate("A", &["MASON"], 0), candidate("B", &[], 60)])
                .unwrap()
                .pw_order_id,
            "A"
        );
        assert_eq!(
            choose(vec![
                candidate("A", &["MASON"], 60),
                candidate("B", &[], 60)
            ])
            .unwrap()
            .pw_order_id,
            "A"
        );
        assert_eq!(
            choose(vec![
                candidate("A", &["MASON"], 0),
                candidate("B", &["MASON", "SMITH"], 0)
            ])
            .unwrap()
            .pw_order_id,
            "B"
        );
        assert!(choose(vec![]).is_none());
    }

    #[test]
    fn verified_identity_precedes_geometry_and_iteration_rank() {
        let mut weaker = candidate("A", &["MASON", "SMITH"], 12);
        weaker.rank = 1;
        let mut stronger = candidate("B", &[], 60);
        stronger.rank = 99;
        assert_eq!(
            choose(vec![weaker.clone(), stronger.clone()])
                .unwrap()
                .pw_order_id,
            "A"
        );
        assert_eq!(choose(vec![stronger, weaker]).unwrap().pw_order_id, "A");
        assert!(choose(vec![
            candidate("A", &["MASON"], 0),
            candidate("B", &["SMITH"], 0)
        ])
        .is_none());
    }

    #[test]
    fn same_remote_order_is_not_an_ambiguity() {
        let a = candidate("A", &[], 30);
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
        store::save_media(db, id, Ok(&[vec![1.0, 0.0]]))
            .await
            .unwrap();
        store::save_media_text(db, id, Ok("")).await.unwrap();
    }

    #[tokio::test]
    async fn barrier_waits_for_downloads_and_for_a_new_full_pass_after_late_media() {
        let (_dir, db) = fixture().await;
        media(&db, "first", 1).await;
        let before = downloaded_ids(&db).await.unwrap();
        assert!(ready(&db, &before).await.unwrap());
        let job = crate::jobs::NewJob {
            category: crate::jobs::Category::Download,
            job_type: "telegram.download",
            label: "test".into(),
            payload: serde_json::json!({"mediaId":"first"}),
            partition_key: None,
            priority: 0,
            max_attempts: 3,
            timeout_seconds: 60,
            idempotency_key: "test".into(),
        };
        crate::jobs::store::enqueue(
            &mut *db.acquire().await.unwrap(),
            &job,
            crate::jobs::now_ms(),
        )
        .await
        .unwrap();
        let called = std::sync::atomic::AtomicUsize::new(0);
        assert!(!after_scan(&db, &before, async {
            called.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        })
        .await
        .unwrap());
        assert_eq!(called.load(std::sync::atomic::Ordering::Relaxed), 0);
        sqlx::query("UPDATE jobs SET state='completed'")
            .execute(&db)
            .await
            .unwrap();
        media(&db, "late", 2).await;
        assert!(!ready(&db, &before).await.unwrap());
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
    async fn barrier_rejects_ocr_and_embedding_errors_instead_of_uploading_partial_results() {
        let (_dir, db) = fixture().await;
        media(&db, "m", 1).await;
        let before = downloaded_ids(&db).await.unwrap();
        store::save_media_text(&db, "m", Err("ARTWORK_OCR_FAILED"))
            .await
            .unwrap();
        assert!(ready(&db, &before).await.is_err());
        store::save_media_text(&db, "m", Ok("")).await.unwrap();
        store::save_media(&db, "m", Err("ARTWORK_MODEL_FAILED"))
            .await
            .unwrap();
        assert!(ready(&db, &before).await.is_err());
        let confirmations: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM artwork_confirmations")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(confirmations, 0);
        store::save_media(&db, "m", Ok(&[vec![1.0, 0.0]]))
            .await
            .unwrap();
        store::replace_orders(
            &db,
            &[store::NewOrder {
                sub_barcode: "A".into(),
                pw_order_id: Some("A".into()),
                order_name: None,
                product_type: None,
                sku: None,
                refs: vec![("design", "https://example.com/art.png".into())],
            }],
        )
        .await
        .unwrap();
        store::save_ready(&db, "https://example.com/art.png", "sha", &[vec![1.0, 0.0]])
            .await
            .unwrap();
        // Vectors being ready does not imply the artwork's personalized text was read.
        assert!(ready(&db, &before).await.is_err());
        store::save_artwork_text(&db, "sha", "").await.unwrap();
        assert!(ready(&db, &before).await.unwrap());
    }

    #[tokio::test]
    async fn assigns_beyond_the_visible_top_eight_and_preserves_manual_choices_and_rejections() {
        let (_dir, db) = fixture().await;
        let new_order = |code: &str| store::NewOrder {
            sub_barcode: code.into(),
            pw_order_id: Some(code.into()),
            order_name: None,
            product_type: None,
            sku: None,
            refs: vec![("design", format!("https://example.com/{code}.png"))],
        };
        store::replace_orders(&db, &[new_order("A"), new_order("B")])
            .await
            .unwrap();
        for code in ["A", "B"] {
            store::save_ready(
                &db,
                &format!("https://example.com/{code}.png"),
                code,
                &[vec![1.0, 0.0]],
            )
            .await
            .unwrap();
        }
        for n in 0..12 {
            let id = format!("m{n}");
            media(&db, &id, n).await;
            for (sha, points) in [("A", 24), ("B", 50)] {
                sqlx::query("INSERT INTO artwork_pair_scores(artwork_sha,media_id,model_version,matches,inliers,coverage)
                    VALUES(?1,?2,?3,60,?4,0.5)")
                    .bind(sha).bind(&id).bind(super::super::local_features::VERSION).bind(points)
                    .execute(&db).await.unwrap();
            }
        }
        store::confirm(&db, "m0", "A", 1, None).await.unwrap();
        store::reject(&db, "m1", "B").await.unwrap();
        assign(&db).await.unwrap();
        let rows: BTreeMap<String, String> = sqlx::query_as::<_, (String, String)>(
            "SELECT media_id,sub_barcode FROM artwork_confirmations",
        )
        .fetch_all(&db)
        .await
        .unwrap()
        .into_iter()
        .collect();
        assert_eq!(rows.len(), 6);
        assert_eq!(rows["m0"], "A");
        assert_eq!(rows["m1"], "A");
        assert_eq!(rows["m11"], "B");
        assert_eq!(rows.values().filter(|v| v.as_str() == "B").count(), 4);
    }
    #[tokio::test]
    async fn every_media_chooses_its_best_order_across_the_complete_queue_and_album() {
        for reverse in [false, true] {
            let (_dir, db) = fixture().await;
            let mut codes = vec!["A", "B"];
            if reverse {
                codes.reverse();
            }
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
            store::replace_orders(&db, &orders).await.unwrap();
            for code in ["A", "B"] {
                store::save_ready(
                    &db,
                    &format!("https://example.com/{code}.png"),
                    code,
                    &[vec![1.0, 0.0]],
                )
                .await
                .unwrap();
                store::save_artwork_text(&db, code, "MASON").await.unwrap();
            }
            for (index, (id, a, b)) in [
                ("m1", 12, 60),
                ("m2", 70, 20),
                ("tie", 40, 40),
                ("manual", 20, 70),
                ("rejected", 20, 70),
                ("unverified", 30, 100),
            ]
            .into_iter()
            .enumerate()
            {
                media(&db, id, index as i64).await;
                store::save_media_text(&db, id, Ok("MASON")).await.unwrap();
                for (sha, points) in [("A", a), ("B", b)] {
                    let matches = if id == "unverified" && sha == "B" {
                        400
                    } else {
                        100
                    };
                    // All intended valid scores must clear the unchanged 35% gate.
                    let matches = if points < 35 { points + 5 } else { matches };
                    sqlx::query("INSERT INTO artwork_pair_scores(artwork_sha,media_id,model_version,matches,inliers,coverage) VALUES(?,?,?,?,?,0.5)")
                        .bind(sha).bind(id).bind(super::super::local_features::VERSION).bind(matches).bind(points).execute(&db).await.unwrap();
                }
            }
            sqlx::query("UPDATE telegram_media SET grouped_id=99")
                .execute(&db)
                .await
                .unwrap();
            store::confirm(&db, "manual", "A", 1, None).await.unwrap();
            store::reject(&db, "rejected", "B").await.unwrap();
            let (albums, _) = crate::albums::list(&db, 10, 0).await.unwrap();
            let m1 = albums[0].files.iter().find(|f| f.media_id == "m1").unwrap();
            assert_eq!(m1.suggestions[0].sub_barcode, "B");
            assert_eq!(m1.suggestions[0].detail_matches, Some(60));
            assign(&db).await.unwrap();
            let owners: BTreeMap<String, String> = sqlx::query_as::<_, (String, String)>(
                "SELECT media_id,sub_barcode FROM artwork_confirmations",
            )
            .fetch_all(&db)
            .await
            .unwrap()
            .into_iter()
            .collect();
            assert_eq!(owners.len(), 5);
            assert_eq!(owners["m1"], "B");
            assert_eq!(owners["m2"], "A");
            assert_eq!(owners["manual"], "A");
            assert_eq!(owners["rejected"], "A");
            assert_eq!(owners["unverified"], "A");
            assert!(!owners.contains_key("tie"));
        }
    }
    #[tokio::test]
    async fn capacity_replaces_weaker_automatic_media_and_releases_invalid_ownership() {
        let (_dir, db) = fixture().await;
        let orders: Vec<_> = ["A", "A2"]
            .into_iter()
            .map(|code| store::NewOrder {
                sub_barcode: code.into(),
                pw_order_id: Some("PW".into()),
                order_name: None,
                product_type: None,
                sku: None,
                refs: vec![("design", format!("https://example.com/{code}.png"))],
            })
            .collect();
        store::replace_orders(&db, &orders).await.unwrap();
        for code in ["A", "A2"] {
            store::save_ready(
                &db,
                &format!("https://example.com/{code}.png"),
                code,
                &[vec![1.0, 0.0]],
            )
            .await
            .unwrap();
        }
        for n in 0..8 {
            let id = format!("m{n}");
            media(&db, &id, n).await;
            if n >= 6 {
                sqlx::query(
                    "UPDATE telegram_media SET media_type='video',mime_type='video/mp4' WHERE id=?",
                )
                .bind(&id)
                .execute(&db)
                .await
                .unwrap();
            }
            sqlx::query("INSERT INTO artwork_pair_scores(artwork_sha,media_id,model_version,matches,inliers,coverage) VALUES('A',?,?,?, ?,0.5)")
                .bind(&id).bind(super::super::local_features::VERSION).bind(40+n).bind(30+n).execute(&db).await.unwrap();
        }
        store::confirm(&db, "m0", "A2", 1, None).await.unwrap();
        assign(&db).await.unwrap();
        let owners = || {
            sqlx::query_scalar::<_, String>(
                "SELECT media_id FROM artwork_confirmations ORDER BY media_id",
            )
        };
        assert_eq!(
            owners().fetch_all(&db).await.unwrap(),
            ["m0", "m3", "m4", "m5", "m7"]
        );
        media(&db, "better", 100).await;
        sqlx::query("INSERT INTO artwork_pair_scores(artwork_sha,media_id,model_version,matches,inliers,coverage) VALUES('A','better',?,100,90,0.5)")
            .bind(super::super::local_features::VERSION).execute(&db).await.unwrap();
        assign(&db).await.unwrap();
        assert_eq!(
            owners().fetch_all(&db).await.unwrap(),
            ["better", "m0", "m4", "m5", "m7"]
        );
        // A newly discovered stronger order can reclaim an automatic file; invalidated evidence
        // releases it instead of leaving the old automatic ownership pinned forever.
        sqlx::query("DELETE FROM artwork_pair_scores WHERE media_id='better'")
            .execute(&db)
            .await
            .unwrap();
        assign(&db).await.unwrap();
        assert!(!owners()
            .fetch_all(&db)
            .await
            .unwrap()
            .contains(&"better".into()));
        assert!(owners()
            .fetch_all(&db)
            .await
            .unwrap()
            .contains(&"m0".into()));
        // Explicitly confirming an automatic match pins it; it remains after its score disappears.
        store::confirm(&db, "m5", "A", 1, None).await.unwrap();
        sqlx::query("DELETE FROM artwork_pair_scores WHERE media_id='m5'")
            .execute(&db)
            .await
            .unwrap();
        assign(&db).await.unwrap();
        assert!(owners()
            .fetch_all(&db)
            .await
            .unwrap()
            .contains(&"m5".into()));
    }
}
