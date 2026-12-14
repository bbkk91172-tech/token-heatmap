//! Today's summary formatting, daily spending threshold checks, and native Windows notifications.

use crate::database::Database;
use crate::services::settings::AppSettings;
use crate::services::usage_stats::UsageSummary;
use chrono::{Local, TimeZone};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

const LAST_ALERT_SETTING_KEY: &str = "daily_budget_last_alert";
pub const EVENT_BUDGET_ALERT: &str = "budget-alert";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetAlertPayload {
    pub message: String,
    pub today_cost: f64,
    pub limit: f64,
    pub currency: String,
}

/// Return `(local_midnight_ts, now_ts, "YYYY-MM-DD")` in the system local timezone.
pub fn today_local_bounds() -> (i64, i64, String) {
    let now = Local::now();
    let date = now.date_naive();
    let start_ts = date
        .and_hms_opt(0, 0, 0)
        .and_then(|naive| Local.from_local_datetime(&naive).earliest())
        .map(|dt| dt.timestamp())
        .unwrap_or_else(|| now.timestamp() - 86_400);
    (start_ts, now.timestamp(), date.format("%Y-%m-%d").to_string())
}

/// Query today's local usage summary (all agents & models).
pub fn query_today_summary(db: &Database) -> Option<UsageSummary> {
    let (start_ts, end_ts, _) = today_local_bounds();
    db.get_usage_summary(Some(start_ts), Some(end_ts), None, None)
        .ok()
}

pub fn format_tokens_compact_zh(tokens: u64) -> String {
    if tokens >= 1_000_000_000 {
        format!("{:.2}B", tokens as f64 / 1_000_000_000.0)
    } else if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}K", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

pub fn convert_usd_to_currency(usd: f64, currency: &str, cny_rate: f64) -> f64 {
    if currency == "USD" {
        usd
    } else {
        usd * cny_rate
    }
}

pub fn format_money_amount(amount: f64, currency: &str) -> String {
    if currency == "USD" {
        format!("${:.2}", amount)
    } else {
        format!("¥{:.2}", amount)
    }
}

/// Build a concise single-line summary for the system tray menu & tooltip.
pub fn format_today_tray_line(summary: &UsageSummary, settings: &AppSettings) -> String {
    if summary.total_requests == 0 {
        return "今日暂无用量记录".to_string();
    }
    let usd: f64 = summary.total_cost.parse().unwrap_or(0.0);
    let display_cost = convert_usd_to_currency(usd, &settings.currency, settings.cny_rate);
    let cost_str = format_money_amount(display_cost, &settings.currency);
    let tokens_str = format_tokens_compact_zh(summary.real_total_tokens);
    let mut line = format!(
        "今日：{} Tokens · {}（{} 次）",
        tokens_str, cost_str, summary.total_requests
    );

    if settings.daily_budget_enabled && settings.daily_budget_amount > 0.0 {
        let budget_cost =
            convert_usd_to_currency(usd, &settings.daily_budget_currency, settings.cny_rate);
        if budget_cost >= settings.daily_budget_amount {
            line.push_str(" [已超日额度]");
        }
    }
    line
}

/// Escape text safely for Windows Toast XML content.
pub fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Send a native Windows toast notification asynchronously without flashing a console window.
#[cfg(windows)]
pub fn send_windows_notification(title: &str, body: &str) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let xml_title = escape_xml(title);
    let xml_body = escape_xml(body);
    let script = format!(
        concat!(
            "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null; ",
            "[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null; ",
            "$xml = New-Object Windows.Data.Xml.Dom.XmlDocument; ",
            "$xml.LoadXml('<toast><visual><binding template=\"ToastGeneric\"><text>{title}</text><text>{body}</text></binding></visual></toast>'); ",
            "$toast = [Windows.UI.Notifications.ToastNotification]::new($xml); ",
            "$notifier = [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Token Heatmap'); ",
            "$notifier.Show($toast);"
        ),
        title = xml_title.replace('\'', "''"),
        body = xml_body.replace('\'', "''"),
    );

    std::thread::spawn(move || {
        let res = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-WindowStyle",
                "Hidden",
                "-Command",
                &script,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        if let Err(err) = res {
            log::warn!("[BUDGET-ALERT] Failed to launch Windows toast notification: {err}");
        }
    });
}

#[cfg(not(windows))]
pub fn send_windows_notification(title: &str, body: &str) {
    log::info!("[BUDGET-ALERT] {title}: {body}");
}

