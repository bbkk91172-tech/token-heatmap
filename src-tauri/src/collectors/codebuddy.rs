//! Import CodeBuddy's per-request usage from its session transcripts.
//!
//! Each model request (one `providerData.stepSeq` of an assistant turn) reports its
//! usage once, on the record that ends the step: the assistant `message`, or the
//! first `function_call` when the step only calls tools. `rawUsage` is the
//! provider's OpenAI-style usage: `prompt_tokens` is the whole input including cache
//! hits (`prompt_cache_hit_tokens + prompt_cache_miss_tokens == prompt_tokens`) and
//! `completion_tokens` already includes the thinking tokens. Rows are stored as
//! fresh input (`prompt_tokens - cache read - cache write`) with the cache counts
//! kept separately, so cost uses the normal Anthropic-style formula.
//!
//! Main transcripts live in `<config>/projects/<project>/<session>.jsonl`; teammate
//! and sub-agent transcripts in `<project>/<session>/subagents/*.jsonl`.
use crate::database::{lock_conn, Database};
use crate::error::AppError;
use crate::pricing::{calculator::CostCalculator, parser::TokenUsage};
use crate::collectors::{metadata_modified_nanos, update_sync_state_on_conn, SessionSyncResult};
use crate::services::{
    sql_helpers::INPUT_TOKEN_SEMANTICS_FRESH,
    usage_stats::find_model_pricing,
};
use rust_decimal::Decimal;
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
};

/// Token counts of one CodeBuddy request. `input` excludes cache reads and writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct TokenCounts {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub reasoning: u64,
}

fn number(value: &Value, pointer: &str) -> u64 {
    value.pointer(pointer).and_then(Value::as_u64).unwrap_or(0)
}

/// Usage of the request a record ends (`providerData.rawUsage`, falling back to the
/// normalized `providerData.usage`). `None` when the record carries no usage.
pub(crate) fn token_counts(provider_data: &Value) -> Option<TokenCounts> {
    if let Some(raw) = provider_data.get("rawUsage").filter(|v| v.is_object()) {
        let prompt = number(raw, "/prompt_tokens");
        let cache_read = [
            "/prompt_cache_hit_tokens",
            "/cache_read_input_tokens",
            "/cached_tokens",
            "/prompt_tokens_details/cached_tokens",
        ]
        .iter()
        .map(|pointer| number(raw, pointer))
        .max()
        .unwrap_or(0);
        let cache_write = number(raw, "/prompt_cache_write_tokens")
            .max(number(raw, "/cache_creation_input_tokens"));
        let reasoning = number(raw, "/completion_thinking_tokens")
            .max(number(raw, "/completion_tokens_details/reasoning_tokens"));
        return Some(TokenCounts {
            input: prompt.saturating_sub(cache_read.saturating_add(cache_write)),
            output: number(raw, "/completion_tokens"),
            cache_read,
            cache_write,
            reasoning,
        });
    }
    let usage = provider_data.get("usage").filter(|v| v.is_object())?;
    let prompt = number(usage, "/inputTokens");
    let cache_read = usage
        .get("inputTokensDetails")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|detail| number(detail, "/cached_tokens"))
        .sum::<u64>();
    let reasoning = usage
        .get("outputTokensDetails")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|detail| number(detail, "/reasoning_tokens"))
        .sum::<u64>();
    Some(TokenCounts {
        input: prompt.saturating_sub(cache_read),
        output: number(usage, "/outputTokens"),
        cache_read,
        cache_write: 0,
        reasoning,
    })
}

/// The model id the request used. Custom models are recorded as
/// `custom-local:<id>` in `requestModelId`; the prefix is dropped so the id matches
/// the pricing table and the model the user configured.
pub(crate) fn request_model(provider_data: &Value) -> Option<String> {
    ["requestModelId", "model"]
        .iter()
        .find_map(|key| provider_data.get(*key).and_then(Value::as_str))
        .map(|model| strip_custom_prefix(model.trim()))
        .filter(|model| !model.is_empty())
        .map(str::to_string)
}

