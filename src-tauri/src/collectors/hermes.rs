//! Read-only incremental session usage collector for Nous Research Hermes Agent
//! (`~/.hermes/state.db` and `~/.hermes/profiles/*/state.db`).
//!
//! Opens Hermes SQLite databases strictly read-only (safe alongside WAL mode) and
//! estimates costs uniformly from the app's official API `model_pricing` table.

use crate::collectors::{
    cost_columns, metadata_modified_nanos, parse_timestamp_millis, update_sync_state_on_conn,
    SessionSyncResult, SyncCursors,
};
use crate::database::{lock_conn, Database};
use crate::error::AppError;
use crate::pricing::parser::TokenUsage;
use crate::services::sql_helpers::INPUT_TOKEN_SEMANTICS_FRESH;
use crate::services::usage_stats::find_model_pricing;
use rusqlite::{params, Connection, OpenFlags};
use rust_decimal::Decimal;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

pub(crate) fn sync_hermes_usage(
    db: &Database,
    cursors: &SyncCursors,
) -> Result<SessionSyncResult, AppError> {
    let mut result = SessionSyncResult::default();
    for db_path in crate::paths::get_hermes_db_paths() {
        match sync_hermes_db_file(db, &db_path, cursors) {
            Ok(part) => result.merge(part),
            Err(err) => result
                .errors
                .push(format!("Hermes DB {}: {err}", db_path.display())),
        }
    }
    Ok(result)
}

