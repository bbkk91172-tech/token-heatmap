//! SQLite database layer for Token Heatmap.

pub mod schema;
pub mod usage_rollup;

use crate::error::AppError;
use crate::paths::get_usage_db_path;
use rusqlite::{Connection, OptionalExtension};
use std::path::Path;
use std::sync::Mutex;

/// Safely acquire the database mutex, converting poison errors into `AppError::Database`.
macro_rules! lock_conn {
    ($mutex:expr) => {
        $mutex
            .lock()
            .map_err(|e| crate::error::AppError::Database(format!("Mutex lock failed: {e}")))?
    };
}

pub(crate) use lock_conn;

/// Main SQLite database wrapper.
pub struct Database {
    pub conn: Mutex<Connection>,
}

impl Database {
    /// Initialize persistent database at `%LOCALAPPDATA%\token-heatmap\usage.db`
    /// (fallback `~/.token-heatmap/usage.db`).
    pub fn init() -> Result<Self, AppError> {
        let db_path = get_usage_db_path();
        Self::open_at(&db_path)
    }

    /// Open (or create) the SQLite database at a specific file path.
    pub fn open_at(db_path: &Path) -> Result<Self, AppError> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| AppError::io(parent, e))?;
        }
        let conn = Connection::open(db_path)
            .map_err(|e| AppError::Database(format!("打开数据库失败 ({}): {e}", db_path.display())))?;
        Self::configure_and_init(conn, true)
    }

    /// Create an in-memory SQLite database for tests.
    pub fn memory() -> Result<Self, AppError> {
        let conn = Connection::open_in_memory()
            .map_err(|e| AppError::Database(format!("创建内存数据库失败: {e}")))?;
        Self::configure_and_init(conn, false)
    }

    fn configure_and_init(conn: Connection, enable_wal: bool) -> Result<Self, AppError> {
        if enable_wal {
            let _ = conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000;");
        } else {
            let _ = conn.execute_batch("PRAGMA busy_timeout = 5000;");
        }
        conn.execute("PRAGMA foreign_keys = ON;", [])
            .map_err(|e| AppError::Database(e.to_string()))?;

        Self::create_tables_on_conn(&conn)?;
        Self::ensure_model_pricing_seeded_on_conn(&conn)?;

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Read a setting value from `settings` table.
    pub fn get_setting(&self, key: &str) -> Result<Option<String>, AppError> {
        let conn = lock_conn!(self.conn);
        conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|e| AppError::Database(e.to_string()))
    }

    /// Upsert a setting value into `settings` table.
    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), AppError> {
        let conn = lock_conn!(self.conn);
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            rusqlite::params![key, value],
        )
        .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }
}
