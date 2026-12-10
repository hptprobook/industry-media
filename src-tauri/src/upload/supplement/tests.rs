use super::*;
use crate::industry::dto::{MediaCapture, SubItem};
use crate::industry::mock::{sample_user, MockIndustryClient};
const ORDER: &str = "65f0a1b2c3d4e5f6a7b8c9aa";
const ITEM: &str = "65f0a1b2c3d4e5f6a7b8c901";
const CODE: &str = "4244230949";
const BASE: &str = "https://example.test";
struct Fixture {
    dir: tempfile::TempDir,
    db: SqlitePool,
    client: MockIndustryClient,
    token: AccessToken,
}
impl Fixture {
    async fn new(status: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::database::open(&dir.path().join("test.sqlite"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO telegram_chats(account_id,chat_id,kind,title,workflow) VALUES(1,2,'group','Photos','media')").execute(&db).await.unwrap();
        for (id, msg, group, colour) in [("one", 1, 77, 1), ("two", 2, 77, 2), ("other", 3, 88, 3)]
        {
            let mut bytes = vec![colour; 24];
            bytes[..3].copy_from_slice(&[0xff, 0xd8, 0xff]);
            std::fs::write(dir.path().join(id), bytes).unwrap();
            sqlx::query("INSERT INTO telegram_media(id,account_id,chat_id,message_id,grouped_id,message_date,media_type,mime_type,file_size,local_file_path,download_status) VALUES(?1,1,2,?2,?3,'2026-12-09','photo','image/jpeg',24,?1,'completed')")
                .bind(id).bind(msg).bind(group).execute(&db).await.unwrap();
        }
        let client = MockIndustryClient::new();
        client.add_account(
            "media@example.test",
            "pw",
            sample_user(&[permission::ORDERS_READ, permission::ORDERS_EDIT]),
        );
        let token = client
            .login("media@example.test", "pw")
            .await
            .unwrap()
            .token;
        client.set_order_detail(
            CODE,
            serde_json::json!({"orderId":ORDER,"pwOrderId":CODE,"children":[{"itemId":ITEM}]}),
        );
        client.set_sub_items(
            ITEM,
            vec![SubItem {
                sub_barcode: "SB1".into(),
                status: Some(status.into()),
                sku: None,
            }],
        );
        client.set_media(
            "SB1",
            vec![
                old("65f0a1b2c3d4e5f6a7b8c910"),
                old("65f0a1b2c3d4e5f6a7b8c911"),
            ],
        );
        Self {
            dir,
            db,
            client,
            token,
        }
    }
    fn input(&self, ids: &[&str]) -> Input {
        Input {
            album_key: "one".into(),
            pw_order_id: CODE.into(),
            media_ids: ids.iter().map(|v| (*v).into()).collect(),
            expected_fingerprint: None,
        }
    }
    async fn checked(&self, ids: &[&str]) -> Input {
        let mut input = self.input(ids);
        let plan = check(
            &self.db,
            self.dir.path(),
            &self.client,
            &self.token,
            BASE,
            1,
            &input,
        )
        .await
        .unwrap();
        input.expected_fingerprint = Some(plan.fingerprint);
        input
    }
    async fn send(&self, input: &Input) -> AppResult<Outcome> {
        send(
            &self.db,
            self.dir.path(),
            &self.client,
            &self.token,
            BASE,
            1,
            input,
            || std::future::ready(true),
        )
        .await
    }
    fn no_status_or_delete_calls(&self) {
        assert!(!self.client.calls().iter().any(|c| [
            "complete_media",
            "finish_qc_error",
            "delete_media"
        ]
        .contains(c)));
    }
}
fn old(id: &str) -> MediaCapture {
    MediaCapture {
        id: id.into(),
        sub_barcode: "SB1".into(),
        pw_order_id: Some(CODE.into()),
        order_id: Some(ORDER.into()),
        file_name: Some(format!("old-{id}.jpg")),
        file_url: Some(format!("https://example.test/{id}.jpg")),
        mime_type: Some("image/jpeg".into()),
        size: Some(1234),
        uploaded_by: None,
        created_at: None,
    }
}

#[tokio::test]
async fn append_selected_photo_after_media_qc_or_shipping_preserves_old_files_and_status() {
    for status in ["media", "qc", "packaged", "shipped"] {
        let f = Fixture::new(status).await;
        let input = f.checked(&["one"]).await;
        let result = f.send(&input).await.unwrap();
        assert_eq!(result.uploaded, vec!["one"]);
        assert!(result.crm_synced);
        let remote = f.client.media_by_order(&f.token, ORDER).await.unwrap();
        assert_eq!(remote.len(), 3);
        assert!(remote
            .iter()
            .any(|m| m.file_name.as_ref().is_some_and(|n| n.starts_with("old-"))));
        assert_eq!(
            f.client
                .order_sub_items(&f.token, ITEM, 1)
                .await
                .unwrap()
                .data[0]
                .status
                .as_deref(),
            Some(status)
        );
        assert!(!f.client.calls().contains(&"list_pending_media"));
        assert!(f.dir.path().join("two").exists());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM uploaded_orders")
                .fetch_one(&f.db)
                .await
                .unwrap(),
            0
        );
        f.no_status_or_delete_calls();
    }
}
#[tokio::test]
async fn failed_crm_sync_keeps_photo_and_retry_only_syncs_without_uploading_twice() {
    let f = Fixture::new("qc").await;
    f.client.fail_media_sync_for(ORDER, true);
    let input = f.checked(&["one"]).await;
    let first = f.send(&input).await.unwrap();
    assert!(!first.crm_synced && first.sync_problem.is_some());
    assert!(f.dir.path().join("one").exists());
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT state FROM supplement_media WHERE media_id='one'")
            .fetch_one(&f.db)
            .await
            .unwrap(),
        "uploaded"
    );
    let (albums, _) = crate::albums::list(&f.db, 20, 0).await.unwrap();
    assert!(albums
        .iter()
        .flat_map(|a| &a.files)
        .find(|m| m.media_id == "one")
        .unwrap()
        .supplement
        .as_ref()
        .unwrap()
        .error
        .is_some());
    assert!(!crate::artwork::automation::downloaded_ids(&f.db)
        .await
        .unwrap()
        .contains("one"));
    assert!(crate::albums::assign(&f.db, "SB1", &["one".into()])
        .await
        .is_err());
    f.client.fail_media_sync_for(ORDER, false);
    let input = f.checked(&["one"]).await;
    let result = f.send(&input).await.unwrap();
    assert!(result.crm_synced);
    assert_eq!(result.already_present, vec!["one"]);
    assert_eq!(
        f.client
            .calls()
            .iter()
            .filter(|c| **c == "upload_media")
            .count(),
        1
    );
    f.no_status_or_delete_calls();
}
#[tokio::test]
async fn rejects_other_album_account_order_or_initial_empty_order_before_upload() {
    let f = Fixture::new("qc").await;
    assert!(check(
        &f.db,
        f.dir.path(),
        &f.client,
        &f.token,
        BASE,
        1,
        &f.input(&["one", "other"])
    )
    .await
    .is_err());
    assert!(check(
        &f.db,
        f.dir.path(),
        &f.client,
        &f.token,
        BASE,
        9,
        &f.input(&["one"])
    )
    .await
    .is_err());
    let mut input = f.input(&["one"]);
    input.pw_order_id = "0000000000".into();
    assert!(f.send(&input).await.is_err());
    f.client.set_media("SB1", Vec::new());
    assert!(f.send(&f.input(&["one"])).await.is_err());
    assert!(!f.client.calls().contains(&"upload_media"));
    for status in ["qc-error", "canceled", "print"] {
        let f = Fixture::new(status).await;
        assert!(f.send(&f.input(&["one"])).await.is_err());
        f.no_status_or_delete_calls();
    }
    let f = Fixture::new("qc").await;
    sqlx::query("UPDATE telegram_media SET mime_type='video/mp4' WHERE id='one'")
        .execute(&f.db)
        .await
        .unwrap();
    let plan = check(
        &f.db,
        f.dir.path(),
        &f.client,
        &f.token,
        BASE,
        1,
        &f.input(&["one"]),
    )
    .await
    .unwrap();
    assert!(plan.problem.is_some()); // A JPEG renamed to video still fails the signature check.
    assert!(f.send(&f.input(&["one"])).await.is_err());
}
#[tokio::test]
async fn stale_preview_changed_bytes_or_server_never_writes_and_duplicate_selection_is_blocked() {
    let f = Fixture::new("qc").await;
    let input = f.checked(&["one"]).await;
    assert!(send(
        &f.db,
        f.dir.path(),
        &f.client,
        &f.token,
        "https://other.test",
        1,
        &input,
        || std::future::ready(true)
    )
    .await
    .is_err());
    let mut bytes = std::fs::read(f.dir.path().join("one")).unwrap();
    bytes[20] = 99;
    std::fs::write(f.dir.path().join("one"), &bytes).unwrap();
    assert!(f.send(&input).await.is_err());
    std::fs::write(f.dir.path().join("two"), bytes).unwrap();
    let input = f.checked(&["one", "two"]).await;
    assert!(f.send(&input).await.is_err());
    assert!(!f.client.calls().contains(&"upload_media"));
}
#[tokio::test]
async fn stops_before_next_photo_and_cleanup_never_removes_album_siblings() {
    let f = Fixture::new("qc").await;
    let input = f.checked(&["one", "two"]).await;
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let result = send(
        &f.db,
        f.dir.path(),
        &f.client,
        &f.token,
        BASE,
        1,
        &input,
        || std::future::ready(calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0),
    )
    .await
    .unwrap();
    assert_eq!(result.uploaded, vec!["one"]);
    assert_eq!(result.failed.len(), 1);
    assert!(result.crm_synced);
    let thumb = |id: &str| f.dir.path().join(format!("{id}.thumb"));
    let dirs = crate::telegram::library::Dirs {
        media: f.dir.path(),
        thumbnail: &thumb,
    };
    crate::telegram::library::delete_uploaded(&f.db, &dirs, &result.uploaded)
        .await
        .unwrap();
    assert!(!f.dir.path().join("one").exists());
    assert!(f.dir.path().join("two").exists() && f.dir.path().join("other").exists());
    assert_eq!(
        f.client
            .media_by_order(&f.token, ORDER)
            .await
            .unwrap()
            .len(),
        3
    );
}
#[tokio::test]
async fn uncertain_upload_does_not_complete_or_sync_and_failed_photo_remains_retryable() {
    let f = Fixture::new("qc").await;
    f.client.reject_uploads_for("SB1");
    let input = f.checked(&["one"]).await;
    let result = f.send(&input).await.unwrap();
    assert!(result.uploaded.is_empty() && !result.failed.is_empty());
    assert!(!f.client.calls().contains(&"sync_media"));
    assert!(f.dir.path().join("one").exists());
    f.no_status_or_delete_calls();
}

