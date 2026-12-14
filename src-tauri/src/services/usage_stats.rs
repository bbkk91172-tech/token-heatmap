//! 使用统计服务
//!
//! 提供跨应用用量汇总、按应用拆分、趋势图（小时/日）、最早用量日期、
//! 模型分布、模型定价查找与历史成本回填功能。

use crate::database::{lock_conn, Database};
use crate::error::AppError;
use crate::pricing::calculator::ModelPricing;
use crate::services::sql_helpers::{
    fresh_input_sql, real_total_tokens_sql, INPUT_TOKEN_SEMANTICS_FRESH,
    INPUT_TOKEN_SEMANTICS_LEGACY, INPUT_TOKEN_SEMANTICS_TOTAL,
};
use chrono::{Local, NaiveDate, TimeZone, Timelike};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::cell::OnceCell;
use std::collections::{HashMap, VecDeque};
use std::str::FromStr;
use std::sync::LazyLock;
pub mod subscriptions;

const ONE_M_CONTEXT_MARKER: &str = "[1m]";

/// 使用量汇总
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummary {
    pub total_requests: u64,
    pub total_cost: String,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cache_creation_tokens: u64,
    pub total_cache_read_tokens: u64,
    pub success_rate: f32,
    /// input + output + cache_creation + cache_read
    pub real_total_tokens: u64,
    /// cache_read / (input + cache_creation + cache_read), range 0.0..=1.0
    pub cache_hit_rate: f64,
}

/// 按应用拆分的汇总
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummaryByApp {
    pub app_type: String,
    pub summary: UsageSummary,
}

fn derive_real_total_and_hit_rate(
    fresh_input: u64,
    output: u64,
    cache_creation: u64,
    cache_read: u64,
) -> (u64, f64) {
    let real_total = fresh_input + output + cache_creation + cache_read;
    let cacheable_input = fresh_input + cache_creation + cache_read;
    let hit_rate = if cacheable_input > 0 {
        cache_read as f64 / cacheable_input as f64
    } else {
        0.0
    };
    (real_total, hit_rate)
}

fn usage_summary_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<UsageSummary> {
    let total_requests: i64 = row.get(0)?;
    let total_cost: f64 = row.get(1)?;
    let total_input_tokens: i64 = row.get(2)?;
    let total_output_tokens: i64 = row.get(3)?;
    let total_cache_creation_tokens: i64 = row.get(4)?;
    let total_cache_read_tokens: i64 = row.get(5)?;
    let success_count: i64 = row.get(6)?;

    let success_rate = if total_requests > 0 {
        (success_count as f32 / total_requests as f32) * 100.0
    } else {
        0.0
    };

    let (real_total_tokens, cache_hit_rate) = derive_real_total_and_hit_rate(
        total_input_tokens.max(0) as u64,
        total_output_tokens.max(0) as u64,
        total_cache_creation_tokens.max(0) as u64,
        total_cache_read_tokens.max(0) as u64,
    );

    Ok(UsageSummary {
        total_requests: total_requests.max(0) as u64,
        total_cost: format!("{total_cost:.6}"),
        total_input_tokens: total_input_tokens.max(0) as u64,
        total_output_tokens: total_output_tokens.max(0) as u64,
        total_cache_creation_tokens: total_cache_creation_tokens.max(0) as u64,
        total_cache_read_tokens: total_cache_read_tokens.max(0) as u64,
        success_rate,
        real_total_tokens,
        cache_hit_rate,
    })
}

/// 趋势桶统计（<=24h 按小时，>24h 按天；`date` 为本地 RFC3339 时间戳，与 `cc-switch` 完全一致）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyStats {
    pub date: String,
    pub request_count: u64,
    pub total_cost: String,
    pub total_tokens: u64,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cache_creation_tokens: u64,
    pub total_cache_read_tokens: u64,
}

/// 模型统计
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStats {
    pub model: String,
    pub request_count: u64,
    pub total_tokens: u64,
    pub total_cost: String,
    pub avg_cost_per_request: String,
    pub success_rate: f32,
    pub cache_read_tokens: u64,
    pub cacheable_input_tokens: u64,
}

/// 内部回填用的精简日志行结构
struct BackfillLogRow {
    request_id: String,
    app_type: String,
    model: String,
    request_model: Option<String>,
    pricing_model: Option<String>,
    cost_multiplier: String,
    input_tokens: u32,
    output_tokens: u32,
    cache_read_tokens: u32,
    cache_creation_tokens: u32,
    input_token_semantics: i64,
    total_cost_usd: String,
}

pub(crate) const SESSION_PROXY_DEDUP_WINDOW_SECONDS: i64 = 10 * 60;

fn data_source_expr(log_alias: &str) -> String {
    format!("COALESCE({log_alias}.data_source, 'proxy')")
}

fn dedup_app_type_match_sql(left: &str, right: &str) -> String {
    format!(
        "{left} IN ({right}, CASE WHEN {right} = 'claude' THEN 'claude-desktop' ELSE {right} END)"
    )
}

fn folded_app_type_sql(column: &str) -> String {
    format!("CASE WHEN {column} = 'claude-desktop' THEN 'claude' ELSE {column} END")
}

fn effective_model_sql(alias: &str) -> String {
    format!("COALESCE(NULLIF({alias}.pricing_model, ''), {alias}.model)")
}

#[derive(Default)]
struct SqlWhere {
    conditions: Vec<String>,
    params: Vec<Box<dyn rusqlite::ToSql>>,
}

impl SqlWhere {
    fn push_condition(&mut self, condition: impl Into<String>) {
        self.conditions.push(condition.into());
    }

    fn push(&mut self, condition: impl Into<String>, param: impl rusqlite::ToSql + 'static) {
        self.conditions.push(condition.into());
        self.params.push(Box::new(param));
    }

    fn into_where(self) -> (String, Vec<Box<dyn rusqlite::ToSql>>) {
        let clause = if self.conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", self.conditions.join(" AND "))
        };
        (clause, self.params)
    }

    fn into_and(self) -> (String, Vec<Box<dyn rusqlite::ToSql>>) {
        let clause = self
            .conditions
            .iter()
            .map(|c| format!("AND {c}"))
            .collect::<Vec<_>>()
            .join(" ");
        (clause, self.params)
    }
}

struct UsageFilter<'a> {
    app_type: Option<&'a str>,
    model: Option<&'a str>,
    pricing: OnceCell<PricingCatalog>,
}

impl UsageFilter<'_> {
    fn pricing(&self, conn: &Connection) -> Result<&PricingCatalog, AppError> {
        if self.pricing.get().is_none() {
            let _ = self.pricing.set(PricingCatalog::load(conn)?);
        }
        Ok(self.pricing.get().expect("loaded above"))
    }

    fn push_to(
        &self,
        conn: &Connection,
        conditions: &mut SqlWhere,
        log_alias: &str,
    ) -> Result<(), AppError> {
        if let Some(app_type) = self.app_type {
            let column = format!("{log_alias}.app_type");
            if app_type == "claude" {
                conditions.push_condition(format!("{column} IN ('claude', 'claude-desktop')"));
            } else if app_type == "claude-desktop" {
                conditions.push_condition("0");
            } else {
                conditions.push(format!("{column} = ?"), app_type.to_string());
            }
        }
        if let Some(model) = self.model {
            let expr = effective_model_sql(log_alias);
            let suffixes = merged_reasoning_suffixes_for_filter(self.pricing(conn)?, model)?;
            if suffixes.is_empty() {
                conditions.push(format!("{expr} = ?"), model.to_string());
            } else {
                let char_len = i64::try_from(model.chars().count()).unwrap_or(i64::MAX);
                let placeholders = vec!["?"; suffixes.len()].join(", ");
                conditions.push_condition(format!(
                    "({expr} = ? OR (SUBSTR({expr}, 1, ?) = ? AND LOWER(SUBSTR({expr}, ?)) IN ({placeholders})))"
                ));
                conditions.params.push(Box::new(model.to_string()));
                conditions.params.push(Box::new(char_len));
                conditions.params.push(Box::new(model.to_string()));
                conditions.params.push(Box::new(char_len.saturating_add(1)));
                for suffix in suffixes {
                    conditions.params.push(Box::new(suffix));
                }
            }
        }
        Ok(())
    }

    fn detail_where(
        &self,
        conn: &Connection,
        start_date: Option<i64>,
        end_date: Option<i64>,
    ) -> Result<SqlWhere, AppError> {
        let mut conditions = SqlWhere::default();
        conditions.push_condition(effective_usage_log_filter_for_range(
            conn, "l", start_date, end_date,
        )?);
        if let Some(start) = start_date {
            conditions.push("l.created_at >= ?", start);
        }
        if let Some(end) = end_date {
            conditions.push("l.created_at <= ?", end);
        }
        self.push_to(conn, &mut conditions, "l")?;
        Ok(conditions)
    }

    fn rollup_where(
        &self,
        conn: &Connection,
        bounds: &RollupDateBounds,
    ) -> Result<SqlWhere, AppError> {
        let mut conditions = SqlWhere::default();
        push_rollup_date_filters(&mut conditions, "r.date", bounds);
        self.push_to(conn, &mut conditions, "r")?;
        Ok(conditions)
    }
}

fn statistics_model_with(conn: &impl PricingLookup, model: &str) -> Result<String, AppError> {
    let targets = reasoning_tier_merge_targets(model);
    if targets.is_empty() {
        return Ok(model.to_string());
    }
    let parse = |row: (String, String, String, String)| {
        ModelPricing::from_strings(&row.0, &row.1, &row.2, &row.3).ok()
    };
    let Some(pricing) = lookup_model_pricing(conn, model)?.and_then(parse) else {
        return Ok(model.to_string());
    };
    for target in targets {
        if let Some(base_pricing) = find_direct_model_pricing_row(conn, target)?.and_then(parse) {
            if pricing.input_cost_per_million == base_pricing.input_cost_per_million
                && pricing.output_cost_per_million == base_pricing.output_cost_per_million
                && pricing.cache_read_cost_per_million == base_pricing.cache_read_cost_per_million
                && pricing.cache_creation_cost_per_million
                    == base_pricing.cache_creation_cost_per_million
            {
                return Ok(target.to_string());
            }
        }
    }
    Ok(model.to_string())
}

fn merged_reasoning_suffixes_for_filter(
    conn: &impl PricingLookup,
    model: &str,
) -> Result<Vec<String>, AppError> {
    if statistics_model_with(conn, model)? != model {
        return Ok(Vec::new());
    }
    let mut candidate_suffixes: Vec<String> = REASONING_EFFORT_SUFFIXES
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let tiered_probe = format!("{model}-tiered");
    if strip_statistics_tiered_suffix(&tiered_probe).is_some() {
        candidate_suffixes.push("-tiered".to_string());
        for effort in REASONING_EFFORT_SUFFIXES {
            candidate_suffixes.push(format!("-tiered{effort}"));
        }
    }
    let mut matched = Vec::new();
    for suffix in candidate_suffixes {
        let variant = format!("{model}{suffix}");
        if statistics_model_with(conn, &variant)? == model {
            matched.push(suffix);
        }
    }
    Ok(matched)
}

fn strip_model_prefix_sql(expr: &str) -> String {
    format!("REPLACE(TRIM({expr}), RTRIM(TRIM({expr}), REPLACE(TRIM({expr}), '/', '')), '')")
}

fn session_proxy_model_match_sql(
    proxy_request_id: &str,
    proxy_model: &str,
    proxy_request_model: &str,
    session_model: &str,
    session_app_type: &str,
    session_data_source: &str,
) -> String {
    let p_model = strip_model_prefix_sql(proxy_model);
    let s_model = strip_model_prefix_sql(session_model);
    let p_req_model = strip_model_prefix_sql(proxy_request_model);
    format!(
        "(
            (
                NULLIF({p_model}, '') IS NOT NULL
                AND NULLIF({s_model}, '') IS NOT NULL
                AND LOWER({p_model}) = LOWER({s_model})
            )
            OR LOWER(TRIM({proxy_model})) = 'unknown'
            OR LOWER(TRIM({session_model})) = 'unknown'
            OR (
                (
                    ({session_app_type} = 'codex' AND {session_data_source} = 'codex_session')
                    OR (
                        {session_app_type} = 'claude'
                        AND {session_data_source} = 'session_log'
                        AND {proxy_request_id} NOT LIKE 'session:%'
                    )
                )
                AND NULLIF({p_req_model}, '') IS NOT NULL
                AND LOWER({p_req_model}) <> 'unknown'
                AND NULLIF({s_model}, '') IS NOT NULL
                AND LOWER({p_req_model}) = LOWER({s_model})
            )
        )"
    )
}

