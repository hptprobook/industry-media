//! Reqwest implementation of [`IndustryClient`].
//!
//! - TLS: rustls + OS platform verifier; certificate verification is always on (no API here can
//!   disable it). `https_only(true)` outside unit tests.
//! - Connection pooling: one shared `reqwest::Client` per app ([`HttpTransport`]).
//! - Timeouts: connect 10 s, request 30 s (upload: scaled by file size).
//! - Retry: exponential backoff with jitter, **GET only**, on timeout / network / 5xx / 429.
//! - Rate limit: client-side minimum spacing between requests.
//! - Redirects are not followed (a redirect could move the bearer token to another origin).
//! - Logging: method + endpoint label + status + duration. Never headers, bodies, tokens or query.

use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures_util::StreamExt;
use reqwest::{header, Method, RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use url::Url;

use super::client::*;
use super::dto::*;
use super::error::{safe_server_message, IndustryError, IndustryResult};
use super::token::{now_unix, AccessToken};

const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const USER_AGENT: &str = concat!("IndustryMediaDesktop/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            base_delay: Duration::from_millis(300),
            max_delay: Duration::from_secs(5),
        }
    }
}

impl RetryPolicy {
    fn delay(&self, attempt: u32, err: &IndustryError) -> Duration {
        if let IndustryError::RateLimited {
            retry_after: Some(d),
        } = err
        {
            return (*d).min(self.max_delay);
        }
        let exp = self
            .base_delay
            .saturating_mul(2u32.saturating_pow(attempt.saturating_sub(1)));
        // Up to +25% jitter, derived from the clock (no extra RNG dependency).
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let jitter = exp.mul_f64(f64::from(nanos % 250) / 1000.0);
        (exp + jitter).min(self.max_delay)
    }
}

/// Minimum spacing between consecutive requests from this app.
pub struct RateLimiter {
    min_interval: Duration,
    next: Mutex<Instant>,
}

impl RateLimiter {
    pub fn new(max_per_second: u32) -> Self {
        Self {
            min_interval: Duration::from_secs(1) / max_per_second.max(1),
            next: Mutex::new(Instant::now()),
        }
    }

    pub async fn acquire(&self) {
        let wait_until = {
            let mut next = self.next.lock().await;
            let now = Instant::now();
            let slot = (*next).max(now);
            *next = slot + self.min_interval;
            slot
        };
        tokio::time::sleep_until(wait_until.into()).await;
    }
}

/// Shared HTTP resources (connection pool + rate limiter). Create once per app.
pub struct HttpTransport {
    client: reqwest::Client,
    limiter: RateLimiter,
}

impl HttpTransport {
    pub fn new() -> IndustryResult<Self> {
        Self::build(true, Duration::from_secs(30))
    }

    fn build(https_only: bool, timeout: Duration) -> IndustryResult<Self> {
        let client = reqwest::Client::builder()
            .https_only(https_only)
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(10))
            .timeout(timeout)
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(4)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| {
                tracing::error!(error = %e, "cannot build HTTP client");
                IndustryError::Network
            })?;
        Ok(Self {
            client,
            limiter: RateLimiter::new(20),
        })
    }

    /// Plain-HTTP transport for loopback mock servers in unit tests only.
    #[cfg(test)]
    pub(crate) fn for_loopback_tests() -> Self {
        Self::build(false, Duration::from_secs(30)).expect("test transport")
    }

    #[cfg(test)]
    pub(crate) fn for_loopback_tests_with_timeout(timeout: Duration) -> Self {
        Self::build(false, timeout).expect("test transport")
    }
}

pub struct HttpIndustryClient {
    transport: std::sync::Arc<HttpTransport>,
    base: Url,
    retry: RetryPolicy,
}

impl HttpIndustryClient {
    /// `base_url` must already be normalized by `config::normalize_base_url` (HTTPS, no credentials,
    /// no query/fragment, no trailing slash).
    pub fn new(transport: std::sync::Arc<HttpTransport>, base_url: &str) -> IndustryResult<Self> {
        let base = Url::parse(base_url)
            .map_err(|_| IndustryError::InvalidBaseUrl("không parse được URL".into()))?;
        let loopback_http_for_tests = cfg!(test)
            && base.scheme() == "http"
            && matches!(base.host_str(), Some("127.0.0.1") | Some("localhost"));
        if base.scheme() != "https" && !loopback_http_for_tests {
            return Err(IndustryError::InvalidBaseUrl("chỉ chấp nhận HTTPS".into()));
        }
        if !base.username().is_empty() || base.password().is_some() {
            return Err(IndustryError::InvalidBaseUrl(
                "URL không được chứa thông tin đăng nhập".into(),
            ));
        }
        if base.cannot_be_a_base() {
            return Err(IndustryError::InvalidBaseUrl("URL không hợp lệ".into()));
        }
        Ok(Self {
            transport,
            base,
            retry: RetryPolicy::default(),
        })
    }

    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// Joins path segments onto the base URL; each segment is percent-encoded so user values
    /// (barcodes, ids) can never change the path or add a query.
    fn url(&self, segments: &[&str]) -> Url {
        let mut url = self.base.clone();
        if let Ok(mut path) = url.path_segments_mut() {
            path.pop_if_empty();
            path.extend(segments);
        }
        url
    }

