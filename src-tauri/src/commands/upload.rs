//! Phase 09 commands. The check reads Industry and cleans confirmed local copies; `upload_order` sends the files of one order, asks for
//! its approval and likes the posts on Telegram, on the user's click. `resend_approval` repeats
//! only what comes after the upload.

use tauri::State;
use tokio::sync::Mutex;

use super::industry::with_token;
use crate::audit::{self, Actor};
use crate::core::{AppError, AppResult, AppState};
use crate::telegram::like::{self, LikeReport};
use crate::upload::{self, Approval, ApprovalState, DryRun, OrderMedia, OrderPlan, Outcome};

/// One upload at a time, so two cannot both pass the check for an existing copy.
pub(crate) static UPLOADING: Mutex<()> = Mutex::const_new(());

#[tauri::command]
pub async fn upload_dry_run(state: State<'_, AppState>) -> AppResult<DryRun> {
    let _one = UPLOADING.lock().await;
    cleanup(&state).await?;
    let orders = upload::local(&state.db, &state.paths.media_original_dir).await?;
    // Nothing assigned needs no Industry session.
    if orders.is_empty() {
        return Ok(DryRun { orders });
    }
    let mut run = with_token(&state, |client, token| async move {
        upload::check_remote(&client, &token, orders).await
    })
    .await?;
    for order in &run.orders {
        if let Some(pw) = &order.pw_order_id {
            let ids: Vec<_> = order
                .files
                .iter()
                .filter(|f| f.verdict == upload::Verdict::Done)
                .map(|f| f.media_id.clone())
                .collect();
            upload::cleanup::remember(&state.db, pw, order.internal_id(), &ids, None).await?;
        }
    }
    cleanup(&state).await?;
    let mut orders = Vec::new();
    for mut order in run.orders.drain(..) {
        let mut files = Vec::new();
        for file in order.files {
            if crate::telegram::library::file_of(&state.db, &file.media_id)
                .await?
                .is_some()
            {
                files.push(file);
            }
        }
        order.files = files;
        if !order.files.is_empty()
            || match &order.pw_order_id {
                Some(pw) => upload::cleanup::pending(&state.db, pw).await?,
                None => false,
            }
        {
            orders.push(order);
        }
    }
    Ok(DryRun { orders })
}

#[tauri::command]
pub async fn order_media(state: State<'_, AppState>, pw_order_id: String) -> AppResult<OrderMedia> {
    upload::order_media(&state.db, &pw_order_id).await
}

/// The dry run of one order. Unlike `upload_dry_run` it removes nothing; an order with nothing
/// left to do gives an empty list.
#[tauri::command]
pub async fn upload_check(state: State<'_, AppState>, pw_order_id: String) -> AppResult<DryRun> {
    let _one = UPLOADING.lock().await;
    let mut orders = upload::local(&state.db, &state.paths.media_original_dir).await?;
    orders.retain(|o| o.pw_order_id.as_deref() == Some(pw_order_id.as_str()));
    if orders.is_empty() {
        return Ok(DryRun { orders });
    }
    with_token(&state, |client, token| async move {
        upload::check_remote(&client, &token, orders).await
    })
    .await
}

#[tauri::command]
pub async fn upload_order(
    state: State<'_, AppState>,
    pw_order_id: String,
    media_ids: Vec<String>,
) -> AppResult<Outcome> {
    // Uploading by hand takes back an earlier cancel.
    upload::cancel::clear(&pw_order_id);
    execute_upload(&state, pw_order_id, media_ids, Actor::User).await
}

/// Stops an order that is waiting or being sent, by hand or by automatic.
#[tauri::command]
pub async fn upload_cancel(state: State<'_, AppState>, pw_order_id: String) -> AppResult<()> {
    upload::cancel::request(&pw_order_id);
    audit::record(
        &state.db,
        Actor::User,
        "industry.upload_cancelled",
        Some(&pw_order_id),
        None,
    )
    .await
    .map(|_| ())
}

