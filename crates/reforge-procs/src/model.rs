//! Portable Task Manager view model: classification, deltas, grouping, sorting, filtering,
//! heat-map buckets, German formatting, and history ring buffer.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::{Process, Snapshot};

/// Process section as displayed in the Task Manager Processes tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProcessCategory {
    App,
    Background,
    Windows,
}

impl ProcessCategory {
    /// Section order matching Task Manager.
    pub const ALL: [ProcessCategory; 3] = [Self::App, Self::Background, Self::Windows];

    /// Short English fallback label for the category header.
    pub fn label(self) -> &'static str {
        match self {
            Self::App => "Apps",
            Self::Background => "Background processes",
            Self::Windows => "Windows processes",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Background => "bg",
            Self::Windows => "win",
        }
    }
}

/// Well-known Windows system process names classified under `Windows` when not windowed.
const WINDOWS_PROCESSES: &[&str] = &[
    "system",
    "registry",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "services.exe",
    "lsass.exe",
    "svchost.exe",
    "dwm.exe",
    "explorer.exe",
    "runtimebroker.exe",
    "searchhost.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "sihost.exe",
    "fontdrvhost.exe",
    "ctfmon.exe",
    "conhost.exe",
    "wmiprvse.exe",
    "memory compression",
    "system idle process",
    "taskhostw.exe",
];

/// Returns true if `name` matches a well-known Windows system process (case-insensitive).
pub fn is_windows_process(name: &str) -> bool {
    WINDOWS_PROCESSES
        .iter()
        .any(|known| name.eq_ignore_ascii_case(known))
}

/// Classify a process into `App`, `Background`, or `Windows`.
pub fn classify_process(pid: u32, name: &str, windowed: &HashSet<u32>) -> ProcessCategory {
    if windowed.contains(&pid) {
        ProcessCategory::App
    } else if is_windows_process(name) {
        ProcessCategory::Windows
    } else {
        ProcessCategory::Background
    }
}

/// Scheduling priority classes supported by the Details context menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProcessPriority {
    Realtime,
    High,
    AboveNormal,
    Normal,
    BelowNormal,
    Low,
}

impl ProcessPriority {
    /// Menu order matching stock Windows 11 Task Manager.
    pub const ALL: [ProcessPriority; 6] = [
        Self::Realtime,
        Self::High,
        Self::AboveNormal,
        Self::Normal,
        Self::BelowNormal,
        Self::Low,
    ];

    /// German Task Manager label for the priority class.
    pub const fn label_de(self) -> &'static str {
        match self {
            Self::Realtime => "Echtzeit",
            Self::High => "Hoch",
            Self::AboveNormal => "H\u{00F6}her als normal",
            Self::Normal => "Normal",
            Self::BelowNormal => "Niedriger als normal",
            Self::Low => "Niedrig",
        }
    }
}

/// Computed per-process row metrics between two snapshots.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcessRow {
    pub pid: u32,
    pub parent_pid: u32,
    pub created: u64,
    pub name: String,
    pub display_name: String,
    pub exe_path: Option<String>,
    pub user_name: Option<String>,
    pub arch: Option<&'static str>,
    pub category: ProcessCategory,
    /// Whole-machine CPU percentage, clamped to `0.0..=100.0`.
    pub cpu_percent: f32,
    /// Private working set if available (> 0), otherwise committed private bytes.
    pub memory_bytes: u64,
    pub working_set_bytes: u64,
    pub disk_bytes_per_sec: f64,
    /// Combined GPU utilization percentage, clamped to `0.0..=100.0`.
    pub gpu_percent: f32,
    /// Network throughput in bytes per second.
    pub net_bytes_per_sec: f64,
    pub threads: u32,
    pub handles: u32,
    pub session: u32,
    /// True when Windows 11 EcoQoS (`Effizienzmodus`) is active on this process.
    pub eco_qos: bool,
    /// True when all threads of this process are waiting in the Suspended state.
    pub suspended: bool,
}

/// Optional extra per-process metadata resolved lazily on Windows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProcessMeta {
    pub user_name: Option<String>,
    pub arch: Option<&'static str>,
    pub eco_qos: Option<bool>,
}

/// Apply per-PID GPU utilization (%), network throughput (bytes/sec), and optional metadata
/// (user name and architecture) onto computed `ProcessRow`s.
pub fn apply_extra_metrics(
    rows: &mut [ProcessRow],
    gpu_per_pid: &HashMap<u32, f32>,
    net_per_pid: &HashMap<u32, f64>,
    meta: &HashMap<(u32, u64), ProcessMeta>,
) {
    for row in rows {
        if let Some(&gpu) = gpu_per_pid.get(&row.pid) {
            row.gpu_percent = if gpu.is_finite() {
                gpu.clamp(0.0, 100.0)
            } else {
                0.0
            };
        }
        if let Some(&net) = net_per_pid.get(&row.pid) {
            row.net_bytes_per_sec = if net.is_finite() && net > 0.0 {
                net
            } else {
                0.0
            };
        }
        if let Some(m) = meta.get(&(row.pid, row.created)) {
            if m.user_name.is_some() {
                row.user_name = m.user_name.clone();
            }
            if m.arch.is_some() {
                row.arch = m.arch;
            }
            if let Some(eco) = m.eco_qos {
                row.eco_qos = eco;
            }
        }
    }
}

/// Compute per-process rows excluding `pid == 0` (System Idle Process).
pub fn compute_rows(
    earlier: Option<&Snapshot>,
    later: &Snapshot,
    cores: u32,
    windowed: &HashSet<u32>,
    names: &HashMap<(u32, u64), (String, Option<String>)>,
) -> Vec<ProcessRow> {
    compute_rows_with_idle(earlier, later, cores, windowed, names, false)
}

