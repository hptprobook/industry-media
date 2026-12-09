//! In-memory [`IndustryClient`] for tests and UI development without an Industry server.
//!
//! Behaves like the real endpoints in the contract (validation, envelopes already unwrapped,
//! per-file upload failures, auth errors) but performs no network I/O.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;

use async_trait::async_trait;
use base64::Engine;
use tokio_util::sync::CancellationToken;

use super::client::*;
use super::dto::*;
use super::error::{IndustryError, IndustryResult};
use super::token::{now_unix, AccessToken};

/// Unsigned JWT-shaped token with an `exp` claim (the desktop never verifies signatures).
pub fn unsigned_jwt(user_id: &str, exp: i64) -> String {
    let enc = |v: serde_json::Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
    };
    format!(
        "{}.{}.mock",
        enc(serde_json::json!({"alg":"none","typ":"JWT"})),
        enc(serde_json::json!({"userId":user_id,"type":"ACCESS_TOKEN","exp":exp}))
    )
}

#[derive(Default)]
struct MockState {
    accounts: HashMap<String, (String, CurrentUser)>,
    issued: HashMap<String, String>,
    pending: Vec<PendingMediaItem>,
    media: HashMap<String, Vec<MediaCapture>>,
    details: HashMap<String, serde_json::Value>,
    sub_items: HashMap<String, Vec<SubItem>>,
    reject_barcodes: HashSet<String>,
    failing_deletes: HashSet<String>,
    failing_media_sync: HashSet<String>,
    lose_upload_response: bool,
    completed: Vec<String>,
    injected: VecDeque<IndustryError>,
    calls: Vec<&'static str>,
    token_ttl_secs: i64,
}

pub struct MockIndustryClient {
    state: Mutex<MockState>,
}

impl Default for MockIndustryClient {
    fn default() -> Self {
        Self::new()
    }
}

