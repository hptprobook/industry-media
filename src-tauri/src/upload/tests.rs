use std::path::Path;

use sqlx::SqlitePool;

use super::{
    check_remote, local, resend_approval, upload_order, ApprovalState, DryRun, OrderPlan, Verdict,
};
use crate::industry::dto::{permission, MediaCapture, SubItem};
use crate::industry::mock::{sample_user, MockIndustryClient};
use crate::industry::token::AccessToken;
use crate::industry::{IndustryClient, IndustryError};

const ITEM_ONE: &str = "65f0a1b2c3d4e5f6a7b8c901";
const ITEM_TWO: &str = "65f0a1b2c3d4e5f6a7b8c902";
const ITEM_THREE: &str = "65f0a1b2c3d4e5f6a7b8c903";
const ORDER_ONE: &str = "65f0a1b2c3d4e5f6a7b8c9aa";

/// A JPEG of this many bytes on disk, assigned to `key`.
async fn assigned(db: &SqlitePool, dir: &Path, id: &str, key: &str, pw: &str, size: usize) {
    let mut bytes = vec![0u8; size];
    bytes[..3].copy_from_slice(&[0xFF, 0xD8, 0xFF]);
    std::fs::write(dir.join(id), &bytes).unwrap();
    sqlx::query(
        "INSERT INTO telegram_media (id, account_id, chat_id, message_id, message_date, media_type,
           mime_type, file_size, local_file_path, download_status)
         VALUES (?1, 1, 2, (SELECT COUNT(*) FROM telegram_media) + 1, '2026-12-08T00:00:00Z', 'photo', 'image/jpeg', ?2, ?1,
                 'completed')",
    )
    .bind(id)
    .bind(size as i64)
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO artwork_confirmations (media_id, sub_barcode, model_version, pw_order_id)
         VALUES (?1, ?2, 'test', ?3)",
    )
    .bind(id)
    .bind(key)
    .bind(pw)
    .execute(db)
    .await
    .unwrap();
}

async fn assigned_video(db: &SqlitePool, dir: &Path, id: &str) {
    assigned(db, dir, id, "SB1", "PW1", 48).await;
    let mut bytes = vec![0u8; 48];
    bytes[4..8].copy_from_slice(b"ftyp");
    std::fs::write(dir.join(id), bytes).unwrap();
    sqlx::query("UPDATE telegram_media SET media_type='video',mime_type='video/mp4' WHERE id=?")
        .bind(id)
        .execute(db)
        .await
        .unwrap();
}

fn remote_video(id: &str, code: &str) -> MediaCapture {
    serde_json::from_value(serde_json::json!({
        "_id": id, "subBarcode": code, "mimeType": "video/mp4", "size": 9999,
        "fileUrl": format!("https://files/{id}.mp4")
    }))
    .unwrap()
}

async fn setup() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("t.sqlite"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO telegram_chats (account_id, chat_id, kind, title) VALUES (1, 2, 'group', 'Media')")
        .execute(&db)
        .await
        .unwrap();
    (dir, db)
}

async fn server(perms: &[&str]) -> (MockIndustryClient, AccessToken) {
    let mock = MockIndustryClient::new();
    mock.add_account("media@example.test", "pw", sample_user(perms));
    let token = mock.login("media@example.test", "pw").await.unwrap().token;
    mock.set_order_detail(
        "PW1",
        serde_json::json!({ "orderId": ORDER_ONE, "children": [
            { "itemId": ITEM_ONE, "sku": "MUG" },
            { "itemId": ITEM_TWO, "sku": "SHIRT" },
        ]}),
    );
    let item = |code: &str, status: &str| SubItem {
        sub_barcode: code.into(),
        status: Some(status.into()),
        sku: None,
    };
    mock.set_sub_items(ITEM_ONE, vec![item("SB1", "finish")]);
    mock.set_sub_items(ITEM_TWO, vec![item("SB2", "printed"), item("SB3", "qc")]);
    // Baseline for image-focused regressions: the order already has a video on another item.
    mock.set_media("SB3", vec![remote_video("65f0a1b2c3d4e5f6a7b8c9d1", "SB3")]);
    (mock, token)
}

fn order<'a>(run: &'a DryRun, key: &str) -> &'a OrderPlan {
    run.orders.iter().find(|o| o.key == key).unwrap()
}

fn verdicts(order: &OrderPlan) -> Vec<Verdict> {
    order.files.iter().map(|f| f.verdict).collect()
}

