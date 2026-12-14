//! Integration and unit tests covering usage queries, multi-agent collectors,
//! and 100% idempotent CC Switch history DB importing.

use crate::collectors::{
    claude::sync_claude_projects_dir,
    codex::sync_codex_usage_from_dir,
    gemini::sync_gemini_usage_from_dir,
    kiro::sync_kiro_from_dir,
    load_sync_cursors,
    mcode::sync_from_database as sync_mcode_from_db,
    opencode::{sync_mimocode_usage_from_path, sync_opencode_usage_from_path},
};
use crate::database::{lock_conn, Database};
use crate::services::import_ccswitch::{detect_ccswitch_db_at, import_ccswitch_db};
use crate::services::settings::{get_app_settings, save_app_settings, AppSettings};
use chrono::{Local, TimeZone};
use rusqlite::{params, Connection};
use std::fs;
use std::path::{Path, PathBuf};

/// Minimal RAII temporary directory (no external `tempfile` crate needed).
struct TestTempDir {
    path: PathBuf,
}

impl TestTempDir {
    fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "token-heatmap-test-{prefix}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn test_app_settings_defaults_and_persistence() {
    let db = Database::memory().unwrap();
    let defaults = get_app_settings(&db).unwrap();
    assert_eq!(defaults.theme, "dark");
    assert_eq!(defaults.theme_style, "apple");
    assert_eq!(defaults.currency, "CNY");
    assert!((defaults.cny_rate - 7.25).abs() < 1e-6);
    assert_eq!(defaults.auto_sync_interval_sec, 30 * 60);

    // Below minimum (5 min) clamps to 300s
    let too_short = AppSettings {
        theme: "light".into(),
        theme_style: "claude".into(),
        currency: "USD".into(),
        cny_rate: 7.31,
        auto_sync_interval_sec: 10,
        close_to_tray: false,
        daily_budget_enabled: true,
        daily_budget_amount: -10.0,
        daily_budget_currency: "EUR".into(),
    };
    save_app_settings(&db, too_short).unwrap();
    let loaded = get_app_settings(&db).unwrap();
    assert_eq!(loaded.theme, "light");
    assert_eq!(loaded.theme_style, "claude");
    assert_eq!(loaded.currency, "USD");
    assert!((loaded.cny_rate - 7.31).abs() < 1e-6);
    assert_eq!(loaded.auto_sync_interval_sec, 5 * 60);
    assert!(!loaded.close_to_tray);
    assert!(loaded.daily_budget_enabled);
    assert!((loaded.daily_budget_amount - 50.0).abs() < 1e-6);
    assert_eq!(loaded.daily_budget_currency, "CNY");

    // Above maximum (2 hours) clamps to 7200s
    let too_long = AppSettings {
        auto_sync_interval_sec: 10 * 3600,
        ..loaded
    };
    save_app_settings(&db, too_long).unwrap();
    assert_eq!(get_app_settings(&db).unwrap().auto_sync_interval_sec, 2 * 3600);
}

