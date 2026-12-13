//! Native Qoder transcripts carry Anthropic-shaped usage, including custom
//! provider identity. Import token usage without treating account Credits as USD.
//! Subagent transcripts under <session-id>/subagents/ carry the parent's
//! sessionId; import their usage alongside the main transcript and deduplicate
//! inherited messages by the same request identity.
use crate::{
    database::{lock_conn, Database},
    error::AppError,
    pricing::{calculator::CostCalculator, parser::TokenUsage},
    paths::QoderEdition,
    collectors::{
        metadata_modified_nanos, parse_timestamp_millis, update_sync_state_on_conn,
        SessionSyncResult,
    },
    services::{
        sql_helpers::{INPUT_TOKEN_SEMANTICS_FRESH, INPUT_TOKEN_SEMANTICS_TOTAL},
        usage_stats::find_model_pricing,
    },
};
use rust_decimal::Decimal;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};

/// 两个版本的会话都导入（用户可能先后用过两个版本），统一记在应用 `qoder` 下；
/// 请求 ID 和游标按版本分开，互不覆盖。
pub(crate) fn sync_qoder_usage(
    db: &Database,
    cursors: &crate::collectors::SyncCursors,
) -> Result<SessionSyncResult, AppError> {
    let mut result = SessionSyncResult::default();
    for edition in QoderEdition::ALL {
        let root = crate::paths::get_qoder_data_dir(edition).join("projects");
        if !root.is_dir() {
            continue;
        }
        let providers = match crate::collectors::helpers::qoder::providers(edition) {
            Ok(providers) => providers.into_iter().collect::<serde_json::Map<_, _>>(),
            Err(error) => {
                result
                    .errors
                    .push(format!("{}: {error}", edition_id(edition)));
                continue;
            }
        };
        match sync_root(db, cursors, edition, &root, &providers) {
            Ok(part) => result.merge(part),
            Err(error) => result
                .errors
                .push(format!("{}: {error}", edition_id(edition))),
        }
    }
    Ok(result)
}

/// 请求 ID、游标里区分版本用的前缀
fn edition_id(edition: QoderEdition) -> &'static str {
    match edition {
        QoderEdition::Global => "qoder",
        QoderEdition::Cn => "qoder-cn",
    }
}

fn transcript_files(root: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            transcript_files(&entry.path(), depth + 1, files);
        } else if kind.is_file() && entry.path().extension().is_some_and(|ext| ext == "jsonl") {
            files.push(entry.path());
        }
    }
}

fn sync_root(
    db: &Database,
    cursors: &crate::collectors::SyncCursors,
    edition: QoderEdition,
    root: &Path,
    providers: &serde_json::Map<String, Value>,
) -> Result<SessionSyncResult, AppError> {
    let mut result = SessionSyncResult::default();
    let mut files = Vec::new();
    transcript_files(root, 0, &mut files);
    for path in files {
        let metadata = fs::metadata(&path).map_err(|error| AppError::io(&path, error))?;
        let modified = metadata_modified_nanos(&metadata);
        // Normalize retained v1 cache-inclusive input and recover requests
        // skipped by v2 when an empty message/request ID masked a valid UUID.
        let key = format!("{}:v3:{}", edition_id(edition), path.display());
        if cursors.get(&key).is_some_and(|cursor| {
            cursor.last_modified == modified && cursor.last_line_offset == metadata.len() as i64
        }) {
            continue;
        }
        match sync_file(db, edition, &path, &key, modified, providers) {
            Ok(part) => result.merge(part),
            Err(error) => result.errors.push(format!(
                "{} {}: {error}",
                edition_id(edition),
                path.display()
            )),
        }
    }
    Ok(result)
}

struct UsageRecord {
    provider: String,
    model: String,
    session: String,
    created: i64,
    usage: TokenUsage,
    custom: bool,
    input_semantics: i64,
}