/// Compute per-process rows with control over whether `pid == 0` (System Idle Process) is kept.
pub fn compute_rows_with_idle(
    earlier: Option<&Snapshot>,
    later: &Snapshot,
    cores: u32,
    windowed: &HashSet<u32>,
    names: &HashMap<(u32, u64), (String, Option<String>)>,
    include_idle: bool,
) -> Vec<ProcessRow> {
    let dt_ticks = earlier.map_or(0, |e| later.taken_ticks.saturating_sub(e.taken_ticks));
    let dt_secs = dt_ticks as f64 / 10_000_000.0;
    let core_count = cores.max(1) as f64;
    let before: HashMap<u32, &Process> = earlier
        .map(|s| s.processes.iter().map(|p| (p.pid, p)).collect())
        .unwrap_or_default();

    let mut rows = Vec::with_capacity(later.processes.len());
    for p in &later.processes {
        if !include_idle && p.pid == 0 {
            continue;
        }
        let (display_name, exe_path) = match names.get(&(p.pid, p.created)) {
            Some((d, path)) => (d.clone(), path.clone()),
            None => {
                let fallback = if p.name.is_empty() {
                    format!("PID {}", p.pid)
                } else {
                    p.name.clone()
                };
                (fallback, None)
            }
        };

        let (cpu_percent, disk_bytes_per_sec) = if dt_ticks > 0
            && let Some(b) = before.get(&p.pid)
            && b.created == p.created
        {
            let used = p.cpu_ticks.saturating_sub(b.cpu_ticks);
            let cpu =
                ((used as f64 * 100.0) / (dt_ticks as f64 * core_count)).clamp(0.0, 100.0) as f32;
            let io_before = b.io_read_bytes.saturating_add(b.io_write_bytes);
            let io_after = p.io_read_bytes.saturating_add(p.io_write_bytes);
            let bps = io_after.saturating_sub(io_before) as f64 / dt_secs;
            (cpu, bps)
        } else {
            (0.0, 0.0)
        };

        let memory_bytes = if p.working_set_private > 0 {
            p.working_set_private
        } else {
            p.private_bytes
        };

        rows.push(ProcessRow {
            pid: p.pid,
            parent_pid: p.parent_pid,
            created: p.created,
            name: p.name.clone(),
            display_name,
            exe_path,
            user_name: None,
            arch: None,
            category: classify_process(p.pid, &p.name, windowed),
            cpu_percent,
            memory_bytes,
            working_set_bytes: p.working_set,
            disk_bytes_per_sec,
            gpu_percent: 0.0,
            net_bytes_per_sec: 0.0,
            threads: p.threads,
            handles: p.handles,
            session: p.session,
            eco_qos: false,
            suspended: p.suspended,
        });
    }
    rows
}

/// Sortable columns shared by the Processes and Details tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SortColumn {
    Name,
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
    Pid,
    Threads,
    Handles,
}

impl SortColumn {
    /// Text/ID columns sort ascending on first click; numeric usage columns sort descending.
    pub fn default_ascending(self) -> bool {
        matches!(self, Self::Name | Self::Pid)
    }
}

/// Active sort column and direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SortSpec {
    pub column: SortColumn,
    pub ascending: bool,
}

impl SortSpec {
    /// Create a sort spec with the column's default direction.
    pub fn new(column: SortColumn) -> Self {
        Self {
            column,
            ascending: column.default_ascending(),
        }
    }

    /// Flip direction if already sorting by `column`, otherwise switch to `column`'s default.
    pub fn toggle(&mut self, column: SortColumn) {
        if self.column == column {
            self.ascending = !self.ascending;
        } else {
            self.column = column;
            self.ascending = column.default_ascending();
        }
    }
}

/// Processes sharing the same `(category, normalized_name)`.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcessGroup {
    pub group_key: String,
    pub category: ProcessCategory,
    pub name: String,
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    pub disk_bytes_per_sec: f64,
    pub gpu_percent: f32,
    pub net_bytes_per_sec: f64,
    pub threads: u64,
    pub handles: u64,
    pub children: Vec<ProcessRow>,
}

/// Flattened virtual-list row for the Processes tab.
#[derive(Clone, Debug, PartialEq)]
pub enum DisplayRow {
    /// Section header; `count` is the number of top-level groups/single processes in this section.
    CategoryHeader {
        category: ProcessCategory,
        count: usize,
    },
    GroupHeader {
        group_key: String,
        category: ProcessCategory,
        name: String,
        count: usize,
        expanded: bool,
        pid: u32,
        cpu_percent: f32,
        memory_bytes: u64,
        disk_bytes_per_sec: f64,
        gpu_percent: f32,
        net_bytes_per_sec: f64,
    },
    ChildProcess(ProcessRow),
    SingleProcess(ProcessRow),
}

fn normalized_name(row: &ProcessRow) -> String {
    let base = row.name.trim();
    if base.is_empty() {
        format!("pid:{}", row.pid)
    } else {
        base.to_ascii_lowercase()
    }
}

fn make_group_key(category: ProcessCategory, norm_name: &str) -> String {
    format!("{}:{norm_name}", category.key())
}

fn matches_filter(row: &ProcessRow, filter_lower: &str) -> bool {
    if filter_lower.is_empty() {
        return true;
    }
    if row.display_name.to_lowercase().contains(filter_lower)
        || row.name.to_lowercase().contains(filter_lower)
    {
        return true;
    }
    row.pid.to_string().contains(filter_lower)
}

/// Case-insensitive Windows-like string ordering.
///
/// Primary comparison ignores `'_'` and `'-'` separators (matching Windows locale collation where
/// `AsusCertService.exe` and `AsusFanControlService.exe` sort before `asus_framework.exe`), with
/// a full lowercase comparison as the tie-breaker.
fn cmp_str_ci(a: &str, b: &str) -> Ordering {
    let mut ai = a
        .chars()
        .filter(|c| !matches!(c, '_' | '-'))
        .flat_map(char::to_lowercase);
    let mut bi = b
        .chars()
        .filter(|c| !matches!(c, '_' | '-'))
        .flat_map(char::to_lowercase);
    loop {
        match (ai.next(), bi.next()) {
            (Some(ac), Some(bc)) => match ac.cmp(&bc) {
                Ordering::Equal => continue,
                ord => return ord,
            },
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => break,
        }
    }
    let mut af = a.chars().flat_map(char::to_lowercase);
    let mut bf = b.chars().flat_map(char::to_lowercase);
    loop {
        match (af.next(), bf.next()) {
            (Some(ac), Some(bc)) => match ac.cmp(&bc) {
                Ordering::Equal => continue,
                ord => return ord,
            },
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return Ordering::Equal,
        }
    }
}