async fn dry_run(
    db: &SqlitePool,
    dir: &Path,
    mock: &MockIndustryClient,
    token: &AccessToken,
) -> DryRun {
    check_remote(mock, token, local(db, dir).await.unwrap())
        .await
        .unwrap()
}

async fn only_order(db: &SqlitePool, dir: &Path) -> OrderPlan {
    local(db, dir).await.unwrap().remove(0)
}

#[tokio::test]
async fn uploaded_cleanup_preserves_unsent_files_and_prevents_queue_resurrection() {
    let (dir, db) = setup().await;
    assigned(&db, dir.path(), "sent", "SB1", "PW1", 20).await;
    assigned(&db, dir.path(), "waiting", "SB1", "PW1", 30).await;
    let order = crate::artwork::store::NewOrder {
        sub_barcode: "SB1".into(),
        pw_order_id: Some("PW1".into()),
        order_name: None,
        product_type: None,
        sku: None,
        refs: Vec::new(),
    };
    crate::artwork::store::replace_orders(&db, std::slice::from_ref(&order))
        .await
        .unwrap();
    let thumbnail = |id: &str| dir.path().join(format!("{id}.jpg"));
    let dirs = crate::telegram::library::Dirs {
        media: dir.path(),
        thumbnail: &thumbnail,
    };
    super::cleanup::remember(&db, "PW1", Some(ORDER_ONE), &["sent".into()], None)
        .await
        .unwrap();
    let removed = super::cleanup::sweep(&db, &dirs).await.unwrap();
    assert_eq!(removed.deleted, 1);
    assert!(!dir.path().join("sent").exists());
    assert!(dir.path().join("waiting").exists());
    assert_eq!(local(&db, dir.path()).await.unwrap()[0].files.len(), 1);
    assert_eq!(crate::artwork::store::orders(&db).await.unwrap().len(), 1);
    let approval = super::Approval {
        state: ApprovalState::Confirmed,
        reason: None,
        on_industry: Vec::new(),
        like: None,
    };
    super::cleanup::remember(
        &db,
        "PW1",
        Some(ORDER_ONE),
        &["waiting".into()],
        Some(&approval),
    )
    .await
    .unwrap();
    super::cleanup::sweep(&db, &dirs).await.unwrap();
    assert!(local(&db, dir.path()).await.unwrap().is_empty());
    crate::artwork::store::replace_orders(&db, std::slice::from_ref(&order))
        .await
        .unwrap();
    assert!(crate::artwork::store::orders(&db).await.unwrap().is_empty());
    // Explicit fetch by code can reopen a completed order.
    crate::artwork::store::pin_order(&db, "PW1", &[order])
        .await
        .unwrap();
    super::cleanup::sweep(&db, &dirs).await.unwrap();
    assert_eq!(crate::artwork::store::orders(&db).await.unwrap().len(), 1);
}

