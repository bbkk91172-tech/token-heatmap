//! Strict read-only, 100% idempotent historical data importer for `cc-switch.db`.
//!
//! Imports historical `proxy_request_logs` and `usage_daily_rollups` from a
//! CC Switch SQLite database without ever modifying the source file and without
//! importing any model pricing from CC Switch (official API pricing is sourced
//! exclusively from the LiteLLM pricing database).
//!
//! Rollups are tracked per `(source_key, pk)` in `ccswitch_imported_rollups` so
//! re-importing the same database any number of times never double-counts, while
//! still applying exact deltas if the source database has grown.

use crate::database::{lock_conn, Database};
use crate::error::AppError;
use crate::paths::get_default_ccswitch_db_path;
use crate::services::sql_helpers::{
    is_cache_inclusive_app, INPUT_TOKEN_SEMANTICS_FRESH, INPUT_TOKEN_SEMANTICS_LEGACY,
    INPUT_TOKEN_SEMANTICS_TOTAL,
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CcSwitchDbInfo {
    pub found: bool,
    pub default_path: String,
    pub proxy_log_count: u64,
    pub rollup_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CcSwitchImportResult {
    pub imported_logs: u64,
    pub skipped_duplicate_logs: u64,
    pub imported_rollups: u64,
    pub source_path: String,
}

fn open_source_readonly(path: &Path) -> Result<Connection, AppError> {
    if !path.is_file() {
        return Err(AppError::InvalidInput(format!(
            "未找到 CC Switch 数据库文件: {}",
            path.display()
        )));
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| AppError::Database(format!("只读打开 CC Switch 数据库失败: {e}")))?;
    let _ = conn.busy_timeout(Duration::from_millis(1000));
    Ok(conn)
}

fn table_exists(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |row| row.get::<_, bool>(0),
    )
    .unwrap_or(false)
}

fn table_columns(conn: &Connection, table: &str) -> HashSet<String> {
    let mut cols = HashSet::new();
    let Ok(mut stmt) = conn.prepare(&format!("PRAGMA table_info({table})")) else {
        return cols;
    };
    let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(1)) else {
        return cols;
    };
    for col in rows.flatten() {
        cols.insert(col.to_ascii_lowercase());
    }
    cols
}

fn count_table_rows(conn: &Connection, table: &str) -> u64 {
    if !table_exists(conn, table) {
        return 0;
    }
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        row.get::<_, i64>(0)
    })
    .map(|v| v.max(0) as u64)
    .unwrap_or(0)
}

fn canonical_source_key(path: &Path) -> String {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let cleaned = dunce::simplified(&resolved)
        .to_string_lossy()
        .replace('\\', "/");
    if cfg!(windows) {
        cleaned.to_ascii_lowercase()
    } else {
        cleaned
    }
}

fn normalize_fresh_input(
    app_type: &str,
    input_tokens: i64,
    cache_read_tokens: i64,
    cache_creation_tokens: i64,
    semantics: i64,
) -> i64 {
    if semantics == INPUT_TOKEN_SEMANTICS_FRESH || !is_cache_inclusive_app(app_type) {
        return input_tokens.max(0);
    }
    if semantics == INPUT_TOKEN_SEMANTICS_TOTAL
        && input_tokens >= cache_read_tokens + cache_creation_tokens
    {
        return (input_tokens - cache_read_tokens - cache_creation_tokens).max(0);
    }
    if semantics == INPUT_TOKEN_SEMANTICS_LEGACY && input_tokens >= cache_read_tokens {
        return (input_tokens - cache_read_tokens).max(0);
    }
    input_tokens.max(0)
}

/// Detect the default `~/.cc-switch/cc-switch.db` database strictly read-only.
pub fn detect_ccswitch_db() -> CcSwitchDbInfo {
    detect_ccswitch_db_at(&get_default_ccswitch_db_path())
}

