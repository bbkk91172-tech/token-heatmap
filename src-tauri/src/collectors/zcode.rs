//! ZCode 会话日志使用追踪
//!
//! 从 `~/.zcode/cli/db/db.sqlite` (SQLite) 的 `model_usage` 表中提取精确的
//! token 使用数据，映射到统一的 `proxy_request_logs` 表。
//!
//! ## 数据流
//! ```text
//! ~/.zcode/cli/db/db.sqlite
//!   → model_usage 表（每行一次推理请求，含 tokens / duration / status）
//!   → 过滤 status != 'running' 的已完成记录
//!   → proxy_request_logs 表
//! ```
//!
//! ## WAL 模式说明
//! ZCode 的数据库运行在 WAL 模式：新提交先落在 `-wal` 文件里，主库文件
//! 只有在 checkpoint 时才更新。因此必须同时考虑 `-wal` 的 mtime，否则
//! 会在 checkpoint 之前漏掉刚写入的记录。

use crate::database::{lock_conn, Database};
use crate::error::AppError;
use crate::pricing::calculator::ModelPricing;
use crate::pricing::parser::TokenUsage;
use crate::collectors::{
    cost_columns, metadata_modified_nanos, update_sync_state_on_conn, SessionSyncResult,
    SyncCursors,
};
use crate::services::sql_helpers::INPUT_TOKEN_SEMANTICS_FRESH;
use crate::services::usage_stats::{find_model_pricing, proxy_request_id_exists};
use crate::paths::get_zcode_usage_db_path;
use rust_decimal::Decimal;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

const ZCODE_DATA_SOURCE: &str = "zcode_session";
const ZCODE_DEDUP_EXISTS_SQL: &str =
    "SELECT EXISTS(SELECT 1 FROM session_usage_dedup WHERE data_source = ?1 AND request_id = ?2)";
const ZCODE_DEDUP_INSERT_SQL: &str = "INSERT OR IGNORE INTO session_usage_dedup
     (data_source, request_id, semantic_id, has_entry_id)
     VALUES (?1, ?2, ?2, 1)";

/// 从 ZCode model_usage 表中提取的单条使用记录
struct ZCodeUsageRow {
    id: String,
    provider_id: Option<String>,
    model_id: Option<String>,
    input_tokens: i64,
    output_tokens: i64,
    reasoning_tokens: i64,
    cache_read_tokens: i64,
    cache_creation_tokens: i64,
    duration_ms: Option<i64>,
    time_to_first_token_ms: Option<i64>,
    status: String,
    started_at: Option<i64>,
    session_id: Option<String>,
    error_type: Option<String>,
    error_code: Option<String>,
    error_message: Option<String>,
}

/// 同步 ZCode 使用数据（复用 `sync_all_unlocked` 预取的游标快照）
pub(crate) fn sync_zcode_usage_with_cursors(
    db: &Database,
    cursors: &SyncCursors,
) -> Result<SessionSyncResult, AppError> {
    let db_path = get_zcode_usage_db_path();
    sync_zcode_usage_from_path_with_cursors(db, &db_path, cursors)
}

#[cfg(test)]
fn sync_zcode_usage_from_path(
    db: &Database,
    db_path: &Path,
) -> Result<SessionSyncResult, AppError> {
    let cursors = crate::collectors::load_sync_cursors(db)?;
    sync_zcode_usage_from_path_with_cursors(db, db_path, &cursors)
}

