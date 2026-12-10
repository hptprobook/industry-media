//! Explicit append-only album uploads. Never completes Media, resets QC, deletes remote media or likes Telegram.
use super::{Failure, FilePlan, Verdict};
use crate::core::{AppError, AppResult};
use crate::industry::client::{validate_object_id, validate_order_code, MediaUpload};
use crate::industry::dto::{permission, MediaCapture};
use crate::industry::token::AccessToken;
use crate::industry::{IndustryClient, IndustryError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use std::collections::HashSet;
use std::path::Path;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Input {
    pub album_key: String,
    pub pw_order_id: String,
    pub media_ids: Vec<String>,
    #[serde(default)]
    pub expected_fingerprint: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub fingerprint: String,
    pub pw_order_id: String,
    pub status: String,
    pub existing: usize,
    pub files: Vec<FilePlan>,
    pub problem: Option<String>,
    #[serde(skip)]
    order_id: String,
    #[serde(skip)]
    target: String,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub uploaded: Vec<String>,
    pub already_present: Vec<String>,
    pub failed: Vec<Failure>,
    pub crm_synced: bool,
    pub sync_problem: Option<String>,
    pub cleanup_failed: u32,
}
#[derive(sqlx::FromRow)]
struct LocalPhoto {
    id: String,
    mime_type: String,
    file_size: Option<i64>,
    local_file_path: String,
    assigned_pw: Option<String>,
    assigned_sub: Option<String>,
    receipt_base: Option<String>,
    receipt_pw: Option<String>,
}
fn invalid(s: impl Into<String>) -> AppError {
    AppError::Validation(s.into())
}
fn names(file: &FilePlan) -> Vec<String> {
    let Some(sha) = file.sha256 else {
        return Vec::new();
    };
    let sha: String = sha.iter().map(|b| format!("{b:02x}")).collect();
    let ext = crate::telegram::media_policy::extension_for(&file.mime_type).unwrap_or("jpg");
    vec![
        format!("tele_{sha}.{ext}"),
        file.upload_name().unwrap_or_default(),
        format!("pack_{sha}.{ext}"),
    ]
}
fn duplicate(file: &FilePlan, existing: &[MediaCapture]) -> bool {
    let wanted = names(file);
    existing
        .iter()
        .any(|m| m.file_name.as_ref().is_some_and(|n| wanted.contains(n)))
}

/// Exact order lookup is independent of the pending-Media queue and of artwork assignments.
pub async fn check(
    db: &SqlitePool,
    dir: &Path,
    client: &dyn IndustryClient,
    token: &AccessToken,
    base: &str,
    account: i64,
    input: &Input,
) -> AppResult<Plan> {
    validate_order_code(&input.pw_order_id, "mã đơn")?;
    if input.media_ids.is_empty()
        || input.media_ids.len() > 10
        || input.media_ids.iter().collect::<HashSet<_>>().len() != input.media_ids.len()
    {
        return Err(invalid("Chọn 1–10 file trong một album"));
    }
    // Album key is an actual media id supplied by album_list. Recheck account, chat and grouped_id.
    let rows:Vec<LocalPhoto>=sqlx::query_as(
        "SELECT m.id,m.mime_type,m.file_size,m.local_file_path,a.pw_order_id AS assigned_pw,a.sub_barcode AS assigned_sub,
          s.server_base AS receipt_base,s.pw_order_id AS receipt_pw
         FROM telegram_media m JOIN telegram_chats c ON c.account_id=m.account_id AND c.chat_id=m.chat_id
         JOIN telegram_media anchor ON anchor.id=?1 AND anchor.account_id=m.account_id AND anchor.chat_id=m.chat_id
         LEFT JOIN artwork_confirmations a ON a.media_id=m.id LEFT JOIN supplement_media s ON s.media_id=m.id
         WHERE m.account_id=?2 AND c.workflow='media' AND m.download_status='completed' AND m.local_file_path IS NOT NULL
         AND ((anchor.grouped_id IS NOT NULL AND m.grouped_id=anchor.grouped_id) OR (anchor.grouped_id IS NULL AND m.id=anchor.id))
         AND m.id IN (SELECT value FROM json_each(?3)) AND NOT EXISTS(SELECT 1 FROM packaging_results p WHERE p.media_id=m.id)
         ORDER BY m.message_id")
        .bind(&input.album_key).bind(account).bind(serde_json::json!(input.media_ids).to_string()).fetch_all(db).await?;
    if rows.len() != input.media_ids.len() {
        return Err(invalid(
            "Có file không còn trong album hoặc thuộc tài khoản Telegram khác; tải lại danh sách",
        ));
    }
    let mut files = Vec::new();
    for row in rows {
        if !row.mime_type.starts_with("image/") && !row.mime_type.starts_with("video/") {
            return Err(invalid("Upload bổ sung chỉ nhận ảnh và video"));
        }
        if row.assigned_sub.is_some()
            && row.assigned_pw.as_deref() != Some(input.pw_order_id.as_str())
        {
            return Err(invalid(
                "Có file đã gán cho đơn khác; bỏ gán trước khi bổ sung",
            ));
        }
        if row.receipt_base.as_deref().is_some_and(|v| v != base)
            || row
                .receipt_pw
                .as_deref()
                .is_some_and(|v| v != input.pw_order_id)
        {
            return Err(invalid(
                "Có file đã bắt đầu bổ sung cho đơn/server khác; không tự chuyển đích upload",
            ));
        }
        let path = crate::storage::safe_join(dir, &row.local_file_path)?;
        files.push(
            tokio::task::spawn_blocking(move || {
                super::checked_file(row.id, row.mime_type, row.file_size, Some(path))
            })
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?,
        );
    }
    let user = client.current_user(token).await?;
    if !user.has_any_permission(&[permission::ORDERS_READ])
        || !user.has_any_permission(&[permission::ORDERS_EDIT, permission::PACKAGE_EDIT])
    {
        return Err(IndustryError::Forbidden.into());
    }
    let detail = client.get_order_detail(token, &input.pw_order_id).await?;
    if detail["pwOrderId"]
        .as_str()
        .is_some_and(|v| v != input.pw_order_id)
    {
        return Err(invalid("Industry trả về mã đơn khác"));
    }
    let order_id = detail["orderId"]
        .as_str()
        .ok_or(IndustryError::Decode)?
        .to_owned();
    validate_object_id(&order_id)?;
    let mut items = Vec::new();
    for child in detail["children"].as_array().ok_or(IndustryError::Decode)? {
        let id = child["itemId"].as_str().ok_or(IndustryError::Decode)?;
        for page in 1..=super::MAX_SUB_PAGES {
            let result = client.order_sub_items(token, id, page).await?;
            let done = result.data.is_empty() || result.total <= page as u64 * 100;
            items.extend(result.data);
            if done {
                break;
            }
            if page == super::MAX_SUB_PAGES {
                return Err(invalid("Chưa lấy đủ sản phẩm của đơn; chưa upload"));
            }
        }
    }
    if items
        .iter()
        .any(|i| i.status.as_deref() == Some(super::QC_ERROR))
    {
        return Err(invalid(
            "Đơn đang QC Lỗi; dùng luồng xử lý QC Lỗi, không upload bổ sung",
        ));
    }
    let item = items
        .iter()
        .find(|i| {
            i.status
                .as_deref()
                .is_some_and(|s| super::READY_STATUSES.contains(&s))
        })
        .ok_or_else(|| invalid("Đơn chưa ở Hoàn Thiện, Media hoặc công đoạn sau Media"))?;
    let existing = client.media_by_order(token, &order_id).await?;
    if existing.is_empty() {
        return Err(invalid(
            "Đơn chưa có media trên Industry; dùng luồng upload Media lần đầu",
        ));
    }
    let mut hashes = HashSet::new();
    for file in &mut files {
        if file.verdict != Verdict::Upload {
            continue;
        }
        if !hashes.insert(file.sha256) {
            file.mark(Verdict::Blocked, "Trùng nội dung với file khác đang chọn");
        } else if duplicate(file, &existing) {
            file.mark(
                Verdict::Done,
                "Ảnh đã có trên đơn; chỉ kiểm tra đồng bộ CRM",
            );
        } else if existing
            .iter()
            .any(|m| m.size.is_some() && m.size == file.size)
        {
            file.mark(
                Verdict::Review,
                "Đơn có file cùng dung lượng; kiểm tra trước khi bổ sung",
            );
        }
    }
    let problem = files
        .iter()
        .any(|f| f.verdict == Verdict::Blocked)
        .then(|| "Có file không hợp lệ; bỏ chọn hoặc tải lại file trước khi upload".into());
    let file_hashes: Vec<_> = files.iter().map(|f| (&f.media_id, f.sha256)).collect();
    let fingerprint = format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&(
                base,
                account,
                &input.album_key,
                &input.pw_order_id,
                &order_id,
                file_hashes
            ))
            .map_err(|e| AppError::Internal(e.to_string()))?
        )
    );
    Ok(Plan {
        fingerprint,
        pw_order_id: input.pw_order_id.clone(),
        status: item.status.clone().unwrap_or_default(),
        existing: existing.len(),
        files,
        problem,
        order_id,
        target: item.sub_barcode.clone(),
    })
}

