//! Per-process GPU, system disk, and system network performance counters.
//!
//! The summary types and instance-name parser are portable and tested on any host. On Windows,
//! `PerfCollector` owns a persistent PDH query (GPU Engine + PhysicalDisk), tracks cumulative
//! `GetIfTable2` octets for active hardware network adapters, and reads the primary DXGI adapter
//! name once.

use std::collections::HashMap;
use std::time::Instant;

/// GPU utilization summary for one sample.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuSummary {
    /// Total GPU utilization percentage, clamped to `0.0..=100.0`.
    pub total_percent: f32,
    /// Per-PID GPU utilization percentage, each clamped to `0.0..=100.0`.
    pub per_pid: HashMap<u32, f32>,
    /// Primary GPU adapter description (or `"GPU 0"` if unavailable).
    pub adapter_name: String,
    /// Live GPU core temperature in degrees Celsius (via NVML when available).
    pub temperature_c: Option<u32>,
}

/// System-wide network throughput summary for one sample.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetSummary {
    /// Combined receive + send throughput in bytes per second.
    pub bytes_per_sec: f64,
    /// Receive throughput in bytes per second.
    pub recv_bytes_per_sec: f64,
    /// Send throughput in bytes per second.
    pub send_bytes_per_sec: f64,
    /// Primary active adapter description or alias.
    pub adapter_name: String,
    /// Per-PID TCP throughput in bytes per second (empty when unavailable or non-elevated).
    pub per_pid: HashMap<u32, f64>,
}

/// System-wide physical disk summary for one sample.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DiskSummary {
    /// Active time percentage across `_Total`, clamped to `0.0..=100.0`.
    pub busy_percent: f32,
    /// Total read + write throughput in bytes per second.
    pub bytes_per_sec: f64,
}

/// Metrics for one individual physical disk (e.g. `Datenträger 0 (C:)`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiskInstance {
    /// Raw PDH instance name (e.g. `"0 C:"`, `"1 X:"`).
    pub instance: String,
    /// Localized display label (e.g. `"Datenträger 0 (C:)"`).
    pub label: String,
    /// Drive technology subtitle (e.g. `"SSD (NVMe)"`, `"SSD"`, `"HDD"`, `"Datenträger"`).
    pub kind: String,
    /// Active time percentage, clamped to `0.0..=100.0`.
    pub busy_percent: f32,
    /// Combined read + write throughput in bytes per second.
    pub bytes_per_sec: f64,
}

/// Combined sample returned by `PerfCollector::sample`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PerfSample {
    pub gpu: GpuSummary,
    pub net: NetSummary,
    pub disk: DiskSummary,
    pub disks: Vec<DiskInstance>,
    pub cpu_ghz: Option<f32>,
}

/// Parse a PDH `\PhysicalDisk(*)` instance name into `(disk_index, display_label)`.
/// Skips `"_Total"` and malformed names.
pub fn parse_disk_instance_label(instance: &str) -> Option<(u32, String)> {
    let trimmed = instance.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("_Total") {
        return None;
    }
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let idx: u32 = parts.next()?.parse().ok()?;
    let drives = parts.next().unwrap_or("").trim();
    let label = if drives.is_empty() {
        format!("Datentr\u{00E4}ger {idx}")
    } else {
        format!("Datentr\u{00E4}ger {idx} ({drives})")
    };
    Some((idx, label))
}

/// Parse the numeric PID from a PDH GPU Engine instance name such as
/// `"pid_1234_luid_0x00000000_0x00012A34_phys_0_eng_0_engtype_3D"`.
pub fn parse_gpu_engine_pid(instance: &str) -> Option<u32> {
    let trimmed = instance.trim();
    if trimmed.len() < 5 {
        return None;
    }
    let prefix = trimmed.get(..4)?;
    if !prefix.eq_ignore_ascii_case("pid_") {
        return None;
    }
    let rest = &trimmed[4..];
    let digits_end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    if digits_end == 0 {
        return None;
    }
    rest[..digits_end].parse::<u32>().ok()
}

