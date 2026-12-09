//! `HttpIndustryClient` against a local wiremock server (plain HTTP on 127.0.0.1, test-only).
//! Verifies request shape (path, query, headers, multipart) and response/error mapping.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;
use wiremock::matchers::{body_json, header, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use super::client::{IndustryClient, MediaUpload, ProgressFn};
use super::dto::PendingMediaQuery;
use super::error::IndustryError;
use super::http::{HttpIndustryClient, HttpTransport, RetryPolicy};
use super::mock::unsigned_jwt;
use super::token::{now_unix, AccessToken};

async fn client(server: &MockServer) -> HttpIndustryClient {
    let t = Arc::new(HttpTransport::for_loopback_tests());
    HttpIndustryClient::new(t, &format!("{}/api/v1", server.uri()))
        .unwrap()
        .with_retry(RetryPolicy {
            max_attempts: 3,
            base_delay: Duration::from_millis(5),
            max_delay: Duration::from_millis(20),
        })
}

fn token() -> AccessToken {
    AccessToken::new(unsigned_jwt("u1", now_unix() + 3600))
}

fn bearer() -> String {
    format!("Bearer {}", token().expose())
}

#[tokio::test]
async fn health_ok() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/health"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"status":"ok","db":"ok","uptimeSec":1,"rssMB":2}),
            ),
        )
        .expect(1)
        .mount(&server)
        .await;
    let h = client(&server).await.health().await.unwrap();
    assert_eq!(h.status, "ok");
    assert_eq!(h.db.as_deref(), Some("ok"));
}

