//! Read-only incremental session usage collector for OpenClaw (`~/.openclaw/agents/*/sessions/*.jsonl`).
//!
//! Calculates estimated costs uniformly from the app's official API `model_pricing` table.

use crate::collectors::{
    cost_columns, metadata_modified_nanos, parse_timestamp_millis, update_sync_state_on_conn,
    SessionSyncResult, SyncCursors,
};
use crate::database::{lock_conn, Database};
use crate::error::AppError;
use crate::pricing::parser::TokenUsage;
use crate::services::sql_helpers::INPUT_TOKEN_SEMANTICS_FRESH;
use crate::services::usage_stats::find_model_pricing;
use rusqlite::params;
use rust_decimal::Decimal;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

pub(crate) fn sync_openclaw_usage(
    db: &Database,
    cursors: &SyncCursors,
) -> Result<SessionSyncResult, AppError> {
    let root = crate::paths::get_openclaw_data_dir();
    sync_openclaw_from_dir(db, &root, cursors)
}

pub(crate) fn sync_openclaw_from_dir(
    db: &Database,
    root: &Path,
    cursors: &SyncCursors,
) -> Result<SessionSyncResult, AppError> {
    let mut result = SessionSyncResult::default();
    let agents_dir = root.join("agents");
    if !agents_dir.is_dir() {
        return Ok(result);
    }

    let mut files: Vec<(String, PathBuf)> = Vec::new();
    let Ok(agents) = fs::read_dir(&agents_dir) else {
        return Ok(result);
    };
    for agent_entry in agents.flatten() {
        let sessions_dir = agent_entry.path().join("sessions");
        if !sessions_dir.is_dir() {
            continue;
        }
        let agent_name = agent_entry.file_name().to_string_lossy().to_string();
        if let Ok(entries) = fs::read_dir(&sessions_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file()
                    && path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("jsonl"))
                {
                    files.push((agent_name.clone(), path));
                }
            }
        }
    }

    for (agent_name, path) in files {
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let modified = metadata_modified_nanos(&meta);
        let file_len = meta.len() as i64;
        let key = format!("openclaw:{}", path.to_string_lossy());

        if cursors.get(&key).is_some_and(|cursor| {
            cursor.last_modified == modified && cursor.last_line_offset == file_len
        }) {
            continue;
        }

        match sync_openclaw_file(db, &path, &agent_name, &key, modified, file_len) {
            Ok(part) => result.merge(part),
            Err(err) => result
                .errors
                .push(format!("OpenClaw session {}: {err}", path.display())),
        }
    }

    Ok(result)
}

struct ParsedOpenClawRecord {
    request_id: String,
    model: String,
    session_id: String,
    usage: TokenUsage,
    created_at: i64,
}

fn read_u32_any(obj: &Value, keys: &[&str]) -> u32 {
    for key in keys {
        if let Some(val) = obj.get(*key).and_then(Value::as_u64) {
            return val.min(u32::MAX as u64) as u32;
        }
    }
    0
}

fn normalize_model_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "unknown".to_string();
    }
    trimmed
        .rsplit_once('/')
        .map(|(_, model)| model)
        .unwrap_or(trimmed)
        .to_string()
}

fn extract_usage_value(entry: &Value) -> Option<&Value> {
    entry
        .get("usage")
        .filter(|v| v.is_object())
        .or_else(|| {
            entry
                .get("message")
                .and_then(|m| m.get("usage"))
                .filter(|v| v.is_object())
        })
        .or_else(|| {
            entry
                .get("data")
                .and_then(|d| d.get("usage"))
                .filter(|v| v.is_object())
        })
}

fn extract_model(entry: &Value) -> Option<String> {
    let candidates = [
        entry.get("model"),
        entry.get("message").and_then(|m| m.get("model")),
        entry.get("data").and_then(|d| d.get("model")),
        entry.get("modelId"),
    ];
    for candidate in candidates.into_iter().flatten() {
        if let Some(s) = candidate.as_str() {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(normalize_model_name(trimmed));
            }
        }
    }
    None
}

fn extract_timestamp_sec(entry: &Value, fallback_sec: i64) -> i64 {
    let candidates = [
        entry.get("timestamp"),
        entry.get("createdAt"),
        entry.get("message").and_then(|m| m.get("timestamp")),
    ];
    for candidate in candidates.into_iter().flatten() {
        if let Some(s) = candidate.as_str() {
            if let Some(ms) = parse_timestamp_millis(s) {
                return ms / 1000;
            }
        } else if let Some(num) = candidate.as_i64() {
            return if num > 10_000_000_000 { num / 1000 } else { num };
        }
    }
    fallback_sec
}

