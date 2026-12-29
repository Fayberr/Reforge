//! Windows: read all processes with one system call, plus system summary and window state.

use std::collections::HashSet;
use std::io;

use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::{FILETIME, HWND, LPARAM};
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::SystemInformation::{
    GetSystemFirmwareTable, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX, RSMB,
};
use windows::Win32::System::Threading::{GetCurrentProcessId, GetSystemTimes};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
};
use windows::core::BOOL;

use crate::{CpuTimes, MemoryDetails, MemoryStatus, Process, Snapshot, parse_smbios_memory};

/// The process record the kernel returns for `SystemProcessInformation`. The `windows` crate only
/// has a truncated public version, so the full layout is spelled out here. Sizes are for 64-bit
/// Windows. Only the fields up to `other_transfer_count` are read; the per-thread records that
/// follow are skipped using `next_entry_offset`.
#[repr(C)]
struct RawProcess {
    next_entry_offset: u32,
    number_of_threads: u32,
    working_set_private_size: i64,
    hard_fault_count: u32,
    number_of_threads_high_watermark: u32,
    cycle_time: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name_length: u16,
    image_name_maximum_length: u16,
    image_name_buffer: *const u16,
    base_priority: i32,
    unique_process_id: usize,
    inherited_from_unique_process_id: usize,
    handle_count: u32,
    session_id: u32,
    unique_process_key: usize,
    peak_virtual_size: usize,
    virtual_size: usize,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_page_count: usize,
    read_operation_count: i64,
    write_operation_count: i64,
    other_operation_count: i64,
    read_transfer_count: i64,
    write_transfer_count: i64,
    other_transfer_count: i64,
}

/// 64-bit `SYSTEM_THREAD_INFORMATION` layout immediately following `RawProcess`.
#[repr(C)]
struct RawThread {
    kernel_time: i64,
    user_time: i64,
    create_time: i64,
    wait_time: u32,
    start_address: usize,
    client_id_unique_process: usize,
    client_id_unique_thread: usize,
    priority: i32,
    base_priority: i32,
    context_switches: u32,
    thread_state: u32,
    wait_reason: u32,
}

const KWAIT_STATE_WAITING: u32 = 5;
const KWAIT_REASON_SUSPENDED: u32 = 5;

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<RawProcess>() == 256);
#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<RawThread>() == 80);

const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;