#[tokio::test]
async fn lost_upload_response_reconciles_remote_name_and_missing_permission_never_sends() {
    let f = Fixture::new("qc").await;
    f.client.lose_next_upload_response();
    let input = f.checked(&["one"]).await;
    let first = f.send(&input).await.unwrap();
    assert_eq!(first.uploaded, vec!["one"]);
    assert!(first.crm_synced);
    let input = f.checked(&["one"]).await;
    assert!(f.send(&input).await.unwrap().crm_synced);
    assert_eq!(
        f.client
            .calls()
            .iter()
            .filter(|c| **c == "upload_media")
            .count(),
        1
    );
    f.no_status_or_delete_calls();
    let f = Fixture::new("qc").await;
    f.client.add_account(
        "media@example.test",
        "pw",
        sample_user(&[permission::ORDERS_READ]),
    );
    assert!(f.send(&f.input(&["one"])).await.is_err());
    assert!(!f.client.calls().contains(&"upload_media"));
}

#[tokio::test]
async fn old_approval_cleanup_cannot_delete_a_photo_waiting_for_supplement_sync() {
    let f = Fixture::new("qc").await;
    f.client.fail_media_sync_for(ORDER, true);
    let input = f.checked(&["one"]).await;
    f.send(&input).await.unwrap();
    sqlx::query("INSERT INTO artwork_confirmations(media_id,sub_barcode,pw_order_id,model_version) VALUES('one','SB1',?,?)")
        .bind(CODE).bind(crate::artwork::local_features::VERSION).execute(&f.db).await.unwrap();
    sqlx::query("INSERT INTO uploaded_media(media_id,pw_order_id,approved) VALUES('one',?,1)")
        .bind(CODE)
        .execute(&f.db)
        .await
        .unwrap();
    let thumb = |id: &str| f.dir.path().join(format!("{id}.thumb"));
    let dirs = crate::telegram::library::Dirs {
        media: f.dir.path(),
        thumbnail: &thumb,
    };
    let cleaned = crate::upload::cleanup::sweep(&f.db, &dirs).await.unwrap();
    assert_eq!(cleaned.deleted, 0);
    assert!(f.dir.path().join("one").exists());
}

