//! Official API model pricing sync powered by the LiteLLM pricing database.
//!
//! Fetches `model_prices_and_context_window.json` from LiteLLM (GitHub raw with
//! jsDelivr CDN fallback), extracts strictly first-party official API standard
//! per-token prices (filtering out third-party resellers/gateways), upserts
//! them into SQLite `model_pricing`, and recalculates stored usage costs against
//! the latest official API rates.

use crate::database::{lock_conn, Database};
use crate::error::AppError;
use rusqlite::params;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::Mutex as AsyncMutex;

const STATUS_SETTING_KEY: &str = "litellm_pricing_status";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// Automatically refresh LiteLLM official pricing if older than 24 hours.
pub const STALE_AFTER_SECS: i64 = 24 * 60 * 60;

const LITELLM_SOURCES: &[(&str, &str)] = &[
    (
        "litellm-github",
        "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json",
    ),
    (
        "litellm-jsdelivr",
        "https://cdn.jsdelivr.net/gh/BerriAI/litellm@main/model_prices_and_context_window.json",
    ),
];

const EFFORT_SUFFIXES: &[&str] = &["-minimal", "-low", "-medium", "-high", "-xhigh"];

static PRICING_SYNC_LOCK: OnceLock<AsyncMutex<()>> = OnceLock::new();