#[tokio::test]
async fn approval_retry_survives_local_file_cleanup() {
    let (dir, db) = setup().await;
    let (mock, token) = server(&EDIT).await;
    assigned(&db, dir.path(), "sent", "SB1", "PW1", 20).await;
    let thumbnail = |id: &str| dir.path().join(format!("{id}.jpg"));
    let dirs = crate::telegram::library::Dirs {
        media: dir.path(),
        thumbnail: &thumbnail,
    };
    let failed = super::Approval {
        state: ApprovalState::Failed,
        reason: Some("timeout".into()),
        on_industry: vec!["sent".into()],
        like: None,
    };
    super::cleanup::remember(&db, "PW1", Some(ORDER_ONE), &["sent".into()], Some(&failed))
        .await
        .unwrap();
    super::cleanup::sweep(&db, &dirs).await.unwrap();
    mock.set_media("SB1", vec![old_media("65f0a1b2c3d4e5f6a7b8c9d2", "SB1")]);
    let plan = only_order(&db, dir.path()).await;
    assert!(plan.files.is_empty());
    let approved = resend_approval(&mock, &token, plan).await.unwrap();
    assert_eq!(approved.state, ApprovalState::Confirmed);
    super::cleanup::remember(&db, "PW1", None, &[], Some(&approved))
        .await
        .unwrap();
    assert!(local(&db, dir.path()).await.unwrap().is_empty());
    let approved: bool =
        sqlx::query_scalar("SELECT approved FROM uploaded_media WHERE media_id='sent'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(approved);
}

#[tokio::test]
async fn cleanup_retries_failed_deletion_and_keeps_reassigned_media() {
    let (dir, db) = setup().await;
    assigned(&db, dir.path(), "stuck", "SB1", "PW1", 20).await;
    assigned(&db, dir.path(), "moved", "SB1", "PW1", 30).await;
    super::cleanup::remember(
        &db,
        "PW1",
        Some(ORDER_ONE),
        &["stuck".into(), "moved".into()],
        None,
    )
    .await
    .unwrap();
    std::fs::remove_file(dir.path().join("stuck")).unwrap();
    std::fs::create_dir(dir.path().join("stuck")).unwrap();
    sqlx::query("UPDATE artwork_confirmations SET pw_order_id='PW2' WHERE media_id='moved'")
        .execute(&db)
        .await
        .unwrap();
    let thumbnail = |id: &str| dir.path().join(format!("{id}.jpg"));
    let dirs = crate::telegram::library::Dirs {
        media: dir.path(),
        thumbnail: &thumbnail,
    };
    let removed = super::cleanup::sweep(&db, &dirs).await.unwrap();
    assert_eq!(removed.failed, 1);
    assert_eq!(removed.deleted, 0);
    assert!(dir.path().join("moved").exists());
    std::fs::remove_dir(dir.path().join("stuck")).unwrap();
    assert_eq!(super::cleanup::sweep(&db, &dirs).await.unwrap().deleted, 1);
}

const EDIT: [&str; 2] = [permission::ORDERS_READ, permission::ORDERS_EDIT];

#[tokio::test]
async fn missing_either_kind_is_allowed_manually_but_blocks_automatic_upload() {
    for automatic in [false, true] {
        for video_only in [false, true] {
            let (dir, db) = setup().await;
            let (mock, token) = server(&EDIT).await;
            mock.set_media("SB3", Vec::new());
            if video_only {
                assigned_video(&db, dir.path(), "one").await;
            } else {
                assigned(&db, dir.path(), "one", "SB1", "PW1", 20).await;
            }
            let check = dry_run(&db, dir.path(), &mock, &token).await;
            assert!(check.orders[0].problem.is_none());
            let plan = only_order(&db, dir.path()).await;
            let result = if automatic {
                super::upload_automatic_order(&db, &mock, &token, plan, &["one".into()]).await
            } else {
                upload_order(&db, &mock, &token, plan, &["one".into()]).await
            }
            .unwrap();
            if automatic {
                assert!(result.uploaded.is_empty() && result.approval.is_none());
                assert_eq!(result.failed.len(), 1);
                assert!(result.failed[0].reason.contains(if video_only {
                    "Thiếu ảnh"
                } else {
                    "Thiếu video"
                }));
                assert!(writes(&mock).is_empty());
            } else {
                assert_eq!(result.uploaded, ["one"]);
                assert!(result.failed.is_empty());
                assert_eq!(result.approval.unwrap().state, ApprovalState::Confirmed);
            }
            assert!(dir.path().join("one").exists());
        }
    }
}

#[tokio::test]
async fn only_the_selected_set_counts_and_a_complete_pair_uploads_normally() {
    let (dir, db) = setup().await;
    let (mock, token) = server(&EDIT).await;
    mock.set_media("SB3", Vec::new());
    assigned(&db, dir.path(), "photo", "SB1", "PW1", 20).await;
    assigned_video(&db, dir.path(), "video").await;
    let incomplete = super::upload_automatic_order(
        &db,
        &mock,
        &token,
        only_order(&db, dir.path()).await,
        &["photo".into()],
    )
    .await
    .unwrap();
    assert!(incomplete.uploaded.is_empty() && incomplete.approval.is_none());
    assert!(writes(&mock).is_empty());
    let complete = super::upload_automatic_order(
        &db,
        &mock,
        &token,
        only_order(&db, dir.path()).await,
        &["photo".into(), "video".into()],
    )
    .await
    .unwrap();
    assert_eq!(complete.uploaded, ["photo", "video"]);
    assert_eq!(complete.approval.unwrap().state, ApprovalState::Confirmed);
}

#[tokio::test]
async fn manual_approval_retry_allows_photo_without_uploaded_video() {
    let (dir, db) = setup().await;
    let (mock, token) = server(&EDIT).await;
    mock.set_media("SB3", Vec::new());
    assigned(&db, dir.path(), "photo", "SB1", "PW1", 20).await;
    assigned_video(&db, dir.path(), "video").await;
    let photo = only_order(&db, dir.path())
        .await
        .files
        .into_iter()
        .find(|f| f.media_id == "photo")
        .unwrap();
    let mut on_server = old_media(OLD_A, "SB1");
    on_server.file_name = photo.upload_name();
    mock.set_media("SB1", vec![on_server]);
    let automatic = super::approve(
        &mock,
        &token,
        &dry_run(&db, dir.path(), &mock, &token).await.orders[0],
        true,
    )
    .await;
    assert!(automatic.unwrap_err().to_string().contains("Thiếu video"));
    assert!(mock.completed_order_ids().is_empty());
    let allowed = resend_approval(&mock, &token, only_order(&db, dir.path()).await)
        .await
        .unwrap();
    assert_eq!(allowed.state, ApprovalState::Confirmed);
}

#[tokio::test]
async fn old_qc_video_cannot_satisfy_the_replacement_pair() {
    let (dir, db) = setup().await;
    let (mock, token) = rejected().await;
    mock.set_media(
        "SB1",
        vec![
            old_media(OLD_A, "SB1"),
            remote_video("65f0a1b2c3d4e5f6a7b8c9d3", "SB1"),
        ],
    );
    assigned(&db, dir.path(), "new-photo", "SB1", "PW1", 30).await;
    let outcome = super::upload_automatic_order(
        &db,
        &mock,
        &token,
        only_order(&db, dir.path()).await,
        &["new-photo".into()],
    )
    .await
    .unwrap();
    assert!(outcome.uploaded.is_empty() && !outcome.reopened && outcome.removed.is_empty());
    assert!(writes(&mock).is_empty());
}

#[tokio::test]
async fn automatic_upload_rechecks_duplicates_and_keeps_the_whole_order_without_writes() {
    let (dir, db) = setup().await;
    let (mock, token) = server(&EDIT).await;
    assigned(&db, dir.path(), "fresh", "SB1", "PW1", 30).await;
    assigned(&db, dir.path(), "same-size", "SB1", "PW1", 20).await;
    // Appears after the local plan was taken, e.g. another operator uploaded on the web.
    let plan = only_order(&db, dir.path()).await;
    mock.set_media("SB1", vec![old_media(OLD_A, "SB1")]);
    let result = super::upload_automatic_order(
        &db,
        &mock,
        &token,
        plan,
        &["fresh".into(), "same-size".into()],
    )
    .await
    .unwrap();
    assert!(result.uploaded.is_empty());
    assert!(result.approval.is_none());
    assert_eq!(result.failed.len(), 2);
    assert!(writes(&mock).is_empty());
    assert!(dir.path().join("fresh").exists());
    assert!(dir.path().join("same-size").exists());
}

#[tokio::test]
async fn automatic_upload_uses_the_existing_upload_and_approval_flow() {
    let (dir, db) = setup().await;
    let (mock, token) = server(&EDIT).await;
    assigned(&db, dir.path(), "fresh", "SB1", "PW1", 30).await;
    let result = super::upload_automatic_order(
        &db,
        &mock,
        &token,
        only_order(&db, dir.path()).await,
        &["fresh".into()],
    )
    .await
    .unwrap();
    assert_eq!(result.uploaded, ["fresh"]);
    assert_eq!(result.approval.unwrap().state, ApprovalState::Confirmed);
    assert_eq!(writes(&mock), ["upload_media", "complete_media"]);
}

#[tokio::test]
async fn each_file_gets_a_verdict_and_nothing_is_written() {
    let (dir, db) = setup().await;
    let (mock, token) = server(&EDIT).await;
    mock.set_media(
        "SB3",
        vec![serde_json::from_value::<MediaCapture>(
            serde_json::json!({ "_id": "m", "subBarcode": "SB3", "size": 40, "mimeType": "video/mp4" }),
        )
        .unwrap()],
    );
    mock.set_order_detail(
        "PW2",
        serde_json::json!({ "children": [{ "itemId": ITEM_THREE }] }),
    );
    mock.set_sub_items(
        ITEM_THREE,
        vec![SubItem {
            sub_barcode: "SB4".into(),
            status: Some("printed".into()),
            sku: None,
        }],
    );
    let media = dir.path();
    // Two queue entries of one order are one order here.
    assigned(&db, media, "fresh", "SB1", "PW1", 20).await;
    assigned(&db, media, "same-size", "order:PW1:2", "PW1", 40).await;
    assigned(&db, media, "gone", "SB1", "PW1", 21).await;
    assigned(&db, media, "changed", "SB1", "PW1", 22).await;
    std::fs::remove_file(media.join("gone")).unwrap();
    std::fs::write(media.join("changed"), b"short").unwrap();
    assigned(&db, media, "early", "SB4", "PW2", 23).await;
    assigned(&db, media, "no-order", "SB8", "PW404", 25).await;

    let run = dry_run(&db, media, &mock, &token).await;

    assert_eq!(run.orders.len(), 3);
    let first = order(&run, "PW1");
    assert_eq!(
        (first.existing, first.status.as_deref()),
        (Some(1), Some("finish"))
    );
    let verdict = |id: &str| {
        first
            .files
            .iter()
            .find(|f| f.media_id == id)
            .unwrap()
            .verdict
    };
    assert_eq!(verdict("fresh"), Verdict::Upload);
    assert_eq!(verdict("same-size"), Verdict::Review);
    assert_eq!(verdict("gone"), Verdict::Blocked);
    assert_eq!(verdict("changed"), Verdict::Blocked);
    assert!(order(&run, "PW2")
        .problem
        .as_ref()
        .unwrap()
        .contains("printed"));
    assert_eq!(verdicts(order(&run, "PW2")), [Verdict::Blocked]);
    assert!(order(&run, "PW404").problem.is_some());

    assert!(!mock
        .calls()
        .iter()
        .any(|c| c.starts_with("upload") || c.starts_with("complete")));
}

#[tokio::test]
async fn a_file_is_uploaded_once() {
    let (dir, db) = setup().await;
    let (mock, token) = server(&EDIT).await;
    assigned(&db, dir.path(), "a", "SB1", "PW1", 20).await;
    assigned(&db, dir.path(), "copy", "SB1", "PW1", 20).await;
    assigned(&db, dir.path(), "b", "SB1", "PW1", 30).await;
    let all = ["a".to_string(), "copy".into(), "b".into()];

    let outcome = upload_order(&db, &mock, &token, only_order(&db, dir.path()).await, &all)
        .await
        .unwrap();
    assert_eq!(outcome.uploaded, ["a", "b"]);
    assert_eq!(outcome.failed.len(), 1);
    // A chosen file did not get in, so approval is left to the user.
    assert!(outcome.approval.is_none() && mock.completed_order_ids().is_empty());
    let approval = resend_approval(&mock, &token, only_order(&db, dir.path()).await)
        .await
        .unwrap();
    assert_eq!(approval.state, ApprovalState::Confirmed);
    assert_eq!(mock.completed_order_ids(), [ORDER_ONE]);

    let run = dry_run(&db, dir.path(), &mock, &token).await;
    assert_eq!(
        verdicts(order(&run, "PW1")),
        [Verdict::Done, Verdict::Done, Verdict::Done]
    );
    let again = upload_order(&db, &mock, &token, only_order(&db, dir.path()).await, &all)
        .await
        .unwrap();
    // Already there counts as uploaded, so it gets cleaned up; the count below shows none was resent.
    assert_eq!(again.uploaded, all);
    let sent = mock
        .calls()
        .iter()
        .filter(|c| **c == "upload_media")
        .count();
    assert_eq!(sent, 2);
}

#[tokio::test]
async fn approval_follows_a_complete_upload_only() {
    let (dir, db) = setup().await;
    let (mock, token) = server(&EDIT).await;
    assigned(&db, dir.path(), "a", "SB1", "PW1", 20).await;
    // Nothing uploaded yet: nothing to approve.
    assert!(
        resend_approval(&mock, &token, only_order(&db, dir.path()).await)
            .await
            .is_err()
    );

    let outcome = upload_order(
        &db,
        &mock,
        &token,
        only_order(&db, dir.path()).await,
        &["a".into()],
    )
    .await
    .unwrap();

    let approval = outcome.approval.unwrap();
    assert_eq!(approval.state, ApprovalState::Confirmed);
    assert_eq!(approval.on_industry, ["a"]);
    assert_eq!(mock.completed_order_ids(), [ORDER_ONE]);
}

#[tokio::test]
async fn only_what_was_chosen_and_a_refusal_stops_the_rest() {
    let (dir, db) = setup().await;
    let (mock, token) = server(&EDIT).await;
    assigned(&db, dir.path(), "a", "SB1", "PW1", 20).await;
    assigned(&db, dir.path(), "b", "SB1", "PW1", 30).await;
    mock.reject_uploads_for("SB1");

    let outcome = upload_order(
        &db,
        &mock,
        &token,
        only_order(&db, dir.path()).await,
        &["a".into(), "b".into()],
    )
    .await
    .unwrap();
    assert!(outcome.uploaded.is_empty());
    assert_eq!(outcome.failed.len(), 2);
    assert_eq!(
        mock.calls()
            .iter()
            .filter(|c| **c == "upload_media")
            .count(),
        1
    );

    let none = upload_order(&db, &mock, &token, only_order(&db, dir.path()).await, &[])
        .await
        .unwrap();
    assert!(none.uploaded.is_empty() && none.failed.is_empty());
}

#[tokio::test]
async fn missing_permission_and_a_lost_connection() {
    let (dir, db) = setup().await;
    let (mock, token) = server(&EDIT).await;
    assigned(&db, dir.path(), "a", "SB1", "PW1", 20).await;

    let (reader, reader_token) = server(&[permission::ORDERS_READ]).await;
    let run = dry_run(&db, dir.path(), &reader, &reader_token).await;
    assert_eq!(verdicts(order(&run, "PW1")), [Verdict::Blocked]);

    let orders = local(&db, dir.path()).await.unwrap();
    mock.fail_next(IndustryError::Timeout);
    assert!(matches!(
        check_remote(&mock, &token, orders).await,
        Err(IndustryError::Timeout)
    ));
}

#[tokio::test]
async fn an_order_lists_its_media_and_what_came_with_it() {
    let (dir, db) = setup().await;
    for id in ["mine", "beside", "taken", "apart"] {
        assigned(&db, dir.path(), id, "SB1", "PW1", 20).await;
    }
    for statement in [
        "UPDATE telegram_media SET grouped_id = 7 WHERE id <> 'apart'",
        "UPDATE artwork_confirmations SET pw_order_id = 'PW2' WHERE media_id = 'taken'",
        "DELETE FROM artwork_confirmations WHERE media_id IN ('beside', 'apart')",
    ] {
        sqlx::query(statement).execute(&db).await.unwrap();
    }

    let found = super::order_media(&db, "PW1").await.unwrap();

    let ids = |files: &[super::MediaRef]| -> Vec<String> {
        files.iter().map(|f| f.media_id.clone()).collect()
    };
    assert_eq!(ids(&found.assigned), ["mine"]);
    assert_eq!(ids(&found.siblings), ["beside"]);
}

const OLD_A: &str = "65f0a1b2c3d4e5f6a7b8c9b1";
const OLD_B: &str = "65f0a1b2c3d4e5f6a7b8c9b2";

fn old_media(id: &str, sub_barcode: &str) -> MediaCapture {
    serde_json::from_value(serde_json::json!({
        "_id": id, "subBarcode": sub_barcode, "fileUrl": format!("https://files/{id}.jpg"),
        "mimeType": "image/jpeg", "size": 20
    }))
    .unwrap()
}

/// PW1 rejected by CRM: every item in "QC error", two old files on it.
async fn rejected() -> (MockIndustryClient, AccessToken) {
    let (mock, token) = server(&[permission::ORDERS_READ, permission::ORDERS_EDIT]).await;
    let item = |code: &str| SubItem {
        sub_barcode: code.into(),
        status: Some("qc-error".into()),
        sku: None,
    };
    mock.set_sub_items(ITEM_ONE, vec![item("SB1")]);
    mock.set_sub_items(ITEM_TWO, vec![item("SB2")]);
    mock.set_media("SB1", vec![old_media(OLD_A, "SB1")]);
    mock.set_media("SB2", vec![old_media(OLD_B, "SB2")]);
    (mock, token)
}

fn writes(mock: &MockIndustryClient) -> Vec<&'static str> {
    let names = [
        "finish_qc_error",
        "delete_media",
        "upload_media",
        "complete_media",
    ];
    mock.calls()
        .into_iter()
        .filter(|c| names.contains(c))
        .collect()
}

