//! Packaging photos are uploaded without Media completion, status changes or artwork assignments.
use crate::core::{AppError, AppResult};
use crate::industry::client::MediaUpload;
use crate::industry::dto::{permission, MediaCapture};
use crate::industry::token::AccessToken;
use crate::industry::{IndustryClient, IndustryError};
use serde::Serialize;
use sqlx::SqlitePool;
use std::collections::HashSet;
use std::path::Path;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub media_id: String,
    pub order_code: String,
    pub already_there: bool,
}

// Exact statuses of Industry's current Package and Shipping screens, not UI-only labels.
const ELIGIBLE: [&str; 2] = ["qc", "shipped"];

async fn destination(
    client: &dyn IndustryClient,
    token: &AccessToken,
    code: &str,
) -> AppResult<(String, String, Vec<MediaCapture>)> {
    let detail = client.get_order_detail(token, code).await?;
    if let Some(actual) = detail["pwOrderId"].as_str() {
        if actual != code {
            return Err(AppError::Validation(
                "Industry trả về mã đơn khác mã cần tìm".into(),
            ));
        }
    }
    let order_id = detail["orderId"].as_str().ok_or(IndustryError::Decode)?;
    let children = detail["children"].as_array().ok_or(IndustryError::Decode)?;
    let mut items = Vec::new();
    for child in children {
        let id = child["itemId"].as_str().ok_or(IndustryError::Decode)?;
        for page in 1..=20 {
            let result = client.order_sub_items(token, id, page).await?;
            let done = result.data.is_empty() || result.total <= (page as u64) * 100;
            items.extend(result.data);
            if done {
                break;
            }
            if page == 20 {
                return Err(AppError::Validation("Chưa lấy đủ sản phẩm của đơn".into()));
            }
        }
    }
    let mut existing = Vec::new();
    let mut seen = HashSet::new();
    for item in &items {
        for m in client.media_by_barcode(token, &item.sub_barcode).await? {
            if seen.insert(m.id.clone()) {
                existing.push(m);
            }
        }
    }
    let target = items
        .iter()
        .find(|i| i.status.as_deref().is_some_and(|s| ELIGIBLE.contains(&s)))
        .map(|i| i.sub_barcode.clone())
        .ok_or_else(|| AppError::Validation("Đơn không ở Đóng gói hoặc Vận chuyển".into()))?;
    Ok((order_id.to_owned(), target, existing))
}

/// Caller serializes sends with the normal uploader and checks the switch immediately beforehand.
pub async fn send(
    db: &SqlitePool,
    dir: &Path,
    client: &dyn IndustryClient,
    token: &AccessToken,
    base: &str,
    account: i64,
    id: &str,
    code: &str,
) -> AppResult<Receipt> {
    if !crate::packaging::order_id::valid_code(code) {
        return Err(AppError::Validation("Mã đơn không hợp lệ".into()));
    }
    let route: Option<(String, String, Option<i64>)> = sqlx::query_as(
        "SELECT m.local_file_path,m.mime_type,m.file_size FROM telegram_media m
         JOIN telegram_chats c ON c.account_id=m.account_id AND c.chat_id=m.chat_id
         WHERE m.id=? AND m.account_id=? AND c.workflow='packaging' AND c.monitored=1
           AND m.download_status='completed' AND m.local_file_path IS NOT NULL
           AND NOT EXISTS(SELECT 1 FROM packaging_results p WHERE p.media_id=m.id AND p.ignored=1)",
    )
    .bind(id)
    .bind(account)
    .fetch_optional(db)
    .await?;
    let (relative, mime, size) = route.ok_or_else(|| {
        AppError::Validation("Ảnh không còn trong group đóng gói đang theo dõi".into())
    })?;
    if !mime.starts_with("image/") {
        return Err(AppError::Validation("Luồng đóng gói chỉ nhận ảnh".into()));
    }
    let path = crate::storage::safe_join(dir, &relative)?;
    let media_id = id.to_owned();
    let file =
        tokio::task::spawn_blocking(move || super::checked_file(media_id, mime, size, Some(path)))
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;
    if file.verdict != super::Verdict::Upload {
        return Err(AppError::Validation(file.reasons.join("; ")));
    }
    let sha = file
        .sha256
        .ok_or_else(|| AppError::Validation("Không tính được hash ảnh".into()))?;
    let sha: String = sha.iter().map(|b| format!("{b:02x}")).collect();
    let name = format!(
        "pack_{sha}.{}",
        crate::telegram::media_policy::extension_for(&file.mime_type).unwrap_or("jpg")
    );
    let user = client.current_user(token).await?;
    if !user.has_any_permission(&[permission::ORDERS_READ])
        || !user.has_any_permission(&[permission::ORDERS_EDIT, permission::PACKAGE_EDIT])
    {
        return Err(IndustryError::Forbidden.into());
    }
    let (order_id, target, existing) = destination(client, token, code).await?;
    let saved = existing
        .iter()
        .any(|m| m.file_name.as_deref() == Some(name.as_str()));
    // Always reconcile the remote name, even after a crash before the local receipt was saved.
    if !saved {
        let req = MediaUpload {
            sub_barcode: target.clone(),
            path: file.path,
            file_name: name.clone(),
            mime_type: file.mime_type,
        };
        sqlx::query("UPDATE packaging_results SET last_attempt_ms=? WHERE media_id=?")
            .bind(crate::jobs::now_ms())
            .bind(id)
            .execute(db)
            .await?;
        let result = client
            .upload_media(token, &req, None, &CancellationToken::new())
            .await;
        let accepted = result.as_ref().is_ok_and(|r| {
            r.uploaded
                .iter()
                .any(|m| m.file_name.as_deref() == Some(name.as_str()) && m.sub_barcode == target)
        });
        if !accepted {
            let remote = client.media_by_barcode(token, &target).await;
            if !remote.as_ref().is_ok_and(|r| {
                r.iter()
                    .any(|m| m.file_name.as_deref() == Some(name.as_str()))
            }) {
                return Err(match result {Err(e)=>e.into(),Ok(_)=>AppError::Validation(
                    "Chưa xác nhận Industry nhận ảnh; giữ lại và kiểm tra lại trước lần gửi sau".into())});
            }
        }
    }
    // Industry's upload does not reach CRM by itself. Until CRM confirms, the photo stays here and
    // the next try only syncs, because the file name is already on Industry.
    let sync = client
        .sync_media(token, std::slice::from_ref(&order_id))
        .await?;
    if !sync.synced_order_ids.contains(&order_id) {
        return Err(AppError::Validation(
            "Industry đã nhận ảnh nhưng CRM chưa nhận; bấm upload lại để đồng bộ".into(),
        ));
    }
    let mut tx = db.begin().await?;
    sqlx::query("INSERT OR IGNORE INTO packaging_receipts(server_base,order_code,sha256,remote_name) VALUES(?,?,?,?)")
        .bind(base).bind(code).bind(&sha).bind(&name).execute(&mut *tx).await?;
    sqlx::query("UPDATE packaging_results SET state='uploaded',reason=NULL,server_base=?,uploaded_code=?,remote_name=?,sha256=? WHERE media_id=?")
        .bind(base).bind(code).bind(&name).bind(sha).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    crate::audit::record(
        db,
        crate::audit::Actor::System,
        "packaging.uploaded",
        Some(id),
        Some(&serde_json::json!({"orderCode":code,"alreadyThere":saved})),
    )
    .await?;
    Ok(Receipt {
        media_id: id.into(),
        order_code: code.into(),
        already_there: saved,
    })
}