/// `custom-local:deepseek-flash` → `deepseek-flash`; other ids are returned as is.
pub(crate) fn strip_custom_prefix(model: &str) -> &str {
    match model.split_once(':') {
        Some((prefix, id)) if prefix.starts_with("custom-") && !id.trim().is_empty() => id.trim(),
        _ => model,
    }
}

pub(crate) fn sync_codebuddy_usage(
    db: &Database,
    cursors: &crate::collectors::SyncCursors,
) -> Result<SessionSyncResult, AppError> {
    sync_projects_with_cursors(
        db,
        &crate::collectors::helpers::codebuddy::projects_dir(),
        cursors,
    )
}

/// Main transcripts, then sub-agent transcripts paired with their parent session id
/// (the `<session>` directory name): sub-agent records carry their own `sessionId`,
/// but their requests belong to the parent session.
fn usage_files(projects: &Path) -> Vec<(PathBuf, Option<String>)> {
    let mains = crate::collectors::helpers::codebuddy::session_files(projects);
    let subagents: Vec<(PathBuf, Option<String>)> = mains
        .iter()
        .filter_map(|main| {
            let stem = main.file_stem()?;
            Some((
                main.with_file_name(stem).join("subagents"),
                stem.to_string_lossy().into_owned(),
            ))
        })
        .flat_map(|(dir, parent)| {
            fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("jsonl"))
                .map(|path| (path, Some(parent.clone())))
                .collect::<Vec<_>>()
        })
        .collect();
    let mut files: Vec<(PathBuf, Option<String>)> =
        mains.into_iter().map(|path| (path, None)).collect();
    files.extend(subagents);
    files
}

#[cfg(test)]
fn sync_projects(db: &Database, projects: &Path) -> Result<SessionSyncResult, AppError> {
    sync_projects_with_cursors(
        db,
        projects,
        &crate::collectors::load_sync_cursors(db)?,
    )
}

fn sync_projects_with_cursors(
    db: &Database,
    projects: &Path,
    cursors: &crate::collectors::SyncCursors,
) -> Result<SessionSyncResult, AppError> {
    let mut result = SessionSyncResult::default();
    for (path, parent_session) in usage_files(projects) {
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let modified = metadata_modified_nanos(&meta);
        let key = format!("codebuddy:{}", path.to_string_lossy());
        let cursor = cursors.get(&key);
        if cursor
            .is_some_and(|c| c.last_modified == modified && c.last_line_offset == meta.len() as i64)
        {
            continue;
        }
        // Transcripts are append-only: resume after the last complete line. A shorter
        // file was rewritten, so read it again (receipts keep requests from doubling).
        let offset = cursor
            .map(|c| c.last_line_offset)
            .filter(|offset| *offset >= 0 && *offset <= meta.len() as i64)
            .unwrap_or(0);
        match sync_file(db, &path, parent_session.as_deref(), &key, modified, offset) {
            Ok(part) => result.merge(part),
            Err(error) => result
                .errors
                .push(format!("CodeBuddy session {}: {error}", path.display())),
        }
    }
    Ok(result)
}

struct Entry {
    request_id: String,
    session_id: String,
    model: String,
    usage: TokenUsage,
    created_ms: i64,
}

/// `parent_session`: the parent of a sub-agent transcript; the record's own
/// `sessionId` is the sub-agent's and only keys the request receipt.
fn entry(record: &Value, parent_session: Option<&str>) -> Option<Entry> {
    match record.get("type").and_then(Value::as_str) {
        Some("message") if record.get("role").and_then(Value::as_str) == Some("assistant") => {}
        Some("function_call") => {}
        _ => return None,
    }
    let provider = record.get("providerData")?;
    let counts = token_counts(provider)?;
    if counts.input == 0 && counts.output == 0 && counts.cache_read == 0 && counts.cache_write == 0
    {
        return None;
    }
    let session = record
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    // One request per (messageId, stepSeq); fall back to the record id.
    let request = match (
        provider.get("messageId").and_then(Value::as_str),
        provider.get("stepSeq").and_then(Value::as_i64),
    ) {
        (Some(message), Some(step)) => format!("codebuddy:{session}:{message}:{step}"),
        _ => format!(
            "codebuddy:{session}:{}",
            record.get("id").and_then(Value::as_str)?
        ),
    };
    let model = request_model(provider).unwrap_or_else(|| "unknown".into());
    let to_u32 = |n: u64| n.min(u32::MAX as u64) as u32;
    Some(Entry {
        request_id: request,
        session_id: parent_session.map(str::to_string).unwrap_or(session),
        usage: TokenUsage {
            input_tokens: to_u32(counts.input),
            output_tokens: to_u32(counts.output),
            cache_read_tokens: to_u32(counts.cache_read),
            cache_creation_tokens: to_u32(counts.cache_write),
            cache_creation_1h_tokens: 0,
            model: Some(model.clone()),
            message_id: None,
        },
        model,
        created_ms: record.get("timestamp").and_then(Value::as_i64)?,
    })
}

