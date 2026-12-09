//! Typed DTOs for the Industry endpoints listed in `docs/INDUSTRY_API_CONTRACT.md` (section A).
//!
//! Inbound types are lenient (`default`, unknown fields ignored) because several Industry
//! responses are Mongo projections without a formal response DTO. Outbound types are what the
//! frontend receives (camelCase).

use serde::{Deserialize, Serialize};

/// Industry success envelope: `{ success, data?, message? }` (`ResponseDto`).
#[derive(Debug, Deserialize)]
pub struct Envelope<T> {
    #[serde(default)]
    pub success: bool,
    pub data: Option<T>,
    #[serde(default)]
    pub message: Option<String>,
}

/// Industry error envelope (`CustomExceptionFilter`). `message` may be a string or, for 422
/// validation errors, an array/object.
#[derive(Debug, Deserialize)]
pub struct ErrorBody {
    #[serde(default)]
    pub message: Option<serde_json::Value>,
}

impl ErrorBody {
    pub fn message_text(&self) -> Option<String> {
        match self.message.as_ref()? {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Null => None,
            other => Some(other.to_string()),
        }
    }
}

/// `GET /health` (no envelope).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HealthStatus {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub db: Option<String>,
}

/// `POST /auth/login` → `data`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginData {
    pub user_id: String,
    pub access_token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct NamedRef {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
}

/// `GET /auth/me` → `data` (subset of Industry `UserDto`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CurrentUser {
    #[serde(alias = "_id", default)]
    pub id: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub full_name: Option<String>,
    #[serde(default)]
    pub role: Option<NamedRef>,
    #[serde(default)]
    pub factory: Option<NamedRef>,
    /// Expanded permission codes (`PWM-...`).
    #[serde(default)]
    pub permission: Vec<String>,
}

impl CurrentUser {
    /// Mirrors Industry `PermissionsGuard`: any listed code, or role name `Admin` / `Super Admin` (`RoleType`).
    pub fn has_any_permission(&self, codes: &[&str]) -> bool {
        let is_admin = self
            .role
            .as_ref()
            .and_then(|r| r.name.as_deref())
            .is_some_and(|n| matches!(n, "Admin" | "Super Admin"));
        is_admin || codes.iter().any(|c| self.permission.iter().any(|p| p == c))
    }
}

pub mod permission {
    pub const ORDERS_READ: &str = "PWM-ORDERS-READ";
    pub const ORDERS_EDIT: &str = "PWM-ORDERS-EDIT";
    pub const PACKAGE_EDIT: &str = "PWM-PACKAGE-EDIT";
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct OrderRef {
    #[serde(rename(deserialize = "_id"), alias = "id", default)]
    pub id: Option<String>,
}

/// One row of `GET /orders/get-list-sub-barcode` (projection; only fields industry-fe uses).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PendingMediaItem {
    pub sub_barcode: String,
    #[serde(default)]
    pub pw_order_id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub sku: Option<String>,
    #[serde(default)]
    pub quantity: Option<f64>,
    #[serde(default)]
    pub order_name: Option<String>,
    #[serde(default)]
    pub product_type: Option<String>,
    #[serde(default)]
    pub priority: Option<serde_json::Value>,
    #[serde(default)]
    pub date_received: Option<String>,
    #[serde(default, deserialize_with = "order_ref")]
    pub order_id: Option<OrderRef>,
    /// Picture links for artwork matching (Phase 13); not forwarded to the webview.
    #[serde(default, skip_serializing)]
    pub mockup: Option<serde_json::Value>,
    #[serde(default, skip_serializing)]
    pub design: Option<serde_json::Value>,
}

