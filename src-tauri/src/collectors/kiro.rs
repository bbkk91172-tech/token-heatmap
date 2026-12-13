//! Defensive read-only scanner for Kiro local session JSON/JSONL files (`~/.kiro/sessions`).
//!
//! Kiro session metadata files may or may not include token usage counters depending on
//! client version. This collector extracts exact counters when present and safely skips
//! files without usage metrics without emitting errors.

use crate::collectors::{
    cost_columns, metadata_modified_nanos, update_sync_state_on_conn, SessionSyncResult,
    SyncCursors,
};
use crate::database::{lock_conn, Database};
use crate::error::AppError;
use crate::paths::get_kiro_sessions_dir;
use crate::pricing::parser::TokenUsage;
use crate::services::sql_helpers::INPUT_TOKEN_SEMANTICS_FRESH;
use crate::services::usage_stats::find_model_pricing;
use rusqlite::params;
use rust_decimal::Decimal;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn sync_kiro_usage(
    db: &Database,
    cursors: &SyncCursors,
) -> Result<SessionSyncResult, AppError> {
    sync_kiro_from_dir(db, &get_kiro_sessions_dir(), cursors)
}

pub(crate) fn sync_kiro_from_dir(
    db: &Database,
    root: &Path,
    cursors: &SyncCursors,
) -> Result<SessionSyncResult, AppError> {
    let mut result = SessionSyncResult::default();
    if !root.is_dir() {
        return Ok(result);
    }

    let mut files = Vec::new();
    collect_kiro_files(root, 0, &mut files);

    for path in files {
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() > 32 * 1024 * 1024 {
            continue;
        }
        let modified = metadata_modified_nanos(&meta);
        let size = meta.len() as i64;
        let cursor_key = format!("kiro:v1:{}", path.display());
        if cursors.get(&cursor_key).is_some_and(|c| {
            c.last_modified == modified && c.last_line_offset == size
        }) {
            continue;
        }
        result.files_scanned += 1;
        match sync_file(db, &path, &cursor_key, modified, size) {
            Ok((imported, skipped)) => {
                result.imported += imported;
                result.skipped += skipped;
            }
            Err(e) => {
                log::debug!("[KIRO-SYNC] Skipping {}: {e}", path.display());
            }
        }
    }

    Ok(result)
}

fn collect_kiro_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if ft.is_dir() {
            collect_kiro_files(&path, depth + 1, out);
        } else if ft.is_file()
            && matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("json" | "jsonl")
            )
        {
            out.push(path);
        }
    }
}

struct KiroRecord {
    request_id: String,
    session_id: String,
    model: String,
    usage: TokenUsage,
    created_at: i64,
}

fn extract_u32(obj: &Value, keys: &[&str]) -> u32 {
    for key in keys {
        if let Some(v) = obj.get(*key).and_then(Value::as_u64) {
            return v.min(u32::MAX as u64) as u32;
        }
    }
    0
}