#[tokio::test]
async fn qc_error_order_is_finished_emptied_uploaded_then_sent_to_crm() {
    let (dir, db) = setup().await;
    assigned(&db, dir.path(), "new", "SB1", "PW1", 20).await;
    assigned_video(&db, dir.path(), "new-video").await;
    let (mock, token) = rejected().await;

    let check = dry_run(&db, dir.path(), &mock, &token).await;
    let plan = order(&check, "PW1");
    assert!(plan.qc_error && plan.problem.is_none());
    assert_eq!(plan.to_remove, 2);
    // The old file of the same size goes away, so it holds nothing back.
    assert_eq!(verdicts(plan), vec![Verdict::Upload, Verdict::Upload]);
    assert!(writes(&mock).is_empty());

    let outcome = upload_order(
        &db,
        &mock,
        &token,
        only_order(&db, dir.path()).await,
        &["new".into(), "new-video".into()],
    )
    .await
    .unwrap();
    assert_eq!(
        writes(&mock),
        [
            "finish_qc_error",
            "delete_media",
            "delete_media",
            "upload_media",
            "upload_media",
            "complete_media"
        ]
    );
    assert!(outcome.reopened);
    assert_eq!(outcome.removed.len(), 2);
    assert_eq!(outcome.uploaded, ["new", "new-video"]);
    assert!(only_order(&db, dir.path()).await.stale.is_empty());
}

