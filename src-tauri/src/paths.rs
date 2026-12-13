//! Pure read-only path helpers for Token Heatmap and all supported local AI agents.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Qoder CLI edition (Global vs CN).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QoderEdition {
    Global,
    Cn,
}

impl QoderEdition {
    pub const ALL: [Self; 2] = [Self::Global, Self::Cn];
}

/// Optional test home override (isolated tests only).
pub(crate) fn test_home_override() -> Option<PathBuf> {
    let raw = std::env::var_os("TOKEN_HEATMAP_TEST_HOME")
        .or_else(|| std::env::var_os("CC_SWITCH_TEST_HOME"))?;
    let lossy = raw.to_string_lossy();
    let trimmed = lossy.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

/// Current user home directory.
pub fn get_home_dir() -> PathBuf {
    if let Some(home) = test_home_override() {
        return home;
    }
    dirs::home_dir().unwrap_or_else(|| {
        log::warn!("无法获取用户主目录，回退到当前目录");
        PathBuf::from(".")
    })
}

/// Token Heatmap app data directory (`%LOCALAPPDATA%\token-heatmap`, fallback `~/.token-heatmap`).
pub fn get_app_data_dir() -> PathBuf {
    if let Some(home) = test_home_override() {
        return home.join(".token-heatmap");
    }
    if let Some(local) = dirs::data_local_dir() {
        return local.join("token-heatmap");
    }
    get_home_dir().join(".token-heatmap")
}

/// Token Heatmap SQLite database path (`%LOCALAPPDATA%\token-heatmap\usage.db`).
pub fn get_usage_db_path() -> PathBuf {
    get_app_data_dir().join("usage.db")
}

/// Claude Code / Claude Desktop config directory (`~/.claude`).
pub fn get_claude_config_dir() -> PathBuf {
    get_home_dir().join(".claude")
}

/// Codex CLI / Desktop config directory (`~/.codex`).
pub fn get_codex_config_dir() -> PathBuf {
    get_home_dir().join(".codex")
}

/// OpenCode SQLite database path (`~/.local/share/opencode/opencode.db`).
pub fn get_opencode_db_path() -> PathBuf {
    if let Ok(custom_path) = std::env::var("OPENCODE_DB") {
        if !custom_path.is_empty() {
            let path = PathBuf::from(&custom_path);
            if path.is_absolute() {
                return path;
            }
            return get_opencode_data_dir().join(path);
        }
    }
    get_opencode_data_dir().join("opencode.db")
}

fn get_opencode_data_dir() -> PathBuf {
    if test_home_override().is_none() {
        if let Ok(xdg_data) = std::env::var("XDG_DATA_HOME") {
            if !xdg_data.is_empty() {
                return PathBuf::from(xdg_data).join("opencode");
            }
        }
    }
    get_home_dir()
        .join(".local")
        .join("share")
        .join("opencode")
}

/// MiMo Code SQLite database path (`~/.local/share/mimocode/mimocode.db`).
pub fn get_mimocode_db_path() -> PathBuf {
    if let Ok(custom_path) = std::env::var("MIMOCODE_DB") {
        if !custom_path.is_empty() {
            let path = PathBuf::from(&custom_path);
            if path.is_absolute() {
                return path;
            }
            return get_mimocode_data_dir().join(path);
        }
    }
    get_mimocode_data_dir().join("mimocode.db")
}

fn get_mimocode_data_dir() -> PathBuf {
    if test_home_override().is_none() {
        if let Ok(xdg_data) = std::env::var("XDG_DATA_HOME") {
            if !xdg_data.is_empty() {
                return PathBuf::from(xdg_data).join("mimocode");
            }
        }
    }
    get_home_dir()
        .join(".local")
        .join("share")
        .join("mimocode")
}

/// Gemini CLI config directory (`~/.gemini`).
pub fn get_gemini_dir() -> PathBuf {
    get_home_dir().join(".gemini")
}

/// Antigravity CLI config directory (`~/.gemini/antigravity-cli`).
pub fn get_agy_dir() -> PathBuf {
    get_gemini_dir().join("antigravity-cli")
}

/// Antigravity desktop directory (`~/.gemini/antigravity`).
pub fn get_agy_desktop_dir() -> PathBuf {
    get_gemini_dir().join("antigravity")
}

/// CC Switch private Antigravity key profiles root (`~/.cc-switch/agy`).
pub fn get_agy_key_profiles_root() -> PathBuf {
    get_home_dir().join(".cc-switch").join("agy")
}

/// MiniMax Code (MCode) SQLite database path (`~/.minimax/v2/sqlite/runtime-state.sqlite`).
pub fn get_mcode_db_path() -> PathBuf {
    get_mcode_data_dir().join("v2/sqlite/runtime-state.sqlite")
}

pub fn get_mcode_data_dir() -> PathBuf {
    if test_home_override().is_none() {
        for key in ["MINIMAX_DATA_DIR", "MAVIS_DATA_DIR"] {
            if let Ok(val) = std::env::var(key) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return PathBuf::from(trimmed);
                }
            }
        }
    }
    get_home_dir().join(".minimax")
}