    fn request(&self, method: Method, url: Url, token: Option<&AccessToken>) -> RequestBuilder {
        let mut rb = self
            .transport
            .client
            .request(method, url)
            .header(header::ACCEPT, "application/json")
            // Industry chooses the message language from this header (industry-fe sends "vi").
            .header("X-Requested-With", "vi");
        if let Some(t) = token {
            let mut value = header::HeaderValue::from_str(&format!("Bearer {}", t.expose()))
                .unwrap_or_else(|_| header::HeaderValue::from_static("Bearer invalid"));
            value.set_sensitive(true);
            rb = rb.header(header::AUTHORIZATION, value);
        }
        rb
    }

    /// Sends once; maps transport errors and non-2xx statuses to [`IndustryError`].
    async fn send_once(&self, label: &'static str, rb: RequestBuilder) -> IndustryResult<Vec<u8>> {
        self.transport.limiter.acquire().await;
        let started = Instant::now();
        let result = rb.send().await;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        let resp = match result {
            Ok(r) => r,
            Err(e) => {
                let err = IndustryError::from_reqwest(&e);
                tracing::warn!(
                    endpoint = label,
                    elapsed_ms,
                    code = err.code(),
                    "industry request failed"
                );
                return Err(err);
            }
        };
        let status = resp.status();
        tracing::debug!(
            endpoint = label,
            status = status.as_u16(),
            elapsed_ms,
            "industry response"
        );
        let retry_after = parse_retry_after(&resp);
        let body = read_limited(resp).await?;
        if status.is_success() {
            return Ok(body);
        }
        let server_msg = serde_json::from_slice::<ErrorBody>(&body)
            .ok()
            .and_then(|b| b.message_text())
            .map(|m| safe_server_message(&m));
        Err(match status {
            StatusCode::UNAUTHORIZED => IndustryError::Unauthorized,
            StatusCode::FORBIDDEN => IndustryError::Forbidden,
            StatusCode::NOT_FOUND => IndustryError::NotFound,
            StatusCode::TOO_MANY_REQUESTS => IndustryError::RateLimited { retry_after },
            StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY | StatusCode::CONFLICT => {
                IndustryError::Rejected(server_msg.unwrap_or_else(|| "không có mô tả".into()))
            }
            s if s.is_server_error() => IndustryError::Server { status: s.as_u16() },
            s => IndustryError::UnexpectedStatus { status: s.as_u16() },
        })
    }

    /// Idempotent GET with retry/backoff.
    async fn get_json<T: DeserializeOwned>(
        &self,
        label: &'static str,
        url: Url,
        query: &[(&str, String)],
        token: Option<&AccessToken>,
    ) -> IndustryResult<T> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let rb = self.request(Method::GET, url.clone(), token).query(query);
            match self.send_once(label, rb).await {
                Ok(body) => return decode(&body),
                Err(e) if e.is_transient() && attempt < self.retry.max_attempts => {
                    let delay = self.retry.delay(attempt, &e);
                    tracing::info!(
                        endpoint = label,
                        attempt,
                        delay_ms = delay.as_millis() as u64,
                        code = e.code(),
                        "retrying idempotent request"
                    );
                    tokio::time::sleep(delay).await;
                }
                Err(e) => return Err(e),
            }
        }
    }

    async fn get_envelope<T: DeserializeOwned>(
        &self,
        label: &'static str,
        url: Url,
        query: &[(&str, String)],
        token: &AccessToken,
    ) -> IndustryResult<T> {
        let env: Envelope<T> = self.get_json(label, url, query, Some(token)).await?;
        unwrap_envelope(env)
    }
}

fn unwrap_envelope<T>(env: Envelope<T>) -> IndustryResult<T> {
    if !env.success {
        return Err(IndustryError::Rejected(safe_server_message(
            env.message.as_deref().unwrap_or(""),
        )));
    }
    env.data.ok_or(IndustryError::Decode)
}