pub(crate) fn effective_usage_log_filter(log_alias: &str) -> String {
    let data_source = data_source_expr(log_alias);
    let proxy_data_source = data_source_expr("proxy_dedup");
    let app_type_match =
        dedup_app_type_match_sql("proxy_dedup.app_type", &format!("{log_alias}.app_type"));
    let model_match = session_proxy_model_match_sql(
        "proxy_dedup.request_id",
        "proxy_dedup.model",
        "proxy_dedup.request_model",
        &format!("{log_alias}.model"),
        &format!("{log_alias}.app_type"),
        &data_source,
    );
    format!(
        "NOT (
            {data_source} IN ('session_log', 'codex_session', 'gemini_session', 'opencode_session')
            AND EXISTS (
                SELECT 1
                FROM proxy_request_logs proxy_dedup
                WHERE {proxy_data_source} = 'proxy'
                  AND {app_type_match}
                  AND proxy_dedup.status_code >= 200
                  AND proxy_dedup.status_code < 300
                  AND proxy_dedup.input_tokens = {log_alias}.input_tokens
                  AND proxy_dedup.output_tokens = {log_alias}.output_tokens
                  AND proxy_dedup.cache_read_tokens = {log_alias}.cache_read_tokens
                  AND (
                      proxy_dedup.cache_creation_tokens = {log_alias}.cache_creation_tokens
                      OR (
                          {log_alias}.cache_creation_tokens = 0
                          AND {data_source} IN ('codex_session', 'gemini_session', 'opencode_session')
                      )
                      OR (
                          proxy_dedup.cache_creation_tokens = 0
                          AND proxy_dedup.input_token_semantics = {INPUT_TOKEN_SEMANTICS_LEGACY}
                          AND {data_source} = 'codex_session'
                      )
                  )
                  AND proxy_dedup.created_at BETWEEN
                      {log_alias}.created_at - {SESSION_PROXY_DEDUP_WINDOW_SECONDS}
                      AND {log_alias}.created_at + {SESSION_PROXY_DEDUP_WINDOW_SECONDS}
                  AND {model_match}
            )
        )"
    )
}

const DEDUP_SESSION_SOURCES_SQL: &str =
    "'session_log', 'codex_session', 'gemini_session', 'opencode_session'";

pub(crate) fn effective_usage_log_filter_for_range(
    conn: &Connection,
    log_alias: &str,
    start_date: Option<i64>,
    end_date: Option<i64>,
) -> Result<String, AppError> {
    let lo = start_date
        .map(|v| v.saturating_sub(SESSION_PROXY_DEDUP_WINDOW_SECONDS))
        .unwrap_or(i64::MIN / 2);
    let hi = end_date
        .map(|v| v.saturating_add(SESSION_PROXY_DEDUP_WINDOW_SECONDS))
        .unwrap_or(i64::MAX / 2);
    let data_source = data_source_expr("c");
    let (proxy_count, session_count): (i64, i64) = conn.query_row(
        &format!(
            "SELECT
                COALESCE(SUM(CASE WHEN {data_source} = 'proxy'
                    AND c.status_code >= 200 AND c.status_code < 300 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN {data_source} IN ({DEDUP_SESSION_SOURCES_SQL})
                    THEN 1 ELSE 0 END), 0)
             FROM proxy_request_logs c
             WHERE c.created_at BETWEEN ?1 AND ?2"
        ),
        rusqlite::params![lo, hi],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;

    if proxy_count == 0 || session_count == 0 {
        return Ok("1 = 1".to_string());
    }
    if proxy_count > session_count {
        return Ok(effective_usage_log_filter(log_alias));
    }

    let dp_source = data_source_expr("dedup_p");
    let ds_source = data_source_expr("dedup_s");
    let model_match = session_proxy_model_match_sql(
        "dedup_p.request_id",
        "dedup_p.model",
        "dedup_p.request_model",
        "dedup_s.model",
        "dedup_s.app_type",
        &ds_source,
    );
    Ok(format!(
        "{log_alias}.rowid NOT IN (
            SELECT dedup_s.rowid
            FROM proxy_request_logs dedup_p
            JOIN proxy_request_logs dedup_s
              ON dedup_s.app_type IN (
                     dedup_p.app_type,
                     CASE WHEN dedup_p.app_type = 'claude-desktop' THEN 'claude' ELSE dedup_p.app_type END
                 )
             AND {ds_source} IN ({DEDUP_SESSION_SOURCES_SQL})
             AND dedup_s.input_tokens = dedup_p.input_tokens
             AND dedup_s.output_tokens = dedup_p.output_tokens
             AND dedup_s.cache_read_tokens = dedup_p.cache_read_tokens
             AND dedup_s.created_at BETWEEN
                 dedup_p.created_at - {SESSION_PROXY_DEDUP_WINDOW_SECONDS}
                 AND dedup_p.created_at + {SESSION_PROXY_DEDUP_WINDOW_SECONDS}
             AND (
                 dedup_p.cache_creation_tokens = dedup_s.cache_creation_tokens
                 OR (
                     dedup_s.cache_creation_tokens = 0
                     AND {ds_source} IN ('codex_session', 'gemini_session', 'opencode_session')
                 )
                 OR (
                     dedup_p.cache_creation_tokens = 0
                     AND dedup_p.input_token_semantics = {INPUT_TOKEN_SEMANTICS_LEGACY}
                     AND {ds_source} = 'codex_session'
                 )
             )
             AND {model_match}
            WHERE {dp_source} = 'proxy'
              AND dedup_p.status_code >= 200
              AND dedup_p.status_code < 300
              AND dedup_p.created_at BETWEEN {lo} AND {hi}
        )"
    ))
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DedupKey<'a> {
    pub app_type: &'a str,
    pub data_source: &'a str,
    pub model: &'a str,
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub cache_read_tokens: u32,
    pub cache_creation_tokens: u32,
    pub created_at: i64,
}

pub(crate) fn should_skip_session_insert(
    conn: &Connection,
    request_id: &str,
    key: &DedupKey,
) -> Result<bool, AppError> {
    if proxy_request_id_exists(conn, request_id)? {
        return Ok(true);
    }
    has_matching_proxy_usage_log(conn, key)
}

pub(crate) fn proxy_request_id_exists(
    conn: &Connection,
    request_id: &str,
) -> Result<bool, AppError> {
    conn.prepare_cached("SELECT EXISTS(SELECT 1 FROM proxy_request_logs WHERE request_id = ?1)")
        .and_then(|mut stmt| stmt.query_row(params![request_id], |row| row.get::<_, bool>(0)))
        .map_err(|e| AppError::Database(format!("查询 request_id 失败: {e}")))
}

static MATCHING_PROXY_USAGE_LOG_SQL: LazyLock<String> = LazyLock::new(|| {
    let l_data_source = data_source_expr("l");
    let app_type_match = dedup_app_type_match_sql("l.app_type", "?1");
    let model_match = session_proxy_model_match_sql(
        "l.request_id",
        "l.model",
        "l.request_model",
        "?2",
        "?1",
        "?11",
    );
    format!(
        "SELECT EXISTS (
            SELECT 1
            FROM proxy_request_logs l
            WHERE {l_data_source} = 'proxy'
              AND {app_type_match}
              AND l.status_code >= 200
              AND l.status_code < 300
              AND l.input_tokens = ?3
              AND l.output_tokens = ?4
              AND l.cache_read_tokens = ?5
              AND (
                  l.cache_creation_tokens = ?6
                  OR ?9 = 1
                  OR (
                      ?10 = 1
                      AND l.cache_creation_tokens = 0
                      AND l.input_token_semantics = {INPUT_TOKEN_SEMANTICS_LEGACY}
                  )
              )
              AND l.created_at BETWEEN ?7 - ?8 AND ?7 + ?8
              AND {model_match}
        )"
    )
});

pub(crate) fn has_matching_proxy_usage_log(
    conn: &Connection,
    key: &DedupKey,
) -> Result<bool, AppError> {
    let allow_missing_cache_creation =
        matches!(key.app_type, "codex" | "gemini" | "opencode") && key.cache_creation_tokens == 0;
    let allow_legacy_proxy_cache_creation = key.app_type == "codex";

    conn.prepare_cached(&MATCHING_PROXY_USAGE_LOG_SQL)
        .and_then(|mut stmt| {
            stmt.query_row(
                params![
                    key.app_type,
                    key.model,
                    key.input_tokens as i64,
                    key.output_tokens as i64,
                    key.cache_read_tokens as i64,
                    key.cache_creation_tokens as i64,
                    key.created_at,
                    SESSION_PROXY_DEDUP_WINDOW_SECONDS,
                    allow_missing_cache_creation as i64,
                    allow_legacy_proxy_cache_creation as i64,
                    key.data_source,
                ],
                |row| row.get::<_, bool>(0),
            )
        })
        .map_err(|e| AppError::Database(format!("查询重复代理用量日志失败: {e}")))
}

pub(crate) fn has_recent_grokbuild_proxy_activity(
    conn: &Connection,
    created_at: i64,
) -> Result<bool, AppError> {
    let l_data_source = data_source_expr("l");
    let sql = format!(
        "SELECT EXISTS (
            SELECT 1
            FROM proxy_request_logs l
            WHERE {l_data_source} = 'proxy'
              AND l.app_type = 'grokbuild'
              AND l.created_at BETWEEN ?1 - ?2 AND ?1 + ?2
        )"
    );
    conn.query_row(
        &sql,
        params![created_at, SESSION_PROXY_DEDUP_WINDOW_SECONDS],
        |row| row.get::<_, bool>(0),
    )
    .map_err(|e| AppError::Database(format!("查询 Grok 接管活动失败: {e}")))
}

static SUSPECTED_CODEX_DUPLICATE_SQL: LazyLock<String> = LazyLock::new(|| {
    let data_source = data_source_expr("l");
    format!(
        "SELECT EXISTS (
            SELECT 1
            FROM proxy_request_logs l
            WHERE l.app_type = 'codex'
              AND {data_source} = 'codex_session'
              AND l.request_id <> ?1
              AND LOWER(l.model) = LOWER(?2)
              AND l.input_tokens = ?3
              AND l.output_tokens = ?4
              AND l.cache_read_tokens = ?5
              AND l.created_at BETWEEN ?6 - ?7 AND ?6 + ?7
        )"
    )
});

pub(crate) fn has_suspected_codex_session_duplicate(
    conn: &Connection,
    request_id: &str,
    key: &DedupKey,
) -> Result<bool, AppError> {
    conn.prepare_cached(&SUSPECTED_CODEX_DUPLICATE_SQL)
        .and_then(|mut stmt| {
            stmt.query_row(
                params![
                    request_id,
                    key.model,
                    key.input_tokens as i64,
                    key.output_tokens as i64,
                    key.cache_read_tokens as i64,
                    key.created_at,
                    SESSION_PROXY_DEDUP_WINDOW_SECONDS,
                ],
                |row| row.get::<_, bool>(0),
            )
        })
        .map_err(|error| AppError::Database(format!("查询疑似重复 Codex 会话用量失败: {error}")))
}

#[derive(Debug, Clone, Default)]
struct RollupDateBounds {
    start: Option<String>,
    end: Option<String>,
    is_empty: bool,
}

fn local_datetime_from_timestamp(ts: i64) -> Result<chrono::DateTime<Local>, AppError> {
    Local
        .timestamp_opt(ts, 0)
        .single()
        .ok_or_else(|| AppError::Database(format!("无法解析本地时间戳: {ts}")))
}

