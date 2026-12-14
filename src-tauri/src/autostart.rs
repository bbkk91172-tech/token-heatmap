//! Windows login autostart management via HKCU\Software\Microsoft\Windows\CurrentVersion\Run.

pub const AUTOSTART_ARG: &str = "--autostart";

#[cfg(any(windows, test))]
const RUN_VALUE_NAME: &str = "TokenHeatmap";

#[cfg(windows)]
const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Format the autostart command written to the Windows Run registry key.
pub fn build_autostart_command(exe_path: &std::path::Path) -> String {
    format!("\"{}\" {}", exe_path.display(), AUTOSTART_ARG)
}

/// Check whether Token Heatmap was launched with `--autostart`.
pub fn launched_from_autostart() -> bool {
    std::env::args().any(|arg| arg == AUTOSTART_ARG)
}

#[cfg(windows)]
pub fn is_autostart_enabled() -> Result<bool, String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(run_key) = hkcu.open_subkey(RUN_SUBKEY) else {
        return Ok(false);
    };
    match run_key.get_value::<String, _>(RUN_VALUE_NAME) {
        Ok(val) => Ok(!val.trim().is_empty()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(format!("读取开机自启状态失败：{err}")),
    }
}

#[cfg(not(windows))]
pub fn is_autostart_enabled() -> Result<bool, String> {
    Ok(false)
}

#[cfg(windows)]
pub fn set_autostart_enabled(enabled: bool) -> Result<bool, String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE, KEY_WRITE};
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if enabled {
        let exe = std::env::current_exe().map_err(|e| format!("无法获取当前程序路径：{e}"))?;
        let clean = dunce::canonicalize(&exe).unwrap_or(exe);
        let cmd = build_autostart_command(&clean);
        let (run_key, _) = hkcu
            .create_subkey_with_flags(RUN_SUBKEY, KEY_WRITE)
            .map_err(|e| format!("打开开机自启注册表项失败：{e}"))?;
        run_key
            .set_value(RUN_VALUE_NAME, &cmd)
            .map_err(|e| format!("写入开机自启配置失败：{e}"))?;
        Ok(true)
    } else {
        match hkcu.open_subkey_with_flags(RUN_SUBKEY, KEY_SET_VALUE) {
            Ok(run_key) => match run_key.delete_value(RUN_VALUE_NAME) {
                Ok(()) => Ok(false),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(err) => Err(format!("移除开机自启配置失败：{err}")),
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(format!("打开开机自启注册表项失败：{err}")),
        }
    }
}

#[cfg(not(windows))]
pub fn set_autostart_enabled(_enabled: bool) -> Result<bool, String> {
    Err("当前平台暂不支持开机自启".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn quotes_path_and_appends_autostart_flag() {
        let cmd = build_autostart_command(Path::new(r"C:\Program Files\Token Heatmap\token-heatmap.exe"));
        assert_eq!(
            cmd,
            r#""C:\Program Files\Token Heatmap\token-heatmap.exe" --autostart"#
        );
        assert_eq!(RUN_VALUE_NAME, "TokenHeatmap");
    }
}
