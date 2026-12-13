//! Pure read-only helper modules shared across multi-agent session usage collectors.

use crate::error::AppError;
use crate::paths::{self, QoderEdition};
use chrono::{DateTime, FixedOffset};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

// ============================================================================
// Common JSONL & timestamp helpers
// ============================================================================

pub(crate) fn parse_timestamp_to_ms(value: &Value) -> Option<i64> {
    if let Some(n) = value.as_i64() {
        return Some(if n > 1_000_000_000_000 { n } else { n * 1000 });
    }
    if let Some(n) = value.as_f64() {
        let n = n as i64;
        return Some(if n > 1_000_000_000_000 { n } else { n * 1000 });
    }
    let raw = value.as_str()?;
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt: DateTime<FixedOffset>| dt.timestamp_millis())
}

pub(crate) fn for_each_jsonl_value(
    path: &Path,
    mut f: impl FnMut(Value) -> Result<(), String>,
) -> Result<(), String> {
    let file = File::open(path).map_err(|e| format!("Failed to open session file: {e}"))?;
    let mut reader = BufReader::new(file);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| format!("Failed to read session file: {e}"))?;
        if n == 0 {
            break;
        }
        let trimmed = buf.trim_ascii();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_slice::<Value>(trimmed) else {
            continue;
        };
        f(value)?;
    }
    Ok(())
}

// ============================================================================
// Codex rollout files (.jsonl and .jsonl.zst)
// ============================================================================

pub(crate) mod codex_rollout_file {
    use super::*;

    const COMPRESSED_SUFFIX: &str = ".zst";
    const PLAIN_SUFFIX: &str = ".jsonl";
    const READER_CAPACITY: usize = 1 << 20;

    fn file_name(path: &Path) -> Option<&str> {
        path.file_name().and_then(|name| name.to_str())
    }

    pub fn is_compressed(path: &Path) -> bool {
        file_name(path).is_some_and(|name| {
            name.strip_suffix(COMPRESSED_SUFFIX)
                .is_some_and(|plain| plain.ends_with(PLAIN_SUFFIX))
        })
    }

    pub fn is_rollout_file(path: &Path) -> bool {
        path.extension().and_then(|ext| ext.to_str()) == Some("jsonl") || is_compressed(path)
    }

    pub fn logical_path(path: &Path) -> PathBuf {
        match file_name(path)
            .filter(|_| is_compressed(path))
            .and_then(|name| name.strip_suffix(COMPRESSED_SUFFIX))
        {
            Some(plain) => path.with_file_name(plain),
            None => path.to_path_buf(),
        }
    }

    pub fn reader_from_file(path: &Path, file: File) -> io::Result<Box<dyn BufRead + Send>> {
        if is_compressed(path) {
            let decoder = zstd::stream::read::Decoder::new(file)?;
            Ok(Box::new(BufReader::with_capacity(READER_CAPACITY, decoder)))
        } else {
            Ok(Box::new(BufReader::with_capacity(READER_CAPACITY, file)))
        }
    }

    #[allow(dead_code)]
    pub fn open_reader(path: &Path) -> io::Result<Box<dyn BufRead + Send>> {
        reader_from_file(path, File::open(path)?)
    }

    #[allow(dead_code)]
    pub fn read_to_string(path: &Path) -> io::Result<String> {
        if !is_compressed(path) {
            return std::fs::read_to_string(path);
        }
        let mut text = String::new();
        open_reader(path)?.read_to_string(&mut text)?;
        Ok(text)
    }

    pub fn logical_file_name(path: &str) -> &str {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        match name.strip_suffix(COMPRESSED_SUFFIX) {
            Some(plain) if plain.ends_with(PLAIN_SUFFIX) => plain,
            _ => name,
        }
    }

    pub fn dedupe_siblings(paths: Vec<PathBuf>) -> Vec<PathBuf> {
        let plain: HashSet<PathBuf> = paths
            .iter()
            .filter(|path| !is_compressed(path))
            .cloned()
            .collect();
        paths
            .into_iter()
            .filter(|path| !is_compressed(path) || !plain.contains(&logical_path(path)))
            .collect()
    }
}

