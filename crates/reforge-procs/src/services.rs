//! Windows services reader for the Task Manager Services tab.
//!
//! Portable types and German status labels build and test on any host. On Windows, `list_services`
//! enumerates all Win32 services via `OpenSCManagerW` and `EnumServicesStatusExW`.

/// Current state of a Windows service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceStatus {
    Running,
    Stopped,
    StartPending,
    StopPending,
    Paused,
    Other,
}

impl ServiceStatus {
    /// German Task Manager label for the service state.
    pub fn label_de(self) -> &'static str {
        match self {
            Self::Running => "Wird ausgeführt",
            Self::Stopped => "Beendet",
            Self::StartPending => "Wird gestartet",
            Self::StopPending => "Wird beendet",
            Self::Paused => "Angehalten",
            Self::Other => "Unbekannt",
        }
    }
}

/// One Windows service entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceEntry {
    pub name: String,
    pub pid: Option<u32>,
    pub description: String,
    pub status: ServiceStatus,
    pub group: String,
}

/// Action requested for a Windows service via `control_service`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
}

/// Parse the service host group from a service `ImagePath` such as
/// `%SystemRoot%\System32\svchost.exe -k netsvcs -p`.
pub fn parse_svchost_group(image_path: &str) -> Option<String> {
    let tokens = split_windows_args(image_path);
    let exe = tokens.first()?;
    let exe_name = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    if !exe_name.eq_ignore_ascii_case("svchost.exe") {
        return None;
    }

    let mut iter = tokens[1..].iter();
    while let Some(arg) = iter.next() {
        if arg.eq_ignore_ascii_case("-k") {
            let group = iter.next()?.trim();
            if group.is_empty() || group.starts_with('-') {
                return None;
            }
            return Some(group.to_string());
        }
    }
    None
}

fn split_windows_args(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut has_token = false;

    for ch in input.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            c if c.is_ascii_whitespace() && !in_quotes => {
                if has_token {
                    out.push(std::mem::take(&mut cur));
                    has_token = false;
                }
            }
            c => {
                cur.push(c);
                has_token = true;
            }
        }
    }
    if has_token {
        out.push(cur);
    }
    out
}

