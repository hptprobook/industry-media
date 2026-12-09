//! `IndustryClient` — the only way the desktop talks to Industry.
//!
//! Every method maps to a real endpoint in `docs/INDUSTRY_API_CONTRACT.md` section A.
//! Interfaces from the spec that Industry does not provide yet (refresh token, server logout,
//! validate upload, artwork download, idempotent upload, checksum verify) are intentionally absent;
//! see contract section B.

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use super::dto::{
    CompleteMediaResult, CurrentUser, HealthStatus, MediaCapture, PendingMediaPage,
    PendingMediaQuery, SubItemPage, SyncMediaResult, UploadBatchResult,
};
use super::error::{IndustryError, IndustryResult};
use super::token::AccessToken;

/// Industry `MediaController` `FilesInterceptor` limit.
pub const MAX_MEDIA_FILE_BYTES: u64 = 128 * 1024 * 1024;
/// Industry `GetOrderDto.totalItem` maximum.
pub const MAX_PAGE_SIZE: u32 = 100;
/// industry-fe `TableStageOrders` `DEFAULT_LOOKBACK_DAYS`.
pub const DEFAULT_LOOKBACK_DAYS: u32 = 30;

#[derive(Debug)]
pub struct LoginOutcome {
    pub user_id: String,
    pub token: AccessToken,
}

/// One file for `PUT /media/upload-batch` (one file per request so progress and failures are per file).
#[derive(Debug, Clone)]
pub struct MediaUpload {
    pub sub_barcode: String,
    pub path: PathBuf,
    pub file_name: String,
    pub mime_type: String,
}

/// Called with `(bytes_sent, total_bytes)` while the request body streams.
pub type ProgressFn = Arc<dyn Fn(u64, u64) + Send + Sync>;

#[async_trait]
pub trait IndustryClient: Send + Sync {
    /// `GET /health` (public).
    async fn health(&self) -> IndustryResult<HealthStatus>;

    /// `POST /auth/login`. The password is used for this request only and never stored.
    async fn login(&self, email: &str, password: &str) -> IndustryResult<LoginOutcome>;

    /// `GET /auth/me`.
    async fn current_user(&self, token: &AccessToken) -> IndustryResult<CurrentUser>;

    /// `GET /orders/get-list-sub-barcode` + `GET /orders/count-list-sub-barcode` with the Media
    /// station filter (`status=finish`, `includeQcErrorReturnFor=media`), or with `qc_error` the
    /// "QC Lỗi" tab (`status=qc-error`: orders CRM rejected).
    async fn list_pending_media(
        &self,
        token: &AccessToken,
        query: &PendingMediaQuery,
    ) -> IndustryResult<PendingMediaPage>;

    /// `GET /orders/detail-order?pwOrderId=` — raw JSON (no formal response DTO on Industry).
    async fn get_order_detail(
        &self,
        token: &AccessToken,
        pw_order_id: &str,
    ) -> IndustryResult<serde_json::Value>;

    /// `GET /orders/detail-order-sub-barcode?orderItemId=` — the sub barcodes of one order item,
    /// [`MAX_PAGE_SIZE`] a page, `page_index` from 1.
    async fn order_sub_items(
        &self,
        token: &AccessToken,
        order_item_id: &str,
        page_index: u32,
    ) -> IndustryResult<SubItemPage>;

    /// `PUT /orders/:orderId/force-status` with `status=finish, fromQcError=true`: what the web's
    /// "QC Lỗi" tab does. Moves the order's `qc-error` items to finish without telling CRM.
    async fn finish_qc_error(&self, token: &AccessToken, order_id: &str) -> IndustryResult<()>;

    /// `DELETE /media/:mediaId` — Industry unlinks it in CRM too. Never retried automatically.
    async fn delete_media(&self, token: &AccessToken, media: &MediaCapture) -> IndustryResult<()>;

    /// `GET /media/by-barcode/:subBarcode` — also the reconcile step before any upload retry.
    async fn media_by_barcode(
        &self,
        token: &AccessToken,
        sub_barcode: &str,
    ) -> IndustryResult<Vec<MediaCapture>>;

    /// `GET /media/by-order/:orderId`.
    async fn media_by_order(
        &self,
        token: &AccessToken,
        order_id: &str,
    ) -> IndustryResult<Vec<MediaCapture>>;

    /// `PUT /media/upload-batch` with one streamed file. **Not idempotent** and never retried
    /// automatically. Per-file rejection comes back in `failed` with HTTP 200.
    async fn upload_media(
        &self,
        token: &AccessToken,
        upload: &MediaUpload,
        progress: Option<ProgressFn>,
        cancel: &CancellationToken,
    ) -> IndustryResult<UploadBatchResult>;