fn compare_rows(a: &ProcessRow, b: &ProcessRow, sort: SortSpec) -> Ordering {
    let primary = match sort.column {
        SortColumn::Name => cmp_str_ci(&a.display_name, &b.display_name),
        SortColumn::Cpu => a.cpu_percent.total_cmp(&b.cpu_percent),
        SortColumn::Memory => a.memory_bytes.cmp(&b.memory_bytes),
        SortColumn::Disk => a.disk_bytes_per_sec.total_cmp(&b.disk_bytes_per_sec),
        SortColumn::Network => a.net_bytes_per_sec.total_cmp(&b.net_bytes_per_sec),
        SortColumn::Gpu => a.gpu_percent.total_cmp(&b.gpu_percent),
        SortColumn::Pid => a.pid.cmp(&b.pid),
        SortColumn::Threads => a.threads.cmp(&b.threads),
        SortColumn::Handles => a.handles.cmp(&b.handles),
    };
    let ordered = if sort.ascending {
        primary
    } else {
        primary.reverse()
    };
    ordered
        .then_with(|| cmp_str_ci(&a.display_name, &b.display_name))
        .then_with(|| a.pid.cmp(&b.pid))
}

fn compare_groups(a: &ProcessGroup, b: &ProcessGroup, sort: SortSpec) -> Ordering {
    let a_pid = a.children.first().map_or(0, |r| r.pid);
    let b_pid = b.children.first().map_or(0, |r| r.pid);
    let primary = match sort.column {
        SortColumn::Name => cmp_str_ci(&a.name, &b.name),
        SortColumn::Cpu => a.cpu_percent.total_cmp(&b.cpu_percent),
        SortColumn::Memory => a.memory_bytes.cmp(&b.memory_bytes),
        SortColumn::Disk => a.disk_bytes_per_sec.total_cmp(&b.disk_bytes_per_sec),
        SortColumn::Network => a.net_bytes_per_sec.total_cmp(&b.net_bytes_per_sec),
        SortColumn::Gpu => a.gpu_percent.total_cmp(&b.gpu_percent),
        SortColumn::Pid => a_pid.cmp(&b_pid),
        SortColumn::Threads => a.threads.cmp(&b.threads),
        SortColumn::Handles => a.handles.cmp(&b.handles),
    };
    let ordered = if sort.ascending {
        primary
    } else {
        primary.reverse()
    };
    ordered
        .then_with(|| cmp_str_ci(&a.name, &b.name))
        .then_with(|| a_pid.cmp(&b_pid))
}

/// Group process rows by `(category, normalized_name)` and sort both groups and children.
pub fn group_processes(rows: &[ProcessRow], filter: &str, sort: SortSpec) -> Vec<ProcessGroup> {
    let filter_lower = filter.trim().to_lowercase();
    let mut map: BTreeMap<(ProcessCategory, String), Vec<ProcessRow>> = BTreeMap::new();
    for row in rows {
        if matches_filter(row, &filter_lower) {
            let key = (row.category, normalized_name(row));
            map.entry(key).or_default().push(row.clone());
        }
    }

    let mut groups = Vec::with_capacity(map.len());
    for ((category, norm_name), mut children) in map {
        children.sort_by(|a, b| compare_rows(a, b, sort));
        let cpu_percent = children
            .iter()
            .fold(0.0f32, |acc, r| acc + r.cpu_percent)
            .clamp(0.0, 100.0);
        let memory_bytes = children
            .iter()
            .fold(0u64, |acc, r| acc.saturating_add(r.memory_bytes));
        let disk_bytes_per_sec = children
            .iter()
            .fold(0.0f64, |acc, r| acc + r.disk_bytes_per_sec);
        let gpu_percent = children
            .iter()
            .fold(0.0f32, |acc, r| acc + r.gpu_percent)
            .clamp(0.0, 100.0);
        let net_bytes_per_sec = children
            .iter()
            .fold(0.0f64, |acc, r| acc + r.net_bytes_per_sec);
        let threads = children
            .iter()
            .fold(0u64, |acc, r| acc.saturating_add(r.threads as u64));
        let handles = children
            .iter()
            .fold(0u64, |acc, r| acc.saturating_add(r.handles as u64));
        let name = children[0].display_name.clone();
        let group_key = make_group_key(category, &norm_name);
        groups.push(ProcessGroup {
            group_key,
            category,
            name,
            cpu_percent,
            memory_bytes,
            disk_bytes_per_sec,
            gpu_percent,
            net_bytes_per_sec,
            threads,
            handles,
            children,
        });
    }
    groups
}

/// Build the flattened virtual-list rows for the Processes tab.
pub fn build_processes_tree(
    rows: &[ProcessRow],
    filter: &str,
    sort: SortSpec,
    expanded_groups: &HashSet<String>,
) -> Vec<DisplayRow> {
    let groups = group_processes(rows, filter, sort);
    let mut out = Vec::new();
    for category in ProcessCategory::ALL {
        let mut cat_groups: Vec<ProcessGroup> = groups
            .iter()
            .filter(|g| g.category == category)
            .cloned()
            .collect();
        if cat_groups.is_empty() {
            continue;
        }
        cat_groups.sort_by(|a, b| compare_groups(a, b, sort));
        out.push(DisplayRow::CategoryHeader {
            category,
            count: cat_groups.len(),
        });
        for mut g in cat_groups {
            if g.children.len() == 1 {
                out.push(DisplayRow::SingleProcess(g.children.pop().unwrap()));
            } else {
                let expanded = expanded_groups.contains(&g.group_key);
                let pid = g.children[0].pid;
                let count = g.children.len();
                out.push(DisplayRow::GroupHeader {
                    group_key: g.group_key,
                    category: g.category,
                    name: g.name,
                    count,
                    expanded,
                    pid,
                    cpu_percent: g.cpu_percent,
                    memory_bytes: g.memory_bytes,
                    disk_bytes_per_sec: g.disk_bytes_per_sec,
                    gpu_percent: g.gpu_percent,
                    net_bytes_per_sec: g.net_bytes_per_sec,
                });
                if expanded {
                    for child in g.children {
                        out.push(DisplayRow::ChildProcess(child));
                    }
                }
            }
        }
    }
    out
}