// ============================================================================
// Antigravity (agy) read-only helpers
// ============================================================================

pub(crate) mod agy {
    use super::*;

    const EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
    const EFFORT_MARKER: &str = "@effort-";

    pub fn split_effort_marker(model: &str) -> Option<(&str, &'static str)> {
        let (base, level) = model
            .rsplit_once(EFFORT_MARKER)
            .or_else(|| model.rsplit_once('@'))?;
        let level = EFFORT_LEVELS.into_iter().find(|known| *known == level)?;
        (!base.is_empty()).then_some((base, level))
    }

    /// Pure standalone replacement for `cc-switch`'s `mode::stack::decode`:
    /// strips `ccs-<key>--` stack prefix if present, returning the real upstream model name.
    pub fn strip_stack_prefix(model: &str) -> &str {
        if let Some(rest) = model.strip_prefix("ccs-") {
            if let Some((key, inner)) = rest.split_once("--") {
                if !key.is_empty() && !inner.is_empty() {
                    return inner;
                }
            }
        }
        model
    }

    fn is_orca_slot(dir: &Path) -> bool {
        dir.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit()))
    }

    fn sorted_subdirs(dir: &Path) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
            .map(|entry| entry.path())
            .collect();
        dirs.sort();
        dirs
    }

    pub fn session_roots() -> Vec<PathBuf> {
        let cli = paths::get_agy_dir();
        let desktop = cli.with_file_name("antigravity");
        let ide = cli.with_file_name("antigravity-ide");
        let acp = cli.with_file_name("antigravity-acp");

        let mut roots: Vec<PathBuf> = paths::get_orca_slot_roots()
            .iter()
            .flat_map(|root| sorted_subdirs(root))
            .filter(|slot| is_orca_slot(slot))
            .map(|slot| slot.join("brain"))
            .collect();

        roots.extend([
            cli.join("brain"),
            desktop.join("brain"),
            ide.join("brain"),
            acp.join("brain"),
        ]);

        for dir in sorted_subdirs(&paths::get_agy_key_profiles_root()) {
            roots.push(dir.join("antigravity-cli").join("brain"));
        }

        for t3_home in paths::get_t3_code_homes() {
            for state_dir in ["userdata", "dev"] {
                let instances_root = t3_home
                    .join(state_dir)
                    .join("providers")
                    .join("antigravity");
                for instance_dir in sorted_subdirs(&instances_root) {
                    roots.push(instance_dir.join("antigravity-acp").join("brain"));
                }
            }
        }

        roots
    }

    fn valid_session_id(id: &str) -> bool {
        !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    }

    fn valid_transcript(root: &Path, canonical_root: Option<&Path>, id: &str) -> Option<PathBuf> {
        let path = root
            .join(id)
            .join(".system_generated/logs/transcript_full.jsonl");
        (path.is_file()
            && path
                .canonicalize()
                .ok()
                .zip(canonical_root)
                .is_some_and(|(path, root)| path.starts_with(root)))
        .then_some(path)
    }

    fn transcript_files_in_root(
        root: &Path,
        canonical_root: Option<&Path>,
    ) -> Vec<(String, PathBuf)> {
        fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|entry| {
                let id = entry
                    .file_name()
                    .into_string()
                    .ok()
                    .filter(|id| valid_session_id(id))?;
                Some((id.clone(), valid_transcript(root, canonical_root, &id)?))
            })
            .collect()
    }

    pub fn transcript_files_in_roots(roots: &[PathBuf]) -> Vec<(String, PathBuf)> {
        let mut seen = HashSet::new();
        let mut files = Vec::new();
        for root in roots {
            let canonical_root = root.canonicalize().ok();
            for (id, path) in transcript_files_in_root(root, canonical_root.as_deref()) {
                if seen.insert(id.clone()) {
                    files.push((id, path));
                }
            }
        }
        files
    }

    pub fn transcript_files() -> Vec<(String, PathBuf)> {
        transcript_files_in_roots(&session_roots())
    }

    fn db_file(conv_dir: &Path, canonical_base: Option<&Path>, id: &str) -> Option<PathBuf> {
        let path = conv_dir.join(format!("{id}.db"));
        if !path.is_file() {
            return None;
        }
        let canonical = path.canonicalize().ok()?;
        canonical_base
            .is_none_or(|base| canonical.starts_with(base))
            .then_some(canonical)
    }

    pub fn native_usage_files() -> Vec<(String, PathBuf)> {
        let mut files = Vec::new();
        for root in session_roots() {
            let Some(base) = root.parent().and_then(|base| base.canonicalize().ok()) else {
                continue;
            };
            let conversations = base.join("conversations");
            for entry in fs::read_dir(&conversations).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|ext| ext != "db") {
                    continue;
                }
                let Some(id) = path
                    .file_stem()
                    .and_then(|id| id.to_str())
                    .filter(|id| valid_session_id(id))
                else {
                    continue;
                };
                if let Some(path) = db_file(&conversations, Some(&base), id) {
                    files.push((id.to_owned(), path));
                }
            }
        }
        files
    }

    pub fn records(path: &Path) -> Result<Vec<Value>, String> {
        let mut steps = BTreeMap::new();
        for_each_jsonl_value(path, |value| {
            if let Some(index) = value["step_index"].as_u64() {
                steps.insert(index, value);
            }
            Ok(())
        })
        .map_err(|e| format!("Cannot read Antigravity transcript: {e}"))?;
        Ok(steps.into_values().collect())
    }

    pub fn timestamp(value: &Value) -> Option<i64> {
        parse_timestamp_to_ms(&value["created_at"])
    }

    pub fn model_from_settings_change(content: &str) -> Option<String> {
        let start = content.find("Model Selection")?;
        let rest = &content[start..];
        let to = rest.find(" to ")? + 4;
        let tail = &rest[to..];
        let end = tail
            .find(". ")
            .or_else(|| tail.find('\n'))
            .or_else(|| tail.find('`'))
            .unwrap_or(tail.len());
        let model = tail[..end].trim().trim_matches('.').trim();
        if model.is_empty() || model.eq_ignore_ascii_case("none") {
            None
        } else {
            Some(model.to_string())
        }
    }

    fn has_nonempty_wal(path: &Path) -> bool {
        let mut wal_os = path.as_os_str().to_os_string();
        wal_os.push("-wal");
        fs::metadata(Path::new(&wal_os)).is_ok_and(|meta| meta.len() > 0)
    }

    fn path_to_sqlite_immutable_uri(path: &Path) -> Option<String> {
        let abs = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir().ok()?.join(path)
        };
        let clean = dunce::simplified(&abs);
        let raw = clean.to_string_lossy().replace('\\', "/");
        let mut encoded = String::with_capacity(raw.len() + 24);
        encoded.push_str("file:");
        if raw.starts_with('/') {
            encoded.push_str("//");
        } else {
            encoded.push_str("///");
        }
        for b in raw.bytes() {
            match b {
                b'%' => encoded.push_str("%25"),
                b'?' => encoded.push_str("%3F"),
                b'#' => encoded.push_str("%23"),
                b' ' => encoded.push_str("%20"),
                _ => encoded.push(b as char),
            }
        }
        encoded.push_str("?immutable=1");
        Some(encoded)
    }

    pub fn open_db(path: &Path) -> Option<rusqlite::Connection> {
        let flags =
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        match rusqlite::Connection::open_with_flags(path, flags) {
            Ok(conn) => {
                let _ = conn.busy_timeout(Duration::ZERO);
                let probe = conn.prepare("SELECT 1 FROM sqlite_master LIMIT 1").err();
                match probe {
                    None => return Some(conn),
                    Some(rusqlite::Error::SqliteFailure(err, _))
                        if err.code == rusqlite::ErrorCode::CannotOpen => {}
                    Some(_) => return None,
                }
            }
            Err(rusqlite::Error::SqliteFailure(err, _))
                if err.code == rusqlite::ErrorCode::CannotOpen && path.is_file() => {}
            Err(_) => return None,
        }
        if has_nonempty_wal(path) {
            return None;
        }
        let uri = path_to_sqlite_immutable_uri(path)?;
        let conn = rusqlite::Connection::open_with_flags(
            uri,
            flags | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .ok()?;
        conn.busy_timeout(Duration::ZERO).ok()?;
        conn.prepare("SELECT 1 FROM sqlite_master LIMIT 1").ok()?;
        Some(conn)
    }
}

