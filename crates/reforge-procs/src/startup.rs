//! Startup apps reader for the Task Manager Startup tab.
//!
//! Portable data types and `StartupApproved` parser build and test on any host. On Windows,
//! `list_startup_apps` performs read-only inspection of HKCU/HKLM `Run` registry keys.

/// Enabled or disabled state of a startup entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupStatus {
    Enabled,
    Disabled,
}

impl StartupStatus {
    /// German Task Manager label for the startup state.
    pub fn label_de(self) -> &'static str {
        match self {
            Self::Enabled => "Aktiviert",
            Self::Disabled => "Deaktiviert",
        }
    }
}

/// Registry or folder scope backing a `StartupEntry`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StartupScope {
    HkcuRun,
    HklmRun,
    HklmWow64Run,
    UserStartupFolder,
    CommonStartupFolder,
}

/// One startup application entry from the Windows Registry or Startup folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupEntry {
    pub name: String,
    pub command: String,
    pub publisher: String,
    pub source: String,
    pub impact: String,
    pub status: StartupStatus,
    pub reg_scope: StartupScope,
    pub reg_value_name: String,
}

/// Encode a Windows `StartupApproved\Run` binary value for the requested enabled state.
///
/// Matches stock Windows' 12-byte format (`0x02` for enabled, `0x03` for disabled, followed by
/// zero bytes) and round-trips with [`parse_startup_approved`].
pub fn encode_startup_approved(enabled: bool) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0] = if enabled { 0x02 } else { 0x03 };
    out
}

/// Format firmware POST time in milliseconds using German Task Manager's literal style
/// (for example `9300` -> `"9.3 Sekunden"`).
pub fn format_bios_time_de(ms: u32) -> String {
    format!("{:.1} Sekunden", ms as f64 / 1000.0)
}

/// Parse a Windows `StartupApproved\Run` binary value.
///
/// Windows writes a 12-byte blob where an even first byte (typically `0x02` or `0x06`) means
/// enabled and an odd first byte (`0x01`, `0x03`, `0x07`, ...) means disabled. An empty slice
/// defaults to `Enabled`.
pub fn parse_startup_approved(bytes: &[u8]) -> StartupStatus {
    if bytes.first().copied().unwrap_or(2).is_multiple_of(2) {
        StartupStatus::Enabled
    } else {
        StartupStatus::Disabled
    }
}

/// Extract the executable path from a registry `Run` command line.
pub fn extract_exe_path(command: &str) -> Option<String> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        let path = rest[..end].trim();
        return (!path.is_empty()).then(|| path.to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(pos) = lower.find(".exe") {
        let end = pos + 4;
        if end == trimmed.len() || trimmed.as_bytes()[end].is_ascii_whitespace() {
            return Some(trimmed[..end].to_string());
        }
    }
    let first = trimmed.split_whitespace().next()?;
    (!first.is_empty()).then(|| first.to_string())
}

#[cfg(windows)]
mod win_impl {
    use std::io;

    use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_BINARY,
        REG_DWORD, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE, RegCloseKey,
        RegCreateKeyExW, RegEnumValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows::core::{PCWSTR, PWSTR};

    use crate::actions::query_file_version_field;

    use super::{
        StartupEntry, StartupScope, StartupStatus, encode_startup_approved, extract_exe_path,
        parse_startup_approved,
    };

    struct OwnedHkey(HKEY);

    impl Drop for OwnedHkey {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: `self.0` was opened by `RegOpenKeyExW` and is closed once.
                unsafe {
                    let _ = RegCloseKey(self.0);
                }
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn open_key_readonly(root: HKEY, subkey: &str) -> Option<OwnedHkey> {
        let subkey_w = to_wide_null(subkey);
        let mut hkey = HKEY::default();
        // SAFETY: `subkey_w` is NUL-terminated UTF-16 and `hkey` is a valid out pointer.
        let err =
            unsafe { RegOpenKeyExW(root, PCWSTR(subkey_w.as_ptr()), None, KEY_READ, &mut hkey) };
        if err == ERROR_SUCCESS {
            Some(OwnedHkey(hkey))
        } else {
            None
        }
    }