fn compute_rollup_date_bounds(
    start_ts: Option<i64>,
    end_ts: Option<i64>,
) -> Result<RollupDateBounds, AppError> {
    let start = match start_ts {
        Some(ts) => {
            let local = local_datetime_from_timestamp(ts)?;
            let day = local.date_naive();
            if local.time().num_seconds_from_midnight() == 0 {
                Some(day.format("%Y-%m-%d").to_string())
            } else {
                day.succ_opt()
                    .map(|next| next.format("%Y-%m-%d").to_string())
            }
        }
        None => None,
    };

    let end = match end_ts {
        Some(ts) => {
            let local = local_datetime_from_timestamp(ts)?;
            let day = local.date_naive();
            if local.time().hour() == 23 && local.time().minute() == 59 {
                Some(day.format("%Y-%m-%d").to_string())
            } else {
                day.pred_opt()
                    .map(|prev| prev.format("%Y-%m-%d").to_string())
            }
        }
        None => None,
    };

    let is_empty = matches!((&start, &end), (Some(start), Some(end)) if start > end);

    Ok(RollupDateBounds {
        start,
        end,
        is_empty,
    })
}

fn push_rollup_date_filters(conditions: &mut SqlWhere, column: &str, bounds: &RollupDateBounds) {
    if bounds.is_empty {
        conditions.push_condition("1 = 0");
        return;
    }

    if let Some(start) = &bounds.start {
        conditions.push(format!("{column} >= ?"), start.clone());
    }

    if let Some(end) = &bounds.end {
        conditions.push(format!("{column} <= ?"), end.clone());
    }
}

fn local_day_start_rfc3339(day: NaiveDate) -> String {
    let local_midnight = day
        .and_hms_opt(0, 0, 0)
        .and_then(|naive| match Local.from_local_datetime(&naive) {
            chrono::LocalResult::Single(dt) => Some(dt),
            chrono::LocalResult::Ambiguous(earliest, _) => Some(earliest),
            chrono::LocalResult::None => None,
        })
        .unwrap_or_else(Local::now);

    local_midnight.to_rfc3339()
}

fn align_ts_to_local_bucket(ts: i64, bucket_seconds: i64) -> Result<i64, AppError> {
    let local = local_datetime_from_timestamp(ts)?;
    let secs_from_midnight = local.time().num_seconds_from_midnight() as i64;
    let remainder = secs_from_midnight.rem_euclid(bucket_seconds);
    Ok(ts - remainder)
}

impl Database {
    /// 获取使用量汇总
    pub fn get_usage_summary(
        &self,
        start_date: Option<i64>,
        end_date: Option<i64>,
        app_type: Option<&str>,
        model: Option<&str>,
    ) -> Result<UsageSummary, AppError> {
        let conn = lock_conn!(self.conn);

        let filter = UsageFilter {
            app_type,
            model,
            pricing: OnceCell::new(),
        };
        let (where_clause, params_vec) = filter
            .detail_where(&conn, start_date, end_date)?
            .into_where();

        let rollup_bounds = compute_rollup_date_bounds(start_date, end_date)?;
        let (rollup_where, rollup_params) =
            filter.rollup_where(&conn, &rollup_bounds)?.into_where();

        let fresh_input_detail = fresh_input_sql("l");
        let fresh_input_rollup = fresh_input_sql("r");
        let sql = format!(
            "SELECT
                COALESCE(d.total_requests, 0) + COALESCE(r.total_requests, 0),
                COALESCE(d.total_cost, 0) + COALESCE(r.total_cost, 0),
                COALESCE(d.total_input_tokens, 0) + COALESCE(r.total_input_tokens, 0),
                COALESCE(d.total_output_tokens, 0) + COALESCE(r.total_output_tokens, 0),
                COALESCE(d.total_cache_creation_tokens, 0) + COALESCE(r.total_cache_creation_tokens, 0),
                COALESCE(d.total_cache_read_tokens, 0) + COALESCE(r.total_cache_read_tokens, 0),
                COALESCE(d.success_count, 0) + COALESCE(r.success_count, 0)
            FROM
                (SELECT
                    COUNT(*) as total_requests,
                    COALESCE(SUM(CAST(l.total_cost_usd AS REAL)), 0) as total_cost,
                    COALESCE(SUM({fresh_input_detail}), 0) as total_input_tokens,
                    COALESCE(SUM(l.output_tokens), 0) as total_output_tokens,
                    COALESCE(SUM(l.cache_creation_tokens), 0) as total_cache_creation_tokens,
                    COALESCE(SUM(l.cache_read_tokens), 0) as total_cache_read_tokens,
                    COALESCE(SUM(CASE WHEN l.status_code >= 200 AND l.status_code < 300 THEN 1 ELSE 0 END), 0) as success_count
                 FROM proxy_request_logs l {where_clause}) d,
                (SELECT
                    COALESCE(SUM(r.request_count), 0) as total_requests,
                    COALESCE(SUM(CAST(r.total_cost_usd AS REAL)), 0) as total_cost,
                    COALESCE(SUM({fresh_input_rollup}), 0) as total_input_tokens,
                    COALESCE(SUM(r.output_tokens), 0) as total_output_tokens,
                    COALESCE(SUM(r.cache_creation_tokens), 0) as total_cache_creation_tokens,
                    COALESCE(SUM(r.cache_read_tokens), 0) as total_cache_read_tokens,
                    COALESCE(SUM(r.success_count), 0) as success_count
                 FROM usage_daily_rollups r {rollup_where}) r"
        );

        let mut all_params: Vec<Box<dyn rusqlite::ToSql>> = params_vec;
        all_params.extend(rollup_params);
        let param_refs: Vec<&dyn rusqlite::ToSql> = all_params.iter().map(|p| p.as_ref()).collect();

        let result = conn.query_row(&sql, param_refs.as_slice(), usage_summary_from_row)?;
        Ok(result)
    }

    /// 按 app_type 拆分的使用量汇总，按 real_total_tokens 降序
    pub fn get_usage_summary_by_app(
        &self,
        start_date: Option<i64>,
        end_date: Option<i64>,
        model: Option<&str>,
    ) -> Result<Vec<UsageSummaryByApp>, AppError> {
        let conn = lock_conn!(self.conn);

        let filter = UsageFilter {
            app_type: None,
            model,
            pricing: OnceCell::new(),
        };
        let (detail_where, detail_params) = filter
            .detail_where(&conn, start_date, end_date)?
            .into_where();

        let rollup_bounds = compute_rollup_date_bounds(start_date, end_date)?;
        let (rollup_where, rollup_params) =
            filter.rollup_where(&conn, &rollup_bounds)?.into_where();

        let fresh_input_detail = fresh_input_sql("l");
        let fresh_input_rollup = fresh_input_sql("r");
        let detail_app_type = folded_app_type_sql("l.app_type");
        let rollup_app_type = folded_app_type_sql("r.app_type");

        let sql = format!(
            "SELECT app_type,
                SUM(req_count) as req_count,
                SUM(cost) as cost,
                SUM(input_t) as input_t,
                SUM(output_t) as output_t,
                SUM(cache_create_t) as cache_create_t,
                SUM(cache_read_t) as cache_read_t,
                SUM(success_count) as success_count
            FROM (
                SELECT {detail_app_type} as app_type,
                    COUNT(*) as req_count,
                    COALESCE(SUM(CAST(l.total_cost_usd AS REAL)), 0) as cost,
                    COALESCE(SUM({fresh_input_detail}), 0) as input_t,
                    COALESCE(SUM(l.output_tokens), 0) as output_t,
                    COALESCE(SUM(l.cache_creation_tokens), 0) as cache_create_t,
                    COALESCE(SUM(l.cache_read_tokens), 0) as cache_read_t,
                    COALESCE(SUM(CASE WHEN l.status_code >= 200 AND l.status_code < 300 THEN 1 ELSE 0 END), 0) as success_count
                FROM proxy_request_logs l {detail_where}
                GROUP BY l.app_type
                UNION ALL
                SELECT {rollup_app_type} as app_type,
                    COALESCE(SUM(r.request_count), 0),
                    COALESCE(SUM(CAST(r.total_cost_usd AS REAL)), 0),
                    COALESCE(SUM({fresh_input_rollup}), 0),
                    COALESCE(SUM(r.output_tokens), 0),
                    COALESCE(SUM(r.cache_creation_tokens), 0),
                    COALESCE(SUM(r.cache_read_tokens), 0),
                    COALESCE(SUM(r.success_count), 0)
                FROM usage_daily_rollups r {rollup_where}
                GROUP BY r.app_type
            )
            GROUP BY app_type"
        );

        let mut combined: Vec<Box<dyn rusqlite::ToSql>> = detail_params;
        combined.extend(rollup_params);
        let refs: Vec<&dyn rusqlite::ToSql> = combined.iter().map(|p| p.as_ref()).collect();

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(refs.as_slice(), |row| {
            let app_type: String = row.get(0)?;
            let total_requests: i64 = row.get(1)?;
            let total_cost: f64 = row.get(2)?;
            let total_input_tokens: i64 = row.get(3)?;
            let total_output_tokens: i64 = row.get(4)?;
            let total_cache_creation_tokens: i64 = row.get(5)?;
            let total_cache_read_tokens: i64 = row.get(6)?;
            let success_count: i64 = row.get(7)?;

            let success_rate = if total_requests > 0 {
                (success_count as f32 / total_requests as f32) * 100.0
            } else {
                0.0
            };
            let (real_total_tokens, cache_hit_rate) = derive_real_total_and_hit_rate(
                total_input_tokens.max(0) as u64,
                total_output_tokens.max(0) as u64,
                total_cache_creation_tokens.max(0) as u64,
                total_cache_read_tokens.max(0) as u64,
            );

            Ok(UsageSummaryByApp {
                app_type,
                summary: UsageSummary {
                    total_requests: total_requests.max(0) as u64,
                    total_cost: format!("{total_cost:.6}"),
                    total_input_tokens: total_input_tokens.max(0) as u64,
                    total_output_tokens: total_output_tokens.max(0) as u64,
                    total_cache_creation_tokens: total_cache_creation_tokens.max(0) as u64,
                    total_cache_read_tokens: total_cache_read_tokens.max(0) as u64,
                    success_rate,
                    real_total_tokens,
                    cache_hit_rate,
                },
            })
        })?;

        let mut summaries = Vec::new();
        for row in rows {
            let item = row?;
            if item.summary.total_requests == 0 && item.summary.real_total_tokens == 0 {
                continue;
            }
            summaries.push(item);
        }
        summaries.sort_by(|a, b| {
            b.summary
                .real_total_tokens
                .cmp(&a.summary.real_total_tokens)
        });
        Ok(summaries)
    }

    /// 获取趋势统计（默认 <=24h 按小时，>24h 按天；`date` 为本地 RFC3339 时间戳）
    pub fn get_usage_trends(
        &self,
        start_date: Option<i64>,
        end_date: Option<i64>,
        app_type: Option<&str>,
        model: Option<&str>,
    ) -> Result<Vec<DailyStats>, AppError> {
        self.get_usage_trends_with_bucket(start_date, end_date, app_type, model, None)
    }