// ============================================================================
// Gemini CLI session parser helpers
// ============================================================================

pub(crate) mod gemini {
    use super::*;

    pub fn is_session_file(path: &Path) -> bool {
        match path.extension().and_then(|e| e.to_str()) {
            Some("jsonl") => true,
            Some("json") => !path.with_extension("jsonl").exists(),
            _ => false,
        }
    }

    #[derive(Default)]
    struct MessageLog {
        messages: Vec<Value>,
        index: HashMap<String, usize>,
    }

    impl MessageLog {
        fn upsert(&mut self, msg: Value) {
            let Some(id) = msg.get("id").and_then(Value::as_str).map(str::to_string) else {
                return;
            };
            match self.index.get(&id) {
                Some(&i) => self.messages[i] = msg,
                None => {
                    self.index.insert(id, self.messages.len());
                    self.messages.push(msg);
                }
            }
        }

        fn rewind_to(&mut self, id: &str) {
            let len = self.index.get(id).copied().unwrap_or(0);
            self.messages.truncate(len);
            self.index.retain(|_, i| *i < len);
        }

        fn reset(&mut self, list: Vec<Value>) {
            self.messages.clear();
            self.index.clear();
            for msg in list {
                self.upsert(msg);
            }
        }
    }

    pub fn parse_session_document(data: &str) -> Option<Value> {
        if let Ok(Value::Object(mut map)) = serde_json::from_str::<Value>(data) {
            map.entry("messages")
                .or_insert_with(|| Value::Array(Vec::new()));
            return Some(Value::Object(map));
        }

        let mut metadata = serde_json::Map::new();
        let mut log = MessageLog::default();
        let mut seen_record = false;

        for line in data.lines() {
            let Ok(Value::Object(mut record)) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            seen_record = true;
            if let Some(id) = record.get("$rewindTo").and_then(Value::as_str) {
                log.rewind_to(id);
            } else if record.get("id").is_some_and(Value::is_string) {
                log.upsert(Value::Object(record));
            } else if let Some(Value::Object(mut set)) = record.remove("$set") {
                if let Some(Value::Array(list)) = set.remove("messages") {
                    log.reset(list);
                }
                metadata.extend(set);
            } else if record.get("sessionId").is_some_and(Value::is_string) {
                if let Some(Value::Array(list)) = record.remove("messages") {
                    for msg in list {
                        log.upsert(msg);
                    }
                }
                metadata.extend(record);
            }
        }

        if !seen_record {
            return None;
        }
        metadata.insert("messages".to_string(), Value::Array(log.messages));
        Some(Value::Object(metadata))
    }
}