    fn read_approved_status(approved_keys: &[&OwnedHkey], name: &str) -> StartupStatus {
        let name_w = to_wide_null(name);
        for key in approved_keys {
            let mut val_type = REG_VALUE_TYPE::default();
            let mut buf = [0u8; 32];
            let mut len = buf.len() as u32;
            // SAFETY: `key.0` is an open registry handle, `name_w` is NUL-terminated UTF-16, and
            // `buf` holds `len` writable bytes.
            let err = unsafe {
                RegQueryValueExW(
                    key.0,
                    PCWSTR(name_w.as_ptr()),
                    None,
                    Some(&mut val_type),
                    Some(buf.as_mut_ptr()),
                    Some(&mut len),
                )
            };
            if err == ERROR_SUCCESS && val_type == REG_BINARY {
                return parse_startup_approved(&buf[..len as usize]);
            }
        }
        StartupStatus::Enabled
    }

    fn decode_reg_string(bytes: &[u8]) -> String {
        let mut units = Vec::with_capacity(bytes.len() / 2);
        for chunk in bytes.as_chunks::<2>().0 {
            units.push(u16::from_le_bytes(*chunk));
        }
        let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
        String::from_utf16_lossy(&units[..end]).trim().to_string()
    }

    fn read_run_key(
        root: HKEY,
        run_path: &str,
        approved_paths: &[&str],
        source: &str,
        reg_scope: StartupScope,
        out: &mut Vec<StartupEntry>,
    ) {
        let Some(run_key) = open_key_readonly(root, run_path) else {
            return;
        };
        let owned_approved: Vec<OwnedHkey> = approved_paths
            .iter()
            .filter_map(|p| open_key_readonly(root, p))
            .collect();
        let approved_refs: Vec<&OwnedHkey> = owned_approved.iter().collect();

        let mut name_buf = vec![0u16; 256];
        let mut data_buf = vec![0u8; 2048];
        let mut index = 0u32;

        loop {
            let mut name_len = name_buf.len() as u32;
            let mut data_len = data_buf.len() as u32;
            let mut val_type = 0u32;
            // SAFETY: `run_key.0` is valid, `name_buf` has `name_len` UTF-16 slots, and `data_buf`
            // has `data_len` writable bytes.
            let err = unsafe {
                RegEnumValueW(
                    run_key.0,
                    index,
                    Some(PWSTR(name_buf.as_mut_ptr())),
                    &mut name_len,
                    None,
                    Some(&mut val_type),
                    Some(data_buf.as_mut_ptr()),
                    Some(&mut data_len),
                )
            };
            if err == ERROR_MORE_DATA {
                name_buf.resize(name_buf.len().max(name_len as usize + 1) * 2, 0);
                data_buf.resize(data_buf.len().max(data_len as usize) * 2, 0);
                continue;
            }
            if err == ERROR_NO_MORE_ITEMS || err != ERROR_SUCCESS {
                break;
            }
            index += 1;

            if val_type != REG_SZ.0 && val_type != REG_EXPAND_SZ.0 {
                continue;
            }
            let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            if name.is_empty() {
                continue;
            }
            let command = decode_reg_string(&data_buf[..data_len as usize]);
            let status = read_approved_status(&approved_refs, &name);
            let publisher = extract_exe_path(&command)
                .and_then(|exe| {
                    query_file_version_field(&exe, "CompanyName")
                        .or_else(|| query_file_version_field(&exe, "FileDescription"))
                })
                .unwrap_or_default();

            let impact = match status {
                StartupStatus::Disabled => "Keine",
                StartupStatus::Enabled => "Nicht gemessen",
            };
            out.push(StartupEntry {
                reg_value_name: name.clone(),
                name,
                command,
                publisher,
                source: source.to_string(),
                impact: impact.to_string(),
                status,
                reg_scope,
            });
        }
    }