async fn mark(db: &SqlitePool, id: &str, state: &str, error: Option<&str>) -> AppResult<()> {
    sqlx::query("UPDATE supplement_media SET state=?,error=?,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE media_id=?")
        .bind(state).bind(error).bind(id).execute(db).await?;
    Ok(())
}

/// Caller holds the shared upload lock and verifies configuration/account.
pub async fn send<F, Fut>(
    db: &SqlitePool,
    dir: &Path,
    client: &dyn IndustryClient,
    token: &AccessToken,
    base: &str,
    account: i64,
    input: &Input,
    allowed: F,
) -> AppResult<Outcome>
where
    F: Fn() -> Fut + Send + Sync,
    Fut: std::future::Future<Output = bool> + Send,
{
    let plan = check(db, dir, client, token, base, account, input).await?;
    if input.expected_fingerprint.as_deref() != Some(plan.fingerprint.as_str()) {
        return Err(invalid(
            "Đơn/server hoặc file đã thay đổi; bấm Tìm đơn để bổ sung lại trước khi gửi",
        ));
    }
    if let Some(problem) = plan.problem {
        return Err(invalid(problem));
    }
    let mut result = Outcome::default();
    // Reserve the exact selection before sending: partial/uncertain uploads never enter normal approval automation.
    let mut tx = db.begin().await?;
    let eligible:i64=sqlx::query_scalar("SELECT COUNT(*) FROM telegram_media m LEFT JOIN artwork_confirmations a ON a.media_id=m.id WHERE m.account_id=?1 AND m.download_status='completed' AND m.local_file_path IS NOT NULL AND m.id IN (SELECT value FROM json_each(?2)) AND (a.sub_barcode IS NULL OR a.pw_order_id=?3)")
        .bind(account).bind(serde_json::json!(input.media_ids).to_string()).bind(&input.pw_order_id).fetch_one(&mut *tx).await?;
    if eligible as usize != plan.files.len() {
        return Err(invalid(
            "File đã bị xóa hoặc gán sang đơn khác; kiểm tra lại trước khi bổ sung",
        ));
    }
    for file in &plan.files {
        sqlx::query("INSERT INTO supplement_media(media_id,server_base,pw_order_id,order_id,state,remote_name) VALUES(?,?,?,?,'reserved',?) ON CONFLICT(media_id) DO NOTHING")
            .bind(&file.media_id).bind(base).bind(&input.pw_order_id).bind(&plan.order_id).bind(&names(file)[0]).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    for file in &plan.files {
        if !allowed().await {
            let reason =
                "Đã dừng do đổi chế độ hoặc tài khoản Telegram; file chưa gửi được giữ lại"
                    .to_string();
            mark(db, &file.media_id, "reserved", Some(&reason)).await?;
            result.failed.push(Failure {
                media_id: file.media_id.clone(),
                reason,
            });
            continue;
        }
        // Reconcile every file immediately beforehand, including after lost responses/restarts.
        let existing = match client.media_by_order(token, &plan.order_id).await {
            Ok(m) => m,
            Err(e) => {
                let reason = e.to_string();
                mark(db, &file.media_id, "reserved", Some(&reason)).await?;
                result.failed.push(Failure {
                    media_id: file.media_id.clone(),
                    reason,
                });
                continue;
            }
        };
        let already = duplicate(file, &existing);
        let mut upload_problem = None;
        let received = if already {
            true
        } else {
            let upload = MediaUpload {
                sub_barcode: plan.target.clone(),
                path: file.path.clone(),
                file_name: names(file)[0].clone(),
                mime_type: file.mime_type.clone(),
            };
            let sent = client
                .upload_media(token, &upload, None, &CancellationToken::new())
                .await;
            if sent.as_ref().is_ok_and(|r| {
                r.uploaded.iter().any(|m| {
                    m.file_name.as_deref() == Some(upload.file_name.as_str())
                        && m.sub_barcode == plan.target
                })
            }) {
                true
            } else {
                upload_problem = Some(match &sent {
                    Err(error) => error.to_string(),
                    Ok(reply) => reply
                        .failed
                        .iter()
                        .filter_map(|f| f.reason.as_deref())
                        .collect::<Vec<_>>()
                        .join("; "),
                });
                client
                    .media_by_order(token, &plan.order_id)
                    .await
                    .is_ok_and(|m| duplicate(file, &m))
            }
        };
        if received {
            mark(db, &file.media_id, "uploaded", None).await?;
            if already {
                result.already_present.push(file.media_id.clone());
            }
            result.uploaded.push(file.media_id.clone());
        } else {
            let mut reason =
                "Chưa xác nhận Industry nhận file; giữ lại và đối chiếu trước lần thử sau"
                    .to_string();
            if let Some(problem) = upload_problem.filter(|s| !s.is_empty()) {
                reason.push_str(": ");
                reason.push_str(&problem);
            }
            mark(db, &file.media_id, "reserved", Some(&reason)).await?;
            result.failed.push(Failure {
                media_id: file.media_id.clone(),
                reason,
            });
        }
    }
    if !result.uploaded.is_empty() {
        let sync = client
            .sync_media(token, std::slice::from_ref(&plan.order_id))
            .await;
        result.crm_synced = sync.as_ref().is_ok_and(|s| {
            s.synced_order_ids.contains(&plan.order_id)
                && !s.failed_order_ids.contains(&plan.order_id)
                && !s.skipped_order_ids.contains(&plan.order_id)
        });
        if result.crm_synced {
            for id in &result.uploaded {
                mark(db, id, "synced", None).await?;
            }
        } else {
            let reason = sync.err().map(|e| e.to_string()).unwrap_or_else(|| {
                "Industry đã nhận file nhưng chưa xác nhận đồng bộ CRM; thử lại để đồng bộ".into()
            });
            for id in &result.uploaded {
                mark(db, id, "uploaded", Some(&reason)).await?;
            }
            result.sync_problem = Some(reason);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