fn sync_file(
    db: &Database,
    path: &Path,
    parent_session: Option<&str>,
    key: &str,
    modified: i64,
    offset: i64,
) -> Result<SessionSyncResult, AppError> {
    let mut file = fs::File::open(path).map_err(|error| AppError::io(path, error))?;
    file.seek(SeekFrom::Start(offset as u64))
        .map_err(|error| AppError::io(path, error))?;
    let mut reader = BufReader::new(file);
    let mut buffer = Vec::new();
    let mut bytes = offset;
    let mut entries = Vec::new();
    let mut result = SessionSyncResult {
        files_scanned: 1,
        ..Default::default()
    };
    loop {
        buffer.clear();
        let size = reader
            .read_until(b'\n', &mut buffer)
            .map_err(|error| AppError::io(path, error))?;
        // A live writer may have flushed only part of its last record; retry next round.
        if size == 0 || buffer.last() != Some(&b'\n') {
            break;
        }
        bytes += size as i64;
        if let Some(entry) = serde_json::from_slice::<Value>(&buffer)
            .ok()
            .as_ref()
            .and_then(|record| entry(record, parent_session))
        {
            entries.push(entry);
        }
    }

    let mut conn = lock_conn!(db.conn);
    let tx = conn.transaction()?;
    for entry in entries {
        // Permanent receipts prevent re-import after log rewrites or detail pruning.
        if tx.execute(
            "INSERT OR IGNORE INTO session_usage_dedup (data_source, request_id, semantic_id, has_entry_id) VALUES ('codebuddy_session', ?1, ?1, 1)",
            [&entry.request_id],
        )? == 0
        {
            result.skipped += 1;
            continue;
        }
        let usage = &entry.usage;
        let amounts = costs(&tx, &entry.model, usage);
        tx.execute(
            "INSERT OR IGNORE INTO proxy_request_logs (
                request_id, provider_id, app_type, model, request_model, input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
                input_cost_usd, output_cost_usd, cache_read_cost_usd, cache_creation_cost_usd, total_cost_usd,
                latency_ms, first_token_ms, status_code, session_id, provider_type, is_streaming, cost_multiplier, created_at, data_source, input_token_semantics
            ) VALUES (?1, '_codebuddy_session', 'codebuddy', ?2, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, NULL, 200, ?12, 'codebuddy_session', 1, '1', ?13, 'codebuddy_session', ?14)",
            rusqlite::params![
                entry.request_id,
                entry.model,
                usage.input_tokens,
                usage.output_tokens,
                usage.cache_read_tokens,
                usage.cache_creation_tokens,
                amounts[0],
                amounts[1],
                amounts[2],
                amounts[3],
                amounts[4],
                entry.session_id,
                entry.created_ms / 1000,
                INPUT_TOKEN_SEMANTICS_FRESH,
            ],
        )?;
        result.imported += 1;
    }
    update_sync_state_on_conn(&tx, key, modified, bytes)?;
    tx.commit()?;
    Ok(result)
}

pub(crate) fn costs(conn: &rusqlite::Connection, model: &str, usage: &TokenUsage) -> [String; 5] {
    find_model_pricing(conn, model)
        .map(|pricing| {
            let cost =
                CostCalculator::calculate_for_app("codebuddy", usage, &pricing, Decimal::ONE);
            [
                cost.input_cost,
                cost.output_cost,
                cost.cache_read_cost,
                cost.cache_creation_cost,
                cost.total_cost,
            ]
        })
        .unwrap_or([Decimal::ZERO; 5])
        .map(|value| value.to_string())
}