pub(crate) fn detect_ccswitch_db_at(path: &Path) -> CcSwitchDbInfo {
    let default_path = path.display().to_string();
    let Ok(conn) = open_source_readonly(path) else {
        return CcSwitchDbInfo {
            found: false,
            default_path,
            proxy_log_count: 0,
            rollup_count: 0,
        };
    };
    CcSwitchDbInfo {
        found: true,
        default_path,
        proxy_log_count: count_table_rows(&conn, "proxy_request_logs"),
        rollup_count: count_table_rows(&conn, "usage_daily_rollups"),
    }
}

/// Import historical request logs and daily rollups from a CC Switch database (read-only & idempotent).
/// Never imports `model_pricing` from CC Switch; imported costs are normalized against official API pricing.
pub fn import_ccswitch_db(
    db: &Database,
    db_path: Option<String>,
) -> Result<CcSwitchImportResult, AppError> {
    let resolved_path: PathBuf = match db_path {
        Some(raw) if !raw.trim().is_empty() => PathBuf::from(raw.trim()),
        _ => get_default_ccswitch_db_path(),
    };

    let source = open_source_readonly(&resolved_path)?;
    let source_key = canonical_source_key(&resolved_path);
    let source_path = resolved_path.display().to_string();

    // Roll up any locally scanned logs older than 30 days first so session rollups
    // from cc-switch.db can safely deduplicate against local rollups on the same dates.
    if let Err(e) = db.rollup_and_prune(30) {
        log::warn!("[CCSWITCH-IMPORT] pre-import rollup_and_prune(30) failed: {e}");
    }

    let (imported_logs, skipped_duplicate_logs, imported_rollups) = {
        let mut target_conn = lock_conn!(db.conn);
        let tx = target_conn.transaction()?;

        let (imported_logs, skipped_duplicate_logs) = import_log_rows(&source, &tx)?;
        let imported_rollups = import_rollup_rows(&source, &tx, &source_key)?;

        tx.commit()?;
        (imported_logs, skipped_duplicate_logs, imported_rollups)
    };

    if imported_logs > 0 || imported_rollups > 0 {
        if let Err(e) = db.recalculate_costs_from_official_pricing() {
            log::warn!("[CCSWITCH-IMPORT] post-import official pricing recalculation failed: {e}");
        }
        crate::usage_events::notify_log_recorded();
    }

    log::info!(
        "[CCSWITCH-IMPORT] Imported from {}: logs={} (skipped={}), rollups={}",
        source_path,
        imported_logs,
        skipped_duplicate_logs,
        imported_rollups,
    );

    Ok(CcSwitchImportResult {
        imported_logs,
        skipped_duplicate_logs,
        imported_rollups,
        source_path,
    })
}