#[test]
fn test_usage_summary_trends_first_date_and_model_stats() -> Result<(), crate::error::AppError> {
    let db = Database::memory().unwrap();
    let day1 = Local.with_ymd_and_hms(2026, 12, 10, 10, 15, 0).single().unwrap();
    let day2 = Local.with_ymd_and_hms(2026, 12, 12, 14, 30, 0).single().unwrap();

    {
        let conn = lock_conn!(db.conn);
        // Claude + Claude Desktop (folds into "claude")
        conn.execute(
            "INSERT INTO proxy_request_logs (
                request_id, provider_id, app_type, model,
                input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
                total_cost_usd, latency_ms, status_code, created_at, data_source
             ) VALUES
                ('c1', '_session', 'claude', 'claude-sonnet-4-6', 1000, 500, 3000, 200, '0.020000', 120, 200, ?1, 'session_log'),
                ('c2', '_session', 'claude-desktop', 'claude-sonnet-4-6', 500, 250, 1000, 0, '0.010000', 100, 200, ?2, 'proxy'),
                ('x1', '_codex_session', 'codex', 'gpt-5.4', 2000, 400, 1200, 0, '0.050000', 200, 200, ?2, 'codex_session')",
            params![day1.timestamp(), day2.timestamp()],
        )
        .unwrap();

        // Older rolled-up row
        conn.execute(
            "INSERT INTO usage_daily_rollups (
                date, app_type, provider_id, model, request_model, pricing_model,
                request_count, success_count, input_tokens, output_tokens,
                cache_read_tokens, cache_creation_tokens, input_token_semantics,
                total_cost_usd, avg_latency_ms
             ) VALUES ('2026-10-05', 'gemini', '_gemini_session', 'gemini-3.8-flash', '', '',
                       4, 4, 4000, 1000, 2000, 0, 2, '0.030000', 150)",
            [],
        )
        .unwrap();
    }

    // First date spans rollups + details
    let first_date = db.get_usage_first_date(None, None).unwrap();
    assert_eq!(first_date.as_deref(), Some("2026-10-05"));

    // By-app summary folds claude-desktop into claude
    let by_app = db.get_usage_summary_by_app(None, None, None).unwrap();
    let app_names: Vec<&str> = by_app.iter().map(|a| a.app_type.as_str()).collect();
    assert!(app_names.contains(&"claude"));
    assert!(!app_names.contains(&"claude-desktop"));
    assert!(app_names.contains(&"codex"));
    assert!(app_names.contains(&"gemini"));

    let claude = by_app.iter().find(|a| a.app_type == "claude").unwrap();
    assert_eq!(claude.summary.total_requests, 2);
    assert_eq!(claude.summary.total_input_tokens, 1500);
    assert_eq!(claude.summary.total_output_tokens, 750);
    assert_eq!(claude.summary.total_cache_read_tokens, 4000);
    assert_eq!(claude.summary.total_cache_creation_tokens, 200);
    assert_eq!(claude.summary.real_total_tokens, 1500 + 750 + 4000 + 200);

    // Multi-day trends (>24h -> daily RFC3339 buckets)
    let start_ts = Local.with_ymd_and_hms(2026, 12, 10, 0, 0, 0).single().unwrap().timestamp();
    let end_ts = Local.with_ymd_and_hms(2026, 12, 12, 23, 59, 59).single().unwrap().timestamp();
    let daily_trends = db
        .get_usage_trends(Some(start_ts), Some(end_ts), None, None)
        .unwrap();
    assert_eq!(daily_trends.len(), 3);
    assert!(daily_trends[0].date.starts_with("2026-12-10T00:00:00"));
    assert_eq!(daily_trends[0].request_count, 1);
    assert_eq!(daily_trends[1].request_count, 0);
    assert_eq!(daily_trends[2].request_count, 2);

    // Single-day hourly trends (<=24h -> 24 hourly RFC3339 buckets)
    let day2_start = Local.with_ymd_and_hms(2026, 12, 12, 0, 0, 0).single().unwrap().timestamp();
    let day2_end = Local.with_ymd_and_hms(2026, 12, 12, 23, 59, 59).single().unwrap().timestamp();
    let hourly = db
        .get_usage_trends(Some(day2_start), Some(day2_end), None, None)
        .unwrap();
    assert_eq!(hourly.len(), 24);
    assert!(hourly[14].date.starts_with("2026-12-12T14:00:00"));
    assert_eq!(hourly[14].request_count, 2);

    // Sub-hour custom bucket (15-min wall-clock aligned over 2h window)
    let short_start = Local.with_ymd_and_hms(2026, 12, 12, 14, 0, 0).single().unwrap().timestamp();
    let short_end = Local.with_ymd_and_hms(2026, 12, 12, 16, 0, 0).single().unwrap().timestamp();
    let quarter_hour = db
        .get_usage_trends_with_bucket(Some(short_start), Some(short_end), None, None, Some(900))
        .unwrap();
    assert_eq!(quarter_hour.len(), 8);
    assert!(quarter_hour[2].date.starts_with("2026-12-12T14:30:00"));
    assert_eq!(quarter_hour[2].request_count, 2);

    // Multi-day sub-day bucket (2h over 2 days with no rollups -> 24 buckets)
    let two_day_start = Local.with_ymd_and_hms(2026, 12, 11, 0, 0, 0).single().unwrap().timestamp();
    let two_day_end = Local.with_ymd_and_hms(2026, 12, 12, 23, 59, 59).single().unwrap().timestamp();
    let two_hour = db
        .get_usage_trends_with_bucket(Some(two_day_start), Some(two_day_end), None, None, Some(7200))
        .unwrap();
    assert_eq!(two_hour.len(), 24);
    assert!(two_hour[19].date.starts_with("2026-12-12T14:00:00"));
    assert_eq!(two_hour[19].request_count, 2);

    // Multi-day sub-day bucket with archived rollup in span -> safely falls back to daily
    let rollup_start = Local.with_ymd_and_hms(2026, 10, 4, 0, 0, 0).single().unwrap().timestamp();
    let rollup_end = Local.with_ymd_and_hms(2026, 10, 5, 23, 59, 59).single().unwrap().timestamp();
    let fallback_daily = db
        .get_usage_trends_with_bucket(Some(rollup_start), Some(rollup_end), None, None, Some(7200))
        .unwrap();
    assert_eq!(fallback_daily.len(), 2);
    assert_eq!(fallback_daily[1].request_count, 4);

    // Model stats exact camelCase JSON contract
    let models = db.get_model_stats(None, None, None, None).unwrap();
    assert_eq!(models.len(), 3);
    let json = serde_json::to_value(&models[0]).unwrap();
    for key in [
        "model",
        "requestCount",
        "totalTokens",
        "totalCost",
        "avgCostPerRequest",
        "successRate",
        "cacheReadTokens",
        "cacheableInputTokens",
    ] {
        assert!(json.get(key).is_some(), "missing key {key} in {json}");
    }
    Ok(())
}

#[test]
fn test_claude_collector_and_incremental_dedup() {
    let tmp = TestTempDir::new("claude");
    let proj = tmp.path().join("projects").join("demo-proj");
    fs::create_dir_all(&proj).unwrap();
    let jsonl_path = proj.join("sess-1.jsonl");

    let line1 = serde_json::json!({
        "type": "assistant",
        "uuid": "11111111-1111-1111-1111-111111111111",
        "sessionId": "sess-1",
        "timestamp": "2026-12-12T10:00:00Z",
        "message": {
            "id": "msg_claude_001",
            "model": "claude-sonnet-4-6",
            "stop_reason": "end_turn",
            "usage": {
                "input_tokens": 1200,
                "output_tokens": 300,
                "cache_read_input_tokens": 4000,
                "cache_creation_input_tokens": 500,
                "cache_creation": { "ephemeral_1h_input_tokens": 200 }
            }
        }
    });
    fs::write(&jsonl_path, format!("{line1}\n")).unwrap();

    let db = Database::memory().unwrap();
    let cursors1 = load_sync_cursors(&db).unwrap();
    let r1 = sync_claude_projects_dir(&db, &tmp.path().join("projects"), &cursors1).unwrap();
    assert_eq!(r1.imported, 1);
    assert_eq!(r1.errors.len(), 0);

    // Re-sync unchanged -> 0 imported
    let cursors2 = load_sync_cursors(&db).unwrap();
    let r2 = sync_claude_projects_dir(&db, &tmp.path().join("projects"), &cursors2).unwrap();
    assert_eq!(r2.imported, 0);

    // Append second message -> incremental read imports only the 2nd message!
    let line2 = serde_json::json!({
        "type": "assistant",
        "uuid": "22222222-2222-2222-2222-222222222222",
        "sessionId": "sess-1",
        "timestamp": "2026-12-12T10:01:00Z",
        "message": {
            "id": "msg_claude_002",
            "model": "claude-sonnet-4-6",
            "stop_reason": "end_turn",
            "usage": {
                "input_tokens": 800,
                "output_tokens": 200,
                "cache_read_input_tokens": 5000,
                "cache_creation_input_tokens": 0
            }
        }
    });
    fs::write(&jsonl_path, format!("{line1}\n{line2}\n")).unwrap();

    let cursors3 = load_sync_cursors(&db).unwrap();
    let r3 = sync_claude_projects_dir(&db, &tmp.path().join("projects"), &cursors3).unwrap();
    assert_eq!(r3.imported, 1);

    let summary = db.get_usage_summary(None, None, Some("claude"), None).unwrap();
    assert_eq!(summary.total_requests, 2);
    assert_eq!(summary.total_input_tokens, 2000);
    assert_eq!(summary.total_output_tokens, 500);
    assert_eq!(summary.total_cache_read_tokens, 9000);
}