    /// 获取趋势统计，支持可选的自定义日内时间桶大小 `bucket_seconds`（60..86400 秒，按本地时钟整点对齐）。
    ///
    /// 当跨度 >24h 且请求日内细分桶时，若该区间包含已归档的 `usage_daily_rollups` 记录，
    /// 会自动回退为按天聚合以避免遗漏历史归档数据。
    pub fn get_usage_trends_with_bucket(
        &self,
        start_date: Option<i64>,
        end_date: Option<i64>,
        app_type: Option<&str>,
        model: Option<&str>,
        bucket_seconds: Option<i64>,
    ) -> Result<Vec<DailyStats>, AppError> {
        let conn = lock_conn!(self.conn);
        let filter = UsageFilter {
            app_type,
            model,
            pricing: OnceCell::new(),
        };

        let end_ts = end_date.unwrap_or_else(|| Local::now().timestamp());
        let mut start_ts = start_date.unwrap_or_else(|| end_ts - 24 * 60 * 60);

        if start_ts >= end_ts {
            start_ts = end_ts - 24 * 60 * 60;
        }

        let duration = end_ts - start_ts;
        let requested_subday_bucket = bucket_seconds.filter(|&s| (60..86_400).contains(&s));

        let subday_bucket_secs = if let Some(sec) = requested_subday_bucket {
            let aligned = align_ts_to_local_bucket(start_ts, sec)?;
            let span = (end_ts - aligned).max(0);
            let estimated_buckets = ((span + sec - 1) / sec).max(1);
            if estimated_buckets <= 240 {
                if duration > 24 * 60 * 60 {
                    // Check if archived daily rollups exist in this span; if so, fall back to daily
                    let start_day_str = local_datetime_from_timestamp(start_ts)?
                        .date_naive()
                        .format("%Y-%m-%d")
                        .to_string();
                    let end_day_str = local_datetime_from_timestamp(end_ts)?
                        .date_naive()
                        .format("%Y-%m-%d")
                        .to_string();
                    let span_bounds = RollupDateBounds {
                        start: Some(start_day_str),
                        end: Some(end_day_str),
                        is_empty: false,
                    };
                    let (rw, rp) = filter.rollup_where(&conn, &span_bounds)?.into_where();
                    let rp_refs: Vec<&dyn rusqlite::ToSql> =
                        rp.iter().map(|p| p.as_ref()).collect();
                    let has_rollups: bool = conn.query_row(
                        &format!("SELECT EXISTS(SELECT 1 FROM usage_daily_rollups r {rw})"),
                        rp_refs.as_slice(),
                        |row| row.get(0),
                    )?;
                    if has_rollups {
                        None
                    } else {
                        Some((sec, aligned, estimated_buckets))
                    }
                } else {
                    Some((sec, aligned, estimated_buckets))
                }
            } else if duration <= 24 * 60 * 60 {
                let sec = 60 * 60;
                let count = ((duration + sec - 1) / sec).max(1);
                Some((sec, start_ts, count))
            } else {
                None
            }
        } else if duration <= 24 * 60 * 60 {
            let sec = 60 * 60;
            let count = if duration <= 0 {
                1
            } else {
                ((duration + sec - 1) / sec).max(1)
            };
            Some((sec, start_ts, count))
        } else {
            None
        };

        if let Some((bucket_secs, aligned_start, bucket_count)) = subday_bucket_secs {
            let mut extra = SqlWhere::default();
            filter.push_to(&conn, &mut extra, "l")?;
            let (extra_filter, extra_params) = extra.into_and();

            let effective_filter =
                effective_usage_log_filter_for_range(&conn, "l", Some(start_ts), Some(end_ts))?;
            let fresh_input = fresh_input_sql("l");
            let sql = format!(
                "SELECT
                    MIN(MAX(CAST((l.created_at - ?5) / ?3 AS INTEGER), 0), ?4) as bucket_idx,
                    COUNT(*) as request_count,
                    COALESCE(SUM(CAST(l.total_cost_usd AS REAL)), 0) as total_cost,
                    COALESCE(SUM({fresh_input} + l.output_tokens), 0) as total_tokens,
                    COALESCE(SUM({fresh_input}), 0) as total_input_tokens,
                    COALESCE(SUM(l.output_tokens), 0) as total_output_tokens,
                    COALESCE(SUM(l.cache_creation_tokens), 0) as total_cache_creation_tokens,
                    COALESCE(SUM(l.cache_read_tokens), 0) as total_cache_read_tokens
                FROM proxy_request_logs l
                WHERE l.created_at >= ?1 AND l.created_at <= ?2
                  AND {effective_filter} {extra_filter}
                GROUP BY bucket_idx
                ORDER BY bucket_idx ASC"
            );

            let mut stmt = conn.prepare(&sql)?;
            let mut map: HashMap<i64, DailyStats> = HashMap::new();
            let mut all_params: Vec<Box<dyn rusqlite::ToSql>> = vec![
                Box::new(start_ts),
                Box::new(end_ts),
                Box::new(bucket_secs),
                Box::new(bucket_count - 1),
                Box::new(aligned_start),
            ];
            all_params.extend(extra_params);
            let param_refs: Vec<&dyn rusqlite::ToSql> =
                all_params.iter().map(|p| p.as_ref()).collect();
            let rows = stmt.query_map(param_refs.as_slice(), |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    DailyStats {
                        date: String::new(),
                        request_count: row.get::<_, i64>(1)?.max(0) as u64,
                        total_cost: format!("{:.6}", row.get::<_, f64>(2)?),
                        total_tokens: row.get::<_, i64>(3)?.max(0) as u64,
                        total_input_tokens: row.get::<_, i64>(4)?.max(0) as u64,
                        total_output_tokens: row.get::<_, i64>(5)?.max(0) as u64,
                        total_cache_creation_tokens: row.get::<_, i64>(6)?.max(0) as u64,
                        total_cache_read_tokens: row.get::<_, i64>(7)?.max(0) as u64,
                    },
                ))
            })?;
            for row in rows {
                let (bucket_idx, stat) = row?;
                map.insert(bucket_idx, stat);
            }

            let mut stats = Vec::with_capacity(bucket_count as usize);
            for i in 0..bucket_count {
                let bucket_start_ts = aligned_start + i * bucket_secs;
                let bucket_start = local_datetime_from_timestamp(bucket_start_ts)?;
                let date = bucket_start.to_rfc3339();
                if let Some(mut stat) = map.remove(&i) {
                    stat.date = date;
                    stats.push(stat);
                } else {
                    stats.push(DailyStats {
                        date,
                        request_count: 0,
                        total_cost: "0.000000".to_string(),
                        total_tokens: 0,
                        total_input_tokens: 0,
                        total_output_tokens: 0,
                        total_cache_creation_tokens: 0,
                        total_cache_read_tokens: 0,
                    });
                }
            }
            return Ok(stats);
        }

        let start_day = local_datetime_from_timestamp(start_ts)?.date_naive();
        let end_day = local_datetime_from_timestamp(end_ts)?.date_naive();
        let bucket_count = (end_day.signed_duration_since(start_day).num_days() + 1).max(0) as usize;

        let mut extra = SqlWhere::default();
        filter.push_to(&conn, &mut extra, "l")?;
        let (extra_filter, extra_params) = extra.into_and();

        let effective_filter =
            effective_usage_log_filter_for_range(&conn, "l", Some(start_ts), Some(end_ts))?;
        let fresh_input = fresh_input_sql("l");
        let detail_sql = format!(
            "SELECT
                date(l.created_at, 'unixepoch', 'localtime') as bucket_date,
                COUNT(*) as request_count,
                COALESCE(SUM(CAST(l.total_cost_usd AS REAL)), 0) as total_cost,
                COALESCE(SUM({fresh_input} + l.output_tokens), 0) as total_tokens,
                COALESCE(SUM({fresh_input}), 0) as total_input_tokens,
                COALESCE(SUM(l.output_tokens), 0) as total_output_tokens,
                COALESCE(SUM(l.cache_creation_tokens), 0) as total_cache_creation_tokens,
                COALESCE(SUM(l.cache_read_tokens), 0) as total_cache_read_tokens
            FROM proxy_request_logs l
            WHERE l.created_at >= ?1 AND l.created_at <= ?2
              AND {effective_filter} {extra_filter}
            GROUP BY bucket_date
            ORDER BY bucket_date ASC"
        );

        let mut detail_stmt = conn.prepare(&detail_sql)?;
        let mut map: HashMap<NaiveDate, DailyStats> = HashMap::new();
        let mut detail_all_params: Vec<Box<dyn rusqlite::ToSql>> =
            vec![Box::new(start_ts), Box::new(end_ts)];
        detail_all_params.extend(extra_params);
        let detail_param_refs: Vec<&dyn rusqlite::ToSql> =
            detail_all_params.iter().map(|p| p.as_ref()).collect();
        let detail_rows = detail_stmt.query_map(detail_param_refs.as_slice(), |row| {
            Ok((
                row.get::<_, String>(0)?,
                DailyStats {
                    date: String::new(),
                    request_count: row.get::<_, i64>(1)?.max(0) as u64,
                    total_cost: format!("{:.6}", row.get::<_, f64>(2)?),
                    total_tokens: row.get::<_, i64>(3)?.max(0) as u64,
                    total_input_tokens: row.get::<_, i64>(4)?.max(0) as u64,
                    total_output_tokens: row.get::<_, i64>(5)?.max(0) as u64,
                    total_cache_creation_tokens: row.get::<_, i64>(6)?.max(0) as u64,
                    total_cache_read_tokens: row.get::<_, i64>(7)?.max(0) as u64,
                },
            ))
        })?;

        for row in detail_rows {
            let (bucket_date, stat) = row?;
            let date = NaiveDate::parse_from_str(&bucket_date, "%Y-%m-%d")
                .map_err(|err| AppError::Database(format!("解析趋势日期失败: {err}")))?;
            map.insert(date, stat);
        }

        let rollup_bounds = compute_rollup_date_bounds(Some(start_ts), Some(end_ts))?;
        let (rollup_where, rollup_params) =
            filter.rollup_where(&conn, &rollup_bounds)?.into_where();

        let fresh_input_rollup = fresh_input_sql("r");
        let rollup_sql = format!(
            "SELECT
                r.date,
                COALESCE(SUM(r.request_count), 0),
                COALESCE(SUM(CAST(r.total_cost_usd AS REAL)), 0),
                COALESCE(SUM({fresh_input_rollup} + r.output_tokens), 0),
                COALESCE(SUM({fresh_input_rollup}), 0),
                COALESCE(SUM(r.output_tokens), 0),
                COALESCE(SUM(r.cache_creation_tokens), 0),
                COALESCE(SUM(r.cache_read_tokens), 0)
            FROM usage_daily_rollups r
            {rollup_where}
            GROUP BY r.date
            ORDER BY r.date ASC"
        );

        let mut rollup_stmt = conn.prepare(&rollup_sql)?;
        let rollup_param_refs: Vec<&dyn rusqlite::ToSql> =
            rollup_params.iter().map(|param| param.as_ref()).collect();
        let rollup_rows = rollup_stmt.query_map(rollup_param_refs.as_slice(), |row| {
            Ok((
                row.get::<_, String>(0)?,
                (
                    row.get::<_, i64>(1)?.max(0) as u64,
                    row.get::<_, f64>(2)?,
                    row.get::<_, i64>(3)?.max(0) as u64,
                    row.get::<_, i64>(4)?.max(0) as u64,
                    row.get::<_, i64>(5)?.max(0) as u64,
                    row.get::<_, i64>(6)?.max(0) as u64,
                    row.get::<_, i64>(7)?.max(0) as u64,
                ),
            ))
        })?;

        for row in rollup_rows {
            let (bucket_date, (req, cost, tok, inp, out, cc, cr)) = row?;
            let date = NaiveDate::parse_from_str(&bucket_date, "%Y-%m-%d")
                .map_err(|err| AppError::Database(format!("解析 rollup 趋势日期失败: {err}")))?;
            let entry = map.entry(date).or_insert_with(|| DailyStats {
                date: String::new(),
                request_count: 0,
                total_cost: "0.000000".to_string(),
                total_tokens: 0,
                total_input_tokens: 0,
                total_output_tokens: 0,
                total_cache_creation_tokens: 0,
                total_cache_read_tokens: 0,
            });
            entry.request_count += req;
            let existing_cost: f64 = entry.total_cost.parse().unwrap_or(0.0);
            entry.total_cost = format!("{:.6}", existing_cost + cost);
            entry.total_tokens += tok;
            entry.total_input_tokens += inp;
            entry.total_output_tokens += out;
            entry.total_cache_creation_tokens += cc;
            entry.total_cache_read_tokens += cr;
        }

        let mut stats = Vec::with_capacity(bucket_count);
        let mut current_day = start_day;
        for _ in 0..bucket_count {
            let date = local_day_start_rfc3339(current_day);
            if let Some(mut stat) = map.remove(&current_day) {
                stat.date = date;
                stats.push(stat);
            } else {
                stats.push(DailyStats {
                    date,
                    request_count: 0,
                    total_cost: "0.000000".to_string(),
                    total_tokens: 0,
                    total_input_tokens: 0,
                    total_output_tokens: 0,
                    total_cache_creation_tokens: 0,
                    total_cache_read_tokens: 0,
                });
            }
            current_day = current_day.succ_opt().unwrap_or(current_day);
        }

        Ok(stats)
    }

    /// 最早有用量记录的本地日期（`YYYY-MM-DD`），明细与日聚合同时检查
    pub fn get_usage_first_date(
        &self,
        app_type: Option<&str>,
        model: Option<&str>,
    ) -> Result<Option<String>, AppError> {
        let conn = lock_conn!(self.conn);

        let filter = UsageFilter {
            app_type,
            model,
            pricing: OnceCell::new(),
        };
        let mut detail = SqlWhere::default();
        filter.push_to(&conn, &mut detail, "l")?;
        let (detail_where, detail_params) = detail.into_where();
        let detail_param_refs: Vec<&dyn rusqlite::ToSql> =
            detail_params.iter().map(|p| p.as_ref()).collect();
        let first_detail_ts: Option<i64> = conn.query_row(
            &format!("SELECT MIN(l.created_at) FROM proxy_request_logs l {detail_where}"),
            detail_param_refs.as_slice(),
            |row| row.get(0),
        )?;
        let first_detail = first_detail_ts
            .map(|ts| local_datetime_from_timestamp(ts).map(|dt| dt.date_naive()))
            .transpose()?;

        let mut rollup = SqlWhere::default();
        filter.push_to(&conn, &mut rollup, "r")?;
        let (rollup_where, rollup_params) = rollup.into_where();
        let rollup_param_refs: Vec<&dyn rusqlite::ToSql> =
            rollup_params.iter().map(|p| p.as_ref()).collect();
        let first_rollup_raw: Option<String> = conn.query_row(
            &format!("SELECT MIN(r.date) FROM usage_daily_rollups r {rollup_where}"),
            rollup_param_refs.as_slice(),
            |row| row.get(0),
        )?;
        let first_rollup = first_rollup_raw
            .map(|raw| {
                NaiveDate::parse_from_str(&raw, "%Y-%m-%d")
                    .map_err(|err| AppError::Database(format!("解析 rollup 日期失败: {err}")))
            })
            .transpose()?;

        let first = match (first_detail, first_rollup) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        Ok(first.map(|day| day.format("%Y-%m-%d").to_string()))
    }

    /// 获取模型维度统计，按总花费降序
    pub fn get_model_stats(
        &self,
        start_date: Option<i64>,
        end_date: Option<i64>,
        app_type: Option<&str>,
        model: Option<&str>,
    ) -> Result<Vec<ModelStats>, AppError> {
        let conn = lock_conn!(self.conn);

        let filter = UsageFilter {
            app_type,
            model,
            pricing: OnceCell::new(),
        };
        let (detail_where, detail_params) = filter
            .detail_where(&conn, start_date, end_date)?
            .into_where();

        let rollup_bounds = compute_rollup_date_bounds(start_date, end_date)?;
        let (rollup_where, rollup_params) =
            filter.rollup_where(&conn, &rollup_bounds)?.into_where();

        let real_total_detail = real_total_tokens_sql("l");
        let real_total_rollup = real_total_tokens_sql("r");
        let detail_model = effective_model_sql("l");
        let rollup_model = effective_model_sql("r");
        let fresh_input_detail = fresh_input_sql("l");
        let fresh_input_rollup = fresh_input_sql("r");

        let sql = format!(
            "SELECT
                model,
                SUM(request_count) as request_count,
                SUM(total_tokens) as total_tokens,
                SUM(total_cost) as total_cost,
                SUM(success_count) as success_count,
                SUM(cache_read) as cache_read,
                SUM(cacheable) as cacheable
            FROM (
                SELECT {detail_model} as model,
                    COUNT(*) as request_count,
                    COALESCE(SUM({real_total_detail}), 0) as total_tokens,
                    COALESCE(SUM(CAST(l.total_cost_usd AS REAL)), 0) as total_cost,
                    COALESCE(SUM(CASE WHEN l.status_code >= 200 AND l.status_code < 300 THEN 1 ELSE 0 END), 0) as success_count,
                    COALESCE(SUM(l.cache_read_tokens), 0) as cache_read,
                    COALESCE(SUM(({fresh_input_detail}) + l.cache_creation_tokens + l.cache_read_tokens), 0) as cacheable
                FROM proxy_request_logs l
                {detail_where}
                GROUP BY {detail_model}
                UNION ALL
                SELECT {rollup_model},
                    COALESCE(SUM(r.request_count), 0),
                    COALESCE(SUM({real_total_rollup}), 0),
                    COALESCE(SUM(CAST(r.total_cost_usd AS REAL)), 0),
                    COALESCE(SUM(r.success_count), 0),
                    COALESCE(SUM(r.cache_read_tokens), 0),
                    COALESCE(SUM(({fresh_input_rollup}) + r.cache_creation_tokens + r.cache_read_tokens), 0)
                FROM usage_daily_rollups r
                {rollup_where}
                GROUP BY {rollup_model}
            )
            GROUP BY model
            ORDER BY total_cost DESC"
        );

        let mut stmt = conn.prepare(&sql)?;
        let mut params_refs: Vec<&dyn rusqlite::ToSql> =
            detail_params.iter().map(|p| p.as_ref()).collect();
        params_refs.extend(rollup_params.iter().map(|p| p.as_ref()));

        let rows = stmt.query_map(params_refs.as_slice(), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?.max(0) as u64,
                row.get::<_, i64>(2)?.max(0) as u64,
                row.get::<_, f64>(3)?,
                row.get::<_, i64>(4)?.max(0) as u64,
                row.get::<_, i64>(5)?.max(0) as u64,
                row.get::<_, i64>(6)?.max(0) as u64,
            ))
        })?;

        let mut grouped: HashMap<String, (ModelStats, f64, u64)> = HashMap::new();
        for row in rows {
            let (raw, count, tokens, cost, successes, cache_read, cacheable) = row?;
            let model_name = statistics_model_with(filter.pricing(&conn)?, &raw)?;
            let (stats, total_cost, success_count) =
                grouped.entry(model_name.clone()).or_insert_with(|| {
                    (
                        ModelStats {
                            model: model_name,
                            request_count: 0,
                            total_tokens: 0,
                            total_cost: String::new(),
                            avg_cost_per_request: String::new(),
                            success_rate: 0.0,
                            cache_read_tokens: 0,
                            cacheable_input_tokens: 0,
                        },
                        0.0,
                        0,
                    )
                });
            stats.request_count += count;
            stats.total_tokens += tokens;
            stats.cache_read_tokens += cache_read;
            stats.cacheable_input_tokens += cacheable;
            *total_cost += cost;
            *success_count += successes;
        }

        let mut stats: Vec<_> = grouped
            .into_values()
            .map(|(mut stat, cost, successes)| {
                stat.total_cost = format!("{cost:.6}");
                if stat.request_count > 0 {
                    stat.avg_cost_per_request = format!("{:.6}", cost / stat.request_count as f64);
                    stat.success_rate = successes as f32 / stat.request_count as f32 * 100.0;
                } else {
                    stat.avg_cost_per_request = "0.000000".to_string();
                }
                (stat, cost)
            })
            .collect();
        stats.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.model.cmp(&b.0.model)));
        Ok(stats.into_iter().map(|(stat, _)| stat).collect())
    }

    /// Recalculate stored zero-cost usage rows once pricing becomes available.
    #[allow(dead_code)]
    pub(crate) fn backfill_missing_usage_costs(&self) -> Result<u64, AppError> {
        let conn = lock_conn!(self.conn);
        Self::backfill_missing_usage_costs_on_conn(&conn, None)
    }

    /// Recalculate stored usage costs in both `proxy_request_logs` and
    /// `usage_daily_rollups` using official API unit prices currently loaded in
    /// `model_pricing` (synced from the LiteLLM pricing database).
    ///
    /// Rows whose model has no matching official price are preserved untouched.
    pub(crate) fn recalculate_costs_from_official_pricing(&self) -> Result<(u64, u64), AppError> {
        let conn = lock_conn!(self.conn);
        Self::recalculate_costs_from_official_pricing_on_conn(&conn)
    }

    pub(crate) fn recalculate_costs_from_official_pricing_on_conn(
        conn: &Connection,
    ) -> Result<(u64, u64), AppError> {
        let catalog = PricingCatalog::load(conn)?;
        let mut resolved_cache: HashMap<String, Option<ModelPricing>> = HashMap::new();

        let mut resolve_model = |model_id: &str| -> Option<ModelPricing> {
            if let Some(cached) = resolved_cache.get(model_id) {
                return cached.clone();
            }
            let parsed = lookup_model_pricing(&catalog, model_id)
                .ok()
                .flatten()
                .and_then(|(inp, out, cr, cc)| {
                    ModelPricing::from_strings(&inp, &out, &cr, &cc).ok()
                });
            resolved_cache.insert(model_id.to_string(), parsed.clone());
            parsed
        };

        let resolve_for_fields = |resolver: &mut dyn FnMut(&str) -> Option<ModelPricing>,
                                  pricing_model: Option<&str>,
                                  model: &str,
                                  request_model: Option<&str>|
         -> Option<(String, ModelPricing)> {
            if let Some(pm) = pricing_model.filter(|m| !is_placeholder_pricing_model(m)) {
                if let Some(p) = resolver(pm) {
                    return Some((pm.to_string(), p));
                }
            }
            if !is_placeholder_pricing_model(model) {
                if let Some(p) = resolver(model) {
                    return Some((model.to_string(), p));
                }
            }
            if let Some(rm) = request_model.filter(|m| !is_placeholder_pricing_model(m) && *m != model) {
                if let Some(p) = resolver(rm) {
                    return Some((rm.to_string(), p));
                }
            }
            None
        };

        struct LogCostRow {
            request_id: String,
            app_type: String,
            model: String,
            request_model: Option<String>,
            pricing_model: Option<String>,
            data_source: String,
            cost_multiplier: String,
            input_tokens: u64,
            output_tokens: u64,
            cache_read_tokens: u64,
            cache_creation_tokens: u64,
            input_token_semantics: i64,
            input_cost_usd: String,
            output_cost_usd: String,
            cache_read_cost_usd: String,
            cache_creation_cost_usd: String,
            total_cost_usd: String,
        }

        let log_rows: Vec<LogCostRow> = {
            let mut stmt = conn.prepare(
                "SELECT request_id, app_type, model, request_model, pricing_model,
                        COALESCE(data_source, 'proxy'), COALESCE(cost_multiplier, '1'),
                        input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
                        input_token_semantics,
                        COALESCE(input_cost_usd, '0'), COALESCE(output_cost_usd, '0'),
                        COALESCE(cache_read_cost_usd, '0'), COALESCE(cache_creation_cost_usd, '0'),
                        COALESCE(total_cost_usd, '0')
                 FROM proxy_request_logs
                 WHERE input_tokens > 0 OR output_tokens > 0
                    OR cache_read_tokens > 0 OR cache_creation_tokens > 0",
            )?;
            let mapped = stmt.query_map([], |row| {
                Ok(LogCostRow {
                    request_id: row.get(0)?,
                    app_type: row.get(1)?,
                    model: row.get(2)?,
                    request_model: row.get(3)?,
                    pricing_model: row.get(4)?,
                    data_source: row.get(5)?,
                    cost_multiplier: row.get(6)?,
                    input_tokens: row.get::<_, i64>(7)?.max(0) as u64,
                    output_tokens: row.get::<_, i64>(8)?.max(0) as u64,
                    cache_read_tokens: row.get::<_, i64>(9)?.max(0) as u64,
                    cache_creation_tokens: row.get::<_, i64>(10)?.max(0) as u64,
                    input_token_semantics: row.get(11)?,
                    input_cost_usd: row.get(12)?,
                    output_cost_usd: row.get(13)?,
                    cache_read_cost_usd: row.get(14)?,
                    cache_creation_cost_usd: row.get(15)?,
                    total_cost_usd: row.get(16)?,
                })
            })?;
            mapped.collect::<Result<Vec<_>, _>>()?
        };

        struct RollupCostRow {
            date: String,
            app_type: String,
            provider_id: String,
            model: String,
            request_model: String,
            pricing_model: String,
            input_tokens: u64,
            output_tokens: u64,
            cache_read_tokens: u64,
            cache_creation_tokens: u64,
            input_token_semantics: i64,
            total_cost_usd: String,
        }

        let rollup_rows: Vec<RollupCostRow> = {
            let mut stmt = conn.prepare(
                "SELECT date, app_type, provider_id, model, request_model, pricing_model,
                        input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
                        input_token_semantics, COALESCE(total_cost_usd, '0')
                 FROM usage_daily_rollups
                 WHERE input_tokens > 0 OR output_tokens > 0
                    OR cache_read_tokens > 0 OR cache_creation_tokens > 0",
            )?;
            let mapped = stmt.query_map([], |row| {
                Ok(RollupCostRow {
                    date: row.get(0)?,
                    app_type: row.get(1)?,
                    provider_id: row.get(2)?,
                    model: row.get(3)?,
                    request_model: row.get(4)?,
                    pricing_model: row.get(5)?,
                    input_tokens: row.get::<_, i64>(6)?.max(0) as u64,
                    output_tokens: row.get::<_, i64>(7)?.max(0) as u64,
                    cache_read_tokens: row.get::<_, i64>(8)?.max(0) as u64,
                    cache_creation_tokens: row.get::<_, i64>(9)?.max(0) as u64,
                    input_token_semantics: row.get(10)?,
                    total_cost_usd: row.get(11)?,
                })
            })?;
            mapped.collect::<Result<Vec<_>, _>>()?
        };

        fn cost_string(value: rust_decimal::Decimal) -> String {
            let value = value.normalize();
            if value.scale() < 6 {
                format!("{value:.6}")
            } else {
                value.to_string()
            }
        }

        let million = rust_decimal::Decimal::from(1_000_000u64);
        let epsilon = rust_decimal::Decimal::new(1, 9);

        let tx = conn
            .unchecked_transaction()
            .map_err(|e| AppError::Database(format!("启动官方 API 成本重算事务失败: {e}")))?;

        let mut updated_logs = 0u64;
        {
            let mut update_log = tx.prepare(
                "UPDATE proxy_request_logs
                 SET input_cost_usd = ?1,
                     output_cost_usd = ?2,
                     cache_read_cost_usd = ?3,
                     cache_creation_cost_usd = ?4,
                     total_cost_usd = ?5
                 WHERE request_id = ?6",
            )?;

            for log in &log_rows {
                let Some((matched_model, mut pricing)) = resolve_for_fields(
                    &mut resolve_model,
                    log.pricing_model.as_deref(),
                    &log.model,
                    log.request_model.as_deref(),
                ) else {
                    continue;
                };

                crate::pricing::codex_pricing::adjust_context(
                    &mut pricing,
                    &log.app_type,
                    &matched_model,
                    log.input_tokens.min(u32::MAX as u64) as u32,
                );

                // Official API unit pricing uses 1.0x multiplier, preserving only OpenAI Codex
                // official fast/priority tier (2.0x) on codex_session records.
                let official_multiplier = if log.app_type == "codex"
                    && log.data_source == "codex_session"
                    && rust_decimal::Decimal::from_str(&log.cost_multiplier)
                        .ok()
                        .is_some_and(|m| m == rust_decimal::Decimal::TWO)
                {
                    rust_decimal::Decimal::TWO
                } else {
                    rust_decimal::Decimal::ONE
                };

                let cache_inclusive =
                    crate::services::sql_helpers::is_cache_inclusive_app(&log.app_type);
                let billable_input =
                    if !cache_inclusive || log.input_token_semantics == INPUT_TOKEN_SEMANTICS_FRESH {
                        log.input_tokens
                    } else if log.input_token_semantics == INPUT_TOKEN_SEMANTICS_TOTAL {
                        log.input_tokens
                            .saturating_sub(log.cache_read_tokens)
                            .saturating_sub(log.cache_creation_tokens)
                    } else {
                        log.input_tokens.saturating_sub(log.cache_read_tokens)
                    };

                let input_cost =
                    rust_decimal::Decimal::from(billable_input) * pricing.input_cost_per_million / million;
                let output_cost =
                    rust_decimal::Decimal::from(log.output_tokens) * pricing.output_cost_per_million / million;
                let cache_read_cost = rust_decimal::Decimal::from(log.cache_read_tokens)
                    * pricing.cache_read_cost_per_million
                    / million;
                let cache_creation_cost = rust_decimal::Decimal::from(log.cache_creation_tokens)
                    * pricing.cache_creation_cost_per_million
                    / million;
                let total_cost =
                    (input_cost + output_cost + cache_read_cost + cache_creation_cost)
                        * official_multiplier;

                let old_in = rust_decimal::Decimal::from_str(&log.input_cost_usd)
                    .unwrap_or(rust_decimal::Decimal::ZERO);
                let old_out = rust_decimal::Decimal::from_str(&log.output_cost_usd)
                    .unwrap_or(rust_decimal::Decimal::ZERO);
                let old_cr = rust_decimal::Decimal::from_str(&log.cache_read_cost_usd)
                    .unwrap_or(rust_decimal::Decimal::ZERO);
                let old_cc = rust_decimal::Decimal::from_str(&log.cache_creation_cost_usd)
                    .unwrap_or(rust_decimal::Decimal::ZERO);
                let old_total = rust_decimal::Decimal::from_str(&log.total_cost_usd)
                    .unwrap_or(rust_decimal::Decimal::ZERO);

                let changed = (total_cost - old_total).abs() > epsilon
                    || (input_cost - old_in).abs() > epsilon
                    || (output_cost - old_out).abs() > epsilon
                    || (cache_read_cost - old_cr).abs() > epsilon
                    || (cache_creation_cost - old_cc).abs() > epsilon;

                if changed {
                    update_log.execute(params![
                        cost_string(input_cost),
                        cost_string(output_cost),
                        cost_string(cache_read_cost),
                        cost_string(cache_creation_cost),
                        cost_string(total_cost),
                        log.request_id,
                    ])?;
                    updated_logs += 1;
                }
            }
        }

        let mut updated_rollups = 0u64;
        {
            let mut update_rollup = tx.prepare(
                "UPDATE usage_daily_rollups
                 SET total_cost_usd = ?1
                 WHERE date = ?2 AND app_type = ?3 AND provider_id = ?4
                   AND model = ?5 AND request_model = ?6 AND pricing_model = ?7",
            )?;

            for rollup in &rollup_rows {
                let pm = (!rollup.pricing_model.is_empty()).then_some(rollup.pricing_model.as_str());
                let rm = (!rollup.request_model.is_empty()).then_some(rollup.request_model.as_str());
                let Some((_, pricing)) =
                    resolve_for_fields(&mut resolve_model, pm, &rollup.model, rm)
                else {
                    continue;
                };

                let cache_inclusive =
                    crate::services::sql_helpers::is_cache_inclusive_app(&rollup.app_type);
                let billable_input = if !cache_inclusive
                    || rollup.input_token_semantics == INPUT_TOKEN_SEMANTICS_FRESH
                {
                    rollup.input_tokens
                } else if rollup.input_token_semantics == INPUT_TOKEN_SEMANTICS_TOTAL {
                    rollup
                        .input_tokens
                        .saturating_sub(rollup.cache_read_tokens)
                        .saturating_sub(rollup.cache_creation_tokens)
                } else {
                    rollup.input_tokens.saturating_sub(rollup.cache_read_tokens)
                };

                let total_cost = (rust_decimal::Decimal::from(billable_input)
                    * pricing.input_cost_per_million
                    + rust_decimal::Decimal::from(rollup.output_tokens)
                        * pricing.output_cost_per_million
                    + rust_decimal::Decimal::from(rollup.cache_read_tokens)
                        * pricing.cache_read_cost_per_million
                    + rust_decimal::Decimal::from(rollup.cache_creation_tokens)
                        * pricing.cache_creation_cost_per_million)
                    / million;

                let old_total = rust_decimal::Decimal::from_str(&rollup.total_cost_usd)
                    .unwrap_or(rust_decimal::Decimal::ZERO);

                if (total_cost - old_total).abs() > epsilon {
                    update_rollup.execute(params![
                        cost_string(total_cost),
                        rollup.date,
                        rollup.app_type,
                        rollup.provider_id,
                        rollup.model,
                        rollup.request_model,
                        rollup.pricing_model,
                    ])?;
                    updated_rollups += 1;
                }
            }
        }

        tx.commit()
            .map_err(|e| AppError::Database(format!("提交官方 API 成本重算事务失败: {e}")))?;

        if updated_logs > 0 || updated_rollups > 0 {
            log::info!(
                "已按官方 API 单价重算成本：明细 {updated_logs} 条，日汇总 {updated_rollups} 条"
            );
        }
        Ok((updated_logs, updated_rollups))
    }

    pub(crate) fn backfill_missing_usage_costs_on_conn(
        conn: &Connection,
        only_model_id: Option<&str>,
    ) -> Result<u64, AppError> {
        let base_sql = "SELECT request_id, app_type, model, request_model, pricing_model,
                               cost_multiplier, input_tokens, output_tokens,
                               cache_read_tokens, cache_creation_tokens,
                               input_token_semantics, total_cost_usd
                        FROM proxy_request_logs
                        WHERE CAST(total_cost_usd AS REAL) <= 0
                          AND (input_tokens > 0 OR output_tokens > 0
                               OR cache_read_tokens > 0 OR cache_creation_tokens > 0)";

        let mut logs = {
            let mut stmt = conn.prepare(base_sql)?;
            let rows = stmt.query_map([], |row| {
                Ok(BackfillLogRow {
                    request_id: row.get(0)?,
                    app_type: row.get(1)?,
                    model: row.get(2)?,
                    request_model: row.get(3)?,
                    pricing_model: row.get(4)?,
                    cost_multiplier: row
                        .get::<_, Option<String>>(5)?
                        .unwrap_or_else(|| "1".to_string()),
                    input_tokens: row.get::<_, i64>(6)?.max(0) as u32,
                    output_tokens: row.get::<_, i64>(7)?.max(0) as u32,
                    cache_read_tokens: row.get::<_, i64>(8)?.max(0) as u32,
                    cache_creation_tokens: row.get::<_, i64>(9)?.max(0) as u32,
                    input_token_semantics: row.get(10)?,
                    total_cost_usd: row.get(11)?,
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };

        if let Some(model_id) = only_model_id {
            let target = model_pricing_candidates(model_id);
            logs.retain(|log| log_pricing_scope_matches(log, &target));
        }

        if logs.is_empty() {
            return Ok(0);
        }

        let tx = conn
            .unchecked_transaction()
            .map_err(|e| AppError::Database(format!("启动用量成本回填事务失败: {e}")))?;

        let mut updated = 0u64;
        let mut pricing_cache = HashMap::new();
        for log in &logs {
            if Self::maybe_backfill_log_costs(&tx, log, &mut pricing_cache)? {
                updated += 1;
            }
        }
        tx.commit()
            .map_err(|e| AppError::Database(format!("提交用量成本回填事务失败: {e}")))?;

        if updated > 0 {
            log::info!("已回填 {updated} 条缺失的用量成本");
        }
        Ok(updated)
    }

    fn maybe_backfill_log_costs(
        conn: &Connection,
        log: &BackfillLogRow,
        pricing_cache: &mut HashMap<String, ModelPricing>,
    ) -> Result<bool, AppError> {
        let existing_cost = rust_decimal::Decimal::from_str(&log.total_cost_usd)
            .unwrap_or(rust_decimal::Decimal::ZERO);
        if existing_cost > rust_decimal::Decimal::ZERO {
            return Ok(false);
        }
        let has_usage = log.input_tokens > 0
            || log.output_tokens > 0
            || log.cache_read_tokens > 0
            || log.cache_creation_tokens > 0;
        if !has_usage {
            return Ok(false);
        }

        let multiplier = rust_decimal::Decimal::from_str(&log.cost_multiplier)
            .unwrap_or(rust_decimal::Decimal::ONE);
        if multiplier.is_zero() {
            return Ok(false);
        }

        let mut pricing = match Self::get_log_model_pricing_cached(conn, pricing_cache, log)? {
            Some(info) => info,
            None => return Ok(false),
        };

        let million = rust_decimal::Decimal::from(1_000_000u64);
        let model = log
            .pricing_model
            .as_deref()
            .filter(|m| !is_placeholder_pricing_model(m))
            .unwrap_or_else(|| {
                if is_placeholder_pricing_model(&log.model) {
                    log.request_model.as_deref().unwrap_or(&log.model)
                } else {
                    &log.model
                }
            });
        crate::pricing::codex_pricing::adjust_context(
            &mut pricing,
            &log.app_type,
            model,
            log.input_tokens,
        );

        let cache_inclusive_app =
            crate::services::sql_helpers::is_cache_inclusive_app(log.app_type.as_str());
        let billable_input_tokens =
            if !cache_inclusive_app || log.input_token_semantics == INPUT_TOKEN_SEMANTICS_FRESH {
                log.input_tokens as u64
            } else if log.input_token_semantics == INPUT_TOKEN_SEMANTICS_TOTAL {
                (log.input_tokens as u64)
                    .saturating_sub(log.cache_read_tokens as u64)
                    .saturating_sub(log.cache_creation_tokens as u64)
            } else {
                (log.input_tokens as u64).saturating_sub(log.cache_read_tokens as u64)
            };

        let input_cost = rust_decimal::Decimal::from(billable_input_tokens)
            * pricing.input_cost_per_million
            / million;
        let output_cost = rust_decimal::Decimal::from(log.output_tokens as u64)
            * pricing.output_cost_per_million
            / million;
        let cache_read_cost = rust_decimal::Decimal::from(log.cache_read_tokens as u64)
            * pricing.cache_read_cost_per_million
            / million;
        let cache_creation_cost = rust_decimal::Decimal::from(log.cache_creation_tokens as u64)
            * pricing.cache_creation_cost_per_million
            / million;

        let base_total = input_cost + output_cost + cache_read_cost + cache_creation_cost;
        let total_cost = base_total * multiplier;
        if total_cost.is_zero() {
            return Ok(false);
        }

        fn cost_string(value: rust_decimal::Decimal) -> String {
            let value = value.normalize();
            if value.scale() < 6 {
                format!("{value:.6}")
            } else {
                value.to_string()
            }
        }

        conn.execute(
            "UPDATE proxy_request_logs
             SET input_cost_usd = ?1,
                 output_cost_usd = ?2,
                 cache_read_cost_usd = ?3,
                 cache_creation_cost_usd = ?4,
                 total_cost_usd = ?5
             WHERE request_id = ?6",
            params![
                cost_string(input_cost),
                cost_string(output_cost),
                cost_string(cache_read_cost),
                cost_string(cache_creation_cost),
                cost_string(total_cost),
                log.request_id
            ],
        )
        .map_err(|e| AppError::Database(format!("更新请求成本失败: {e}")))?;

        Ok(true)
    }

    fn get_model_pricing_cached(
        conn: &Connection,
        cache: &mut HashMap<String, ModelPricing>,
        model: &str,
    ) -> Result<Option<ModelPricing>, AppError> {
        if let Some(info) = cache.get(model) {
            return Ok(Some(info.clone()));
        }
        let row = find_model_pricing_row(conn, model)?;
        let Some((input, output, cache_read, cache_creation)) = row else {
            return Ok(None);
        };
        let pricing = ModelPricing {
            input_cost_per_million: rust_decimal::Decimal::from_str(&input)
                .map_err(|e| AppError::Database(format!("解析输入价格失败: {e}")))?,
            output_cost_per_million: rust_decimal::Decimal::from_str(&output)
                .map_err(|e| AppError::Database(format!("解析输出价格失败: {e}")))?,
            cache_read_cost_per_million: rust_decimal::Decimal::from_str(&cache_read)
                .map_err(|e| AppError::Database(format!("解析缓存读取价格失败: {e}")))?,
            cache_creation_cost_per_million: rust_decimal::Decimal::from_str(&cache_creation)
                .map_err(|e| AppError::Database(format!("解析缓存写入价格失败: {e}")))?,
        };
        cache.insert(model.to_string(), pricing.clone());
        Ok(Some(pricing))
    }

    fn get_log_model_pricing_cached(
        conn: &Connection,
        cache: &mut HashMap<String, ModelPricing>,
        log: &BackfillLogRow,
    ) -> Result<Option<ModelPricing>, AppError> {
        if let Some(pricing_model) = log
            .pricing_model
            .as_deref()
            .filter(|pm| !is_placeholder_pricing_model(pm))
        {
            return Self::get_model_pricing_cached(conn, cache, pricing_model);
        }
        if let Some(pricing) = Self::get_model_pricing_cached(conn, cache, &log.model)? {
            return Ok(Some(pricing));
        }
        if !is_placeholder_pricing_model(&log.model) {
            return Ok(None);
        }
        let Some(request_model) = log.request_model.as_deref() else {
            return Ok(None);
        };
        if request_model == log.model {
            return Ok(None);
        }
        Self::get_model_pricing_cached(conn, cache, request_model)
    }
}

pub(crate) fn find_model_pricing(conn: &Connection, model_id: &str) -> Option<ModelPricing> {
    find_model_pricing_row(conn, model_id)
        .ok()
        .flatten()
        .and_then(|(input, output, cache_read, cache_creation)| {
            ModelPricing::from_strings(&input, &output, &cache_read, &cache_creation).ok()
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PricingCandidate {
    model_id: String,
    allow_prefix_match: bool,
}

fn find_direct_model_pricing_row(
    conn: &impl PricingLookup,
    model_id: &str,
) -> Result<Option<PricingRow>, AppError> {
    let cleaned = clean_model_id_for_pricing(model_id);
    if is_placeholder_pricing_model(&cleaned) {
        return Ok(None);
    }

    let mut candidates = Vec::new();
    let mut queue = VecDeque::from([cleaned]);
    while let Some(candidate) = queue.pop_front() {
        if candidate.is_empty() || candidates.iter().any(|existing| existing == &candidate) {
            continue;
        }
        candidates.push(candidate.clone());
        if let Some(stripped) = strip_known_model_namespace(&candidate) {
            queue.push_back(stripped);
        }
        if let Some(stripped) = strip_claude_desktop_non_anthropic_prefix(&candidate) {
            queue.push_back(stripped);
        }
        if let Some(stripped) = strip_bedrock_model_version_suffix(&candidate) {
            queue.push_back(stripped);
        }
        if candidate.starts_with("claude-")
            && candidate.contains('.')
            && strip_claude_desktop_non_anthropic_prefix(&candidate).is_none()
        {
            queue.push_back(candidate.replace('.', "-"));
        }
        if let Some(stripped) = strip_model_date_suffix(&candidate) {
            queue.push_back(stripped);
        }
    }

    for candidate in &candidates {
        if let Some(row) = conn.exact(candidate)? {
            return Ok(Some(row));
        }
    }

    Ok(None)
}

pub(crate) fn find_model_pricing_row(
    conn: &Connection,
    model: &str,
) -> Result<Option<PricingRow>, AppError> {
    lookup_model_pricing(conn, model)
}

fn lookup_model_pricing(
    conn: &impl PricingLookup,
    model_id: &str,
) -> Result<Option<PricingRow>, AppError> {
    let candidates = model_pricing_candidates(model_id);
    if candidates.is_empty() {
        return Ok(None);
    }

    for candidate in &candidates {
        if let Some(row) = conn.exact(&candidate.model_id)? {
            return Ok(Some(row));
        }
    }

    for candidate in &candidates {
        if candidate.allow_prefix_match && should_try_pricing_prefix_match(&candidate.model_id) {
            if let Some(row) = conn.prefix(&candidate.model_id)? {
                return Ok(Some(row));
            }
        }
    }

    for candidate in &candidates {
        if let Some(row) = conn.dotted_claude_alias(&candidate.model_id)? {
            return Ok(Some(row));
        }
    }

    Ok(None)
}

fn log_pricing_scope_matches(
    log: &BackfillLogRow,
    target_candidates: &[PricingCandidate],
) -> bool {
    [
        Some(log.model.as_str()),
        log.request_model.as_deref(),
        log.pricing_model.as_deref(),
    ]
    .into_iter()
    .flatten()
    .any(|field| {
        model_pricing_candidates(field).iter().any(|candidate| {
            target_candidates.iter().any(|target| {
                target.model_id == candidate.model_id
                    || (candidate.allow_prefix_match
                        && should_try_pricing_prefix_match(&candidate.model_id)
                        && target
                            .model_id
                            .strip_prefix(candidate.model_id.as_str())
                            .is_some_and(|rest| rest.starts_with('-')))
            })
        })
    })
}

pub(crate) fn is_placeholder_pricing_model(model_id: &str) -> bool {
    let normalized = model_id.trim().to_ascii_lowercase();
    normalized.is_empty() || matches!(normalized.as_str(), "unknown" | "null" | "none")
}

type PricingRow = (String, String, String, String);

trait PricingLookup {
    fn exact(&self, model: &str) -> Result<Option<PricingRow>, AppError>;
    fn prefix(&self, model: &str) -> Result<Option<PricingRow>, AppError>;
    fn dotted_claude_alias(&self, model: &str) -> Result<Option<PricingRow>, AppError>;
}

impl PricingLookup for Connection {
    fn exact(&self, model: &str) -> Result<Option<PricingRow>, AppError> {
        query_model_pricing_exact(self, model)
    }
    fn prefix(&self, model: &str) -> Result<Option<PricingRow>, AppError> {
        query_model_pricing_prefix(self, model)
    }
    fn dotted_claude_alias(&self, model: &str) -> Result<Option<PricingRow>, AppError> {
        query_model_pricing_dotted_claude_alias(self, model)
    }
}

fn dotted_claude_pricing_alias(model_id: &str) -> Option<String> {
    let model_id = model_id.to_ascii_lowercase();
    (model_id.starts_with("claude-")
        && model_id.contains('.')
        && strip_claude_desktop_non_anthropic_prefix(&model_id).is_none())
    .then(|| model_id.replace('.', "-"))
}

struct PricingCatalog {
    exact: HashMap<String, PricingRow>,
    prefixes: HashMap<String, PricingRow>,
    dotted_claude_aliases: HashMap<String, PricingRow>,
}

impl PricingCatalog {
    fn load(conn: &Connection) -> Result<Self, AppError> {
        let mut stmt = conn.prepare(
            "SELECT model_id, input_cost_per_million, output_cost_per_million,
            cache_read_cost_per_million, cache_creation_cost_per_million FROM model_pricing
            ORDER BY LENGTH(model_id), rowid",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                (
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ),
            ))
        })?;
        let mut catalog = Self {
            exact: HashMap::new(),
            prefixes: HashMap::new(),
            dotted_claude_aliases: HashMap::new(),
        };
        for row in rows {
            let (model, pricing) = row?;
            let model = model.to_ascii_lowercase();
            if let Some(alias) = dotted_claude_pricing_alias(&model) {
                catalog
                    .dotted_claude_aliases
                    .entry(alias)
                    .or_insert_with(|| pricing.clone());
            }
            for (at, _) in model.match_indices('-') {
                catalog
                    .prefixes
                    .entry(model[..at].to_string())
                    .or_insert_with(|| pricing.clone());
            }
            catalog.exact.entry(model).or_insert(pricing);
        }
        Ok(catalog)
    }
}

impl PricingLookup for PricingCatalog {
    fn exact(&self, model: &str) -> Result<Option<PricingRow>, AppError> {
        Ok(self.exact.get(&model.to_ascii_lowercase()).cloned())
    }
    fn prefix(&self, model: &str) -> Result<Option<PricingRow>, AppError> {
        Ok(self.prefixes.get(&model.to_ascii_lowercase()).cloned())
    }
    fn dotted_claude_alias(&self, model: &str) -> Result<Option<PricingRow>, AppError> {
        Ok(self
            .dotted_claude_aliases
            .get(&model.to_ascii_lowercase())
            .cloned())
    }
}

fn query_model_pricing_dotted_claude_alias(
    conn: &Connection,
    model_id: &str,
) -> Result<Option<PricingRow>, AppError> {
    let model_id = model_id.to_ascii_lowercase();
    if !model_id.starts_with("claude-") {
        return Ok(None);
    }
    let mut stmt = conn.prepare(
        "SELECT model_id, input_cost_per_million, output_cost_per_million,
                cache_read_cost_per_million, cache_creation_cost_per_million
         FROM model_pricing
         WHERE model_id LIKE 'claude-%' AND instr(model_id, '.') > 0
         ORDER BY rowid",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            (
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ),
        ))
    })?;
    for row in rows {
        let (row_model, pricing) = row?;
        if dotted_claude_pricing_alias(&row_model).as_deref() == Some(model_id.as_str()) {
            return Ok(Some(pricing));
        }
    }
    Ok(None)
}

