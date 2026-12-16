use std::net::IpAddr;

use super::fetch::{is_public, picture_url, FetchError};
use super::store::{self, NewOrder};
use super::sync::{order_of, request_sync};
use super::text_match;

fn order(code: &str, urls: &[&str]) -> NewOrder {
    NewOrder {
        sub_barcode: code.into(),
        pw_order_id: None,
        order_name: None,
        product_type: None,
        sku: None,
        refs: urls.iter().map(|u| ("design", u.to_string())).collect(),
    }
}

#[test]
fn share_links_become_picture_links() {
    let url = |raw: &str| picture_url(raw).unwrap().to_string();
    assert_eq!(
        url("https://files.example.com/s/AbC/download"),
        "https://files.example.com/s/AbC/preview"
    );
    assert_eq!(
        url("\"https://files.example.com/index.php/s/AbC\""),
        "https://files.example.com/index.php/s/AbC/preview"
    );
    assert_eq!(
        url("https://drive.google.com/file/d/xyz/view?usp=sharing"),
        "https://drive.google.com/thumbnail?id=xyz&sz=w1000"
    );
    assert_eq!(
        url("https://cdn.example.com/a/b.png"),
        "https://cdn.example.com/a/b.png"
    );
}

#[test]
fn local_and_insecure_addresses_are_refused() {
    for raw in [
        "http://example.com/a.png",
        "file:///etc/passwd",
        "https://u:p@example.com/a",
    ] {
        assert_eq!(picture_url(raw), Err(FetchError::InvalidUrl), "{raw}");
    }
    for raw in [
        "https://127.0.0.1/a",
        "https://10.1.2.3/a",
        "https://169.254.169.254/latest",
        "https://[::1]/a",
        "https://[::ffff:192.168.1.1]/a",
        "https://2130706433/a",
    ] {
        assert_eq!(picture_url(raw), Err(FetchError::BlockedHost), "{raw}");
    }
    let public = |ip: &str| is_public(ip.parse::<IpAddr>().unwrap());
    assert!(public("8.8.8.8") && public("2606:4700::1111"));
    assert!(!public("100.64.0.1") && !public("fd00::1") && !public("fe80::1"));
}

#[test]
fn queue_rows_yield_design_pictures_only() {
    let item = serde_json::from_value(serde_json::json!({
        "subBarcode": "SB-1",
        "mockup": "https://a/m.png",
        "design": [
            { "media": { "url": "https://a/file.cdr", "thumb_url": "https://a/t.png" } },
            { "media": { "url": "https://a/d.png", "thumb_url": "" } },
            { "media": {} },
            "junk"
        ]
    }))
    .unwrap();
    assert_eq!(
        order_of(item).refs,
        vec![
            ("design", "https://a/t.png".to_string()),
            ("design", "https://a/d.png".to_string()),
        ]
    );
    // Rows without these fields still parse.
    let bare = serde_json::from_value(serde_json::json!({ "subBarcode": "SB-2", "design": null }));
    assert!(order_of(bare.unwrap()).refs.is_empty());
}

#[test]
fn reads_the_items_of_an_order_detail() {
    let detail = serde_json::json!({
        "pwOrderId": "4256497989",
        "status": "shipped",
        "children": [
            {"sku": "CLOCK", "productName": "Clock", "mockup": "https://x/mockup.jpg",
             "design": [{"media": {"url": "https://x/a.cdr", "thumb_url": "https://x/a.png"}}]},
            {"design": null}
        ]
    });
    let items = super::sync::items_of_detail("4256497989", &detail);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].sub_barcode, "order:4256497989:1");
    assert_eq!(items[0].order_name.as_deref(), Some("Clock"));
    assert_eq!(items[0].refs, [("design", "https://x/a.png".to_string())]);
    assert!(items[1].refs.is_empty());
}

#[tokio::test]
async fn only_one_sync_is_queued() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("t.sqlite"))
        .await
        .unwrap();
    assert!(request_sync(&db).await.unwrap());
    assert!(!request_sync(&db).await.unwrap());
}

#[tokio::test]
async fn an_order_fetched_by_code_survives_a_queue_sync() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("t.sqlite"))
        .await
        .unwrap();
    let item = || NewOrder {
        pw_order_id: Some("42".into()),
        ..order("order:42:1", &["red"])
    };
    store::pin_order(&db, "42", &[item()]).await.unwrap();
    store::pin_order(&db, "42", &[item()]).await.unwrap();
    store::replace_orders(&db, &[order("A", &["green"])])
        .await
        .unwrap();

    let listed = store::orders(&db).await.unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed[0].pinned);
    assert_eq!(listed[1].sub_barcode, "A");
    assert_eq!(store::counts(&db).await.unwrap().orders, 1);

    store::unpin_order(&db, "42").await.unwrap();
    assert_eq!(store::orders(&db).await.unwrap().len(), 1);
}

#[test]
fn only_the_words_of_the_product_are_kept() {
    // Sheet words and dimensions are not searched for.
    assert!(text_match::words("Left 12\" 10\" 8\" 6 in").is_empty());
    // Sizes, paint codes and the colour names beside them are not part of the product.
    assert!(
        text_match::words("120 cm\n(100 mm) 118\"\n10 in\nTDP141 GY24\ngreen\ngreen").is_empty()
    );
    assert_eq!(
        text_match::words("The Green Family\nsince 2019 in Texas\nGB18"),
        ["The", "Green", "Family", "since", "2019", "Texas"]
    );
    assert!(!text_match::searchable(&text_match::words("Right &Liz")));
}

#[tokio::test]
#[ignore = "needs ffmpeg"]
async fn reads_frames_from_a_video() {
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.mp4");
    let ffmpeg = super::frames::find_tool("ffmpeg").unwrap();
    let made = std::process::Command::new(ffmpeg)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=1280x720:duration=2:rate=10",
        ])
        .args(["-c:v", "mpeg4"])
        .arg(&clip)
        .status()
        .unwrap();
    assert!(made.success());
    let frames = super::frames::video_frames(&clip).await.unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].width(), 960);
}

#[tokio::test]
async fn queue_leaves_qc_error_orders_out_and_reopens_uploaded_ones() {
    use crate::industry::dto::permission;
    use crate::industry::mock::{sample_user, MockIndustryClient};
    use crate::industry::IndustryClient;

    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("t.sqlite"))
        .await
        .unwrap();
    // PW2 was uploaded from here, then rejected by CRM.
    sqlx::query("INSERT INTO uploaded_orders (pw_order_id, finished) VALUES ('PW2', 1)")
        .execute(&db)
        .await
        .unwrap();
    let mock = MockIndustryClient::new();
    mock.add_account(
        "media@example.test",
        "pw",
        sample_user(&[permission::ORDERS_READ]),
    );
    let token = mock.login("media@example.test", "pw").await.unwrap().token;
    let item = |code: &str, pw: &str, status: &str| {
        serde_json::from_value(
            serde_json::json!({ "subBarcode": code, "pwOrderId": pw, "status": status }),
        )
        .unwrap()
    };
    mock.set_pending(vec![
        item("SB1", "PW1", "finish"),
        item("SB2", "PW2", "qc-error"),
    ]);

    super::sync::refresh_queue(&db, &mock, &token)
        .await
        .unwrap();

    let listed: Vec<String> =
        sqlx::query_scalar("SELECT sub_barcode FROM artwork_orders ORDER BY position")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(listed, ["SB1"]);
    let finished: bool =
        sqlx::query_scalar("SELECT finished FROM uploaded_orders WHERE pw_order_id = 'PW2'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(!finished);
}
