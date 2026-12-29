//! Windows: process metadata lookups and safe actions.

use std::ffi::c_void;
use std::io;
use std::path::Path;
use std::process::Command;

use windows::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, HANDLE};
use windows::Win32::Security::{
    GetTokenInformation, LookupAccountSidW, SID_NAME_USE, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::SystemInformation::{
    IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM, IMAGE_FILE_MACHINE_ARM64,
    IMAGE_FILE_MACHINE_I386, IMAGE_FILE_MACHINE_UNKNOWN,
};
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetProcessInformation,
    HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, IsWow64Process2, NORMAL_PRIORITY_CLASS, OpenProcess,
    OpenProcessToken, PROCESS_NAME_WIN32, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_TERMINATE,
    ProcessPowerThrottling, QueryFullProcessImageNameW, REALTIME_PRIORITY_CLASS, SetPriorityClass,
    SetProcessInformation, TerminateProcess,
};
use windows::core::{PCWSTR, PWSTR};

use crate::ProcessPriority;

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` is an owned process handle returned by `OpenProcess`.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Resolve the full executable path for `pid`, if accessible.
pub fn process_exe_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // SAFETY: requesting limited query info on a numeric PID has no memory unsafety.
    let handle =
        OwnedHandle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let mut buf = vec![0u16; 512];
    loop {
        let mut size = buf.len() as u32;
        // SAFETY: `handle.0` is a valid process handle, `buf` is writable for `size` UTF-16 code
        // units, and `size` is a valid in/out pointer.
        let res = unsafe {
            QueryFullProcessImageNameW(
                handle.0,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut size,
            )
        };
        match res {
            Ok(()) => {
                return Some(String::from_utf16_lossy(&buf[..size as usize]));
            }
            Err(e) if e.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() && buf.len() < 32_768 => {
                buf.resize(buf.len() * 2, 0);
            }
            Err(_) => return None,
        }
    }
}

/// Query the PE `FileDescription` version string for `exe_path`, falling back to the file stem.
pub fn process_description(exe_path: &str) -> Option<String> {
    if let Some(desc) = query_file_version_field(exe_path, "FileDescription") {
        return Some(desc);
    }
    Path::new(exe_path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
}

/// Query a named string field (such as `"FileDescription"` or `"CompanyName"`) from the PE
/// version info resource of `exe_path`.
pub(crate) fn query_file_version_field(exe_path: &str, field: &str) -> Option<String> {
    let path_w = to_wide_null(exe_path);
    let mut handle = 0u32;
    // SAFETY: `path_w` is NUL-terminated UTF-16 and `handle` is a valid out pointer.
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(path_w.as_ptr()), Some(&mut handle)) };
    if size == 0 {
        return None;
    }

    // Use `u32` backing storage so the version block is at least 4-byte aligned.
    let mut data = vec![0u32; (size as usize).div_ceil(4)];
    // SAFETY: `path_w` is NUL-terminated UTF-16 and `data` holds at least `size` writable bytes.
    let ok = unsafe {
        GetFileVersionInfoW(
            PCWSTR(path_w.as_ptr()),
            Some(0),
            size,
            data.as_mut_ptr().cast(),
        )
    };
    if ok.is_err() {
        return None;
    }

    let mut candidates: Vec<(u16, u16)> = Vec::with_capacity(4);
    if let Some(trans) = ver_query_translation(&data) {
        candidates.push(trans);
    }
    // Common fallbacks when the translation table is absent or lacks the field.
    candidates.push((0x0409, 0x04B0));
    candidates.push((0x0409, 0x04E4));
    candidates.push((0x0000, 0x04B0));

    for (lang, codepage) in candidates {
        let sub_block = format!("\\StringFileInfo\\{lang:04X}{codepage:04X}\\{field}");
        if let Some(val) = ver_query_string(&data, &sub_block) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Resolve the owning account name (without domain prefix) for `pid`.
///
/// Returns `Some("SYSTEM")` for PID 0, and also for PID 4 when access to the process token is
/// denied.
pub fn process_user_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return Some("SYSTEM".to_string());
    }
    let fallback_system = || (pid == 4).then(|| "SYSTEM".to_string());

    // SAFETY: requesting limited query info on a numeric PID has no memory unsafety.
    let proc_handle = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(h) => OwnedHandle(h),
        Err(_) => return fallback_system(),
    };

    let mut raw_token = HANDLE::default();
    // SAFETY: `proc_handle.0` is an owned process handle and `raw_token` is a valid out pointer.
    if unsafe { OpenProcessToken(proc_handle.0, TOKEN_QUERY, &mut raw_token) }.is_err() {
        return fallback_system();
    }
    let token = OwnedHandle(raw_token);

    let mut needed = 0u32;
    // SAFETY: querying required buffer size with `None` buffer and valid `needed` out pointer.
    let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut needed) };
    if needed == 0 {
        return fallback_system();
    }

    // Use `u64` backing storage so `TOKEN_USER` is properly aligned on 64-bit Windows.
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    // SAFETY: `token.0` is valid, `buf` holds at least `needed` writable bytes, and `needed` is a
    // valid out pointer.
    if unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )
    }
    .is_err()
    {
        return fallback_system();
    }

    // SAFETY: `GetTokenInformation(TokenUser)` populated a `TOKEN_USER` header at the start of
    // `buf`, whose `User.Sid` points inside `buf`.
    let sid = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };

    let mut name_len = 0u32;
    let mut domain_len = 0u32;
    let mut use_kind = SID_NAME_USE::default();
    // SAFETY: sizing pass with `None` output buffers; `name_len`, `domain_len`, and `use_kind`
    // are valid stack out pointers, and `sid` points inside live `buf`.
    let _ = unsafe {
        LookupAccountSidW(
            None,
            sid,
            None,
            &mut name_len,
            None,
            &mut domain_len,
            &mut use_kind,
        )
    };
    if name_len == 0 {
        return fallback_system();
    }

    let mut name_buf = vec![0u16; name_len as usize];
    let mut domain_buf = vec![0u16; domain_len.max(1) as usize];
    // SAFETY: `name_buf` and `domain_buf` are allocated for `name_len` and `domain_len` UTF-16
    // code units respectively, and `sid` remains valid inside `buf`.
    let ok = unsafe {
        LookupAccountSidW(
            None,
            sid,
            Some(PWSTR(name_buf.as_mut_ptr())),
            &mut name_len,
            Some(PWSTR(domain_buf.as_mut_ptr())),
            &mut domain_len,
            &mut use_kind,
        )
    };
    if ok.is_err() {
        return fallback_system();
    }
    let end = name_buf
        .iter()
        .take(name_len as usize)
        .position(|&c| c == 0)
        .unwrap_or(name_len as usize);
    let name = String::from_utf16_lossy(&name_buf[..end]);
    if name.is_empty() {
        fallback_system()
    } else {
        Some(name)
    }
}

/// Detect the process architecture (`"x86"`, `"x64"`, `"ARM64"`, or `"ARM"`) via
/// `IsWow64Process2`.
pub fn process_arch(pid: u32) -> Option<&'static str> {
    if pid == 0 {
        return None;
    }
    // SAFETY: requesting limited query info on a numeric PID has no memory unsafety.
    let handle =
        OwnedHandle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let mut process_machine = IMAGE_FILE_MACHINE::default();
    let mut native_machine = IMAGE_FILE_MACHINE::default();
    // SAFETY: `handle.0` is a valid process handle and both machine pointers are valid out slots.
    unsafe { IsWow64Process2(handle.0, &mut process_machine, Some(&mut native_machine)) }.ok()?;

    if process_machine == IMAGE_FILE_MACHINE_UNKNOWN {
        match native_machine {
            IMAGE_FILE_MACHINE_AMD64 => Some("x64"),
            IMAGE_FILE_MACHINE_ARM64 => Some("ARM64"),
            IMAGE_FILE_MACHINE_I386 => Some("x86"),
            IMAGE_FILE_MACHINE_ARM => Some("ARM"),
            _ => None,
        }
    } else {
        match process_machine {
            IMAGE_FILE_MACHINE_I386 => Some("x86"),
            IMAGE_FILE_MACHINE_ARM => Some("ARM"),
            IMAGE_FILE_MACHINE_AMD64 => Some("x64"),
            IMAGE_FILE_MACHINE_ARM64 => Some("ARM64"),
            _ => None,
        }
    }
}

fn ver_query_translation(data: &[u32]) -> Option<(u16, u16)> {
    let sub_block = to_wide_null("\\VarFileInfo\\Translation");
    let mut ptr: *mut c_void = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: `data` is a populated version info block, `sub_block` is NUL-terminated UTF-16, and
    // `ptr` / `len` are valid stack out pointers.
    let ok = unsafe {
        VerQueryValueW(
            data.as_ptr().cast(),
            PCWSTR(sub_block.as_ptr()),
            &mut ptr,
            &mut len,
        )
    };
    if !ok.as_bool() || ptr.is_null() || len < 4 {
        return None;
    }
    // SAFETY: `VerQueryValueW` succeeded with `len >= 4` bytes pointing inside `data`.
    let pair = unsafe { std::slice::from_raw_parts(ptr.cast::<u16>(), 2) };
    Some((pair[0], pair[1]))
}

fn ver_query_string(data: &[u32], sub_block: &str) -> Option<String> {
    let sub_block_w = to_wide_null(sub_block);
    let mut ptr: *mut c_void = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: `data` is a populated version info block, `sub_block_w` is NUL-terminated UTF-16,
    // and `ptr` / `len` are valid stack out pointers.
    let ok = unsafe {
        VerQueryValueW(
            data.as_ptr().cast(),
            PCWSTR(sub_block_w.as_ptr()),
            &mut ptr,
            &mut len,
        )
    };
    if !ok.as_bool() || ptr.is_null() || len == 0 {
        return None;
    }
    // SAFETY: for string values, `VerQueryValueW` returns `len` UTF-16 code units inside `data`.
    let slice = unsafe { std::slice::from_raw_parts(ptr.cast::<u16>(), len as usize) };
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    Some(String::from_utf16_lossy(&slice[..end]))
}

/// Query whether EcoQoS (`PROCESS_POWER_THROTTLING_EXECUTION_SPEED`) is currently active on `pid`.
pub fn process_eco_qos(pid: u32) -> Option<bool> {
    if pid == 0 {
        return Some(false);
    }
    // SAFETY: requesting limited query info on a numeric PID has no memory unsafety.
    let handle =
        OwnedHandle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: 0,
        StateMask: 0,
    };
    // SAFETY: `handle.0` is valid and `state` has the exact documented size for
    // `ProcessPowerThrottling`.
    unsafe {
        GetProcessInformation(
            handle.0,
            ProcessPowerThrottling,
            (&mut state as *mut PROCESS_POWER_THROTTLING_STATE).cast(),
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    }
    .ok()?;
    let active = (state.ControlMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED) != 0
        && (state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED) != 0;
    Some(active)
}

/// Enable or disable Windows 11 EcoQoS (`Effizienzmodus`) on `pid`.
pub fn set_process_eco_qos(pid: u32, enabled: bool) -> io::Result<()> {
    // SAFETY: requesting `PROCESS_SET_INFORMATION` on a numeric PID has no memory unsafety.
    let handle = OwnedHandle(
        unsafe { OpenProcess(PROCESS_SET_INFORMATION, false, pid) }
            .map_err(|e| io::Error::other(e.to_string()))?,
    );
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if enabled {
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED
        } else {
            0
        },
    };
    // SAFETY: `handle.0` is opened with `PROCESS_SET_INFORMATION` and `state` outlives the call.
    unsafe {
        SetProcessInformation(
            handle.0,
            ProcessPowerThrottling,
            (&state as *const PROCESS_POWER_THROTTLING_STATE).cast(),
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    }
    .map_err(|e| io::Error::other(e.to_string()))
}

/// Set the scheduling priority class of `pid`.
pub fn set_process_priority(pid: u32, priority: ProcessPriority) -> io::Result<()> {
    // SAFETY: requesting `PROCESS_SET_INFORMATION` on a numeric PID has no memory unsafety.
    let handle = OwnedHandle(
        unsafe { OpenProcess(PROCESS_SET_INFORMATION, false, pid) }
            .map_err(|e| io::Error::other(e.to_string()))?,
    );
    let flag = match priority {
        ProcessPriority::Realtime => REALTIME_PRIORITY_CLASS,
        ProcessPriority::High => HIGH_PRIORITY_CLASS,
        ProcessPriority::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
        ProcessPriority::Normal => NORMAL_PRIORITY_CLASS,
        ProcessPriority::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
        ProcessPriority::Low => IDLE_PRIORITY_CLASS,
    };
    // SAFETY: `handle.0` is an owned process handle opened with `PROCESS_SET_INFORMATION`.
    unsafe { SetPriorityClass(handle.0, flag) }.map_err(|e| io::Error::other(e.to_string()))
}

/// Terminate the process with the given PID using exit code 1.
pub fn terminate_process(pid: u32) -> io::Result<()> {
    // SAFETY: requesting `PROCESS_TERMINATE` on a numeric PID has no memory unsafety.
    let handle = OwnedHandle(
        unsafe { OpenProcess(PROCESS_TERMINATE, false, pid) }
            .map_err(|e| io::Error::other(e.to_string()))?,
    );
    // SAFETY: `handle.0` is an owned process handle opened with `PROCESS_TERMINATE`.
    unsafe { TerminateProcess(handle.0, 1) }.map_err(|e| io::Error::other(e.to_string()))
}

/// Open Windows Explorer with `exe_path` selected.
pub fn open_file_location(exe_path: &str) -> io::Result<()> {
    Command::new("explorer.exe")
        .arg(format!("/select,{exe_path}"))
        .spawn()
        .map(|_| ())
}
