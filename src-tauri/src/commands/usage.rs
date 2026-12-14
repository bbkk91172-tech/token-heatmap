//! Tauri IPC commands for Token Heatmap.

use crate::alerts;
use crate::autostart;
use crate::collectors::{
    last_sync_completed_at, session_sync_mutex, sync_all_unlocked, SessionSyncResult,
};
use crate::database::Database;
use crate::services::exchange_rate::{self, ExchangeRateInfo};
use crate::services::import_ccswitch::{self, CcSwitchDbInfo, CcSwitchImportResult};
use crate::services::litellm_pricing::{self, LiteLlmPricingStatus};
use crate::services::settings::{self, AppSettings};
use crate::services::usage_stats::subscriptions::{Subscription, SubscriptionDay};
use crate::services::usage_stats::{DailyStats, ModelStats, UsageSummary, UsageSummaryByApp};
use crate::tray::{self, TrayState};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Notify;

pub struct AppState {
    database: tokio::sync::watch::Receiver<Option<Arc<Database>>>,
}

impl AppState {
    pub fn new(database: tokio::sync::watch::Receiver<Option<Arc<Database>>>) -> Self {
        Self { database }
    }

    pub async fn db_public(&self) -> Result<Arc<Database>, String> {
        self.db().await
    }

    async fn db(&self) -> Result<Arc<Database>, String> {
        let mut rx = self.database.clone();
        let ready = rx
            .wait_for(Option::is_some)
            .await
            .map_err(|_| "数据库初始化中断".to_string())?;
        ready.clone().ok_or_else(|| "数据库不可用".to_string())
    }
}

/// Lock-free cached flag for `close_to_tray` read synchronously in `WindowEvent::CloseRequested`.
#[derive(Clone)]
pub struct CloseToTrayFlag {
    enabled: Arc<AtomicBool>,
}

impl CloseToTrayFlag {
    pub fn new(initial: bool) -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(initial)),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    pub fn set(&self, value: bool) {
        self.enabled.store(value, Ordering::Release);
    }
}

/// One-shot readiness signal fired by the React frontend once the hidden main window
/// has mounted and hydrated its initial view.
#[derive(Clone, Default)]
pub struct MainReadySignal {
    ready: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl MainReadySignal {
    pub fn mark_ready(&self) {
        if !self.ready.swap(true, Ordering::AcqRel) {
            self.notify.notify_waiters();
        }
    }

    pub async fn wait_ready(&self) {
        if self.ready.load(Ordering::Acquire) {
            return;
        }
        let notified = self.notify.notified();
        if self.ready.load(Ordering::Acquire) {
            return;
        }
        notified.await;
    }
}

/// Signal used to immediately reschedule the background session-sync loop
/// whenever the user updates `auto_sync_interval_sec`.
#[derive(Clone, Default)]
pub struct SyncScheduleSignal {
    notify: Arc<Notify>,
}

impl SyncScheduleSignal {
    pub fn notify(&self) {
        self.notify.notify_waiters();
    }

