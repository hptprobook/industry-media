use super::*;
use crate::industry::dto::{permission, SubItem};
use crate::industry::{
    mock::{sample_user, MockIndustryClient},
    IndustryClient,
};
const CODE: &str = "4244230949";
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
    assert!(crate::artwork::store::unindexed_media(&db)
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
    assert!(crate::artwork::store::unindexed_media(&db)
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