fn query_model_pricing_exact(
    conn: &Connection,
    model_id: &str,
) -> Result<Option<PricingRow>, AppError> {
    conn.query_row(
        "SELECT input_cost_per_million, output_cost_per_million,
                cache_read_cost_per_million, cache_creation_cost_per_million
         FROM model_pricing
         WHERE model_id = ?1 COLLATE NOCASE ORDER BY rowid LIMIT 1",
        [model_id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        },
    )
    .optional()
    .map_err(|e| AppError::Database(format!("查询模型定价失败: {e}")))
}

fn query_model_pricing_prefix(
    conn: &Connection,
    model_id: &str,
) -> Result<Option<PricingRow>, AppError> {
    let escaped = model_id
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    let pattern = format!("{escaped}-%");
    conn.query_row(
        "SELECT input_cost_per_million, output_cost_per_million,
                cache_read_cost_per_million, cache_creation_cost_per_million
         FROM model_pricing
         WHERE model_id LIKE ?1 ESCAPE '\\'
         ORDER BY LENGTH(model_id) ASC, rowid
         LIMIT 1",
        [pattern],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        },
    )
    .optional()
    .map_err(|e| AppError::Database(format!("查询模型前缀定价失败: {e}")))
}

fn model_pricing_candidates(model_id: &str) -> Vec<PricingCandidate> {
    let cleaned = clean_model_id_for_pricing(model_id);
    if is_placeholder_pricing_model(&cleaned) {
        return Vec::new();
    }

    let mut candidates = Vec::new();
    let mut queue = VecDeque::from([PricingCandidate {
        model_id: cleaned,
        allow_prefix_match: true,
    }]);

    while let Some(candidate) = queue.pop_front() {
        let allow_prefix_match = candidate.allow_prefix_match;
        if !push_unique_candidate(&mut candidates, candidate.clone()) {
            continue;
        }
        let candidate = candidate.model_id;
        let push_derived = |queue: &mut VecDeque<PricingCandidate>, model_id: String| {
            queue.push_back(PricingCandidate {
                model_id,
                allow_prefix_match,
            });
        };

        if let Some(stripped) = strip_known_model_namespace(&candidate) {
            push_derived(&mut queue, stripped);
        }
        if let Some(stripped) = strip_claude_desktop_non_anthropic_prefix(&candidate) {
            push_derived(&mut queue, stripped);
        }
        if let Some(stripped) = strip_bedrock_model_version_suffix(&candidate) {
            push_derived(&mut queue, stripped);
        }
        if candidate.starts_with("claude-")
            && candidate.contains('.')
            && strip_claude_desktop_non_anthropic_prefix(&candidate).is_none()
        {
            push_derived(&mut queue, candidate.replace('.', "-"));
        }
        if let Some(stripped) = strip_model_date_suffix(&candidate) {
            push_derived(&mut queue, stripped);
        }
        if let Some(stripped) = strip_reasoning_effort_suffix(&candidate) {
            push_derived(&mut queue, stripped);
        }
        if let Some(stripped) = strip_gemini_flash_tiered_suffix(&candidate) {
            queue.push_back(PricingCandidate {
                model_id: stripped,
                allow_prefix_match: false,
            });
        }
        if candidate == "gemini-4-hydrogen-tiered" {
            queue.push_back(PricingCandidate {
                model_id: "gemini-4-hydrogen".to_string(),
                allow_prefix_match: false,
            });
        }
        if matches!(
            candidate.as_str(),
            "gemini-4-hydrogen-orchestrator" | "gemini-flash-worker-agy"
        ) {
            queue.push_back(PricingCandidate {
                model_id: "gemini-4-hydrogen".to_string(),
                allow_prefix_match: false,
            });
        }
        if let Some(stripped) = strip_claude_thinking_suffix(&candidate) {
            push_derived(&mut queue, stripped);
        }
    }

    candidates
}