#[tokio::test]
async fn supplements_video_alone_or_with_photos_without_changing_status_and_retry_does_not_duplicate(
) {
    for mixed in [false, true] {
        let f = Fixture::new("qc").await;
        let mut bytes = vec![0u8; 24];
        bytes[4..8].copy_from_slice(b"ftyp");
        std::fs::write(f.dir.path().join("one"), bytes).unwrap();
        sqlx::query(
            "UPDATE telegram_media SET media_type='video',mime_type='video/mp4' WHERE id='one'",
        )
        .execute(&f.db)
        .await
        .unwrap();
        let selected = if mixed {
            vec!["one", "two"]
        } else {
            vec!["one"]
        };
        let input = f.checked(&selected).await;
        let result = f.send(&input).await.unwrap();
        assert_eq!(result.uploaded.len(), selected.len());
        assert!(result.failed.is_empty() && result.crm_synced);
        let remote = f.client.media_by_order(&f.token, ORDER).await.unwrap();
        assert_eq!(remote.len(), 2 + selected.len());
        assert!(remote
            .iter()
            .any(|m| m.mime_type.as_deref() == Some("video/mp4")));
        let retry = f.checked(&selected).await;
        let result = f.send(&retry).await.unwrap();
        assert_eq!(result.uploaded.len(), selected.len());
        assert_eq!(result.already_present.len(), selected.len());
        assert_eq!(
            f.client
                .calls()
                .iter()
                .filter(|c| **c == "upload_media")
                .count(),
            selected.len()
        );
        f.no_status_or_delete_calls();
    }
}