fn sync_openclaw_file(
    db: &Database,
    path: &Path,
    agent_name: &str,
    key: &str,
    modified: i64,
    file_len: i64,
) -> Result<SessionSyncResult, AppError> {
    let file = File::open(path).map_err(|e| AppError::io(path, e))?;
    let reader = BufReader::new(file);

    let fallback_session_id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("session")
        .to_string();
    let fallback_ts = if modified > 0 {
        modified / 1_000_000_000
    } else {
        chrono::Utc::now().timestamp()
    };

    let mut session_id = fallback_session_id;
    let mut current_model = "unknown".to_string();
    let mut records = Vec::new();

    for (line_idx, line_res) in reader.lines().enumerate() {
        let Ok(line) = line_res else {
            continue;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        if entry.get("type").and_then(Value::as_str) == Some("session") {
            if let Some(id) = entry.get("id").and_then(Value::as_str) {
                if !id.trim().is_empty() {
                    session_id = id.trim().to_string();
                }
            }
        }

        if let Some(m) = extract_model(&entry) {
            current_model = m;
        }

        let Some(usage_val) = extract_usage_value(&entry) else {
            continue;
        };

        let input_tokens = read_u32_any(usage_val, &["input", "input_tokens", "prompt_tokens"]);
        let output_tokens = read_u32_any(
            usage_val,
            &["output", "output_tokens", "completion_tokens"],
        );
        let cache_read_tokens = read_u32_any(
            usage_val,
            &[
                "cacheRead",
                "cache_read",
                "cache_read_tokens",
                "cache_read_input_tokens",
            ],
        );
        let cache_creation_tokens = read_u32_any(
            usage_val,
            &[
                "cacheWrite",
                "cache_write",
                "cache_creation_tokens",
                "cache_creation_input_tokens",
            ],
        );

        if input_tokens == 0
            && output_tokens == 0
            && cache_read_tokens == 0
            && cache_creation_tokens == 0
        {
            continue;
        }

        let entry_id = entry
            .get("id")
            .and_then(Value::as_str)
            .or_else(|| entry.get("message").and_then(|m| m.get("id")).and_then(Value::as_str));

        let request_id = if let Some(id) = entry_id.filter(|s| !s.trim().is_empty()) {
            format!("openclaw:{agent_name}:{session_id}:{}", id.trim())
        } else {
            let mut hasher = Sha256::new();
            hasher.update(agent_name.as_bytes());
            hasher.update(b":");
            hasher.update(session_id.as_bytes());
            hasher.update(b":");
            hasher.update(line_idx.to_string().as_bytes());
            hasher.update(b":");
            hasher.update(trimmed.as_bytes());
            let digest = format!("{:x}", hasher.finalize());
            format!("openclaw:{agent_name}:{session_id}:{}", &digest[..16])
        };

        let model = current_model.clone();
        let created_at = extract_timestamp_sec(&entry, fallback_ts);

        records.push(ParsedOpenClawRecord {
            request_id,
            model: model.clone(),
            session_id: session_id.clone(),
            usage: TokenUsage {
                input_tokens,
                output_tokens,
                cache_read_tokens,
                cache_creation_tokens,
                cache_creation_1h_tokens: 0,
                model: Some(model),
                message_id: None,
            },
            created_at,
        });
    }

    let mut result = SessionSyncResult {
        files_scanned: 1,
        ..Default::default()
    };

    let mut conn = lock_conn!(db.conn);
    let tx = conn.transaction()?;

    for rec in records {
        let [in_cost, out_cost, cr_cost, cc_cost, total_cost] = cost_columns(
            "openclaw",
            &rec.usage,
            find_model_pricing(&tx, &rec.model).as_ref(),
            Decimal::ONE,
        );

        let changed = tx.execute(
            "INSERT OR IGNORE INTO proxy_request_logs (
                request_id, provider_id, app_type, model, request_model,
                input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
                input_cost_usd, output_cost_usd, cache_read_cost_usd, cache_creation_cost_usd,
                total_cost_usd, latency_ms, status_code, session_id, provider_type,
                is_streaming, cost_multiplier, created_at, data_source, input_token_semantics
             ) VALUES (?1, '_openclaw_session', 'openclaw', ?2, ?2, ?3, ?4, ?5, ?6,
                       ?7, ?8, ?9, ?10, ?11, 0, 200, ?12, 'openclaw_session', 1, '1', ?13,
                       'openclaw_session', ?14)",
            params![
                rec.request_id,
                rec.model,
                rec.usage.input_tokens,
                rec.usage.output_tokens,
                rec.usage.cache_read_tokens,
                rec.usage.cache_creation_tokens,
                in_cost,
                out_cost,
                cr_cost,
                cc_cost,
                total_cost,
                rec.session_id,
                rec.created_at,
                INPUT_TOKEN_SEMANTICS_FRESH,
            ],
        )?;

        if changed > 0 {
            result.imported += 1;
        } else {
            result.skipped += 1;
        }
    }

    update_sync_state_on_conn(&tx, key, modified, file_len)?;
    tx.commit()?;

    Ok(result)
}