#[tokio::test]
async fn a_retry_removes_only_the_old_media_that_is_left() {
    let (dir, db) = setup().await;
    assigned(&db, dir.path(), "new", "SB1", "PW1", 30).await;
    assigned_video(&db, dir.path(), "new-video").await;
    let (mock, token) = rejected().await;
    mock.fail_delete_of(OLD_B);
    let chosen = ["new".to_string(), "new-video".to_string()];

    let first = upload_order(
        &db,
        &mock,
        &token,
        only_order(&db, dir.path()).await,
        &chosen,
    )
    .await
    .unwrap();
    assert!(first.reopened && first.uploaded.is_empty() && first.approval.is_none());
    assert_eq!(first.removed, [OLD_A]);
    assert_eq!(first.failed.len(), 2);

    // The order is finished now; something uploaded on the web meanwhile stays.
    let web = "65f0a1b2c3d4e5f6a7b8c9b3";
    mock.set_media("SB1", vec![old_media(web, "SB1")]);
    let second = upload_order(
        &db,
        &mock,
        &token,
        only_order(&db, dir.path()).await,
        &chosen,
    )
    .await
    .unwrap();
    assert!(!second.reopened);
    assert_eq!(second.removed, [OLD_B]);
    assert_eq!(second.uploaded, ["new", "new-video"]);
    let kept = mock.media_by_barcode(&token, "SB1").await.unwrap();
    assert!(kept.iter().any(|m| m.id == web));
}