/// `orderId` is populated (`{ _id, ... }`) in the list endpoint but may be a bare id string elsewhere.
fn order_ref<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<OrderRef>, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(match v {
        Some(serde_json::Value::String(s)) => Some(OrderRef { id: Some(s) }),
        Some(obj @ serde_json::Value::Object(_)) => serde_json::from_value(obj).ok(),
        _ => None,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CountRow {
    #[serde(default)]
    pub total_sub: u64,
}

/// Query for the Media ready queue. Fixed parts mirror industry-fe `TableStageOrders status="finish"`.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PendingMediaQuery {
    pub page_index: u32,
    pub total_item: u32,
    /// Free-text search (sub barcode / pwOrderId / sku), optional.
    #[serde(default)]
    pub q: Option<String>,
    /// How many days back from now `startDate` goes (industry-fe default lookback).
    #[serde(default)]
    pub lookback_days: Option<u32>,
    /// The "QC Lỗi" tab instead of the finished queue.
    #[serde(default)]
    pub qc_error: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PendingMediaPage {
    pub items: Vec<PendingMediaItem>,
    pub total: u64,
    pub page_index: u32,
    pub total_item: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Uploader {
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub full_name: Option<String>,
}

/// One row of `GET /orders/detail-order-sub-barcode` (only the fields the desktop reads).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SubItem {
    pub sub_barcode: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub sku: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SubItemPage {
    pub total: u64,
    pub data: Vec<SubItem>,
}

/// `MediaCapture` document (`GET /media/by-barcode/:subBarcode`, `upload-batch` → `uploaded[]`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MediaCapture {
    #[serde(rename(deserialize = "_id"), alias = "id")]
    pub id: String,
    pub sub_barcode: String,
    #[serde(default)]
    pub pw_order_id: Option<String>,
    #[serde(default)]
    pub order_id: Option<String>,
    #[serde(default)]
    pub file_url: Option<String>,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub uploaded_by: Option<Uploader>,
    #[serde(default)]
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UploadFailure {
    #[serde(default)]
    pub sub_barcode: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

/// `PUT /media/upload-batch` → `data`. Per-file failures arrive with HTTP 200.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct UploadBatchResult {
    #[serde(default)]
    pub uploaded: Vec<MediaCapture>,
    #[serde(default)]
    pub failed: Vec<UploadFailure>,
}

/// `PUT /media/sync-crm` → `data`; explicitly preserves CRM approval status.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncMediaResult {
    #[serde(default)]
    pub synced_order_ids: Vec<String>,
    #[serde(default)]
    pub skipped_order_ids: Vec<String>,
    #[serde(default)]
    pub failed_order_ids: Vec<String>,
}

/// `PUT /media/complete` → `data`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct CompleteMediaResult {
    #[serde(default)]
    pub completed_order_ids: Vec<String>,
    #[serde(default)]
    pub skipped_order_ids: Vec<String>,
    #[serde(default)]
    pub failed_order_ids: Vec<String>,
    /// Skipped because a product of the order is not finished yet.
    #[serde(default)]
    pub status_skipped_order_ids: Vec<String>,
    #[serde(default)]
    pub failed_orders: Vec<CompleteFailure>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct CompleteFailure {
    pub order_id: String,
    #[serde(default)]
    pub reason: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_list_row_with_populated_order_id() {
        let row: PendingMediaItem = serde_json::from_value(serde_json::json!({
            "subBarcode": "SB-1", "pwOrderId": "PW1", "status": "finish",
            "orderId": { "_id": "65f0", "isCustoms": false }, "extra": 1
        }))
        .unwrap();
        assert_eq!(row.order_id.unwrap().id.as_deref(), Some("65f0"));
    }

    #[test]
    fn parses_media_capture_mongo_shape() {
        let m: MediaCapture = serde_json::from_value(serde_json::json!({
            "_id": "m1", "subBarcode": "SB-1", "orderId": "o1", "size": 10,
            "uploadedBy": { "_id": "u", "email": "a@b.c", "fullName": "A" }
        }))
        .unwrap();
        assert_eq!(m.id, "m1");
        let out = serde_json::to_value(&m).unwrap();
        assert_eq!(out["id"], "m1");
        assert_eq!(out["subBarcode"], "SB-1");
    }

    #[test]
    fn permission_check_mirrors_guard() {
        let mut u = CurrentUser {
            id: "1".into(),
            email: None,
            full_name: None,
            role: Some(NamedRef {
                name: Some("STAFF".into()),
                code: None,
            }),
            factory: None,
            permission: vec![permission::PACKAGE_EDIT.into()],
        };
        assert!(u.has_any_permission(&[permission::ORDERS_EDIT, permission::PACKAGE_EDIT]));
        assert!(!u.has_any_permission(&[permission::ORDERS_READ]));
        u.role = Some(NamedRef {
            name: Some("Admin".into()),
            code: None,
        });
        assert!(u.has_any_permission(&[permission::ORDERS_READ]));
    }
}
