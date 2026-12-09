//! Manual append of selected album photos, including orders that already passed approval.
use crate::core::{AppError, AppResult, AppState};
use crate::industry::session;
use crate::upload::supplement::{self, Input, Outcome, Plan};
use tauri::State;

async fn account(state: &AppState) -> AppResult<i64> {
    state
        .telegram
        .active()
        .await
        .map(|(id, _)| id)
        .ok_or_else(|| AppError::Validation("Chưa đăng nhập Telegram".into()))
}
async fn report<T>(state: &AppState, result: AppResult<T>) -> AppResult<T> {
    if let Err(AppError::Industry(error)) = &result {
        session::on_api_error(state.secrets.as_ref(), error);
    }
    result
}
#[tauri::command]
pub async fn supplement_check(state: State<'_, AppState>, input: Input) -> AppResult<Plan> {
    let account = account(&state).await?;
    let (base, client, token) = crate::packaging::connection(&state).await?;
    let result = supplement::check(
        &state.db,
        &state.paths.media_original_dir,
        &client,
        &token,
        &base,
        account,
        &input,
    )
    .await;
    report(&state, result).await
}
#[tauri::command]
pub async fn supplement_upload(state: State<'_, AppState>, input: Input) -> AppResult<Outcome> {
    let _pipeline = crate::artwork::automation::PIPELINE
        .try_lock()
        .map_err(|_| {
            AppError::Validation(
                "Đang quét hoặc chạy tự động; đợi lượt này hoàn tất trước khi bổ sung".into(),
            )
        })?;
    let _upload = super::upload::UPLOADING.lock().await;
    {
        let config = state.config.read().await;
        if config.dry_run || config.auto_upload_enabled {
            return Err(AppError::Validation(
                "Tắt tự động Media và chế độ chỉ kiểm tra (dry-run) trước khi upload bổ sung"
                    .into(),
            ));
        }
    }
    let account = account(&state).await?;
    let (base, client, token) = crate::packaging::connection(&state).await?;
    let guard = || async {
        let config = state.config.read().await;
        !config.dry_run
            && !config.auto_upload_enabled
            && state
                .telegram
                .active()
                .await
                .is_some_and(|(id, _)| id == account)
    };
    let result = supplement::send(
        &state.db,
        &state.paths.media_original_dir,
        &client,
        &token,
        &base,
        account,
        &input,
        guard,
    )
    .await;
    let mut result = report(&state, result).await?;
    if result.crm_synced {
        let thumbnail =
            |id: &str| crate::artwork::sync::media_thumb_path(&state.paths.artwork_cache_dir, id);
        let dirs = crate::telegram::library::Dirs {
            media: &state.paths.media_original_dir,
            thumbnail: &thumbnail,
        };
        let cleaned =
            crate::telegram::library::delete_uploaded(&state.db, &dirs, &result.uploaded).await?;
        result.cleanup_failed = cleaned.failed;
    }
    crate::audit::record(
        &state.db,
        crate::audit::Actor::User,
        "industry.supplement_uploaded",
        Some(&input.pw_order_id),
        Some(&serde_json::json!(&result)),
    )
    .await?;
    Ok(result)
}