    /// `PUT /media/sync-crm` — append/resync media while preserving current CRM approval status.
    async fn sync_media(
        &self,
        token: &AccessToken,
        order_ids: &[String],
    ) -> IndustryResult<SyncMediaResult>;

    /// `PUT /media/complete` — changes production status (FINISH → MEDIA, CRM Pending Approval).
    /// Called after an upload the user asked for; never retried automatically.
    async fn complete_media(
        &self,
        token: &AccessToken,
        order_ids: &[String],
    ) -> IndustryResult<CompleteMediaResult>;
}

// ---------- input validation shared by all implementations ----------

pub fn validate_email(email: &str) -> IndustryResult<()> {
    let e = email.trim();
    let ok = e.len() <= 254
        && e.split_once('@').is_some_and(|(l, d)| {
            !l.is_empty() && d.contains('.') && !d.starts_with('.') && !d.ends_with('.')
        })
        && !e.chars().any(char::is_whitespace);
    if ok {
        Ok(())
    } else {
        Err(IndustryError::InvalidInput("email không hợp lệ".into()))
    }
}

pub fn validate_password(password: &str) -> IndustryResult<()> {
    if password.is_empty() || password.len() > 256 {
        return Err(IndustryError::InvalidInput(
            "mật khẩu trống hoặc quá dài".into(),
        ));
    }
    Ok(())
}

/// Sub barcode / pwOrderId: printable identifier, no path or query characters.
pub fn validate_code(value: &str, label: &str) -> IndustryResult<()> {
    let ok = !value.is_empty()
        && value.len() <= 64
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err(IndustryError::InvalidInput(format!("{label} không hợp lệ")))
    }
}

/// An order code as Industry stores it, which can hold a space inside ("4233768137-1- ITC"). It is
/// only sent as an encoded query value, so a space is safe; nothing that could change a path is.
pub fn validate_order_code(value: &str, label: &str) -> IndustryResult<()> {
    let inner_space = value == value.trim() && !value.contains("  ");
    if inner_space && validate_code(&value.replace(' ', "-"), label).is_ok() {
        Ok(())
    } else {
        Err(IndustryError::InvalidInput(format!("{label} không hợp lệ")))
    }
}

/// Mongo ObjectId (24 hex chars).
pub fn validate_object_id(value: &str) -> IndustryResult<()> {
    if value.len() == 24 && value.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(IndustryError::InvalidInput("orderId không hợp lệ".into()))
    }
}

pub fn validate_pending_query(q: &PendingMediaQuery) -> IndustryResult<()> {
    if q.page_index == 0 {
        return Err(IndustryError::InvalidInput("pageIndex phải ≥ 1".into()));
    }
    if q.total_item == 0 || q.total_item > MAX_PAGE_SIZE {
        return Err(IndustryError::InvalidInput(format!(
            "totalItem phải trong khoảng 1..{MAX_PAGE_SIZE}"
        )));
    }
    if let Some(text) = &q.q {
        if text.len() > 500 || text.chars().any(char::is_control) {
            return Err(IndustryError::InvalidInput(
                "từ khóa tìm kiếm không hợp lệ".into(),
            ));
        }
    }
    if q.lookback_days.is_some_and(|d| d == 0 || d > 366) {
        return Err(IndustryError::InvalidInput(
            "lookbackDays phải trong khoảng 1..366".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_inputs() {
        assert!(validate_email("a@b.io").is_ok());
        assert!(validate_email("a@b").is_err());
        assert!(validate_email("a b@c.io").is_err());
        assert!(validate_code("SB-001_2.a", "x").is_ok());
        assert!(validate_code("../etc", "x").is_err());
        assert!(validate_code("a/b", "x").is_err());
        assert!(validate_code("a?b", "x").is_err());
        assert!(validate_order_code("4233768137-1- ITC", "x").is_ok());
        assert!(validate_order_code(" 42", "x").is_err());
        assert!(validate_order_code("a b/c", "x").is_err());
        assert!(validate_order_code("a  b", "x").is_err());
        assert!(validate_object_id("65f0a1b2c3d4e5f6a7b8c9d0").is_ok());
        assert!(validate_object_id("65f0").is_err());
        let mut q = PendingMediaQuery {
            page_index: 1,
            total_item: 50,
            q: None,
            lookback_days: None,
            qc_error: false,
        };
        assert!(validate_pending_query(&q).is_ok());
        q.total_item = 101;
        assert!(validate_pending_query(&q).is_err());
    }
}
