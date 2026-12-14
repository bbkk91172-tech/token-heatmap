pub mod alerts;
pub mod autostart;
pub mod collectors;
pub mod commands;
pub mod database;
pub mod error;
pub mod paths;
pub mod pricing;
pub mod services;
pub mod splash;
pub mod sync_utils;
pub mod tray;
pub mod usage_events;

#[cfg(test)]
mod tests;

use commands::usage::{AppState, CloseToTrayFlag, MainReadySignal, SyncScheduleSignal};
use database::Database;
use splash::{show_startup_error, SplashConfig, SplashScreen};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{Manager, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_window_state::{StateFlags, WindowExt};
use tray::TrayState;

async fn build_hidden_main(handle: &tauri::AppHandle) -> Result<tauri::WebviewWindow, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let app = handle.clone();
    handle
        .run_on_main_thread(move || {
            let result = (|| {
                let cfg = app
                    .config()
                    .app
                    .windows
                    .iter()
                    .find(|w| w.label == "main")
                    .ok_or_else(|| "配置中缺少 main 主窗口定义".to_string())?;
                let window = WebviewWindowBuilder::from_config(&app, cfg)
                    .map_err(|e| format!("构造主窗口失败：{e}"))?
                    .visible(false)
                    .build()
                    .map_err(|e| format!("创建主窗口失败：{e}"))?;
                let _ = window.restore_state(StateFlags::SIZE | StateFlags::POSITION);
                Ok(window)
            })();
            let _ = tx.send(result);
        })
        .map_err(|e| format!("无法调度主窗口创建：{e}"))?;
    rx.await.map_err(|_| "主窗口创建通道意外中断".to_string())?
}

fn spawn_background_pricing_sync(app: tauri::AppHandle, db: Arc<Database>) {
    tauri::async_runtime::spawn(async move {
        let db_check = db.clone();
        let stale = tokio::task::spawn_blocking(move || {
            services::litellm_pricing::is_pricing_stale(&db_check)
        })
        .await
        .unwrap_or(false);
        if !stale {
            return;
        }
        match services::litellm_pricing::sync_litellm_pricing(db.clone()).await {
            Ok(_) => {
                let _ = tokio::task::spawn_blocking(move || {
                    tray::refresh_tray_and_alerts(&app, &db);
                })
                .await;
            }
            Err(err) => {
                log::warn!(
                    "[LITELLM-PRICING] Background sync failed (keeping local pricing): {err}"
                );
            }
        }
    });
}

fn spawn_background_session_sync(
    app: tauri::AppHandle,
    db: Arc<Database>,
    schedule_signal: SyncScheduleSignal,
) {
    // Sync official API pricing from LiteLLM asynchronously in the background if stale.
    spawn_background_pricing_sync(app.clone(), db.clone());

    tauri::async_runtime::spawn(async move {
        // Brief delay so the revealed main UI remains completely smooth before first scan.
        tokio::time::sleep(Duration::from_millis(500)).await;
        {
            let _guard = collectors::session_sync_mutex().lock().await;
            let db_for_task = db.clone();
            let app_for_task = app.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let result = collectors::sync_all_unlocked(&db_for_task);
                log::info!(
                    "[AUTO-SYNC] Initial sync done: imported={}, skipped={}, scanned={}, errors={}",
                    result.imported,
                    result.skipped,
                    result.files_scanned,
                    result.errors.len()
                );
                if let Err(e) = db_for_task.rollup_and_prune(30) {
                    log::warn!("[AUTO-SYNC] Initial rollup_and_prune(30) failed: {e}");
                }
                usage_events::notify_log_recorded();
                tray::refresh_tray_and_alerts(&app_for_task, &db_for_task);
            })
            .await;
        }

        loop {
            let interval_sec = services::settings::get_app_settings(&db)
                .map(|s| s.auto_sync_interval_sec)
                .unwrap_or(services::settings::DEFAULT_AUTO_SYNC_INTERVAL_SEC)
                .clamp(
                    services::settings::MIN_AUTO_SYNC_INTERVAL_SEC,
                    services::settings::MAX_AUTO_SYNC_INTERVAL_SEC,
                );

            let rescheduled = tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(interval_sec)) => false,
                _ = schedule_signal.notified() => true,
            };
            if rescheduled {
                continue;
            }

            // Refresh LiteLLM official API pricing if more than 24h have elapsed.
            spawn_background_pricing_sync(app.clone(), db.clone());

            let _guard = collectors::session_sync_mutex().lock().await;
            let db_for_task = db.clone();
            let app_for_task = app.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let result = collectors::sync_all_unlocked(&db_for_task);
                if result.imported > 0 {
                    if let Err(e) = db_for_task.rollup_and_prune(30) {
                        log::warn!("[AUTO-SYNC] Periodic rollup_and_prune(30) failed: {e}");
                    }
                }
                usage_events::notify_log_recorded();
                tray::refresh_tray_and_alerts(&app_for_task, &db_for_task);
            })
            .await;
        }
    });
}

