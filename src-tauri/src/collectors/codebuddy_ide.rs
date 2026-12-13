//! Import usage from the CodeBuddy IDE plugins (JetBrains, VS Code) and the CodeBuddy
//! IDE itself. They share one engine and one store, separate from the CodeBuddy Code
//! CLI transcripts that `session_usage_codebuddy` reads:
//!
//! `<data root>/Data/<account>/<IDE type>/<account>/history/<workspace>/<conversation>/index.json`
//!
//! The data root is `CodeBuddyExtension` under `~/Library/Application Support` (macOS),
//! `~/AppData/Local` (Windows) or `~/.local/share` (elsewhere); the plugin derives it
//! from the home directory, not from environment variables. Signed out, `<account>` is
//! `default` and the third level is an encoded workspace path; the depth is the same.
//!
//! A conversation's `index.json` is `{messages: [id], requests: [{id, type, state,
//! startedAt (ms), messages: [id], usage}]}`, rewritten whole on every change. One
//! request is one user turn, possibly several model calls: `usage` sums them and is
//! written together with `state: "complete"` when the turn ends, so only finished
//! requests are imported (an unfinished one would be locked in half-counted by its
//! receipt). `inputTokens` includes the cache hits (`cacheTokens`) and writes
//! (`cachedWriteTokens`); rows store fresh input like the CLI importer. `credit` is a
//! CodeBuddy point count, not dollars, and is not used as cost.
//!
//! The model id is on the request's messages (`extra.modelId`, `custom-local:` prefix
//! dropped); the workspace `index.json` names the conversation's selected model as a
//! fallback. Message files are read only for requests not imported yet.
use crate::database::{lock_conn, Database};
use crate::error::AppError;
use crate::pricing::parser::TokenUsage;
use crate::collectors::codebuddy::{costs, strip_custom_prefix};
use crate::collectors::{metadata_modified_nanos, update_sync_state_on_conn, SessionSyncResult};
use crate::services::sql_helpers::INPUT_TOKEN_SEMANTICS_FRESH;
use serde_json::Value;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

const DATA_SOURCE: &str = "codebuddy_ide_session";
/// Cursor key prefix; bump it to make every conversation file be read again.
const CURSOR_PREFIX: &str = "codebuddy-ide:v1:";
/// How many of a request's messages, newest first, are opened to find its model.
const MODEL_LOOKUP_MESSAGES: usize = 3;

/// `CodeBuddyExtension/Data` for the given OS, mirroring the plugin's own choice.
fn data_root_for(home: &Path, os: &str) -> PathBuf {
    let base = match os {
        "macos" => home.join("Library").join("Application Support"),
        "windows" => home.join("AppData").join("Local"),
        _ => home.join(".local").join("share"),
    };
    base.join("CodeBuddyExtension").join("Data")
}