#[tokio::test]
async fn login_success_and_bad_credentials() {
    let server = MockServer::start().await;
    let jwt = unsigned_jwt("u1", now_unix() + 3600);
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/login"))
        .and(body_json(
            serde_json::json!({"email":"a@b.io","password":"pw"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            serde_json::json!({"success":true,"data":{"userId":"u1","accessToken":jwt}}),
        ))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/login"))
        .respond_with(ResponseTemplate::new(400).set_body_json(
            serde_json::json!({"statusCode":400,"success":false,"message":"Sai mật khẩu"}),
        ))
        .mount(&server)
        .await;
    let c = client(&server).await;
    let ok = c.login("a@b.io", "pw").await.unwrap();
    assert_eq!(ok.user_id, "u1");
    assert_eq!(ok.token.expose(), jwt);
    match c.login("a@b.io", "wrong").await {
        Err(IndustryError::Rejected(m)) => assert_eq!(m, "Sai mật khẩu"),
        other => panic!("unexpected {other:?}"),
    }
    // Login is never retried.
    let logins = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.url.path() == "/api/v1/auth/login")
        .count();
    assert_eq!(logins, 2);
}

#[tokio::test]
async fn sends_bearer_and_maps_auth_errors() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/auth/me"))
        .and(header("authorization", bearer().as_str()))
        .and(header("x-requested-with", "vi"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "success": true,
            "data": {"_id":"u1","email":"a@b.io","fullName":"A","role":{"name":"Admin","code":"ADMIN"},"permission":[]}
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/media/by-barcode/SB403"))
        .respond_with(ResponseTemplate::new(403).set_body_json(
            serde_json::json!({"statusCode":403,"success":false,"message":"Forbidden"}),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/media/by-barcode/SB401"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let c = client(&server).await;
    let me = c.current_user(&token()).await.unwrap();
    assert_eq!(me.id, "u1");
    assert!(me.has_any_permission(&["PWM-ORDERS-READ"]));
    assert!(matches!(
        c.media_by_barcode(&token(), "SB403").await,
        Err(IndustryError::Forbidden)
    ));
    assert!(matches!(
        c.media_by_barcode(&token(), "SB401").await,
        Err(IndustryError::Unauthorized)
    ));
    // Expired token is rejected locally, without a request.
    let expired = AccessToken::new(unsigned_jwt("u1", now_unix() - 5));
    assert!(matches!(
        c.current_user(&expired).await,
        Err(IndustryError::Unauthorized)
    ));
}

#[tokio::test]
async fn pending_media_query_shape() {
    let server = MockServer::start().await;
    for p in [
        "/api/v1/orders/get-list-sub-barcode",
        "/api/v1/orders/count-list-sub-barcode",
    ] {
        let body = if p.ends_with("get-list-sub-barcode") {
            serde_json::json!({"success":true,"data":[{
                "subBarcode":"SB1","pwOrderId":"PW1","status":"finish","sku":"S","quantity":1,
                "orderId":{"_id":"65f0a1b2c3d4e5f6a7b8c9d0","priority":true}
            }]})
        } else {
            serde_json::json!({"success":true,"data":[{"totalSub":42}]})
        };
        Mock::given(method("GET"))
            .and(path(p))
            .and(query_param("status", "finish"))
            .and(query_param("includeQcErrorReturnFor", "media"))
            .and(query_param("orderType", "normal"))
            .and(query_param("sortPriorityFirst", "true"))
            .and(query_param("pageIndex", "2"))
            .and(query_param("totalItem", "50"))
            .and(query_param("q", "SB1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(1)
            .mount(&server)
            .await;
    }
    let q = PendingMediaQuery {
        page_index: 2,
        total_item: 50,
        q: Some(" SB1 ".into()),
        lookback_days: None,
        qc_error: false,
    };
    let page = client(&server)
        .await
        .list_pending_media(&token(), &q)
        .await
        .unwrap();
    assert_eq!(page.total, 42);
    assert_eq!(page.items[0].sub_barcode, "SB1");
    assert_eq!(
        page.items[0]
            .order_id
            .as_ref()
            .and_then(|o| o.id.as_deref()),
        Some("65f0a1b2c3d4e5f6a7b8c9d0")
    );
    let reqs = server.received_requests().await.unwrap();
    let qs: Vec<(String, String)> = reqs[0].url.query_pairs().into_owned().collect();
    let start = qs.iter().find(|(k, _)| k == "startDate").unwrap();
    assert!(start.1.ends_with("T00:00:00.000Z"));
}

#[tokio::test]
async fn retries_get_on_5xx_then_succeeds() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/health"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/health"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status":"ok"})))
        .mount(&server)
        .await;
    assert!(client(&server).await.health().await.is_ok());
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn gives_up_after_max_attempts_and_maps_429() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/health"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "1"))
        .mount(&server)
        .await;
    let err = client(&server).await.health().await.unwrap_err();
    assert!(matches!(
        err,
        IndustryError::RateLimited {
            retry_after: Some(_)
        }
    ));
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn success_false_with_200_is_rejected() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/media/by-barcode/SB1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"success":false,"message":"Không tìm thấy"})),
        )
        .mount(&server)
        .await;
    let err = client(&server)
        .await
        .media_by_barcode(&token(), "SB1")
        .await
        .unwrap_err();
    assert!(matches!(err, IndustryError::Rejected(ref m) if m == "Không tìm thấy"));
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/auth/me"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("location", "https://evil.example/steal"),
        )
        .mount(&server)
        .await;
    let err = client(&server)
        .await
        .current_user(&token())
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        IndustryError::UnexpectedStatus { status: 302 }
    ));
}

#[tokio::test]
async fn malformed_body_is_decode_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/health"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>proxy</html>"))
        .mount(&server)
        .await;
    assert!(matches!(
        client(&server).await.health().await,
        Err(IndustryError::Decode)
    ));
}

