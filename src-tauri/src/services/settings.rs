//! Application display & sync settings persisted in SQLite `settings` table.

use crate::database::Database;
use crate::error::AppError;
use serde::{Deserialize, Serialize};

const SETTINGS_KEY: &str = "app_settings";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_theme_style")]
    pub theme_style: String,
    #[serde(default = "default_currency")]
    pub currency: String,
    #[serde(default = "default_cny_rate")]
    pub cny_rate: f64,
    #[serde(default = "default_auto_sync_interval_sec")]
    pub auto_sync_interval_sec: u64,
    #[serde(default = "default_close_to_tray")]
    pub close_to_tray: bool,
    #[serde(default = "default_daily_budget_enabled")]
    pub daily_budget_enabled: bool,
    #[serde(default = "default_daily_budget_amount")]
    pub daily_budget_amount: f64,
    #[serde(default = "default_daily_budget_currency")]
    pub daily_budget_currency: String,
}

fn default_theme() -> String {
    "dark".to_string()
}

const THEME_STYLES: &[&str] = &["claude", "apple", "github", "linear", "vercel"];

fn default_theme_style() -> String {
    "apple".to_string()
}

fn default_currency() -> String {
    "CNY".to_string()
}

pub const DEFAULT_CNY_RATE: f64 = 7.25;
pub const MIN_AUTO_SYNC_INTERVAL_SEC: u64 = 5 * 60;
pub const MAX_AUTO_SYNC_INTERVAL_SEC: u64 = 2 * 60 * 60;
pub const DEFAULT_AUTO_SYNC_INTERVAL_SEC: u64 = 30 * 60;
pub const DEFAULT_DAILY_BUDGET_AMOUNT: f64 = 50.0;

fn default_cny_rate() -> f64 {
    DEFAULT_CNY_RATE
}

fn default_auto_sync_interval_sec() -> u64 {
    DEFAULT_AUTO_SYNC_INTERVAL_SEC
}

fn default_close_to_tray() -> bool {
    true
}

fn default_daily_budget_enabled() -> bool {
    false
}

fn default_daily_budget_amount() -> f64 {
    DEFAULT_DAILY_BUDGET_AMOUNT
}

fn default_daily_budget_currency() -> String {
    "CNY".to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            theme_style: default_theme_style(),
            currency: default_currency(),
            cny_rate: default_cny_rate(),
            auto_sync_interval_sec: default_auto_sync_interval_sec(),
            close_to_tray: default_close_to_tray(),
            daily_budget_enabled: default_daily_budget_enabled(),
            daily_budget_amount: default_daily_budget_amount(),
            daily_budget_currency: default_daily_budget_currency(),
        }
    }
}

impl AppSettings {
    pub fn sanitize(mut self) -> Self {
        if self.theme != "dark" && self.theme != "light" {
            self.theme = default_theme();
        }
        if !THEME_STYLES.contains(&self.theme_style.as_str()) {
            self.theme_style = default_theme_style();
        }
        if self.currency != "CNY" && self.currency != "USD" {
            self.currency = default_currency();
        }
        if !self.cny_rate.is_finite() || self.cny_rate <= 0.0 || self.cny_rate > 100.0 {
            self.cny_rate = default_cny_rate();
        }
        self.auto_sync_interval_sec = self
            .auto_sync_interval_sec
            .clamp(MIN_AUTO_SYNC_INTERVAL_SEC, MAX_AUTO_SYNC_INTERVAL_SEC);
        if !self.daily_budget_amount.is_finite()
            || self.daily_budget_amount <= 0.0
            || self.daily_budget_amount > 1_000_000.0
        {
            self.daily_budget_amount = default_daily_budget_amount();
        }
        if self.daily_budget_currency != "CNY" && self.daily_budget_currency != "USD" {
            self.daily_budget_currency = default_daily_budget_currency();
        }
        self
    }
}

pub fn get_app_settings(db: &Database) -> Result<AppSettings, AppError> {
    let raw = db.get_setting(SETTINGS_KEY)?;
    match raw {
        Some(json) => {
            let parsed = serde_json::from_str::<AppSettings>(&json).unwrap_or_default();
            Ok(parsed.sanitize())
        }
        None => Ok(AppSettings::default()),
    }
}

pub fn save_app_settings(db: &Database, settings: AppSettings) -> Result<(), AppError> {
    let clean = settings.sanitize();
    let json = serde_json::to_string(&clean)?;
    db.set_setting(SETTINGS_KEY, &json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_styles_round_trip_in_both_modes() {
        let db = Database::memory().unwrap();
        for style in THEME_STYLES {
            for mode in ["dark", "light"] {
                let settings = AppSettings {
                    theme: mode.into(),
                    theme_style: (*style).into(),
                    ..AppSettings::default()
                };
                save_app_settings(&db, settings.clone()).unwrap();
                assert_eq!(get_app_settings(&db).unwrap(), settings);
            }
        }
    }

    #[test]
    fn legacy_or_unknown_style_preserves_other_settings() {
        for json in [
            r#"{"theme":"light","currency":"USD"}"#,
            r#"{"theme":"light","currency":"USD","themeStyle":"unknown"}"#,
        ] {
            let settings = serde_json::from_str::<AppSettings>(json)
                .unwrap()
                .sanitize();
            assert_eq!(settings.theme_style, "apple");
            assert_eq!(settings.theme, "light");
            assert_eq!(settings.currency, "USD");
        }
    }
}
