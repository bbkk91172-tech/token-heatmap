pub mod collectors;
pub mod commands;
pub mod database;
pub mod error;
pub mod paths;
pub mod pricing;
pub mod services;
pub mod splash;
pub mod sync_utils;
pub mod usage_events;

#[cfg(test)]
mod tests;

use commands::usage::{AppState, MainReadySignal, SyncScheduleSignal};
use database::Database;
use splash::{show_startup_error, SplashConfig, SplashScreen};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{Manager, WebviewWindowBuilder};
use tauri_plugin_window_state::{StateFlags, WindowExt};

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

fn spawn_background_pricing_sync(db: Arc<Database>) {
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
        if let Err(err) = services::litellm_pricing::sync_litellm_pricing(db).await {
            log::warn!("[LITELLM-PRICING] Background sync failed (keeping local pricing): {err}");
        }
    });
}

fn spawn_background_session_sync(db: Arc<Database>, schedule_signal: SyncScheduleSignal) {
    // Sync official API pricing from LiteLLM asynchronously in the background if stale.
    spawn_background_pricing_sync(db.clone());

    tauri::async_runtime::spawn(async move {
        // Brief delay so the revealed main UI remains completely smooth before first scan.
        tokio::time::sleep(Duration::from_millis(500)).await;
        {
            let _guard = collectors::session_sync_mutex().lock().await;
            let db_for_task = db.clone();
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
            spawn_background_pricing_sync(db.clone());

            let _guard = collectors::session_sync_mutex().lock().await;
            let db_for_task = db.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let result = collectors::sync_all_unlocked(&db_for_task);
                if result.imported > 0 {
                    if let Err(e) = db_for_task.rollup_and_prune(30) {
                        log::warn!("[AUTO-SYNC] Periodic rollup_and_prune(30) failed: {e}");
                    }
                }
                usage_events::notify_log_recorded();
            })
            .await;
        }
    });
}

pub fn run() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let main_revealed = Arc::new(AtomicBool::new(false));
    let single_instance_revealed = main_revealed.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(
            move |app, _args, _cwd| {
                // Only focus main after the startup splash has finished revealing it
                if !single_instance_revealed.load(Ordering::Acquire) {
                    return;
                }
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.unminimize();
                    let _ = window.show();
                    let _ = window.set_focus();
                }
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
        .setup(move |app| {
            let started = std::time::Instant::now();
            let mut splash = SplashScreen::start(SplashConfig::default());
            let main_ready = MainReadySignal::default();
            let sync_schedule = SyncScheduleSignal::default();
            let (db_tx, db_rx) = tokio::sync::watch::channel(None);
            app.manage(AppState::new(db_rx));
            app.manage(main_ready.clone());
            app.manage(sync_schedule.clone());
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
                splash.wait_for_grid().await;

                let exit_handle = handle.clone();
                if let Err(err) = handle.run_on_main_thread(move || {
                    splash.reveal(&window, || {
                        let _ =
                            window.restore_state(StateFlags::MAXIMIZED | StateFlags::FULLSCREEN);
                        let _ = window.unminimize();
                        if let Err(err) = window.show() {
                            show_startup_error("Token Heatmap 启动失败", &err.to_string());
                            exit_handle.exit(1);
                            return;
                        }
                        let _ = window.set_focus();
                        main_revealed.store(true, Ordering::Release);
                        spawn_background_session_sync(db, sync_schedule);
                    });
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
            commands::usage::sync_session_usage,
            commands::usage::get_session_usage_last_sync,
            commands::usage::detect_ccswitch_db,
            commands::usage::import_ccswitch_db,
            commands::usage::get_app_settings,
            commands::usage::save_app_settings,
            commands::usage::fetch_exchange_rates,
            commands::usage::get_pricing_status,
            commands::usage::sync_litellm_pricing,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Token Heatmap");
}