/// Compute `(total_bps, recv_bps, send_bps)` between two cumulative byte readings.
pub fn compute_net_delta(
    prev: Option<(u64, u64, Instant)>,
    now_in: u64,
    now_out: u64,
    now: Instant,
) -> (f64, f64, f64) {
    let Some((prev_in, prev_out, prev_time)) = prev else {
        return (0.0, 0.0, 0.0);
    };
    let dt = now.saturating_duration_since(prev_time).as_secs_f64();
    if dt <= 0.0 || !dt.is_finite() {
        return (0.0, 0.0, 0.0);
    }
    let recv = now_in.saturating_sub(prev_in) as f64 / dt;
    let send = now_out.saturating_sub(prev_out) as f64 / dt;
    (recv + send, recv, send)
}

#[cfg(windows)]
mod win_impl {
    use std::collections::HashMap;
    use std::time::Instant;

    use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, FreeLibrary, HMODULE};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
    };
    use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::DeviceIoControl;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Performance::{
        PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE,
        PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
        PdhGetFormattedCounterValue, PdhOpenQueryW,
    };
    use windows::Win32::System::Power::{CallNtPowerInformation, ProcessorInformation};
    use windows::core::{PCSTR, PCWSTR};

    use super::{
        DiskInstance, DiskSummary, GpuSummary, NetSummary, PerfSample, compute_net_delta,
        parse_disk_instance_label, parse_gpu_engine_pid,
    };
    use crate::net_procs::PerProcNetCollector;

    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
    const IF_FLAG_HARDWARE: u8 = 0x01;
    const IF_FLAG_FILTER: u8 = 0x02;

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn wide_array_to_string(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end]).trim().to_string()
    }

    struct OwnedMibTable(*mut MIB_IF_TABLE2);

    impl Drop for OwnedMibTable {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was allocated by `GetIfTable2` and must be released once via
                // `FreeMibTable`.
                unsafe {
                    FreeMibTable(self.0.cast());
                }
            }
        }
    }

    fn query_primary_gpu_name() -> String {
        // SAFETY: `CreateDXGIFactory1` creates a COM interface with no extra preconditions.
        let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
            return "GPU 0".to_string();
        };
        let mut fallback: Option<String> = None;
        for idx in 0..8u32 {
            // SAFETY: `factory` is a valid `IDXGIFactory1` interface.
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(idx) }) else {
                break;
            };
            // SAFETY: `adapter` is a valid `IDXGIAdapter1` interface.
            let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            let name = wide_array_to_string(&desc.Description);
            if name.is_empty() {
                continue;
            }
            let is_software = (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0;
            if !is_software {
                return name;
            }
            if fallback.is_none() {
                fallback = Some(name);
            }
        }
        fallback.unwrap_or_else(|| "GPU 0".to_string())
    }

    fn try_add_counter(query: PDH_HQUERY, path: &str) -> Option<PDH_HCOUNTER> {
        let path_w = to_wide_null(path);
        let mut counter = PDH_HCOUNTER::default();
        // SAFETY: `query` is an open PDH query, `path_w` is NUL-terminated UTF-16, and `counter`
        // is a valid stack out pointer.
        let status =
            unsafe { PdhAddEnglishCounterW(query, PCWSTR(path_w.as_ptr()), 0, &mut counter) };
        if status == ERROR_SUCCESS.0 {
            Some(counter)
        } else {
            None
        }
    }

    fn read_scalar_double(counter: PDH_HCOUNTER) -> Option<f64> {
        let mut value = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: `counter` is a valid handle belonging to the open query and `value` is a valid
        // stack out slot.
        let status =
            unsafe { PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, None, &mut value) };
        if status != ERROR_SUCCESS.0 {
            return None;
        }
        if value.CStatus != PDH_CSTATUS_VALID_DATA && value.CStatus != PDH_CSTATUS_NEW_DATA {
            return None;
        }
        // SAFETY: `PDH_FMT_DOUBLE` instructs PDH to populate `doubleValue`.
        let v = unsafe { value.Anonymous.doubleValue };
        if v.is_finite() { Some(v) } else { None }
    }

    fn read_network_octets() -> (u64, u64, String) {
        let mut table_ptr: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        // SAFETY: `table_ptr` is a valid out pointer populated by `GetIfTable2`.
        if unsafe { GetIfTable2(&mut table_ptr) } != ERROR_SUCCESS || table_ptr.is_null() {
            return (0, 0, String::new());
        }
        let table = OwnedMibTable(table_ptr);
        // SAFETY: `table.0` points to a valid `MIB_IF_TABLE2` header followed by `NumEntries`
        // contiguous `MIB_IF_ROW2` elements.
        let rows = unsafe {
            let count = (*table.0).NumEntries as usize;
            std::slice::from_raw_parts((*table.0).Table.as_ptr(), count)
        };

        let mut total_in = 0u64;
        let mut total_out = 0u64;
        let mut best_speed = 0u64;
        let mut adapter_name = String::new();

        for row in rows {
            if row.OperStatus != IfOperStatusUp || row.Type == IF_TYPE_SOFTWARE_LOOPBACK {
                continue;
            }
            let flags = row.InterfaceAndOperStatusFlags._bitfield;
            if (flags & IF_FLAG_HARDWARE) == 0 || (flags & IF_FLAG_FILTER) != 0 {
                continue;
            }
            total_in = total_in.saturating_add(row.InOctets);
            total_out = total_out.saturating_add(row.OutOctets);
            let speed = row.ReceiveLinkSpeed.max(row.TransmitLinkSpeed);
            if adapter_name.is_empty() || speed > best_speed {
                let desc = wide_array_to_string(&row.Description);
                let chosen = if desc.is_empty() {
                    wide_array_to_string(&row.Alias)
                } else {
                    desc
                };
                if !chosen.is_empty() {
                    adapter_name = chosen;
                    best_speed = speed;
                }
            }
        }
        (total_in, total_out, adapter_name)
    }

    /// Optional NVML handle loaded dynamically at runtime for GPU core temperature readings.
    struct NvmlTemp {
        module: HMODULE,
        device: *mut std::ffi::c_void,
        get_temp: unsafe extern "C" fn(*mut std::ffi::c_void, u32, *mut u32) -> i32,
        shutdown: Option<unsafe extern "C" fn() -> i32>,
    }

    // SAFETY: NVML device handles and function pointers are safe to query from any thread on the
    // owning collector.
    unsafe impl Send for NvmlTemp {}

    impl Drop for NvmlTemp {
        fn drop(&mut self) {
            if let Some(shutdown) = self.shutdown {
                // SAFETY: matches the successful `nvmlInit_v2` call performed in `NvmlTemp::open`.
                unsafe {
                    let _ = shutdown();
                }
            }
            if !self.module.is_invalid() {
                // SAFETY: `self.module` was returned by `LoadLibraryW` and is freed once.
                unsafe {
                    let _ = FreeLibrary(self.module);
                }
            }
        }
    }

    impl NvmlTemp {
        fn open() -> Option<Self> {
            type InitFn = unsafe extern "C" fn() -> i32;
            type GetHandleFn = unsafe extern "C" fn(u32, *mut *mut std::ffi::c_void) -> i32;
            type GetTempFn = unsafe extern "C" fn(*mut std::ffi::c_void, u32, *mut u32) -> i32;
            type ShutdownFn = unsafe extern "C" fn() -> i32;

            let candidates = ["nvml.dll", r"C:\Windows\System32\nvml.dll"];
            let mut loaded = None;
            for name in candidates {
                let w = to_wide_null(name);
                // SAFETY: `w` is NUL-terminated UTF-16.
                if let Ok(m) = unsafe { LoadLibraryW(PCWSTR(w.as_ptr())) } {
                    loaded = Some(m);
                    break;
                }
            }
            let module = loaded?;
            let get_proc = |sym: &[u8]| {
                // SAFETY: `module` is live and `sym` is a NUL-terminated ASCII symbol name.
                unsafe { GetProcAddress(module, PCSTR(sym.as_ptr())) }
            };
            let (Some(init_p), Some(handle_p), Some(temp_p)) = (
                get_proc(b"nvmlInit_v2\0"),
                get_proc(b"nvmlDeviceGetHandleByIndex_v2\0"),
                get_proc(b"nvmlDeviceGetTemperature\0"),
            ) else {
                // SAFETY: `module` was returned by `LoadLibraryW` above.
                unsafe {
                    let _ = FreeLibrary(module);
                }
                return None;
            };
            let shutdown_p = get_proc(b"nvmlShutdown\0");
            type FarProc = unsafe extern "system" fn() -> isize;
            // SAFETY: symbol names match the documented NVML C API signatures on x64 Windows.
            let (init_fn, get_handle, get_temp, shutdown) = unsafe {
                (
                    std::mem::transmute::<FarProc, InitFn>(init_p),
                    std::mem::transmute::<FarProc, GetHandleFn>(handle_p),
                    std::mem::transmute::<FarProc, GetTempFn>(temp_p),
                    shutdown_p.map(|p| std::mem::transmute::<FarProc, ShutdownFn>(p)),
                )
            };
            // SAFETY: calling `nvmlInit_v2` with no arguments per NVML specification.
            if unsafe { init_fn() } != 0 {
                // SAFETY: `module` was returned by `LoadLibraryW`.
                unsafe {
                    let _ = FreeLibrary(module);
                }
                return None;
            }
            let mut device: *mut std::ffi::c_void = std::ptr::null_mut();
            // SAFETY: `device` is a valid out pointer for adapter index 0.
            if unsafe { get_handle(0, &mut device) } != 0 || device.is_null() {
                if let Some(sd) = shutdown {
                    // SAFETY: balances successful `nvmlInit_v2`.
                    unsafe {
                        let _ = sd();
                    }
                }
                // SAFETY: `module` was returned by `LoadLibraryW`.
                unsafe {
                    let _ = FreeLibrary(module);
                }
                return None;
            }
            Some(Self {
                module,
                device,
                get_temp,
                shutdown,
            })
        }

        fn read_celsius(&self) -> Option<u32> {
            let mut temp = 0u32;
            // NVML_TEMPERATURE_GPU = 0.
            // SAFETY: `self.device` is a live handle obtained from `nvmlDeviceGetHandleByIndex_v2`.
            if unsafe { (self.get_temp)(self.device, 0, &mut temp) } == 0 && temp < 150 {
                Some(temp)
            } else {
                None
            }
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct ProcessorPowerInformation {
        number: u32,
        max_mhz: u32,
        current_mhz: u32,
        mhz_limit: u32,
        max_idle_state: u32,
        current_idle_state: u32,
    }

    fn query_cpu_mhz() -> Option<(u32, u32)> {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let mut buf = vec![ProcessorPowerInformation::default(); cores];
        let byte_len = (buf.len() * std::mem::size_of::<ProcessorPowerInformation>()) as u32;
        // SAFETY: `buf` is sized for `byte_len` writable bytes matching `ProcessorInformation`.
        let status = unsafe {
            CallNtPowerInformation(
                ProcessorInformation,
                None,
                0,
                Some(buf.as_mut_ptr().cast()),
                byte_len,
            )
        };
        if status.0 != 0 || buf.is_empty() {
            return None;
        }
        let max_mhz = buf[0].max_mhz;
        let cur_mhz = buf.iter().map(|c| c.current_mhz).max().unwrap_or(max_mhz);
        (max_mhz > 0).then_some((max_mhz, cur_mhz))
    }

    fn query_disk_kind(disk_index: u32) -> String {
        const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
        const STORAGE_DEVICE_PROPERTY: u32 = 0;
        const STORAGE_DEVICE_SEEK_PENALTY_PROPERTY: u32 = 7;
        const PROPERTY_STANDARD_QUERY: u32 = 0;
        const BUS_TYPE_NVME: u32 = 17;

        #[repr(C)]
        struct StoragePropertyQuery {
            property_id: u32,
            query_type: u32,
            additional_parameters: [u8; 4],
        }

        let path_w = to_wide_null(&format!(r"\\.\PhysicalDrive{disk_index}"));
        // SAFETY: zero access opens read-only metadata query handle on the physical drive.
        let Ok(handle) = (unsafe {
            CreateFileW(
                PCWSTR(path_w.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                Default::default(),
                None,
            )
        }) else {
            return "Datentr\u{00E4}ger".to_string();
        };

        let dev_query = StoragePropertyQuery {
            property_id: STORAGE_DEVICE_PROPERTY,
            query_type: PROPERTY_STANDARD_QUERY,
            additional_parameters: [0; 4],
        };
        let mut dev_buf = [0u8; 256];
        let mut ret = 0u32;
        // SAFETY: `handle` is valid, input and output stack buffers are sized accurately.
        let dev_ok = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some((&dev_query as *const StoragePropertyQuery).cast()),
                std::mem::size_of::<StoragePropertyQuery>() as u32,
                Some(dev_buf.as_mut_ptr().cast()),
                dev_buf.len() as u32,
                Some(&mut ret),
                None,
            )
        }
        .is_ok();
        let bus_type = if dev_ok && ret >= 32 {
            u32::from_le_bytes([dev_buf[28], dev_buf[29], dev_buf[30], dev_buf[31]])
        } else {
            0
        };

        let result = if bus_type == BUS_TYPE_NVME {
            "SSD (NVMe)".to_string()
        } else {
            let seek_query = StoragePropertyQuery {
                property_id: STORAGE_DEVICE_SEEK_PENALTY_PROPERTY,
                query_type: PROPERTY_STANDARD_QUERY,
                additional_parameters: [0; 4],
            };
            let mut seek_buf = [0u8; 16];
            let mut seek_ret = 0u32;
            // SAFETY: `handle` is valid, input and output stack buffers are sized accurately.
            let seek_ok = unsafe {
                DeviceIoControl(
                    handle,
                    IOCTL_STORAGE_QUERY_PROPERTY,
                    Some((&seek_query as *const StoragePropertyQuery).cast()),
                    std::mem::size_of::<StoragePropertyQuery>() as u32,
                    Some(seek_buf.as_mut_ptr().cast()),
                    seek_buf.len() as u32,
                    Some(&mut seek_ret),
                    None,
                )
            }
            .is_ok();
            if seek_ok && seek_ret >= 12 {
                if seek_buf[8] == 0 {
                    "SSD".to_string()
                } else {
                    "HDD".to_string()
                }
            } else {
                "SSD".to_string()
            }
        };

        // SAFETY: `handle` was returned by `CreateFileW` above and is closed once.
        unsafe {
            let _ = CloseHandle(handle);
        }
        result
    }

    fn read_counter_array(counter: PDH_HCOUNTER, buf: &mut Vec<u64>) -> Vec<(String, f64)> {
        let mut buf_size = 0u32;
        let mut item_count = 0u32;
        // SAFETY: sizing pass with `None` buffer; out pointers are valid stack slots.
        let status = unsafe {
            PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut buf_size,
                &mut item_count,
                None,
            )
        };
        if status != PDH_MORE_DATA || buf_size == 0 {
            return Vec::new();
        }
        let needed_u64 = (buf_size as usize).div_ceil(8);
        if buf.len() < needed_u64 {
            buf.resize(needed_u64, 0);
        }
        let mut actual_size = (buf.len() * 8) as u32;
        let mut actual_count = 0u32;
        // SAFETY: `buf` is 8-byte aligned and large enough for `actual_size` writable bytes.
        let status = unsafe {
            PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut actual_size,
                &mut actual_count,
                Some(buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>()),
            )
        };
        if status != ERROR_SUCCESS.0 || actual_count == 0 {
            return Vec::new();
        }
        // SAFETY: PDH succeeded and populated `actual_count` entries inside `buf`.
        let items = unsafe {
            std::slice::from_raw_parts(
                buf.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(),
                actual_count as usize,
            )
        };
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            if item.FmtValue.CStatus != PDH_CSTATUS_VALID_DATA
                && item.FmtValue.CStatus != PDH_CSTATUS_NEW_DATA
            {
                continue;
            }
            // SAFETY: `PDH_FMT_DOUBLE` populates `doubleValue`.
            let val = unsafe { item.FmtValue.Anonymous.doubleValue };
            if !val.is_finite() || item.szName.is_null() {
                continue;
            }
            // SAFETY: `item.szName` is a NUL-terminated UTF-16 string inside `buf`.
            let name = unsafe { item.szName.to_string() }.unwrap_or_default();
            if !name.is_empty() {
                out.push((name, val));
            }
        }
        out
    }

    /// Persistent Windows performance counter collector for GPU, disk, and network metrics.
    pub struct PerfCollector {
        query: PDH_HQUERY,
        gpu_counter: Option<PDH_HCOUNTER>,
        disk_time_counter: Option<PDH_HCOUNTER>,
        disk_bytes_counter: Option<PDH_HCOUNTER>,
        disk_time_all_counter: Option<PDH_HCOUNTER>,
        disk_bytes_all_counter: Option<PDH_HCOUNTER>,
        cpu_perf_counter: Option<PDH_HCOUNTER>,
        cpu_base_mhz: Option<u32>,
        disk_kinds: HashMap<u32, String>,
        nvml: Option<NvmlTemp>,
        gpu_adapter_name: String,
        prev_net: Option<(u64, u64, Instant)>,
        net_procs: PerProcNetCollector,
        pdh_buf: Vec<u64>,
    }

    impl Default for PerfCollector {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Drop for PerfCollector {
        fn drop(&mut self) {
            if !self.query.0.is_null() {
                // SAFETY: `self.query` is an open handle created by `PdhOpenQueryW`.
                unsafe {
                    let _ = PdhCloseQuery(self.query);
                }
                self.query = PDH_HQUERY::default();
            }
        }
    }

    impl PerfCollector {
        /// Create a new collector, adding each PDH counter individually so a missing counter
        /// never disables the others.
        pub fn new() -> Self {
            let gpu_adapter_name = query_primary_gpu_name();
            let mut query = PDH_HQUERY::default();
            // SAFETY: passing `None` opens a real-time PDH query; `query` is a valid out pointer.
            let opened = unsafe { PdhOpenQueryW(None, 0, &mut query) } == ERROR_SUCCESS.0;

            let (
                gpu_counter,
                disk_time_counter,
                disk_bytes_counter,
                disk_time_all_counter,
                disk_bytes_all_counter,
                cpu_perf_counter,
            ) = if opened {
                let gpu = try_add_counter(query, r"\GPU Engine(*)\Utilization Percentage");
                let disk_time = try_add_counter(query, r"\PhysicalDisk(_Total)\% Disk Time");
                let disk_bytes = try_add_counter(query, r"\PhysicalDisk(_Total)\Disk Bytes/sec");
                let disk_time_all = try_add_counter(query, r"\PhysicalDisk(*)\% Disk Time");
                let disk_bytes_all = try_add_counter(query, r"\PhysicalDisk(*)\Disk Bytes/sec");
                let cpu_perf = try_add_counter(
                    query,
                    r"\Processor Information(_Total)\% Processor Performance",
                );
                // Prime rate counters with an initial collection pass.
                // SAFETY: `query` is an open PDH query handle.
                unsafe {
                    let _ = PdhCollectQueryData(query);
                }
                (
                    gpu,
                    disk_time,
                    disk_bytes,
                    disk_time_all,
                    disk_bytes_all,
                    cpu_perf,
                )
            } else {
                query = PDH_HQUERY::default();
                (None, None, None, None, None, None)
            };

            let cpu_base_mhz = query_cpu_mhz().map(|(max_mhz, _)| max_mhz);
            let nvml = NvmlTemp::open();
            let (in_octets, out_octets, _) = read_network_octets();
            let now = Instant::now();
            let prev_net = Some((in_octets, out_octets, now));
            let mut net_procs = PerProcNetCollector::new();
            let _ = net_procs.sample(now);

            Self {
                query,
                gpu_counter,
                disk_time_counter,
                disk_bytes_counter,
                disk_time_all_counter,
                disk_bytes_all_counter,
                cpu_perf_counter,
                cpu_base_mhz,
                disk_kinds: HashMap::new(),
                nvml,
                gpu_adapter_name,
                prev_net,
                net_procs,
                pdh_buf: Vec::new(),
            }
        }

        /// Collect one sample of GPU, disk, network, and CPU frequency metrics.
        pub fn sample(&mut self) -> PerfSample {
            if !self.query.0.is_null() {
                // SAFETY: `self.query` is an open PDH query handle.
                unsafe {
                    let _ = PdhCollectQueryData(self.query);
                }
            }

            let gpu = self.sample_gpu();
            let disk = self.sample_disk();
            let disks = self.sample_disks();
            let net = self.sample_net();
            let cpu_ghz = self.sample_cpu_ghz();

            PerfSample {
                gpu,
                net,
                disk,
                disks,
                cpu_ghz,
            }
        }

        fn sample_cpu_ghz(&self) -> Option<f32> {
            if let (Some(base), Some(counter)) = (self.cpu_base_mhz, self.cpu_perf_counter)
                && let Some(pct) = read_scalar_double(counter)
                && pct > 1.0
            {
                return Some((base as f64 * pct / 100.0 / 1000.0) as f32);
            }
            query_cpu_mhz().map(|(_, cur)| cur as f32 / 1000.0)
        }

        fn sample_gpu(&mut self) -> GpuSummary {
            let mut summary = GpuSummary {
                total_percent: 0.0,
                per_pid: HashMap::new(),
                adapter_name: self.gpu_adapter_name.clone(),
                temperature_c: self.nvml.as_ref().and_then(NvmlTemp::read_celsius),
            };
            let Some(counter) = self.gpu_counter else {
                return summary;
            };

            let mut buf_size = 0u32;
            let mut item_count = 0u32;
            // SAFETY: sizing pass with `None` buffer; `buf_size` and `item_count` are valid out
            // pointers.
            let status = unsafe {
                PdhGetFormattedCounterArrayW(
                    counter,
                    PDH_FMT_DOUBLE,
                    &mut buf_size,
                    &mut item_count,
                    None,
                )
            };
            if status != PDH_MORE_DATA || buf_size == 0 {
                return summary;
            }

            let needed_u64 = (buf_size as usize).div_ceil(8);
            if self.pdh_buf.len() < needed_u64 {
                self.pdh_buf.resize(needed_u64, 0);
            }
            let mut actual_size = (self.pdh_buf.len() * 8) as u32;
            let mut actual_count = 0u32;
            // SAFETY: `self.pdh_buf` is 8-byte aligned and holds at least `actual_size` writable
            // bytes; PDH fills `actual_count` `PDH_FMT_COUNTERVALUE_ITEM_W` items and their trailing
            // strings inside the same buffer.
            let status = unsafe {
                PdhGetFormattedCounterArrayW(
                    counter,
                    PDH_FMT_DOUBLE,
                    &mut actual_size,
                    &mut actual_count,
                    Some(
                        self.pdh_buf
                            .as_mut_ptr()
                            .cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(),
                    ),
                )
            };
            if status != ERROR_SUCCESS.0 || actual_count == 0 {
                return summary;
            }

            // SAFETY: PDH succeeded and wrote `actual_count` items into `self.pdh_buf`.
            let items = unsafe {
                std::slice::from_raw_parts(
                    self.pdh_buf.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(),
                    actual_count as usize,
                )
            };

            let mut total = 0.0f64;
            for item in items {
                if item.FmtValue.CStatus != PDH_CSTATUS_VALID_DATA
                    && item.FmtValue.CStatus != PDH_CSTATUS_NEW_DATA
                {
                    continue;
                }
                // SAFETY: `PDH_FMT_DOUBLE` instructs PDH to populate `doubleValue`.
                let val = unsafe { item.FmtValue.Anonymous.doubleValue };
                if !val.is_finite() || val <= 0.0 {
                    continue;
                }
                if item.szName.is_null() {
                    continue;
                }
                // SAFETY: `item.szName` is a NUL-terminated UTF-16 pointer inside `self.pdh_buf`.
                let instance = unsafe { item.szName.to_string() }.unwrap_or_default();
                if let Some(pid) = parse_gpu_engine_pid(&instance) {
                    let entry = summary.per_pid.entry(pid).or_insert(0.0);
                    *entry = (*entry + val as f32).clamp(0.0, 100.0);
                    total += val;
                }
            }
            summary.total_percent = total.clamp(0.0, 100.0) as f32;
            summary
        }

        fn sample_disk(&self) -> DiskSummary {
            let busy_percent = self
                .disk_time_counter
                .and_then(read_scalar_double)
                .map_or(0.0, |v| v.clamp(0.0, 100.0) as f32);
            let bytes_per_sec = self
                .disk_bytes_counter
                .and_then(read_scalar_double)
                .map_or(0.0, |v| v.max(0.0));
            DiskSummary {
                busy_percent,
                bytes_per_sec,
            }
        }

        fn sample_disks(&mut self) -> Vec<DiskInstance> {
            let mut by_idx: HashMap<u32, DiskInstance> = HashMap::new();
            if let Some(counter) = self.disk_time_all_counter {
                for (inst, val) in read_counter_array(counter, &mut self.pdh_buf) {
                    let Some((idx, label)) = parse_disk_instance_label(&inst) else {
                        continue;
                    };
                    let kind = self
                        .disk_kinds
                        .entry(idx)
                        .or_insert_with(|| query_disk_kind(idx))
                        .clone();
                    let entry = by_idx.entry(idx).or_insert_with(|| DiskInstance {
                        instance: inst.clone(),
                        label: label.clone(),
                        kind,
                        busy_percent: 0.0,
                        bytes_per_sec: 0.0,
                    });
                    entry.busy_percent = val.clamp(0.0, 100.0) as f32;
                }
            }
            if let Some(counter) = self.disk_bytes_all_counter {
                for (inst, val) in read_counter_array(counter, &mut self.pdh_buf) {
                    let Some((idx, label)) = parse_disk_instance_label(&inst) else {
                        continue;
                    };
                    let kind = self
                        .disk_kinds
                        .entry(idx)
                        .or_insert_with(|| query_disk_kind(idx))
                        .clone();
                    let entry = by_idx.entry(idx).or_insert_with(|| DiskInstance {
                        instance: inst.clone(),
                        label: label.clone(),
                        kind,
                        busy_percent: 0.0,
                        bytes_per_sec: 0.0,
                    });
                    entry.bytes_per_sec = val.max(0.0);
                }
            }
            let mut out: Vec<(u32, DiskInstance)> = by_idx.into_iter().collect();
            out.sort_by_key(|(idx, _)| *idx);
            out.into_iter().map(|(_, d)| d).collect()
        }

        fn sample_net(&mut self) -> NetSummary {
            let now = Instant::now();
            let (in_octets, out_octets, adapter_name) = read_network_octets();
            let (bytes_per_sec, recv_bytes_per_sec, send_bytes_per_sec) =
                compute_net_delta(self.prev_net, in_octets, out_octets, now);
            self.prev_net = Some((in_octets, out_octets, now));
            let per_pid = self.net_procs.sample(now);
            NetSummary {
                bytes_per_sec,
                recv_bytes_per_sec,
                send_bytes_per_sec,
                adapter_name,
                per_pid,
            }
        }
    }
}

