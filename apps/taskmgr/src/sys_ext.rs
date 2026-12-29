//! Windows-only system helpers specific to Reforge Task Manager.
//!
//! Uses lightweight dynamic DLL lookups (`kernel32.dll`, `secur32.dll`, `pdh.dll`) and
//! `ShellExecuteW` so `apps/taskmgr` stays decoupled from workspace crate edits. Every `unsafe`
//! block carries a `// SAFETY:` comment and every lookup fails gracefully when unavailable.

use std::ffi::{CString, c_void};
use std::sync::OnceLock;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;

use crate::state::{CpuHwInfo, GpuMemInfo, online_search_url};

const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const PROCESS_SET_INFORMATION: u32 = 0x0200;
const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
const PF_VIRT_FIRMWARE_ENABLED: u32 = 21;

type Handle = *mut c_void;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> Handle;
    fn LoadLibraryW(lp_lib_file_name: *const u16) -> Handle;
    fn GetProcAddress(h_module: Handle, lp_proc_name: *const u8) -> *mut c_void;
    fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> Handle;
    fn CloseHandle(h_object: Handle) -> i32;
    fn GetProcessAffinityMask(
        h_process: Handle,
        lp_process_affinity_mask: *mut usize,
        lp_system_affinity_mask: *mut usize,
    ) -> i32;
    fn SetProcessAffinityMask(h_process: Handle, dw_process_affinity_mask: usize) -> i32;
    fn IsProcessorFeaturePresent(processor_feature: u32) -> i32;
    fn GetLogicalProcessorInformation(buffer: *mut c_void, return_length: *mut u32) -> i32;
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn load_proc(dll: &str, name: &str) -> Option<*mut c_void> {
    let wdll = to_wide_null(dll);
    let cname = CString::new(name).ok()?;
    // SAFETY: both strings are null-terminated; returned module handle is process-lifetime or
    // shared DLL ref and `GetProcAddress` only reads the symbol table.
    unsafe {
        let mut hmod = GetModuleHandleW(wdll.as_ptr());
        if hmod.is_null() {
            hmod = LoadLibraryW(wdll.as_ptr());
        }
        if hmod.is_null() {
            return None;
        }
        let ptr = GetProcAddress(hmod, cname.as_ptr().cast::<u8>());
        (!ptr.is_null()).then_some(ptr)
    }
}

/// Returns `true` when `pid` belongs to a packaged UWP/MSIX app via `GetPackageFullName`.
pub fn is_packaged_app(pid: u32) -> bool {
    type GetPackageFullNameFn = unsafe extern "system" fn(Handle, *mut u32, *mut u16) -> i32;
    static FN: OnceLock<Option<usize>> = OnceLock::new();

    if pid == 0 || pid == 4 {
        return false;
    }
    let Some(addr) =
        *FN.get_or_init(|| load_proc("kernel32.dll", "GetPackageFullName").map(|p| p as usize))
    else {
        return false;
    };
    // SAFETY: `addr` was returned by `GetProcAddress(kernel32, "GetPackageFullName")` with the
    // documented Win32 signature `LONG (HANDLE, UINT32*, PWSTR)`.
    let get_pkg: GetPackageFullNameFn = unsafe { std::mem::transmute(addr) };

    // SAFETY: opens a process handle for read-only metadata query and closes it before returning.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut len: u32 = 0;
        let rc = get_pkg(h, &mut len, std::ptr::null_mut());
        let _ = CloseHandle(h);
        rc == ERROR_INSUFFICIENT_BUFFER || (rc == 0 && len > 0)
    }
}

/// Query the current user's UPN (e.g. `user@example.com`) or display name from `secur32.dll`.
pub fn current_user_display_name() -> Option<String> {
    type GetUserNameExWFn = unsafe extern "system" fn(i32, *mut u16, *mut u32) -> u8;
    const NAME_USER_PRINCIPAL: i32 = 8;
    const NAME_DISPLAY: i32 = 3;

    let addr = load_proc("secur32.dll", "GetUserNameExW")?;
    // SAFETY: `addr` was resolved from `secur32.dll` for `GetUserNameExW(EXTENDED_NAME_FORMAT,
    // LPWSTR, PULONG) -> BOOLEAN`.
    let get_name: GetUserNameExWFn = unsafe { std::mem::transmute(addr) };

    for format in [NAME_USER_PRINCIPAL, NAME_DISPLAY] {
        let mut buf = vec![0u16; 256];
        let mut size: u32 = buf.len() as u32;
        // SAFETY: `buf` is valid for `size` UTF-16 code units; on success `size` is the length
        // written excluding the trailing NUL terminator.
        let ok = unsafe { get_name(format, buf.as_mut_ptr(), &mut size) };
        if ok != 0 && size > 0 {
            let n = (size as usize).min(buf.len());
            let s = String::from_utf16_lossy(&buf[..n])
                .trim_matches('\0')
                .trim()
                .to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}

/// Read `(process_mask, system_mask)` for `pid` using `GetProcessAffinityMask`.
pub fn get_process_affinity_mask(pid: u32) -> Result<(usize, usize), String> {
    // SAFETY: opens process handle for query only, writes two initialized stack `usize`s, and
    // always closes the handle.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return Err("Zugriff verweigert".to_string());
        }
        let mut proc_mask: usize = 0;
        let mut sys_mask: usize = 0;
        let ok = GetProcessAffinityMask(h, &mut proc_mask, &mut sys_mask);
        let _ = CloseHandle(h);
        if ok == 0 {
            Err("Zugeh\u{00F6}rigkeit konnte nicht gelesen werden".to_string())
        } else {
            Ok((proc_mask, sys_mask))
        }
    }
}