fn sync_zcode_usage_from_path_with_cursors(
    db: &Database,
    db_path: &Path,
    cursors: &SyncCursors,
) -> Result<SessionSyncResult, AppError> {
    if !db_path.exists() {
        return Ok(SessionSyncResult {
            imported: 0,
            skipped: 0,
            files_scanned: 0,
            suspected_duplicates: 0,
            deferred_files: 0,
            errors: vec![],
        });
    }

    let db_path_str = db_path.to_string_lossy().to_string();

    // 检查文件修改时间（含 -wal 侧车文件，原因见模块文档）
    let metadata = fs::metadata(db_path)
        .map_err(|e| AppError::Config(format!("无法读取 ZCode db.sqlite 元数据: {e}")))?;
    let mut file_modified = metadata_modified_nanos(&metadata);

    let wal_path = db_path.with_extension("sqlite-wal");
    if let Ok(wal_meta) = fs::metadata(&wal_path) {
        file_modified = file_modified.max(metadata_modified_nanos(&wal_meta));
    }

    let last_modified = cursors.get(&db_path_str).map_or(0, |c| c.last_modified);

    // 文件未变化则跳过
    if file_modified <= last_modified {
        return Ok(SessionSyncResult {
            imported: 0,
            skipped: 0,
            files_scanned: 1,
            suspected_duplicates: 0,
            deferred_files: 0,
            errors: vec![],
        });
    }

    // 打开 ZCode 的 SQLite 数据库（只读，并设置 busy_timeout 以配合活跃 WAL 写入）
    let zcode_conn =
        rusqlite::Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| AppError::Database(format!("无法打开 ZCode db.sqlite: {e}")))?;
    zcode_conn
        .busy_timeout(Duration::from_millis(5_000))
        .map_err(|e| AppError::Database(format!("设置 ZCode SQLite busy_timeout 失败: {e}")))?;

    let mut result = SessionSyncResult {
        imported: 0,
        skipped: 0,
        files_scanned: 1,
        suspected_duplicates: 0,
        deferred_files: 0,
        errors: vec![],
    };

    if !model_usage_table_exists(&zcode_conn)? {
        log::debug!("[ZCODE-SYNC] model_usage 表不存在，当前 ZCode 版本没有可导入的用量");
        return Ok(result);
    }

    // 表存在后的任何查询/解码错误都必须上抛；SQLITE_BUSY、损坏库或 schema
    // 漂移不能伪装成“旧版 ZCode 没有用量”。
    let has_running = has_running_model_usage(&zcode_conn)?;
    if has_running {
        result.deferred_files = 1;
    }
    let rows = query_model_usage(&zcode_conn)?;
    drop(zcode_conn);

    if rows.is_empty() && has_running {
        return Ok(result);
    }

    // 单次持锁 + 单层外围事务批量入库，内部每行用 SAVEPOINT 保证细粒度原子性：
    // 一行失败只回滚该行，不连累同批其余记录；未推进游标前不丢后续重试机会。
    let conn = lock_conn!(db.conn);
    let mut tx = conn
        .unchecked_transaction()
        .map_err(|error| AppError::Database(format!("启动 ZCode 批量用量导入事务失败: {error}")))?;

    let mut pricing_cache: HashMap<String, Option<ModelPricing>> = HashMap::new();

    let mut has_error = false;
    for row in &rows {
        if is_skippable_empty_row(row) {
            result.skipped += 1;
            continue;
        }
        let request_id = format!("{ZCODE_DATA_SOURCE}:{}", row.id);
        if is_zcode_request_seen(&tx, &request_id)? {
            result.skipped += 1;
            continue;
        }

        let sp = tx.savepoint().map_err(|error| {
            AppError::Database(format!("创建 ZCode 用量保存点失败 {}: {error}", row.id))
        })?;
        match insert_zcode_usage_on_conn(&sp, row, &request_id, &mut pricing_cache) {
            Ok(inserted) => {
                sp.commit().map_err(|error| {
                    AppError::Database(format!("提交 ZCode 用量保存点失败 {}: {error}", row.id))
                })?;
                if inserted {
                    result.imported += 1;
                } else {
                    result.skipped += 1;
                }
            }
            Err(e) => {
                drop(sp);
                let msg = format!("ZCode 用量插入失败 {}: {e}", row.id);
                log::warn!("[ZCODE-SYNC] {msg}");
                result.errors.push(msg);
                result.skipped += 1;
                has_error = true;
            }
        }
    }

    // 仅在本轮无错误且没有处于 running 状态的请求时推进游标；
    // 否则保留下次扫描入口，避免进行中的请求在完成后因 mtime 边界被跳过。
    if !has_error && !has_running {
        update_sync_state_on_conn(&tx, &db_path_str, file_modified, 0)?;
    }

    tx.commit()
        .map_err(|error| AppError::Database(format!("提交 ZCode 批量用量导入事务失败: {error}")))?;

    if result.imported > 0 {
        log::info!(
            "[ZCODE-SYNC] 同步完成: 导入 {} 条, 跳过 {} 条",
            result.imported,
            result.skipped
        );
    }

    Ok(result)
}