/// Take a snapshot of every process. `buffer` is reused between calls so a refresh does not
/// allocate (it grows once to the size the system needs).
pub fn snapshot(buffer: &mut Vec<u8>) -> io::Result<Snapshot> {
    if buffer.len() < 1 << 20 {
        buffer.resize(1 << 20, 0);
    }
    let mut needed = 0u32;
    loop {
        // SAFETY: `buffer` is valid for `buffer.len()` bytes and `needed` is a valid out pointer.
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessInformation,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut needed,
            )
        };
        if status.0 == STATUS_INFO_LENGTH_MISMATCH {
            let new_len = (needed as usize + (64 << 10)).max(buffer.len() * 2);
            buffer.resize(new_len, 0);
            continue;
        }
        if status.0 < 0 {
            return Err(io::Error::other(format!(
                "NtQuerySystemInformation failed with status {:#x}",
                status.0
            )));
        }
        break;
    }
    // The clock is read right after the call, close to when the kernel filled the buffer.
    let taken_ticks = monotonic_ticks();
    let mut processes = Vec::with_capacity(256);
    let mut at = 0usize;
    loop {
        // SAFETY: the kernel wrote consecutive 8-byte aligned records into `buffer`; each starts
        // with the fixed part declared above, and `next_entry_offset` leads to the next (0 = last).
        let raw = unsafe { &*(buffer.as_ptr().add(at).cast::<RawProcess>()) };
        let name = if raw.image_name_length == 0 || raw.image_name_buffer.is_null() {
            if raw.unique_process_id == 0 {
                "System Idle Process".to_string()
            } else {
                String::new()
            }
        } else {
            // SAFETY: the name points into the same buffer, `image_name_length` bytes of UTF-16.
            let u = unsafe {
                std::slice::from_raw_parts(
                    raw.image_name_buffer,
                    raw.image_name_length as usize / 2,
                )
            };
            String::from_utf16_lossy(u)
        };
        let suspended = if raw.unique_process_id != 0 && raw.number_of_threads > 0 {
            let proc_size = std::mem::size_of::<RawProcess>();
            let thread_size = std::mem::size_of::<RawThread>();
            let threads_start = at.saturating_add(proc_size);
            let threads_len = (raw.number_of_threads as usize).saturating_mul(thread_size);
            let threads_end = threads_start.saturating_add(threads_len);
            let record_end = if raw.next_entry_offset == 0 {
                buffer.len()
            } else {
                at.saturating_add(raw.next_entry_offset as usize)
                    .min(buffer.len())
            };
            if threads_end <= record_end {
                let mut all_suspended = true;
                for ti in 0..raw.number_of_threads as usize {
                    let offset = threads_start + ti * thread_size;
                    // SAFETY: `offset + thread_size <= record_end <= buffer.len()`, and on 64-bit
                    // Windows `SYSTEM_THREAD_INFORMATION` follows `RawProcess` at 8-byte alignment.
                    let t = unsafe { &*(buffer.as_ptr().add(offset).cast::<RawThread>()) };
                    if t.thread_state != KWAIT_STATE_WAITING
                        || t.wait_reason != KWAIT_REASON_SUSPENDED
                    {
                        all_suspended = false;
                        break;
                    }
                }
                all_suspended
            } else {
                false
            }
        } else {
            false
        };
        processes.push(Process {
            pid: raw.unique_process_id as u32,
            parent_pid: raw.inherited_from_unique_process_id as u32,
            name,
            threads: raw.number_of_threads,
            handles: raw.handle_count,
            session: raw.session_id,
            cpu_ticks: (raw.user_time.max(0) + raw.kernel_time.max(0)) as u64,
            working_set: raw.working_set_size as u64,
            working_set_private: raw.working_set_private_size.max(0) as u64,
            private_bytes: raw.private_page_count as u64,
            created: raw.create_time.max(0) as u64,
            io_read_bytes: raw.read_transfer_count.max(0) as u64,
            io_write_bytes: raw.write_transfer_count.max(0) as u64,
            suspended,
        });
        if raw.next_entry_offset == 0 {
            break;
        }
        at += raw.next_entry_offset as usize;
    }
    Ok(Snapshot {
        taken_ticks,
        processes,
    })
}

fn filetime_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

/// Read cumulative system-wide CPU times (in 100 ns ticks).
pub fn cpu_times() -> io::Result<CpuTimes> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: all three out pointers point to initialized stack `FILETIME` values.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }
        .map_err(|e| io::Error::other(e.to_string()))?;
    Ok(CpuTimes {
        idle: filetime_to_u64(idle),
        kernel: filetime_to_u64(kernel),
        user: filetime_to_u64(user),
    })
}

/// Read system-wide physical memory status.
pub fn memory_status() -> io::Result<MemoryStatus> {
    let mut ms = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `ms` is valid with `dwLength` initialized to its exact size.
    unsafe { GlobalMemoryStatusEx(&mut ms) }.map_err(|e| io::Error::other(e.to_string()))?;
    let total_phys = ms.ullTotalPhys;
    let avail_phys = ms.ullAvailPhys;
    Ok(MemoryStatus {
        total_phys,
        avail_phys,
        used_phys: total_phys.saturating_sub(avail_phys),
        load_percent: ms.dwMemoryLoad,
    })
}