impl MockIndustryClient {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(MockState {
                token_ttl_secs: 3600,
                ..MockState::default()
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MockState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn add_account(&self, email: &str, password: &str, user: CurrentUser) {
        self.lock()
            .accounts
            .insert(email.to_ascii_lowercase(), (password.to_string(), user));
    }

    pub fn lose_next_upload_response(&self) {
        self.lock().lose_upload_response = true;
    }

    pub fn fail_media_sync_for(&self, order_id: &str, fail: bool) {
        if fail {
            self.lock().failing_media_sync.insert(order_id.into());
        } else {
            self.lock().failing_media_sync.remove(order_id);
        }
    }

    pub fn set_token_ttl(&self, secs: i64) {
        self.lock().token_ttl_secs = secs;
    }

    pub fn set_pending(&self, items: Vec<PendingMediaItem>) {
        self.lock().pending = items;
    }

    /// What `detail-order` answers for this order, in the real server's shape.
    pub fn set_order_detail(&self, pw_order_id: &str, detail: serde_json::Value) {
        self.lock().details.insert(pw_order_id.to_string(), detail);
    }

    pub fn set_sub_items(&self, order_item_id: &str, items: Vec<SubItem>) {
        self.lock()
            .sub_items
            .insert(order_item_id.to_string(), items);
    }

    pub fn set_media(&self, sub_barcode: &str, media: Vec<MediaCapture>) {
        self.lock().media.insert(sub_barcode.to_string(), media);
    }

    /// Uploads for this sub barcode come back in `failed` (HTTP 200), like Industry does for
    /// unknown barcodes.
    pub fn reject_uploads_for(&self, sub_barcode: &str) {
        self.lock().reject_barcodes.insert(sub_barcode.to_string());
    }

    /// The first delete of this media fails.
    pub fn fail_delete_of(&self, media_id: &str) {
        self.lock().failing_deletes.insert(media_id.to_string());
    }

    /// The next call (any method) fails with this error.
    pub fn fail_next(&self, err: IndustryError) {
        self.lock().injected.push_back(err);
    }

    /// Invalidate every issued token (server-side revocation / user deactivated).
    pub fn revoke_all_tokens(&self) {
        self.lock().issued.clear();
    }

    pub fn calls(&self) -> Vec<&'static str> {
        self.lock().calls.clone()
    }

    pub fn completed_order_ids(&self) -> Vec<String> {
        self.lock().completed.clone()
    }

    fn enter(&self, name: &'static str) -> IndustryResult<std::sync::MutexGuard<'_, MockState>> {
        let mut s = self.lock();
        s.calls.push(name);
        match s.injected.pop_front() {
            Some(e) => Err(e),
            None => Ok(s),
        }
    }

    fn user_for(s: &MockState, token: &AccessToken) -> IndustryResult<CurrentUser> {
        if token.is_expired_at(now_unix()) {
            return Err(IndustryError::Unauthorized);
        }
        let email = s
            .issued
            .get(token.expose())
            .ok_or(IndustryError::Unauthorized)?;
        s.accounts
            .get(email)
            .map(|(_, u)| u.clone())
            .ok_or(IndustryError::Unauthorized)
    }

    fn require(s: &MockState, token: &AccessToken, codes: &[&str]) -> IndustryResult<()> {
        if Self::user_for(s, token)?.has_any_permission(codes) {
            Ok(())
        } else {
            Err(IndustryError::Forbidden)
        }
    }
}

#[async_trait]
impl IndustryClient for MockIndustryClient {
    async fn health(&self) -> IndustryResult<HealthStatus> {
        drop(self.enter("health")?);
        Ok(HealthStatus {
            status: "ok".into(),
            db: Some("ok".into()),
        })
    }

    async fn login(&self, email: &str, password: &str) -> IndustryResult<LoginOutcome> {
        validate_email(email)?;
        validate_password(password)?;
        let mut s = self.enter("login")?;
        let key = email.trim().to_ascii_lowercase();
        let user_id = match s.accounts.get(&key) {
            Some((pw, user)) if pw == password => user.id.clone(),
            _ => {
                return Err(IndustryError::Rejected(
                    "Email hoặc mật khẩu không đúng".into(),
                ))
            }
        };
        let token = unsigned_jwt(&user_id, now_unix() + s.token_ttl_secs);
        s.issued.insert(token.clone(), key);
        Ok(LoginOutcome {
            user_id,
            token: AccessToken::new(token),
        })
    }

    async fn current_user(&self, token: &AccessToken) -> IndustryResult<CurrentUser> {
        let s = self.enter("current_user")?;
        Self::user_for(&s, token)
    }

    async fn list_pending_media(
        &self,
        token: &AccessToken,
        query: &PendingMediaQuery,
    ) -> IndustryResult<PendingMediaPage> {
        validate_pending_query(query)?;
        let s = self.enter("list_pending_media")?;
        Self::require(&s, token, &[permission::ORDERS_READ])?;
        let needle = query
            .q
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_ascii_lowercase();
        let filtered: Vec<_> = s
            .pending
            .iter()
            .filter(|i| (i.status.as_deref() == Some("qc-error")) == query.qc_error)
            .filter(|i| {
                needle.is_empty()
                    || i.sub_barcode.to_ascii_lowercase().contains(&needle)
                    || i.pw_order_id
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&needle)
                    || i.sku
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&needle)
            })
            .cloned()
            .collect();
        let skip = ((query.page_index - 1) * query.total_item) as usize;
        Ok(PendingMediaPage {
            total: filtered.len() as u64,
            items: filtered
                .into_iter()
                .skip(skip)
                .take(query.total_item as usize)
                .collect(),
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
        let s = self.enter("get_order_detail")?;
        Self::require(&s, token, &[permission::ORDERS_READ])?;
        if let Some(detail) = s.details.get(pw_order_id) {
            return Ok(detail.clone());
        }
        let items: Vec<_> = s
            .pending
            .iter()
            .filter(|i| i.pw_order_id.as_deref() == Some(pw_order_id))
            .collect();
        if items.is_empty() {
            return Err(IndustryError::NotFound);
        }
        Ok(serde_json::json!({ "pwOrderId": pw_order_id, "items": items }))
    }

    async fn order_sub_items(
        &self,
        token: &AccessToken,
        order_item_id: &str,
        page_index: u32,
    ) -> IndustryResult<SubItemPage> {
        validate_object_id(order_item_id)?;
        let s = self.enter("order_sub_items")?;
        Self::require(&s, token, &[permission::ORDERS_READ])?;
        let all = s.sub_items.get(order_item_id).cloned().unwrap_or_default();
        let size = MAX_PAGE_SIZE as usize;
        Ok(SubItemPage {
            total: all.len() as u64,
            data: all
                .into_iter()
                .skip(page_index.max(1) as usize * size - size)
                .take(size)
                .collect(),
        })
    }

    async fn finish_qc_error(&self, token: &AccessToken, order_id: &str) -> IndustryResult<()> {
        validate_object_id(order_id)?;
        let mut s = self.enter("finish_qc_error")?;
        Self::require(&s, token, &[permission::ORDERS_EDIT])?;
        for item in s.sub_items.values_mut().flatten() {
            if item.status.as_deref() == Some("qc-error") {
                item.status = Some("finish".into());
            }
        }
        Ok(())
    }

    async fn delete_media(&self, token: &AccessToken, media: &MediaCapture) -> IndustryResult<()> {
        validate_object_id(&media.id)?;
        let mut s = self.enter("delete_media")?;
        Self::require(
            &s,
            token,
            &[permission::ORDERS_EDIT, permission::PACKAGE_EDIT],
        )?;
        if s.failing_deletes.remove(&media.id) {
            return Err(IndustryError::Network);
        }
        for list in s.media.values_mut() {
            list.retain(|m| m.id != media.id);
        }
        Ok(())
    }

    async fn media_by_barcode(
        &self,
        token: &AccessToken,
        sub_barcode: &str,
    ) -> IndustryResult<Vec<MediaCapture>> {
        validate_code(sub_barcode, "subBarcode")?;
        let s = self.enter("media_by_barcode")?;
        Self::require(&s, token, &[permission::ORDERS_READ])?;
        Ok(s.media.get(sub_barcode).cloned().unwrap_or_default())
    }

    async fn media_by_order(
        &self,
        token: &AccessToken,
        order_id: &str,
    ) -> IndustryResult<Vec<MediaCapture>> {
        validate_object_id(order_id)?;
        let s = self.enter("media_by_order")?;
        Self::require(&s, token, &[permission::ORDERS_READ])?;
        Ok(s.media
            .values()
            .flatten()
            .filter(|m| m.order_id.as_deref() == Some(order_id))
            .cloned()
            .collect())
    }

    async fn upload_media(
        &self,
        token: &AccessToken,
        upload: &MediaUpload,
        progress: Option<ProgressFn>,
        cancel: &CancellationToken,
    ) -> IndustryResult<UploadBatchResult> {
        validate_code(&upload.sub_barcode, "subBarcode")?;
        if cancel.is_cancelled() {
            return Err(IndustryError::Cancelled);
        }
        let size = tokio::fs::metadata(&upload.path)
            .await
            .map_err(|e| IndustryError::Io(e.kind().to_string()))?
            .len();
        if size == 0 || size > MAX_MEDIA_FILE_BYTES {
            return Err(IndustryError::InvalidInput(
                "file rỗng hoặc vượt giới hạn 128MB của Industry".into(),
            ));
        }
        let mut s = self.enter("upload_media")?;
        Self::require(
            &s,
            token,
            &[permission::ORDERS_EDIT, permission::PACKAGE_EDIT],
        )?;
        if let Some(cb) = progress {
            cb(size, size);
        }
        if s.reject_barcodes.contains(&upload.sub_barcode) {
            return Ok(UploadBatchResult {
                uploaded: vec![],
                failed: vec![UploadFailure {
                    sub_barcode: Some(upload.sub_barcode.clone()),
                    reason: Some("Không tìm thấy sub barcode".into()),
                }],
            });
        }
        let order_id = s
            .pending
            .iter()
            .find(|i| i.sub_barcode == upload.sub_barcode)
            .and_then(|i| i.order_id.as_ref().and_then(|o| o.id.clone()))
            .or_else(|| {
                s.details
                    .values()
                    .find(|detail| {
                        detail["children"].as_array().is_some_and(|children| {
                            children
                                .iter()
                                .filter_map(|c| c["itemId"].as_str())
                                .any(|id| {
                                    s.sub_items.get(id).is_some_and(|items| {
                                        items.iter().any(|i| i.sub_barcode == upload.sub_barcode)
                                    })
                                })
                        })
                    })
                    .and_then(|detail| detail["orderId"].as_str().map(str::to_owned))
            });
        let capture = MediaCapture {
            id: format!("{:024x}", s.calls.len()),
            sub_barcode: upload.sub_barcode.clone(),
            pw_order_id: None,
            order_id,
            file_url: Some(format!("mock://media/{}", upload.file_name)),
            file_name: Some(upload.file_name.clone()),
            mime_type: Some(upload.mime_type.clone()),
            size: Some(size),
            uploaded_by: None,
            created_at: None,
        };
        s.media
            .entry(upload.sub_barcode.clone())
            .or_default()
            .push(capture.clone());
        if std::mem::take(&mut s.lose_upload_response) {
            return Err(IndustryError::Network);
        }
        Ok(UploadBatchResult {
            uploaded: vec![capture],
            failed: vec![],
        })
    }

    async fn sync_media(
        &self,
        token: &AccessToken,
        order_ids: &[String],
    ) -> IndustryResult<SyncMediaResult> {
        if order_ids.is_empty() || order_ids.len() > 100 {
            return Err(IndustryError::InvalidInput("orderIds không hợp lệ".into()));
        }
        for id in order_ids {
            validate_object_id(id)?;
        }
        let s = self.enter("sync_media")?;
        Self::require(
            &s,
            token,
            &[permission::ORDERS_EDIT, permission::PACKAGE_EDIT],
        )?;
        let mut result = SyncMediaResult::default();
        for id in order_ids {
            if s.failing_media_sync.contains(id) {
                result.failed_order_ids.push(id.clone());
            } else {
                result.synced_order_ids.push(id.clone());
            }
        }
        Ok(result)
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
        let mut s = self.enter("complete_media")?;
        Self::require(
            &s,
            token,
            &[permission::ORDERS_EDIT, permission::PACKAGE_EDIT],
        )?;
        let mut result = CompleteMediaResult::default();
        for id in order_ids {
            if s.completed.contains(id) {
                result.skipped_order_ids.push(id.clone());
            } else {
                s.completed.push(id.clone());
                result.completed_order_ids.push(id.clone());
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
pub(crate) fn sample_user(perms: &[&str]) -> CurrentUser {
    CurrentUser {
        id: "65f0a1b2c3d4e5f6a7b8c9d0".into(),
        email: Some("media@example.test".into()),
        full_name: Some("Media Operator".into()),
        role: Some(NamedRef {
            name: Some("Media".into()),
            code: Some("MEDIA".into()),
        }),
        factory: None,
        permission: perms.iter().map(|p| p.to_string()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(sb: &str, order: &str) -> PendingMediaItem {
        serde_json::from_value(serde_json::json!({
            "subBarcode": sb, "pwOrderId": "PW1", "sku": "SKU-1", "orderId": { "_id": order }
        }))
        .unwrap()
    }

    async fn logged_in(perms: &[&str]) -> (MockIndustryClient, AccessToken) {
        let m = MockIndustryClient::new();
        m.add_account("media@example.test", "pw", sample_user(perms));
        let t = m.login("media@example.test", "pw").await.unwrap().token;
        (m, t)
    }

    #[tokio::test]
    async fn login_and_permissions() {
        let m = MockIndustryClient::new();
        m.add_account("media@example.test", "pw", sample_user(&[]));
        assert!(matches!(
            m.login("media@example.test", "bad").await,
            Err(IndustryError::Rejected(_))
        ));
        let t = m.login("media@example.test", "pw").await.unwrap().token;
        assert!(t.expires_at().is_some());
        let q = PendingMediaQuery {
            page_index: 1,
            total_item: 10,
            q: None,
            lookback_days: None,
            qc_error: false,
        };
        assert!(matches!(
            m.list_pending_media(&t, &q).await,
            Err(IndustryError::Forbidden)
        ));
        m.revoke_all_tokens();
        assert!(matches!(
            m.current_user(&t).await,
            Err(IndustryError::Unauthorized)
        ));
    }

    #[tokio::test]
    async fn pending_paging_upload_and_complete() {
        let (m, t) = logged_in(&[permission::ORDERS_READ, permission::ORDERS_EDIT]).await;
        let oid = "65f0a1b2c3d4e5f6a7b8c9d1";
        m.set_pending(vec![item("SB1", oid), item("SB2", oid), item("SB3", oid)]);
        let q = PendingMediaQuery {
            page_index: 2,
            total_item: 2,
            q: None,
            lookback_days: None,
            qc_error: false,
        };
        let page = m.list_pending_media(&t, &q).await.unwrap();
        assert_eq!(page.total, 3);
        assert_eq!(page.items.len(), 1);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        std::fs::write(&path, b"video").unwrap();
        let up = MediaUpload {
            sub_barcode: "SB1".into(),
            path,
            file_name: "a.mp4".into(),
            mime_type: "video/mp4".into(),
        };
        let seen = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let seen2 = seen.clone();
        let progress: ProgressFn = std::sync::Arc::new(move |sent, _| {
            seen2.store(sent, std::sync::atomic::Ordering::SeqCst)
        });
        let r = m
            .upload_media(&t, &up, Some(progress), &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(r.uploaded.len(), 1);
        assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 5);
        assert_eq!(m.media_by_barcode(&t, "SB1").await.unwrap().len(), 1);

        m.reject_uploads_for("SB2");
        let r = m
            .upload_media(
                &t,
                &MediaUpload {
                    sub_barcode: "SB2".into(),
                    ..up.clone()
                },
                None,
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        assert!(r.uploaded.is_empty() && r.failed.len() == 1);

        let cancel = CancellationToken::new();
        cancel.cancel();
        assert!(matches!(
            m.upload_media(&t, &up, None, &cancel).await,
            Err(IndustryError::Cancelled)
        ));

        let c = m.complete_media(&t, &[oid.into()]).await.unwrap();
        assert_eq!(c.completed_order_ids, vec![oid.to_string()]);
        let c = m.complete_media(&t, &[oid.into()]).await.unwrap();
        assert_eq!(c.skipped_order_ids, vec![oid.to_string()]);
    }

    #[tokio::test]
    async fn injected_failure_applies_once() {
        let m = MockIndustryClient::new();
        m.fail_next(IndustryError::Network);
        assert!(matches!(m.health().await, Err(IndustryError::Network)));
        assert!(m.health().await.is_ok());
        assert_eq!(m.calls(), vec!["health", "health"]);
    }
}