// ============================================================================
// MiniMax Code (MCode) read-only database helper
// ============================================================================

pub(crate) mod mcode {
    use super::*;
    use rusqlite::{Connection, OpenFlags};

    pub fn database_path() -> PathBuf {
        paths::get_mcode_db_path()
    }

    pub fn open_database() -> rusqlite::Result<Connection> {
        Connection::open_with_flags(
            database_path(),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
    }
}

// ============================================================================
// WorkBuddy read-only helpers
// ============================================================================

pub(crate) mod workbuddy {
    use super::*;

    pub fn session_roots() -> Vec<PathBuf> {
        let dirs: Vec<PathBuf> = paths::get_workbuddy_existing_data_dirs()
            .into_iter()
            .map(|d| d.join("projects"))
            .collect();
        if dirs.is_empty() {
            vec![paths::get_workbuddy_dir().join("projects")]
        } else {
            dirs
        }
    }

    pub fn session_files(projects: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let Ok(projects) = fs::read_dir(projects) else {
            return files;
        };
        for project in projects.flatten() {
            let Ok(entries) = fs::read_dir(project.path()) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("jsonl")
                {
                    files.push(path);
                }
            }
        }
        files
    }

    pub fn usage_files(projects: &Path) -> Vec<(PathBuf, Option<String>)> {
        let mut files: Vec<_> = session_files(projects)
            .into_iter()
            .map(|path| (path, None))
            .collect();
        let Ok(projects) = fs::read_dir(projects) else {
            return files;
        };
        for project in projects.flatten() {
            let Ok(sessions) = fs::read_dir(project.path()) else {
                continue;
            };
            for session in sessions.flatten() {
                let session_dir = session.path();
                let Some(parent_id) = session_dir
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_string)
                else {
                    continue;
                };
                let Ok(entries) = fs::read_dir(session_dir.join("subagents")) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_file()
                        && path.extension().and_then(|ext| ext.to_str()) == Some("jsonl")
                    {
                        files.push((path, Some(parent_id.clone())));
                    }
                }
            }
        }
        files
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Usage {
        pub model: Option<String>,
        pub fresh_input: u64,
        pub output: u64,
        pub cache_read: u64,
        pub cache_write: u64,
        pub reasoning: u64,
    }

    impl Usage {
        pub fn is_empty(&self) -> bool {
            self.fresh_input == 0
                && self.output == 0
                && self.cache_read == 0
                && self.cache_write == 0
        }
    }

    fn kind(record: &Value) -> &str {
        record.get("type").and_then(Value::as_str).unwrap_or("")
    }

    fn role(record: &Value) -> &str {
        record.get("role").and_then(Value::as_str).unwrap_or("")
    }

    fn count(value: Option<&Value>, key: &str) -> u64 {
        value
            .and_then(|value| value.get(key))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    }

    fn strip_custom_prefix(model: &str) -> &str {
        match model.split_once(':') {
            Some((prefix, id)) if prefix.starts_with("custom-") && !id.trim().is_empty() => {
                id.trim()
            }
            _ => model,
        }
    }

    pub fn assistant_usage(record: &Value) -> Option<Usage> {
        if role(record) == "user" {
            return None;
        }
        let data = record.get("providerData");
        let model = data
            .and_then(|data| data.get("model").or_else(|| data.get("requestModelId")))
            .and_then(Value::as_str)
            .map(|model| strip_custom_prefix(model.trim()))
            .filter(|model| !model.is_empty())
            .map(str::to_string);
        let raw = data.and_then(|data| data.get("rawUsage"));
        if raw.is_some_and(Value::is_object) {
            let details = raw.and_then(|raw| raw.get("prompt_tokens_details"));
            let cache_read = [
                count(raw, "prompt_cache_hit_tokens"),
                count(raw, "cache_read_input_tokens"),
                count(raw, "cached_tokens"),
                count(details, "cached_tokens"),
            ]
            .into_iter()
            .max()
            .unwrap_or(0);
            let cache_write = count(raw, "cache_creation_input_tokens")
                .max(count(raw, "prompt_cache_write_tokens"));
            let reasoning = count(raw, "completion_thinking_tokens").max(count(
                raw.and_then(|raw| raw.get("completion_tokens_details")),
                "reasoning_tokens",
            ));
            return Some(Usage {
                model,
                fresh_input: count(raw, "prompt_tokens")
                    .saturating_sub(cache_read)
                    .saturating_sub(cache_write),
                output: count(raw, "completion_tokens"),
                cache_read,
                cache_write,
                reasoning,
            });
        }
        if kind(record) != "message" || role(record) != "assistant" {
            return None;
        }
        let usage = data.and_then(|data| data.get("usage"))?;
        let cache_read = usage
            .get("inputTokensDetails")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|detail| count(Some(detail), "cached_tokens"))
            .sum::<u64>();
        let reasoning = usage
            .get("outputTokensDetails")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|detail| count(Some(detail), "reasoning_tokens"))
            .sum::<u64>();
        Some(Usage {
            model,
            fresh_input: count(Some(usage), "inputTokens").saturating_sub(cache_read),
            output: count(Some(usage), "outputTokens"),
            cache_read,
            cache_write: 0,
            reasoning,
        })
    }
}