#[tokio::test]
async fn qc_error_order_is_untouched_when_a_chosen_file_cannot_be_sent() {
    let (dir, db) = setup().await;
    assigned(&db, dir.path(), "good", "SB1", "PW1", 30).await;
    assigned(&db, dir.path(), "gone", "SB1", "PW1", 40).await;
    std::fs::remove_file(dir.path().join("gone")).unwrap();
    let (mock, token) = rejected().await;

    let outcome = upload_order(
        &db,
        &mock,
        &token,
        only_order(&db, dir.path()).await,
        &["good".into(), "gone".into()],
    )
    .await
    .unwrap();
    assert_eq!(outcome.failed.len(), 2);
    assert!(writes(&mock).is_empty());
}

#[tokio::test]
async fn artwork_selection_over_five_images_or_two_videos_never_writes() {
    for images in [true, false] {
        let (dir, db) = setup().await;
        let (mock, token) = server(&[permission::ORDERS_READ, permission::ORDERS_EDIT]).await;
        for n in 0..if images { 6 } else { 1 } {
            assigned(&db, dir.path(), &format!("p{n}"), "SB1", "PW1", 60 + n).await;
        }
        assigned_video(&db, dir.path(), "v1").await;
        if !images {
            assigned_video(&db, dir.path(), "v2").await;
            assigned_video(&db, dir.path(), "v3").await;
        }
        let plan = local(&db, dir.path()).await.unwrap().remove(0);
        let ids: Vec<_> = plan.files.iter().map(|f| f.media_id.clone()).collect();
        let outcome = upload_order(&db, &mock, &token, plan, &ids).await.unwrap();
        assert!(outcome.uploaded.is_empty());
        assert!(outcome.approval.is_none());
        assert_eq!(outcome.failed.len(), ids.len());
        assert!(outcome.failed.iter().all(|f| f.reason.contains("tối đa")));
    }
}