/// Qoder CLI data directory (`~/.qoder` for Global, `~/.qoder-cn` for CN).
pub fn get_qoder_data_dir(edition: QoderEdition) -> PathBuf {
    let (variable, directory) = match edition {
        QoderEdition::Cn => ("QODERCN_CONFIG_DIR", ".qoder-cn"),
        QoderEdition::Global => ("QODER_CONFIG_DIR", ".qoder"),
    };
    if test_home_override().is_none() {
        if let Some(val) = std::env::var_os(variable).filter(|v| !v.is_empty()) {
            return PathBuf::from(val);
        }
    }
    get_home_dir().join(directory)
}

/// ZCode CLI usage SQLite database path (`~/.zcode/cli/db/db.sqlite`).
pub fn get_zcode_usage_db_path() -> PathBuf {
    get_home_dir()
        .join(".zcode")
        .join("cli")
        .join("db")
        .join("db.sqlite")
}

/// Kimi Code CLI data directory (`~/.kimi-code`, or `$KIMI_CODE_HOME`).
pub fn get_kimi_data_dir() -> PathBuf {
    if test_home_override().is_none() {
        if let Some(val) = std::env::var_os("KIMI_CODE_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(val);
        }
    }
    get_home_dir().join(".kimi-code")
}

/// All candidate Kimi session roots (covers both `~/.kimi-code/sessions` and `~/.kimi/sessions`).
pub fn get_kimi_session_roots() -> Vec<PathBuf> {
    let mut roots = vec![get_kimi_data_dir().join("sessions")];
    let alt = get_home_dir().join(".kimi").join("sessions");
    if !roots.contains(&alt) && alt.is_dir() {
        roots.push(alt);
    }
    roots
}

/// DeepSeek Harness (DSH) data directory (`~/.dsh`, or `$DSH_HOME`).
pub fn get_dsh_data_dir() -> PathBuf {
    if test_home_override().is_none() {
        if let Some(val) = std::env::var_os("DSH_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(val);
        }
    }
    get_home_dir().join(".dsh")
}

