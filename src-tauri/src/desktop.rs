//! Window lifetime and login startup. Workers live in Rust and keep running while the window hides.
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};

use serde::{Deserialize, Serialize};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager,
};
use tauri_plugin_autostart::ManagerExt;

use crate::core::{AppError, AppResult};

#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DesktopSettings {
    pub run_in_background: bool,
    pub launch_at_login: bool,
}

pub struct DesktopState {
    run_in_background: AtomicBool,
    tray_ready: bool,
    path: PathBuf,
    update: Mutex<()>,
}

fn platform_error(error: impl std::fmt::Display) -> AppError {
    AppError::Config(format!("Không cập nhật được khởi động cùng máy: {error}"))
}

pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if let Err(error) = window
            .unminimize()
            .and_then(|_| window.show())
            .and_then(|_| window.set_focus())
        {
            tracing::warn!(%error, "cannot show main window");
        }
    }
}

fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "desktop-show", "Mở Industry Media", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "desktop-quit", "Thoát hẳn", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    let mut tray = TrayIconBuilder::with_id("industry-media")
        .tooltip("Industry Media")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "desktop-show" => show_main(app),
            "desktop-quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

fn hide_on_close(background: bool, tray_ready: bool) -> bool {
    background && tray_ready
}

fn start_hidden(
    background: bool,
    tray_ready: bool,
    args: impl IntoIterator<Item = String>,
) -> bool {
    hide_on_close(background, tray_ready) && args.into_iter().any(|arg| arg == "--background")
}

pub fn setup(app: &AppHandle, data_dir: &Path) {
    let path = data_dir.join("desktop.json");
    let saved = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<DesktopSettings>(&bytes).unwrap_or_else(|error| {
            tracing::warn!(%error, "invalid desktop settings; using defaults");
            DesktopSettings::default()
        }),
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(%error, "cannot read desktop settings");
            }
            DesktopSettings::default()
        }
    };
    let tray_ready = match create_tray(app) {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(%error, "tray unavailable; keeping the main window accessible");
            false
        }
    };
    app.manage(DesktopState {
        run_in_background: AtomicBool::new(saved.run_in_background),
        tray_ready,
        path,
        update: Mutex::new(()),
    });
    if !start_hidden(saved.run_in_background, tray_ready, std::env::args()) {
        show_main(app);
    }
}

pub fn close_requested(window: &tauri::Window, api: &tauri::CloseRequestApi) {
    if window.label() != "main" {
        return;
    }
    if let Some(state) = window.app_handle().try_state::<DesktopState>() {
        if hide_on_close(
            state.run_in_background.load(Ordering::Acquire),
            state.tray_ready,
        ) {
            match window.hide() {
                Ok(()) => api.prevent_close(),
                Err(error) => tracing::warn!(%error, "cannot hide window; allowing close"),
            }
        }
    }
}

fn save_settings(
    path: &Path,
    settings: &DesktopSettings,
    old_login: bool,
    mut set_login: impl FnMut(bool) -> AppResult<()>,
) -> AppResult<()> {
    let changed = settings.launch_at_login != old_login;
    if changed {
        set_login(settings.launch_at_login)?;
    }
    let save = || -> AppResult<()> {
        let bytes =
            serde_json::to_vec_pretty(settings).map_err(|e| AppError::Internal(e.to_string()))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    };
    if let Err(error) = save() {
        if changed {
            if let Err(rollback) = set_login(old_login) {
                return Err(AppError::Config(format!(
                    "{error}; không khôi phục được login item: {rollback}"
                )));
            }
        }
        return Err(error);
    }
    Ok(())
}

#[tauri::command]
pub async fn desktop_get_settings(app: AppHandle) -> AppResult<DesktopSettings> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<DesktopState>();
        let _guard = state
            .update
            .lock()
            .map_err(|_| AppError::Internal("desktop settings lock".into()))?;
        Ok(DesktopSettings {
            run_in_background: state.run_in_background.load(Ordering::Acquire),
            launch_at_login: app.autolaunch().is_enabled().map_err(platform_error)?,
        })
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))?
}

#[tauri::command]
pub async fn desktop_update_settings(
    app: AppHandle,
    settings: DesktopSettings,
) -> AppResult<DesktopSettings> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<DesktopState>();
        let _guard = state
            .update
            .lock()
            .map_err(|_| AppError::Internal("desktop settings lock".into()))?;
        if settings.run_in_background && !state.tray_ready {
            return Err(AppError::Config(
                "Không tạo được biểu tượng tray/menu bar. Khởi động lại app rồi thử lại.".into(),
            ));
        }
        let manager = app.autolaunch();
        let old_login = manager.is_enabled().map_err(platform_error)?;
        save_settings(&state.path, &settings, old_login, |enabled| {
            if enabled {
                manager.enable()
            } else {
                manager.disable()
            }
            .map_err(platform_error)
        })?;
        state
            .run_in_background
            .store(settings.run_in_background, Ordering::Release);
        Ok(settings)
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_policy_preserves_access_and_only_hides_login_startups() {
        assert!(!hide_on_close(false, true));
        assert!(!hide_on_close(true, false));
        assert!(hide_on_close(true, true));
        assert!(!start_hidden(true, true, vec!["app".into()]));
        assert!(start_hidden(
            true,
            true,
            vec!["app".into(), "--background".into()]
        ));
        assert!(!start_hidden(false, true, vec!["--background".into()]));
        assert!(!start_hidden(true, false, vec!["--background".into()]));
        assert_eq!(
            serde_json::from_str::<DesktopSettings>("{}").unwrap(),
            DesktopSettings::default()
        );
    }

    #[test]
    fn persists_preferences_and_rolls_back_login_when_disk_write_fails() {
        let dir = tempfile::tempdir().unwrap();
        let settings = DesktopSettings {
            run_in_background: true,
            launch_at_login: true,
        };
        let mut calls = Vec::new();
        let path = dir.path().join("desktop.json");
        save_settings(&path, &settings, false, |v| {
            calls.push(v);
            Ok(())
        })
        .unwrap();
        assert_eq!(calls, [true]);
        assert_eq!(
            serde_json::from_slice::<DesktopSettings>(&std::fs::read(&path).unwrap()).unwrap(),
            settings
        );
        calls.clear();
        assert!(save_settings(
            &dir.path().join("missing/desktop.json"),
            &settings,
            false,
            |v| {
                calls.push(v);
                Ok(())
            }
        )
        .is_err());
        assert_eq!(calls, [true, false]);
        assert!(
            save_settings(&path, &DesktopSettings::default(), true, |_| Err(
                AppError::Config("denied".into())
            ))
            .is_err()
        );
        assert_eq!(
            serde_json::from_slice::<DesktopSettings>(&std::fs::read(&path).unwrap()).unwrap(),
            settings
        );
    }
}
