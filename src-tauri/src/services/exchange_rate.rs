//! Live USD -> CNY exchange rate fetcher with SQLite caching and safe fallback.

use crate::database::Database;
use crate::services::settings::DEFAULT_CNY_RATE;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

const CACHE_KEY: &str = "exchange_rate_usd_cny";
const PRIMARY_URL: &str = "https://open.er-api.com/v6/latest/USD";
const FALLBACK_URL: &str = "https://www.floatrates.com/daily/usd.json";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExchangeRateInfo {
    pub usd_to_cny: f64,
    pub updated_at: i64,
    pub source: String,
}

fn is_valid_rate(rate: f64) -> bool {
    rate.is_finite() && rate > 1.0 && rate < 30.0
}

fn load_cached(db: &Database) -> Option<ExchangeRateInfo> {
    let raw = db.get_setting(CACHE_KEY).ok()??;
    let info: ExchangeRateInfo = serde_json::from_str(&raw).ok()?;
    is_valid_rate(info.usd_to_cny).then_some(info)
}

fn save_cached(db: &Database, info: &ExchangeRateInfo) {
    if let Ok(json) = serde_json::to_string(info) {
        let _ = db.set_setting(CACHE_KEY, &json);
    }
}

async fn fetch_primary(client: &reqwest::Client) -> Option<f64> {
    let resp = client.get(PRIMARY_URL).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let rate = body.pointer("/rates/CNY")?.as_f64()?;
    is_valid_rate(rate).then_some(rate)
}

async fn fetch_fallback(client: &reqwest::Client) -> Option<f64> {
    let resp = client.get(FALLBACK_URL).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let rate = body.pointer("/cny/rate")?.as_f64()?;
    is_valid_rate(rate).then_some(rate)
}

/// Fetch fresh USD -> CNY exchange rate; falls back to FloatRates, cached DB value, or `7.25`.
pub async fn fetch_exchange_rates(db: &Database) -> ExchangeRateInfo {
    let now = chrono::Utc::now().timestamp();
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .user_agent("TokenHeatmap/0.1")
        .build();

    if let Ok(client) = client {
        if let Some(rate) = fetch_primary(&client).await {
            let info = ExchangeRateInfo {
                usd_to_cny: (rate * 10000.0).round() / 10000.0,
                updated_at: now,
                source: "open.er-api.com".to_string(),
            };
            save_cached(db, &info);
            return info;
        }
        if let Some(rate) = fetch_fallback(&client).await {
            let info = ExchangeRateInfo {
                usd_to_cny: (rate * 10000.0).round() / 10000.0,
                updated_at: now,
                source: "floatrates.com".to_string(),
            };
            save_cached(db, &info);
            return info;
        }
    }

    if let Some(mut cached) = load_cached(db) {
        cached.source = format!("cached ({})", cached.source);
        return cached;
    }

    ExchangeRateInfo {
        usd_to_cny: DEFAULT_CNY_RATE,
        updated_at: now,
        source: "default".to_string(),
    }
}