fn compare_details_rows(a: &ProcessRow, b: &ProcessRow, sort: SortSpec) -> Ordering {
    let primary = match sort.column {
        SortColumn::Name => cmp_str_ci(&a.name, &b.name),
        SortColumn::Cpu => a.cpu_percent.total_cmp(&b.cpu_percent),
        SortColumn::Memory => a.memory_bytes.cmp(&b.memory_bytes),
        SortColumn::Disk => a.disk_bytes_per_sec.total_cmp(&b.disk_bytes_per_sec),
        SortColumn::Network => a.net_bytes_per_sec.total_cmp(&b.net_bytes_per_sec),
        SortColumn::Gpu => a.gpu_percent.total_cmp(&b.gpu_percent),
        SortColumn::Pid => a.pid.cmp(&b.pid),
        SortColumn::Threads => a.threads.cmp(&b.threads),
        SortColumn::Handles => a.handles.cmp(&b.handles),
    };
    let ordered = if sort.ascending {
        primary
    } else {
        primary.reverse()
    };
    ordered
        .then_with(|| cmp_str_ci(&a.name, &b.name))
        .then_with(|| a.pid.cmp(&b.pid))
}

/// Build filtered, sorted flat rows for the Details tab.
pub fn build_details_rows(rows: &[ProcessRow], filter: &str, sort: SortSpec) -> Vec<ProcessRow> {
    let filter_lower = filter.trim().to_lowercase();
    let mut out: Vec<ProcessRow> = rows
        .iter()
        .filter(|r| matches_filter(r, &filter_lower))
        .cloned()
        .collect();
    out.sort_by(|a, b| compare_details_rows(a, b, sort));
    out
}

/// Heat-map intensity level `0..=4` for whole-machine CPU usage percentage.
pub fn heat_level_cpu(pct: f32) -> u8 {
    if !pct.is_finite() || pct < 0.5 {
        0
    } else if pct < 15.0 {
        1
    } else if pct < 30.0 {
        2
    } else if pct < 55.0 {
        3
    } else {
        4
    }
}

/// Heat-map intensity level `0..=4` for memory usage.
///
/// Measured on Windows 11 26H2 dark German Task Manager: `<= 260,4 MB` renders in Level 0
/// (`#11243E`), while `264,4 MB` through `8.594,1 MB` (`13,4%` on 64 GB) render in Level 1
/// (`#08336E`).
pub fn heat_level_memory(bytes: u64, total_phys: u64) -> u8 {
    const LEVEL_1_BYTES: u64 = 262 * 1024 * 1024;
    if bytes == 0 || total_phys == 0 {
        return 0;
    }
    let pct = bytes as f64 * 100.0 / total_phys as f64;
    if pct >= 70.0 {
        4
    } else if pct >= 40.0 {
        3
    } else if pct >= 20.0 {
        2
    } else if bytes >= LEVEL_1_BYTES || pct >= 1.5 {
        1
    } else {
        0
    }
}

/// Heat-map intensity level `0..=4` for disk throughput in bytes per second.
pub fn heat_level_disk(bytes_per_sec: f64) -> u8 {
    let mb_s = bytes_per_sec / (1024.0 * 1024.0);
    if !mb_s.is_finite() || mb_s < 0.1 {
        0
    } else if mb_s < 1.0 {
        1
    } else if mb_s < 10.0 {
        2
    } else if mb_s < 50.0 {
        3
    } else {
        4
    }
}

/// Heat-map intensity level `0..=4` for GPU usage percentage.
pub fn heat_level_gpu(pct: f32) -> u8 {
    if !pct.is_finite() || pct < 0.5 {
        0
    } else if pct < 10.0 {
        1
    } else if pct < 25.0 {
        2
    } else if pct < 50.0 {
        3
    } else {
        4
    }
}

/// Heat-map intensity level `0..=4` for network throughput in bytes per second.
pub fn heat_level_net(bytes_per_sec: f64) -> u8 {
    let mbps = bytes_per_sec * 8.0 / 1_000_000.0;
    if !mbps.is_finite() || mbps < 0.1 {
        0
    } else if mbps < 1.0 {
        1
    } else if mbps < 10.0 {
        2
    } else if mbps < 100.0 {
        3
    } else {
        4
    }
}

/// Format network throughput in MBit/s with a German decimal comma.
///
/// Values below `0.05 MBit/s` (including zero, negative, or non-finite values) render as
/// `"0 MBit/s"`; larger values render with one decimal place (for example `"0,1 MBit/s"`).
pub fn format_net_mbps_de(bytes_per_sec: f64) -> String {
    let mbps = if bytes_per_sec.is_finite() && bytes_per_sec > 0.0 {
        bytes_per_sec * 8.0 / 1_000_000.0
    } else {
        0.0
    };
    if mbps < 0.05 {
        "0 MBit/s".to_string()
    } else {
        format!("{} MBit/s", format_one_decimal_de(mbps))
    }
}

fn format_one_decimal_de(value: f64) -> String {
    let clean = if !value.is_finite() || value.abs() < 0.05 {
        0.0
    } else {
        value
    };
    format!("{clean:.1}").replace('.', ",")
}

/// Format a percentage in German Task Manager style (for example `"0,0 %"` or `"12,4 %"`).
pub fn format_percent_de(pct: f32) -> String {
    let clamped = if pct.is_finite() {
        (pct as f64).clamp(0.0, 100.0)
    } else {
        0.0
    };
    format!("{} %", format_one_decimal_de(clamped))
}

/// Format a byte count in megabytes with a German decimal comma (for example `"124,3 MB"`).
pub fn format_memory_mb_de(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    format!("{} MB", format_one_decimal_de(mb))
}

/// Format disk throughput in MB/s with a German decimal comma (for example `"0,0 MB/s"`).
pub fn format_disk_mb_s_de(bps: f64) -> String {
    let mb_s = if bps.is_finite() && bps > 0.0 {
        bps / (1024.0 * 1024.0)
    } else {
        0.0
    };
    format!("{} MB/s", format_one_decimal_de(mb_s))
}