fn import_log_rows(
    source: &Connection,
    tx: &rusqlite::Transaction<'_>,
) -> Result<(u64, u64), AppError> {
    if !table_exists(source, "proxy_request_logs") {
        return Ok((0, 0));
    }
    let cols = table_columns(source, "proxy_request_logs");
    let col_or = |name: &str, fallback: &str| -> String {
        if cols.contains(name) {
            name.to_string()
        } else {
            fallback.to_string()
        }
    };

    let sql = format!(
        "SELECT
            request_id,
            provider_id,
            app_type,
            model,
            {},
            {},
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_creation_tokens,
            {},
            CAST(COALESCE(input_cost_usd, '0') AS TEXT),
            CAST(COALESCE(output_cost_usd, '0') AS TEXT),
            CAST(COALESCE(cache_read_cost_usd, '0') AS TEXT),
            CAST(COALESCE(cache_creation_cost_usd, '0') AS TEXT),
            CAST(COALESCE(total_cost_usd, '0') AS TEXT),
            CAST(ROUND(COALESCE(latency_ms, 0)) AS INTEGER),
            CASE WHEN first_token_ms IS NULL THEN NULL ELSE CAST(ROUND(first_token_ms) AS INTEGER) END,
            CASE WHEN duration_ms IS NULL THEN NULL ELSE CAST(ROUND(duration_ms) AS INTEGER) END,
            status_code,
            error_message,
            session_id,
            provider_type,
            is_streaming,
            cost_multiplier,
            created_at,
            {}
         FROM proxy_request_logs
         ORDER BY CASE WHEN COALESCE({}, 'proxy') = 'proxy' THEN 0 ELSE 1 END, created_at ASC",
        col_or("request_model", "NULL"),
        col_or("pricing_model", "NULL"),
        col_or("input_token_semantics", "0"),
        col_or("data_source", "'proxy'"),
        col_or("data_source", "'proxy'"),
    );

    let mut stmt = source.prepare(&sql)?;
    let mut exists_log = tx.prepare(
        "SELECT EXISTS(SELECT 1 FROM proxy_request_logs WHERE request_id = ?1)",
    )?;
    let mut exists_dedup = tx.prepare(
        "SELECT EXISTS(SELECT 1 FROM session_usage_dedup WHERE request_id = ?1)",
    )?;
    let mut exists_semantic = tx.prepare(
        "SELECT EXISTS(
            SELECT 1 FROM proxy_request_logs
            WHERE app_type = ?1
              AND LOWER(model) = LOWER(?2)
              AND input_tokens = ?3
              AND output_tokens = ?4
              AND created_at BETWEEN ?5 - 5 AND ?5 + 5
        )",
    )?;
    let mut insert = tx.prepare(
        "INSERT OR IGNORE INTO proxy_request_logs (
            request_id, provider_id, app_type, model, request_model, pricing_model,
            input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
            input_token_semantics, input_cost_usd, output_cost_usd, cache_read_cost_usd,
            cache_creation_cost_usd, total_cost_usd, latency_ms, first_token_ms, duration_ms,
            status_code, error_message, session_id, provider_type, is_streaming,
            cost_multiplier, created_at, data_source
         ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6,
            ?7, ?8, ?9, ?10,
            ?11, ?12, ?13, ?14,
            ?15, ?16, ?17, ?18, ?19,
            ?20, ?21, ?22, ?23, ?24,
            ?25, ?26, ?27
         )",
    )?;

    let mut imported = 0u64;
    let mut skipped = 0u64;

    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let request_id: String = row.get(0)?;
        let provider_id: String = row.get(1)?;
        let app_type: String = row.get(2)?;
        let model: String = row.get(3)?;
        let request_model: Option<String> = row.get(4)?;
        let pricing_model: Option<String> = row.get(5)?;
        let input_tokens: i64 = row.get(6)?;
        let output_tokens: i64 = row.get(7)?;
        let cache_read_tokens: i64 = row.get(8)?;
        let cache_creation_tokens: i64 = row.get(9)?;
        let input_token_semantics: i64 = row.get(10)?;
        let input_cost_usd: String = row.get(11)?;
        let output_cost_usd: String = row.get(12)?;
        let cache_read_cost_usd: String = row.get(13)?;
        let cache_creation_cost_usd: String = row.get(14)?;
        let total_cost_usd: String = row.get(15)?;
        let latency_ms: i64 = row.get(16)?;
        let first_token_ms: Option<i64> = row.get(17)?;
        let duration_ms: Option<i64> = row.get(18)?;
        let status_code: i64 = row.get(19)?;
        let error_message: Option<String> = row.get(20)?;
        let session_id: Option<String> = row.get(21)?;
        let provider_type: Option<String> = row.get(22)?;
        let is_streaming: i64 = row.get(23)?;
        let cost_multiplier: String = row.get(24)?;
        let created_at: i64 = row.get(25)?;
        let data_source: String = row
            .get::<_, Option<String>>(26)?
            .unwrap_or_else(|| "proxy".to_string());

        let dup_id = exists_log.query_row([&request_id], |r| r.get::<_, bool>(0))?
            || exists_dedup.query_row([&request_id], |r| r.get::<_, bool>(0))?;
        if dup_id {
            skipped += 1;
            continue;
        }

        let dup_semantic = exists_semantic.query_row(
            params![&app_type, &model, input_tokens, output_tokens, created_at],
            |r| r.get::<_, bool>(0),
        )?;
        if dup_semantic {
            skipped += 1;
            continue;
        }

        let changed = insert.execute(params![
            request_id,
            provider_id,
            app_type,
            model,
            request_model,
            pricing_model,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_creation_tokens,
            input_token_semantics,
            input_cost_usd,
            output_cost_usd,
            cache_read_cost_usd,
            cache_creation_cost_usd,
            total_cost_usd,
            latency_ms,
            first_token_ms,
            duration_ms,
            status_code,
            error_message,
            session_id,
            provider_type,
            is_streaming,
            cost_multiplier,
            created_at,
            data_source,
        ])?;
        if changed > 0 {
            imported += 1;
        } else {
            skipped += 1;
        }
    }

    Ok((imported, skipped))
}