fn is_zcode_request_seen(conn: &rusqlite::Connection, request_id: &str) -> Result<bool, AppError> {
    conn.prepare_cached(ZCODE_DEDUP_EXISTS_SQL)
        .and_then(|mut stmt| {
            stmt.query_row(rusqlite::params![ZCODE_DATA_SOURCE, request_id], |r| {
                r.get(0)
            })
        })
        .map_err(|e| AppError::Database(format!("查询 ZCode 去重台账失败: {e}")))
}

fn record_zcode_dedup(
    conn: &rusqlite::Connection,
    request_id: &str,
    context: &str,
) -> Result<(), AppError> {
    conn.prepare_cached(ZCODE_DEDUP_INSERT_SQL)
        .and_then(|mut stmt| stmt.execute(rusqlite::params![ZCODE_DATA_SOURCE, request_id]))
        .map_err(|e| AppError::Database(format!("{context}: {e}")))?;
    Ok(())
}

fn model_usage_table_exists(conn: &rusqlite::Connection) -> Result<bool, AppError> {
    conn.query_row(
        "SELECT EXISTS(
             SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'model_usage'
         )",
        [],
        |row| row.get(0),
    )
    .map_err(|error| AppError::Database(format!("检查 model_usage 表失败: {error}")))
}

fn has_running_model_usage(conn: &rusqlite::Connection) -> Result<bool, AppError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM model_usage WHERE status = 'running')",
        [],
        |row| row.get(0),
    )
    .map_err(|error| AppError::Database(format!("检查 ZCode 进行中请求失败: {error}")))
}

fn model_usage_columns(conn: &rusqlite::Connection) -> Result<HashSet<String>, AppError> {
    let mut stmt = conn
        .prepare("PRAGMA table_info(model_usage)")
        .map_err(|e| AppError::Database(format!("读取 model_usage 列信息失败: {e}")))?;
    let cols = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| AppError::Database(format!("遍历 model_usage 列信息失败: {e}")))?;
    let mut names = HashSet::new();
    for col in cols {
        names.insert(
            col.map_err(|e| AppError::Database(format!("解码 model_usage 列名失败: {e}")))?,
        );
    }
    Ok(names)
}

/// 查询所有已完成的 model_usage 记录（status != 'running'）
fn query_model_usage(conn: &rusqlite::Connection) -> Result<Vec<ZCodeUsageRow>, AppError> {
    let cols = model_usage_columns(conn)?;
    let error_type_expr = if cols.contains("error_type") {
        "error_type"
    } else {
        "NULL"
    };
    let error_code_expr = if cols.contains("error_code") {
        "error_code"
    } else {
        "NULL"
    };
    let error_message_expr = if cols.contains("error_message") {
        "error_message"
    } else {
        "NULL"
    };
    let sql = format!(
        "SELECT id, provider_id, model_id,
                COALESCE(input_tokens, 0), COALESCE(output_tokens, 0),
                COALESCE(reasoning_tokens, 0),
                COALESCE(cache_read_input_tokens, 0),
                COALESCE(cache_creation_input_tokens, 0),
                duration_ms, time_to_first_token_ms,
                COALESCE(status, 'completed'), started_at, session_id,
                {error_type_expr}, {error_code_expr}, {error_message_expr}
         FROM model_usage
         WHERE status IS NULL OR status != 'running'"
    );
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| AppError::Database(format!("准备 model_usage 查询失败: {e}")))?;

    let rows = stmt
        .query_map([], |row| {
            Ok(ZCodeUsageRow {
                id: row.get(0)?,
                provider_id: row.get(1)?,
                model_id: row.get(2)?,
                input_tokens: row.get(3)?,
                output_tokens: row.get(4)?,
                reasoning_tokens: row.get(5)?,
                cache_read_tokens: row.get(6)?,
                cache_creation_tokens: row.get(7)?,
                duration_ms: row.get(8)?,
                time_to_first_token_ms: row.get(9)?,
                status: row.get(10)?,
                started_at: row.get(11)?,
                session_id: row.get(12)?,
                error_type: row.get(13)?,
                error_code: row.get(14)?,
                error_message: row.get(15)?,
            })
        })
        .map_err(|e| AppError::Database(format!("查询 model_usage 失败: {e}")))?;

    let mut result = Vec::new();
    for row in rows {
        result.push(row.map_err(|e| AppError::Database(format!("读取 model_usage 行失败: {e}")))?);
    }

    Ok(result)
}