/// Format uptime seconds as `D:HH:MM:SS` (for example `"0:04:12:09"`).
pub fn format_uptime(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    let rem_secs = secs % 60;
    format!("{days}:{hours:02}:{mins:02}:{rem_secs:02}")
}

/// Fixed-capacity ring buffer of `f32` samples for Performance tab sparkline graphs.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryRing {
    values: Vec<f32>,
    capacity: usize,
    head: usize,
    len: usize,
}

impl Default for HistoryRing {
    fn default() -> Self {
        Self::new(60)
    }
}

impl HistoryRing {
    /// Create a new empty ring buffer holding up to `capacity` samples.
    pub fn new(capacity: usize) -> Self {
        Self {
            values: vec![0.0; capacity],
            capacity,
            head: 0,
            len: 0,
        }
    }

    /// Push a new sample, overwriting the oldest sample when full.
    pub fn push(&mut self, value: f32) {
        if self.capacity == 0 {
            return;
        }
        self.values[self.head] = value;
        self.head = (self.head + 1) % self.capacity;
        if self.len < self.capacity {
            self.len += 1;
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }

    /// Return the most recently pushed sample, if any.
    pub fn latest(&self) -> Option<f32> {
        if self.len == 0 || self.capacity == 0 {
            return None;
        }
        let idx = (self.head + self.capacity - 1) % self.capacity;
        Some(self.values[idx])
    }

    /// Iterate over samples in chronological order (oldest to newest).
    pub fn iter(&self) -> impl Iterator<Item = f32> + '_ {
        let start = if self.len < self.capacity {
            0
        } else {
            self.head
        };
        (0..self.len).map(move |i| self.values[(start + i) % self.capacity])
    }

    /// Collect samples in chronological order (oldest to newest).
    pub fn to_vec(&self) -> Vec<f32> {
        self.iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn proc(
        pid: u32,
        name: &str,
        created: u64,
        cpu_ticks: u64,
        ws_priv: u64,
        priv_bytes: u64,
        io_read: u64,
        io_write: u64,
    ) -> Process {
        Process {
            pid,
            parent_pid: 0,
            name: name.to_string(),
            threads: 4,
            handles: 50,
            session: 1,
            cpu_ticks,
            working_set: ws_priv.max(priv_bytes) + 1024,
            working_set_private: ws_priv,
            private_bytes: priv_bytes,
            created,
            io_read_bytes: io_read,
            io_write_bytes: io_write,
            suspended: false,
        }
    }

    fn row(
        pid: u32,
        name: &str,
        display_name: &str,
        category: ProcessCategory,
        cpu: f32,
        mem: u64,
        disk: f64,
    ) -> ProcessRow {
        ProcessRow {
            pid,
            parent_pid: 0,
            created: 1,
            name: name.to_string(),
            display_name: display_name.to_string(),
            exe_path: None,
            user_name: None,
            arch: None,
            category,
            cpu_percent: cpu,
            memory_bytes: mem,
            working_set_bytes: mem + 1024,
            disk_bytes_per_sec: disk,
            gpu_percent: 0.0,
            net_bytes_per_sec: 0.0,
            threads: 2,
            handles: 20,
            session: 1,
            eco_qos: false,
            suspended: false,
        }
    }

    #[test]
    fn classify_process_respects_windowed_and_windows_lists() {
        let mut windowed = HashSet::new();
        windowed.insert(100);
        windowed.insert(200);

        assert_eq!(
            classify_process(100, "explorer.exe", &windowed),
            ProcessCategory::App
        );
        assert_eq!(
            classify_process(101, "Explorer.EXE", &windowed),
            ProcessCategory::Windows
        );
        assert_eq!(
            classify_process(200, "notepad.exe", &windowed),
            ProcessCategory::App
        );
        assert_eq!(
            classify_process(300, "svchost.exe", &windowed),
            ProcessCategory::Windows
        );
        assert_eq!(
            classify_process(301, "myhelper.exe", &windowed),
            ProcessCategory::Background
        );
        assert_eq!(
            classify_process(0, "System Idle Process", &windowed),
            ProcessCategory::Windows
        );
    }

    #[test]
    fn compute_rows_calculates_cpu_disk_memory_and_skips_idle() {
        let s1 = Snapshot {
            taken_ticks: 0,
            processes: vec![
                proc(0, "System Idle Process", 0, 0, 0, 0, 0, 0),
                proc(10, "chrome.exe", 100, 1_000_000, 500, 900, 1000, 2000),
                proc(20, "reused.exe", 200, 500_000, 0, 777, 100, 100),
            ],
        };
        // 2 seconds elapsed = 20_000_000 ticks, 4 cores => denominator 80_000_000
        // pid 10 used 20_000_000 ticks => 25% whole machine; IO delta 4_000_000 / 2s = 2_000_000 B/s
        // pid 20 changed creation time => treated as new process (0% CPU, 0 B/s)
        let s2 = Snapshot {
            taken_ticks: 20_000_000,
            processes: vec![
                proc(0, "System Idle Process", 0, 100, 0, 0, 0, 0),
                proc(
                    10,
                    "chrome.exe",
                    100,
                    21_000_000,
                    500,
                    900,
                    2_001_000,
                    2_002_000,
                ),
                proc(20, "reused.exe", 999, 9_500_000, 0, 777, 9999, 9999),
                proc(30, "new.exe", 300, 1_000_000, 300, 800, 500, 500),
            ],
        };
        let windowed = HashSet::from([10]);
        let names = HashMap::from([(
            (10, 100),
            (
                "Google Chrome".to_string(),
                Some("C:\\chrome.exe".to_string()),
            ),
        )]);

        let rows = compute_rows(Some(&s1), &s2, 4, &windowed, &names);
        assert_eq!(rows.len(), 3, "pid 0 should be filtered out");

        let chrome = rows.iter().find(|r| r.pid == 10).unwrap();
        assert_eq!(chrome.display_name, "Google Chrome");
        assert_eq!(chrome.exe_path.as_deref(), Some("C:\\chrome.exe"));
        assert_eq!(chrome.category, ProcessCategory::App);
        assert!((chrome.cpu_percent - 25.0).abs() < 0.01);
        assert_eq!(chrome.memory_bytes, 500, "prefers working_set_private");
        assert!((chrome.disk_bytes_per_sec - 2_000_000.0).abs() < 0.01);

        let reused = rows.iter().find(|r| r.pid == 20).unwrap();
        assert_eq!(reused.cpu_percent, 0.0);
        assert_eq!(reused.disk_bytes_per_sec, 0.0);
        assert_eq!(
            reused.memory_bytes, 777,
            "falls back to private_bytes when working_set_private is 0"
        );

        let newp = rows.iter().find(|r| r.pid == 30).unwrap();
        assert_eq!(newp.cpu_percent, 0.0);
        assert_eq!(newp.disk_bytes_per_sec, 0.0);
        assert_eq!(newp.display_name, "new.exe");

        let with_idle = compute_rows_with_idle(Some(&s1), &s2, 4, &windowed, &names, true);
        assert_eq!(with_idle.len(), 4);
        assert!(with_idle.iter().any(|r| r.pid == 0));
    }

    #[test]
    fn compute_rows_without_earlier_snapshot_zeros_rates() {
        let s = Snapshot {
            taken_ticks: 100,
            processes: vec![proc(42, "", 1, 500, 1234, 5678, 100, 200)],
        };
        let rows = compute_rows(None, &s, 8, &HashSet::new(), &HashMap::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].display_name, "PID 42");
        assert_eq!(rows[0].cpu_percent, 0.0);
        assert_eq!(rows[0].disk_bytes_per_sec, 0.0);
        assert_eq!(rows[0].memory_bytes, 1234);
    }