fn extract_usage_record(
    value: &Value,
    default_session: &str,
    default_model: &str,
    default_ts: i64,
    idx: usize,
) -> Option<KiroRecord> {
    let usage = value
        .get("usage")
        .or_else(|| value.get("tokenUsage"))
        .or_else(|| value.pointer("/metadata/usage"))
        .filter(|v| v.is_object())?;

    let input = extract_u32(usage, &["input_tokens", "inputTokens", "prompt_tokens", "promptTokens"]);
    let output = extract_u32(
        usage,
        &[
            "output_tokens",
            "outputTokens",
            "completion_tokens",
            "completionTokens",
        ],
    );
    let cache_read = extract_u32(
        usage,
        &[
            "cache_read_input_tokens",
            "cacheReadInputTokens",
            "cache_read_tokens",
            "cacheReadTokens",
        ],
    );
    let cache_creation = extract_u32(
        usage,
        &[
            "cache_creation_input_tokens",
            "cacheCreationInputTokens",
            "cache_write_tokens",
            "cacheWriteTokens",
        ],
    );

    if input == 0 && output == 0 && cache_read == 0 && cache_creation == 0 {
        return None;
    }

    let model = value
        .get("model")
        .or_else(|| value.get("modelId"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default_model)
        .to_string();

    let created_at = value
        .get("timestamp")
        .or_else(|| value.get("createdAt"))
        .or_else(|| value.get("lastModifiedAt"))
        .and_then(crate::collectors::helpers::parse_timestamp_to_ms)
        .map(|ms| ms / 1000)
        .unwrap_or(default_ts);

    let msg_id = value
        .get("id")
        .or_else(|| value.get("messageId"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("idx{idx}"));

    Some(KiroRecord {
        request_id: format!("kiro:{default_session}:{msg_id}"),
        session_id: default_session.to_string(),
        usage: TokenUsage {
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: cache_read,
            cache_creation_tokens: cache_creation,
            cache_creation_1h_tokens: 0,
            model: Some(model.clone()),
            message_id: None,
        },
        model,
        created_at,
    })
}

fn sync_file(
    db: &Database,
    path: &Path,
    cursor_key: &str,
    modified: i64,
    size: i64,
) -> Result<(u32, u32), AppError> {
    let text = fs::read_to_string(path).map_err(|e| AppError::io(path, e))?;
    let fallback_session = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("kiro")
        .to_string();
    let fallback_ts = (modified / 1_000_000_000).max(0);

    let mut records = Vec::new();
    if let Ok(root_val) = serde_json::from_str::<Value>(&text) {
        let session_id = root_val
            .get("id")
            .or_else(|| root_val.get("sessionId"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(&fallback_session)
            .to_string();
        let default_model = root_val
            .get("model")
            .or_else(|| root_val.get("modelId"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("unknown");
        let default_ts = root_val
            .get("lastModifiedAt")
            .or_else(|| root_val.get("createdAt"))
            .and_then(crate::collectors::helpers::parse_timestamp_to_ms)
            .map(|ms| ms / 1000)
            .unwrap_or(fallback_ts);

        if let Some(messages) = root_val.get("messages").and_then(Value::as_array) {
            for (idx, msg) in messages.iter().enumerate() {
                if let Some(rec) =
                    extract_usage_record(msg, &session_id, default_model, default_ts, idx)
                {
                    records.push(rec);
                }
            }
        } else if let Some(rec) =
            extract_usage_record(&root_val, &session_id, default_model, default_ts, 0)
        {
            records.push(rec);
        }
    } else {
        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                if let Some(rec) =
                    extract_usage_record(&val, &fallback_session, "unknown", fallback_ts, idx)
                {
                    records.push(rec);
                }
            }
        }
    }

    let mut conn = lock_conn!(db.conn);
    let tx = conn.transaction()?;
    let mut imported = 0u32;
    let mut skipped = 0u32;

    for rec in records {
        if tx.execute(
            "INSERT OR IGNORE INTO session_usage_dedup (data_source, request_id, semantic_id, has_entry_id)
             VALUES ('kiro_session', ?1, ?1, 1)",
            [&rec.request_id],
        )? == 0
        {
            skipped += 1;
            continue;
        }
        let amounts = cost_columns(
            "kiro",
            &rec.usage,
            find_model_pricing(&tx, &rec.model).as_ref(),
            Decimal::ONE,
        );
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO proxy_request_logs (
                request_id, provider_id, app_type, model, request_model,
                input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
                input_cost_usd, output_cost_usd, cache_read_cost_usd, cache_creation_cost_usd,
                total_cost_usd, latency_ms, status_code, session_id, provider_type,
                is_streaming, cost_multiplier, created_at, data_source, input_token_semantics
             ) VALUES (
                ?1, '_kiro_session', 'kiro', ?2, ?2,
                ?3, ?4, ?5, ?6,
                ?7, ?8, ?9, ?10,
                ?11, 0, 200, ?12, 'kiro_session',
                1, '1', ?13, 'kiro_session', ?14
             )",
            params![
                rec.request_id,
                rec.model,
                rec.usage.input_tokens,
                rec.usage.output_tokens,
                rec.usage.cache_read_tokens,
                rec.usage.cache_creation_tokens,
                amounts[0],
                amounts[1],
                amounts[2],
                amounts[3],
                amounts[4],
                rec.session_id,
                rec.created_at,
                INPUT_TOKEN_SEMANTICS_FRESH,
            ],
        )?;
        if inserted > 0 {
            imported += 1;
        } else {
            skipped += 1;
        }
    }

    update_sync_state_on_conn(&tx, cursor_key, modified, size)?;
    tx.commit()?;
    Ok((imported, skipped))
}