#[test]
fn test_codex_collector_plain_jsonl_and_zst_and_dedup() {
    let tmp = TestTempDir::new("codex");
    let sessions_dir = tmp.path().join("sessions").join("2026").join("12").join("12");
    fs::create_dir_all(&sessions_dir).unwrap();

    let make_rollout = |id: &str, ts1: &str, ts2: &str| {
        let meta = serde_json::json!({
            "timestamp": ts1,
            "type": "session_meta",
            "payload": { "id": id, "timestamp": ts1 }
        });
        let ctx = serde_json::json!({
            "timestamp": ts1,
            "type": "turn_context",
            "payload": { "model": "gpt-5.4" }
        });
        let tok = serde_json::json!({
            "timestamp": ts2,
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "info": {
                    "total_token_usage": {
                        "input_tokens": 1000,
                        "cached_input_tokens": 400,
                        "output_tokens": 250,
                        "reasoning_output_tokens": 50,
                        "total_tokens": 1250
                    },
                    "last_token_usage": {
                        "input_tokens": 1000,
                        "cached_input_tokens": 400,
                        "output_tokens": 250,
                        "reasoning_output_tokens": 50,
                        "total_tokens": 1250
                    }
                }
            }
        });
        format!("{meta}\n{ctx}\n{tok}\n")
    };

    // 1. Plain .jsonl rollout
    let plain_path = sessions_dir.join("rollout-2026-12-12T10-00-00-11111111-1111-1111-1111-111111111111.jsonl");
    fs::write(
        &plain_path,
        make_rollout(
            "11111111-1111-1111-1111-111111111111",
            "2026-12-12T10:00:00Z",
            "2026-12-12T10:00:05Z",
        ),
    )
    .unwrap();

    // 2. Zstd-compressed .jsonl.zst rollout
    let zst_path = sessions_dir.join("rollout-2026-12-12T11-00-00-22222222-2222-2222-2222-222222222222.jsonl.zst");
    let zst_content = make_rollout(
        "22222222-2222-2222-2222-222222222222",
        "2026-12-12T11:00:00Z",
        "2026-12-12T11:00:08Z",
    );
    let encoded = zstd::stream::encode_all(zst_content.as_bytes(), 3).unwrap();
    fs::write(&zst_path, encoded).unwrap();

    let db = Database::memory().unwrap();
    let cursors1 = load_sync_cursors(&db).unwrap();
    let r1 = sync_codex_usage_from_dir(&db, tmp.path(), &cursors1).unwrap();
    assert_eq!(r1.imported, 2, "errors: {:?}", r1.errors);

    // Re-sync -> zero duplicates!
    let cursors2 = load_sync_cursors(&db).unwrap();
    let r2 = sync_codex_usage_from_dir(&db, tmp.path(), &cursors2).unwrap();
    assert_eq!(r2.imported, 0);

    let summary = db.get_usage_summary(None, None, Some("codex"), None).unwrap();
    assert_eq!(summary.total_requests, 2);
    // Fresh input = (1000 - 400) * 2 = 1200
    assert_eq!(summary.total_input_tokens, 1200);
    assert_eq!(summary.total_cache_read_tokens, 800);
    assert_eq!(summary.total_output_tokens, 500);
}

#[test]
fn test_opencode_and_mimocode_collectors_and_dedup() {
    let tmp = TestTempDir::new("opencode");
    for (name, is_mimo) in [("opencode.db", false), ("mimocode.db", true)] {
        let db_path = tmp.path().join(name);
        {
            let src = Connection::open(&db_path).unwrap();
            src.execute_batch(
                "CREATE TABLE session (id TEXT PRIMARY KEY, time_updated INTEGER NOT NULL);
                 CREATE TABLE message (
                    id TEXT PRIMARY KEY,
                    session_id TEXT NOT NULL,
                    time_created INTEGER NOT NULL,
                    time_updated INTEGER NOT NULL,
                    data TEXT NOT NULL
                 );",
            )
            .unwrap();
            let msg_data = serde_json::json!({
                "role": "assistant",
                "modelID": if is_mimo { "mimo-v2.6-pro" } else { "claude-sonnet-4-6" },
                "cost": 0.0,
                "time": { "created": 1765536000000i64, "completed": 1765536002500i64 },
                "tokens": {
                    "input": 1500,
                    "output": 400,
                    "reasoning": 100,
                    "cache": { "read": 2000, "write": 100 }
                }
            })
            .to_string();
            src.execute("INSERT INTO session VALUES ('ses_1', 1765536002500)", [])
                .unwrap();
            src.execute(
                "INSERT INTO message VALUES ('msg_1', 'ses_1', 1765536000000, 1765536002500, ?1)",
                [msg_data],
            )
            .unwrap();
        }

        let db = Database::memory().unwrap();
        let r1 = if is_mimo {
            sync_mimocode_usage_from_path(&db, &db_path).unwrap()
        } else {
            sync_opencode_usage_from_path(&db, &db_path).unwrap()
        };
        assert_eq!(r1.imported, 1, "errors: {:?}", r1.errors);

        let r2 = if is_mimo {
            sync_mimocode_usage_from_path(&db, &db_path).unwrap()
        } else {
            sync_opencode_usage_from_path(&db, &db_path).unwrap()
        };
        assert_eq!(r2.imported, 0);

        let app = if is_mimo { "mimocode" } else { "opencode" };
        let summary = db.get_usage_summary(None, None, Some(app), None).unwrap();
        assert_eq!(summary.total_requests, 1);
        assert_eq!(summary.total_input_tokens, 1500);
        assert_eq!(summary.total_output_tokens, 500); // 400 + 100 reasoning
        assert_eq!(summary.total_cache_read_tokens, 2000);
    }
}