/// Update processor affinity mask for `pid` using `SetProcessAffinityMask`.
pub fn set_process_affinity_mask(pid: u32, mask: usize) -> Result<(), String> {
    if mask == 0 {
        return Err("Mindestens ein Prozessor muss aktiv sein".to_string());
    }
    // SAFETY: opens process handle with `PROCESS_SET_INFORMATION`, invokes
    // `SetProcessAffinityMask`, and closes the handle before returning.
    unsafe {
        let h = OpenProcess(
            PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        );
        if h.is_null() {
            return Err("Zugriff verweigert".to_string());
        }
        let ok = SetProcessAffinityMask(h, mask);
        let _ = CloseHandle(h);
        if ok == 0 {
            Err("Zugeh\u{00F6}rigkeit konnte nicht gesetzt werden".to_string())
        } else {
            Ok(())
        }
    }
}

/// Query physical core count, logical processor count, and firmware virtualization state.
pub fn query_cpu_hw_info(fallback_logical: u32) -> CpuHwInfo {
    #[repr(C)]
    struct SysLogicalProcInfo {
        processor_mask: usize,
        relationship: i32,
        _rest: [u64; 2],
    }
    const RELATION_PROCESSOR_CORE: i32 = 0;

    // SAFETY: `IsProcessorFeaturePresent` takes a constant feature ID and has no pointers.
    let virtualization = unsafe { IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED) != 0 };

    let mut physical = 0u32;
    let mut logical = 0u32;
    let mut bytes: u32 = 0;
    // SAFETY: two-pass Win32 `GetLogicalProcessorInformation` call into a properly aligned buffer.
    unsafe {
        let _ = GetLogicalProcessorInformation(std::ptr::null_mut(), &mut bytes);
        if bytes > 0 {
            let elem = std::mem::size_of::<SysLogicalProcInfo>();
            let mut raw = vec![0u64; (bytes as usize).div_ceil(8)];
            if GetLogicalProcessorInformation(raw.as_mut_ptr().cast::<c_void>(), &mut bytes) != 0 {
                let count = bytes as usize / elem;
                let ptr = raw.as_ptr().cast::<SysLogicalProcInfo>();
                for i in 0..count {
                    let entry = &*ptr.add(i);
                    if entry.relationship == RELATION_PROCESSOR_CORE {
                        physical += 1;
                        logical += entry.processor_mask.count_ones();
                    }
                }
            }
        }
    }

    CpuHwInfo {
        physical_cores: physical.max(1),
        logical_cores: if logical > 0 {
            logical
        } else {
            fallback_logical.max(1)
        },
        virtualization,
    }
}