/// 将 status 文本映射为 HTTP 风格的 status_code
fn status_to_code(status: &str) -> i64 {
    match status {
        "completed" => 200,
        "error" => 500,
        "cancelled" => 499,
        // running 已在查询中过滤，兜底按成功处理
        _ => 200,
    }
}

fn clamp_u32(val: i64) -> u32 {
    val.clamp(0, u32::MAX as i64) as u32
}

fn format_error_message(row: &ZCodeUsageRow) -> Option<String> {
    // ZCode 会在最终成功（重试恢复）的记录上保留瞬时限流等 error_type/error_message，
    // 已完成的请求不应被标记为错误消息。
    if row.status == "completed" {
        return None;
    }
    if let Some(msg) = row
        .error_message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(msg.to_string());
    }
    let err_type = row
        .error_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let err_code = row
        .error_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (err_type, err_code) {
        (Some(t), Some(c)) => Some(format!("{t} ({c})")),
        (Some(t), None) => Some(t.to_string()),
        (None, Some(c)) => Some(c.to_string()),
        (None, None) => None,
    }
}

fn is_skippable_empty_row(row: &ZCodeUsageRow) -> bool {
    // 跳过非错误类的全零 token 空记录；失败请求（status = 'error'）即使 token 为 0 也应保留错误信息
    row.status != "error"
        && row.input_tokens == 0
        && row.output_tokens == 0
        && row.reasoning_tokens == 0
        && row.cache_read_tokens == 0
        && row.cache_creation_tokens == 0
}

/// 插入单条 ZCode 用量记录到 proxy_request_logs（单行测试入口）
#[cfg(test)]
fn insert_zcode_usage(db: &Database, row: &ZCodeUsageRow) -> Result<bool, AppError> {
    if is_skippable_empty_row(row) {
        return Ok(false);
    }

    let conn = lock_conn!(db.conn);
    let tx = conn
        .unchecked_transaction()
        .map_err(|error| AppError::Database(format!("启动 ZCode 用量导入事务失败: {error}")))?;
    let request_id = format!("{ZCODE_DATA_SOURCE}:{}", row.id);
    if is_zcode_request_seen(&tx, &request_id)? {
        return Ok(false);
    }
    let mut pricing_cache = HashMap::new();
    let inserted = insert_zcode_usage_on_conn(&tx, row, &request_id, &mut pricing_cache)?;
    tx.commit()
        .map_err(|error| AppError::Database(format!("提交 ZCode 用量导入事务失败: {error}")))?;
    Ok(inserted)
}

