//! Process list, system summary, and view-model helpers for the Task Manager replacement.
//!
//! One call to `NtQuerySystemInformation(SystemProcessInformation)` returns every process with its
//! times, memory and handle counts, so a refresh is a single system call plus a walk over one buffer.
//! The portable parts (the data types, CPU/disk maths, grouping, sorting, filtering, formatting,
//! and history buffer) build and test on any host.

use std::collections::HashMap;

pub mod app_history;
pub mod model;
pub mod net_procs;
pub mod perf;
pub mod services;
pub mod startup;
pub mod users;
pub use app_history::*;
pub use model::*;
pub use net_procs::*;
pub use perf::*;
pub use services::*;
pub use startup::*;
pub use users::*;

/// One process at one moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub parent_pid: u32,
    pub name: String,
    pub threads: u32,
    pub handles: u32,
    pub session: u32,
    /// Kernel plus user time, in 100 ns ticks since the process started.
    pub cpu_ticks: u64,
    /// Working set in bytes (memory currently in RAM for this process).
    pub working_set: u64,
    /// Private working set in bytes (matches Task Manager's active private memory column).
    pub working_set_private: u64,
    /// Private bytes committed by the process.
    pub private_bytes: u64,
    /// Windows FILETIME when the process was created (100 ns ticks since 1601, UTC).
    pub created: u64,
    pub io_read_bytes: u64,
    pub io_write_bytes: u64,
    /// True when every thread of the process is waiting in the Suspended state.
    pub suspended: bool,
}

/// Every process at one moment, plus when it was taken.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// A monotonic time in 100 ns ticks, from the same clock for every snapshot.
    pub taken_ticks: u64,
    pub processes: Vec<Process>,
}

/// Cumulative system-wide CPU times (in 100 ns ticks).
///
/// On Windows, `kernel` includes `idle`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuTimes {
    pub idle: u64,
    pub kernel: u64,
    pub user: u64,
}

/// System-wide physical memory status in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryStatus {
    pub total_phys: u64,
    pub avail_phys: u64,
    pub used_phys: u64,
    pub load_percent: u32,
}

/// High-level summary counters for the status bar and Performance tab.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SystemSummary {
    pub cpu_percent: f32,
    pub memory: MemoryStatus,
    pub logical_cores: u32,
    pub uptime_secs: u64,
    pub processes: usize,
    pub threads: u64,
    pub handles: u64,
}

/// Extended memory counters and SMBIOS Type 17 hardware specifications for the Performance tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemoryDetails {
    pub committed_bytes: u64,
    pub commit_limit_bytes: u64,
    pub cached_bytes: u64,
    pub paged_pool_bytes: u64,
    pub non_paged_pool_bytes: u64,
    pub compressed_bytes: u64,
    pub speed_mt_s: Option<u32>,
    pub slots_used: Option<u32>,
    pub slots_total: Option<u32>,
    pub form_factor: Option<String>,
    pub mem_type: Option<String>,
    pub installed_bytes: u64,
    pub hardware_reserved_bytes: u64,
}

/// Parsed physical RAM metadata from SMBIOS Type 17 (Memory Device) tables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SmbiosMemoryInfo {
    pub speed_mt_s: Option<u32>,
    pub slots_used: u32,
    pub slots_total: u32,
    pub form_factor: Option<String>,
    pub mem_type: Option<String>,
    pub installed_bytes: u64,
}

/// Parse raw SMBIOS structure bytes (after the 8-byte `RawSMBIOSData` header) for Type 17
/// Memory Device entries. Safe against truncated or malformed firmware buffers.
pub fn parse_smbios_memory(structures: &[u8]) -> SmbiosMemoryInfo {
    let mut info = SmbiosMemoryInfo::default();
    let mut i = 0usize;
    while i + 4 <= structures.len() {
        let rec_type = structures[i];
        let rec_len = structures[i + 1] as usize;
        if rec_len < 4 || i + rec_len > structures.len() {
            break;
        }
        if rec_type == 127 {
            // End-of-table marker.
            break;
        }
        if rec_type == 17 && rec_len >= 0x15 {
            let rec = &structures[i..i + rec_len];
            let raw_size = u16::from_le_bytes([rec[0x0C], rec[0x0D]]);
            let size_bytes = if raw_size == 0 || raw_size == 0xFFFF {
                0u64
            } else if raw_size == 0x7FFF && rec_len >= 0x20 {
                let ext_mb = u32::from_le_bytes([rec[0x1C], rec[0x1D], rec[0x1E], rec[0x1F]]);
                (ext_mb as u64) * 1024 * 1024
            } else if (raw_size & 0x8000) != 0 {
                ((raw_size & 0x7FFF) as u64) * 1024
            } else {
                (raw_size as u64) * 1024 * 1024
            };
            info.slots_total = info.slots_total.saturating_add(1);
            if size_bytes > 0 {
                info.slots_used = info.slots_used.saturating_add(1);
                info.installed_bytes = info.installed_bytes.saturating_add(size_bytes);
                if info.form_factor.is_none() {
                    info.form_factor = match rec[0x0E] {
                        0x09 => Some("DIMM".to_string()),
                        0x0D => Some("SODIMM".to_string()),
                        _ => None,
                    };
                }
                if info.mem_type.is_none() {
                    info.mem_type = match rec[0x12] {
                        0x18 => Some("DDR3".to_string()),
                        0x1A => Some("DDR4".to_string()),
                        0x22 => Some("DDR5".to_string()),
                        0x1E => Some("LPDDR4".to_string()),
                        0x23 => Some("LPDDR5".to_string()),
                        _ => None,
                    };
                }
                if info.speed_mt_s.is_none() {
                    let cfg_speed = if rec_len >= 0x22 {
                        u16::from_le_bytes([rec[0x20], rec[0x21]])
                    } else {
                        0
                    };
                    let rated_speed = if rec_len >= 0x17 {
                        u16::from_le_bytes([rec[0x15], rec[0x16]])
                    } else {
                        0
                    };
                    let chosen = if cfg_speed > 0 && cfg_speed < 0xFFFF {
                        cfg_speed
                    } else if rated_speed > 0 && rated_speed < 0xFFFF {
                        rated_speed
                    } else {
                        0
                    };
                    if chosen > 0 {
                        info.speed_mt_s = Some(chosen as u32);
                    }
                }
            }
        }
        // Advance past the formatted area and the double-NUL terminated string set.
        let mut next = i + rec_len;
        while next + 1 < structures.len() {
            if structures[next] == 0 && structures[next + 1] == 0 {
                next += 2;
                break;
            }
            next += 1;
        }
        if next <= i {
            break;
        }
        i = next;
    }
    info
}

