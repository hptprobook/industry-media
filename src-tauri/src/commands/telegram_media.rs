//! Phase 04 commands: choose monitored chats, request history, inspect downloaded media.
//! Telegram ids cross the IPC boundary as strings.

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::audit::{self, Actor};
use crate::core::{AppError, AppResult, AppState};
use crate::jobs::Category;
use crate::telegram::monitor::{ChatListItem, EngineStatus};
use crate::telegram::store::{self, MediaCounts, MediaItem, MonitoredChat};

fn parse_chat_id(value: &str) -> AppResult<i64> {
    value
        .parse()
        .map_err(|_| AppError::Validation("chatId không hợp lệ".into()))
}

async fn audit_chat(
    state: &AppState,
    action: &str,
    target: &str,
    detail: serde_json::Value,
) -> AppResult<()> {
    audit::record(&state.db, Actor::User, action, Some(target), Some(&detail))
        .await
        .map(|_| ())
}

#[tauri::command]
pub async fn telegram_list_chats(state: State<'_, AppState>) -> AppResult<Vec<ChatListItem>> {
    state.monitor.list_chats().await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetMonitoredInput {
    pub chat_id: String,
    pub monitored: bool,
    #[serde(default)]
    pub rights_confirmed: bool,
}

#[tauri::command]
pub async fn telegram_set_chat_monitored(
    state: State<'_, AppState>,
    input: SetMonitoredInput,
) -> AppResult<()> {
    let chat_id = parse_chat_id(&input.chat_id)?;
    state
        .monitor
        .set_monitored(chat_id, input.monitored, input.rights_confirmed)
        .await?;
    let action = if input.monitored {
        "telegram.chat_monitored"
    } else {
        "telegram.chat_unmonitored"
    };
    audit_chat(
        &state,
        action,
        &input.chat_id,
        serde_json::json!({ "rightsConfirmed": input.rights_confirmed }),
    )
    .await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncHistoryInput {
    pub chat_id: String,
    pub count: u32,
}

#[tauri::command]
pub async fn telegram_sync_history(
    state: State<'_, AppState>,
    input: SyncHistoryInput,
) -> AppResult<()> {
    let chat_id = parse_chat_id(&input.chat_id)?;
    state.monitor.sync_history(chat_id, input.count).await?;
    audit_chat(
        &state,
        "telegram.history_sync",
        &input.chat_id,
        serde_json::json!({ "count": input.count }),
    )
    .await
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorStatus {
    pub connected: bool,
    #[serde(flatten)]
    pub engine: EngineStatus,
    pub chats: Vec<MonitoredChat>,
    pub counts: MediaCounts,
    pub used_bytes: i64,
    pub quota_bytes: u64,
}

#[tauri::command]
pub async fn telegram_monitor_status(state: State<'_, AppState>) -> AppResult<MonitorStatus> {
    // Reads only: never triggers a reconnect.
    let account = state.telegram.active().await.map(|(id, _)| id);
    let (chats, counts) = match account {
        Some(id) => (
            store::monitored_chats(&state.db, id).await?,
            store::counts(&state.db, id).await?,
        ),
        None => Default::default(),
    };
    Ok(MonitorStatus {
        connected: account.is_some(),
        engine: state.monitor.status(),
        chats,
        counts,
        used_bytes: store::used_bytes(&state.db).await?,
        quota_bytes: state.monitor.quota_bytes(),
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListMediaInput {
    pub chat_id: Option<String>,
    pub status: Option<String>,
    pub limit: u32,
    pub offset: u32,
}

#[derive(Debug, Serialize)]
pub struct MediaPage {
    pub items: Vec<MediaItem>,
    pub total: i64,
}

#[tauri::command]
pub async fn telegram_list_media(
    state: State<'_, AppState>,
    query: ListMediaInput,
) -> AppResult<MediaPage> {
    let chat_id = query.chat_id.as_deref().map(parse_chat_id).transpose()?;
    let Some((account, _)) = state.telegram.active().await else {
        return Ok(MediaPage {
            items: Vec::new(),
            total: 0,
        });
    };
    let (items, total) = store::list_media(
        &state.db,
        account,
        chat_id,
        query.status.as_deref(),
        query.limit,
        query.offset,
    )
    .await?;
    Ok(MediaPage { items, total })
}

#[tauri::command]
pub async fn telegram_retry_failed_media(state: State<'_, AppState>) -> AppResult<u64> {
    let (account, _) =
        state
            .monitor
            .session()
            .await
            .ok_or(crate::telegram::TelegramError::WrongStep(
                "chưa đăng nhập Telegram",
            ))?;
    let count = state
        .jobs
        .retry_failed(Some(Category::Download), Some(&account.to_string()))
        .await?;
    audit_chat(
        &state,
        "telegram.media_retry",
        "telegram",
        serde_json::json!({ "count": count }),
    )
    .await?;
    Ok(count)
}

#[tauri::command]
pub async fn telegram_set_chat_workflow(
    state: State<'_, AppState>,
    chat_id: String,
    workflow: String,
) -> AppResult<()> {
    if !["media", "packaging"].contains(&workflow.as_str()) {
        return Err(AppError::Validation("Loại xử lý không hợp lệ".into()));
    }
    let account = state
        .telegram
        .active()
        .await
        .map(|(id, _)| id)
        .ok_or_else(|| AppError::Validation("Chưa đăng nhập Telegram".into()))?;
    let _media = crate::commands::upload::UPLOADING.try_lock().map_err(|_| {
        AppError::Validation("Đang upload Media; đợi upload xong trước khi đổi loại group".into())
    })?;
    let _pack = crate::packaging::LOCK.try_lock().map_err(|_| {
        AppError::Validation("Đợi lượt ảnh đóng gói dừng trước khi đổi loại group".into())
    })?;
    let changed = sqlx::query(
        "UPDATE telegram_chats SET workflow=? WHERE account_id=? AND chat_id=? AND monitored=1",
    )
    .bind(&workflow)
    .bind(account)
    .bind(parse_chat_id(&chat_id)?)
    .execute(&state.db)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(AppError::Validation(
            "Bật theo dõi group trước khi chọn loại xử lý".into(),
        ));
    }
    audit_chat(
        &state,
        "telegram.workflow_changed",
        &chat_id,
        serde_json::json!({"workflow":workflow}),
    )
    .await?;
    if workflow == "packaging" {
        crate::packaging::request(&state.db).await?;
        state.jobs.wake();
    }
    Ok(())
}