    #[test]
    fn grouping_expand_collapse_and_category_order() {
        let rows = vec![
            row(
                10,
                "chrome.exe",
                "Chrome",
                ProcessCategory::App,
                2.5,
                100,
                50.0,
            ),
            row(
                11,
                "Chrome.EXE",
                "Chrome",
                ProcessCategory::App,
                3.5,
                250,
                25.0,
            ),
            row(
                20,
                "notepad.exe",
                "Notepad",
                ProcessCategory::App,
                1.0,
                50,
                0.0,
            ),
            row(
                30,
                "svchost.exe",
                "Host Process",
                ProcessCategory::Windows,
                0.5,
                80,
                0.0,
            ),
            row(
                31,
                "svchost.exe",
                "Host Process",
                ProcessCategory::Windows,
                0.5,
                40,
                10.0,
            ),
            row(
                40,
                "helper.exe",
                "Helper",
                ProcessCategory::Background,
                0.0,
                20,
                0.0,
            ),
        ];

        let sort = SortSpec::new(SortColumn::Memory);
        assert!(!sort.ascending);

        // Collapsed
        let collapsed = build_processes_tree(&rows, "", sort, &HashSet::new());
        assert_eq!(collapsed.len(), 7);
        assert!(matches!(
            collapsed[0],
            DisplayRow::CategoryHeader {
                category: ProcessCategory::App,
                count: 2
            }
        ));
        match &collapsed[1] {
            DisplayRow::GroupHeader {
                group_key,
                count,
                expanded,
                cpu_percent,
                memory_bytes,
                disk_bytes_per_sec,
                ..
            } => {
                assert_eq!(group_key, "app:chrome.exe");
                assert_eq!(*count, 2);
                assert!(!expanded);
                assert!((*cpu_percent - 6.0).abs() < 0.01);
                assert_eq!(*memory_bytes, 350);
                assert!((*disk_bytes_per_sec - 75.0).abs() < 0.01);
            }
            other => panic!("expected chrome GroupHeader, got {other:?}"),
        }
        assert!(matches!(
            &collapsed[2],
            DisplayRow::SingleProcess(r) if r.pid == 20
        ));
        assert!(matches!(
            collapsed[3],
            DisplayRow::CategoryHeader {
                category: ProcessCategory::Background,
                count: 1
            }
        ));
        assert!(matches!(
            &collapsed[4],
            DisplayRow::SingleProcess(r) if r.pid == 40
        ));
        assert!(matches!(
            collapsed[5],
            DisplayRow::CategoryHeader {
                category: ProcessCategory::Windows,
                count: 1
            }
        ));
        assert!(matches!(
            &collapsed[6],
            DisplayRow::GroupHeader {
                count: 2,
                expanded: false,
                ..
            }
        ));

        // Expanded chrome group only
        let expanded_set = HashSet::from(["app:chrome.exe".to_string()]);
        let expanded = build_processes_tree(&rows, "", sort, &expanded_set);
        assert_eq!(expanded.len(), 9);
        assert!(matches!(
            &expanded[1],
            DisplayRow::GroupHeader { expanded: true, .. }
        ));
        assert!(matches!(
            &expanded[2],
            DisplayRow::ChildProcess(r) if r.pid == 11
        ));
        assert!(matches!(
            &expanded[3],
            DisplayRow::ChildProcess(r) if r.pid == 10
        ));
    }

    #[test]
    fn sorting_defaults_toggle_and_tie_breaker() {
        assert!(SortColumn::Name.default_ascending());
        assert!(SortColumn::Pid.default_ascending());
        assert!(!SortColumn::Cpu.default_ascending());
        assert!(!SortColumn::Memory.default_ascending());
        assert!(!SortColumn::Disk.default_ascending());
        assert!(!SortColumn::Network.default_ascending());
        assert!(!SortColumn::Gpu.default_ascending());
        assert!(!SortColumn::Threads.default_ascending());
        assert!(!SortColumn::Handles.default_ascending());

        let mut spec = SortSpec::new(SortColumn::Cpu);
        assert!(!spec.ascending);
        spec.toggle(SortColumn::Cpu);
        assert!(spec.ascending);
        spec.toggle(SortColumn::Name);
        assert_eq!(spec.column, SortColumn::Name);
        assert!(spec.ascending);

        let rows = vec![
            row(30, "b.exe", "beta", ProcessCategory::App, 5.0, 100, 0.0),
            row(10, "a.exe", "Alpha", ProcessCategory::App, 5.0, 100, 0.0),
            row(5, "a.exe", "alpha", ProcessCategory::App, 5.0, 100, 0.0),
        ];
        // Same CPU => tie-break by case-insensitive name asc, then pid asc.
        let sorted = build_details_rows(&rows, "", SortSpec::new(SortColumn::Cpu));
        let pids: Vec<u32> = sorted.iter().map(|r| r.pid).collect();
        assert_eq!(pids, vec![5, 10, 30]);
    }