impl SystemSummary {
    /// Build a summary from a process snapshot and system-level readings.
    pub fn from_snapshot(
        snapshot: &Snapshot,
        cpu_percent: f32,
        memory: MemoryStatus,
        logical_cores: u32,
        uptime_secs: u64,
    ) -> Self {
        let mut threads = 0u64;
        let mut handles = 0u64;
        for p in &snapshot.processes {
            threads = threads.saturating_add(p.threads as u64);
            handles = handles.saturating_add(p.handles as u64);
        }
        Self {
            cpu_percent: cpu_percent.clamp(0.0, 100.0),
            memory,
            logical_cores: logical_cores.max(1),
            uptime_secs,
            processes: snapshot.processes.len(),
            threads,
            handles,
        }
    }
}

/// System-wide CPU utilization percentage between two `CpuTimes` readings.
///
/// Because Windows `kernel` time includes `idle` time, `total = d_kernel + d_user` and
/// `busy = total.saturating_sub(d_idle)`. Result is clamped to `0.0..=100.0`.
pub fn system_cpu_percent(earlier: CpuTimes, later: CpuTimes) -> f32 {
    let d_idle = later.idle.saturating_sub(earlier.idle);
    let d_kernel = later.kernel.saturating_sub(earlier.kernel);
    let d_user = later.user.saturating_sub(earlier.user);
    let total = d_kernel.saturating_add(d_user);
    if total == 0 {
        return 0.0;
    }
    let busy = total.saturating_sub(d_idle);
    (busy as f64 * 100.0 / total as f64).clamp(0.0, 100.0) as f32
}

/// CPU use per process between two snapshots, in percent of ONE core (so 100 can be exceeded on
/// several cores; divide by `cores` for the Task Manager style percent of the whole machine).
/// Processes that did not exist in `earlier` are skipped, and a pid whose creation time changed is
/// a different process (pid reuse) and is skipped too.
pub fn cpu_percent(earlier: &Snapshot, later: &Snapshot) -> HashMap<u32, f32> {
    let dt = later.taken_ticks.saturating_sub(earlier.taken_ticks);
    let mut out = HashMap::new();
    if dt == 0 {
        return out;
    }
    let before: HashMap<u32, &Process> = earlier.processes.iter().map(|p| (p.pid, p)).collect();
    for p in &later.processes {
        if let Some(b) = before.get(&p.pid)
            && b.created == p.created
        {
            let used = p.cpu_ticks.saturating_sub(b.cpu_ticks);
            out.insert(p.pid, used as f32 * 100.0 / dt as f32);
        }
    }
    out
}