    pub async fn notified(&self) {
        self.notify.notified().await;
    }
}

#[tauri::command]
pub fn splash_main_ready(signal: State<'_, MainReadySignal>) {
    signal.mark_ready();
}

#[tauri::command]
pub async fn get_usage_summary(
    state: State<'_, AppState>,
    start_date: Option<i64>,
    end_date: Option<i64>,
    app_type: Option<String>,
    model: Option<String>,
) -> Result<UsageSummary, String> {
    let db = state.db().await?;
    tokio::task::spawn_blocking(move || {
        db.get_usage_summary(start_date, end_date, app_type.as_deref(), model.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_usage_summary_by_app(
    state: State<'_, AppState>,
    start_date: Option<i64>,
    end_date: Option<i64>,
    model: Option<String>,
) -> Result<Vec<UsageSummaryByApp>, String> {
    let db = state.db().await?;
    tokio::task::spawn_blocking(move || {
        db.get_usage_summary_by_app(start_date, end_date, model.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_usage_trends(
    state: State<'_, AppState>,
    start_date: Option<i64>,
    end_date: Option<i64>,
    app_type: Option<String>,
    model: Option<String>,
    bucket_seconds: Option<i64>,
) -> Result<Vec<DailyStats>, String> {
    let db = state.db().await?;
    tokio::task::spawn_blocking(move || {
        db.get_usage_trends_with_bucket(
            start_date,
            end_date,
            app_type.as_deref(),
            model.as_deref(),
            bucket_seconds,
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_usage_first_date(
    state: State<'_, AppState>,
    app_type: Option<String>,
    model: Option<String>,
) -> Result<Option<String>, String> {
    let db = state.db().await?;
    tokio::task::spawn_blocking(move || {
        db.get_usage_first_date(app_type.as_deref(), model.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_model_stats(
    state: State<'_, AppState>,
    start_date: Option<i64>,
    end_date: Option<i64>,
    app_type: Option<String>,
    model: Option<String>,
) -> Result<Vec<ModelStats>, String> {
    let db = state.db().await?;
    tokio::task::spawn_blocking(move || {
        db.get_model_stats(start_date, end_date, app_type.as_deref(), model.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_subscriptions(state: State<'_, AppState>) -> Result<Vec<Subscription>, String> {
    let db = state.db().await?;
    tokio::task::spawn_blocking(move || db.subscriptions().map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn save_subscriptions(
    state: State<'_, AppState>,
    subscriptions: Vec<Subscription>,
) -> Result<(), String> {
    let db = state.db().await?;
    tokio::task::spawn_blocking(move || {
        db.save_subscriptions(&subscriptions)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_subscription_usage(
    state: State<'_, AppState>,
) -> Result<Vec<SubscriptionDay>, String> {
    let db = state.db().await?;
    tokio::task::spawn_blocking(move || db.subscription_usage().map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn sync_session_usage(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SessionSyncResult, String> {
    let _guard = session_sync_mutex().lock().await;
    let db = state.db().await?;
    tokio::task::spawn_blocking(move || {
        let result = sync_all_unlocked(&db);
        if result.imported > 0 {
            if let Err(e) = db.rollup_and_prune(30) {
                log::warn!("[SYNC] rollup_and_prune(30) failed: {e}");
            }
            crate::usage_events::notify_log_recorded();
        }
        tray::refresh_tray_and_alerts(&app, &db);
        result
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_session_usage_last_sync() -> Result<Option<i64>, String> {
    Ok(last_sync_completed_at())
}

#[tauri::command]
pub async fn detect_ccswitch_db() -> Result<CcSwitchDbInfo, String> {
    tokio::task::spawn_blocking(import_ccswitch::detect_ccswitch_db)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn import_ccswitch_db(
    app: AppHandle,
    state: State<'_, AppState>,
    db_path: Option<String>,
) -> Result<CcSwitchImportResult, String> {
    let _guard = session_sync_mutex().lock().await;
    let db = state.db().await?;
    tokio::task::spawn_blocking(move || {
        let result = import_ccswitch::import_ccswitch_db(&db, db_path).map_err(|e| e.to_string())?;
        tray::refresh_tray_summary(&app, &db);
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_app_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    let db = state.db().await?;
    tokio::task::spawn_blocking(move || settings::get_app_settings(&db).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn save_app_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    schedule: State<'_, SyncScheduleSignal>,
    close_to_tray: State<'_, CloseToTrayFlag>,
    settings: AppSettings,
) -> Result<(), String> {
    let db = state.db().await?;
    let schedule_signal = schedule.inner().clone();
    let close_flag = close_to_tray.inner().clone();
    tokio::task::spawn_blocking(move || {
        let sanitized = settings.sanitize();
        let tray_available = app.try_state::<TrayState>().is_some();
        close_flag.set(tray_available && sanitized.close_to_tray);
        settings::save_app_settings(&db, sanitized).map_err(|e| e.to_string())?;
        tray::refresh_tray_and_alerts(&app, &db);
        Ok::<(), String>(())
    })
    .await
    .map_err(|e| e.to_string())??;
    schedule_signal.notify();
    Ok(())
}

#[tauri::command]
pub async fn fetch_exchange_rates(state: State<'_, AppState>) -> Result<ExchangeRateInfo, String> {
    let db = state.db().await?;
    Ok(exchange_rate::fetch_exchange_rates(&db).await)
}

#[tauri::command]
pub async fn get_pricing_status(
    state: State<'_, AppState>,
) -> Result<LiteLlmPricingStatus, String> {
    let db = state.db().await?;
    tokio::task::spawn_blocking(move || litellm_pricing::get_pricing_status(&db))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn sync_litellm_pricing(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<LiteLlmPricingStatus, String> {
    let db = state.db().await?;
    let status = litellm_pricing::sync_litellm_pricing(db.clone()).await?;
    let app_handle = app.clone();
    let _ = tokio::task::spawn_blocking(move || {
        tray::refresh_tray_and_alerts(&app_handle, &db);
    })
    .await;
    Ok(status)
}

#[tauri::command]
pub async fn get_autostart_enabled() -> Result<bool, String> {
    tokio::task::spawn_blocking(autostart::is_autostart_enabled)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn set_autostart_enabled(enabled: bool) -> Result<bool, String> {
    tokio::task::spawn_blocking(move || autostart::set_autostart_enabled(enabled))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn send_test_budget_alert(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let db = state.db().await?;
    tokio::task::spawn_blocking(move || {
        let app_settings = settings::get_app_settings(&db).unwrap_or_default();
        let limit_text = alerts::format_money_amount(
            app_settings.daily_budget_amount,
            &app_settings.daily_budget_currency,
        );
        let message = format!(
            "测试提醒：当日 AI 用量超过 {} 时，系统将通过通知中心提示你。",
            limit_text
        );
        let payload = alerts::BudgetAlertPayload {
            message: message.clone(),
            today_cost: 0.0,
            limit: app_settings.daily_budget_amount,
            currency: app_settings.daily_budget_currency,
        };
        let _ = app.emit(alerts::EVENT_BUDGET_ALERT, &payload);
        alerts::send_windows_notification("Token Heatmap · 每日消费提醒（测试）", &message);
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    if let Some(tray_state) = app.try_state::<TrayState>() {
        tray_state.request_quit();
    }
    app.exit(0);
}