#[test]
fn test_gemini_mcode_and_kiro_collectors() {
    let tmp = TestTempDir::new("multi");

    // 1. Gemini CLI JSON fixture
    let chats = tmp.path().join("gemini").join("tmp").join("proj").join("chats");
    fs::create_dir_all(&chats).unwrap();
    let gemini_session = serde_json::json!({
        "sessionId": "gem-sess-1",
        "messages": [
            {
                "id": "gem-msg-1",
                "type": "gemini",
                "model": "gemini-3.8-flash",
                "timestamp": "2026-12-12T12:00:00Z",
                "tokens": { "input": 1000, "output": 300, "cached": 600, "thoughts": 100 }
            }
        ]
    });
    fs::write(
        chats.join("session-001.json"),
        serde_json::to_string(&gemini_session).unwrap(),
    )
    .unwrap();

    // 2. MiniMax Code (MCode) SQLite fixture
    let mcode_db_path = tmp.path().join("mcode.sqlite");
    {
        let src = Connection::open(&mcode_db_path).unwrap();
        src.execute_batch(
            "CREATE TABLE local_runtime_token_usage (
                id INTEGER PRIMARY KEY,
                session_id TEXT NOT NULL,
                model TEXT,
                ts INTEGER NOT NULL,
                input_tokens INTEGER NOT NULL,
                output_tokens INTEGER NOT NULL,
                reasoning_tokens INTEGER NOT NULL,
                cache_read_tokens INTEGER NOT NULL,
                cache_write_tokens INTEGER NOT NULL,
                cost_usd REAL
             );
             INSERT INTO local_runtime_token_usage VALUES
                (1, 'mvs_1', 'minimax-m3', 1765536000000, 900, 200, 50, 300, 0, NULL);",
        )
        .unwrap();
    }

    // 3. Kiro sessions fixture (one metadata-only without usage, one with usage)
    let kiro_dir = tmp.path().join("kiro-sessions");
    fs::create_dir_all(&kiro_dir).unwrap();
    fs::write(
        kiro_dir.join("no-usage.json"),
        r#"{"id":"sess_empty","title":"No tokens"}"#,
    )
    .unwrap();
    fs::write(
        kiro_dir.join("with-usage.json"),
        serde_json::json!({
            "id": "sess_kiro_1",
            "model": "claude-sonnet-4-6",
            "createdAt": "2026-12-12T12:30:00Z",
            "messages": [
                {
                    "id": "k1",
                    "usage": { "inputTokens": 700, "outputTokens": 150, "cacheReadTokens": 200 }
                }
            ]
        })
        .to_string(),
    )
    .unwrap();

    let db = Database::memory().unwrap();

    // Gemini sync + idempotent re-sync
    let c1 = load_sync_cursors(&db).unwrap();
    let g1 = sync_gemini_usage_from_dir(&db, &tmp.path().join("gemini"), &c1).unwrap();
    assert_eq!(g1.imported, 1);
    let c2 = load_sync_cursors(&db).unwrap();
    let g2 = sync_gemini_usage_from_dir(&db, &tmp.path().join("gemini"), &c2).unwrap();
    assert_eq!(g2.imported, 0);

    // MCode sync + idempotent re-sync
    let msrc = Connection::open(&mcode_db_path).unwrap();
    let m1 = sync_mcode_from_db(&db, &msrc, "mcode:test").unwrap();
    assert_eq!(m1.imported, 1);
    let m2 = sync_mcode_from_db(&db, &msrc, "mcode:test").unwrap();
    assert_eq!(m2.imported, 0);

    // Kiro sync + idempotent re-sync
    let c3 = load_sync_cursors(&db).unwrap();
    let k1 = sync_kiro_from_dir(&db, &kiro_dir, &c3).unwrap();
    assert_eq!(k1.imported, 1);
    assert!(k1.errors.is_empty());
    let c4 = load_sync_cursors(&db).unwrap();
    let k2 = sync_kiro_from_dir(&db, &kiro_dir, &c4).unwrap();
    assert_eq!(k2.imported, 0);

    // Verify all 3 apps present in summary_by_app
    let by_app = db.get_usage_summary_by_app(None, None, None).unwrap();
    let apps: Vec<&str> = by_app.iter().map(|x| x.app_type.as_str()).collect();
    assert!(apps.contains(&"gemini"));
    assert!(apps.contains(&"mcode"));
    assert!(apps.contains(&"kiro"));
}