pub(crate) fn sync_hermes_db_file(
    db: &Database,
    db_path: &Path,
    cursors: &SyncCursors,
) -> Result<SessionSyncResult, AppError> {
    let Ok(meta) = fs::metadata(db_path) else {
        return Ok(SessionSyncResult::default());
    };
    let wal_modified = fs::metadata(format!("{}-wal", db_path.display()))
        .map(|m| metadata_modified_nanos(&m))
        .unwrap_or(0);
    let modified = metadata_modified_nanos(&meta).max(wal_modified);
    let file_len = meta.len() as i64;
    let key = format!("hermes:{}", db_path.to_string_lossy());

    if cursors.get(&key).is_some_and(|cursor| {
        cursor.last_modified == modified && cursor.last_line_offset == file_len
    }) {
        return Ok(SessionSyncResult::default());
    }

    let source = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let _ = source.busy_timeout(std::time::Duration::from_millis(500));

    // Dynamically inspect `sessions` columns so schema variations never break scanning
    let mut cols: HashSet<String> = HashSet::new();
    {
        let mut stmt = source.prepare("PRAGMA table_info(sessions)")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
        for col in rows.flatten() {
            cols.insert(col.to_ascii_lowercase());
        }
    }
    if !cols.contains("id") || !cols.contains("input_tokens") || !cols.contains("output_tokens") {
        return Ok(SessionSyncResult::default());
    }

    let model_expr = if cols.contains("model") {
        "COALESCE(model, 'unknown')"
    } else {
        "'unknown'"
    };
    let cache_read_expr = if cols.contains("cache_read_tokens") {
        "COALESCE(cache_read_tokens, 0)"
    } else if cols.contains("cached_tokens") {
        "COALESCE(cached_tokens, 0)"
    } else {
        "0"
    };
    let cache_write_expr = if cols.contains("cache_creation_tokens") {
        "COALESCE(cache_creation_tokens, 0)"
    } else if cols.contains("cache_write_tokens") {
        "COALESCE(cache_write_tokens, 0)"
    } else {
        "0"
    };
    let ts_expr = if cols.contains("ended_at") && cols.contains("started_at") {
        "COALESCE(ended_at, started_at, '')"
    } else if cols.contains("started_at") {
        "COALESCE(started_at, '')"
    } else if cols.contains("created_at") {
        "COALESCE(created_at, '')"
    } else {
        "''"
    };

    let select_sql = format!(
        "SELECT id, {model_expr}, COALESCE(input_tokens, 0), COALESCE(output_tokens, 0),
                {cache_read_expr}, {cache_write_expr}, CAST({ts_expr} AS TEXT)
         FROM sessions
         WHERE COALESCE(input_tokens, 0) > 0
            OR COALESCE(output_tokens, 0) > 0
            OR {cache_read_expr} > 0
            OR {cache_write_expr} > 0"
    );

    struct HermesSessionRow {
        id: String,
        model: String,
        input_tokens: u32,
        output_tokens: u32,
        cache_read_tokens: u32,
        cache_creation_tokens: u32,
        created_at: i64,
    }

    let fallback_ts = if modified > 0 {
        modified / 1_000_000_000
    } else {
        chrono::Utc::now().timestamp()
    };

    let mut rows_out = Vec::new();
    {
        let mut stmt = source.prepare(&select_sql)?;
        let rows = stmt.query_map([], |row| {
            let id: String = row.get(0)?;
            let raw_model: String = row.get(1)?;
            let input: i64 = row.get(2)?;
            let output: i64 = row.get(3)?;
            let cache_read: i64 = row.get(4)?;
            let cache_write: i64 = row.get(5)?;
            let raw_ts: String = row.get(6)?;
            Ok((id, raw_model, input, output, cache_read, cache_write, raw_ts))
        })?;

        for entry in rows.flatten() {
            let (id, raw_model, input, output, cache_read, cache_write, raw_ts) = entry;
            let model = raw_model
                .trim()
                .rsplit_once('/')
                .map(|(_, m)| m)
                .unwrap_or(raw_model.trim());
            let model = if model.is_empty() {
                "unknown".to_string()
            } else {
                model.to_string()
            };
            let created_at = parse_hermes_timestamp(&raw_ts, fallback_ts);

            rows_out.push(HermesSessionRow {
                id,
                model,
                input_tokens: input.max(0).min(u32::MAX as i64) as u32,
                output_tokens: output.max(0).min(u32::MAX as i64) as u32,
                cache_read_tokens: cache_read.max(0).min(u32::MAX as i64) as u32,
                cache_creation_tokens: cache_write.max(0).min(u32::MAX as i64) as u32,
                created_at,
            });
        }
    }

    let mut result = SessionSyncResult {
        files_scanned: 1,
        ..Default::default()
    };

    let mut conn = lock_conn!(db.conn);
    let tx = conn.transaction()?;

    for row in rows_out {
        let usage = TokenUsage {
            input_tokens: row.input_tokens,
            output_tokens: row.output_tokens,
            cache_read_tokens: row.cache_read_tokens,
            cache_creation_tokens: row.cache_creation_tokens,
            cache_creation_1h_tokens: 0,
            model: Some(row.model.clone()),
            message_id: None,
        };
        let [in_cost, out_cost, cr_cost, cc_cost, total_cost] = cost_columns(
            "hermes",
            &usage,
            find_model_pricing(&tx, &row.model).as_ref(),
            Decimal::ONE,
        );
        let request_id = format!("hermes:{}", row.id);

        // Update in-place if an active Hermes session accumulated more tokens since last sync
        let changed = tx.execute(
            "INSERT INTO proxy_request_logs (
                request_id, provider_id, app_type, model, request_model,
                input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
                input_cost_usd, output_cost_usd, cache_read_cost_usd, cache_creation_cost_usd,
                total_cost_usd, latency_ms, status_code, session_id, provider_type,
                is_streaming, cost_multiplier, created_at, data_source, input_token_semantics
             ) VALUES (?1, '_hermes_session', 'hermes', ?2, ?2, ?3, ?4, ?5, ?6,
                       ?7, ?8, ?9, ?10, ?11, 0, 200, ?12, 'hermes_session', 1, '1', ?13,
                       'hermes_session', ?14)
             ON CONFLICT(request_id) DO UPDATE SET
                model = excluded.model,
                request_model = excluded.request_model,
                input_tokens = excluded.input_tokens,
                output_tokens = excluded.output_tokens,
                cache_read_tokens = excluded.cache_read_tokens,
                cache_creation_tokens = excluded.cache_creation_tokens,
                input_cost_usd = excluded.input_cost_usd,
                output_cost_usd = excluded.output_cost_usd,
                cache_read_cost_usd = excluded.cache_read_cost_usd,
                cache_creation_cost_usd = excluded.cache_creation_cost_usd,
                total_cost_usd = excluded.total_cost_usd,
                created_at = excluded.created_at
             WHERE proxy_request_logs.input_tokens <> excluded.input_tokens
                OR proxy_request_logs.output_tokens <> excluded.output_tokens
                OR proxy_request_logs.cache_read_tokens <> excluded.cache_read_tokens
                OR proxy_request_logs.cache_creation_tokens <> excluded.cache_creation_tokens",
            params![
                request_id,
                row.model,
                row.input_tokens,
                row.output_tokens,
                row.cache_read_tokens,
                row.cache_creation_tokens,
                in_cost,
                out_cost,
                cr_cost,
                cc_cost,
                total_cost,
                row.id,
                row.created_at,
                INPUT_TOKEN_SEMANTICS_FRESH,
            ],
        )?;

        if changed > 0 {
            result.imported += 1;
        } else {
            result.skipped += 1;
        }
    }

    update_sync_state_on_conn(&tx, &key, modified, file_len)?;
    tx.commit()?;

    Ok(result)
}

fn parse_hermes_timestamp(raw: &str, fallback_sec: i64) -> i64 {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return fallback_sec;
    }
    if let Ok(num) = trimmed.parse::<i64>() {
        return if num > 10_000_000_000 { num / 1000 } else { num };
    }
    if let Ok(f) = trimmed.parse::<f64>() {
        if f.is_finite() && f > 0.0 {
            let n = f as i64;
            return if n > 10_000_000_000 { n / 1000 } else { n };
        }
    }
    if let Some(ms) = parse_timestamp_millis(trimmed) {
        return ms / 1000;
    }
    // SQLite CURRENT_TIMESTAMP format: "YYYY-MM-DD HH:MM:SS" (UTC)
    if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S") {
        return dt.and_utc().timestamp();
    }
    if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S%.f") {
        return dt.and_utc().timestamp();
    }
    fallback_sec
}