// ============================================================================
// CodeBuddy CLI read-only helpers
// ============================================================================

pub(crate) mod codebuddy {
    use super::*;

    pub fn projects_dir() -> PathBuf {
        paths::get_codebuddy_dir().join("projects")
    }

    pub fn session_files(projects: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let Ok(projects) = fs::read_dir(projects) else {
            return files;
        };
        for project in projects.flatten() {
            let Ok(entries) = fs::read_dir(project.path()) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|ext| ext.to_str()) == Some("jsonl") && path.is_file()
                {
                    files.push(path);
                }
            }
        }
        files
    }
}

// ============================================================================
// Grok Build read-only helpers
// ============================================================================

pub(crate) mod grokbuild {
    use super::*;

    pub fn session_roots() -> Vec<PathBuf> {
        let config_dir = paths::get_grok_config_dir();
        vec![
            config_dir.join("sessions"),
            config_dir.join("archived_sessions"),
        ]
    }
}

// ============================================================================
// Qoder read-only settings.json provider reader
// ============================================================================

pub(crate) mod qoder {
    use super::*;

    /// Strip `//` and `/* ... */` JSONC comments outside string literals for read-only parsing.
    fn strip_jsonc_comments(input: &str) -> String {
        let mut out = String::with_capacity(input.len());
        let bytes = input.as_bytes();
        let mut i = 0;
        let mut in_string = false;
        while i < bytes.len() {
            if in_string {
                let b = bytes[i];
                out.push(b as char);
                if b == b'\\' && i + 1 < bytes.len() {
                    out.push(bytes[i + 1] as char);
                    i += 2;
                    continue;
                }
                if b == b'"' {
                    in_string = false;
                }
                i += 1;
                continue;
            }
            if bytes[i] == b'"' {
                in_string = true;
                out.push('"');
                i += 1;
            } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                if i + 1 < bytes.len() {
                    i += 2;
                }
            } else {
                // Handle multi-byte UTF-8 safely
                let ch = input[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
        }
        out
    }

    pub fn providers(edition: QoderEdition) -> Result<serde_json::Map<String, Value>, AppError> {
        let path = paths::get_qoder_data_dir(edition).join("settings.json");
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(serde_json::Map::new()),
            Err(e) => return Err(AppError::io(&path, e)),
        };
        let cleaned = strip_jsonc_comments(text.trim_start_matches('\u{feff}'));
        let Ok(value) = serde_json::from_str::<Value>(&cleaned) else {
            return Ok(serde_json::Map::new());
        };
        Ok(value
            .get("providers")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default())
    }
}