fn sync_file(
    db: &Database,
    edition: QoderEdition,
    path: &Path,
    key: &str,
    modified: i64,
    providers: &serde_json::Map<String, Value>,
) -> Result<SessionSyncResult, AppError> {
    let file = fs::File::open(path).map_err(|error| AppError::io(path, error))?;
    let mut reader = BufReader::new(file);
    let mut bytes = 0i64;
    let mut buffer = Vec::new();
    let mut pending: BTreeMap<String, UsageRecord> = BTreeMap::new();
    loop {
        buffer.clear();
        let size = reader
            .read_until(b'\n', &mut buffer)
            .map_err(|error| AppError::io(path, error))?;
        if size == 0 || buffer.last() != Some(&b'\n') {
            break;
        }
        bytes += size as i64;
        let Ok(record) = serde_json::from_slice::<Value>(&buffer) else {
            continue;
        };
        if record["type"] != "assistant" || record["isApiErrorMessage"] == true {
            continue;
        }
        let message = &record["message"];
        let Some(usage) = message.get("usage").filter(|usage| usage.is_object()) else {
            continue;
        };
        let Some(identity) = [
            message["id"].as_str(),
            record["requestId"].as_str(),
            record["uuid"].as_str(),
        ]
        .into_iter()
        .flatten()
        .find(|id| !id.is_empty()) else {
            continue;
        };
        let Some(created) = record["timestamp"]
            .as_str()
            .and_then(parse_timestamp_millis)
        else {
            continue;
        };
        let tokens = |field: &str| usage[field].as_u64().unwrap_or(0).min(u32::MAX as u64) as u32;
        let usage = TokenUsage {
            input_tokens: tokens("input_tokens"),
            output_tokens: tokens("output_tokens"),
            cache_read_tokens: tokens("cache_read_input_tokens"),
            cache_creation_tokens: tokens("cache_creation_input_tokens"),
            cache_creation_1h_tokens: usage
                .pointer("/cache_creation/ephemeral_1h_input_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(u32::MAX as u64) as u32,
            model: None,
            message_id: None,
        };
        let custom = record["customProviderId"]
            .as_str()
            .filter(|id| !id.is_empty());
        if usage.input_tokens == 0
            && usage.output_tokens == 0
            && usage.cache_read_tokens == 0
            && usage.cache_creation_tokens == 0
        {
            continue;
        }
        let fallback = if edition == QoderEdition::Cn {
            "_qoder_cn_session"
        } else {
            "_qoder_session"
        };
        let raw_model = message["model"].as_str().unwrap_or("unknown");
        let model = custom
            .and_then(|id| raw_model.strip_prefix(&format!("{id}/")))
            .unwrap_or(raw_model);
        let request = format!("{}:{identity}", edition_id(edition));
        let next = UsageRecord {
            // OpenAI/Responses counters retain cached tokens in input_tokens;
            // Anthropic's counter already excludes cache reads and writes.
            input_semantics: if custom
                .and_then(|id| providers.get(id))
                .and_then(|provider| provider.get("protocol"))
                .and_then(Value::as_str)
                == Some("anthropic")
            {
                INPUT_TOKEN_SEMANTICS_FRESH
            } else {
                INPUT_TOKEN_SEMANTICS_TOTAL
            },
            provider: custom.unwrap_or(fallback).into(),
            model: model.into(),
            session: record["sessionId"]
                .as_str()
                .unwrap_or_else(|| {
                    path.file_stem()
                        .and_then(|name| name.to_str())
                        .unwrap_or("unknown")
                })
                .into(),
            created: created / 1000,
            usage,
            custom: custom.is_some(),
        };
        // Multiple content blocks and streaming snapshots share a message ID.
        // They describe one request; retain the fullest counters once.
        if let Some(previous) = pending.get_mut(&request) {
            merge_tokens(&mut previous.usage, &next.usage);
        } else {
            pending.insert(request, next);
        }
    }
    let mut result = SessionSyncResult {
        files_scanned: 1,
        ..Default::default()
    };
    let mut conn = lock_conn!(db.conn);
    let tx = conn.transaction()?;
    let source = if edition == QoderEdition::Cn {
        "qoder_cn_session"
    } else {
        "qoder_session"
    };
    for (request, mut record) in pending {
        // Persist the same fresh-input counters used for billing so dashboard
        // totals and daily rollups count cache reads and writes exactly once.
        if record.input_semantics == INPUT_TOKEN_SEMANTICS_TOTAL {
            record.usage.input_tokens = record
                .usage
                .input_tokens
                .saturating_sub(record.usage.cache_read_tokens)
                .saturating_sub(record.usage.cache_creation_tokens);
        }
        let mut multiplier = Decimal::ONE;
        let inserted = tx.execute("INSERT OR IGNORE INTO session_usage_dedup (data_source, request_id, semantic_id, has_entry_id) VALUES (?1, ?2, ?2, 1)", rusqlite::params![source, request])? > 0;
        if !inserted {
            // A receipt whose detail has been pruned must never recreate usage.
            let stored = tx.query_row("SELECT input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens, COALESCE(cost_multiplier,'1'), model, provider_id, input_token_semantics FROM proxy_request_logs WHERE request_id = ?1 AND app_type = ?2", rusqlite::params![request, "qoder"], |row| Ok((row.get::<_,u32>(0)?, row.get::<_,u32>(1)?, row.get::<_,u32>(2)?, row.get::<_,u32>(3)?,row.get::<_,String>(4)?,row.get::<_,String>(5)?,row.get::<_,String>(6)?,row.get::<_,i64>(7)?)));
            match stored {
                Ok((input, output, read, write, stored_multiplier, model, provider, semantics)) => {
                    multiplier = stored_multiplier.parse().unwrap_or(Decimal::ONE);
                    // Older details may still store total input. Compare and
                    // merge counters only after bringing both sides to fresh.
                    let input = if semantics == INPUT_TOKEN_SEMANTICS_TOTAL {
                        input.saturating_sub(read).saturating_sub(write)
                    } else {
                        input
                    };
                    if input >= record.usage.input_tokens
                        && output >= record.usage.output_tokens
                        && read >= record.usage.cache_read_tokens
                        && write >= record.usage.cache_creation_tokens
                        && model == record.model
                        && provider == record.provider
                        && semantics == INPUT_TOKEN_SEMANTICS_FRESH
                    {
                        result.skipped += 1;
                        continue;
                    }
                    record.usage.input_tokens = record.usage.input_tokens.max(input);
                    record.usage.output_tokens = record.usage.output_tokens.max(output);
                    record.usage.cache_read_tokens = record.usage.cache_read_tokens.max(read);
                    record.usage.cache_creation_tokens =
                        record.usage.cache_creation_tokens.max(write);
                }
                Err(rusqlite::Error::QueryReturnedNoRows) => {
                    result.skipped += 1;
                    continue;
                }
                Err(error) => return Err(error.into()),
            }
        }
        // Always estimate using official API unit pricing whenever the model matches `model_pricing`.
        let _ = record.custom;
        let cost = find_model_pricing(&tx, &record.model).map(|pricing| {
            CostCalculator::calculate_for_app("qoder", &record.usage, &pricing, multiplier)
        });
        let amounts = cost
            .map(|cost| {
                [
                    cost.input_cost,
                    cost.output_cost,
                    cost.cache_read_cost,
                    cost.cache_creation_cost,
                    cost.total_cost,
                ]
            })
            .unwrap_or([Decimal::ZERO; 5])
            .map(|amount| amount.to_string());
        tx.execute("INSERT INTO proxy_request_logs (request_id, provider_id, app_type, model, request_model, input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
            input_cost_usd, output_cost_usd, cache_read_cost_usd, cache_creation_cost_usd, total_cost_usd, latency_ms, status_code, session_id, provider_type, is_streaming, cost_multiplier, created_at, data_source, input_token_semantics)
            VALUES (?1,?2,?3,?4,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,0,200,?14,?15,1,'1',?16,?15,?17)
            ON CONFLICT(request_id) DO UPDATE SET model=excluded.model,request_model=excluded.request_model,provider_id=excluded.provider_id,input_token_semantics=excluded.input_token_semantics,input_tokens=excluded.input_tokens,output_tokens=excluded.output_tokens,cache_read_tokens=excluded.cache_read_tokens,cache_creation_tokens=excluded.cache_creation_tokens,
            input_cost_usd=excluded.input_cost_usd,output_cost_usd=excluded.output_cost_usd,cache_read_cost_usd=excluded.cache_read_cost_usd,cache_creation_cost_usd=excluded.cache_creation_cost_usd,total_cost_usd=excluded.total_cost_usd",
            rusqlite::params![request,record.provider,"qoder",record.model,record.usage.input_tokens,record.usage.output_tokens,record.usage.cache_read_tokens,record.usage.cache_creation_tokens,
                amounts[0],amounts[1],amounts[2],amounts[3],amounts[4],record.session,source,record.created,INPUT_TOKEN_SEMANTICS_FRESH])?;
        result.imported += 1;
    }
    update_sync_state_on_conn(&tx, key, modified, bytes)?;
    tx.commit()?;
    Ok(result)
}

fn merge_tokens(previous: &mut TokenUsage, next: &TokenUsage) {
    previous.input_tokens = previous.input_tokens.max(next.input_tokens);
    previous.output_tokens = previous.output_tokens.max(next.output_tokens);
    previous.cache_read_tokens = previous.cache_read_tokens.max(next.cache_read_tokens);
    previous.cache_creation_tokens = previous
        .cache_creation_tokens
        .max(next.cache_creation_tokens);
    previous.cache_creation_1h_tokens = previous
        .cache_creation_1h_tokens
        .max(next.cache_creation_1h_tokens);
}