/// Read extended performance memory counters (`GetPerformanceInfo`) and SMBIOS Type 17 hardware
/// specs (`GetSystemFirmwareTable(RSMB)`). Firmware metadata is queried once and cached.
pub fn memory_details(mem: &MemoryStatus) -> MemoryDetails {
    use std::sync::OnceLock;
    static SMBIOS: OnceLock<crate::SmbiosMemoryInfo> = OnceLock::new();

    let smbios = SMBIOS.get_or_init(|| {
        // SAFETY: sizing query with `None` buffer.
        let size = unsafe { GetSystemFirmwareTable(RSMB, 0, None) };
        if size <= 8 || size > 4 * 1024 * 1024 {
            return crate::SmbiosMemoryInfo::default();
        }
        let mut buf = vec![0u8; size as usize];
        // SAFETY: `buf` is exclusively owned and sized to the firmware table length.
        let got = unsafe { GetSystemFirmwareTable(RSMB, 0, Some(&mut buf)) };
        if got <= 8 {
            return crate::SmbiosMemoryInfo::default();
        }
        let end = (got as usize).min(buf.len());
        parse_smbios_memory(&buf[8..end])
    });

    let mut pi = PERFORMANCE_INFORMATION {
        cb: std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32,
        ..Default::default()
    };
    let (committed_bytes, commit_limit_bytes, cached_bytes, paged_pool_bytes, non_paged_pool_bytes) =
        // SAFETY: `pi.cb` is initialized to the exact struct size.
        if unsafe { GetPerformanceInfo(&mut pi, pi.cb) }.is_ok() {
            let page = pi.PageSize as u64;
            (
                (pi.CommitTotal as u64).saturating_mul(page),
                (pi.CommitLimit as u64).saturating_mul(page),
                (pi.SystemCache as u64).saturating_mul(page),
                (pi.KernelPaged as u64).saturating_mul(page),
                (pi.KernelNonpaged as u64).saturating_mul(page),
            )
        } else {
            (0, 0, 0, 0, 0)
        };

    let hardware_reserved_bytes = smbios.installed_bytes.saturating_sub(mem.total_phys);

    MemoryDetails {
        committed_bytes,
        commit_limit_bytes,
        cached_bytes,
        paged_pool_bytes,
        non_paged_pool_bytes,
        compressed_bytes: 0,
        speed_mt_s: smbios.speed_mt_s,
        slots_used: (smbios.slots_total > 0).then_some(smbios.slots_used),
        slots_total: (smbios.slots_total > 0).then_some(smbios.slots_total),
        form_factor: smbios.form_factor.clone(),
        mem_type: smbios.mem_type.clone(),
        installed_bytes: smbios.installed_bytes,
        hardware_reserved_bytes,
    }
}

/// System uptime in whole seconds since boot.
pub fn uptime_secs() -> u64 {
    // SAFETY: `GetTickCount64` takes no parameters and has no preconditions.
    unsafe { GetTickCount64() / 1000 }
}

/// Collect PIDs that own at least one visible top-level window with a non-empty title.
pub fn windowed_pids() -> HashSet<u32> {
    let mut pids: HashSet<u32> = HashSet::new();
    // SAFETY: `pids` outlives the synchronous `EnumWindows` call and is only mutated by the
    // callback running on this same thread.
    unsafe {
        let _ = EnumWindows(
            Some(enum_window_proc),
            LPARAM((&mut pids as *mut HashSet<u32>) as isize),
        );
    }
    pids
}

unsafe extern "system" fn enum_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `hwnd` is supplied by `EnumWindows` for the duration of the callback; querying
    // visibility, title length, and owning PID does not retain `hwnd`.
    if unsafe { IsWindowVisible(hwnd).as_bool() } {
        let mut pid = 0u32;
        // SAFETY: `hwnd` is valid during enumeration and `pid` is a valid stack out pointer.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        // Another process's title is read from what Windows holds. Asking a window of this process
        // sends it a message and waits for the answer, which never comes while its thread is
        // waiting for this one (Task Manager froze on close that way).
        // SAFETY: no preconditions, and `hwnd` is valid during enumeration.
        let titled =
            pid == unsafe { GetCurrentProcessId() } || unsafe { GetWindowTextLengthW(hwnd) } > 0;
        if pid != 0 && titled {
            // SAFETY: `lparam` was created from `&mut pids` in `windowed_pids` and is exclusively
            // accessed on this thread during synchronous `EnumWindows`.
            let pids = unsafe { &mut *(lparam.0 as *mut HashSet<u32>) };
            pids.insert(pid);
        }
    }
    BOOL(1)
}

/// A monotonic clock in 100 ns ticks (QueryPerformanceCounter scaled), the same for all snapshots.
fn monotonic_ticks() -> u64 {
    use std::sync::OnceLock;
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    let start = START.get_or_init(std::time::Instant::now);
    (start.elapsed().as_nanos() / 100) as u64
}

/// The same list through the older ToolHelp API, for comparison in benchmarks only.
pub fn snapshot_toolhelp() -> io::Result<usize> {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32NextW, TH32CS_SNAPPROCESS,
        },
    };
    // SAFETY: plain ToolHelp enumeration; the handle is closed before returning.
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
            .map_err(|e| io::Error::other(e.to_string()))?;
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut n = 0;
        if windows::Win32::System::Diagnostics::ToolHelp::Process32FirstW(h, &mut e).is_ok() {
            n += 1;
            while Process32NextW(h, &mut e).is_ok() {
                n += 1;
            }
        }
        let _ = CloseHandle(h);
        Ok(n)
    }
}