fn decode<T: DeserializeOwned>(body: &[u8]) -> IndustryResult<T> {
    serde_json::from_slice(body).map_err(|e| {
        // serde error text contains only a position and type info, never the body content.
        tracing::warn!(error = %e, "industry response decode failed");
        IndustryError::Decode
    })
}

fn parse_retry_after(resp: &Response) -> Option<Duration> {
    resp.headers()
        .get(header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}

async fn read_limited(resp: Response) -> IndustryResult<Vec<u8>> {
    if resp
        .content_length()
        .is_some_and(|l| l > MAX_RESPONSE_BYTES as u64)
    {
        return Err(IndustryError::Decode);
    }
    let mut out = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| IndustryError::from_reqwest(&e))?;
        if out.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(IndustryError::Decode);
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// `YYYY-MM-DDTHH:MM:SS.000Z` for a unix timestamp (UTC), as industry-fe sends via `toISOString()`.
pub(crate) fn iso_utc(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

/// Date window for the Media queue. Start = UTC midnight `lookback` days ago; end = end of the
/// next UTC day, so a local "end of today" in any timezone (e.g. UTC+7) is covered.
pub(crate) fn pending_window(now: i64, lookback_days: u32) -> (String, String) {
    let today = now.div_euclid(86_400) * 86_400;
    let start = today - i64::from(lookback_days) * 86_400;
    let end = today + 2 * 86_400 - 1;
    (iso_utc(start), iso_utc(end))
}

#[async_trait]
impl IndustryClient for HttpIndustryClient {
    async fn health(&self) -> IndustryResult<HealthStatus> {
        self.get_json("GET /health", self.url(&["health"]), &[], None)
            .await
    }

    async fn login(&self, email: &str, password: &str) -> IndustryResult<LoginOutcome> {
        validate_email(email)?;
        validate_password(password)?;
        let body = serde_json::json!({ "email": email.trim(), "password": password });
        // Not retried: a login is cheap to repeat by the user and should not hammer the server.
        let rb = self
            .request(Method::POST, self.url(&["auth", "login"]), None)
            .json(&body);
        let bytes = self.send_once("POST /auth/login", rb).await?;
        let data: LoginData = unwrap_envelope(decode(&bytes)?)?;
        if data.access_token.is_empty() {
            return Err(IndustryError::Decode);
        }
        Ok(LoginOutcome {
            user_id: data.user_id,
            token: AccessToken::new(data.access_token),
        })
    }

    async fn current_user(&self, token: &AccessToken) -> IndustryResult<CurrentUser> {
        if token.is_expired_at(now_unix()) {
            return Err(IndustryError::Unauthorized);
        }
        self.get_envelope("GET /auth/me", self.url(&["auth", "me"]), &[], token)
            .await
    }

    async fn list_pending_media(
        &self,
        token: &AccessToken,
        query: &PendingMediaQuery,
    ) -> IndustryResult<PendingMediaPage> {
        validate_pending_query(query)?;
        let (start, end) = pending_window(
            now_unix(),
            query.lookback_days.unwrap_or(DEFAULT_LOOKBACK_DAYS),
        );
        let status = if query.qc_error { "qc-error" } else { "finish" };
        let mut params: Vec<(&str, String)> = vec![
            ("status", status.into()),
            ("orderType", "normal".into()),
            ("sortPriorityFirst", "true".into()),
            ("pageIndex", query.page_index.to_string()),
            ("totalItem", query.total_item.to_string()),
            ("startDate", start),
            ("endDate", end),
        ];
        // On the "QC Lỗi" tab this parameter would widen the query back to the other statuses.
        if !query.qc_error {
            params.push(("includeQcErrorReturnFor", "media".into()));
        }
        if let Some(q) = query.q.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
            params.push(("q", q.to_string()));
        }
        let list_url = self.url(&["orders", "get-list-sub-barcode"]);
        let count_url = self.url(&["orders", "count-list-sub-barcode"]);
        let (items, counts) = tokio::try_join!(
            self.get_envelope::<Vec<PendingMediaItem>>(
                "GET /orders/get-list-sub-barcode",
                list_url,
                &params,
                token
            ),
            self.get_envelope::<Vec<CountRow>>(
                "GET /orders/count-list-sub-barcode",
                count_url,
                &params,
                token
            ),
        )?;
        Ok(PendingMediaPage {
            items,
            total: counts.first().map(|c| c.total_sub).unwrap_or(0),
            page_index: query.page_index,
            total_item: query.total_item,
        })
    }

    async fn get_order_detail(
        &self,
        token: &AccessToken,
        pw_order_id: &str,
    ) -> IndustryResult<serde_json::Value> {
        validate_order_code(pw_order_id, "pwOrderId")?;
        self.get_envelope(
            "GET /orders/detail-order",
            self.url(&["orders", "detail-order"]),
            &[("pwOrderId", pw_order_id.to_string())],
            token,
        )
        .await
    }

    async fn order_sub_items(
        &self,
        token: &AccessToken,
        order_item_id: &str,
        page_index: u32,
    ) -> IndustryResult<SubItemPage> {
        validate_object_id(order_item_id)?;
        self.get_envelope(
            "GET /orders/detail-order-sub-barcode",
            self.url(&["orders", "detail-order-sub-barcode"]),
            &[
                ("orderItemId", order_item_id.to_string()),
                ("pageIndex", page_index.max(1).to_string()),
                ("totalItem", MAX_PAGE_SIZE.to_string()),
            ],
            token,
        )
        .await
    }

    async fn finish_qc_error(&self, token: &AccessToken, order_id: &str) -> IndustryResult<()> {
        validate_object_id(order_id)?;
        let rb = self
            .request(
                Method::PUT,
                self.url(&["orders", order_id, "force-status"]),
                Some(token),
            )
            .json(&serde_json::json!({ "status": "finish", "fromQcError": true }));
        let bytes = self
            .send_once("PUT /orders/:orderId/force-status", rb)
            .await?;
        unwrap_envelope::<serde_json::Value>(decode(&bytes)?).map(drop)
    }

    async fn delete_media(&self, token: &AccessToken, media: &MediaCapture) -> IndustryResult<()> {
        validate_object_id(&media.id)?;
        let rb = self
            .request(Method::DELETE, self.url(&["media", &media.id]), Some(token))
            // Industry unlinks the file in CRM before it answers.
            .timeout(Duration::from_secs(60))
            .json(&serde_json::json!({
                "pwOrderId": media.pw_order_id,
                "fileUrl": media.file_url,
            }));
        let bytes = self.send_once("DELETE /media/:mediaId", rb).await?;
        unwrap_envelope::<serde_json::Value>(decode(&bytes)?).map(drop)
    }

    async fn media_by_barcode(
        &self,
        token: &AccessToken,
        sub_barcode: &str,
    ) -> IndustryResult<Vec<MediaCapture>> {
        validate_code(sub_barcode, "subBarcode")?;
        self.get_envelope(
            "GET /media/by-barcode/:subBarcode",
            self.url(&["media", "by-barcode", sub_barcode]),
            &[],
            token,
        )
        .await
    }

    async fn media_by_order(
        &self,
        token: &AccessToken,
        order_id: &str,
    ) -> IndustryResult<Vec<MediaCapture>> {
        validate_object_id(order_id)?;
        self.get_envelope(
            "GET /media/by-order/:orderId",
            self.url(&["media", "by-order", order_id]),
            &[],
            token,
        )
        .await
    }

    async fn upload_media(
        &self,
        token: &AccessToken,
        upload: &MediaUpload,
        progress: Option<ProgressFn>,
        cancel: &CancellationToken,
    ) -> IndustryResult<UploadBatchResult> {
        validate_code(&upload.sub_barcode, "subBarcode")?;
        if upload.file_name.is_empty()
            || upload.file_name.len() > 200
            || upload
                .file_name
                .chars()
                .any(|c| c.is_control() || matches!(c, '/' | '\\'))
        {
            return Err(IndustryError::InvalidInput("tên file không hợp lệ".into()));
        }
        let file = tokio::fs::File::open(&upload.path)
            .await
            .map_err(|e| IndustryError::Io(e.kind().to_string()))?;
        let total = file
            .metadata()
            .await
            .map_err(|e| IndustryError::Io(e.kind().to_string()))?
            .len();
        if total == 0 || total > MAX_MEDIA_FILE_BYTES {
            return Err(IndustryError::InvalidInput(
                "file rỗng hoặc vượt giới hạn 128MB của Industry".into(),
            ));
        }

        let mut sent = 0u64;
        let stream = tokio_util::io::ReaderStream::new(file).map(move |chunk| {
            if let Ok(bytes) = &chunk {
                sent += bytes.len() as u64;
                if let Some(cb) = &progress {
                    cb(sent, total);
                }
            }
            chunk
        });
        let part =
            reqwest::multipart::Part::stream_with_length(reqwest::Body::wrap_stream(stream), total)
                .file_name(upload.file_name.clone())
                .mime_str(&upload.mime_type)
                .map_err(|_| IndustryError::InvalidInput("mime type không hợp lệ".into()))?;
        let form = reqwest::multipart::Form::new().part("files", part).text(
            "barcodes",
            serde_json::json!([upload.sub_barcode]).to_string(),
        );

        // Upload timeout: 2 min + 1 s per 256 KiB (≈ 2 Mbit/s floor).
        let timeout = Duration::from_secs(120 + total / (256 * 1024));
        let rb = self
            .request(
                Method::PUT,
                self.url(&["media", "upload-batch"]),
                Some(token),
            )
            .timeout(timeout)
            .multipart(form);

        // Single attempt. A failed/cancelled upload must be reconciled with `media_by_barcode`
        // before any retry (Industry has no idempotency key).
        let bytes = tokio::select! {
            r = self.send_once("PUT /media/upload-batch", rb) => r?,
            _ = cancel.cancelled() => return Err(IndustryError::Cancelled),
        };
        unwrap_envelope(decode(&bytes)?)
    }

    async fn sync_media(
        &self,
        token: &AccessToken,
        order_ids: &[String],
    ) -> IndustryResult<SyncMediaResult> {
        if order_ids.is_empty() || order_ids.len() > 100 {
            return Err(IndustryError::InvalidInput(
                "orderIds phải có 1..100 phần tử".into(),
            ));
        }
        for id in order_ids {
            validate_object_id(id)?;
        }
        let request = self
            .request(Method::PUT, self.url(&["media", "sync-crm"]), Some(token))
            .timeout(Duration::from_secs(180))
            .json(&serde_json::json!({"orderIds":order_ids}));
        let bytes = self.send_once("PUT /media/sync-crm", request).await?;
        unwrap_envelope(decode(&bytes)?)
    }

    async fn complete_media(
        &self,
        token: &AccessToken,
        order_ids: &[String],
    ) -> IndustryResult<CompleteMediaResult> {
        if order_ids.is_empty() || order_ids.len() > 100 {
            return Err(IndustryError::InvalidInput(
                "orderIds phải có 1..100 phần tử".into(),
            ));
        }
        for id in order_ids {
            validate_object_id(id)?;
        }
        let rb = self
            .request(Method::PUT, self.url(&["media", "complete"]), Some(token))
            // Industry delivers to CRM and verifies there, with retries, before it answers.
            .timeout(Duration::from_secs(180))
            .json(&serde_json::json!({ "orderIds": order_ids }));
        let bytes = self.send_once("PUT /media/complete", rb).await?;
        unwrap_envelope(decode(&bytes)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_iso_utc() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_utc(1_796_687_999), "2026-12-07T23:59:59.000Z");
        assert_eq!(iso_utc(951_782_400), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn pending_window_covers_lookback_and_next_day() {
        // 2026-12-07T10:00:00Z
        let (s, e) = pending_window(1_796_637_600, 30);
        assert_eq!(s, "2026-11-07T00:00:00.000Z");
        assert_eq!(e, "2026-12-08T23:59:59.000Z");
    }

    #[test]
    fn rejects_non_https_base_url() {
        let t = std::sync::Arc::new(HttpTransport::for_loopback_tests());
        assert!(HttpIndustryClient::new(t.clone(), "http://industry.example.com/api/v1").is_err());
        assert!(HttpIndustryClient::new(t.clone(), "https://u:p@industry.example.com").is_err());
        assert!(HttpIndustryClient::new(t, "https://industry.example.com/api/v1").is_ok());
    }

    #[test]
    fn url_segments_are_encoded() {
        let t = std::sync::Arc::new(HttpTransport::for_loopback_tests());
        let c = HttpIndustryClient::new(t, "https://h.example/api/v1").unwrap();
        assert_eq!(
            c.url(&["media", "by-barcode", "a/b?c"]).as_str(),
            "https://h.example/api/v1/media/by-barcode/a%2Fb%3Fc"
        );
    }

    #[test]
    fn backoff_grows_and_is_capped() {
        let p = RetryPolicy::default();
        let d1 = p.delay(1, &IndustryError::Network);
        let d3 = p.delay(3, &IndustryError::Network);
        assert!(d1 >= Duration::from_millis(300) && d1 < Duration::from_millis(400));
        assert!(d3 >= Duration::from_millis(1200));
        assert!(p.delay(10, &IndustryError::Network) <= p.max_delay);
        let ra = IndustryError::RateLimited {
            retry_after: Some(Duration::from_secs(60)),
        };
        assert_eq!(p.delay(1, &ra), p.max_delay);
    }
}