pub(crate) fn codex_pricing_model(model: &str) -> String {
    let model = clean_model_id_for_pricing(model);
    let model = strip_reasoning_effort_suffix(&model).unwrap_or(model);
    strip_model_date_suffix(&model).unwrap_or(model)
}

fn clean_model_id_for_pricing(model_id: &str) -> String {
    let normalized = model_id
        .rsplit_once('/')
        .map_or(model_id, |(_, r)| r)
        .split(':')
        .next()
        .unwrap_or(model_id)
        .trim()
        .replace('@', "-")
        .to_ascii_lowercase();

    normalized
        .trim_end_matches(ONE_M_CONTEXT_MARKER)
        .trim()
        .to_string()
}

fn push_unique_candidate(
    candidates: &mut Vec<PricingCandidate>,
    candidate: PricingCandidate,
) -> bool {
    if candidate.model_id.is_empty() {
        return false;
    }
    if let Some(existing) = candidates
        .iter_mut()
        .find(|existing| existing.model_id == candidate.model_id)
    {
        if !existing.allow_prefix_match && candidate.allow_prefix_match {
            existing.allow_prefix_match = true;
            return true;
        }
        return false;
    }
    candidates.push(candidate);
    true
}

fn strip_known_model_namespace(model_id: &str) -> Option<String> {
    if let Some(pos) = model_id.rfind("claude-") {
        if pos > 0 {
            return Some(model_id[pos..].to_string());
        }
    }
    for marker in [
        "openai.",
        "anthropic.",
        "google.",
        "moonshot.",
        "moonshotai.",
        "bedrock.",
        "global.",
    ] {
        if let Some(stripped) = model_id.strip_prefix(marker) {
            return Some(stripped.to_string());
        }
    }
    None
}