#[test]
fn test_import_ccswitch_db_is_100_percent_idempotent_and_delta_safe() -> Result<(), crate::error::AppError> {
    let tmp = TestTempDir::new("ccswitch");
    let src_path = tmp.path().join("cc-switch.db");

    // Build a realistic source cc-switch.db
    {
        let src = Database::open_at(&src_path).unwrap();
        let conn = lock_conn!(src.conn);
        // Custom model pricing entry not in built-in seed
        conn.execute(
            "INSERT INTO model_pricing VALUES
                ('custom-test-model-99', 'Custom Model 99', '1.50', '6.00', '0.15', '0')",
            [],
        )
        .unwrap();

        let ts = Local.with_ymd_and_hms(2026, 12, 11, 15, 0, 0).single().unwrap().timestamp();
        // Proxy log + a semantic-duplicate session log within 3 seconds
        conn.execute(
            "INSERT INTO proxy_request_logs (
                request_id, provider_id, app_type, model, request_model,
                input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
                total_cost_usd, latency_ms, status_code, created_at, data_source
             ) VALUES
                ('proxy-req-1', 'p1', 'claude', 'claude-sonnet-4-6', 'claude-sonnet-4-6', 1000, 500, 2000, 0, '0.015', 300, 200, ?1, 'proxy'),
                ('sess-dup-1', '_session', 'claude', 'claude-sonnet-4-6', 'claude-sonnet-4-6', 1000, 500, 2000, 0, '0.015', 0, 200, ?2, 'session_log'),
                ('codex-req-1', '_codex_session', 'codex', 'gpt-5.4', 'gpt-5.4', 2000, 300, 500, 0, '0.020', 250, 200, ?3, 'codex_session')",
            params![ts, ts + 3, ts + 100],
        )
        .unwrap();

        // Historical daily rollup
        conn.execute(
            "INSERT INTO usage_daily_rollups (
                date, app_type, provider_id, model, request_model, pricing_model,
                request_count, success_count, input_tokens, output_tokens,
                cache_read_tokens, cache_creation_tokens, input_token_semantics,
                total_cost_usd, avg_latency_ms
             ) VALUES ('2026-09-15', 'claude', 'p1', 'claude-opus-4-6', '', '',
                       10, 10, 50000, 10000, 100000, 5000, 2, '1.250000', 400)",
            [],
        )
        .unwrap();
    }

    // 1. Detect source DB read-only (usage logs & rollups only; never pricing)
    let info = detect_ccswitch_db_at(&src_path);
    assert!(info.found);
    assert_eq!(info.proxy_log_count, 3);
    assert_eq!(info.rollup_count, 1);

    // 2. Pre-seed target DB with a local rollup on the same date/key to verify delta-safe preservation!
    let target = Database::memory().unwrap();
    {
        let conn = lock_conn!(target.conn);
        conn.execute(
            "INSERT INTO usage_daily_rollups (
                date, app_type, provider_id, model, request_model, pricing_model,
                request_count, success_count, input_tokens, output_tokens,
                cache_read_tokens, cache_creation_tokens, input_token_semantics,
                total_cost_usd, avg_latency_ms
             ) VALUES ('2026-09-15', 'claude', 'p1', 'claude-opus-4-6', '', '',
                       2, 2, 1000, 200, 0, 0, 2, '0.100000', 200)",
            [],
        )
        .unwrap();
    }

    // 3. First import — must NOT import `custom-test-model-99` pricing from cc-switch.db!
    let r1 = import_ccswitch_db(&target, Some(src_path.display().to_string())).unwrap();
    assert_eq!(r1.imported_logs, 2, "proxy-req-1 + codex-req-1 imported; sess-dup-1 skipped");
    assert_eq!(r1.skipped_duplicate_logs, 1);
    assert_eq!(r1.imported_rollups, 1);
    {
        let conn = lock_conn!(target.conn);
        assert!(
            crate::services::usage_stats::find_model_pricing(&conn, "custom-test-model-99")
                .is_none(),
            "cc-switch.db model_pricing must never be imported"
        );
    }

    let sum1 = target.get_usage_summary(None, None, None, None).unwrap();
    // 2 pre-existing local rollup + 10 imported rollup + 2 imported logs = 14 requests
    assert_eq!(sum1.total_requests, 14);
    assert_eq!(sum1.total_input_tokens, 1000 + 50000 + 1000 + 1500); // codex fresh = 2000-500

    // 4. Second import of the EXACT SAME cc-switch.db -> 100% IDEMPOTENT (zero doubling!)
    let r2 = import_ccswitch_db(&target, Some(src_path.display().to_string())).unwrap();
    assert_eq!(r2.imported_logs, 0);
    assert_eq!(r2.skipped_duplicate_logs, 3);
    assert_eq!(r2.imported_rollups, 0);

    let sum2 = target.get_usage_summary(None, None, None, None).unwrap();
    assert_eq!(sum2.total_requests, sum1.total_requests);
    assert_eq!(sum2.total_input_tokens, sum1.total_input_tokens);
    assert_eq!(sum2.total_output_tokens, sum1.total_output_tokens);
    assert_eq!(sum2.total_cost, sum1.total_cost);

    // 5. Source DB grows on 2026-09-15 (from 10 requests -> 15 requests, input 50000 -> 75000)
    {
        let src_conn = Connection::open(&src_path).unwrap();
        src_conn
            .execute(
                "UPDATE usage_daily_rollups
                 SET request_count = 15, success_count = 15, input_tokens = 75000,
                     total_cost_usd = '1.850000'
                 WHERE date = '2026-09-15'",
                [],
            )
            .unwrap();
    }

    // Third import applies ONLY the +5 delta (NOT +15!)
    let r3 = import_ccswitch_db(&target, Some(src_path.display().to_string())).unwrap();
    assert_eq!(r3.imported_rollups, 1);

    let sum3 = target.get_usage_summary(None, None, None, None).unwrap();
    assert_eq!(sum3.total_requests, 19); // 2 local + 15 source + 2 logs
    assert_eq!(sum3.total_input_tokens, 1000 + 75000 + 1000 + 1500);
    Ok(())
}

/// Optional read-only smoke test against the local machine's real agent directories into an
/// in-memory DB (never modifies any user file!). Run manually with `--ignored --nocapture`.
#[test]
#[ignore]
fn smoke_test_readonly_real_local_scan() {
    let db = Database::memory().unwrap();
    let start = std::time::Instant::now();
    let res = crate::collectors::sync_all_unlocked(&db);
    let elapsed = start.elapsed();

    let summary = db.get_usage_summary(None, None, None, None).unwrap();
    let by_app = db.get_usage_summary_by_app(None, None, None).unwrap();
    let ccswitch = crate::services::import_ccswitch::detect_ccswitch_db();

    println!(
        "[SMOKE] elapsed={:.2}s imported={} skipped={} scanned={} errors={:?}",
        elapsed.as_secs_f64(),
        res.imported,
        res.skipped,
        res.files_scanned,
        res.errors
    );
    println!(
        "[SMOKE] summary: reqs={} real_tokens={} cost=${}",
        summary.total_requests, summary.real_total_tokens, summary.total_cost
    );
    for app in &by_app {
        println!(
            "  - {}: reqs={} real_tokens={} cost=${}",
            app.app_type,
            app.summary.total_requests,
            app.summary.real_total_tokens,
            app.summary.total_cost
        );
    }
    println!(
        "[SMOKE] ccswitch detect: found={} logs={} rollups={}",
        ccswitch.found, ccswitch.proxy_log_count, ccswitch.rollup_count
    );

    // 2. Verify warm incremental 2nd scan speed & zero duplicate imports
    let warm_start = std::time::Instant::now();
    let res2 = crate::collectors::sync_all_unlocked(&db);
    let warm_elapsed = warm_start.elapsed();
    println!(
        "[SMOKE] warm 2nd scan: elapsed={:.2}s imported={} skipped={} scanned={}",
        warm_elapsed.as_secs_f64(),
        res2.imported,
        res2.skipped,
        res2.files_scanned
    );

    // 3. Verify real cc-switch.db read-only import & 2nd-run idempotency
    if ccswitch.found {
        let imp1 = crate::services::import_ccswitch::import_ccswitch_db(&db, None).unwrap();
        let after1 = db.get_usage_summary(None, None, None, None).unwrap();
        let imp2 = crate::services::import_ccswitch::import_ccswitch_db(&db, None).unwrap();
        let after2 = db.get_usage_summary(None, None, None, None).unwrap();
        let first_date = db.get_usage_first_date(None, None).unwrap();
        let models = db.get_model_stats(None, None, None, None).unwrap();
        println!(
            "[SMOKE] ccswitch import1: logs={} skipped_dup={} rollups={}",
            imp1.imported_logs, imp1.skipped_duplicate_logs, imp1.imported_rollups
        );
        println!(
            "[SMOKE] combined after import1: reqs={} real_tokens={} cost=${} hit={:.1}% first_date={:?} models={}",
            after1.total_requests,
            after1.real_total_tokens,
            after1.total_cost,
            after1.cache_hit_rate * 100.0,
            first_date,
            models.len()
        );
        println!(
            "[SMOKE] ccswitch import2 (idempotency): logs={} skipped_dup={} rollups={}",
            imp2.imported_logs, imp2.skipped_duplicate_logs, imp2.imported_rollups
        );
        assert_eq!(after1.total_requests, after2.total_requests);
        assert_eq!(after1.real_total_tokens, after2.real_total_tokens);
        assert_eq!(after1.total_cost, after2.total_cost);
    }
}