#[tokio::test]
async fn timeout_is_mapped_and_retried() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/health"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(3)))
        .mount(&server)
        .await;
    let t = Arc::new(HttpTransport::for_loopback_tests_with_timeout(
        Duration::from_millis(150),
    ));
    let c = HttpIndustryClient::new(t, &format!("{}/api/v1", server.uri()))
        .unwrap()
        .with_retry(RetryPolicy {
            max_attempts: 2,
            base_delay: Duration::from_millis(5),
            max_delay: Duration::from_millis(10),
        });
    assert!(matches!(c.health().await, Err(IndustryError::Timeout)));
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn connection_refused_is_network_error() {
    let t = Arc::new(HttpTransport::for_loopback_tests());
    // Port 9 (discard) on loopback is almost never listening.
    let c = HttpIndustryClient::new(t, "http://127.0.0.1:9/api/v1")
        .unwrap()
        .with_retry(RetryPolicy {
            max_attempts: 1,
            ..RetryPolicy::default()
        });
    assert!(matches!(c.health().await, Err(IndustryError::Network)));
}

#[tokio::test]
async fn upload_streams_multipart_with_progress_and_is_not_retried() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/media/upload-batch"))
        .and(header("authorization", bearer().as_str()))
        .respond_with(|req: &Request| {
            let ct = req.headers.get("content-type").unwrap().to_str().unwrap().to_string();
            let body = String::from_utf8_lossy(&req.body).to_string();
            assert!(ct.starts_with("multipart/form-data"));
            assert!(body.contains("name=\"files\"; filename=\"clip.mp4\""));
            assert!(body.contains("name=\"barcodes\""));
            assert!(body.contains("[\"SB1\"]"));
            assert!(body.contains("VIDEO-BYTES"));
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "success": true,
                "data": {"uploaded":[{"_id":"m1","subBarcode":"SB1","fileUrl":"https://cdn/x.mp4","size":11}],"failed":[]}
            }))
        })
        .expect(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("clip.mp4");
    std::fs::write(&file, b"VIDEO-BYTES").unwrap();
    let upload = MediaUpload {
        sub_barcode: "SB1".into(),
        path: file,
        file_name: "clip.mp4".into(),
        mime_type: "video/mp4".into(),
    };
    let sent = Arc::new(AtomicU64::new(0));
    let s2 = sent.clone();
    let progress: ProgressFn = Arc::new(move |n, total| {
        assert_eq!(total, 11);
        s2.store(n, Ordering::SeqCst);
    });
    let r = client(&server)
        .await
        .upload_media(&token(), &upload, Some(progress), &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(r.uploaded[0].id, "m1");
    assert_eq!(sent.load(Ordering::SeqCst), 11);
}

#[tokio::test]
async fn upload_5xx_is_not_retried_and_per_file_failure_is_returned() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/media/upload-batch"))
        .respond_with(ResponseTemplate::new(502))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/media/upload-batch"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "success": true, "data": {"uploaded":[],"failed":[{"subBarcode":"SB1","reason":"not found"}]}
        })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.jpg");
    std::fs::write(&file, b"x").unwrap();
    let upload = MediaUpload {
        sub_barcode: "SB1".into(),
        path: file,
        file_name: "a.jpg".into(),
        mime_type: "image/jpeg".into(),
    };
    let c = client(&server).await;
    let err = c
        .upload_media(&token(), &upload, None, &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(err, IndustryError::Server { status: 502 }));
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        1,
        "upload must not auto-retry"
    );
    let r = c
        .upload_media(&token(), &upload, None, &CancellationToken::new())
        .await
        .unwrap();
    assert!(r.uploaded.is_empty());
    assert_eq!(r.failed[0].reason.as_deref(), Some("not found"));
}