fn strip_claude_desktop_non_anthropic_prefix(model_id: &str) -> Option<String> {
    const NON_ANTHROPIC_MARKERS: &[&str] = &[
        "abab",
        "ark-code",
        "arctic",
        "astron",
        "codex",
        "command-r",
        "deepseek",
        "doubao",
        "ernie",
        "gemini",
        "gemma",
        "glm",
        "gpt",
        "grok",
        "hermes",
        "hy3",
        "hunyuan",
        "jamba",
        "kimi",
        "lfm",
        "llama",
        "longcat",
        "mercury",
        "mimo",
        "minimax",
        "mistral",
        "mixtral",
        "moonshot",
        "nemotron",
        "nova-",
        "openai",
        "qianfan",
        "qwen",
        "seed-",
        "solar",
        "stepfun",
    ];
    let rest = model_id.strip_prefix("claude-")?;
    NON_ANTHROPIC_MARKERS
        .iter()
        .any(|marker| rest.starts_with(marker))
        .then(|| rest.to_string())
}

fn strip_bedrock_model_version_suffix(model_id: &str) -> Option<String> {
    let (base, suffix) = model_id.rsplit_once("-v")?;
    (!base.is_empty() && !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()))
        .then(|| base.to_string())
}

fn strip_model_date_suffix(model_id: &str) -> Option<String> {
    let bytes = model_id.as_bytes();
    if bytes.len() > 11 {
        let start = bytes.len() - 11;
        let suffix = &bytes[start..];
        let is_iso_date = suffix[0] == b'-'
            && suffix[1..5].iter().all(|b| b.is_ascii_digit())
            && suffix[5] == b'-'
            && suffix[6..8].iter().all(|b| b.is_ascii_digit())
            && suffix[8] == b'-'
            && suffix[9..11].iter().all(|b| b.is_ascii_digit());
        if is_iso_date {
            return Some(model_id[..start].to_string());
        }
    }

    let (base, suffix) = model_id.rsplit_once('-')?;
    if base.is_empty() || !suffix.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if suffix.len() == 8 {
        return Some(base.to_string());
    }
    if suffix.len() == 6 {
        let month: u32 = suffix[2..4].parse().unwrap_or(0);
        let day: u32 = suffix[4..6].parse().unwrap_or(0);
        if (1..=12).contains(&month) && (1..=31).contains(&day) {
            return Some(base.to_string());
        }
    }
    None
}