fn neon_sku(mock: &MockIndustryClient, on_sub_item: bool) {
    mock.set_order_detail(
        "PW1",
        serde_json::json!({ "orderId": ORDER_ONE, "children": [
            { "itemId": ITEM_ONE, "sku": "MUG" },
            { "itemId": ITEM_TWO, "sku": if on_sub_item { "SIGN" } else { "LED-NeOn-Sign" } },
        ]}),
    );
    if on_sub_item {
        mock.set_sub_items(
            ITEM_TWO,
            vec![SubItem {
                sub_barcode: "SB3".into(),
                status: Some("qc".into()),
                sku: Some("NeOn Sign".into()),
            }],
        );
    }
}

#[tokio::test]
async fn neon_sku_on_any_item_requires_two_photos_only_for_automatic_upload() {
    for on_sub_item in [false, true] {
        for automatic in [false, true] {
            for photos in [1, 2] {
                let (dir, db) = setup().await;
                let (mock, token) = server(&EDIT).await;
                neon_sku(&mock, on_sub_item);
                let mut chosen = Vec::new();
                for n in 0..photos {
                    let id = format!("p{n}");
                    assigned(&db, dir.path(), &id, "SB1", "PW1", 30 + n).await;
                    chosen.push(id);
                }
                let plan = only_order(&db, dir.path()).await;
                let result = if automatic {
                    super::upload_automatic_order(&db, &mock, &token, plan, &chosen).await
                } else {
                    upload_order(&db, &mock, &token, plan, &chosen).await
                }
                .unwrap();
                if automatic && photos == 1 {
                    assert!(result.uploaded.is_empty());
                    assert!(result.failed[0].reason.contains("2 ảnh"));
                    assert!(writes(&mock).is_empty());
                } else {
                    assert_eq!(result.uploaded, chosen);
                    assert_eq!(result.approval.unwrap().state, ApprovalState::Confirmed);
                }
            }
        }
    }
}

