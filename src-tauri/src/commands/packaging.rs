use crate::core::{AppError, AppResult, AppState};
use crate::packaging::{self, store};
use serde::{Deserialize, Serialize};
use tauri::State;

async fn account(state: &AppState) -> AppResult<i64> {
    state
        .telegram
        .active()
        .await
        .map(|(id, _)| id)
        .ok_or_else(|| AppError::Validation("Chưa đăng nhập Telegram".into()))
}
#[derive(Serialize)]
pub struct Overview {
    pub status: packaging::Status,
    pub albums: store::Page,
}
#[tauri::command]
pub async fn packaging_list(
    state: State<'_, AppState>,
    filter: String,
    limit: u32,
    offset: u32,
) -> AppResult<Overview> {
    if !["all", "review", "uploaded", "ignored"].contains(&filter.as_str()) {
        return Err(AppError::Validation("Bộ lọc không hợp lệ".into()));
    }
    let account = account(&state).await?;
    Ok(Overview {
        status: packaging::status(),
        albums: store::albums(&state.db, account, &filter, limit, offset).await?,
    })
}
#[tauri::command]
pub async fn packaging_scan(state: State<'_, AppState>, rescan: bool) -> AppResult<bool> {
    let account = account(&state).await?;
    if rescan {
        let _guard = packaging::LOCK
            .try_lock()
            .map_err(|_| AppError::Validation("Đang xử lý ảnh; đợi lượt này hoàn tất".into()))?;
        sqlx::query(
            "UPDATE packaging_results SET scan_version=NULL,last_attempt_ms=0
            WHERE state<>'uploaded' AND ignored=0 AND media_id IN (SELECT m.id FROM telegram_media m
            JOIN telegram_chats c ON c.account_id=m.account_id AND c.chat_id=m.chat_id
            WHERE m.account_id=? AND c.workflow='packaging' AND c.monitored=1)",
        )
        .bind(account)
        .execute(&state.db)
        .await?;
    }
    let queued = packaging::request(&state.db).await?;
    state.jobs.wake();
    Ok(queued)
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ManualInput {
    pub album_key: String,
    pub order_code: String,
    pub media_ids: Vec<String>,
}
#[derive(Serialize)]
pub struct ManualResult {
    pub uploaded: Vec<String>,
    pub failed: Vec<(String, String)>,
}
#[tauri::command]
pub async fn packaging_upload(
    state: State<'_, AppState>,
    input: ManualInput,
) -> AppResult<ManualResult> {
    if !packaging::order_id::valid_code(input.order_code.trim())
        || input.media_ids.is_empty()
        || input.media_ids.len() > 10
        || input
            .media_ids
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            != input.media_ids.len()
    {
        return Err(AppError::Validation(
            "Chọn 1–10 ảnh và nhập đúng mã đơn".into(),
        ));
    }
    let _one = packaging::LOCK.try_lock().map_err(|_| {
        AppError::Validation(
            "Đang quét/upload; tắt tự động và đợi lượt này dừng để xử lý thủ công".into(),
        )
    })?;
    let account = account(&state).await?;
    if state.config.read().await.dry_run {
        return Err(AppError::Validation(
            "Đang dry-run; tắt dry-run tại Cài đặt trước khi upload thật".into(),
        ));
    }
    // Validate the album using its persistent identity, never an arbitrary list of file ids.
    let all = store::albums(&state.db, account, "all", 20, 0).await?;
    // Albums are paged; locate this requested album without limiting it to the first page.
    let mut found = all.items.into_iter().find(|a| a.key == input.album_key);
    let mut offset = 20;
    while found.is_none() && offset < all.total as u32 {
        found = store::albums(&state.db, account, "all", 20, offset)
            .await?
            .items
            .into_iter()
            .find(|a| a.key == input.album_key);
        offset += 20;
    }
    let album =
        found.ok_or_else(|| AppError::Validation("Album không còn trong danh sách".into()))?;
    if input.media_ids.iter().any(|id| {
        !album.photos.iter().any(|p| {
            &p.media_id == id
                && p.state != "uploaded"
                && !p.ignored
                && p.download_status == "completed"
        })
    }) {
        return Err(AppError::Validation(
            "Có ảnh không thuộc album hoặc đã upload; tải lại danh sách".into(),
        ));
    }
    let code = input.order_code.trim().to_uppercase();
    let (base, client, token) = packaging::connection(&state).await?;
    let mut result = ManualResult {
        uploaded: Vec::new(),
        failed: Vec::new(),
    };
    for id in input.media_ids {
        sqlx::query(
            "INSERT INTO packaging_results(media_id,manual_code,state) VALUES(?,?,'ready')
            ON CONFLICT(media_id) DO UPDATE SET manual_code=excluded.manual_code,state='ready'
            WHERE packaging_results.state<>'uploaded' AND packaging_results.ignored=0",
        )
        .bind(&id)
        .bind(&code)
        .execute(&state.db)
        .await?;
        let _upload = crate::commands::upload::UPLOADING.lock().await;
        if state.config.read().await.dry_run
            || !state
                .telegram
                .active()
                .await
                .is_some_and(|(id, _)| id == account)
        {
            store::hold(
                &state.db,
                &id,
                "Đã bật dry-run hoặc đổi tài khoản Telegram; chưa gửi ảnh",
            )
            .await?;
            result.failed.push((
                id,
                "Đã bật dry-run hoặc đổi tài khoản Telegram; chưa gửi ảnh".into(),
            ));
            continue;
        }
        match crate::upload::packaging::send(
            &state.db,
            &state.paths.media_original_dir,
            &client,
            &token,
            &base,
            account,
            &id,
            &code,
        )
        .await
        {
            Ok(_) => result.uploaded.push(id),
            Err(e) => {
                if let AppError::Industry(ref api) = e {
                    crate::industry::session::on_api_error(state.secrets.as_ref(), api);
                }
                store::hold(&state.db, &id, &e.to_string()).await?;
                result.failed.push((id, e.to_string()));
            }
        }
    }
    crate::audit::record(&state.db,crate::audit::Actor::User,"packaging.manual_upload",Some(&input.album_key),
        Some(&serde_json::json!({"orderCode":code,"uploaded":result.uploaded,"failed":result.failed}))).await?;
    Ok(result)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IgnoreInput {
    pub album_key: String,
    pub media_ids: Vec<String>,
    pub ignored: bool,
}
#[tauri::command]
pub async fn packaging_set_ignored(
    state: State<'_, AppState>,
    input: IgnoreInput,
) -> AppResult<usize> {
    let _one = packaging::LOCK.try_lock().map_err(|_| {
        AppError::Validation(
            "Đang quét/upload; tắt tự động và đợi lượt này dừng trước khi bỏ qua ảnh".into(),
        )
    })?;
    let account = account(&state).await?;
    let changed = store::set_ignored(
        &state.db,
        account,
        &input.album_key,
        &input.media_ids,
        input.ignored,
    )
    .await?;
    crate::audit::record(
        &state.db,
        crate::audit::Actor::User,
        "packaging.set_ignored",
        Some(&input.album_key),
        Some(&serde_json::json!({"ignored":input.ignored,"mediaIds":input.media_ids})),
    )
    .await?;
    Ok(changed)
}