pub fn run() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let main_revealed = Arc::new(AtomicBool::new(false));
    let single_instance_revealed = main_revealed.clone();
    let autostart_launch = autostart::launched_from_autostart();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(
            move |app, _args, _cwd| {
                // Only focus main after startup has finished preparing the window
                if !single_instance_revealed.load(Ordering::Acquire) {
                    return;
                }
                tray::show_main_window(app);
            },
        ))
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            // Defer initial state restore so window-state never shows/maximizes `main`
            // before the crossfade starts.
            tauri_plugin_window_state::Builder::default()
                .skip_initial_state("main")
                .build(),
        )
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                let quitting = app
                    .try_state::<TrayState>()
                    .map(|t| t.should_quit())
                    .unwrap_or(false);
                let close_to_tray = app
                    .try_state::<CloseToTrayFlag>()
                    .map(|f| f.is_enabled())
                    .unwrap_or(false);
                if !quitting && close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(move |app| {
            let started = std::time::Instant::now();
            let mut splash = if autostart_launch {
                None
            } else {
                Some(SplashScreen::start(SplashConfig::default()))
            };
            let main_ready = MainReadySignal::default();
            let sync_schedule = SyncScheduleSignal::default();
            let close_to_tray_flag = CloseToTrayFlag::new(true);
            let (db_tx, db_rx) = tokio::sync::watch::channel(None);
            app.manage(AppState::new(db_rx));
            app.manage(main_ready.clone());
            app.manage(sync_schedule.clone());
            app.manage(close_to_tray_flag.clone());

            match tray::setup_tray(app, main_revealed.clone()) {
                Ok(tray_state) => {
                    app.manage(tray_state);
                }
                Err(err) => {
                    log::warn!("[TRAY] Failed to initialize system tray icon: {err}");
                    close_to_tray_flag.set(false);
                }
            }

            let handle = app.handle().clone();
            usage_events::init(handle.clone());

            tauri::async_runtime::spawn(async move {
                // SQLite and WebView2 can boot independently. Early IPC waits for the
                // same database rather than racing state registration or reading twice.
                let open_db = async move {
                    let db = tokio::task::spawn_blocking(Database::init)
                        .await
                        .map_err(|e| format!("初始化任务中止：{e}"))?
                        .map_err(|e| format!("初始化本地数据库失败：{e}"))?;
                    let db = Arc::new(db);
                    db_tx.send_replace(Some(db.clone()));
                    log::info!(
                        "[STARTUP] database ready at {} ms",
                        started.elapsed().as_millis()
                    );
                    Ok(db)
                };
                let (db, window) = match tokio::try_join!(open_db, build_hidden_main(&handle)) {
                    Ok(pair) => pair,
                    Err(msg) => {
                        drop(splash);
                        log::error!("[STARTUP] {msg}");
                        show_startup_error("Token Heatmap 启动失败", &msg);
                        handle.exit(1);
                        return;
                    }
                };

                // Hydrate close-to-tray preference & populate initial tray tooltip from DB
                let db_for_init = db.clone();
                let handle_for_init = handle.clone();
                let close_to_tray_setting = tokio::task::spawn_blocking(move || {
                    let s = services::settings::get_app_settings(&db_for_init).unwrap_or_default();
                    tray::refresh_tray_summary(&handle_for_init, &db_for_init);
                    s.close_to_tray
                })
                .await
                .unwrap_or(true);

                let tray_available = handle.try_state::<TrayState>().is_some();
                close_to_tray_flag.set(tray_available && close_to_tray_setting);

                // Silent background launch when Windows autostart invokes `--autostart`
                if autostart_launch && tray_available && close_to_tray_setting {
                    log::info!(
                        "[STARTUP] silent autostart into system tray at {} ms",
                        started.elapsed().as_millis()
                    );
                    main_revealed.store(true, Ordering::Release);
                    spawn_background_session_sync(handle.clone(), db, sync_schedule);
                    return;
                }

                // Only a safety net for a lost IPC event, never a minimum delay.
                if tokio::time::timeout(Duration::from_secs(4), main_ready.wait_ready())
                    .await
                    .is_err()
                {
                    log::warn!("[STARTUP] first-render notification timed out");
                }
                log::info!(
                    "[STARTUP] frontend ready at {} ms",
                    started.elapsed().as_millis()
                );
                if let Some(ref mut sp) = splash {
                    sp.wait_for_grid().await;
                }

                let exit_handle = handle.clone();
                let sync_handle = handle.clone();
                if let Err(err) = handle.run_on_main_thread(move || {
                    let reveal_window = window.clone();
                    let reveal_fn = move || {
                        let _ = reveal_window
                            .restore_state(StateFlags::MAXIMIZED | StateFlags::FULLSCREEN);
                        let _ = reveal_window.unminimize();
                        if let Err(err) = reveal_window.show() {
                            show_startup_error("Token Heatmap 启动失败", &err.to_string());
                            exit_handle.exit(1);
                            return;
                        }
                        let _ = reveal_window.set_focus();
                        main_revealed.store(true, Ordering::Release);
                        spawn_background_session_sync(sync_handle, db, sync_schedule);
                    };
                    if let Some(sp) = splash {
                        sp.reveal(&window, reveal_fn);
                    } else {
                        reveal_fn();
                    }
                }) {
                    show_startup_error("Token Heatmap 启动失败", &err.to_string());
                    handle.exit(1);
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::usage::splash_main_ready,
            commands::usage::get_usage_summary,
            commands::usage::get_usage_summary_by_app,
            commands::usage::get_usage_trends,
            commands::usage::get_usage_first_date,
            commands::usage::get_model_stats,
            commands::usage::get_subscriptions,
            commands::usage::save_subscriptions,
            commands::usage::get_subscription_usage,
            commands::usage::sync_session_usage,
            commands::usage::get_session_usage_last_sync,
            commands::usage::detect_ccswitch_db,
            commands::usage::import_ccswitch_db,
            commands::usage::get_app_settings,
            commands::usage::save_app_settings,
            commands::usage::fetch_exchange_rates,
            commands::usage::get_pricing_status,
            commands::usage::sync_litellm_pricing,
            commands::usage::get_autostart_enabled,
            commands::usage::set_autostart_enabled,
            commands::usage::send_test_budget_alert,
            commands::usage::quit_app,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Token Heatmap");
}