    fn read_startup_folder(
        env_var: &str,
        approved_root: HKEY,
        source: &str,
        reg_scope: StartupScope,
        out: &mut Vec<StartupEntry>,
    ) {
        let Some(base) = std::env::var_os(env_var) else {
            return;
        };
        let dir = std::path::PathBuf::from(base)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup");
        let Ok(read_dir) = std::fs::read_dir(&dir) else {
            return;
        };
        let approved = open_key_readonly(
            approved_root,
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder",
        );
        let approved_refs: Vec<&OwnedHkey> = approved.iter().collect();
        for item in read_dir.flatten() {
            let path = item.path();
            if !path.is_file() {
                continue;
            }
            let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if file_name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(file_name)
                .to_string();
            let command = path.to_string_lossy().into_owned();
            let status = read_approved_status(&approved_refs, file_name);
            let publisher = query_file_version_field(&command, "CompanyName").unwrap_or_default();
            let impact = match status {
                StartupStatus::Disabled => "Keine",
                StartupStatus::Enabled => "Nicht gemessen",
            };
            out.push(StartupEntry {
                reg_value_name: file_name.to_string(),
                name,
                command,
                publisher,
                source: source.to_string(),
                impact: impact.to_string(),
                status,
                reg_scope,
            });
        }
    }

    /// Read startup entries (read-only) from HKCU/HKLM `Run`, `WOW6432Node\Run`, and Startup folders.
    pub fn list_startup_apps() -> Vec<StartupEntry> {
        let mut entries = Vec::new();
        read_run_key(
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Run",
            &[r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"],
            "HKCU Run",
            StartupScope::HkcuRun,
            &mut entries,
        );
        read_run_key(
            HKEY_LOCAL_MACHINE,
            r"Software\Microsoft\Windows\CurrentVersion\Run",
            &[r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"],
            "HKLM Run",
            StartupScope::HklmRun,
            &mut entries,
        );
        read_run_key(
            HKEY_LOCAL_MACHINE,
            r"Software\Microsoft\Windows\CurrentVersion\WOW6432Node\Run",
            &[
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run32",
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
            ],
            "HKLM Run (x86)",
            StartupScope::HklmWow64Run,
            &mut entries,
        );
        read_startup_folder(
            "APPDATA",
            HKEY_CURRENT_USER,
            "Startup-Ordner",
            StartupScope::UserStartupFolder,
            &mut entries,
        );
        read_startup_folder(
            "ProgramData",
            HKEY_LOCAL_MACHINE,
            "Startup-Ordner (Alle)",
            StartupScope::CommonStartupFolder,
            &mut entries,
        );
        entries.sort_by_key(|a| a.name.to_lowercase());
        entries
    }

    /// Query the last firmware POST time in milliseconds from `FwPOSTTime` (`REG_DWORD`).
    pub fn last_bios_time_ms() -> Option<u32> {
        let key = open_key_readonly(
            HKEY_LOCAL_MACHINE,
            r"SYSTEM\CurrentControlSet\Control\Session Manager\Power",
        )?;
        let value_name = to_wide_null("FwPOSTTime");
        let mut val_type = REG_VALUE_TYPE::default();
        let mut buf = [0u8; 4];
        let mut len = buf.len() as u32;
        // SAFETY: `key.0` is an open read-only registry handle, `value_name` is NUL-terminated
        // UTF-16, and `buf` holds `len` writable bytes.
        let err = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(value_name.as_ptr()),
                None,
                Some(&mut val_type),
                Some(buf.as_mut_ptr()),
                Some(&mut len),
            )
        };
        if err == ERROR_SUCCESS && val_type == REG_DWORD && len == 4 {
            Some(u32::from_le_bytes(buf))
        } else {
            None
        }
    }