/// Open a web search for `query` in the user's default browser.
pub fn open_online_search(query: &str) -> Result<(), String> {
    let url = online_search_url(query);
    let verb = to_wide_null("open");
    let target = to_wide_null(&url);
    // SAFETY: both strings are NUL-terminated and live across the `ShellExecuteW` call.
    let rc = unsafe {
        ShellExecuteW(
            Some(HWND::default()),
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (rc.0 as isize) <= 32 {
        Err(format!(
            "Suche nicht ge\u{00F6}ffnet (Code {})",
            rc.0 as isize
        ))
    } else {
        Ok(())
    }
}

/// Live GPU memory usage collector backed by PDH `\GPU Adapter Memory(*)` counters.
pub struct GpuMemCollector {
    query: Handle,
    ded_counter: Handle,
    shr_counter: Handle,
    pdh_collect: Option<unsafe extern "system" fn(Handle) -> i32>,
    pdh_get_array:
        Option<unsafe extern "system" fn(Handle, u32, *mut u32, *mut u32, *mut c_void) -> i32>,
    pdh_close: Option<unsafe extern "system" fn(Handle) -> i32>,
}

// SAFETY: PDH query handles are owned exclusively by the single background sampler thread.
unsafe impl Send for GpuMemCollector {}

#[repr(C)]
struct PdhFmtCounterValueItemW {
    sz_name: *mut u16,
    fmt_value_status: u32,
    _pad: u32,
    large_value: i64,
}

impl GpuMemCollector {
    pub fn new() -> Self {
        type PdhOpenQueryWFn = unsafe extern "system" fn(*const u16, usize, *mut Handle) -> i32;
        type PdhAddCounterWFn =
            unsafe extern "system" fn(Handle, *const u16, usize, *mut Handle) -> i32;
        type PdhCollectFn = unsafe extern "system" fn(Handle) -> i32;
        type PdhGetArrayFn =
            unsafe extern "system" fn(Handle, u32, *mut u32, *mut u32, *mut c_void) -> i32;
        type PdhCloseFn = unsafe extern "system" fn(Handle) -> i32;

        let empty = Self {
            query: std::ptr::null_mut(),
            ded_counter: std::ptr::null_mut(),
            shr_counter: std::ptr::null_mut(),
            pdh_collect: None,
            pdh_get_array: None,
            pdh_close: None,
        };

        let (Some(p_open), Some(p_add), Some(p_collect), Some(p_get), Some(p_close)) = (
            load_proc("pdh.dll", "PdhOpenQueryW"),
            load_proc("pdh.dll", "PdhAddEnglishCounterW"),
            load_proc("pdh.dll", "PdhCollectQueryData"),
            load_proc("pdh.dll", "PdhGetFormattedCounterArrayW"),
            load_proc("pdh.dll", "PdhCloseQuery"),
        ) else {
            return empty;
        };

        // SAFETY: function pointers come from `pdh.dll` with their documented Win32 signatures.
        unsafe {
            let open_q: PdhOpenQueryWFn = std::mem::transmute(p_open);
            let add_c: PdhAddCounterWFn = std::mem::transmute(p_add);
            let collect: PdhCollectFn = std::mem::transmute(p_collect);
            let get_arr: PdhGetArrayFn = std::mem::transmute(p_get);
            let close_q: PdhCloseFn = std::mem::transmute(p_close);

            let mut query: Handle = std::ptr::null_mut();
            if open_q(std::ptr::null(), 0, &mut query) != 0 || query.is_null() {
                return empty;
            }
            let ded_path = to_wide_null(r"\GPU Adapter Memory(*)\Dedicated Usage");
            let shr_path = to_wide_null(r"\GPU Adapter Memory(*)\Shared Usage");
            let mut ded_c: Handle = std::ptr::null_mut();
            let mut shr_c: Handle = std::ptr::null_mut();
            let _ = add_c(query, ded_path.as_ptr(), 0, &mut ded_c);
            let _ = add_c(query, shr_path.as_ptr(), 0, &mut shr_c);
            let _ = collect(query);

            Self {
                query,
                ded_counter: ded_c,
                shr_counter: shr_c,
                pdh_collect: Some(collect),
                pdh_get_array: Some(get_arr),
                pdh_close: Some(close_q),
            }
        }
    }

    fn read_sum_bytes(&self, counter: Handle) -> u64 {
        const PDH_FMT_LARGE: u32 = 0x0000_0400;
        const PDH_MORE_DATA: i32 = 0x8000_07D2u32 as i32;
        if counter.is_null() {
            return 0;
        }
        let Some(get_arr) = self.pdh_get_array else {
            return 0;
        };
        // SAFETY: standard two-pass PDH counter array fetch into an aligned buffer.
        unsafe {
            let mut buf_size: u32 = 0;
            let mut count: u32 = 0;
            let rc = get_arr(
                counter,
                PDH_FMT_LARGE,
                &mut buf_size,
                &mut count,
                std::ptr::null_mut(),
            );
            if rc != PDH_MORE_DATA || buf_size == 0 {
                return 0;
            }
            let mut raw = vec![0u64; (buf_size as usize).div_ceil(8)];
            let rc2 = get_arr(
                counter,
                PDH_FMT_LARGE,
                &mut buf_size,
                &mut count,
                raw.as_mut_ptr().cast::<c_void>(),
            );
            if rc2 != 0 || count == 0 {
                return 0;
            }
            let items = std::slice::from_raw_parts(
                raw.as_ptr().cast::<PdhFmtCounterValueItemW>(),
                count as usize,
            );
            let mut best = 0u64;
            for item in items {
                if item.fmt_value_status <= 1 && item.large_value > 0 {
                    // Use max adapter reading so multi-LUID virtual adapters don't double count.
                    best = best.max(item.large_value as u64);
                }
            }
            best
        }
    }

    pub fn sample(&self) -> Option<GpuMemInfo> {
        if self.query.is_null() {
            return None;
        }
        let collect = self.pdh_collect?;
        // SAFETY: collects our live PDH query handle.
        if unsafe { collect(self.query) } != 0 {
            return None;
        }
        let dedicated_used_bytes = self.read_sum_bytes(self.ded_counter);
        let shared_used_bytes = self.read_sum_bytes(self.shr_counter);
        if dedicated_used_bytes == 0 && shared_used_bytes == 0 {
            return None;
        }
        Some(GpuMemInfo {
            dedicated_used_bytes,
            shared_used_bytes,
        })
    }
}

impl Drop for GpuMemCollector {
    fn drop(&mut self) {
        if !self.query.is_null()
            && let Some(close) = self.pdh_close
        {
            // SAFETY: closes our own PDH query handle once on drop.
            unsafe {
                let _ = close(self.query);
            }
            self.query = std::ptr::null_mut();
        }
    }
}