#[cfg(windows)]
pub use win_impl::PerfCollector;

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn parse_gpu_engine_pid_extracts_pid() {
        assert_eq!(
            parse_gpu_engine_pid("pid_1234_luid_0x00000000_0x00012A34_phys_0_eng_0_engtype_3D"),
            Some(1234)
        );
        assert_eq!(
            parse_gpu_engine_pid("PID_42_luid_0x0_0x1_phys_0_eng_1_engtype_Copy"),
            Some(42)
        );
        assert_eq!(parse_gpu_engine_pid("pid_0_luid_0x0"), Some(0));
        assert_eq!(parse_gpu_engine_pid("pid_98765"), Some(98765));
        assert_eq!(parse_gpu_engine_pid("not_a_pid_123"), None);
        assert_eq!(parse_gpu_engine_pid("pid_"), None);
        assert_eq!(parse_gpu_engine_pid("pid_abc_luid_0"), None);
        assert_eq!(parse_gpu_engine_pid(""), None);
    }

    #[test]
    fn compute_net_delta_handles_rates_and_edge_cases() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(2);

        assert_eq!(compute_net_delta(None, 1000, 2000, t0), (0.0, 0.0, 0.0));
        assert_eq!(
            compute_net_delta(Some((100, 200, t0)), 100, 200, t0),
            (0.0, 0.0, 0.0)
        );

        let (total, recv, send) = compute_net_delta(Some((1000, 500, t0)), 3000, 1500, t1);
        assert!((recv - 1000.0).abs() < 0.01);
        assert!((send - 500.0).abs() < 0.01);
        assert!((total - 1500.0).abs() < 0.01);

        // Counter reset saturates to zero instead of underflowing.
        assert_eq!(
            compute_net_delta(Some((5000, 5000, t0)), 100, 200, t1),
            (0.0, 0.0, 0.0)
        );
    }

    #[test]
    fn parse_disk_instance_label_formats_and_skips_total() {
        assert_eq!(parse_disk_instance_label("_Total"), None);
        assert_eq!(parse_disk_instance_label("  "), None);
        assert_eq!(
            parse_disk_instance_label("0 C:"),
            Some((0, "Datentr\u{00E4}ger 0 (C:)".to_string()))
        );
        assert_eq!(
            parse_disk_instance_label("1 X:"),
            Some((1, "Datentr\u{00E4}ger 1 (X:)".to_string()))
        );
        assert_eq!(
            parse_disk_instance_label("2"),
            Some((2, "Datentr\u{00E4}ger 2".to_string()))
        );
    }
}