fn insert_zcode_usage_on_conn(
    conn: &rusqlite::Connection,
    row: &ZCodeUsageRow,
    request_id: &str,
    pricing_cache: &mut HashMap<String, Option<ModelPricing>>,
) -> Result<bool, AppError> {
    let model_id = row
        .model_id
        .clone()
        .unwrap_or_else(|| "unknown".to_string());

    // created_at：ZCode 的 started_at 是毫秒级时间戳，转成秒
    let created_at = row
        .started_at
        .filter(|t| *t > 0)
        .map(|t| t / 1000)
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        });

    // ZCode 的 input_tokens 是总输入：普通输入 + 缓存写入 + 缓存命中都算在内，
    // cache_read / cache_creation 只是它的拆分（ZCode docs/design/v2/model/token-usage.md）。
    // cc-switch 账本是 Anthropic 语义（input = 未命中缓存的新增输入，缓存读写单列），
    // 所以两部分都要从 input 里扣掉，否则总量和费用会把缓存读写再算一遍。
    let fresh_input_tokens =
        (row.input_tokens - row.cache_read_tokens - row.cache_creation_tokens).max(0);

    // 去重必须同时查 session_usage_dedup 台账：proxy_request_logs 里 30 天前
    // 的明细会被 rollup_and_prune 删掉，只查它的话旧行会被重新导入并再次
    // 滚入日汇总，历史总量无限膨胀。台账在清理时保留，参见 Pi 导入器。
    // 只用 request_id 精确判重：model_usage.id 唯一，不走指纹去重——
    // created_at 是秒级精度，同一秒内完成、token 完全相同的两次调用
    // （典型：并行 subagent）会被误判为重复，导致真实记录被永久跳过。
    // 调用方已用 `is_zcode_request_seen` 过滤已记账行；此处补齐存量明细缺失的台账记录。
    if proxy_request_id_exists(conn, request_id)? {
        record_zcode_dedup(conn, request_id, "补写 ZCode 用量去重账本失败")?;
        return Ok(false);
    }

    // ZCode 不提供费用，使用 cc-switch 自带的模型定价计算
    let usage = TokenUsage {
        input_tokens: clamp_u32(fresh_input_tokens),
        // reasoning_tokens 是 output 的子集（ZCode 归一化里
        // outputTokenDetails.reasoningTokens），已含在 output_tokens 内：
        // 真实库中 provider_total = input + output 恒成立，叠加会把 output
        // 和按输出计价的费用虚高约四成
        output_tokens: clamp_u32(row.output_tokens),
        cache_read_tokens: clamp_u32(row.cache_read_tokens),
        cache_creation_tokens: clamp_u32(row.cache_creation_tokens),
        cache_creation_1h_tokens: 0,
        model: Some(model_id.clone()),
        message_id: None,
    };

    if !pricing_cache.contains_key(&model_id) {
        pricing_cache.insert(model_id.clone(), find_model_pricing(conn, &model_id));
    }
    let pricing = pricing_cache.get(&model_id).and_then(|p| p.as_ref());
    let [input_cost, output_cost, cache_read_cost, cache_creation_cost, total_cost] =
        cost_columns("zcode", &usage, pricing, Decimal::ONE);

    let provider_id = row
        .provider_id
        .clone()
        .unwrap_or_else(|| "_zcode_session".to_string());

    let status_code = status_to_code(&row.status);
    let error_message = format_error_message(row);

    let inserted_rows = conn
        .prepare_cached(
            "INSERT OR IGNORE INTO proxy_request_logs (
                request_id, provider_id, app_type, model, request_model,
                input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
                input_token_semantics,
                input_cost_usd, output_cost_usd, cache_read_cost_usd, cache_creation_cost_usd, total_cost_usd,
                latency_ms, first_token_ms, duration_ms, status_code, error_message, session_id,
                provider_type, is_streaming, cost_multiplier, created_at, data_source
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26)",
        )
        .and_then(|mut stmt| {
            stmt.execute(rusqlite::params![
                request_id,
                provider_id,
                "zcode",              // app_type
                model_id,
                model_id,             // request_model = model
                fresh_input_tokens,
                row.output_tokens,
                row.cache_read_tokens,
                row.cache_creation_tokens,
                INPUT_TOKEN_SEMANTICS_FRESH,
                input_cost,
                output_cost,
                cache_read_cost,
                cache_creation_cost,
                total_cost,
                row.duration_ms.unwrap_or(0),
                row.time_to_first_token_ms,
                row.duration_ms,
                status_code,
                error_message,
                row.session_id,
                Some(ZCODE_DATA_SOURCE),// provider_type
                1i64,                   // is_streaming
                "1.0",                  // cost_multiplier
                created_at,
                ZCODE_DATA_SOURCE,      // data_source
            ])
        })
        .map_err(|e| AppError::Database(format!("插入 ZCode 会话日志失败: {e}")))?;

    // 同步记账到去重台账：proxy_request_logs 里 30 天前的明细会被清理，
    // 台账不清理，保证旧行不会被再次导入并重复滚入日汇总。
    record_zcode_dedup(conn, request_id, "写入 ZCode 用量去重账本失败")?;

    Ok(inserted_rows > 0)
}