/// Shared execution path for manual and batch uploads, including reconciliation and receipts.
pub(crate) async fn execute_upload(
    state: &AppState,
    pw_order_id: String,
    media_ids: Vec<String>,
    actor: Actor,
) -> AppResult<Outcome> {
    // Manual and automatic take turns order by order, so both can be running.
    let _one = UPLOADING.lock().await;
    if matches!(actor, Actor::System) && !crate::artwork::automation::enabled(state).await {
        return Err(AppError::Validation("Đã tắt tự động".into()));
    }
    if upload::cancel::requested(&pw_order_id) {
        return Err(AppError::Validation(upload::cancel::REASON.into()));
    }
    let order = assigned_order(state, &pw_order_id).await?;
    if media_ids.is_empty()
        || (matches!(actor, Actor::System)
            && order.files.iter().any(|f| !media_ids.contains(&f.media_id)))
        || media_ids
            .iter()
            .any(|id| !order.files.iter().any(|f| &f.media_id == id))
    {
        return Err(AppError::Validation(
            "Danh sách file đã thay đổi; cần quét/kiểm tra lại".into(),
        ));
    }
    let record = |action: &'static str, detail: serde_json::Value| {
        let db = state.db.clone();
        let target = pw_order_id.clone();
        async move { audit::record(&db, actor, action, Some(&target), Some(&detail)).await }
    };
    record(
        "industry.upload_started",
        serde_json::json!({ "mediaIds": media_ids }),
    )
    .await?;
    let chosen = media_ids.clone();
    let db = state.db.clone();
    let mut result = with_token(state, |client, token| async move {
        if matches!(actor, Actor::System) {
            upload::upload_automatic_order(&db, &client, &token, order, &chosen).await
        } else {
            upload::upload_order(&db, &client, &token, order, &chosen).await
        }
    })
    .await;
    if let Ok(outcome) = &result {
        upload::cleanup::remember(
            &state.db,
            &pw_order_id,
            outcome.order_id.as_deref(),
            &outcome.uploaded,
            outcome.approval.as_ref(),
        )
        .await?;
    }
    if let Ok(Outcome {
        approval: Some(approval),
        ..
    }) = &mut result
    {
        after_approval(state, &pw_order_id, approval).await;
    }
    if result.is_ok() {
        cleanup(state).await?;
    }
    let detail = match &result {
        Ok(outcome) => serde_json::json!(outcome),
        Err(error) => serde_json::json!({ "error": error.to_string() }),
    };
    record("industry.upload_finished", detail).await?;
    result
}

#[tauri::command]
pub async fn resend_approval(
    state: State<'_, AppState>,
    pw_order_id: String,
) -> AppResult<Approval> {
    upload::cancel::clear(&pw_order_id);
    execute_approval(&state, pw_order_id, Actor::User).await
}

pub(crate) async fn execute_approval(
    state: &AppState,
    pw_order_id: String,
    actor: Actor,
) -> AppResult<Approval> {
    let _one = UPLOADING.lock().await;
    if matches!(actor, Actor::System) && !crate::artwork::automation::enabled(state).await {
        return Err(AppError::Validation("Đã tắt tự động".into()));
    }
    if upload::cancel::requested(&pw_order_id) {
        return Err(AppError::Validation(upload::cancel::REASON.into()));
    }
    let order = assigned_order(state, &pw_order_id).await?;
    let mut result = with_token(state, |client, token| async move {
        upload::resend_approval(&client, &token, order).await
    })
    .await;
    if let Ok(approval) = &result {
        upload::cleanup::remember(&state.db, &pw_order_id, None, &[], Some(approval)).await?;
    }
    if let Ok(approval) = &mut result {
        after_approval(state, &pw_order_id, approval).await;
    }
    if result.is_ok() {
        cleanup(state).await?;
    }
    let detail = match &result {
        Ok(approval) => serde_json::json!(approval),
        Err(error) => serde_json::json!({ "error": error.to_string() }),
    };
    audit::record(
        &state.db,
        actor,
        "industry.approval_resent",
        Some(&pw_order_id),
        Some(&detail),
    )
    .await?;
    result
}

async fn cleanup(state: &AppState) -> AppResult<()> {
    let thumbnail =
        |id: &str| crate::artwork::sync::media_thumb_path(&state.paths.artwork_cache_dir, id);
    let dirs = crate::telegram::library::Dirs {
        media: &state.paths.media_original_dir,
        thumbnail: &thumbnail,
    };
    let removed = upload::cleanup::sweep(&state.db, &dirs).await?;
    if removed.deleted > 0 || removed.failed > 0 {
        audit::record(
            &state.db,
            Actor::System,
            "media.uploaded_cleanup",
            None,
            Some(&serde_json::json!(removed)),
        )
        .await?;
    }
    Ok(())
}

/// Likes what Industry has approved, now or on an earlier try. Nothing here may turn a finished
/// upload into an error.
async fn after_approval(state: &AppState, pw_order_id: &str, approval: &mut Approval) {
    let done = async {
        if approval.state == ApprovalState::Confirmed {
            upload::mark_approved(&state.db, &approval.on_industry).await?;
        }
        like::approved(&state.monitor, pw_order_id).await
    }
    .await;
    let report = done.unwrap_or_else(|error: AppError| LikeReport {
        liked: 0,
        notes: vec![format!("Chưa like: {error}")],
    });
    if report != LikeReport::default() {
        approval.like = Some(report);
    }
}

async fn assigned_order(state: &AppState, pw_order_id: &str) -> AppResult<OrderPlan> {
    upload::local(&state.db, &state.paths.media_original_dir)
        .await?
        .into_iter()
        .find(|o| o.pw_order_id.as_deref() == Some(pw_order_id))
        .ok_or_else(|| AppError::Validation("Đơn này không còn file nào được gán".into()))
}