#[tokio::test]
async fn neon_counts_retained_photos_but_does_not_count_a_done_file_twice() {
    for already_uploaded in [false, true] {
        let (dir, db) = setup().await;
        let (mock, token) = server(&EDIT).await;
        neon_sku(&mock, false);
        assigned(&db, dir.path(), "photo", "SB1", "PW1", 30).await;
        let plan = only_order(&db, dir.path()).await;
        let mut remote = old_media(OLD_A, "SB1");
        if already_uploaded {
            remote.file_name = plan.files[0].upload_name();
        }
        mock.set_media("SB1", vec![remote]);
        let result = super::upload_automatic_order(&db, &mock, &token, plan, &["photo".into()])
            .await
            .unwrap();
        if already_uploaded {
            assert!(result.uploaded.is_empty());
            assert!(result.failed[0].reason.contains("2 ảnh"));
            assert!(writes(&mock).is_empty());
        } else {
            assert_eq!(result.uploaded, ["photo"]);
            assert_eq!(result.approval.unwrap().state, ApprovalState::Confirmed);
        }
    }
}

#[tokio::test]
async fn neon_rechecks_server_photo_count_before_automatic_approval() {
    let (dir, db) = setup().await;
    let (mock, token) = server(&EDIT).await;
    neon_sku(&mock, false);
    assigned(&db, dir.path(), "photo", "SB1", "PW1", 30).await;
    mock.set_media("SB1", vec![old_media(OLD_A, "SB1")]);
    let checked = dry_run(&db, dir.path(), &mock, &token).await;
    let result = super::approve(&mock, &token, &checked.orders[0], true).await;
    assert!(result.unwrap_err().to_string().contains("2 ảnh"));
    assert!(mock.completed_order_ids().is_empty());
    mock.set_media("SB2", vec![old_media(OLD_B, "SB2")]);
    let result = super::approve(&mock, &token, &checked.orders[0], true)
        .await
        .unwrap();
    assert_eq!(result.state, ApprovalState::Confirmed);
}

#[tokio::test]
async fn neon_does_not_count_old_qc_photos_toward_the_new_set() {
    let (dir, db) = setup().await;
    let (mock, token) = rejected().await;
    neon_sku(&mock, false);
    mock.set_media(
        "SB1",
        vec![old_media(OLD_A, "SB1"), old_media(OLD_B, "SB1")],
    );
    assigned(&db, dir.path(), "photo", "SB1", "PW1", 30).await;
    assigned_video(&db, dir.path(), "video").await;
    let result = super::upload_automatic_order(
        &db,
        &mock,
        &token,
        only_order(&db, dir.path()).await,
        &["photo".into(), "video".into()],
    )
    .await
    .unwrap();
    assert!(result.uploaded.is_empty() && !result.reopened && result.removed.is_empty());
    assert!(result.failed[0].reason.contains("2 ảnh"));
    assert!(writes(&mock).is_empty());
}