/// Evaluate whether today's spending exceeds the configured daily budget.
/// Returns `Some(payload)` when a new alert should be sent (deduplicated per day & threshold).
pub fn evaluate_daily_budget_alert(
    db: &Database,
    summary: &UsageSummary,
    settings: &AppSettings,
    today_key: &str,
) -> Option<BudgetAlertPayload> {
    if !settings.daily_budget_enabled || settings.daily_budget_amount <= 0.0 {
        return None;
    }
    let usd: f64 = summary.total_cost.parse().unwrap_or(0.0);
    if !usd.is_finite() || usd <= 0.0 {
        return None;
    }

    let today_cost = convert_usd_to_currency(
        usd,
        &settings.daily_budget_currency,
        settings.cny_rate,
    );
    if today_cost < settings.daily_budget_amount {
        return None;
    }

    let alert_key = format!(
        "{}:{:.2}:{}",
        today_key, settings.daily_budget_amount, settings.daily_budget_currency
    );
    if db
        .get_setting(LAST_ALERT_SETTING_KEY)
        .ok()
        .flatten()
        .as_deref()
        == Some(alert_key.as_str())
    {
        return None;
    }

    let _ = db.set_setting(LAST_ALERT_SETTING_KEY, &alert_key);
    let cost_text = format_money_amount(today_cost, &settings.daily_budget_currency);
    let limit_text = format_money_amount(
        settings.daily_budget_amount,
        &settings.daily_budget_currency,
    );
    let message = format!(
        "今日 AI 用量估算已达 {}，超过每日提醒阈值 {}（{} 次请求）",
        cost_text, limit_text, summary.total_requests
    );

    Some(BudgetAlertPayload {
        message,
        today_cost,
        limit: settings.daily_budget_amount,
        currency: settings.daily_budget_currency.clone(),
    })
}

/// Check today's spending against the configured daily budget and notify if crossed.
pub fn check_and_notify_daily_budget(db: &Database, app: &AppHandle) -> bool {
    let Ok(settings) = crate::services::settings::get_app_settings(db) else {
        return false;
    };
    let (start_ts, end_ts, today_key) = today_local_bounds();
    let Ok(summary) = db.get_usage_summary(Some(start_ts), Some(end_ts), None, None) else {
        return false;
    };

    if let Some(payload) = evaluate_daily_budget_alert(db, &summary, &settings, &today_key) {
        log::info!("[BUDGET-ALERT] Triggered: {}", payload.message);
        let _ = app.emit(EVENT_BUDGET_ALERT, &payload);
        send_windows_notification("Token Heatmap · 每日消费提醒", &payload.message);
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_summary(usd: &str, requests: u64, tokens: u64) -> UsageSummary {
        UsageSummary {
            total_requests: requests,
            total_cost: usd.to_string(),
            total_input_tokens: tokens,
            total_output_tokens: 0,
            total_cache_creation_tokens: 0,
            total_cache_read_tokens: 0,
            success_rate: 100.0,
            real_total_tokens: tokens,
            cache_hit_rate: 0.0,
        }
    }

    #[test]
    fn xml_escape_handles_special_chars() {
        assert_eq!(
            escape_xml("A & B <C> \"D\" 'E'"),
            "A &amp; B &lt;C&gt; &quot;D&quot; &apos;E&apos;"
        );
    }

    #[test]
    fn formats_tray_summary_and_marks_over_budget() {
        let mut settings = AppSettings::default();
        settings.currency = "CNY".into();
        settings.cny_rate = 7.0;
        settings.daily_budget_enabled = true;
        settings.daily_budget_amount = 50.0;
        settings.daily_budget_currency = "CNY".into();

        let empty = sample_summary("0", 0, 0);
        assert_eq!(format_today_tray_line(&empty, &settings), "今日暂无用量记录");

        let under = sample_summary("5.0", 12, 1_500_000);
        assert_eq!(
            format_today_tray_line(&under, &settings),
            "今日：1.5M Tokens · ¥35.00（12 次）"
        );

        let over = sample_summary("10.0", 28, 42_600_000);
        assert_eq!(
            format_today_tray_line(&over, &settings),
            "今日：42.6M Tokens · ¥70.00（28 次） [已超日额度]"
        );
    }

    #[test]
    fn daily_budget_alert_deduplicates_per_day_and_rearms_on_new_threshold() {
        let db = Database::memory().unwrap();
        let mut settings = AppSettings::default();
        settings.cny_rate = 7.0;
        settings.daily_budget_enabled = true;
        settings.daily_budget_amount = 50.0;
        settings.daily_budget_currency = "CNY".into();

        let under = sample_summary("5.0", 10, 500_000);
        assert!(evaluate_daily_budget_alert(&db, &under, &settings, "2026-12-14").is_none());

        let over = sample_summary("10.0", 25, 2_000_000);
        let first = evaluate_daily_budget_alert(&db, &over, &settings, "2026-12-14");
        assert!(first.is_some());
        assert!(first.unwrap().message.contains("¥70.00"));

        // Same day & same threshold -> suppressed
        assert!(evaluate_daily_budget_alert(&db, &over, &settings, "2026-12-14").is_none());

        // Raised threshold still exceeded -> re-armed
        settings.daily_budget_amount = 60.0;
        assert!(evaluate_daily_budget_alert(&db, &over, &settings, "2026-12-14").is_some());

        // Next day -> re-armed
        assert!(evaluate_daily_budget_alert(&db, &over, &settings, "2026-12-15").is_some());
    }
}