pub(crate) fn sync_codebuddy_ide_usage(
    db: &Database,
    cursors: &crate::collectors::SyncCursors,
) -> Result<SessionSyncResult, AppError> {
    let root = data_root_for(&crate::paths::get_home_dir(), std::env::consts::OS);
    sync_root_with_cursors(db, &root, cursors)
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

/// Every `history/<workspace>` directory under the data root.
fn workspace_dirs(root: &Path) -> Vec<PathBuf> {
    let mut workspaces = Vec::new();
    for account in subdirs(root) {
        for ide in subdirs(&account) {
            for scope in subdirs(&ide) {
                workspaces.extend(subdirs(&scope.join("history")));
            }
        }
    }
    workspaces
}

#[cfg(test)]
fn sync_root(db: &Database, root: &Path) -> Result<SessionSyncResult, AppError> {
    sync_root_with_cursors(
        db,
        root,
        &crate::collectors::load_sync_cursors(db)?,
    )
}

fn sync_root_with_cursors(
    db: &Database,
    root: &Path,
    cursors: &crate::collectors::SyncCursors,
) -> Result<SessionSyncResult, AppError> {
    let mut result = SessionSyncResult::default();
    for workspace in workspace_dirs(root) {
        // Read lazily: only needed when a conversation changed.
        let mut selected_models: Option<Value> = None;
        for conversation in subdirs(&workspace) {
            let path = conversation.join("index.json");
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            let modified = metadata_modified_nanos(&meta);
            let size = meta.len() as i64;
            let key = format!("{CURSOR_PREFIX}{}", path.to_string_lossy());
            if cursors
                .get(&key)
                .is_some_and(|c| c.last_modified == modified && c.last_line_offset == size)
            {
                continue;
            }
            let workspace_index = selected_models.get_or_insert_with(|| {
                fs::read(workspace.join("index.json"))
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .unwrap_or(Value::Null)
            });
            match sync_conversation(db, &conversation, workspace_index, &key, modified, size) {
                Ok(part) => result.merge(part),
                Err(error) => result.errors.push(format!(
                    "CodeBuddy IDE conversation {}: {error}",
                    path.display()
                )),
            }
        }
    }
    Ok(result)
}

/// Token counts of one finished request, `input` excluding cache reads and writes.
/// `None` for unfinished requests and ones without usage.
fn request_usage(request: &Value) -> Option<TokenUsage> {
    if request.get("state").and_then(Value::as_str) != Some("complete") {
        return None;
    }
    let usage = request.get("usage").filter(|usage| usage.is_object())?;
    let number = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    let cache_read = number("cacheTokens");
    let cache_write = number("cachedWriteTokens");
    let input = number("inputTokens").saturating_sub(cache_read.saturating_add(cache_write));
    let output = number("outputTokens");
    if input == 0 && output == 0 && cache_read == 0 && cache_write == 0 {
        return None;
    }
    let to_u32 = |n: u64| n.min(u32::MAX as u64) as u32;
    Some(TokenUsage {
        input_tokens: to_u32(input),
        output_tokens: to_u32(output),
        cache_read_tokens: to_u32(cache_read),
        cache_creation_tokens: to_u32(cache_write),
        cache_creation_1h_tokens: 0,
        model: None,
        message_id: None,
    })
}

fn model_id(raw: &str) -> Option<String> {
    let model = strip_custom_prefix(raw.trim());
    (!model.is_empty()).then(|| model.to_string())
}

/// The model a request ran on: `extra.modelId` on its newest messages.
fn message_model(conversation: &Path, request: &Value) -> Option<String> {
    request
        .get("messages")
        .and_then(Value::as_array)?
        .iter()
        .rev()
        .filter_map(Value::as_str)
        .take(MODEL_LOOKUP_MESSAGES)
        .find_map(|id| {
            let bytes = fs::read(conversation.join("messages").join(format!("{id}.json"))).ok()?;
            let message: Value = serde_json::from_slice(&bytes).ok()?;
            model_id(message.pointer("/extra/modelId")?.as_str()?)
        })
}

/// The conversation's selected model from the workspace index: `selectedModelId`,
/// or `modelMap[<request type>]` in older stores.
fn selected_model(workspace_index: &Value, conversation_id: &str, kind: &str) -> Option<String> {
    let conversation = workspace_index
        .get("conversations")
        .and_then(Value::as_array)?
        .iter()
        .find(|c| c.get("id").and_then(Value::as_str) == Some(conversation_id))?;
    conversation
        .get("selectedModelId")
        .and_then(Value::as_str)
        .or_else(|| conversation.pointer(&format!("/modelMap/{kind}"))?.as_str())
        .and_then(model_id)
}

struct Entry {
    request_id: String,
    model: String,
    usage: TokenUsage,
    created_ms: i64,
}

fn sync_conversation(
    db: &Database,
    conversation: &Path,
    workspace_index: &Value,
    key: &str,
    modified: i64,
    size: i64,
) -> Result<SessionSyncResult, AppError> {
    let path = conversation.join("index.json");
    let bytes = fs::read(&path).map_err(|error| AppError::io(&path, error))?;
    let mut result = SessionSyncResult {
        files_scanned: 1,
        ..Default::default()
    };
    // The plugin rewrites the file in place; a read that catches it half written is
    // retried next round (the cursor is left untouched).
    let Ok(index) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(result);
    };
    let conversation_id = conversation
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let candidates: Vec<(String, &Value, TokenUsage)> = index
        .get("requests")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|request| {
            let id = request.get("id").and_then(Value::as_str)?;
            Some((
                format!("codebuddy-ide:{id}"),
                request,
                request_usage(request)?,
            ))
        })
        .collect();

    let known: HashSet<String> = {
        let conn = lock_conn!(db.conn);
        let mut stmt = conn.prepare(
            "SELECT 1 FROM session_usage_dedup WHERE data_source = ?1 AND request_id = ?2",
        )?;
        let mut known = HashSet::new();
        for (request_id, _, _) in &candidates {
            if stmt.exists(rusqlite::params![DATA_SOURCE, request_id])? {
                known.insert(request_id.clone());
            }
        }
        known
    };

    let mut entries = Vec::new();
    for (request_id, request, mut usage) in candidates {
        if known.contains(&request_id) {
            result.skipped += 1;
            continue;
        }
        let Some(created_ms) = request.get("startedAt").and_then(Value::as_i64) else {
            continue;
        };
        let kind = request.get("type").and_then(Value::as_str).unwrap_or("");
        let model = message_model(conversation, request)
            .or_else(|| selected_model(workspace_index, &conversation_id, kind))
            .unwrap_or_else(|| "unknown".into());
        usage.model = Some(model.clone());
        entries.push(Entry {
            request_id,
            model,
            usage,
            created_ms,
        });
    }

    let mut conn = lock_conn!(db.conn);
    let tx = conn.transaction()?;
    for entry in entries {
        // Permanent receipts prevent re-import after rewrites or detail pruning.
        if tx.execute(
            "INSERT OR IGNORE INTO session_usage_dedup (data_source, request_id, semantic_id, has_entry_id) VALUES (?1, ?2, ?2, 1)",
            rusqlite::params![DATA_SOURCE, entry.request_id],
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
            ) VALUES (?1, '_codebuddy_session', 'codebuddy', ?2, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, NULL, 200, ?12, ?13, 1, '1', ?14, ?13, ?15)",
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
                conversation_id,
                DATA_SOURCE,
                entry.created_ms / 1000,
                INPUT_TOKEN_SEMANTICS_FRESH,
            ],
        )?;
        result.imported += 1;
    }
    update_sync_state_on_conn(&tx, key, modified, size)?;
    tx.commit()?;
    Ok(result)
}