    /// Enable or disable a startup entry by updating its `StartupApproved` binary value.
    ///
    /// Writes to `HKEY_CURRENT_USER` for `HkcuRun` entries and `HKEY_LOCAL_MACHINE` for machine
    /// entries (returning `io::Error` if access is denied).
    pub fn set_startup_enabled(entry: &StartupEntry, enabled: bool) -> io::Result<()> {
        if entry.reg_value_name.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "empty startup registry value name",
            ));
        }

        let (root, approved_subkey) = match entry.reg_scope {
            StartupScope::HkcuRun => (
                HKEY_CURRENT_USER,
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
            ),
            StartupScope::HklmRun => (
                HKEY_LOCAL_MACHINE,
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
            ),
            StartupScope::HklmWow64Run => (
                HKEY_LOCAL_MACHINE,
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run32",
            ),
            StartupScope::UserStartupFolder => (
                HKEY_CURRENT_USER,
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder",
            ),
            StartupScope::CommonStartupFolder => (
                HKEY_LOCAL_MACHINE,
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder",
            ),
        };

        let subkey_w = to_wide_null(approved_subkey);
        let mut hkey = HKEY::default();
        // SAFETY: `subkey_w` is NUL-terminated UTF-16 and `hkey` is a valid out pointer.
        let err = unsafe {
            RegCreateKeyExW(
                root,
                PCWSTR(subkey_w.as_ptr()),
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            )
        };
        if err != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(err.0 as i32));
        }
        let key = OwnedHkey(hkey);

        let name_w = to_wide_null(&entry.reg_value_name);
        let data = encode_startup_approved(enabled);
        // SAFETY: `key.0` is an open registry key with `KEY_SET_VALUE`, `name_w` is NUL-terminated
        // UTF-16, and `data` is a 12-byte `REG_BINARY` slice.
        let err = unsafe {
            RegSetValueExW(
                key.0,
                PCWSTR(name_w.as_ptr()),
                None,
                REG_BINARY,
                Some(&data),
            )
        };
        if err == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(err.0 as i32))
        }
    }
}

#[cfg(windows)]
pub use win_impl::{last_bios_time_ms, list_startup_apps, set_startup_enabled};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_startup_approved_matches_windows_parity() {
        assert_eq!(parse_startup_approved(&[]), StartupStatus::Enabled);
        assert_eq!(
            parse_startup_approved(&[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            StartupStatus::Enabled
        );
        assert_eq!(
            parse_startup_approved(&[0x06, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            StartupStatus::Enabled
        );
        assert_eq!(
            parse_startup_approved(&[0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            StartupStatus::Disabled
        );
        assert_eq!(
            parse_startup_approved(&[0x01, 0, 0, 0]),
            StartupStatus::Disabled
        );
        assert_eq!(
            parse_startup_approved(&[0x07, 0, 0, 0]),
            StartupStatus::Disabled
        );
        assert_eq!(StartupStatus::Enabled.label_de(), "Aktiviert");
        assert_eq!(StartupStatus::Disabled.label_de(), "Deaktiviert");
    }

    #[test]
    fn extract_exe_path_handles_quoted_and_unquoted_commands() {
        assert_eq!(
            extract_exe_path(r#""C:\Program Files\App\app.exe" --minimized"#),
            Some(r"C:\Program Files\App\app.exe".to_string())
        );
        assert_eq!(
            extract_exe_path(r"C:\Windows\System32\OneDrive.exe /background"),
            Some(r"C:\Windows\System32\OneDrive.exe".to_string())
        );
        assert_eq!(
            extract_exe_path(r"C:\Program Files\Foo\bar.exe"),
            Some(r"C:\Program Files\Foo\bar.exe".to_string())
        );
        assert_eq!(extract_exe_path("   "), None);
    }

    #[test]
    fn encode_startup_approved_round_trips() {
        let enabled = encode_startup_approved(true);
        assert_eq!(enabled[0], 0x02);
        assert_eq!(enabled, [0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(parse_startup_approved(&enabled), StartupStatus::Enabled);

        let disabled = encode_startup_approved(false);
        assert_eq!(disabled[0], 0x03);
        assert_eq!(disabled, [0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(parse_startup_approved(&disabled), StartupStatus::Disabled);
    }

    #[test]
    fn format_bios_time_de_matches_stock_taskmgr() {
        assert_eq!(format_bios_time_de(9_300), "9.3 Sekunden");
        assert_eq!(format_bios_time_de(0), "0.0 Sekunden");
        assert_eq!(format_bios_time_de(14_750), "14.8 Sekunden");
    }
}