#[derive(Debug, Clone, Copy)]
struct RollupMetrics {
    request_count: i64,
    success_count: i64,
    input_tokens: i64,
    output_tokens: i64,
    cache_read_tokens: i64,
    cache_creation_tokens: i64,
    total_cost: f64,
    avg_latency_ms: i64,
}

impl RollupMetrics {
    fn same_as(&self, other: &Self) -> bool {
        self.request_count == other.request_count
            && self.success_count == other.success_count
            && self.input_tokens == other.input_tokens
            && self.output_tokens == other.output_tokens
            && self.cache_read_tokens == other.cache_read_tokens
            && self.cache_creation_tokens == other.cache_creation_tokens
            && self.avg_latency_ms == other.avg_latency_ms
            && (self.total_cost - other.total_cost).abs() < 1e-9
    }
}

fn import_rollup_rows(
    source: &Connection,
    tx: &rusqlite::Transaction<'_>,
    source_key: &str,
) -> Result<u64, AppError> {
    if !table_exists(source, "usage_daily_rollups") {
        return Ok(0);
    }
    let cols = table_columns(source, "usage_daily_rollups");
    let col_or = |name: &str, fallback: &str| -> String {
        if cols.contains(name) {
            name.to_string()
        } else {
            fallback.to_string()
        }
    };

    let sql = format!(
        "SELECT
            date,
            app_type,
            provider_id,
            model,
            COALESCE({}, ''),
            COALESCE({}, ''),
            request_count,
            success_count,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_creation_tokens,
            {},
            CAST(COALESCE(total_cost_usd, '0') AS REAL),
            CAST(ROUND(COALESCE(avg_latency_ms, 0)) AS INTEGER)
         FROM usage_daily_rollups",
        col_or("request_model", "''"),
        col_or("pricing_model", "''"),
        col_or("input_token_semantics", "0"),
    );

    let mut source_stmt = source.prepare(&sql)?;
    let mut prev_stmt = tx.prepare(
        "SELECT request_count, success_count, input_tokens, output_tokens,
                cache_read_tokens, cache_creation_tokens,
                CAST(COALESCE(total_cost_usd, '0') AS REAL),
                CAST(ROUND(COALESCE(avg_latency_ms, 0)) AS INTEGER)
         FROM ccswitch_imported_rollups
         WHERE source_key = ?1 AND date = ?2 AND app_type = ?3
           AND provider_id = ?4 AND model = ?5 AND request_model = ?6 AND pricing_model = ?7",
    )?;
    let mut cur_stmt = tx.prepare(
        "SELECT request_count, success_count, input_tokens, output_tokens,
                cache_read_tokens, cache_creation_tokens, input_token_semantics,
                CAST(COALESCE(total_cost_usd, '0') AS REAL),
                CAST(ROUND(COALESCE(avg_latency_ms, 0)) AS INTEGER)
         FROM usage_daily_rollups
         WHERE date = ?1 AND app_type = ?2 AND provider_id = ?3
           AND model = ?4 AND request_model = ?5 AND pricing_model = ?6",
    )?;
    let mut upsert_rollup = tx.prepare(
        "INSERT OR REPLACE INTO usage_daily_rollups (
            date, app_type, provider_id, model, request_model, pricing_model,
            request_count, success_count, input_tokens, output_tokens,
            cache_read_tokens, cache_creation_tokens, input_token_semantics,
            total_cost_usd, avg_latency_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
    )?;
    let mut upsert_tracker = tx.prepare(
        "INSERT OR REPLACE INTO ccswitch_imported_rollups (
            source_key, date, app_type, provider_id, model, request_model, pricing_model,
            request_count, success_count, input_tokens, output_tokens,
            cache_read_tokens, cache_creation_tokens, input_token_semantics,
            total_cost_usd, avg_latency_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
    )?;

    let mut imported_rollups = 0u64;
    let mut rows = source_stmt.query([])?;
    while let Some(row) = rows.next()? {
        let date: String = row.get(0)?;
        let app_type: String = row.get(1)?;
        let provider_id: String = row.get(2)?;
        let model: String = row.get(3)?;
        let request_model: String = row.get(4)?;
        let pricing_model: String = row.get(5)?;
        let req: i64 = row.get(6)?;
        let succ: i64 = row.get(7)?;
        let raw_in: i64 = row.get(8)?;
        let out: i64 = row.get(9)?;
        let cr: i64 = row.get(10)?;
        let cc: i64 = row.get(11)?;
        let sem: i64 = row.get(12)?;
        let cost: f64 = row.get(13)?;
        let avg_lat: i64 = row.get(14)?;

        let fresh_in = normalize_fresh_input(&app_type, raw_in, cr, cc, sem);
        let latest = RollupMetrics {
            request_count: req.max(0),
            success_count: succ.max(0),
            input_tokens: fresh_in,
            output_tokens: out.max(0),
            cache_read_tokens: cr.max(0),
            cache_creation_tokens: cc.max(0),
            total_cost: if cost.is_finite() { cost.max(0.0) } else { 0.0 },
            avg_latency_ms: avg_lat.max(0),
        };

        let prev: Option<RollupMetrics> = prev_stmt
            .query_row(
                params![
                    source_key,
                    &date,
                    &app_type,
                    &provider_id,
                    &model,
                    &request_model,
                    &pricing_model
                ],
                |r| {
                    Ok(RollupMetrics {
                        request_count: r.get(0)?,
                        success_count: r.get(1)?,
                        input_tokens: r.get(2)?,
                        output_tokens: r.get(3)?,
                        cache_read_tokens: r.get(4)?,
                        cache_creation_tokens: r.get(5)?,
                        total_cost: r.get(6)?,
                        avg_latency_ms: r.get(7)?,
                    })
                },
            )
            .optional()?;

        let is_session_rollup = provider_id.starts_with('_');
        if !is_session_rollup && prev.as_ref().is_some_and(|p| p.same_as(&latest)) {
            continue;
        }

        let old = prev.unwrap_or(RollupMetrics {
            request_count: 0,
            success_count: 0,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            total_cost: 0.0,
            avg_latency_ms: 0,
        });

        let current: Option<RollupMetrics> = cur_stmt
            .query_row(
                params![
                    &date,
                    &app_type,
                    &provider_id,
                    &model,
                    &request_model,
                    &pricing_model
                ],
                |r| {
                    let cur_req: i64 = r.get(0)?;
                    let cur_succ: i64 = r.get(1)?;
                    let cur_in_raw: i64 = r.get(2)?;
                    let cur_out: i64 = r.get(3)?;
                    let cur_cr: i64 = r.get(4)?;
                    let cur_cc: i64 = r.get(5)?;
                    let cur_sem: i64 = r.get(6)?;
                    let cur_cost: f64 = r.get(7)?;
                    let cur_lat: i64 = r.get(8)?;
                    Ok(RollupMetrics {
                        request_count: cur_req,
                        success_count: cur_succ,
                        input_tokens: normalize_fresh_input(
                            &app_type, cur_in_raw, cur_cr, cur_cc, cur_sem,
                        ),
                        output_tokens: cur_out,
                        cache_read_tokens: cur_cr,
                        cache_creation_tokens: cur_cc,
                        total_cost: cur_cost,
                        avg_latency_ms: cur_lat,
                    })
                },
            )
            .optional()?;

        let cur = current.unwrap_or(RollupMetrics {
            request_count: 0,
            success_count: 0,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            total_cost: 0.0,
            avg_latency_ms: 0,
        });

        // Subtract previously imported contribution from this source.
        // - For proxy rollups (!provider_id.starts_with('_')), our local app has no proxy so
        //   adding the source's delta on top of local base is disjoint and exact.
        // - For session rollups (provider_id.starts_with('_')), both apps read the same local
        //   agent files on disk; summing would double-count! Take max(base, latest) so deleted
        //   historical sessions are restored while still-present local files are never doubled.
        let base_req = (cur.request_count - old.request_count).max(0);
        let base_succ = (cur.success_count - old.success_count).max(0);
        let base_in = (cur.input_tokens - old.input_tokens).max(0);
        let base_out = (cur.output_tokens - old.output_tokens).max(0);
        let base_cr = (cur.cache_read_tokens - old.cache_read_tokens).max(0);
        let base_cc = (cur.cache_creation_tokens - old.cache_creation_tokens).max(0);
        let base_cost = (cur.total_cost - old.total_cost).max(0.0);

        let (applied_req, applied_succ, applied_in, applied_out, applied_cr, applied_cc, applied_cost) =
            if is_session_rollup {
                (
                    (latest.request_count - base_req).max(0),
                    (latest.success_count - base_succ).max(0),
                    (latest.input_tokens - base_in).max(0),
                    (latest.output_tokens - base_out).max(0),
                    (latest.cache_read_tokens - base_cr).max(0),
                    (latest.cache_creation_tokens - base_cc).max(0),
                    (latest.total_cost - base_cost).max(0.0),
                )
            } else {
                (
                    latest.request_count,
                    latest.success_count,
                    latest.input_tokens,
                    latest.output_tokens,
                    latest.cache_read_tokens,
                    latest.cache_creation_tokens,
                    latest.total_cost,
                )
            };

        let new_req = base_req + applied_req;
        let new_succ = base_succ + applied_succ;
        let new_in = base_in + applied_in;
        let new_out = base_out + applied_out;
        let new_cr = base_cr + applied_cr;
        let new_cc = base_cc + applied_cc;
        let new_cost = (base_cost + applied_cost).max(0.0);
        let new_lat = if new_req > 0 {
            let base_lat_sum = (cur.avg_latency_ms.saturating_mul(cur.request_count)
                - old.avg_latency_ms.saturating_mul(old.request_count))
            .max(0);
            (base_lat_sum + latest.avg_latency_ms.saturating_mul(applied_req)) / new_req
        } else {
            0
        };

        let applied_metrics = RollupMetrics {
            request_count: applied_req,
            success_count: applied_succ,
            input_tokens: applied_in,
            output_tokens: applied_out,
            cache_read_tokens: applied_cr,
            cache_creation_tokens: applied_cc,
            total_cost: applied_cost,
            avg_latency_ms: latest.avg_latency_ms,
        };
        if prev.as_ref().is_some_and(|p| p.same_as(&applied_metrics)) {
            continue;
        }
        if prev.is_none()
            && applied_req == 0
            && applied_in == 0
            && applied_out == 0
            && applied_cr == 0
            && applied_cc == 0
            && applied_cost.abs() < 1e-9
        {
            upsert_tracker.execute(params![
                source_key,
                &date,
                &app_type,
                &provider_id,
                &model,
                &request_model,
                &pricing_model,
                0i64,
                0i64,
                0i64,
                0i64,
                0i64,
                0i64,
                INPUT_TOKEN_SEMANTICS_FRESH,
                "0.000000",
                latest.avg_latency_ms,
            ])?;
            continue;
        }

        upsert_rollup.execute(params![
            &date,
            &app_type,
            &provider_id,
            &model,
            &request_model,
            &pricing_model,
            new_req,
            new_succ,
            new_in,
            new_out,
            new_cr,
            new_cc,
            INPUT_TOKEN_SEMANTICS_FRESH,
            format!("{new_cost:.6}"),
            new_lat,
        ])?;

        upsert_tracker.execute(params![
            source_key,
            &date,
            &app_type,
            &provider_id,
            &model,
            &request_model,
            &pricing_model,
            applied_req,
            applied_succ,
            applied_in,
            applied_out,
            applied_cr,
            applied_cc,
            INPUT_TOKEN_SEMANTICS_FRESH,
            format!("{applied_cost:.6}"),
            latest.avg_latency_ms,
        ])?;

        imported_rollups += 1;
    }

    Ok(imported_rollups)
}
