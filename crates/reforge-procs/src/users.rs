//! User session aggregation for the Task Manager Users tab.
//!
//! `UserSessionRow` and `aggregate_user_sessions` are portable and tested on any host. On Windows,
//! `list_wts_sessions` enumerates active/disconnected user sessions via Terminal Services APIs.

use crate::ProcessRow;

/// Aggregated resource usage for one logged-in user session.
#[derive(Clone, Debug, PartialEq)]
pub struct UserSessionRow {
    pub session_id: u32,
    pub user_name: String,
    pub status: String,
    pub process_count: usize,
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    pub disk_bytes_per_sec: f64,
    pub net_bytes_per_sec: f64,
}

/// Aggregate per-process metrics into one `UserSessionRow` per supplied `(session_id, user_name,
/// status)` tuple, preserving input order.
pub fn aggregate_user_sessions(
    sessions: &[(u32, String, String)],
    rows: &[ProcessRow],
) -> Vec<UserSessionRow> {
    sessions
        .iter()
        .map(|(session_id, user_name, status)| {
            let mut process_count = 0usize;
            let mut cpu_sum = 0.0f32;
            let mut memory_bytes = 0u64;
            let mut disk_bytes_per_sec = 0.0f64;
            let mut net_bytes_per_sec = 0.0f64;

            for r in rows {
                if r.session == *session_id {
                    process_count += 1;
                    cpu_sum += r.cpu_percent;
                    memory_bytes = memory_bytes.saturating_add(r.memory_bytes);
                    disk_bytes_per_sec += r.disk_bytes_per_sec;
                    net_bytes_per_sec += r.net_bytes_per_sec;
                }
            }

            UserSessionRow {
                session_id: *session_id,
                user_name: user_name.clone(),
                status: status.clone(),
                process_count,
                cpu_percent: cpu_sum.clamp(0.0, 100.0),
                memory_bytes,
                disk_bytes_per_sec,
                net_bytes_per_sec,
            }
        })
        .collect()
}

#[cfg(windows)]
mod win_impl {
    use std::ffi::c_void;

    use windows::Win32::System::RemoteDesktop::{
        WTS_SESSION_INFOW, WTSActive, WTSConnected, WTSDisconnectSession, WTSDisconnected,
        WTSEnumerateSessionsW, WTSFreeMemory, WTSIdle, WTSQuerySessionInformationW, WTSUserName,
    };
    use windows::core::PWSTR;

    struct OwnedWtsMem(*mut c_void);

    impl Drop for OwnedWtsMem {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was allocated by a WTS API call and must be freed once via
                // `WTSFreeMemory`.
                unsafe {
                    WTSFreeMemory(self.0);
                }
            }
        }
    }

    fn query_session_user(session_id: u32) -> Option<String> {
        let mut buf_ptr = PWSTR::null();
        let mut bytes_returned = 0u32;
        // SAFETY: passing `None` targets the local server; `buf_ptr` and `bytes_returned` are
        // valid stack out pointers.
        let ok = unsafe {
            WTSQuerySessionInformationW(
                None,
                session_id,
                WTSUserName,
                &mut buf_ptr,
                &mut bytes_returned,
            )
        };
        if ok.is_err() || buf_ptr.is_null() {
            return None;
        }
        let _guard = OwnedWtsMem(buf_ptr.0.cast());
        if bytes_returned < 2 {
            return None;
        }
        // SAFETY: `buf_ptr` holds `bytes_returned` bytes of NUL-terminated UTF-16 allocated by WTS.
        let slice = unsafe { std::slice::from_raw_parts(buf_ptr.0, (bytes_returned as usize) / 2) };
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        let name = String::from_utf16_lossy(&slice[..end]).trim().to_string();
        (!name.is_empty()).then_some(name)
    }

    /// Enumerate non-system WTS sessions that have a non-empty user name, returning
    /// `(session_id, user_name, status_de)`.
    pub fn list_wts_sessions() -> Vec<(u32, String, String)> {
        let mut sessions_ptr: *mut WTS_SESSION_INFOW = std::ptr::null_mut();
        let mut count = 0u32;
        // SAFETY: `sessions_ptr` and `count` are valid out pointers populated by
        // `WTSEnumerateSessionsW`.
        if unsafe { WTSEnumerateSessionsW(None, 0, 1, &mut sessions_ptr, &mut count) }.is_err()
            || sessions_ptr.is_null()
        {
            return Vec::new();
        }
        let _guard = OwnedWtsMem(sessions_ptr.cast());
        // SAFETY: WTS succeeded and populated `count` contiguous `WTS_SESSION_INFOW` entries.
        let sessions = unsafe { std::slice::from_raw_parts(sessions_ptr, count as usize) };

        let mut out = Vec::new();
        for s in sessions {
            if s.SessionId == 0 {
                continue;
            }
            let Some(user_name) = query_session_user(s.SessionId) else {
                continue;
            };
            let status = match s.State.0 {
                x if x == WTSActive.0 => "Aktiv",
                x if x == WTSDisconnected.0 => "Getrennt",
                x if x == WTSConnected.0 => "Verbunden",
                x if x == WTSIdle.0 => "Leerlauf",
                _ => "Unbekannt",
            };
            out.push((s.SessionId, user_name, status.to_string()));
        }
        out
    }
    /// Disconnect the specified WTS session without logging it off.
    pub fn disconnect_wts_session(session_id: u32) -> std::io::Result<()> {
        // SAFETY: `None` targets the local host; `wait=false` avoids blocking the UI thread.
        unsafe { WTSDisconnectSession(None, session_id, false) }
            .map_err(|e| std::io::Error::other(e.to_string()))
    }
}