// ============================================================================
// Kimi session wire index helper
// ============================================================================

pub(crate) mod kimi_session {
    use super::*;
    use crate::collectors::estimated_latency_ms;

    #[derive(Debug, Default)]
    pub struct RequestInfo {
        pub model: Option<String>,
        pub latency_ms: i64,
        pub first_token_ms: Option<i64>,
        pub request_ms: Option<i64>,
    }

    #[derive(Default)]
    struct Step {
        uuid: String,
        turn_step: Option<String>,
        model: Option<String>,
        request_ms: Option<i64>,
        response_ms: Option<i64>,
        has_tools: bool,
    }

    #[derive(Default)]
    pub struct RequestIndex {
        agent: Option<String>,
        step: Option<Step>,
        messages: HashMap<String, RequestInfo>,
    }

    pub fn timestamp_ms(value: &Value) -> Option<i64> {
        let time = value
            .as_f64()
            .filter(|time| time.is_finite() && *time > 0.0)?;
        let millis = if time < 1e12 { time * 1000.0 } else { time };
        (millis < i64::MAX as f64).then_some(millis as i64)
    }

    fn model_name(value: &Value) -> Option<&str> {
        value
            .as_str()
            .filter(|name| !name.trim().is_empty() && !matches!(*name, "agent-loop" | "unknown"))
    }

    fn duration_ms(value: &Value) -> Option<i64> {
        let value = value.as_f64()?;
        (value.is_finite() && (0.0..=3_600_000.0).contains(&value))
            .then_some(value.round() as i64)
    }

    impl RequestIndex {
        pub fn for_agent(agent: &str) -> Self {
            Self {
                agent: Some(agent.into()),
                ..Default::default()
            }
        }