#[cfg(windows)]
mod win_impl {
    use std::io;
    use std::thread;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SERVICE_NOT_ACTIVE, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE, RegCloseKey,
        RegOpenKeyExW, RegQueryValueExW,
    };
    use windows::Win32::System::Services::{
        CloseServiceHandle, ControlService, ENUM_SERVICE_STATUS_PROCESSW, EnumServicesStatusExW,
        OpenSCManagerW, OpenServiceW, QueryServiceStatus, SC_ENUM_PROCESS_INFO, SC_HANDLE,
        SC_MANAGER_CONNECT, SC_MANAGER_ENUMERATE_SERVICE, SERVICE_CONTROL_STOP, SERVICE_PAUSED,
        SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_START_PENDING,
        SERVICE_STATE_ALL, SERVICE_STATUS, SERVICE_STOP, SERVICE_STOP_PENDING, SERVICE_STOPPED,
        SERVICE_WIN32, StartServiceW,
    };
    use windows::core::PCWSTR;

    use super::{ServiceAction, ServiceEntry, ServiceStatus, parse_svchost_group};

    struct OwnedScHandle(SC_HANDLE);

    impl Drop for OwnedScHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: `self.0` was opened by SCM APIs and is closed once.
                unsafe {
                    let _ = CloseServiceHandle(self.0);
                }
            }
        }
    }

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

    fn decode_reg_string(bytes: &[u8]) -> String {
        let mut units = Vec::with_capacity(bytes.len() / 2);
        for chunk in bytes.as_chunks::<2>().0 {
            units.push(u16::from_le_bytes(*chunk));
        }
        let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
        String::from_utf16_lossy(&units[..end]).trim().to_string()
    }

    fn read_service_group(name: &str) -> String {
        if name.is_empty() {
            return String::new();
        }
        let subkey = format!(r"SYSTEM\CurrentControlSet\Services\{name}");
        let subkey_w = to_wide_null(&subkey);
        let mut hkey = HKEY::default();
        // SAFETY: `subkey_w` is NUL-terminated UTF-16 and `hkey` is a valid out pointer.
        let err = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(subkey_w.as_ptr()),
                None,
                KEY_READ,
                &mut hkey,
            )
        };
        if err != ERROR_SUCCESS {
            return String::new();
        }
        let key = OwnedHkey(hkey);

        let value_name = to_wide_null("ImagePath");
        let mut buf = vec![0u8; 512];
        loop {
            let mut val_type = REG_VALUE_TYPE::default();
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
            if err == ERROR_MORE_DATA {
                buf.resize((len as usize).max(buf.len() * 2), 0);
                continue;
            }
            if err != ERROR_SUCCESS || (val_type != REG_EXPAND_SZ && val_type != REG_SZ) {
                return String::new();
            }
            let image_path = decode_reg_string(&buf[..len as usize]);
            return parse_svchost_group(&image_path).unwrap_or_default();
        }
    }

    fn map_status(state: u32) -> ServiceStatus {
        match state {
            x if x == SERVICE_RUNNING.0 => ServiceStatus::Running,
            x if x == SERVICE_STOPPED.0 => ServiceStatus::Stopped,
            x if x == SERVICE_START_PENDING.0 => ServiceStatus::StartPending,
            x if x == SERVICE_STOP_PENDING.0 => ServiceStatus::StopPending,
            x if x == SERVICE_PAUSED.0 => ServiceStatus::Paused,
            _ => ServiceStatus::Other,
        }
    }

    /// Enumerate all Win32 services on the local machine (read-only), sorted by service name.
    pub fn list_services() -> io::Result<Vec<ServiceEntry>> {
        // SAFETY: enumerating services on the local machine requires only
        // `SC_MANAGER_ENUMERATE_SERVICE` and has no memory unsafety.
        let scm = OwnedScHandle(
            unsafe { OpenSCManagerW(None, None, SC_MANAGER_ENUMERATE_SERVICE) }
                .map_err(|e| io::Error::other(e.to_string()))?,
        );

        let mut needed = 0u32;
        let mut count = 0u32;
        let mut resume = 0u32;
        // SAFETY: sizing pass with `None` buffer; all out pointers are valid stack slots.
        let first = unsafe {
            EnumServicesStatusExW(
                scm.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                None,
                &mut needed,
                &mut count,
                Some(&mut resume),
                None,
            )
        };
        if first.is_ok() || needed == 0 {
            return Ok(Vec::new());
        }
        if let Err(e) = first
            && e.code() != ERROR_MORE_DATA.to_hresult()
        {
            return Err(io::Error::other(e.to_string()));
        }

        // Use `u64` backing so `ENUM_SERVICE_STATUS_PROCESSW` entries are 8-byte aligned.
        let mut backing = vec![0u64; (needed as usize).div_ceil(8) + 64];
        loop {
            let mut bytes_returned_needed = 0u32;
            count = 0;
            resume = 0;
            // SAFETY: `backing` is exclusively borrowed and holds `backing.len() * 8` writable
            // bytes.
            let bytes = unsafe {
                std::slice::from_raw_parts_mut(backing.as_mut_ptr().cast::<u8>(), backing.len() * 8)
            };
            // SAFETY: `scm.0` is an open SC_HANDLE and `bytes` is a valid writable output buffer.
            let res = unsafe {
                EnumServicesStatusExW(
                    scm.0,
                    SC_ENUM_PROCESS_INFO,
                    SERVICE_WIN32,
                    SERVICE_STATE_ALL,
                    Some(bytes),
                    &mut bytes_returned_needed,
                    &mut count,
                    Some(&mut resume),
                    None,
                )
            };
            match res {
                Ok(()) => break,
                Err(e) if e.code() == ERROR_MORE_DATA.to_hresult() => {
                    let extra = (bytes_returned_needed as usize).div_ceil(8);
                    backing.resize(backing.len() + extra.max(64), 0);
                }
                Err(e) => return Err(io::Error::other(e.to_string())),
            }
        }

        // SAFETY: `EnumServicesStatusExW` wrote `count` contiguous `ENUM_SERVICE_STATUS_PROCESSW`
        // records at the start of `backing`; their string pointers point into `backing`.
        let records = unsafe {
            std::slice::from_raw_parts(
                backing.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                count as usize,
            )
        };

        let mut entries = Vec::with_capacity(records.len());
        for rec in records {
            let name = if rec.lpServiceName.is_null() {
                String::new()
            } else {
                // SAFETY: `lpServiceName` is a NUL-terminated UTF-16 pointer into `backing`.
                unsafe { rec.lpServiceName.to_string() }.unwrap_or_default()
            };
            let description = if rec.lpDisplayName.is_null() {
                String::new()
            } else {
                // SAFETY: `lpDisplayName` is a NUL-terminated UTF-16 pointer into `backing`.
                unsafe { rec.lpDisplayName.to_string() }.unwrap_or_default()
            };
            let pid = match rec.ServiceStatusProcess.dwProcessId {
                0 => None,
                p => Some(p),
            };
            let status = map_status(rec.ServiceStatusProcess.dwCurrentState.0);
            let group = read_service_group(&name);
            entries.push(ServiceEntry {
                name,
                pid,
                description,
                status,
                group,
            });
        }

        entries.sort_by_key(|a| a.name.to_lowercase());
        Ok(entries)
    }

    /// Start, stop, or restart a local Windows service via the Service Control Manager.
    pub fn control_service(name: &str, action: ServiceAction) -> io::Result<()> {
        if name.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "empty service name",
            ));
        }

        let access = match action {
            ServiceAction::Start => SERVICE_START | SERVICE_QUERY_STATUS,
            ServiceAction::Stop => SERVICE_STOP | SERVICE_QUERY_STATUS,
            ServiceAction::Restart => SERVICE_START | SERVICE_STOP | SERVICE_QUERY_STATUS,
        };

        // SAFETY: connecting to the local SCM with `SC_MANAGER_CONNECT` has no memory unsafety.
        let scm = OwnedScHandle(
            unsafe { OpenSCManagerW(None, None, SC_MANAGER_CONNECT) }
                .map_err(|e| io::Error::other(e.to_string()))?,
        );
        let name_w = to_wide_null(name);
        // SAFETY: `scm.0` is a valid SCM handle and `name_w` is NUL-terminated UTF-16.
        let svc = OwnedScHandle(
            unsafe { OpenServiceW(scm.0, PCWSTR(name_w.as_ptr()), access) }
                .map_err(|e| io::Error::other(e.to_string()))?,
        );

        match action {
            ServiceAction::Start => {
                // SAFETY: `svc.0` is a valid service handle opened with `SERVICE_START`.
                unsafe { StartServiceW(svc.0, None) }.map_err(|e| io::Error::other(e.to_string()))
            }
            ServiceAction::Stop => {
                let mut status = SERVICE_STATUS::default();
                // SAFETY: `svc.0` is a valid service handle opened with `SERVICE_STOP` and
                // `status` is a valid stack out slot.
                unsafe { ControlService(svc.0, SERVICE_CONTROL_STOP, &mut status) }
                    .map_err(|e| io::Error::other(e.to_string()))
            }
            ServiceAction::Restart => {
                let mut status = SERVICE_STATUS::default();
                // SAFETY: `svc.0` is a valid service handle opened with `SERVICE_STOP` and
                // `status` is a valid stack out slot.
                let stop_res = unsafe { ControlService(svc.0, SERVICE_CONTROL_STOP, &mut status) };
                match stop_res {
                    Ok(()) => {
                        let deadline = Instant::now() + Duration::from_secs(3);
                        while status.dwCurrentState != SERVICE_STOPPED {
                            if Instant::now() >= deadline {
                                return Err(io::Error::new(
                                    io::ErrorKind::TimedOut,
                                    "service did not stop within 3 seconds",
                                ));
                            }
                            thread::sleep(Duration::from_millis(100));
                            // SAFETY: `svc.0` is valid and opened with `SERVICE_QUERY_STATUS`.
                            unsafe { QueryServiceStatus(svc.0, &mut status) }
                                .map_err(|e| io::Error::other(e.to_string()))?;
                        }
                    }
                    Err(e) if e.code() == ERROR_SERVICE_NOT_ACTIVE.to_hresult() => {}
                    Err(e) => return Err(io::Error::other(e.to_string())),
                }
                // SAFETY: `svc.0` is a valid service handle opened with `SERVICE_START`.
                unsafe { StartServiceW(svc.0, None) }.map_err(|e| io::Error::other(e.to_string()))
            }
        }
    }
}