#[cfg(windows)]
pub use win_impl::{disconnect_wts_session, list_wts_sessions};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProcessCategory;

    fn make_row(pid: u32, session: u32, cpu: f32, mem: u64, disk: f64, net: f64) -> ProcessRow {
        ProcessRow {
            pid,
            parent_pid: 0,
            created: 1,
            name: format!("p{pid}.exe"),
            display_name: format!("Proc {pid}"),
            exe_path: None,
            user_name: None,
            arch: None,
            category: ProcessCategory::Background,
            cpu_percent: cpu,
            memory_bytes: mem,
            working_set_bytes: mem,
            disk_bytes_per_sec: disk,
            gpu_percent: 0.0,
            net_bytes_per_sec: net,
            threads: 1,
            handles: 1,
            session,
            eco_qos: false,
            suspended: false,
        }
    }

    #[test]
    fn aggregate_user_sessions_sums_and_clamps() {
        let sessions = vec![
            (1, "derfa".to_string(), "Aktiv".to_string()),
            (2, "guest".to_string(), "Getrennt".to_string()),
            (3, "idle".to_string(), "Getrennt".to_string()),
        ];
        let rows = vec![
            make_row(10, 0, 5.0, 100, 10.0, 1.0), // session 0 excluded
            make_row(20, 1, 12.5, 1_000, 200.0, 50.0),
            make_row(21, 1, 7.5, 2_500, 300.0, 75.0),
            make_row(30, 2, 70.0, 500, 0.0, 0.0),
            make_row(31, 2, 60.0, 700, 1.0, 2.0),
        ];

        let agg = aggregate_user_sessions(&sessions, &rows);
        assert_eq!(agg.len(), 3);

        assert_eq!(agg[0].session_id, 1);
        assert_eq!(agg[0].user_name, "derfa");
        assert_eq!(agg[0].status, "Aktiv");
        assert_eq!(agg[0].process_count, 2);
        assert!((agg[0].cpu_percent - 20.0).abs() < 0.01);
        assert_eq!(agg[0].memory_bytes, 3_500);
        assert!((agg[0].disk_bytes_per_sec - 500.0).abs() < 0.01);
        assert!((agg[0].net_bytes_per_sec - 125.0).abs() < 0.01);

        assert_eq!(agg[1].session_id, 2);
        assert_eq!(agg[1].process_count, 2);
        assert!((agg[1].cpu_percent - 100.0).abs() < 0.01, "clamped to 100%");
        assert_eq!(agg[1].memory_bytes, 1_200);

        assert_eq!(agg[2].session_id, 3);
        assert_eq!(agg[2].process_count, 0);
        assert_eq!(agg[2].cpu_percent, 0.0);
        assert_eq!(agg[2].memory_bytes, 0);
    }
}
