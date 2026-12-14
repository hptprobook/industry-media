use super::*;
use crate::industry::dto::{permission, SubItem};
use crate::industry::{
    mock::{sample_user, MockIndustryClient},
    IndustryClient,
};
const CODE: &str = "4233768137-1- itc";
const ITEM: &str = "65f0a1b2c3d4e5f6a7b8c901";
const ORDER: &str = "65f0a1b2c3d4e5f6a7b8c9aa";
async fn fixture(
    status: &str,
) -> (
    tempfile::TempDir,
    sqlx::SqlitePool,
    MockIndustryClient,
    AccessToken,
) {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("test.sqlite"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO telegram_chats(account_id,chat_id,kind,title,workflow) VALUES(1,2,'group','Packing','packaging')")
        .execute(&db).await.unwrap();
    photo(&db, dir.path(), "one", 1, Some(77)).await;
    let mock = MockIndustryClient::new();
    mock.add_account(
        "packing@example.test",
        "pw",
        sample_user(&[permission::ORDERS_READ, permission::ORDERS_EDIT]),
    );
    let token = mock
        .login("packing@example.test", "pw")
        .await
        .unwrap()
        .token;
    mock.set_order_detail(
        CODE,
        serde_json::json!({"orderId":ORDER,"pwOrderId":CODE,"children":[{"itemId":ITEM}]}),
    );
    mock.set_sub_items(
        ITEM,
        vec![SubItem {
            sub_barcode: "SB1".into(),
            status: Some(status.into()),
            sku: None,
        }],
    );
    (dir, db, mock, token)
}
async fn photo(
    db: &sqlx::SqlitePool,
    dir: &std::path::Path,
    id: &str,
    msg: i64,
    group: Option<i64>,
) {
    let mut bytes = vec![0u8; 24];
    bytes[..3].copy_from_slice(&[0xff, 0xd8, 0xff]);
    std::fs::write(dir.join(id), bytes).unwrap();
    sqlx::query(
        "INSERT INTO telegram_media(id,account_id,chat_id,message_id,grouped_id,message_date,
        media_type,mime_type,file_size,local_file_path,download_status)
        VALUES(?1,1,2,?2,?3,'2026-12-09','photo','image/jpeg',24,?1,'completed')",
    )
    .bind(id)
    .bind(msg)
    .bind(group)
    .execute(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO packaging_results(media_id,detected_code,state) VALUES(?,?,'ready')")
        .bind(id)
        .bind(CODE)
        .execute(db)
        .await
        .unwrap();
}
#[tokio::test]
async fn packing_and_shipping_upload_photos_without_video_completion_or_status_changes() {
    for status in ["qc", "shipped"] {
        let (dir, db, mock, token) = fixture(status).await;
        let receipt = crate::upload::packaging::send(
            &db,
            dir.path(),
            &mock,
            &token,
            "https://example.test",
            1,
            "one",
            CODE,
        )
        .await
        .unwrap();
        assert!(!receipt.already_there);
        assert!(mock.calls().contains(&"upload_media"));
        assert!(!mock.calls().iter().any(|c| [
            "complete_media",
            "finish_qc_error",
            "delete_media"
        ]
        .contains(c)));
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT state FROM packaging_results WHERE media_id='one'"
            )
            .fetch_one(&db)
            .await
            .unwrap(),
            "uploaded"
        );
        assert!(dir.path().join("one").exists());
        assert!(crate::upload::local(&db, dir.path())
            .await
            .unwrap()
            .is_empty());
    }
}
#[tokio::test]
async fn unknown_order_or_wrong_status_never_uploads_and_keeps_the_photo() {
    for status in ["finish", "media", "packaged", "canceled"] {
        let (dir, db, mock, token) = fixture(status).await;
        let error = crate::upload::packaging::send(
            &db,
            dir.path(),
            &mock,
            &token,
            "https://example.test",
            1,
            "one",
            CODE,
        )
        .await
        .unwrap_err();
        store::hold(&db, "one", &error.to_string()).await.unwrap();
        assert!(!mock.calls().contains(&"upload_media"));
        let page = store::albums(&db, 1, "review", 10, 0).await.unwrap();
        assert_eq!(page.items[0].photos[0].state, "review");
        assert!(page.items[0].photos[0].reason.is_some());
        assert!(dir.path().join("one").exists());
    }
    let (dir, db, mock, token) = fixture("qc").await;
    assert!(crate::upload::packaging::send(
        &db,
        dir.path(),
        &mock,
        &token,
        "https://example.test",
        1,
        "one",
        "4245862632"
    )
    .await
    .is_err());
    assert!(!mock.calls().contains(&"upload_media"));
}
#[tokio::test]
async fn a_restart_reconciles_the_hash_name_instead_of_uploading_twice() {
    let (dir, db, mock, token) = fixture("qc").await;
    crate::upload::packaging::send(
        &db,
        dir.path(),
        &mock,
        &token,
        "https://example.test",
        1,
        "one",
        CODE,
    )
    .await
    .unwrap();
    sqlx::query("UPDATE packaging_results SET state='ready'")
        .execute(&db)
        .await
        .unwrap();
    let again = crate::upload::packaging::send(
        &db,
        dir.path(),
        &mock,
        &token,
        "https://example.test",
        1,
        "one",
        CODE,
    )
    .await
    .unwrap();
    assert!(again.already_there);
    assert_eq!(
        mock.calls()
            .iter()
            .filter(|c| **c == "upload_media")
            .count(),
        1
    );
}
#[tokio::test]
async fn albums_are_real_telegram_groups_and_a_detected_code_is_not_inherited() {
    let (dir, db, _mock, _token) = fixture("qc").await;
    photo(&db, dir.path(), "two", 2, Some(77)).await;
    photo(&db, dir.path(), "three", 3, None).await;
    store::scan_result(&db, "two", Err("Không thấy nhãn OrderID rõ ràng"))
        .await
        .unwrap();
    let page = store::albums(&db, 1, "review", 10, 0).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(
        page.items
            .iter()
            .find(|a| a.key == "1:2:g77")
            .unwrap()
            .photos
            .len(),
        2
    );
    assert!(page
        .items
        .iter()
        .flat_map(|a| &a.photos)
        .find(|p| p.media_id == "two")
        .unwrap()
        .code()
        .is_none());
    assert_eq!(store::pending(&db, 2).await.unwrap().len(), 0);
    assert!(crate::artwork::store::downloaded_files(&db)
        .await
        .unwrap()
        .is_empty());
    assert!(crate::artwork::automation::downloaded_ids(&db)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn request_is_idempotent_and_review_survives_group_rerouting() {
    let (dir, db, _mock, _token) = fixture("qc").await;
    assert!(request(&db).await.unwrap());
    assert!(!request(&db).await.unwrap());
    store::scan_result(&db, "one", Err("Không đọc được mã"))
        .await
        .unwrap();
    sqlx::query("UPDATE telegram_chats SET workflow='media'")
        .execute(&db)
        .await
        .unwrap();
    let page = store::albums(&db, 1, "review", 10, 0).await.unwrap();
    assert_eq!(page.total, 1);
    assert!(!page.items[0].monitored);
    assert!(crate::artwork::store::downloaded_files(&db)
        .await
        .unwrap()
        .is_empty());
    assert!(crate::artwork::automation::downloaded_ids(&db)
        .await
        .unwrap()
        .is_empty());
    assert!(store::pending(&db, 1).await.unwrap().is_empty());
    assert!(dir.path().join("one").exists());
}

#[tokio::test]
async fn ignored_photo_survives_restart_and_never_scans_or_uploads_until_restored() {
    let (dir, db, mock, token) = fixture("qc").await;
    photo(&db, dir.path(), "two", 2, Some(77)).await;
    store::set_ignored(&db, 1, "1:2:g77", &["one".into()], true)
        .await
        .unwrap();
    store::scan_result(&db, "one", Err("late scan"))
        .await
        .unwrap();
    store::hold(&db, "one", "late upload").await.unwrap();
    db.close().await;
    let db = crate::database::open(&dir.path().join("test.sqlite"))
        .await
        .unwrap();
    let pending = store::pending(&db, 1).await.unwrap();
    assert_eq!(
        pending
            .iter()
            .map(|p| p.media_id.as_str())
            .collect::<Vec<_>>(),
        ["two"]
    );
    let review = store::albums(&db, 1, "review", 10, 0).await.unwrap();
    assert_eq!(review.items[0].photos.len(), 1);
    assert_eq!(review.items[0].photos[0].media_id, "two");
    let ignored = store::albums(&db, 1, "ignored", 10, 0).await.unwrap();
    assert_eq!(ignored.items[0].photos[0].media_id, "one");
    assert!(ignored.items[0].photos[0].ignored);
    assert_eq!(ignored.items[0].photos[0].state, "ready");
    assert!(crate::upload::packaging::send(
        &db,
        dir.path(),
        &mock,
        &token,
        "https://example.test",
        1,
        "one",
        CODE
    )
    .await
    .is_err());
    assert!(!mock.calls().contains(&"upload_media"));
    assert!(dir.path().join("one").exists());
    store::set_ignored(&db, 1, "1:2:g77", &["one".into()], false)
        .await
        .unwrap();
    assert_eq!(store::pending(&db, 1).await.unwrap().len(), 2);
    assert!(store::albums(&db, 1, "ignored", 10, 0)
        .await
        .unwrap()
        .items
        .is_empty());
}

#[tokio::test]
async fn skip_validates_whole_selection_account_and_album_before_committing() {
    let (dir, db, _, _) = fixture("qc").await;
    photo(&db, dir.path(), "other", 3, None).await;
    for (account, key, ids) in [
        (2, "1:2:g77", vec!["one".into()]),
        (1, "1:2:m3", vec!["one".into()]),
        (1, "1:2:g77", vec!["one".into(), "other".into()]),
        (1, "1:2:g77", vec!["one".into(), "one".into()]),
    ] {
        assert!(store::set_ignored(&db, account, key, &ids, true)
            .await
            .is_err());
        let ignored: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM packaging_results WHERE ignored=1")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(ignored, 0);
    }
    sqlx::query("UPDATE packaging_results SET state='uploaded' WHERE media_id='one'")
        .execute(&db)
        .await
        .unwrap();
    assert!(store::set_ignored(&db, 1, "1:2:g77", &["one".into()], true)
        .await
        .is_err());
}

#[tokio::test]
async fn ignored_pending_download_does_not_block_the_packaging_queue() {
    let (_dir, db, _, _) = fixture("qc").await;
    sqlx::query("UPDATE telegram_media SET download_status='pending' WHERE id='one'")
        .execute(&db)
        .await
        .unwrap();
    assert!(store::busy(&db, 1).await.unwrap());
    store::set_ignored(&db, 1, "1:2:g77", &["one".into()], true)
        .await
        .unwrap();
    assert!(!store::busy(&db, 1).await.unwrap());
}

#[tokio::test]
async fn upload_keeps_opaque_order_codes_including_spaces_and_punctuation() {
    for code in ["4235978708-ITC", "aB  / #42", "Đơn số 17"] {
        let (dir, db, mock, token) = fixture("qc").await;
        mock.set_order_detail(
            code,
            serde_json::json!({"orderId":ORDER,"pwOrderId":code,"children":[{"itemId":ITEM}]}),
        );
        let receipt = crate::upload::packaging::send(
            &db,
            dir.path(),
            &mock,
            &token,
            "https://example.test",
            1,
            "one",
            code,
        )
        .await
        .unwrap();
        assert_eq!(receipt.order_code, code);
        let saved: String =
            sqlx::query_scalar("SELECT uploaded_code FROM packaging_results WHERE media_id='one'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(saved, code);
    }
}

#[tokio::test]
async fn a_photo_is_not_uploaded_until_crm_has_it() {
    let (dir, db, mock, token) = fixture("qc").await;
    let send = || {
        crate::upload::packaging::send(
            &db,
            dir.path(),
            &mock,
            &token,
            "https://example.test",
            1,
            "one",
            CODE,
        )
    };
    mock.fail_media_sync_for(ORDER, true);
    assert!(send().await.is_err());
    assert!(store::uploaded_code(&db, "one").await.unwrap().is_none());

    mock.fail_media_sync_for(ORDER, false);
    assert!(send().await.unwrap().already_there);
    let calls = mock.calls();
    assert_eq!(calls.iter().filter(|c| **c == "upload_media").count(), 1);
    assert_eq!(calls.iter().filter(|c| **c == "sync_media").count(), 2);
}

#[tokio::test]
async fn cleanup_deletes_only_confirmed_uploads() {
    let (dir, db, mock, token) = fixture("qc").await;
    photo(&db, dir.path(), "two", 2, Some(77)).await;
    crate::upload::packaging::send(
        &db,
        dir.path(),
        &mock,
        &token,
        "https://example.test",
        1,
        "one",
        CODE,
    )
    .await
    .unwrap();
    let thumbnail = |id: &str| dir.path().join(format!("{id}.thumb"));
    let dirs = crate::telegram::library::Dirs {
        media: dir.path(),
        thumbnail: &thumbnail,
    };
    let removed = delete_uploaded(&db, &dirs).await.unwrap();
    assert_eq!((removed.deleted, removed.failed), (1, 0));
    assert!(!dir.path().join("one").exists());
    assert!(dir.path().join("two").exists());
    let page = store::albums(&db, 1, "all", 10, 0).await.unwrap();
    let left: Vec<_> = page.items[0].photos.iter().map(|p| &p.media_id).collect();
    assert_eq!(left, ["two"]);
}

#[tokio::test]
async fn a_stopped_step_is_remembered_and_the_others_keep_running() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("test.sqlite"))
        .await
        .unwrap();
    store::set_stopped(&db, store::Step::Download, true)
        .await
        .unwrap();
    store::set_stopped(&db, store::Step::Download, true)
        .await
        .unwrap();
    assert!(store::stopped(&db, store::Step::Download).await.unwrap());
    assert!(!store::stopped(&db, store::Step::Scan).await.unwrap());
    store::set_stopped(&db, store::Step::Download, false)
        .await
        .unwrap();
    assert!(!store::stopped(&db, store::Step::Download).await.unwrap());
    assert_eq!(
        store::counts(&db, 1).await.unwrap(),
        store::Counts::default()
    );
}