#[test]
fn test_openclaw_and_hermes_collectors_and_official_pricing() {
    use crate::collectors::{
        hermes::sync_hermes_db_file, openclaw::sync_openclaw_from_dir,
    };

    let db = Database::memory().unwrap();

    // 1. OpenClaw JSONL session collector
    let oc_tmp = TestTempDir::new("openclaw");
    let oc_sessions = oc_tmp.path().join("agents").join("main").join("sessions");
    fs::create_dir_all(&oc_sessions).unwrap();
    let oc_file = oc_sessions.join("ses_oc_01.jsonl");
    let oc_lines = [
        serde_json::json!({
            "type": "session",
            "id": "ses_oc_01",
            "timestamp": "2026-12-12T10:00:00Z"
        })
        .to_string(),
        serde_json::json!({
            "type": "message",
            "id": "msg_oc_01",
            "timestamp": "2026-12-12T10:01:00Z",
            "message": { "role": "assistant", "model": "anthropic/claude-sonnet-4-6" },
            "usage": { "input": 1000, "output": 500, "cacheRead": 2000, "cacheWrite": 300 }
        })
        .to_string(),
    ]
    .join("\n");
    fs::write(&oc_file, format!("{oc_lines}\n")).unwrap();

    let cursors1 = load_sync_cursors(&db).unwrap();
    let oc_res1 = sync_openclaw_from_dir(&db, oc_tmp.path(), &cursors1).unwrap();
    assert_eq!(oc_res1.imported, 1);
    assert!(oc_res1.errors.is_empty());

    // Re-sync unchanged -> idempotent (0 imported)
    let cursors2 = load_sync_cursors(&db).unwrap();
    let oc_res2 = sync_openclaw_from_dir(&db, oc_tmp.path(), &cursors2).unwrap();
    assert_eq!(oc_res2.imported, 0);

    let oc_summary = db.get_usage_summary(None, None, Some("openclaw"), None).unwrap();
    assert_eq!(oc_summary.total_requests, 1);
    assert_eq!(oc_summary.total_input_tokens, 1000);
    assert_eq!(oc_summary.total_output_tokens, 500);
    assert_eq!(oc_summary.total_cache_read_tokens, 2000);
    assert_eq!(oc_summary.total_cache_creation_tokens, 300);
    let oc_cost: f64 = oc_summary.total_cost.parse().unwrap();
    assert!(oc_cost > 0.0, "expected official API cost > 0, got {oc_cost}");

    // 2. Hermes SQLite `state.db` read-only collector
    let hm_tmp = TestTempDir::new("hermes");
    let hm_db_path = hm_tmp.path().join("state.db");
    {
        let hm_conn = Connection::open(&hm_db_path).unwrap();
        hm_conn
            .execute_batch(
                "CREATE TABLE sessions (
                    id TEXT PRIMARY KEY,
                    source TEXT NOT NULL,
                    model TEXT,
                    started_at TEXT NOT NULL,
                    ended_at TEXT,
                    input_tokens INTEGER DEFAULT 0,
                    output_tokens INTEGER DEFAULT 0,
                    cache_read_tokens INTEGER DEFAULT 0
                );
                INSERT INTO sessions (id, source, model, started_at, ended_at, input_tokens, output_tokens, cache_read_tokens)
                VALUES ('hm_sess_1', 'cli', 'openai/gpt-5.4', '2026-12-12 08:00:00', '2026-12-12 08:15:00', 4000, 1200, 8000);",
            )
            .unwrap();
    }

    let cursors3 = load_sync_cursors(&db).unwrap();
    let hm_res1 = sync_hermes_db_file(&db, &hm_db_path, &cursors3).unwrap();
    assert_eq!(hm_res1.imported, 1);
    assert!(hm_res1.errors.is_empty());

    let hm_summary = db.get_usage_summary(None, None, Some("hermes"), None).unwrap();
    assert_eq!(hm_summary.total_requests, 1);
    assert_eq!(hm_summary.total_input_tokens, 4000);
    assert_eq!(hm_summary.total_output_tokens, 1200);
    assert_eq!(hm_summary.total_cache_read_tokens, 8000);
    let hm_cost: f64 = hm_summary.total_cost.parse().unwrap();
    assert!(hm_cost > 0.0, "expected official API cost > 0, got {hm_cost}");
}