fn pricing_sync_mutex() -> &'static AsyncMutex<()> {
    PRICING_SYNC_LOCK.get_or_init(|| AsyncMutex::new(()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiteLlmPricingStatus {
    /// Epoch seconds when LiteLLM pricing was last successfully synced (`None` if never synced online yet).
    pub updated_at: Option<i64>,
    /// Number of official API model entries imported from LiteLLM on last sync.
    pub synced_model_count: u64,
    /// Total rows currently in local `model_pricing` table.
    pub total_pricing_count: u64,
    /// Number of request log rows recalculated on last sync.
    pub recalculated_logs: u64,
    /// Number of daily rollup rows recalculated on last sync.
    pub recalculated_rollups: u64,
    /// Active source identifier (`"litellm-github"`, `"litellm-jsdelivr"`, or `"builtin-fallback"`).
    pub source: String,
    /// Optional last sync error message if a recent online fetch failed.
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedLiteLlmPricing {
    pub model_id: String,
    pub display_name: String,
    pub input_cost_per_million: String,
    pub output_cost_per_million: String,
    pub cache_read_cost_per_million: String,
    pub cache_creation_cost_per_million: String,
    pub provider: String,
}

#[derive(Debug, Clone)]
struct RankedEntry {
    priority: u8,
    has_slash_in_key: bool,
    cache_field_score: u8,
    entry: ParsedLiteLlmPricing,
}

/// Convert USD-per-token float from LiteLLM into normalized USD-per-1M-tokens Decimal string.
fn per_token_to_per_million(val: f64) -> Option<String> {
    if !val.is_finite() || val < 0.0 {
        return None;
    }
    if val == 0.0 {
        return Some("0".to_string());
    }
    // Format with 15 decimal places (sufficient for rates down to $0.000001/M) and
    // multiply via Decimal to eliminate IEEE-754 representation artifacts.
    let raw = format!("{val:.15}");
    let dec = Decimal::from_str(&raw).ok()?;
    let per_million = (dec * Decimal::from(1_000_000u64))
        .round_dp(6)
        .normalize();
    if per_million < Decimal::ZERO {
        return None;
    }
    Some(per_million.to_string())
}

fn json_f64(obj: &serde_json::Map<String, Value>, key: &str) -> Option<f64> {
    obj.get(key)?.as_f64().filter(|v| v.is_finite() && *v >= 0.0)
}

/// Extract base short-context official API rates (in USD/token) from a LiteLLM model entry.
/// Falls back to the lowest-range entry in `tiered_pricing` when top-level rates are omitted
/// (e.g., DashScope Qwen3 models).
fn extract_token_rates(obj: &serde_json::Map<String, Value>) -> Option<(f64, f64, Option<f64>, Option<f64>)> {
    let mut input = json_f64(obj, "input_cost_per_token");
    let mut output = json_f64(obj, "output_cost_per_token");
    let mut cache_read = json_f64(obj, "cache_read_input_token_cost")
        .or_else(|| json_f64(obj, "explicit_cache_read_input_token_cost"));
    let mut cache_creation = json_f64(obj, "cache_creation_input_token_cost");

    if (input.is_none() || output.is_none()) && obj.get("tiered_pricing").is_some() {
        if let Some(tiers) = obj.get("tiered_pricing").and_then(|v| v.as_array()) {
            let base_tier = tiers
                .iter()
                .filter_map(|t| t.as_object())
                .min_by_key(|tier| {
                    tier.get("range")
                        .and_then(|r| r.as_array())
                        .and_then(|arr| arr.first())
                        .and_then(|n| n.as_u64())
                        .unwrap_or(u64::MAX)
                });
            if let Some(base) = base_tier {
                if input.is_none() {
                    input = json_f64(base, "input_cost_per_token");
                }
                if output.is_none() {
                    output = json_f64(base, "output_cost_per_token");
                }
                if cache_read.is_none() {
                    cache_read = json_f64(base, "cache_read_input_token_cost")
                        .or_else(|| json_f64(base, "explicit_cache_read_input_token_cost"));
                }
                if cache_creation.is_none() {
                    cache_creation = json_f64(base, "cache_creation_input_token_cost");
                }
            }
        }
    }

    let inp = input?;
    let out = output?;
    // Ignore zero-priced experimental/free-tier entries so they never overwrite paid official rates.
    if inp <= 0.0 && out <= 0.0 {
        return None;
    }
    Some((inp, out, cache_read, cache_creation))
}

fn is_supported_text_mode(obj: &serde_json::Map<String, Value>) -> bool {
    match obj.get("mode").and_then(|v| v.as_str()) {
        None => true,
        Some(mode) => matches!(
            mode.trim().to_ascii_lowercase().as_str(),
            "chat" | "responses" | "completion"
        ),
    }
}

/// Classify a LiteLLM entry into `(priority, normalized_model_id)` if and only if it
/// represents an official first-party API rate (not a third-party proxy/reseller).
///
/// Priority `1` = direct official API provider; Priority `2` = official cloud/regional
/// fallback used only when Priority `1` does not list the model.
fn classify_official_entry(raw_key: &str, provider: &str) -> Option<(u8, String)> {
    let key = raw_key.trim();
    if key.is_empty()
        || key.eq_ignore_ascii_case("sample_spec")
        || key.starts_with("ft:")
        || key.contains("/ft:")
    {
        return None;
    }

    let prov = provider.trim().to_ascii_lowercase();
    if prov.is_empty() {
        return None;
    }

    let bare = match key.split_once('/') {
        Some((prefix, rest))
            if prefix.eq_ignore_ascii_case(&prov)
                || (prov == "amazon_nova" && prefix.eq_ignore_ascii_case("amazon-nova"))
                || (prov == "cohere_chat" && prefix.eq_ignore_ascii_case("cohere"))
                || (prov == "vertex_ai-language-models"
                    && prefix.eq_ignore_ascii_case("vertex_ai"))
                || (prov == "vertex_ai-anthropic_models"
                    && prefix.eq_ignore_ascii_case("vertex_ai")) =>
        {
            rest
        }
        Some(_) => return None,
        None => key,
    };

    let lower = bare.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.contains('/') {
        return None;
    }

    match prov.as_str() {
        // ── Tier 1: First-party official direct API providers ──
        "anthropic" => {
            if lower.starts_with("claude-") && !lower.contains(':') && !lower.contains('@') {
                Some((1, lower))
            } else {
                None
            }
        }
        "openai" => {
            if !lower.contains(':')
                && !lower.contains('@')
                && !lower.starts_with("ft:")
                && !lower.starts_with("chatgpt-")
                && !lower.contains("realtime")
                && !lower.contains("audio")
                && !lower.contains("transcribe")
                && !lower.contains("tts")
                && !lower.contains("moderation")
                && !lower.contains("embedding")
                && !lower.contains("dall-e")
                && !lower.contains("whisper")
                && !lower.contains("sora")
                && !lower.contains("image")
            {
                Some((1, lower))
            } else {
                None
            }
        }
        "gemini" => {
            if !lower.contains(':')
                && !lower.contains('@')
                && !lower.contains("-image")
                && !lower.contains("-tts")
                && !lower.contains("-audio")
                && !lower.contains("embedding")
                && (lower.starts_with("gemini-")
                    || lower.starts_with("gemma-")
                    || lower.starts_with("deep-research-")
                    || lower.starts_with("genie-"))
            {
                Some((1, lower))
            } else {
                None
            }
        }
        "deepseek" => {
            if lower.starts_with("deepseek-") && !lower.contains(':') {
                Some((1, lower))
            } else {
                None
            }
        }
        "xai" => {
            if lower.starts_with("grok-") && !lower.contains(':') {
                Some((1, lower))
            } else {
                None
            }
        }
        "moonshot" => {
            if (lower.starts_with("kimi-") || lower.starts_with("moonshot-"))
                && !lower.contains(':')
            {
                Some((1, lower))
            } else {
                None
            }
        }
        "minimax" => {
            if (lower.starts_with("minimax-") || lower.starts_with("abab"))
                && !lower.contains(':')
            {
                Some((1, lower))
            } else {
                None
            }
        }
        "zai" => {
            if lower.starts_with("glm-") && !lower.contains(':') {
                Some((1, lower))
            } else {
                None
            }
        }
        "dashscope" => {
            // DashScope also resells third-party models; accept only Alibaba's own Qwen/QwQ models.
            if (lower.starts_with("qwen") || lower.starts_with("qwq")) && !lower.contains(':') {
                Some((1, lower))
            } else {
                None
            }
        }
        "xiaomi_mimo" => {
            if lower.starts_with("mimo-") && !lower.contains(':') {
                Some((1, lower))
            } else {
                None
            }
        }
        "mistral" | "codestral" => {
            if !lower.contains(':')
                && (lower.starts_with("mistral-")
                    || lower.starts_with("codestral-")
                    || lower.starts_with("devstral-")
                    || lower.starts_with("ministral-")
                    || lower.starts_with("pixtral-")
                    || lower.starts_with("magistral-")
                    || lower.starts_with("open-mistral-")
                    || lower.starts_with("open-mixtral-"))
            {
                Some((1, lower))
            } else {
                None
            }
        }
        "cohere_chat" => {
            if (lower.starts_with("command") || lower.starts_with("c4ai-")) && !lower.contains(':')
            {
                Some((1, lower))
            } else {
                None
            }
        }
        "meta" | "meta_llama" => {
            if (lower.starts_with("llama-") || lower.starts_with("muse-")) && !lower.contains(':') {
                Some((1, lower))
            } else {
                None
            }
        }
        "amazon_nova" => {
            if lower.starts_with("nova-") && !lower.contains(':') {
                Some((1, lower))
            } else {
                None
            }
        }
        "inception" => {
            if lower.starts_with("mercury-") && !lower.contains(':') {
                Some((1, lower))
            } else {
                None
            }
        }
        "cognition" => {
            if lower.starts_with("swe-") && !lower.contains(':') {
                Some((1, lower))
            } else {
                None
            }
        }
        "ai21" => {
            if (lower.starts_with("jamba-") || lower.starts_with("j2-")) && !lower.contains(':') {
                Some((1, lower))
            } else {
                None
            }
        }
        "perplexity" => {
            if (lower.starts_with("sonar") || lower == "r1-1776") && !lower.contains(':') {
                Some((1, lower))
            } else {
                None
            }
        }

        // ── Tier 2: Official cloud / domestic endpoints (fallback only if Tier 1 misses) ──
        "bigmodel" => {
            if lower.starts_with("glm-") && !lower.contains(':') {
                Some((2, lower))
            } else {
                None
            }
        }
        "vertex_ai" | "vertex_ai-language-models" => {
            if !lower.contains(':')
                && !lower.contains('@')
                && !lower.contains("-image")
                && !lower.contains("-tts")
                && (lower.starts_with("gemini-") || lower.starts_with("gemma-"))
            {
                Some((2, lower))
            } else {
                None
            }
        }
        "vertex_ai-anthropic_models" => {
            if lower.starts_with("claude-") && !lower.contains(':') {
                Some((2, lower.replace('@', "-")))
            } else {
                None
            }
        }

        _ => None,
    }
}

fn format_display_name(model_id: &str) -> String {
    model_id
        .split('-')
        .filter(|part| !part.is_empty())
        .map(|part| match part {
            "gpt" => "GPT".to_string(),
            "glm" => "GLM".to_string(),
            "ai" => "AI".to_string(),
            "v2" | "v3" | "v4" => part.to_ascii_uppercase(),
            "swe" => "SWE".to_string(),
            "mimo" => "MiMo".to_string(),
            "minimax" => "MiniMax".to_string(),
            "deepseek" => "DeepSeek".to_string(),
            "qwen" => "Qwen".to_string(),
            "qwq" => "QwQ".to_string(),
            _ => {
                let mut chars = part.chars();
                match chars.next() {
                    Some(first) if first.is_ascii_alphabetic() => {
                        format!("{}{}", first.to_ascii_uppercase(), chars.as_str())
                    }
                    _ => part.to_string(),
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn should_replace(existing: &RankedEntry, candidate: &RankedEntry) -> bool {
    if candidate.priority != existing.priority {
        return candidate.priority < existing.priority;
    }
    if candidate.cache_field_score != existing.cache_field_score {
        return candidate.cache_field_score > existing.cache_field_score;
    }
    if candidate.has_slash_in_key != existing.has_slash_in_key {
        return !candidate.has_slash_in_key;
    }
    false
}

/// Parse LiteLLM `model_prices_and_context_window.json` into deduplicated official API pricing entries.
pub fn parse_litellm_official_pricing(raw_json: &str) -> Result<Vec<ParsedLiteLlmPricing>, AppError> {
    let root: Value = serde_json::from_str(raw_json)
        .map_err(|e| AppError::Message(format!("解析 LiteLLM 价格数据库 JSON 失败: {e}")))?;
    let Some(map) = root.as_object() else {
        return Err(AppError::Message(
            "LiteLLM 价格数据库根节点不是 JSON 对象".to_string(),
        ));
    };

    let mut ranked: HashMap<String, RankedEntry> = HashMap::new();

    for (raw_key, val) in map {
        let Some(obj) = val.as_object() else {
            continue;
        };
        if !is_supported_text_mode(obj) {
            continue;
        }
        let Some(provider) = obj.get("litellm_provider").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some((priority, model_id)) = classify_official_entry(raw_key, provider) else {
            continue;
        };
        let Some((inp, out, cr, cc)) = extract_token_rates(obj) else {
            continue;
        };
        let (Some(inp_str), Some(out_str), Some(cr_str), Some(cc_str)) = (
            per_token_to_per_million(inp),
            per_token_to_per_million(out),
            per_token_to_per_million(cr.unwrap_or(0.0)),
            per_token_to_per_million(cc.unwrap_or(0.0)),
        ) else {
            continue;
        };

        let cache_field_score = u8::from(cr.is_some()) + u8::from(cc.is_some());
        let candidate = RankedEntry {
            priority,
            has_slash_in_key: raw_key.contains('/'),
            cache_field_score,
            entry: ParsedLiteLlmPricing {
                display_name: format_display_name(&model_id),
                model_id: model_id.clone(),
                input_cost_per_million: inp_str,
                output_cost_per_million: out_str,
                cache_read_cost_per_million: cr_str,
                cache_creation_cost_per_million: cc_str,
                provider: provider.to_ascii_lowercase(),
            },
        };

        match ranked.get(&model_id) {
            Some(existing) if !should_replace(existing, &candidate) => {}
            _ => {
                ranked.insert(model_id, candidate);
            }
        }
    }

    let mut entries: Vec<ParsedLiteLlmPricing> = ranked.into_values().map(|r| r.entry).collect();
    entries.sort_by(|a, b| a.model_id.cmp(&b.model_id));
    Ok(entries)
}

/// Atomically upsert parsed LiteLLM official pricing into SQLite `model_pricing`.
/// Also updates existing effort-variant rows (e.g. `gpt-5.6-high`) whose base model
/// was updated so stale seed rows can never shadow fresh LiteLLM official rates.
pub fn apply_litellm_pricing_entries(
    db: &Database,
    entries: &[ParsedLiteLlmPricing],
) -> Result<(u64, u64), AppError> {
    if entries.is_empty() {
        return Err(AppError::Message(
            "LiteLLM 价格数据库未解析出任何有效的官方模型定价".to_string(),
        ));
    }

    let incoming_ids: HashSet<&str> = entries.iter().map(|e| e.model_id.as_str()).collect();

    let mut conn = lock_conn!(db.conn);
    let tx = conn.transaction()?;

    {
        let mut upsert = tx.prepare(
            "INSERT INTO model_pricing (
                model_id, display_name, input_cost_per_million, output_cost_per_million,
                cache_read_cost_per_million, cache_creation_cost_per_million
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(model_id) DO UPDATE SET
                input_cost_per_million = excluded.input_cost_per_million,
                output_cost_per_million = excluded.output_cost_per_million,
                cache_read_cost_per_million = excluded.cache_read_cost_per_million,
                cache_creation_cost_per_million = excluded.cache_creation_cost_per_million",
        )?;
        let mut update_effort = tx.prepare(
            "UPDATE model_pricing
             SET input_cost_per_million = ?2,
                 output_cost_per_million = ?3,
                 cache_read_cost_per_million = ?4,
                 cache_creation_cost_per_million = ?5
             WHERE model_id = ?1 COLLATE NOCASE",
        )?;

        for entry in entries {
            upsert.execute(params![
                entry.model_id,
                entry.display_name,
                entry.input_cost_per_million,
                entry.output_cost_per_million,
                entry.cache_read_cost_per_million,
                entry.cache_creation_cost_per_million,
            ])?;

            for suffix in EFFORT_SUFFIXES {
                let variant = format!("{}{}", entry.model_id, suffix);
                if !incoming_ids.contains(variant.as_str()) {
                    let _ = update_effort.execute(params![
                        variant,
                        entry.input_cost_per_million,
                        entry.output_cost_per_million,
                        entry.cache_read_cost_per_million,
                        entry.cache_creation_cost_per_million,
                    ])?;
                }
            }
        }
    }

    let total_count: u64 = tx
        .query_row("SELECT COUNT(*) FROM model_pricing", [], |row| {
            row.get::<_, i64>(0)
        })
        .map(|v| v.max(0) as u64)?;

    tx.commit()?;
    Ok((entries.len() as u64, total_count))
}

fn count_local_pricing(db: &Database) -> u64 {
    let Ok(conn) = db.conn.lock() else {
        return 0;
    };
    conn.query_row("SELECT COUNT(*) FROM model_pricing", [], |row| {
        row.get::<_, i64>(0)
    })
    .map(|v| v.max(0) as u64)
    .unwrap_or(0)
}

pub fn get_pricing_status(db: &Database) -> LiteLlmPricingStatus {
    let total_pricing_count = count_local_pricing(db);
    if let Ok(Some(raw)) = db.get_setting(STATUS_SETTING_KEY) {
        if let Ok(mut status) = serde_json::from_str::<LiteLlmPricingStatus>(&raw) {
            status.total_pricing_count = total_pricing_count;
            return status;
        }
    }
    LiteLlmPricingStatus {
        updated_at: None,
        synced_model_count: 0,
        total_pricing_count,
        recalculated_logs: 0,
        recalculated_rollups: 0,
        source: "builtin-fallback".to_string(),
        last_error: None,
    }
}

fn save_pricing_status(db: &Database, status: &LiteLlmPricingStatus) {
    if let Ok(json) = serde_json::to_string(status) {
        let _ = db.set_setting(STATUS_SETTING_KEY, &json);
    }
}

pub fn is_pricing_stale(db: &Database) -> bool {
    let status = get_pricing_status(db);
    let Some(updated_at) = status.updated_at else {
        return true;
    };
    let now = chrono::Utc::now().timestamp();
    now.saturating_sub(updated_at) >= STALE_AFTER_SECS
}

async fn download_litellm_json() -> Result<(String, String), String> {
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .user_agent("TokenHeatmap/0.1")
        .build()
        .map_err(|e| format!("创建 HTTP 客户端失败: {e}"))?;

    let mut errors = Vec::new();
    for &(source_name, url) in LITELLM_SOURCES {
        match client.get(url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.text().await {
                Ok(body) if !body.trim().is_empty() => {
                    return Ok((source_name.to_string(), body));
                }
                Ok(_) => errors.push(format!("{source_name}: 响应内容为空")),
                Err(err) => errors.push(format!("{source_name}: 读取响应失败 ({err})")),
            },
            Ok(resp) => errors.push(format!("{source_name}: HTTP {}", resp.status())),
            Err(err) => errors.push(format!("{source_name}: 请求失败 ({err})")),
        }
    }

    Err(format!(
        "无法获取 LiteLLM 价格数据库（{}）",
        errors.join("；")
    ))
}

/// Fetch LiteLLM official API pricing online, update `model_pricing`, recalculate stored
/// usage costs according to official API unit prices, and broadcast `"usage-updated"`.
///
/// Network download and JSON parsing run lock-free; `session_sync_mutex()` is only
/// acquired during the brief SQLite upsert + cost recalculation step.
pub async fn sync_litellm_pricing(
    db: std::sync::Arc<Database>,
) -> Result<LiteLlmPricingStatus, String> {
    let _pricing_guard = pricing_sync_mutex().lock().await;

    let (source, body) = match download_litellm_json().await {
        Ok(res) => res,
        Err(err) => {
            let db_err = db.clone();
            let err_clone = err.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let mut prev = get_pricing_status(&db_err);
                prev.last_error = Some(err_clone);
                save_pricing_status(&db_err, &prev);
            })
            .await;
            return Err(err);
        }
    };

    let parsed_res = tokio::task::spawn_blocking(move || parse_litellm_official_pricing(&body))
        .await
        .map_err(|e| format!("解析 LiteLLM 价格任务异常: {e}"))?;

    let entries = match parsed_res {
        Ok(entries) if !entries.is_empty() => entries,
        Ok(_) => {
            let err = "LiteLLM 价格数据库未包含可识别的官方模型条目".to_string();
            let db_err = db.clone();
            let err_clone = err.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let mut prev = get_pricing_status(&db_err);
                prev.last_error = Some(err_clone);
                save_pricing_status(&db_err, &prev);
            })
            .await;
            return Err(err);
        }
        Err(err) => {
            let msg = err.to_string();
            let db_err = db.clone();
            let msg_clone = msg.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let mut prev = get_pricing_status(&db_err);
                prev.last_error = Some(msg_clone);
                save_pricing_status(&db_err, &prev);
            })
            .await;
            return Err(msg);
        }
    };

    // Hold session_sync_mutex only while mutating model_pricing and recalculating costs.
    let _sync_guard = crate::collectors::session_sync_mutex().lock().await;
    let db_write = db.clone();
    let status = tokio::task::spawn_blocking(move || -> Result<LiteLlmPricingStatus, String> {
        let (synced_model_count, total_pricing_count) =
            apply_litellm_pricing_entries(&db_write, &entries).map_err(|e| e.to_string())?;

        let (recalculated_logs, recalculated_rollups) = db_write
            .recalculate_costs_from_official_pricing()
            .map_err(|e| e.to_string())?;

        let status = LiteLlmPricingStatus {
            updated_at: Some(chrono::Utc::now().timestamp()),
            synced_model_count,
            total_pricing_count,
            recalculated_logs,
            recalculated_rollups,
            source,
            last_error: None,
        };
        save_pricing_status(&db_write, &status);
        Ok(status)
    })
    .await
    .map_err(|e| format!("写入 LiteLLM 价格任务异常: {e}"))??;

    log::info!(
        "[LITELLM-PRICING] Synced {} official models (total in DB: {}) from {}; recalculated logs={}, rollups={}",
        status.synced_model_count,
        status.total_pricing_count,
        status.source,
        status.recalculated_logs,
        status.recalculated_rollups
    );

    crate::usage_events::notify_log_recorded();
    Ok(status)
}
