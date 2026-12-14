//! System tray icon with live today usage tooltip, quick actions, and close-to-tray support.

use crate::alerts;
use crate::database::Database;
use crate::services::settings;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

pub const TRAY_ID: &str = "main-tray";
const MENU_SUMMARY: &str = "tray_summary";
const MENU_SHOW: &str = "tray_show";
const MENU_SYNC: &str = "tray_sync";
const MENU_QUIT: &str = "tray_quit";

/// Shared system tray state managed by Tauri.
pub struct TrayState {
    summary_item: MenuItem<Wry>,
    allow_quit: Arc<AtomicBool>,
}

impl TrayState {
    pub fn should_quit(&self) -> bool {
        self.allow_quit.load(Ordering::Acquire)
    }

    pub fn request_quit(&self) {
        self.allow_quit.store(true, Ordering::Release);
    }

    pub fn update_summary_text(&self, text: &str) {
        let _ = self.summary_item.set_text(text);
    }
}

pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Build and register the native system tray icon and context menu.
pub fn setup_tray(
    app: &tauri::App,
    main_revealed: Arc<AtomicBool>,
) -> Result<TrayState, Box<dyn std::error::Error>> {
    let summary_item = MenuItem::with_id(app, MENU_SUMMARY, "今日：统计中...", false, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let show_item = MenuItem::with_id(app, MENU_SHOW, "显示主窗口", true, None::<&str>)?;
    let sync_item = MenuItem::with_id(app, MENU_SYNC, "立即同步", true, None::<&str>)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, MENU_QUIT, "退出 Token Heatmap", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &summary_item,
            &sep1,
            &show_item,
            &sync_item,
            &sep2,
            &quit_item,
        ],
    )?;

    let allow_quit = Arc::new(AtomicBool::new(false));
    let quit_flag_menu = allow_quit.clone();
    let revealed_click = main_revealed.clone();
    let revealed_menu = main_revealed;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("Token Heatmap\n正在加载今日用量...")
        .show_menu_on_left_click(false)
        .on_menu_event(move |app_handle, event| match event.id().as_ref() {
            MENU_SHOW => {
                if revealed_menu.load(Ordering::Acquire) {
                    show_main_window(app_handle);
                }
            }
            MENU_SYNC => {
                let handle = app_handle.clone();
                tauri::async_runtime::spawn(async move {
                    let state = handle.state::<crate::commands::usage::AppState>();
                    let Ok(db) = state.db_public().await else {
                        return;
                    };
                    let _guard = crate::collectors::session_sync_mutex().lock().await;
                    let db_task = db.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        let res = crate::collectors::sync_all_unlocked(&db_task);
                        if res.imported > 0 {
                            let _ = db_task.rollup_and_prune(30);
                        }
                        crate::usage_events::notify_log_recorded();
                    })
                    .await;
                    refresh_tray_and_alerts(&handle, &db);
                });
            }
            MENU_QUIT => {
                quit_flag_menu.store(true, Ordering::Release);
                app_handle.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(move |tray, event| {
            let should_show = matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            );
            if should_show && revealed_click.load(Ordering::Acquire) {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;

    Ok(TrayState {
        summary_item,
        allow_quit,
    })
}

/// Refresh the tray hover tooltip and menu summary item with today's live usage.
pub fn refresh_tray_summary(app: &AppHandle, db: &Database) {
    let app_settings = settings::get_app_settings(db).unwrap_or_default();
    let line = match alerts::query_today_summary(db) {
        Some(summary) => alerts::format_today_tray_line(&summary, &app_settings),
        None => "今日：暂无数据".to_string(),
    };
    let tooltip = format!("Token Heatmap\n{line}");

    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(tooltip));
    }
    if let Some(state) = app.try_state::<TrayState>() {
        state.update_summary_text(&line);
    }
}

/// Update tray summary and check daily spending alerts (safe to call from any thread).
pub fn refresh_tray_and_alerts(app: &AppHandle, db: &Database) {
    alerts::check_and_notify_daily_budget(db, app);
    refresh_tray_summary(app, db);
}