#[test]
fn test_litellm_official_pricing_parsing_upsert_and_recalculation() -> Result<(), crate::error::AppError> {
    use crate::services::litellm_pricing::{
        apply_litellm_pricing_entries, parse_litellm_official_pricing,
    };

    let sample_json = serde_json::json!({
        "sample_spec": { "input_cost_per_token": 0, "output_cost_per_token": 0 },
        // Official Tier-1 Anthropic
        "claude-sonnet-4-6": {
            "litellm_provider": "anthropic",
            "mode": "chat",
            "input_cost_per_token": 0.000003,
            "output_cost_per_token": 0.000015,
            "cache_read_input_token_cost": 0.0000003,
            "cache_creation_input_token_cost": 0.00000375
        },
        // Third-party proxy markup for same model — MUST be ignored!
        "aihubmix/claude-sonnet-4-6": {
            "litellm_provider": "aihubmix",
            "mode": "chat",
            "input_cost_per_token": 0.000009,
            "output_cost_per_token": 0.000045
        },
        // Official OpenAI (responses mode + updated price to test effort-variant sync)
        "gpt-5.6": {
            "litellm_provider": "openai",
            "mode": "responses",
            "input_cost_per_token": 0.000004,
            "output_cost_per_token": 0.000024,
            "cache_read_input_token_cost": 0.0000004,
            "cache_creation_input_token_cost": 0.000005
        },
        // Fine-tuned model — MUST be ignored!
        "ft:gpt-4o": {
            "litellm_provider": "openai",
            "mode": "chat",
            "input_cost_per_token": 0.00001,
            "output_cost_per_token": 0.00002
        },
        // Embedding mode — MUST be ignored!
        "text-embedding-3-large": {
            "litellm_provider": "openai",
            "mode": "embedding",
            "input_cost_per_token": 0.00000013,
            "output_cost_per_token": 0.0
        },
        // Official DashScope Qwen with tiered_pricing only
        "dashscope/qwen3-coder-plus": {
            "litellm_provider": "dashscope",
            "mode": "chat",
            "tiered_pricing": [
                {
                    "range": [32000, 128000],
                    "input_cost_per_token": 0.000002,
                    "output_cost_per_token": 0.00001
                },
                {
                    "range": [0, 32000],
                    "input_cost_per_token": 0.000001,
                    "output_cost_per_token": 0.000005,
                    "cache_read_input_token_cost": 0.0000001
                }
            ]
        },
        // DashScope resold DeepSeek — MUST be ignored!
        "dashscope/deepseek-v4-flash": {
            "litellm_provider": "dashscope",
            "mode": "chat",
            "input_cost_per_token": 0.000009,
            "output_cost_per_token": 0.00002
        },
        // Z.AI Tier 1 vs BigModel Tier 2 -> Z.AI must win for glm-5.3
        "zai/glm-5.3": {
            "litellm_provider": "zai",
            "mode": "chat",
            "input_cost_per_token": 0.0000014,
            "output_cost_per_token": 0.0000044,
            "cache_read_input_token_cost": 0.00000026
        },
        "bigmodel/glm-5.3": {
            "litellm_provider": "bigmodel",
            "mode": "chat",
            "input_cost_per_token": 0.0000011,
            "output_cost_per_token": 0.000004
        },
        // Vertex Tier 2 fallback when Gemini direct does not list the model
        "vertex_ai/gemini-3-pro-preview": {
            "litellm_provider": "vertex_ai",
            "mode": "chat",
            "input_cost_per_token": 0.000002,
            "output_cost_per_token": 0.000012,
            "cache_read_input_token_cost": 0.0000002
        },
        // Brand-new model not in built-in offline seed
        "xiaomi_mimo/mimo-v3-ultra": {
            "litellm_provider": "xiaomi_mimo",
            "mode": "chat",
            "input_cost_per_token": 0.0000005,
            "output_cost_per_token": 0.000002,
            "cache_read_input_token_cost": 0.00000005
        }
    })
    .to_string();

    let entries = parse_litellm_official_pricing(&sample_json).unwrap();
    let by_id: std::collections::HashMap<&str, _> = entries
        .iter()
        .map(|e| (e.model_id.as_str(), e))
        .collect();

    assert_eq!(by_id["claude-sonnet-4-6"].input_cost_per_million, "3");
    assert_eq!(by_id["claude-sonnet-4-6"].output_cost_per_million, "15");
    assert_eq!(by_id["claude-sonnet-4-6"].cache_read_cost_per_million, "0.3");
    assert_eq!(by_id["claude-sonnet-4-6"].cache_creation_cost_per_million, "3.75");

    // Tiered pricing picks lowest range [0, 32000]
    assert_eq!(by_id["qwen3-coder-plus"].input_cost_per_million, "1");
    assert_eq!(by_id["qwen3-coder-plus"].output_cost_per_million, "5");
    assert_eq!(by_id["qwen3-coder-plus"].cache_read_cost_per_million, "0.1");

    // Tier 1 zai beats Tier 2 bigmodel
    assert_eq!(by_id["glm-5.3"].input_cost_per_million, "1.4");
    assert_eq!(by_id["glm-5.3"].provider, "zai");

    // Tier 2 vertex_ai fallback works for missing gemini preview
    assert_eq!(by_id["gemini-3-pro-preview"].input_cost_per_million, "2");

    // Filtered out: dashscope resold deepseek, fine-tune, embedding
    assert!(!by_id.contains_key("deepseek-v4-flash"));
    assert!(!by_id.contains_key("ft:gpt-4o"));
    assert!(!by_id.contains_key("text-embedding-3-large"));

    // Apply to DB and verify effort-variant sync + cost recalculation
    let db = Database::memory().unwrap();
    {
        let conn = lock_conn!(db.conn);
        // Log with previously unknown model (`mimo-v3-ultra`, $0) + log with custom multiplier cost
        // + unknown model that must retain its fallback cost without zeroing
        conn.execute(
            "INSERT INTO proxy_request_logs (
                request_id, provider_id, app_type, model,
                input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
                total_cost_usd, latency_ms, status_code, cost_multiplier, created_at, data_source
             ) VALUES
                ('litellm-1', '_session', 'mimocode', 'mimo-v3-ultra', 1000000, 500000, 200000, 0, '0', 100, 200, '1', 1765536000, 'mimocode_session'),
                ('litellm-2', '_codex_session', 'codex', 'gpt-5.6-high', 1000000, 500000, 0, 0, '99.0', 100, 200, '1', 1765536000, 'codex_session'),
                ('litellm-unknown', '_session', 'opencode', 'private-unlisted-model-xyz', 1000, 500, 0, 0, '0.420000', 100, 200, '1', 1765536000, 'opencode_session')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO usage_daily_rollups (
                date, app_type, provider_id, model, request_model, pricing_model,
                request_count, success_count, input_tokens, output_tokens,
                cache_read_tokens, cache_creation_tokens, input_token_semantics,
                total_cost_usd, avg_latency_ms
             ) VALUES ('2026-10-01', 'mimocode', '_mimocode_session', 'mimo-v3-ultra', '', '',
                       2, 2, 1000000, 1000000, 0, 0, 2, '0', 120)",
            [],
        )
        .unwrap();
    }

    let (synced, total) = apply_litellm_pricing_entries(&db, &entries).unwrap();
    assert_eq!(synced, entries.len() as u64);
    assert!(total >= synced);

    // Effort variant row `gpt-5.6-high` must reflect updated LiteLLM `gpt-5.6` price ($4 / $24)
    {
        let conn = lock_conn!(db.conn);
        let p = crate::services::usage_stats::find_model_pricing(&conn, "gpt-5.6-high").unwrap();
        assert_eq!(p.input_cost_per_million.to_string(), "4");
        assert_eq!(p.output_cost_per_million.to_string(), "24");
    }

    let (recalc_logs, recalc_rollups) = db.recalculate_costs_from_official_pricing().unwrap();
    assert_eq!(recalc_logs, 2);
    assert_eq!(recalc_rollups, 1);

    let conn = lock_conn!(db.conn);
    // mimo-v3-ultra: 1M * $0.5 + 0.5M * $2 + 0.2M * $0.05 = $1.51
    let c1: String = conn
        .query_row(
            "SELECT total_cost_usd FROM proxy_request_logs WHERE request_id = 'litellm-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(c1, "1.510000");

    // gpt-5.6-high: 1M * $4 + 0.5M * $24 = $16.00 (overwrote non-official $99)
    let c2: String = conn
        .query_row(
            "SELECT total_cost_usd FROM proxy_request_logs WHERE request_id = 'litellm-2'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(c2, "16.000000");

    // Unknown model preserves its existing fallback cost without being zeroed
    let c_unknown: String = conn
        .query_row(
            "SELECT total_cost_usd FROM proxy_request_logs WHERE request_id = 'litellm-unknown'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(c_unknown, "0.420000");

    // Rollup recalculated: 1M * $0.5 + 1M * $2 = $2.50
    let c_rollup: String = conn
        .query_row(
            "SELECT total_cost_usd FROM usage_daily_rollups WHERE date = '2026-10-01'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(c_rollup, "2.500000");
    Ok(())
}

/// Optional live integration test against the real online LiteLLM pricing database.
#[test]
#[ignore]
fn live_test_sync_litellm_pricing_real_endpoint() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let db = std::sync::Arc::new(Database::memory().unwrap());
    let status = rt
        .block_on(crate::services::litellm_pricing::sync_litellm_pricing(
            db.clone(),
        ))
        .expect("live LiteLLM pricing sync should succeed");
    println!(
        "[LIVE-LITELLM] source={} synced={} total={} recalc_logs={} recalc_rollups={}",
        status.source,
        status.synced_model_count,
        status.total_pricing_count,
        status.recalculated_logs,
        status.recalculated_rollups
    );
    assert!(
        status.synced_model_count >= 350,
        "expected >= 350 official models from LiteLLM, got {}",
        status.synced_model_count
    );
    let conn = db.conn.lock().unwrap();
    for (model, min_in, min_out) in [
        ("claude-sonnet-4-6", 1.0, 5.0),
        ("gpt-5.4", 1.0, 5.0),
        ("gemini-2.5-pro", 0.5, 2.0),
        ("deepseek-chat", 0.05, 0.1),
        ("qwen3-coder-plus", 0.2, 1.0),
        ("glm-5.3", 0.5, 1.0),
        ("kimi-k2.5", 0.2, 1.0),
        ("minimax-m2.5", 0.1, 0.5),
        ("mimo-v2.6-pro", 0.1, 0.2),
    ] {
        let p = crate::services::usage_stats::find_model_pricing(&conn, model)
            .unwrap_or_else(|| panic!("expected official LiteLLM pricing for {model}"));
        let inp: f64 = p.input_cost_per_million.to_string().parse().unwrap();
        let out: f64 = p.output_cost_per_million.to_string().parse().unwrap();
        println!(
            "  - {:24} in=${}/M out=${}/M cr=${}/M cc=${}/M",
            model,
            p.input_cost_per_million,
            p.output_cost_per_million,
            p.cache_read_cost_per_million,
            p.cache_creation_cost_per_million
        );
        assert!(inp >= min_in && out >= min_out, "unexpected rate for {model}: {inp}/{out}");
    }
}

#[test]
fn test_opencode_and_mcode_prefer_official_api_pricing_over_agent_cost() {
    let tmp = TestTempDir::new("official_pricing_priority");

    // 1. OpenCode DB reports arbitrary cost 99.99, but official claude-sonnet-4-6 pricing ($3/$15) must win
    let oc_path = tmp.path().join("opencode.db");
    {
        let src = Connection::open(&oc_path).unwrap();
        src.execute_batch(
            "CREATE TABLE session (id TEXT PRIMARY KEY, time_updated INTEGER NOT NULL);
             CREATE TABLE message (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                time_created INTEGER NOT NULL,
                time_updated INTEGER NOT NULL,
                data TEXT NOT NULL
             );",
        )
        .unwrap();
        let msg_data = serde_json::json!({
            "role": "assistant",
            "modelID": "claude-sonnet-4-6",
            "cost": 99.99,
            "time": { "created": 1765536000000i64, "completed": 1765536002000i64 },
            "tokens": { "input": 1000000, "output": 0, "reasoning": 0, "cache": { "read": 0, "write": 0 } }
        })
        .to_string();
        src.execute("INSERT INTO session VALUES ('ses_p1', 1765536002000)", [])
            .unwrap();
        src.execute(
            "INSERT INTO message VALUES ('msg_p1', 'ses_p1', 1765536000000, 1765536002000, ?1)",
            [msg_data],
        )
        .unwrap();
    }

    // 2. MCode DB reports cost_usd = 0.0 (subscription quota), but official minimax-m2.5 pricing ($0.30/$1.20) must win
    let mc_path = tmp.path().join("mcode.sqlite");
    {
        let src = Connection::open(&mc_path).unwrap();
        src.execute_batch(
            "CREATE TABLE local_runtime_token_usage (
                id INTEGER PRIMARY KEY,
                session_id TEXT NOT NULL,
                model TEXT,
                ts INTEGER NOT NULL,
                input_tokens INTEGER NOT NULL,
                output_tokens INTEGER NOT NULL,
                reasoning_tokens INTEGER NOT NULL,
                cache_read_tokens INTEGER NOT NULL,
                cache_write_tokens INTEGER NOT NULL,
                cost_usd REAL
             );
             INSERT INTO local_runtime_token_usage VALUES
                (1, 'mvs_p1', 'minimax-m2.5', 1765536000000, 1000000, 0, 0, 0, 0, 0.0);",
        )
        .unwrap();
    }

    let db = Database::memory().unwrap();
    assert_eq!(sync_opencode_usage_from_path(&db, &oc_path).unwrap().imported, 1);
    let msrc = Connection::open(&mc_path).unwrap();
    assert_eq!(sync_mcode_from_db(&db, &msrc, "mcode:priority").unwrap().imported, 1);

    let oc_sum = db.get_usage_summary(None, None, Some("opencode"), None).unwrap();
    let oc_cost: f64 = oc_sum.total_cost.parse().unwrap();
    assert!(
        (oc_cost - 3.0).abs() < 1e-4,
        "expected official claude-sonnet-4-6 input cost $3.00, got {oc_cost}"
    );

    let mc_sum = db.get_usage_summary(None, None, Some("mcode"), None).unwrap();
    let mc_cost: f64 = mc_sum.total_cost.parse().unwrap();
    assert!(
        (mc_cost - 0.30).abs() < 1e-4,
        "expected official minimax-m2.5 input cost $0.30, got {mc_cost}"
    );
}