#[cfg(windows)]
pub use win_impl::{control_service, list_services};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_status_german_labels() {
        assert_eq!(ServiceStatus::Running.label_de(), "Wird ausgeführt");
        assert_eq!(ServiceStatus::Stopped.label_de(), "Beendet");
        assert_eq!(ServiceStatus::StartPending.label_de(), "Wird gestartet");
        assert_eq!(ServiceStatus::StopPending.label_de(), "Wird beendet");
        assert_eq!(ServiceStatus::Paused.label_de(), "Angehalten");
        assert_eq!(ServiceStatus::Other.label_de(), "Unbekannt");
    }

    #[test]
    fn parse_svchost_group_extracts_group_name() {
        assert_eq!(
            parse_svchost_group(r"%SystemRoot%\System32\svchost.exe -k netsvcs -p"),
            Some("netsvcs".to_string())
        );
        assert_eq!(
            parse_svchost_group(
                r#""C:\WINDOWS\system32\svchost.exe" -k LocalServiceNetworkRestricted -p -s Dhcp"#
            ),
            Some("LocalServiceNetworkRestricted".to_string())
        );
        assert_eq!(
            parse_svchost_group(r"C:\Windows\System32\SVCHOST.EXE -K wsappx -p"),
            Some("wsappx".to_string())
        );
        assert_eq!(
            parse_svchost_group(r#"svchost.exe -k "My Group" -p"#),
            Some("My Group".to_string())
        );
        assert_eq!(
            parse_svchost_group(r"C:\Windows\System32\spoolsv.exe"),
            None
        );
        assert_eq!(
            parse_svchost_group(r"C:\Program Files\Other\my_svchost.exe -k netsvcs"),
            None
        );
        assert_eq!(
            parse_svchost_group(r"C:\Windows\System32\svchost.exe -k"),
            None
        );
        assert_eq!(
            parse_svchost_group(r"C:\Windows\System32\svchost.exe -k -p"),
            None
        );
        assert_eq!(parse_svchost_group(""), None);
    }
}