        pub fn observe(&mut self, record: &Value) {
            let own = self.agent.as_deref().unwrap_or("main");
            if record["agentId"].as_str().is_some_and(|id| id != own) {
                return;
            }
            match record["type"].as_str() {
                Some("agent.switched" | "agent.turn.started") => self.step = None,
                Some("llm.request") => {
                    if record["kind"].as_str().is_some_and(|kind| kind != "loop") {
                        return;
                    }
                    if let Some(step) = &mut self.step {
                        if let (Some(expected), Some(actual)) =
                            (step.turn_step.as_deref(), record["turnStep"].as_str())
                        {
                            if expected != actual {
                                return;
                            }
                        }
                        step.model = model_name(&record["model"]).map(str::to_owned);
                        step.request_ms = timestamp_ms(&record["time"]);
                        step.response_ms = None;
                        step.has_tools = false;
                    }
                }
                Some("context.append_loop_event") => {
                    let event = &record["event"];
                    match event["type"].as_str() {
                        Some("step.begin") => {
                            self.step = event["uuid"].as_str().map(|uuid| Step {
                                uuid: uuid.into(),
                                turn_step: event["turnId"]
                                    .as_str()
                                    .zip(event["step"].as_u64())
                                    .map(|(turn, step)| format!("{turn}.{step}")),
                                ..Default::default()
                            });
                        }
                        Some("content.part" | "tool.call") => {
                            if let Some(step) = &mut self.step {
                                if event["stepUuid"].as_str() != Some(step.uuid.as_str()) {
                                    return;
                                }
                                if event["type"] == "tool.call" {
                                    step.has_tools = true;
                                } else {
                                    step.response_ms =
                                        step.response_ms.max(timestamp_ms(&record["time"]));
                                }
                            }
                        }
                        Some("step.end") => {
                            if self
                                .step
                                .as_ref()
                                .is_some_and(|step| event["uuid"].as_str() != Some(step.uuid.as_str()))
                            {
                                return;
                            }
                            let step = self.step.take().unwrap_or_default();
                            let Some(id) = event["messageId"].as_str().filter(|id| !id.is_empty())
                            else {
                                return;
                            };
                            let first_token_ms = duration_ms(&event["llmFirstTokenLatencyMs"]);
                            let native_latency = first_token_ms
                                .zip(duration_ms(&event["llmStreamDurationMs"]))
                                .and_then(|(first, stream)| estimated_latency_ms(0, first + stream));
                            let end_ms = step.response_ms.or_else(|| {
                                (!step.has_tools)
                                    .then(|| timestamp_ms(&record["time"]))
                                    .flatten()
                            });
                            let latency_ms = native_latency
                                .or_else(|| estimated_latency_ms(step.request_ms?, end_ms?))
                                .unwrap_or(0);
                            let info = self.messages.entry(id.into()).or_default();
                            info.model = step.model.or_else(|| info.model.take());
                            info.request_ms = step.request_ms.or(info.request_ms);
                            if latency_ms > 0 {
                                info.latency_ms = latency_ms;
                                info.first_token_ms = first_token_ms
                                    .filter(|first| *first <= latency_ms)
                                    .or(info.first_token_ms.filter(|first| *first <= latency_ms));
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        pub fn get(&self, meta: &Value) -> Option<&RequestInfo> {
            self.messages.get(meta["messageId"].as_str()?)
        }

        pub fn model<'a>(&'a self, meta: &'a Value) -> Option<&'a str> {
            self.get(meta)
                .and_then(|info| info.model.as_deref())
                .or_else(|| model_name(&meta["model"]["model"]))
        }
    }
}

// ============================================================================
// Pi & Oh My Pi (OMP) session file discovery helpers
// ============================================================================

pub(crate) mod pi {
    use super::*;

    pub const MAX_TREE_ENTRIES: usize = 500_000;
    const MAX_TREE_ID_BYTES: usize = 256;
    pub const MAX_SESSION_BYTES: u64 = 128 * 1024 * 1024;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum SessionLayout {
        Flat,
        ProjectDirectories,
    }

    pub enum SessionRootResolution {
        Available { root: PathBuf, layout: SessionLayout },
        Unavailable,
    }

    pub struct Dialect {
        pub resolve_root: fn() -> SessionRootResolution,
    }

    pub const PI: Dialect = Dialect {
        resolve_root: resolve_pi_root,
    };

    pub const OMP: Dialect = Dialect {
        resolve_root: resolve_omp_root,
    };

    fn resolve_pi_root() -> SessionRootResolution {
        if paths::test_home_override().is_none() {
            if let Some(raw) =
                std::env::var_os("PI_CODING_AGENT_SESSION_DIR").filter(|r| !r.is_empty())
            {
                let root = PathBuf::from(&raw);
                if root.is_absolute() && root.is_dir() {
                    return SessionRootResolution::Available {
                        root,
                        layout: SessionLayout::Flat,
                    };
                }
                return SessionRootResolution::Unavailable;
            }
        }
        let root = paths::get_pi_agent_dir().join("sessions");
        if root.is_dir() {
            SessionRootResolution::Available {
                root,
                layout: SessionLayout::ProjectDirectories,
            }
        } else {
            SessionRootResolution::Unavailable
        }
    }

    fn resolve_omp_root() -> SessionRootResolution {
        if paths::test_home_override().is_none() {
            if let Some(raw) =
                std::env::var_os("PI_CODING_AGENT_SESSION_DIR").filter(|r| !r.is_empty())
            {
                let root = PathBuf::from(&raw);
                if root.is_absolute() && root.is_dir() {
                    return SessionRootResolution::Available {
                        root,
                        layout: SessionLayout::Flat,
                    };
                }
                return SessionRootResolution::Unavailable;
            }
        }
        let root = paths::get_omp_data_dir().join("sessions");
        if root.is_dir() {
            SessionRootResolution::Available {
                root,
                layout: SessionLayout::ProjectDirectories,
            }
        } else {
            SessionRootResolution::Unavailable
        }
    }

    pub fn is_valid_tree_id(id: &str) -> bool {
        let bytes = id.as_bytes();
        !bytes.is_empty()
            && bytes.len() <= MAX_TREE_ID_BYTES
            && bytes.first().is_some_and(u8::is_ascii_alphanumeric)
            && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
            && bytes
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    }

    fn push_jsonl(entry: &fs::DirEntry, output: &mut Vec<PathBuf>) {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            output.push(path);
        }
    }

    fn collect_child_session_files(dir: &Path, output: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                if entry.file_name() != "subagent-artifacts" {
                    collect_child_session_files(&entry.path(), output);
                }
            } else if ft.is_file() {
                push_jsonl(&entry, output);
            }
        }
    }

    pub fn session_roots_for(d: &Dialect) -> Vec<PathBuf> {
        match (d.resolve_root)() {
            SessionRootResolution::Available { root, .. } => vec![root],
            SessionRootResolution::Unavailable => Vec::new(),
        }
    }

    pub fn session_files_for(d: &Dialect) -> Result<Vec<PathBuf>, String> {
        match (d.resolve_root)() {
            SessionRootResolution::Available { root, layout } => {
                let mut files = Vec::new();
                if let Ok(entries) = fs::read_dir(&root) {
                    for entry in entries.flatten() {
                        let Ok(ft) = entry.file_type() else {
                            continue;
                        };
                        match layout {
                            SessionLayout::Flat if ft.is_file() => push_jsonl(&entry, &mut files),
                            SessionLayout::ProjectDirectories if ft.is_dir() => {
                                if let Ok(sub) = fs::read_dir(entry.path()) {
                                    for project_entry in sub.flatten() {
                                        if project_entry
                                            .file_type()
                                            .is_ok_and(|t| t.is_file())
                                        {
                                            push_jsonl(&project_entry, &mut files);
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                let mut children = Vec::new();
                for session in &files {
                    collect_child_session_files(&session.with_extension(""), &mut children);
                }
                files.extend(children);
                files.sort();
                Ok(files)
            }
            SessionRootResolution::Unavailable => Ok(Vec::new()),
        }
    }

    pub fn session_files() -> Result<Vec<PathBuf>, String> {
        session_files_for(&PI)
    }

    pub fn session_roots() -> Vec<PathBuf> {
        session_roots_for(&PI)
    }
}