    #[test]
    fn details_rows_sort_by_image_name_not_display_name() {
        let rows = vec![
            row(
                100,
                "services.exe",
                "Anwendung fuer Dienste und Controller",
                ProcessCategory::Windows,
                0.0,
                100,
                0.0,
            ),
            row(
                200,
                "AppActions.exe",
                "AppActions",
                ProcessCategory::Background,
                0.0,
                100,
                0.0,
            ),
            row(
                300,
                "AI OS.exe",
                "AI OS",
                ProcessCategory::Background,
                0.0,
                100,
                0.0,
            ),
        ];
        let sorted = build_details_rows(&rows, "", SortSpec::new(SortColumn::Name));
        let names: Vec<&str> = sorted.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, vec!["AI OS.exe", "AppActions.exe", "services.exe"]);
    }

    #[test]
    fn filter_is_case_insensitive_and_matches_pid() {
        let rows = vec![
            row(
                1234,
                "chrome.exe",
                "Google Chrome",
                ProcessCategory::App,
                1.0,
                100,
                0.0,
            ),
            row(
                5678,
                "code.exe",
                "Visual Studio Code",
                ProcessCategory::App,
                1.0,
                100,
                0.0,
            ),
        ];
        let by_name = build_details_rows(&rows, "CHROME", SortSpec::new(SortColumn::Name));
        assert_eq!(by_name.len(), 1);
        assert_eq!(by_name[0].pid, 1234);

        let by_display =
            build_details_rows(&rows, "visual studio", SortSpec::new(SortColumn::Name));
        assert_eq!(by_display.len(), 1);
        assert_eq!(by_display[0].pid, 5678);

        let by_pid = build_details_rows(&rows, "678", SortSpec::new(SortColumn::Pid));
        assert_eq!(by_pid.len(), 1);
        assert_eq!(by_pid[0].pid, 5678);
    }

    #[test]
    fn heat_levels_cover_all_buckets() {
        assert_eq!(heat_level_cpu(0.0), 0);
        assert_eq!(heat_level_cpu(0.4), 0);
        assert_eq!(heat_level_cpu(1.0), 1);
        assert_eq!(heat_level_cpu(6.3), 1);
        assert_eq!(heat_level_cpu(15.0), 2);
        assert_eq!(heat_level_cpu(30.0), 3);
        assert_eq!(heat_level_cpu(55.0), 4);
        assert_eq!(heat_level_cpu(f32::NAN), 0);

        let total = 1_000;
        assert_eq!(heat_level_memory(0, total), 0);
        assert_eq!(heat_level_memory(50, 0), 0);
        assert_eq!(heat_level_memory(5, total), 0);
        assert_eq!(heat_level_memory(20, total), 1);
        assert_eq!(heat_level_memory(134, total), 1);
        assert_eq!(heat_level_memory(250, total), 2);
        assert_eq!(heat_level_memory(450, total), 3);
        assert_eq!(heat_level_memory(750, total), 4);

        let mib = 1024 * 1024;
        let total_64g = 64 * 1024 * mib;
        assert_eq!(heat_level_memory(260 * mib, total_64g), 0);
        assert_eq!(heat_level_memory(262 * mib, total_64g), 1);
        assert_eq!(heat_level_memory(8594 * mib, total_64g), 1);

        let mib = 1024.0 * 1024.0;
        assert_eq!(heat_level_disk(0.0), 0);
        assert_eq!(heat_level_disk(0.05 * mib), 0);
        assert_eq!(heat_level_disk(0.5 * mib), 1);
        assert_eq!(heat_level_disk(5.0 * mib), 2);
        assert_eq!(heat_level_disk(20.0 * mib), 3);
        assert_eq!(heat_level_disk(60.0 * mib), 4);
        assert_eq!(heat_level_disk(f64::NAN), 0);
    }

    #[test]
    fn german_formatters_and_uptime() {
        assert_eq!(format_percent_de(0.0), "0,0 %");
        assert_eq!(format_percent_de(-0.01), "0,0 %");
        assert_eq!(format_percent_de(12.4), "12,4 %");
        assert_eq!(format_percent_de(150.0), "100,0 %");

        let bytes = (124.3 * 1024.0 * 1024.0) as u64;
        assert_eq!(format_memory_mb_de(bytes), "124,3 MB");
        assert_eq!(format_memory_mb_de(0), "0,0 MB");

        assert_eq!(format_disk_mb_s_de(0.0), "0,0 MB/s");
        assert_eq!(format_disk_mb_s_de(-5.0), "0,0 MB/s");
        assert_eq!(format_disk_mb_s_de(3.5 * 1024.0 * 1024.0), "3,5 MB/s");

        assert_eq!(format_uptime(0), "0:00:00:00");
        assert_eq!(format_uptime(4 * 3600 + 12 * 60 + 9), "0:04:12:09");
        assert_eq!(format_uptime(2 * 86_400 + 3600 + 5), "2:01:00:05");
    }

    #[test]
    fn history_ring_wraps_chronologically() {
        let mut ring = HistoryRing::new(3);
        assert!(ring.is_empty());
        assert_eq!(ring.latest(), None);

        ring.push(1.0);
        ring.push(2.0);
        assert_eq!(ring.len(), 2);
        assert_eq!(ring.latest(), Some(2.0));
        assert_eq!(ring.to_vec(), vec![1.0, 2.0]);

        ring.push(3.0);
        assert_eq!(ring.to_vec(), vec![1.0, 2.0, 3.0]);

        ring.push(4.0);
        assert_eq!(ring.len(), 3);
        assert_eq!(ring.latest(), Some(4.0));
        assert_eq!(ring.to_vec(), vec![2.0, 3.0, 4.0]);

        ring.clear();
        assert!(ring.is_empty());
        assert_eq!(ring.latest(), None);

        let mut zero = HistoryRing::new(0);
        zero.push(5.0);
        assert!(zero.is_empty());
        assert_eq!(zero.latest(), None);
        assert!(zero.to_vec().is_empty());
    }

    #[test]
    fn extra_metrics_group_aggregation_and_sorting() {
        let mut rows = vec![
            row(
                10,
                "chrome.exe",
                "Chrome",
                ProcessCategory::App,
                1.0,
                100,
                0.0,
            ),
            row(
                11,
                "chrome.exe",
                "Chrome",
                ProcessCategory::App,
                2.0,
                200,
                0.0,
            ),
            row(20, "game.exe", "Game", ProcessCategory::App, 10.0, 500, 0.0),
        ];
        let gpu = HashMap::from([(10, 12.5), (11, 20.0), (20, 150.0)]);
        let net = HashMap::from([(10, 125_000.0), (11, 250_000.0), (20, -50.0)]);
        let meta = HashMap::from([(
            (10, 1),
            ProcessMeta {
                user_name: Some("derfa".to_string()),
                arch: Some("x64"),
                eco_qos: Some(true),
            },
        )]);

        apply_extra_metrics(&mut rows, &gpu, &net, &meta);
        assert_eq!(rows[0].user_name.as_deref(), Some("derfa"));
        assert_eq!(rows[0].arch, Some("x64"));
        assert!(rows[0].eco_qos);
        assert!((rows[0].gpu_percent - 12.5).abs() < 0.01);
        assert!((rows[2].gpu_percent - 100.0).abs() < 0.01);
        assert_eq!(rows[2].net_bytes_per_sec, 0.0);

        // Sort by GPU descending: game (100%) before chrome group (32.5%).
        let gpu_tree =
            build_processes_tree(&rows, "", SortSpec::new(SortColumn::Gpu), &HashSet::new());
        assert!(matches!(
            &gpu_tree[1],
            DisplayRow::SingleProcess(r) if r.pid == 20
        ));
        assert!(matches!(
            &gpu_tree[2],
            DisplayRow::GroupHeader {
                gpu_percent,
                net_bytes_per_sec,
                ..
            } if (*gpu_percent - 32.5).abs() < 0.01 && (*net_bytes_per_sec - 375_000.0).abs() < 0.01
        ));

        // Sort by Network descending: chrome group (375_000 B/s) before game (0 B/s).
        let net_tree = build_processes_tree(
            &rows,
            "",
            SortSpec::new(SortColumn::Network),
            &HashSet::new(),
        );
        assert!(matches!(
            &net_tree[1],
            DisplayRow::GroupHeader { name, .. } if name == "Chrome"
        ));
        assert!(matches!(
            &net_tree[2],
            DisplayRow::SingleProcess(r) if r.pid == 20
        ));

        // Details sort by GPU and Network.
        let det_gpu = build_details_rows(&rows, "", SortSpec::new(SortColumn::Gpu));
        assert_eq!(
            det_gpu.iter().map(|r| r.pid).collect::<Vec<_>>(),
            vec![20, 11, 10]
        );
        let det_net = build_details_rows(&rows, "", SortSpec::new(SortColumn::Network));
        assert_eq!(
            det_net.iter().map(|r| r.pid).collect::<Vec<_>>(),
            vec![11, 10, 20]
        );
    }

    #[test]
    fn gpu_and_net_heat_levels_and_formatter() {
        assert_eq!(heat_level_gpu(0.0), 0);
        assert_eq!(heat_level_gpu(0.49), 0);
        assert_eq!(heat_level_gpu(0.5), 1);
        assert_eq!(heat_level_gpu(10.0), 2);
        assert_eq!(heat_level_gpu(25.0), 3);
        assert_eq!(heat_level_gpu(50.0), 4);
        assert_eq!(heat_level_gpu(f32::NAN), 0);

        // 1 MBit/s = 125_000 bytes/s
        assert_eq!(heat_level_net(0.0), 0);
        assert_eq!(heat_level_net(10_000.0), 0); // 0.08 MBit/s
        assert_eq!(heat_level_net(62_500.0), 1); // 0.5 MBit/s
        assert_eq!(heat_level_net(625_000.0), 2); // 5 MBit/s
        assert_eq!(heat_level_net(6_250_000.0), 3); // 50 MBit/s
        assert_eq!(heat_level_net(15_000_000.0), 4); // 120 MBit/s
        assert_eq!(heat_level_net(f64::INFINITY), 0);

        assert_eq!(format_net_mbps_de(0.0), "0 MBit/s");
        assert_eq!(format_net_mbps_de(-100.0), "0 MBit/s");
        assert_eq!(format_net_mbps_de(f64::NAN), "0 MBit/s");
        assert_eq!(format_net_mbps_de(5_000.0), "0 MBit/s"); // 0.04 MBit/s < 0.05
        assert_eq!(format_net_mbps_de(12_500.0), "0,1 MBit/s"); // 0.1 MBit/s
        assert_eq!(format_net_mbps_de(1_550_000.0), "12,4 MBit/s"); // 12.4 MBit/s
    }

    #[test]
    fn details_sort_matches_windows_locale_order_for_underscores() {
        let rows = vec![
            row(
                1,
                "asus_framework.exe",
                "asus_framework.exe",
                ProcessCategory::Background,
                0.0,
                1,
                0.0,
            ),
            row(
                2,
                "AsusFanControlService.exe",
                "AsusFanControlService.exe",
                ProcessCategory::Background,
                0.0,
                1,
                0.0,
            ),
            row(
                3,
                "AsusCertService.exe",
                "AsusCertService.exe",
                ProcessCategory::Background,
                0.0,
                1,
                0.0,
            ),
        ];
        let sorted = build_details_rows(&rows, "", SortSpec::new(SortColumn::Name));
        let names: Vec<&str> = sorted.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "AsusCertService.exe",
                "AsusFanControlService.exe",
                "asus_framework.exe",
            ]
        );
    }
}
