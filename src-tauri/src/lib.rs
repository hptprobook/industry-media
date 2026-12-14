//! Industry Media Automation Desktop — Rust core.
//!
//! Phase 01 (foundation): app data paths, config, SQLite + migrations, structured logging,
//! secure storage abstraction, audit trail and base/health commands.
//! Phase 02: Industry HTTPS client (`industry`), token session in the OS keychain.
//! Phase 03–04: Telegram login, chat monitoring and media download (`telegram`).
//! Phase 05: persistent job queue (`jobs`).
//! Phase 13: artwork matching suggestions for manual review (`artwork`).

pub mod albums;
pub mod artwork;
pub mod audit;
pub mod commands;
pub mod config;
pub mod core;
pub mod database;
pub mod desktop;
pub mod industry;
pub mod jobs;
pub mod monitoring;
pub mod packaging;
pub mod security;
pub mod storage;
pub mod telegram;
pub mod upload;

use std::sync::Arc;

use tauri::Manager;
use tokio::sync::RwLock;

use crate::core::{AppError, AppResult, AppState};
use crate::security::KeyringSecretStore;
use crate::storage::AppPaths;

/// Parallel media downloads: more mostly earns FLOOD_WAIT.
const DOWNLOAD_CONCURRENCY: usize = 2;

/// Keeps the non-blocking log writer alive for the app lifetime.
struct LogGuard(#[allow(dead_code)] Option<tracing_appender::non_blocking::WorkerGuard>);

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if !args.iter().any(|arg| arg == "--background") {
                desktop::show_main(app);
            }
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--background"]),
        ))
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                desktop::close_requested(window, api);
            }
        })
        .setup(|app| {
            setup(app).map_err(|e| {
                eprintln!("startup failed: {e:?}");
                Box::new(e) as Box<dyn std::error::Error>
            })
        })
        .invoke_handler(tauri::generate_handler![
            desktop::desktop_get_settings,
            desktop::desktop_update_settings,
            commands::health_check,
            commands::get_system_info,
            commands::get_app_paths,
            commands::get_config,
            commands::update_config,
            commands::list_audit_events,
            commands::check_secure_storage,
            commands::industry_test_connection,
            commands::industry_login,
            commands::industry_logout,
            commands::industry_get_session,
            commands::industry_list_pending_media,
            commands::industry_find_media_by_barcode,
            commands::telegram_get_status,
            commands::telegram_restore,
            commands::telegram_save_credentials,
            commands::telegram_clear_credentials,
            commands::telegram_request_code,
            commands::telegram_submit_code,
            commands::telegram_submit_password,
            commands::telegram_cancel_login,
            commands::telegram_logout,
            commands::telegram_list_chats,
            commands::telegram_set_chat_monitored,
            commands::telegram_sync_history,
            commands::telegram_monitor_status,
            commands::telegram_list_media,
            commands::telegram_retry_failed_media,
            commands::jobs_overview,
            commands::jobs_list,
            commands::jobs_cancel,
            commands::jobs_retry,
            commands::jobs_retry_failed,
            commands::jobs_set_paused,
            commands::ai_list_models,
            commands::ai_test,
            commands::artwork_overview,
            commands::artwork_sync,
            commands::artwork_add_order,
            commands::artwork_remove_order,
            commands::artwork_orders,
            commands::artwork_confirm,
            commands::artwork_confirm_all,
            commands::artwork_reject,
            commands::artwork_restore_rejected,
            commands::library_list,
            commands::library_import,
            commands::library_ids,
            commands::library_thumbnail,
            commands::library_video,
            commands::album_list,
            commands::supplement_check,
            commands::supplement_upload,
            commands::album_assign,
            commands::album_unassign,
            commands::upload_order,
            commands::upload_cancel,
            commands::upload_check,
            commands::order_media,
            commands::resend_approval,
            commands::library_delete,
            commands::packaging_list,
            commands::packaging_scan,
            commands::packaging_set_step,
            commands::packaging_upload,
            commands::packaging_set_ignored,
            commands::packaging_read_region,
            commands::telegram_set_chat_workflow,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Industry Media desktop application")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen {
                has_visible_windows: false,
                ..
            } = &event
            {
                desktop::show_main(app);
            }
            if let tauri::RunEvent::Exit = event {
                let state = app.state::<AppState>();
                let (jobs, telegram) = (state.jobs.clone(), state.telegram.clone());
                tauri::async_runtime::block_on(async move {
                    // Running jobs are returned to the queue before the connection closes.
                    jobs.shutdown().await;
                    telegram.shutdown().await;
                });
            }
        });
}