#[tokio::test]
async fn upload_can_be_cancelled() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/media/upload-batch"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(10)))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.jpg");
    std::fs::write(&file, b"x").unwrap();
    let upload = MediaUpload {
        sub_barcode: "SB1".into(),
        path: file,
        file_name: "a.jpg".into(),
        mime_type: "image/jpeg".into(),
    };
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        c2.cancel();
    });
    let started = std::time::Instant::now();
    let err = client(&server)
        .await
        .upload_media(&token(), &upload, None, &cancel)
        .await
        .unwrap_err();
    assert!(matches!(err, IndustryError::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn upload_rejects_bad_input_before_network() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty.jpg");
    std::fs::write(&empty, b"").unwrap();
    let c = client(&server).await;
    let base = MediaUpload {
        sub_barcode: "SB1".into(),
        path: empty,
        file_name: "empty.jpg".into(),
        mime_type: "image/jpeg".into(),
    };
    let cancel = CancellationToken::new();
    assert!(matches!(
        c.upload_media(&token(), &base, None, &cancel).await,
        Err(IndustryError::InvalidInput(_))
    ));
    let bad_name = MediaUpload {
        file_name: "../x.jpg".into(),
        ..base.clone()
    };
    assert!(matches!(
        c.upload_media(&token(), &bad_name, None, &cancel).await,
        Err(IndustryError::InvalidInput(_))
    ));
    let bad_code = MediaUpload {
        sub_barcode: "a/b".into(),
        ..base
    };
    assert!(matches!(
        c.upload_media(&token(), &bad_code, None, &cancel).await,
        Err(IndustryError::InvalidInput(_))
    ));
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn complete_media_body_and_no_retry() {
    let server = MockServer::start().await;
    let id = "65f0a1b2c3d4e5f6a7b8c9d0";
    Mock::given(method("PUT"))
        .and(path("/api/v1/media/complete"))
        .and(body_json(serde_json::json!({"orderIds":[id]})))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let c = client(&server).await;
    assert!(matches!(
        c.complete_media(&token(), &[id.to_string()]).await,
        Err(IndustryError::Server { status: 500 })
    ));
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    assert!(c.complete_media(&token(), &["bad".into()]).await.is_err());
}

#[tokio::test]
async fn qc_error_queue_finish_and_delete_shapes() {
    let server = MockServer::start().await;
    let empty = serde_json::json!({ "success": true, "data": [] });
    for p in [
        "/api/v1/orders/get-list-sub-barcode",
        "/api/v1/orders/count-list-sub-barcode",
    ] {
        Mock::given(method("GET"))
            .and(path(p))
            .and(query_param("status", "qc-error"))
            .and(query_param_is_missing("includeQcErrorReturnFor"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&empty))
            .expect(1)
            .mount(&server)
            .await;
    }
    let order = "65f0a1b2c3d4e5f6a7b8c9aa";
    let media = "65f0a1b2c3d4e5f6a7b8c9b1";
    let done = serde_json::json!({ "success": true, "data": {} });
    Mock::given(method("PUT"))
        .and(path(format!("/api/v1/orders/{order}/force-status")))
        .and(body_json(
            serde_json::json!({ "status": "finish", "fromQcError": true }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(&done))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("/api/v1/media/{media}")))
        .and(body_json(
            serde_json::json!({ "pwOrderId": "PW1", "fileUrl": "https://files/a.jpg" }),
        ))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;

    let client = client(&server).await;
    let query = PendingMediaQuery {
        page_index: 1,
        total_item: 10,
        q: None,
        lookback_days: None,
        qc_error: true,
    };
    client.list_pending_media(&token(), &query).await.unwrap();
    client.finish_qc_error(&token(), order).await.unwrap();
    let capture = serde_json::from_value(serde_json::json!({
        "_id": media, "subBarcode": "SB1", "pwOrderId": "PW1", "fileUrl": "https://files/a.jpg"
    }))
    .unwrap();
    // A failed delete is not retried.
    assert!(client.delete_media(&token(), &capture).await.is_err());
}

#[tokio::test]
async fn sync_media_uses_preserving_endpoint_and_does_not_retry_put() {
    let s = MockServer::start().await;
    let id = "65f0a1b2c3d4e5f6a7b8c9d0";
    Mock::given(method("PUT"))
        .and(path("/api/v1/media/sync-crm"))
        .and(body_json(serde_json::json!({"orderIds":[id]})))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&s)
        .await;
    let c = client(&s).await;
    assert!(c.sync_media(&token(), &[id.into()]).await.is_err());
    assert!(c.sync_media(&token(), &["bad".into()]).await.is_err());
}