/// GitHub Copilot CLI session state directory (`~/.copilot/session-state`).
pub fn get_copilot_session_state_dir() -> PathBuf {
    let copilot_dir = if test_home_override().is_none() {
        std::env::var_os("COPILOT_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| get_home_dir().join(".copilot"))
    } else {
        get_home_dir().join(".copilot")
    };
    copilot_dir.join("session-state")
}

/// WorkBuddy data directory (`~/.workbuddy` or `$WORKBUDDY_CONFIG_DIR`).
pub fn get_workbuddy_dir() -> PathBuf {
    if test_home_override().is_none() {
        if let Ok(val) = std::env::var("WORKBUDDY_CONFIG_DIR") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    get_home_dir().join(".workbuddy")
}

/// All existing WorkBuddy data directories (CN `~/.workbuddy` and Global `~/.workbuddy-ai`).
pub fn get_workbuddy_existing_data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let candidates = [
        get_workbuddy_dir(),
        get_home_dir().join(".workbuddy"),
        get_home_dir().join(".workbuddy-ai"),
    ];
    for dir in candidates {
        if dir.is_dir() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// CodeBuddy CLI data directory (`~/.codebuddy` or `$CODEBUDDY_CONFIG_DIR`).
pub fn get_codebuddy_dir() -> PathBuf {
    if test_home_override().is_none() {
        if let Ok(val) = std::env::var("CODEBUDDY_CONFIG_DIR") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    get_home_dir().join(".codebuddy")
}

/// Grok Build config directory (`~/.grok`).
pub fn get_grok_config_dir() -> PathBuf {
    get_home_dir().join(".grok")
}

/// Pi agent directory (`$PI_CODING_AGENT_DIR` or `~/.pi/agent`).
pub fn get_pi_agent_dir() -> PathBuf {
    if test_home_override().is_none() {
        if let Some(val) = std::env::var_os("PI_CODING_AGENT_DIR").filter(|v| !v.is_empty()) {
            return PathBuf::from(val);
        }
    }
    get_home_dir().join(".pi").join("agent")
}

/// Oh My Pi (OMP) data directory (`~/.omp/agent` or profile directory).
pub fn get_omp_data_dir() -> PathBuf {
    let home = get_home_dir();
    if test_home_override().is_none() {
        if let Some(raw) = std::env::var_os("OMP_PROFILE")
            .or_else(|| std::env::var_os("PI_PROFILE"))
            .filter(|v| !v.is_empty())
        {
            let profile = raw.to_string_lossy();
            let trimmed = profile.trim();
            if !trimmed.is_empty() && trimmed != "default" {
                return home.join(".omp").join("profiles").join(trimmed).join("agent");
            }
        }
    }
    home.join(".omp").join("agent")
}

/// Kiro sessions directory (`~/.kiro/sessions`).
pub fn get_kiro_sessions_dir() -> PathBuf {
    get_home_dir().join(".kiro").join("sessions")
}

/// OpenClaw data directory (`$OPENCLAW_HOME` or `~/.openclaw`).
pub fn get_openclaw_data_dir() -> PathBuf {
    if test_home_override().is_none() {
        if let Some(val) = std::env::var_os("OPENCLAW_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(val);
        }
    }
    get_home_dir().join(".openclaw")
}

/// Hermes Agent data directory (`$HERMES_HOME` or `~/.hermes`).
pub fn get_hermes_data_dir() -> PathBuf {
    if test_home_override().is_none() {
        if let Some(val) = std::env::var_os("HERMES_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(val);
        }
    }
    get_home_dir().join(".hermes")
}

/// All existing Hermes `state.db` files (`~/.hermes/state.db` + `~/.hermes/profiles/*/state.db`).
pub fn get_hermes_db_paths() -> Vec<PathBuf> {
    let root = get_hermes_data_dir();
    let mut paths = Vec::new();
    let primary = root.join("state.db");
    if primary.is_file() {
        paths.push(primary);
    }
    if let Ok(profiles) = std::fs::read_dir(root.join("profiles")) {
        for entry in profiles.flatten() {
            let db = entry.path().join("state.db");
            if db.is_file() && !paths.contains(&db) {
                paths.push(db);
            }
        }
    }
    paths
}

/// Default CC Switch SQLite database path (`~/.cc-switch/cc-switch.db`).
pub fn get_default_ccswitch_db_path() -> PathBuf {
    get_home_dir().join(".cc-switch").join("cc-switch.db")
}

/// Collect T3 Code homes for Antigravity session scanning.
pub(crate) fn get_t3_code_homes() -> Vec<PathBuf> {
    let env_home = if test_home_override().is_some() {
        None
    } else {
        std::env::var_os("T3CODE_HOME").and_then(|raw| {
            let s = raw.to_string_lossy();
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
        })
    };
    let mut homes = Vec::new();
    let mut seen_canonical = HashSet::new();
    for candidate in env_home
        .into_iter()
        .chain(std::iter::once(get_home_dir().join(".t3")))
    {
        if homes.contains(&candidate) {
            continue;
        }
        if let Ok(canonical) = candidate.canonicalize() {
            if !seen_canonical.insert(canonical) {
                continue;
            }
        }
        homes.push(candidate);
    }
    homes
}

/// Orca per-chat slot roots for Antigravity session scanning.
pub(crate) fn get_orca_slot_roots() -> Vec<PathBuf> {
    let home = get_home_dir();
    let app_data = match test_home_override() {
        Some(_) => None,
        None => dirs::config_dir(),
    }
    .unwrap_or_else(|| match std::env::consts::OS {
        "macos" => home.join("Library").join("Application Support"),
        "windows" => home.join("AppData").join("Roaming"),
        _ => home.join(".config"),
    });
    vec![
        app_data.join("orca").join("agy-sessions"),
        home.join(".gemini").join("sessions"),
    ]
}

/// Detect whether `path` is a Windows WSL UNC path (`\\wsl$\...` or `\\wsl.localhost\...`).
pub fn is_wsl_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        let trimmed = raw.strip_prefix(r"\\?\UNC\").unwrap_or(&raw);
        let lower = trimmed.to_ascii_lowercase();
        lower.starts_with(r"\\wsl$\")
            || lower.starts_with(r"\\wsl.localhost\")
            || lower.starts_with(r"wsl$\")
            || lower.starts_with(r"wsl.localhost\")
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

/// Returns true when the temp directory sits on a WSL network share where SQLite cannot acquire file locks.
#[allow(dead_code)]
pub fn sqlite_unsupported_in_temp_dir() -> bool {
    is_wsl_path(&std::env::temp_dir())
}