fn setup(app: &mut tauri::App) -> AppResult<()> {
    let resolver = app.path();
    let to_err = |e: tauri::Error| AppError::Internal(format!("cannot resolve app dir: {e}"));
    let paths = AppPaths::from_roots(
        resolver.app_data_dir().map_err(to_err)?,
        resolver.app_cache_dir().map_err(to_err)?,
        resolver.app_log_dir().map_err(to_err)?,
    );
    paths.ensure_all()?;
    // Left by builds that read barcodes: copies of pictures with the codes outlined.
    let evidence = paths.data_dir.join("evidence");
    let _ = std::fs::remove_dir_all(evidence.join("recognition"));
    let _ = std::fs::remove_dir(evidence); // only succeeds when empty

    let config = config::store::load_or_init(&paths.config_file)?;
    let guard = monitoring::logging::init(&paths.logs_dir, config.log_level.as_filter());
    app.manage(LogGuard(guard));

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        data_dir = %paths.data_dir.display(),
        "starting"
    );

    let db = tauri::async_runtime::block_on(database::open(&paths.database_file))?;
    match resolver.resource_dir() {
        Ok(dir) => artwork::ocr::set_model_dir(&dir),
        Err(error) => tracing::warn!(%error, "cannot locate the installed resources"),
    }
    if let Err(error) = tauri::async_runtime::block_on(artwork::ocr::forget_text_of_older_engine(
        &db,
        &paths.data_dir,
    )) {
        tracing::warn!(%error, "cannot forget text read by an older OCR engine");
    }
    tauri::async_runtime::block_on(artwork::ai::set_active(&db, config.active_ai_model()))?;
    tauri::async_runtime::block_on(audit::record(
        &db,
        audit::Actor::System,
        "app.started",
        None,
        Some(&serde_json::json!({ "version": env!("CARGO_PKG_VERSION") })),
    ))?;

    let service = app.config().identifier.clone();
    let secrets: Arc<KeyringSecretStore> = Arc::new(KeyringSecretStore::new(service));
    let telegram = Arc::new(telegram::TelegramService::new(
        paths.sessions_dir.join("telegram.session"),
        secrets.clone(),
        Arc::new(telegram::GrammersFactory),
    ));
    // Restore a stored session in the background. Skipped when there is none, so a fresh install
    // never touches the keychain or the network at startup.
    if telegram.has_stored_session() {
        let t = telegram.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = t.restore().await {
                tracing::warn!(code = e.code(), "telegram restore failed");
            }
        });
    }
    let queue_signal = Arc::new(tokio::sync::Notify::new());
    let monitor = Arc::new(telegram::MediaMonitor::new(
        db.clone(),
        telegram.clone(),
        paths.media_original_dir.clone(),
        config.disk_quota_mb,
        queue_signal.clone(),
    ));
    let mut jobs = jobs::JobEngine::new(db.clone(), queue_signal);
    jobs.register(
        Arc::new(telegram::DownloadHandler::new(monitor.clone())),
        DOWNLOAD_CONCURRENCY,
    );
    jobs.register(
        Arc::new(jobs::cleanup::CleanupHandler {
            db: db.clone(),
            config_file: paths.config_file.clone(),
            media_dir: paths.media_original_dir.clone(),
        }),
        1,
    );
    let http = Arc::new(industry::HttpTransport::new()?);
    let embedding = Arc::new(artwork::service::LocalFeatures::new());
    let fetcher = artwork::fetch::HttpFetcher::new()
        .map_err(|e| AppError::Internal(format!("cannot create HTTP client: {e}")))?;
    jobs.register(
        Arc::new(artwork::sync::ArtworkSyncHandler {
            db: db.clone(),
            config_file: paths.config_file.clone(),
            cache_dir: paths.artwork_cache_dir.clone(),
            media_dir: paths.media_original_dir.clone(),
            secrets: secrets.clone(),
            http: http.clone(),
            fetcher: Arc::new(fetcher),
            embedding: embedding.clone(),
            reader: Arc::new(artwork::ocr::SystemTextReader),
            app: app.handle().clone(),
        }),
        1,
    );
    jobs.register(
        Arc::new(packaging::Handler {
            app: app.handle().clone(),
            config_file: paths.config_file.clone(),
            db: db.clone(),
        }),
        1,
    );
    let jobs = Arc::new(jobs);
    let (m, j) = (monitor.clone(), jobs.clone());
    let cleanup_cache = paths.artwork_cache_dir.clone();
    let queue_refresh = artwork::refresh::QueueRefresh {
        db: db.clone(),
        config_file: paths.config_file.clone(),
        secrets: secrets.clone(),
        http: http.clone(),
        jobs: jobs.clone(),
    };
    app.manage(AppState {
        monitor,
        jobs,
        paths,
        db,
        config: RwLock::new(config),
        secrets,
        telegram,
        http,
        started_at: std::time::Instant::now(),
    });
    desktop::setup(app.handle(), &app.state::<AppState>().paths.data_dir);
    tauri::async_runtime::spawn(async move {
        let started = async {
            m.prepare().await?;
            j.start().await?;
            m.clone().start();
            telegram::liked_cleanup::start(m, cleanup_cache, queue_refresh);
            AppResult::Ok(())
        };
        if let Err(e) = started.await {
            tracing::error!(code = e.code(), "background workers did not start");
        }
    });
    Ok(())
}