#[cfg(windows)]
mod actions;
#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use actions::*;
#[cfg(windows)]
pub use win::*;

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, ticks: u64, created: u64) -> Process {
        Process {
            pid,
            parent_pid: 0,
            name: format!("p{pid}"),
            threads: 2,
            handles: 10,
            session: 1,
            cpu_ticks: ticks,
            working_set: 0,
            working_set_private: 0,
            private_bytes: 0,
            created,
            io_read_bytes: 0,
            io_write_bytes: 0,
            suspended: false,
        }
    }

    #[test]
    fn cpu_percent_is_cpu_time_over_wall_time() {
        let a = Snapshot {
            taken_ticks: 1_000,
            processes: vec![p(1, 100, 5), p(2, 0, 5)],
        };
        let b = Snapshot {
            taken_ticks: 3_000,
            processes: vec![p(1, 1_100, 5), p(2, 4_000, 5)],
        };
        let c = cpu_percent(&a, &b);
        assert!((c[&1] - 50.0).abs() < 0.01);
        assert!(
            (c[&2] - 200.0).abs() < 0.01,
            "two cores busy shows as 200 percent of one core"
        );
    }

    #[test]
    fn new_processes_and_reused_pids_are_skipped() {
        let a = Snapshot {
            taken_ticks: 0,
            processes: vec![p(1, 10, 5)],
        };
        let b = Snapshot {
            taken_ticks: 100,
            processes: vec![p(1, 50, 999), p(7, 10, 6)],
        };
        assert!(cpu_percent(&a, &b).is_empty());
    }

    #[test]
    fn zero_elapsed_time_gives_nothing() {
        let a = Snapshot {
            taken_ticks: 5,
            processes: vec![p(1, 10, 5)],
        };
        assert!(cpu_percent(&a, &a.clone()).is_empty());
    }

    #[test]
    fn system_cpu_percent_excludes_idle_from_kernel() {
        let earlier = CpuTimes {
            idle: 1_000,
            kernel: 1_500,
            user: 500,
        };
        let later = CpuTimes {
            idle: 1_750,
            kernel: 2_300,
            user: 700,
        };
        // d_idle = 750, d_kernel = 800, d_user = 200, total = 1000, busy = 250 -> 25%
        let pct = system_cpu_percent(earlier, later);
        assert!((pct - 25.0).abs() < 0.01, "got {pct}");
    }

    #[test]
    fn system_cpu_percent_handles_zero_and_clamping() {
        let same = CpuTimes {
            idle: 50,
            kernel: 100,
            user: 25,
        };
        assert_eq!(system_cpu_percent(same, same), 0.0);

        // Counter went backwards on idle: busy saturates to total -> clamped 100.0
        let backwards = CpuTimes {
            idle: 10,
            kernel: 200,
            user: 25,
        };
        assert_eq!(system_cpu_percent(same, backwards), 100.0);
    }

    #[test]
    fn system_summary_aggregates_counts() {
        let snap = Snapshot {
            taken_ticks: 100,
            processes: vec![p(1, 0, 1), p(2, 0, 1), p(3, 0, 1)],
        };
        let mem = MemoryStatus {
            total_phys: 1000,
            avail_phys: 400,
            used_phys: 600,
            load_percent: 60,
        };
        let summary = SystemSummary::from_snapshot(&snap, 125.0, mem, 8, 3661);
        assert_eq!(summary.cpu_percent, 100.0);
        assert_eq!(summary.memory, mem);
        assert_eq!(summary.logical_cores, 8);
        assert_eq!(summary.uptime_secs, 3661);
        assert_eq!(summary.processes, 3);
        assert_eq!(summary.threads, 6);
        assert_eq!(summary.handles, 30);
    }

    #[test]
    fn parse_smbios_memory_extracts_ddr4_dimm_specs() {
        // Minimal SMBIOS Type 17 record (length 0x22 = 34 bytes), 16384 MB DDR4 DIMM @ 3200 MT/s.
        let mut buf = vec![0u8; 0x22];
        buf[0] = 17; // Type 17
        buf[1] = 0x22; // Length
        buf[0x0C..0x0E].copy_from_slice(&16384u16.to_le_bytes());
        buf[0x0E] = 0x09; // DIMM
        buf[0x12] = 0x1A; // DDR4
        buf[0x15..0x17].copy_from_slice(&3200u16.to_le_bytes());
        buf[0x20..0x22].copy_from_slice(&3200u16.to_le_bytes());
        buf.extend_from_slice(&[0, 0]); // End of string set
        // Empty second slot.
        let mut empty = vec![0u8; 0x22];
        empty[0] = 17;
        empty[1] = 0x22;
        buf.extend_from_slice(&empty);
        buf.extend_from_slice(&[0, 0]);
        // End-of-table Type 127.
        buf.extend_from_slice(&[127, 4, 0, 0, 0, 0]);

        let info = parse_smbios_memory(&buf);
        assert_eq!(info.slots_total, 2);
        assert_eq!(info.slots_used, 1);
        assert_eq!(info.installed_bytes, 16384 * 1024 * 1024);
        assert_eq!(info.form_factor.as_deref(), Some("DIMM"));
        assert_eq!(info.mem_type.as_deref(), Some("DDR4"));
        assert_eq!(info.speed_mt_s, Some(3200));

        // Truncated input returns empty info safely.
        assert_eq!(
            parse_smbios_memory(&[17, 0x22, 0]),
            SmbiosMemoryInfo::default()
        );
    }

    #[test]
    fn no_em_dash_in_sources() {
        let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut count = 0usize;
        for entry in std::fs::read_dir(&src_dir).expect("read src dir") {
            let path = entry.expect("dir entry").path();
            if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                let content = std::fs::read_to_string(&path).expect("read rs file");
                assert!(
                    !content.contains('\u{2014}'),
                    "em-dash found in {}",
                    path.display()
                );
                count += 1;
            }
        }
        assert!(
            count >= 10,
            "expected at least 10 source files, got {count}"
        );
    }
}