const REASONING_EFFORT_SUFFIXES: &[&str] = &["-minimal", "-low", "-medium", "-high", "-xhigh"];

fn strip_ascii_case_insensitive_suffix<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if s.len() <= suffix.len() {
        return None;
    }
    let split = s.len() - suffix.len();
    if !s.is_char_boundary(split) {
        return None;
    }
    s[split..]
        .eq_ignore_ascii_case(suffix)
        .then_some(&s[..split])
}

fn strip_reasoning_effort_suffix(model_id: &str) -> Option<String> {
    for suffix in REASONING_EFFORT_SUFFIXES {
        if let Some(stripped) = strip_ascii_case_insensitive_suffix(model_id, suffix) {
            return Some(stripped.to_string());
        }
    }
    None
}

fn strip_statistics_tiered_suffix(model_id: &str) -> Option<&str> {
    let stripped = strip_ascii_case_insensitive_suffix(model_id, "-tiered")?;
    let tail = model_id.rsplit_once('/').map_or(model_id, |(_, r)| r);
    let lower_tail = tail.to_ascii_lowercase();
    let normalized_tail = strip_known_model_namespace(&lower_tail).unwrap_or(lower_tail);
    let is_known_tiered = normalized_tail == "gemini-4-hydrogen-tiered"
        || strip_gemini_flash_tiered_suffix(&normalized_tail).is_some();
    is_known_tiered.then_some(stripped)
}

fn reasoning_tier_merge_targets(model_id: &str) -> Vec<&str> {
    let mut targets = Vec::new();
    let after_effort = REASONING_EFFORT_SUFFIXES
        .iter()
        .find_map(|suffix| strip_ascii_case_insensitive_suffix(model_id, suffix));
    if let Some(base_after_effort) = after_effort {
        if let Some(base_after_tiered) = strip_statistics_tiered_suffix(base_after_effort) {
            targets.push(base_after_tiered);
        }
        targets.push(base_after_effort);
    } else if let Some(base_after_tiered) = strip_statistics_tiered_suffix(model_id) {
        targets.push(base_after_tiered);
    }
    targets
}

fn strip_gemini_flash_tiered_suffix(model_id: &str) -> Option<String> {
    let version = model_id
        .strip_prefix("gemini-")?
        .strip_suffix("-flash-tiered")?;
    (!version.is_empty()
        && version
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())))
    .then(|| format!("gemini-{version}-flash"))
}

fn strip_claude_thinking_suffix(model_id: &str) -> Option<String> {
    if !model_id.starts_with("claude-")
        || strip_claude_desktop_non_anthropic_prefix(model_id).is_some()
    {
        return None;
    }
    let base = model_id.strip_suffix("-thinking")?;
    (base.len() > "claude-".len()).then(|| base.to_string())
}

fn should_try_pricing_prefix_match(model_id: &str) -> bool {
    if matches!(
        model_id,
        "gemini-4-hydrogen-tiered" | "gemini-4-hydrogen-orchestrator" | "gemini-flash-worker-agy"
    ) || strip_gemini_flash_tiered_suffix(model_id).is_some()
    {
        return false;
    }

    let dash_count = model_id.matches('-').count();

    if model_id.starts_with("claude-") {
        return dash_count >= 3;
    }

    if ["o1", "o3", "o4", "o5"]
        .iter()
        .any(|prefix| model_id.starts_with(prefix))
    {
        return dash_count >= 1;
    }

    const PREFIX_MATCH_FAMILIES: &[&str] = &[
        "gpt-",
        "gemini-",
        "deepseek-",
        "qwen-",
        "glm-",
        "kimi-",
        "minimax-",
    ];

    PREFIX_MATCH_FAMILIES
        .iter()
        .any(|prefix| model_id.starts_with(prefix))
        && dash_count >= 2
}
