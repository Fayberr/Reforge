//! Portable Task Manager state, layout geometry, hit-testing, keyboard navigation, and formatting.

use std::cmp::Ordering;
use std::collections::HashSet;

use reforge_kit::{scrollbar::TrackRect, settings::WindowRect};
use reforge_procs::{
    AppHistoryRow, AppHistorySort, AppHistoryTracker, DisplayRow, HistoryRing, MemoryDetails,
    PerfSample, ProcessCategory, ProcessRow, ServiceEntry, ServiceStatus, SortColumn, SortSpec,
    StartupEntry, StartupStatus, SystemSummary, UserSessionRow, build_details_rows,
    build_processes_tree,
};
use serde::{Deserialize, Serialize};

use crate::theme;

/// Integer rectangle `(x, y, w, h)` in client coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn right(self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(self) -> i32 {
        self.y + self.h
    }

    pub const fn contains(self, px: i32, py: i32) -> bool {
        self.w > 0
            && self.h > 0
            && px >= self.x
            && px < self.right()
            && py >= self.y
            && py < self.bottom()
    }

    pub const fn to_dirty(self) -> (i32, i32, i32, i32) {
        (self.x, self.y, self.right(), self.bottom())
    }
}

/// Navigation pages matching Windows 11 German Task Manager.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Page {
    #[default]
    Processes,
    Performance,
    AppHistory,
    Startup,
    Users,
    Details,
    Services,
    Settings,
}

impl Page {
    /// The 7 primary rail items in measured vertical order.
    pub const NAV_ITEMS: [Page; 7] = [
        Self::Processes,
        Self::Performance,
        Self::AppHistory,
        Self::Startup,
        Self::Users,
        Self::Details,
        Self::Services,
    ];

    /// Exact German label shown in the navigation rail and command bar title.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Processes => "Prozesse",
            Self::Performance => "Leistung",
            Self::AppHistory => "App-Verlauf",
            Self::Startup => "Autostart von Apps",
            Self::Users => "Benutzer",
            Self::Details => "Details",
            Self::Services => "Dienste",
            Self::Settings => "Einstellungen",
        }
    }

    /// Segoe Fluent Icons glyph string for the navigation item.
    pub const fn glyph(self) -> &'static str {
        match self {
            Self::Processes => theme::GLYPH_PROCESSES,
            Self::Performance => theme::GLYPH_PERFORMANCE,
            Self::AppHistory => theme::GLYPH_APP_HISTORY,
            Self::Startup => theme::GLYPH_STARTUP,
            Self::Users => theme::GLYPH_USERS,
            Self::Details => theme::GLYPH_DETAILS,
            Self::Services => theme::GLYPH_NAV_SERVICES,
            Self::Settings => theme::GLYPH_SETTINGS,
        }
    }

    /// Parse a CLI tab name (`processes`, `details`, `performance`, etc.).
    pub fn from_cli(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "processes" | "prozesse" => Some(Self::Processes),
            "performance" | "leistung" => Some(Self::Performance),
            "app-history" | "apphistory" => Some(Self::AppHistory),
            "startup" | "autostart" => Some(Self::Startup),
            "users" | "benutzer" => Some(Self::Users),
            "details" => Some(Self::Details),
            "services" | "dienste" => Some(Self::Services),
            "settings" | "einstellungen" => Some(Self::Settings),
            _ => None,
        }
    }

    /// Honest German summary text for pages not yet backed by dedicated system readers.
    pub const fn placeholder_text(self) -> &'static str {
        match self {
            Self::Settings => "Einstellungen werden automatisch in taskmgr.json gespeichert.",
            Self::Processes
            | Self::Performance
            | Self::AppHistory
            | Self::Startup
            | Self::Users
            | Self::Details
            | Self::Services => "",
        }
    }
}

/// Active resource graph selected on the Performance page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PerfKind {
    Cpu,
    #[default]
    Memory,
    Disk(usize),
    Network,
    Gpu,
}

/// Performance chart history window (`60 Sekunden` or stock default `4 Minuten`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PerfGraphWindow {
    Seconds60,
    #[default]
    Minutes4,
}

impl PerfGraphWindow {
    pub const fn samples(self) -> usize {
        match self {
            Self::Seconds60 => 60,
            Self::Minutes4 => 240,
        }
    }

    pub const fn label_de(self) -> &'static str {
        match self {
            Self::Seconds60 => "60 Sekunden",
            Self::Minutes4 => "4 Minuten",
        }
    }

    pub const fn axis_label(self, speed: RefreshSpeed) -> &'static str {
        if matches!(speed, RefreshSpeed::Paused) {
            return "Angehalten";
        }
        self.label_de()
    }

    pub const fn toggle(self) -> Self {
        match self {
            Self::Seconds60 => Self::Minutes4,
            Self::Minutes4 => Self::Seconds60,
        }
    }
}

/// Slice the newest `window.samples()` items from a history ring buffer snapshot.
pub fn slice_for_window(samples: &[f32], window: PerfGraphWindow) -> &[f32] {
    let cap = window.samples();
    let start = samples.len().saturating_sub(cap);
    &samples[start..]
}

/// Hardware topology and firmware virtualization state for the CPU detail pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuHwInfo {
    pub physical_cores: u32,
    pub logical_cores: u32,
    pub virtualization: bool,
}

/// Live dedicated and shared GPU memory usage in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuMemInfo {
    pub dedicated_used_bytes: u64,
    pub shared_used_bytes: u64,
}

/// Clamp user-resized Processes column widths to safe bounds.
pub fn clamp_proc_col_widths(widths: [i32; 7]) -> [i32; 7] {
    let mut out = widths;
    for w in &mut out {
        *w = (*w).clamp(theme::PROC_COL_MIN_W, theme::PROC_COL_MAX_W);
    }
    out
}

/// Format a Processes Memory cell as either MB value or `%` of total physical RAM.
pub fn format_proc_mem(bytes: u64, total_bytes: u64, as_percent: bool) -> String {
    if as_percent {
        let pct = if total_bytes > 0 {
            (bytes as f64 / total_bytes as f64 * 100.0) as f32
        } else {
            0.0
        };
        format_row_pct_de(pct)
    } else {
        format_memory_mb_de(bytes)
    }
}

/// Format a Processes Disk cell as either MB/s value or `%` active-time share.
pub fn format_proc_disk(bps: f64, total_bps: f64, total_busy_pct: f32, as_percent: bool) -> String {
    if as_percent {
        let pct = if bps.is_finite() && bps > 0.0 && total_bps > 0.0 && total_busy_pct > 0.0 {
            ((bps / total_bps) * total_busy_pct as f64).clamp(0.0, 100.0) as f32
        } else if bps.is_finite() && bps > 0.0 {
            (bps / 100_000_000.0 * 100.0).clamp(0.0, 100.0) as f32
        } else {
            0.0
        };
        format_row_pct_de(pct)
    } else {
        format_disk_de(bps)
    }
}

/// Format a Processes Network cell as either MBit/s value or `%` utilization (1 GBit/s scale).
pub fn format_proc_net(bps: f64, as_percent: bool) -> String {
    if as_percent {
        let mbps = if bps.is_finite() && bps > 0.0 {
            bps * 8.0 / 1_000_000.0
        } else {
            0.0
        };
        format_row_pct_de((mbps / 10.0).clamp(0.0, 100.0) as f32)
    } else {
        let mbps = if bps.is_finite() && bps > 0.0 {
            bps * 8.0 / 1_000_000.0
        } else {
            0.0
        };
        if mbps >= 1000.0 {
            format!("{:.1} GBit/s", mbps / 1000.0).replace('.', ",")
        } else if mbps < 0.05 {
            "0 MBit/s".to_string()
        } else {
            format!("{mbps:.1} MBit/s").replace('.', ",")
        }
    }
}

/// Percent-encode a query string and build a Bing search URL for "Online suchen".
pub fn online_search_url(query: &str) -> String {
    let mut encoded = String::with_capacity(query.len());
    for b in query.trim().bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            encoded.push(b as char);
        } else if b == b' ' {
            encoded.push('+');
        } else {
            encoded.push('%');
            let hex = b"0123456789ABCDEF";
            encoded.push(hex[(b >> 4) as usize] as char);
            encoded.push(hex[(b & 0x0F) as usize] as char);
        }
    }
    format!("https://www.bing.com/search?q={encoded}")
}

/// Replace the matching SAM username in `sessions` with the richer UPN/display name if available.
pub fn apply_user_display_name(
    sessions: &mut [UserSessionRow],
    current_sam: Option<&str>,
    display_name: Option<&str>,
) {
    let Some(disp) = display_name.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let sam = current_sam.map(str::trim).filter(|s| !s.is_empty());
    for s in sessions {
        let matches_sam = sam.is_some_and(|u| s.user_name.eq_ignore_ascii_case(u));
        if matches_sam || (sam.is_none() && !s.user_name.contains('@')) {
            s.user_name = disp.to_string();
        }
    }
}

/// Toggle one CPU index bit inside an affinity mask, refusing to clear the last active CPU.
pub fn toggle_affinity_bit(
    current_mask: usize,
    cpu_idx: usize,
    system_mask: usize,
) -> Option<usize> {
    if cpu_idx >= (usize::BITS as usize) {
        return None;
    }
    let bit = 1usize << cpu_idx;
    if (system_mask & bit) == 0 {
        return None;
    }
    let next = current_mask ^ bit;
    let masked = next & system_mask;
    if masked == 0 { None } else { Some(masked) }
}

/// Compute a bitmask covering `cores` CPUs (clamped to `1..=usize::BITS`).
pub fn affinity_mask_for_count(cores: u32) -> usize {
    let n = cores.clamp(1, usize::BITS);
    if n == usize::BITS {
        usize::MAX
    } else {
        (1usize << n) - 1
    }
}

/// Real-time refresh speed setting matching stock Task Manager Settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RefreshSpeed {
    High,
    #[default]
    Normal,
    Low,
    Paused,
}

impl RefreshSpeed {
    pub const fn interval_ms(self) -> Option<u64> {
        match self {
            Self::High => Some(500),
            Self::Normal => Some(1000),
            Self::Low => Some(2000),
            Self::Paused => None,
        }
    }

    pub const fn label_de(self) -> &'static str {
        match self {
            Self::High => "Hoch (0,5 s)",
            Self::Normal => "Normal (1,0 s)",
            Self::Low => "Niedrig (2,0 s)",
            Self::Paused => "Angehalten",
        }
    }

    pub const fn axis_label(self) -> &'static str {
        match self {
            Self::High => "30 Sekunden",
            Self::Normal => "60 Sekunden",
            Self::Low => "2 Minuten",
            Self::Paused => "Angehalten",
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::High => Self::Normal,
            Self::Normal => Self::Low,
            Self::Low => Self::Paused,
            Self::Paused => Self::High,
        }
    }
}

/// Tracked history and live counters for one physical disk card on the Performance tab.
#[derive(Clone, Debug)]
pub struct DiskCardState {
    pub instance: String,
    pub label: String,
    pub kind: String,
    pub busy_percent: f32,
    pub bytes_per_sec: f64,
    pub history: HistoryRing,
}

/// Sortable columns on the Startup (`Autostart von Apps`) tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StartupSortColumn {
    Name,
    Publisher,
    Status,
}

impl StartupSortColumn {
    pub const fn default_ascending(self) -> bool {
        !matches!(self, Self::Status)
    }
}

/// Active sort spec for the Startup tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartupSortSpec {
    pub column: StartupSortColumn,
    pub ascending: bool,
}

impl StartupSortSpec {
    pub const fn new(column: StartupSortColumn) -> Self {
        Self {
            column,
            ascending: column.default_ascending(),
        }
    }

    pub fn toggle(&mut self, column: StartupSortColumn) {
        if self.column == column {
            self.ascending = !self.ascending;
        } else {
            self.column = column;
            self.ascending = column.default_ascending();
        }
    }
}

/// Sortable columns on the Services (`Dienste`) tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ServiceSortColumn {
    Name,
    Pid,
    Description,
    Status,
    Group,
}

impl ServiceSortColumn {
    pub const fn default_ascending(self) -> bool {
        true
    }
}

/// Active sort spec for the Services tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServiceSortSpec {
    pub column: ServiceSortColumn,
    pub ascending: bool,
}

impl ServiceSortSpec {
    pub const fn new(column: ServiceSortColumn) -> Self {
        Self {
            column,
            ascending: column.default_ascending(),
        }
    }

    pub fn toggle(&mut self, column: ServiceSortColumn) {
        if self.column == column {
            self.ascending = !self.ascending;
        } else {
            self.column = column;
            self.ascending = column.default_ascending();
        }
    }
}

/// Flattened row for the Users (`Benutzer`) tab tree.
#[derive(Clone, Debug, PartialEq)]
pub enum UserDisplayRow {
    Session {
        session_id: u32,
        user_name: String,
        status: String,
        process_count: usize,
        expanded: bool,
        cpu_percent: f32,
        memory_bytes: u64,
        disk_bytes_per_sec: f64,
        net_bytes_per_sec: f64,
    },
    Process(ProcessRow),
}

/// Serializable mirror of `reforge_procs::SortColumn`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SavedSortColumn {
    #[default]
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

impl From<SortColumn> for SavedSortColumn {
    fn from(c: SortColumn) -> Self {
        match c {
            SortColumn::Name => Self::Name,
            SortColumn::Cpu => Self::Cpu,
            SortColumn::Memory => Self::Memory,
            SortColumn::Disk => Self::Disk,
            SortColumn::Network => Self::Network,
            SortColumn::Gpu => Self::Gpu,
            SortColumn::Pid => Self::Pid,
            SortColumn::Threads => Self::Threads,
            SortColumn::Handles => Self::Handles,
        }
    }
}

impl From<SavedSortColumn> for SortColumn {
    fn from(c: SavedSortColumn) -> Self {
        match c {
            SavedSortColumn::Name => Self::Name,
            SavedSortColumn::Cpu => Self::Cpu,
            SavedSortColumn::Memory => Self::Memory,
            SavedSortColumn::Disk => Self::Disk,
            SavedSortColumn::Network => Self::Network,
            SavedSortColumn::Gpu => Self::Gpu,
            SavedSortColumn::Pid => Self::Pid,
            SavedSortColumn::Threads => Self::Threads,
            SavedSortColumn::Handles => Self::Handles,
        }
    }
}

/// Serializable sort specification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSort {
    pub column: SavedSortColumn,
    pub ascending: bool,
}

impl Default for SavedSort {
    fn default() -> Self {
        Self {
            column: SavedSortColumn::Name,
            ascending: true,
        }
    }
}

impl From<SortSpec> for SavedSort {
    fn from(s: SortSpec) -> Self {
        Self {
            column: s.column.into(),
            ascending: s.ascending,
        }
    }
}

impl From<SavedSort> for SortSpec {
    fn from(s: SavedSort) -> Self {
        Self {
            column: s.column.into(),
            ascending: s.ascending,
        }
    }
}

/// Persisted Task Manager settings (`taskmgr.json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskMgrSettings {
    pub window: Option<WindowRect>,
    pub page: Page,
    pub default_page: Page,
    pub refresh_speed: RefreshSpeed,
    pub perf_window: PerfGraphWindow,
    pub always_on_top: bool,
    pub processes_sort: SavedSort,
    pub details_sort: SavedSort,
    pub nav_collapsed: bool,
    pub proc_col_widths: Option<[i32; 7]>,
    pub mem_as_percent: bool,
    pub disk_as_percent: bool,
    pub net_as_percent: bool,
    pub app_history_only_packaged: bool,
}

impl Default for TaskMgrSettings {
    fn default() -> Self {
        Self {
            window: None,
            page: Page::Processes,
            default_page: Page::Processes,
            refresh_speed: RefreshSpeed::Normal,
            perf_window: PerfGraphWindow::Minutes4,
            always_on_top: false,
            processes_sort: SavedSort::from(SortSpec::new(SortColumn::Name)),
            details_sort: SavedSort::from(SortSpec::new(SortColumn::Name)),
            nav_collapsed: false,
            proc_col_widths: None,
            mem_as_percent: false,
            disk_as_percent: false,
            net_as_percent: false,
            app_history_only_packaged: false,
        }
    }
}

/// German section label matching stock Windows 11 Task Manager.
pub const fn category_label_de(category: ProcessCategory) -> &'static str {
    match category {
        ProcessCategory::App => "Apps",
        ProcessCategory::Background => "Hintergrundprozesse",
        ProcessCategory::Windows => "Windows-Prozesse",
    }
}

/// Format an unsigned integer with German dot thousands separators (e.g. `20832` -> `"20.832"`).
pub fn format_int_de(value: u64) -> String {
    let s = value.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(ch);
    }
    out
}

/// Format bytes in KiB with German thousands separators and `" K"` suffix (e.g. `"20.832 K"`).
pub fn format_memory_k_de(bytes: u64) -> String {
    format!("{} K", format_int_de(bytes / 1024))
}

/// Format bytes in MB with German decimal comma and thousands separator (e.g. `"2.707,2 MB"`).
pub fn format_memory_mb_de(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    let tenths = if mb.is_finite() && mb >= 0.0 {
        (mb * 10.0).round() as u64
    } else {
        0
    };
    let whole = tenths / 10;
    let frac = tenths % 10;
    format!("{},{frac} MB", format_int_de(whole))
}

/// Format bytes in GB with one German decimal comma (e.g. `"22,8 GB"`).
pub fn format_memory_gb_de(bytes: u64) -> String {
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    let tenths = if gb.is_finite() && gb >= 0.0 {
        (gb * 10.0).round() as u64
    } else {
        0
    };
    let whole = tenths / 10;
    let frac = tenths % 10;
    format!("{},{frac} GB", format_int_de(whole))
}

/// Format bytes in MB below 1 GiB, otherwise GB, with a German decimal comma.
pub fn format_mem_mb_or_gb_de(bytes: u64) -> String {
    if bytes < 1024 * 1024 * 1024 {
        format_memory_mb_de(bytes)
    } else {
        format_memory_gb_de(bytes)
    }
}

/// Format CPU clock speed in GHz with two German decimal places (e.g. `"3,20 GHz"`).
pub fn format_ghz_de(ghz: f32) -> String {
    let v = if ghz.is_finite() && ghz > 0.0 {
        ghz as f64
    } else {
        0.0
    };
    format!("{v:.2} GHz").replace('.', ",")
}

/// Append `" (32 Bit)"` to 32-bit x86 process display names in the Processes view.
pub fn proc_display_label(name: &str, arch: Option<&'static str>) -> String {
    if arch == Some("x86") && !name.contains("(32 Bit)") && !name.contains("(32 bit)") {
        format!("{name} (32 Bit)")
    } else {
        name.to_string()
    }
}

/// Format a summary percentage in column headers (e.g. `"35%"`).
pub fn format_header_pct(pct: f32) -> String {
    let clamped = if pct.is_finite() {
        pct.clamp(0.0, 100.0).round() as u32
    } else {
        0
    };
    format!("{clamped}%")
}

/// Format a per-row CPU percentage matching stock Processes view (`"0%"` or `"1,3%"`).
pub fn format_row_pct_de(pct: f32) -> String {
    if !pct.is_finite() || pct < 0.05 {
        return "0%".to_string();
    }
    let clamped = pct.clamp(0.0, 100.0) as f64;
    format!("{clamped:.1}%").replace('.', ",")
}

/// Format a Details row CPU integer (`"00"`, `"01"`, `"12"`).
pub fn format_details_cpu(pct: f32) -> String {
    let clamped = if pct.is_finite() {
        pct.clamp(0.0, 99.0).round() as u32
    } else {
        0
    };
    format!("{clamped:02}")
}

/// Format disk throughput matching stock Processes view (`"0 MB/s"` or `"0,1 MB/s"`).
pub fn format_disk_de(bps: f64) -> String {
    let mb_s = if bps.is_finite() && bps > 0.0 {
        bps / (1024.0 * 1024.0)
    } else {
        0.0
    };
    if mb_s < 0.05 {
        "0 MB/s".to_string()
    } else {
        format!("{mb_s:.1} MB/s").replace('.', ",")
    }
}

/// Format a network throughput rate in MBit/s (or GBit/s above 1000 MBit/s) with German comma.
pub fn format_net_rate_de(bps: f64) -> String {
    let mbps = if bps.is_finite() && bps > 0.0 {
        bps * 8.0 / 1_000_000.0
    } else {
        0.0
    };
    if mbps >= 1000.0 {
        format!("{:.1} GBit/s", mbps / 1000.0).replace('.', ",")
    } else if mbps < 0.05 {
        "0,0 MBit/s".to_string()
    } else {
        format!("{mbps:.1} MBit/s").replace('.', ",")
    }
}

/// Format bytes/sec as an integer utilization percent for the Netzwerk header summary.
///
/// Uses a nominal 1 GBit/s scale (`>= 0.05 MBit/s` rounds up to at least `1%`, matching stock
/// Task Manager showing `1%` when light background traffic is present).
pub fn net_util_percent(bps: f64) -> f32 {
    let mbps = if bps.is_finite() && bps > 0.0 {
        bps * 8.0 / 1_000_000.0
    } else {
        0.0
    };
    if mbps < 0.05 {
        0.0
    } else {
        (mbps / 10.0).ceil().clamp(1.0, 100.0) as f32
    }
}

/// Computed client-area layout for the current window size and navigation rail state.
#[derive(Clone, Debug)]
pub struct Layout {
    pub width: i32,
    pub height: i32,
    pub nav_collapsed: bool,
    pub top_bar: Rect,
    pub search_box: Rect,
    pub nav_rail: Rect,
    pub hamburger_btn: Rect,
    pub nav_items: [Rect; 7],
    pub settings_item: Rect,
    pub panel: Rect,
    pub cmd_bar: Rect,
    pub more_btn: Rect,
    pub run_task_btn: Rect,
    /// Bit `page as u16` is set when that page's command buttons are icon-only.
    compact_pages: u16,
    pub end_task_btn: Rect,
    pub eff_mode_btn: Rect,
    pub startup_enable_btn: Rect,
    pub startup_disable_btn: Rect,
    pub startup_props_btn: Rect,
    pub users_disconnect_btn: Rect,
    pub users_manage_btn: Rect,
    pub svc_start_btn: Rect,
    pub svc_stop_btn: Rect,
    pub svc_restart_btn: Rect,
    pub open_services_btn: Rect,
    pub app_history_reset_link: Rect,
    pub settings_cards: [Rect; 4],
    pub proc_header_bar: Rect,
    pub proc_cols: [(Option<SortColumn>, Rect); 7],
    pub details_header_bar: Rect,
    pub details_cols: [(Option<SortColumn>, Rect); 8],
    pub app_history_header_bar: Rect,
    pub app_history_cols: [(Option<AppHistorySort>, Rect); 4],
    pub startup_header_bar: Rect,
    pub startup_cols: [(Option<StartupSortColumn>, Rect); 4],
    pub users_header_bar: Rect,
    pub users_cols: [Rect; 6],
    pub services_header_bar: Rect,
    pub services_cols: [(Option<ServiceSortColumn>, Rect); 5],
    pub proc_list_area: Rect,
    pub details_list_area: Rect,
    pub app_history_list_area: Rect,
    pub startup_list_area: Rect,
    pub users_list_area: Rect,
    pub services_list_area: Rect,
    pub perf_chart: Rect,
    pub perf_left_x: i32,
    pub perf_card_w: i32,
    pub perf_top_y: i32,
}

impl Layout {
    /// Compute all panel, rail, header, button, and list rectangles from `(width, height)`.
    pub fn compute(width: i32, height: i32, nav_collapsed: bool) -> Self {
        Self::compute_with_cols(width, height, nav_collapsed, theme::PROC_COL_WIDTHS)
    }

    /// Compute layout using custom Processes column widths.
    pub fn compute_with_cols(
        width: i32,
        height: i32,
        nav_collapsed: bool,
        raw_proc_cols: [i32; 7],
    ) -> Self {
        let proc_widths = clamp_proc_col_widths(raw_proc_cols);
        let w = width.max(1);
        let h = height.max(1);
        let top_bar = Rect::new(0, 0, w, theme::TOP_BAR_H);

        let search_w = theme::SEARCH_W.min((w - 160).max(120));
        let search_x = ((w - 28 - search_w) / 2).max(16);
        let search_y = (theme::TOP_BAR_H - theme::SEARCH_H) / 2;
        let search_box = Rect::new(search_x, search_y, search_w, theme::SEARCH_H);

        let nav_w = if nav_collapsed {
            theme::NAV_W_COLLAPSED
        } else {
            theme::NAV_W_EXPANDED
        };
        let nav_rail = Rect::new(0, theme::TOP_BAR_H, nav_w, (h - theme::TOP_BAR_H).max(0));
        let hamburger_btn = Rect::new(
            theme::NAV_ITEM_X,
            theme::TOP_BAR_H + theme::HAMBURGER_TOP_OFFSET,
            theme::HAMBURGER_W,
            theme::HAMBURGER_H,
        );

        let item_w = (nav_w - 2 * theme::NAV_ITEM_X).max(theme::HAMBURGER_W);
        let items_top = theme::TOP_BAR_H + theme::NAV_ITEMS_TOP_OFFSET;
        let mut nav_items = [Rect::default(); 7];
        for (i, slot) in nav_items.iter_mut().enumerate() {
            *slot = Rect::new(
                theme::NAV_ITEM_X,
                items_top + i as i32 * theme::NAV_ITEM_PITCH,
                item_w,
                theme::NAV_ITEM_H,
            );
        }
        let settings_y = (h - theme::NAV_ITEM_H - theme::NAV_FOOTER_BOTTOM_MARGIN).max(items_top);
        let settings_item = Rect::new(theme::NAV_ITEM_X, settings_y, item_w, theme::NAV_ITEM_H);

        let panel_x = nav_w + 1;
        let panel_y = theme::TOP_BAR_H + 1;
        let panel_w = (w - panel_x).max(0);
        let panel_h = (h - panel_y).max(0);
        let panel = Rect::new(panel_x, panel_y, panel_w, panel_h);
        let cmd_bar = Rect::new(panel_x, panel_y, panel_w, theme::CMD_BAR_H);

        let more_w = 36;
        let btn_gap = 10;
        let right_pad = 8;

        let more_x = (w - right_pad - more_w).max(panel_x + 80);
        let more_btn = Rect::new(more_x, panel_y, more_w, theme::CMD_BAR_H);

        // A page whose labelled buttons would run into its title shows icons only. The numbers
        // are the title width plus the labelled button row, both measured from the panel edges.
        let compact = |title_w: i32, row_w: i32| more_x - row_w < panel_x + 16 + title_w + 12;
        let narrow_processes = compact(60, 423);
        let narrow_details = compact(48, 293);
        let narrow_startup = compact(125, 514);
        let narrow_users = compact(62, 458);
        let narrow_services = compact(50, 599);
        let width = |narrow: bool, full: i32| if narrow { theme::CMD_ICON_W } else { full };
        let compact_pages = [
            (Page::Processes, narrow_processes),
            (Page::Details, narrow_details),
            (Page::Startup, narrow_startup),
            (Page::Users, narrow_users),
            (Page::Services, narrow_services),
        ]
        .iter()
        .filter(|(_, narrow)| *narrow)
        .fold(0_u16, |mask, (page, _)| mask | 1 << *page as u16);

        let run_w = 161;
        let end_w = width(narrow_processes || narrow_details, 111);
        let eff_w = width(narrow_processes, 119);
        let st_props_w = width(narrow_startup, 113);
        let st_enable_w = width(narrow_startup, 103);
        let st_disable_w = width(narrow_startup, 106);
        let usr_disc_w = width(narrow_users, 82);
        let usr_manage_w = width(narrow_users, 184);
        let open_svc_w = width(narrow_services, 117);
        let svc_restart_w = width(narrow_services, 107);
        let svc_stop_w = width(narrow_services, 96);
        let svc_start_w = width(narrow_services, 87);

        // Processes: Run | End | Efficiency | ...
        let eff_x = (more_x - btn_gap - eff_w).max(panel_x + 80);
        let eff_mode_btn = Rect::new(eff_x, panel_y, eff_w, theme::CMD_BAR_H);
        let end_x = (more_x - btn_gap - end_w).max(panel_x + 80);
        let run_x = (end_x - btn_gap - run_w).max(panel_x + 80);
        let run_task_btn = Rect::new(run_x, panel_y, run_w, theme::CMD_BAR_H);
        let end_task_btn = Rect::new(end_x, panel_y, end_w, theme::CMD_BAR_H);

        // Startup: Run | Enable | Disable | Properties | ...
        let st_props_x = (more_x - btn_gap - st_props_w).max(panel_x + 80);
        let st_disable_x = (st_props_x - btn_gap - st_disable_w).max(panel_x + 80);
        let st_enable_x = (st_disable_x - st_enable_w).max(panel_x + 80);
        let startup_props_btn = Rect::new(st_props_x, panel_y, st_props_w, theme::CMD_BAR_H);
        let startup_enable_btn = Rect::new(st_enable_x, panel_y, st_enable_w, theme::CMD_BAR_H);
        let startup_disable_btn = Rect::new(st_disable_x, panel_y, st_disable_w, theme::CMD_BAR_H);

        // Users: Run | Disconnect | Manage accounts | ...
        let usr_manage_x = (more_x - btn_gap - usr_manage_w).max(panel_x + 80);
        let usr_disc_x = (usr_manage_x - btn_gap - usr_disc_w).max(panel_x + 80);
        let users_manage_btn = Rect::new(usr_manage_x, panel_y, usr_manage_w, theme::CMD_BAR_H);
        let users_disconnect_btn = Rect::new(usr_disc_x, panel_y, usr_disc_w, theme::CMD_BAR_H);

        // Services: Run | Start | Stop | Restart | Open Services | ...
        let open_svc_x = (more_x - btn_gap - open_svc_w).max(panel_x + 80);
        let open_services_btn = Rect::new(open_svc_x, panel_y, open_svc_w, theme::CMD_BAR_H);
        let svc_restart_x = (open_svc_x - btn_gap - svc_restart_w).max(panel_x + 80);
        let svc_stop_x = (svc_restart_x - svc_stop_w).max(panel_x + 80);
        let svc_start_x = (svc_stop_x - svc_start_w).max(panel_x + 80);
        let svc_start_btn = Rect::new(svc_start_x, panel_y, svc_start_w, theme::CMD_BAR_H);
        let svc_stop_btn = Rect::new(svc_stop_x, panel_y, svc_stop_w, theme::CMD_BAR_H);
        let svc_restart_btn = Rect::new(svc_restart_x, panel_y, svc_restart_w, theme::CMD_BAR_H);

        // Settings cards (4 Win11 stacked cards).
        let set_x = panel_x + 24;
        let set_w = (panel_w - 48).clamp(240, 820);
        let set_y0 = cmd_bar.bottom() + 26;
        let set_h = 72;
        let set_gap = 8;
        let settings_cards = [
            Rect::new(set_x, set_y0, set_w, set_h),
            Rect::new(set_x, set_y0 + set_h + set_gap, set_w, set_h),
            Rect::new(set_x, set_y0 + 2 * (set_h + set_gap), set_w, set_h),
            Rect::new(set_x, set_y0 + 3 * (set_h + set_gap), set_w, set_h),
        ];

        // Processes header and list area (1 px divider line directly under command bar).
        let hdr_y = cmd_bar.bottom() + 2;
        let proc_header_bar = Rect::new(
            panel_x + 1,
            hdr_y,
            (panel_w - 1).max(0),
            theme::PROC_HEADER_H,
        );
        let proc_sort_map: [Option<SortColumn>; 7] = [
            Some(SortColumn::Name),
            None,
            Some(SortColumn::Gpu),
            Some(SortColumn::Cpu),
            Some(SortColumn::Memory),
            Some(SortColumn::Disk),
            Some(SortColumn::Network),
        ];
        // Fit all 7 Processes columns inside narrow windows (e.g. 800x600) without clipping.
        // At 1024x700 and wider (`avail >= 719`), stock widths are used unchanged.
        let proc_avail = (panel_w - theme::SCROLLBAR_W - 1).max(280);
        let proc_total: i32 = proc_widths.iter().sum();
        let effective_proc_widths = if proc_total > proc_avail && proc_total > 0 {
            let mut scaled = [0i32; 7];
            let mut used = 0i32;
            for (i, &cw) in proc_widths.iter().enumerate() {
                let sw = ((cw as i64 * proc_avail as i64) / proc_total as i64) as i32;
                let floor = if i == 0 {
                    96
                } else if i == 1 {
                    52
                } else {
                    46
                };
                scaled[i] = sw.max(floor);
                used += scaled[i];
            }
            if used > proc_avail {
                scaled[0] = (scaled[0] - (used - proc_avail)).max(72);
            }
            scaled
        } else {
            proc_widths
        };
        let mut proc_cols = [(None, Rect::default()); 7];
        let mut cx = proc_header_bar.x;
        for i in 0..7 {
            let cw = effective_proc_widths[i];
            proc_cols[i] = (
                proc_sort_map[i],
                Rect::new(cx, hdr_y, cw, theme::PROC_HEADER_H),
            );
            cx += cw;
        }
        let proc_list_y = proc_header_bar.bottom() + 2;
        let proc_list_area = Rect::new(
            panel_x + 1,
            proc_list_y,
            (panel_w - 1).max(0),
            (h - proc_list_y).max(0),
        );

        // Details header and list area (8 stock columns matching dark-de-details.png).
        let details_header_bar = Rect::new(
            panel_x + 1,
            hdr_y,
            (panel_w - 1).max(0),
            theme::DETAILS_HEADER_H,
        );
        let det_sort_map: [Option<SortColumn>; 8] = [
            Some(SortColumn::Name),
            Some(SortColumn::Pid),
            None,
            None,
            Some(SortColumn::Cpu),
            Some(SortColumn::Memory),
            None,
            None,
        ];
        let mut details_cols = [(None, Rect::default()); 8];
        let mut dx = details_header_bar.x;
        for i in 0..7 {
            let cw = theme::DETAILS_FIXED_WIDTHS[i];
            details_cols[i] = (
                det_sort_map[i],
                Rect::new(dx, hdr_y, cw, theme::DETAILS_HEADER_H),
            );
            dx += cw;
        }
        let desc_w = (w - dx - theme::SCROLLBAR_W).max(80);
        details_cols[7] = (None, Rect::new(dx, hdr_y, desc_w, theme::DETAILS_HEADER_H));
        let det_list_y = details_header_bar.bottom() + 2;
        let details_list_area = Rect::new(
            panel_x + 1,
            det_list_y,
            (panel_w - 1).max(0),
            (h - det_list_y).max(0),
        );

        // App History banner, reset link, `34 px` header (`y=160..194`), `28 px` rows.
        let app_history_reset_link = Rect::new(panel_x + 16, hdr_y + 29, 165, 19);
        let ah_hdr_y = hdr_y + theme::APP_HISTORY_BANNER_H;
        let app_history_header_bar = Rect::new(
            panel_x + 1,
            ah_hdr_y,
            (panel_w - 1).max(0),
            theme::APP_HISTORY_HEADER_H,
        );
        let ah_sort_map: [Option<AppHistorySort>; 4] = [
            Some(AppHistorySort::Name),
            Some(AppHistorySort::CpuTime),
            Some(AppHistorySort::NetBytes),
            None,
        ];
        let mut app_history_cols = [(None, Rect::default()); 4];
        let mut ax = app_history_header_bar.x;
        for i in 0..4 {
            let cw = theme::APP_HISTORY_COL_WIDTHS[i];
            app_history_cols[i] = (
                ah_sort_map[i],
                Rect::new(ax, ah_hdr_y, cw, theme::APP_HISTORY_HEADER_H),
            );
            ax += cw;
        }
        let ah_list_y = app_history_header_bar.bottom() + 1;
        let app_history_list_area = Rect::new(
            panel_x + 1,
            ah_list_y,
            (panel_w - 1).max(0),
            (h - ah_list_y).max(0),
        );

        // Startup header and list area (BIOS banner + `34 px` header at `y=151`, `28 px` rows).
        let st_hdr_y = hdr_y + theme::STARTUP_BANNER_H;
        let startup_header_bar = Rect::new(
            panel_x + 1,
            st_hdr_y,
            (panel_w - 1).max(0),
            theme::STARTUP_HEADER_H,
        );
        let st_sort_map: [Option<StartupSortColumn>; 4] = [
            Some(StartupSortColumn::Name),
            Some(StartupSortColumn::Publisher),
            Some(StartupSortColumn::Status),
            None,
        ];
        let mut startup_cols = [(None, Rect::default()); 4];
        let mut sx = startup_header_bar.x;
        for i in 0..4 {
            let cw = theme::STARTUP_COL_WIDTHS[i];
            startup_cols[i] = (
                st_sort_map[i],
                Rect::new(sx, st_hdr_y, cw, theme::STARTUP_HEADER_H),
            );
            sx += cw;
        }
        let st_list_y = startup_header_bar.bottom() + 1;
        let startup_list_area = Rect::new(
            panel_x + 1,
            st_list_y,
            (panel_w - 1).max(0),
            (h - st_list_y).max(0),
        );

        // Users header and list area (`48 px` header, `28 px` rows).
        let users_header_bar = Rect::new(
            panel_x + 1,
            hdr_y,
            (panel_w - 1).max(0),
            theme::USERS_HEADER_H,
        );
        let mut users_cols = [Rect::default(); 6];
        let mut ux = users_header_bar.x;
        for (slot, &cw) in users_cols.iter_mut().zip(&theme::USERS_COL_WIDTHS) {
            *slot = Rect::new(ux, hdr_y, cw, theme::USERS_HEADER_H);
            ux += cw;
        }
        let u_list_y = users_header_bar.bottom() + 1;
        let users_list_area = Rect::new(
            panel_x + 1,
            u_list_y,
            (panel_w - 1).max(0),
            (h - u_list_y).max(0),
        );

        // Services header and list area (`24 px` header, `25 px` rows).
        let services_header_bar = Rect::new(
            panel_x + 1,
            hdr_y,
            (panel_w - 1).max(0),
            theme::SERVICES_HEADER_H,
        );
        let svc_desc_w = (w
            - services_header_bar.x
            - theme::SCROLLBAR_W
            - theme::SERVICES_COL_NAME_W
            - theme::SERVICES_COL_PID_W
            - theme::SERVICES_COL_STATUS_W
            - theme::SERVICES_COL_GROUP_W)
            .max(120);
        let svc_widths = [
            theme::SERVICES_COL_NAME_W,
            theme::SERVICES_COL_PID_W,
            svc_desc_w,
            theme::SERVICES_COL_STATUS_W,
            theme::SERVICES_COL_GROUP_W,
        ];
        let svc_sort_map: [Option<ServiceSortColumn>; 5] = [
            Some(ServiceSortColumn::Name),
            Some(ServiceSortColumn::Pid),
            Some(ServiceSortColumn::Description),
            Some(ServiceSortColumn::Status),
            Some(ServiceSortColumn::Group),
        ];
        let mut services_cols = [(None, Rect::default()); 5];
        let mut vx = services_header_bar.x;
        for i in 0..5 {
            let cw = svc_widths[i];
            services_cols[i] = (
                svc_sort_map[i],
                Rect::new(vx, hdr_y, cw, theme::SERVICES_HEADER_H),
            );
            vx += cw;
        }
        let svc_list_y = services_header_bar.bottom() + 1;
        let services_list_area = Rect::new(
            panel_x + 1,
            svc_list_y,
            (panel_w - 1).max(0),
            (h - svc_list_y).max(0),
        );

        // Performance dynamic selector cards and main chart area (exact stock dark-de-performance.png).
        let perf_left_x = panel_x + 4;
        let perf_card_w = 204.min((panel_w / 3).max(120));
        let perf_top_y = cmd_bar.bottom() + 10;
        let chart_x = perf_left_x + perf_card_w + 30;
        let chart_w = (w - chart_x - 24).max(120);
        let chart_y = cmd_bar.bottom() + 72;
        let chart_h = (h - chart_y - 280).max(140);
        let perf_chart = Rect::new(chart_x, chart_y, chart_w, chart_h);

        Self {
            width: w,
            height: h,
            nav_collapsed,
            top_bar,
            search_box,
            nav_rail,
            hamburger_btn,
            nav_items,
            settings_item,
            panel,
            cmd_bar,
            more_btn,
            run_task_btn,
            compact_pages,
            end_task_btn,
            eff_mode_btn,
            startup_enable_btn,
            startup_disable_btn,
            startup_props_btn,
            users_disconnect_btn,
            users_manage_btn,
            svc_start_btn,
            svc_stop_btn,
            svc_restart_btn,
            open_services_btn,
            app_history_reset_link,
            settings_cards,
            proc_header_bar,
            proc_cols,
            details_header_bar,
            details_cols,
            app_history_header_bar,
            app_history_cols,
            startup_header_bar,
            startup_cols,
            users_header_bar,
            users_cols,
            services_header_bar,
            services_cols,
            proc_list_area,
            details_list_area,
            app_history_list_area,
            startup_list_area,
            users_list_area,
            services_list_area,
            perf_chart,
            perf_left_x,
            perf_card_w,
            perf_top_y,
        }
    }

    /// Return the list area for the active tabular page.
    pub fn list_area(&self, page: Page) -> Rect {
        match page {
            Page::Details => self.details_list_area,
            Page::AppHistory => self.app_history_list_area,
            Page::Startup => self.startup_list_area,
            Page::Users => self.users_list_area,
            Page::Services => self.services_list_area,
            _ => self.proc_list_area,
        }
    }

    /// Vertical scrollbar track rect when `max_scroll > 0`.
    pub fn scrollbar_track(&self, page: Page, max_scroll: i32) -> Option<TrackRect> {
        if max_scroll <= 0 {
            return None;
        }
        let area = self.list_area(page);
        if area.w < theme::SCROLLBAR_W || area.h <= 34 {
            return None;
        }
        Some(TrackRect {
            x: area.right() - theme::SCROLLBAR_W,
            y: area.y,
            w: theme::SCROLLBAR_W,
            h: area.h,
        })
    }

    /// Dynamic selector card rects matching stock `dark-de-performance.png` flush stack:
    /// CPU/RAM are 60 px (2-line), Disk/Net/GPU are 66 px (3-line).
    pub fn perf_card_rects(&self, disk_count: usize) -> Vec<(PerfKind, Rect)> {
        let count_disks = disk_count.max(1);
        let mut out = Vec::with_capacity(4 + count_disks);
        let mut y = self.perf_top_y;
        let mut push = |kind: PerfKind, h: i32| {
            out.push((kind, Rect::new(self.perf_left_x, y, self.perf_card_w, h)));
            y += h;
        };
        push(PerfKind::Cpu, 60);
        push(PerfKind::Memory, 60);
        for d in 0..count_disks {
            push(PerfKind::Disk(d), 66);
        }
        push(PerfKind::Network, 66);
        push(PerfKind::Gpu, 66);
        out
    }

    /// Hit-test a `+-4 px` drag border on the right edge of a Processes column header.
    pub fn proc_col_resize_hit(&self, x: i32, y: i32) -> Option<usize> {
        if y < self.proc_header_bar.y || y >= self.proc_header_bar.bottom() {
            return None;
        }
        for (i, (_, rect)) in self.proc_cols.iter().enumerate() {
            let edge = rect.right();
            if x >= edge - 4 && x <= edge + 4 {
                return Some(i);
            }
        }
        None
    }

    /// Return the selector card rect for `kind`.
    pub fn perf_card_rect(&self, kind: PerfKind, disk_count: usize) -> Rect {
        self.perf_card_rects(disk_count)
            .into_iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, r)| r)
            .unwrap_or_default()
    }

    /// Command bar `Task beenden` rect adjusted for the active page (`Processes` puts
    /// `Effizienzmodus` between `Task beenden` and `...`).
    pub fn end_task_rect(&self, page: Page) -> Rect {
        let (x, w) = if page == Page::Processes {
            let w = self.end_task_btn.w + i32::from(self.end_task_btn.w > theme::CMD_ICON_W);
            ((self.eff_mode_btn.x - 10 - w).max(self.panel.x + 80), w)
        } else {
            (self.end_task_btn.x, self.end_task_btn.w)
        };
        Rect::new(x, self.end_task_btn.y, w, self.end_task_btn.h)
    }

    /// Command bar `Neuen Task ausführen` rect adjusted for the active page.
    pub fn run_task_rect(&self, page: Page) -> Rect {
        let right_anchor = match page {
            Page::Services => self.svc_start_btn.x - 11,
            Page::Startup => self.startup_enable_btn.x - 11,
            Page::Users => self.users_disconnect_btn.x - 11,
            Page::Processes => self.end_task_rect(page).x - 11,
            Page::Details => self.end_task_rect(page).x - 11,
            _ => self.more_btn.x - 10,
        };
        let w = if self.compact_pages & (1 << page as u16) != 0 {
            theme::CMD_ICON_W
        } else {
            self.run_task_btn.w
        };
        let x = (right_anchor - w).max(self.panel.x + 80);
        Rect::new(x, self.run_task_btn.y, w, self.run_task_btn.h)
    }

    /// Hit-test a client coordinate against all interactive controls on `page`.
    pub fn hit_test(&self, state: &TaskMgrState, x: i32, y: i32) -> HitTarget {
        if !matches!(state.page, Page::Performance | Page::Settings)
            && self.search_box.contains(x, y)
        {
            return HitTarget::Search;
        }
        if self.hamburger_btn.contains(x, y) {
            return HitTarget::Hamburger;
        }
        for (i, rect) in self.nav_items.iter().enumerate() {
            if rect.contains(x, y) {
                return HitTarget::Nav(Page::NAV_ITEMS[i]);
            }
        }
        if self.settings_item.contains(x, y) {
            return HitTarget::Nav(Page::Settings);
        }
        if state.page != Page::Settings {
            if self.more_btn.contains(x, y) {
                return HitTarget::MoreMenu;
            }
            if self.run_task_rect(state.page).contains(x, y) {
                return HitTarget::RunTask;
            }
        }
        if matches!(state.page, Page::Processes | Page::Details)
            && self.end_task_rect(state.page).contains(x, y)
        {
            return HitTarget::EndTask;
        }
        if state.page == Page::Processes && self.eff_mode_btn.contains(x, y) {
            return HitTarget::EfficiencyMode;
        }
        if state.page == Page::Startup {
            if self.startup_enable_btn.contains(x, y) {
                return HitTarget::StartupEnable;
            }
            if self.startup_disable_btn.contains(x, y) {
                return HitTarget::StartupDisable;
            }
            if self.startup_props_btn.contains(x, y) {
                return HitTarget::StartupProperties;
            }
        }
        if state.page == Page::Users {
            if self.users_disconnect_btn.contains(x, y) {
                return HitTarget::UsersDisconnect;
            }
            if self.users_manage_btn.contains(x, y) {
                return HitTarget::UsersManage;
            }
        }
        if state.page == Page::Services {
            if self.svc_start_btn.contains(x, y) {
                return HitTarget::ServiceStart;
            }
            if self.svc_stop_btn.contains(x, y) {
                return HitTarget::ServiceStop;
            }
            if self.svc_restart_btn.contains(x, y) {
                return HitTarget::ServiceRestart;
            }
            if self.open_services_btn.contains(x, y) {
                return HitTarget::OpenServices;
            }
        }
        match state.page {
            Page::Processes => {
                if self.proc_header_bar.contains(x, y) {
                    for (col, rect) in self.proc_cols {
                        if let Some(col) = col
                            && rect.contains(x, y)
                        {
                            return HitTarget::ColumnHeader(col);
                        }
                    }
                    return HitTarget::None;
                }
                let area = self.proc_list_area;
                if area.contains(x, y) {
                    let max_s = state.max_scroll(area.h);
                    if let Some(track) = self.scrollbar_track(Page::Processes, max_s)
                        && track.contains(x, y)
                    {
                        return HitTarget::Scrollbar;
                    }
                    if let Some(idx) = state.row_at_y(y - area.y) {
                        if matches!(
                            state.display_rows.get(idx),
                            Some(DisplayRow::GroupHeader { .. })
                        ) {
                            let chevron_left = area.x + 12;
                            let chevron_right = area.x + 34;
                            if x >= chevron_left && x < chevron_right {
                                return HitTarget::RowChevron(idx);
                            }
                        }
                        return HitTarget::Row(idx);
                    }
                }
            }
            Page::Details => {
                if self.details_header_bar.contains(x, y) {
                    for (col, rect) in self.details_cols {
                        if let Some(col) = col
                            && rect.contains(x, y)
                        {
                            return HitTarget::ColumnHeader(col);
                        }
                    }
                    return HitTarget::None;
                }
                let area = self.details_list_area;
                if area.contains(x, y) {
                    let max_s = state.max_scroll(area.h);
                    if let Some(track) = self.scrollbar_track(Page::Details, max_s)
                        && track.contains(x, y)
                    {
                        return HitTarget::Scrollbar;
                    }
                    if let Some(idx) = state.row_at_y(y - area.y) {
                        return HitTarget::Row(idx);
                    }
                }
            }
            Page::AppHistory => {
                if self.app_history_reset_link.contains(x, y) {
                    return HitTarget::AppHistoryReset;
                }
                if self.app_history_header_bar.contains(x, y) {
                    for (col, rect) in self.app_history_cols {
                        if let Some(col) = col
                            && rect.contains(x, y)
                        {
                            return HitTarget::AppHistoryHeader(col);
                        }
                    }
                    return HitTarget::None;
                }
                let area = self.app_history_list_area;
                if area.contains(x, y) {
                    let max_s = state.max_scroll(area.h);
                    if let Some(track) = self.scrollbar_track(Page::AppHistory, max_s)
                        && track.contains(x, y)
                    {
                        return HitTarget::Scrollbar;
                    }
                    if let Some(idx) = state.row_at_y(y - area.y) {
                        return HitTarget::Row(idx);
                    }
                }
            }
            Page::Startup => {
                if self.startup_header_bar.contains(x, y) {
                    for (col, rect) in self.startup_cols {
                        if let Some(col) = col
                            && rect.contains(x, y)
                        {
                            return HitTarget::StartupHeader(col);
                        }
                    }
                    return HitTarget::None;
                }
                let area = self.startup_list_area;
                if area.contains(x, y) {
                    let max_s = state.max_scroll(area.h);
                    if let Some(track) = self.scrollbar_track(Page::Startup, max_s)
                        && track.contains(x, y)
                    {
                        return HitTarget::Scrollbar;
                    }
                    if let Some(idx) = state.row_at_y(y - area.y) {
                        return HitTarget::Row(idx);
                    }
                }
            }
            Page::Users => {
                let area = self.users_list_area;
                if area.contains(x, y) {
                    let max_s = state.max_scroll(area.h);
                    if let Some(track) = self.scrollbar_track(Page::Users, max_s)
                        && track.contains(x, y)
                    {
                        return HitTarget::Scrollbar;
                    }
                    if let Some(idx) = state.row_at_y(y - area.y) {
                        if matches!(
                            state.user_rows.get(idx),
                            Some(UserDisplayRow::Session { .. })
                        ) {
                            let chevron_left = area.x + 12;
                            let chevron_right = area.x + 34;
                            if x >= chevron_left && x < chevron_right {
                                return HitTarget::RowChevron(idx);
                            }
                        }
                        return HitTarget::Row(idx);
                    }
                }
            }
            Page::Services => {
                if self.services_header_bar.contains(x, y) {
                    for (col, rect) in self.services_cols {
                        if let Some(col) = col
                            && rect.contains(x, y)
                        {
                            return HitTarget::ServiceHeader(col);
                        }
                    }
                    return HitTarget::None;
                }
                let area = self.services_list_area;
                if area.contains(x, y) {
                    let max_s = state.max_scroll(area.h);
                    if let Some(track) = self.scrollbar_track(Page::Services, max_s)
                        && track.contains(x, y)
                    {
                        return HitTarget::Scrollbar;
                    }
                    if let Some(idx) = state.row_at_y(y - area.y) {
                        return HitTarget::Row(idx);
                    }
                }
            }
            Page::Performance => {
                for (kind, rect) in self.perf_card_rects(state.disk_cards.len()) {
                    if rect.contains(x, y) {
                        return HitTarget::PerfCard(kind);
                    }
                }
            }
            Page::Settings => {
                if self.settings_cards[0].contains(x, y) {
                    return HitTarget::SettingsDefaultPage;
                }
                if self.settings_cards[1].contains(x, y) {
                    return HitTarget::SettingsRefreshSpeed;
                }
                if self.settings_cards[2].contains(x, y) {
                    return HitTarget::SettingsAlwaysOnTop;
                }
                if self.settings_cards[3].contains(x, y) {
                    return HitTarget::SettingsPerfWindow;
                }
            }
        }
        HitTarget::None
    }
}

/// Interactive hit-test result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitTarget {
    None,
    Search,
    Hamburger,
    Nav(Page),
    MoreMenu,
    RunTask,
    EndTask,
    EfficiencyMode,
    StartupEnable,
    StartupDisable,
    StartupProperties,
    UsersDisconnect,
    UsersManage,
    ServiceStart,
    ServiceStop,
    ServiceRestart,
    OpenServices,
    AppHistoryReset,
    ColumnHeader(SortColumn),
    AppHistoryHeader(AppHistorySort),
    StartupHeader(StartupSortColumn),
    ServiceHeader(ServiceSortColumn),
    RowChevron(usize),
    Row(usize),
    PerfCard(PerfKind),
    SettingsDefaultPage,
    SettingsRefreshSpeed,
    SettingsAlwaysOnTop,
    SettingsPerfWindow,
    Scrollbar,
}

/// Side effect returned by [`TaskMgrState::handle_key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    None,
    Repaint,
    EndSelectedTask,
}

/// Printable characters accepted into the process filter input.
pub fn is_printable_filter_char(ch: char) -> bool {
    !ch.is_control() && ch != '\u{7F}'
}

/// Case-insensitive substring helper.
fn contains_ci(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    haystack.to_lowercase().contains(needle_lower)
}

/// Case-insensitive Windows-like string ordering (ignores `'_'` and `'-'` on primary pass).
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

/// Filter and sort startup entries.
pub fn build_startup_rows(
    entries: &[StartupEntry],
    filter: &str,
    sort: StartupSortSpec,
) -> Vec<StartupEntry> {
    let q = filter.trim().to_lowercase();
    let mut out: Vec<StartupEntry> = entries
        .iter()
        .filter(|e| {
            q.is_empty()
                || contains_ci(&e.name, &q)
                || contains_ci(&e.publisher, &q)
                || contains_ci(&e.source, &q)
                || contains_ci(e.status.label_de(), &q)
        })
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        let ord = match sort.column {
            StartupSortColumn::Name => cmp_str_ci(&a.name, &b.name),
            StartupSortColumn::Publisher => cmp_str_ci(&a.publisher, &b.publisher),
            StartupSortColumn::Status => {
                let rank = |s: StartupStatus| match s {
                    StartupStatus::Enabled => 1u8,
                    StartupStatus::Disabled => 0u8,
                };
                rank(a.status).cmp(&rank(b.status))
            }
        };
        let ordered = if sort.ascending { ord } else { ord.reverse() };
        ordered.then_with(|| cmp_str_ci(&a.name, &b.name))
    });
    out
}

/// Filter and sort Windows services.
pub fn build_service_rows(
    entries: &[ServiceEntry],
    filter: &str,
    sort: ServiceSortSpec,
) -> Vec<ServiceEntry> {
    let q = filter.trim().to_lowercase();
    let mut out: Vec<ServiceEntry> = entries
        .iter()
        .filter(|e| {
            q.is_empty()
                || contains_ci(&e.name, &q)
                || contains_ci(&e.description, &q)
                || contains_ci(&e.group, &q)
                || contains_ci(e.status.label_de(), &q)
                || e.pid.is_some_and(|p| p.to_string().contains(&q))
        })
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        let ord = match sort.column {
            ServiceSortColumn::Name => cmp_str_ci(&a.name, &b.name),
            ServiceSortColumn::Pid => a.pid.unwrap_or(0).cmp(&b.pid.unwrap_or(0)),
            ServiceSortColumn::Description => cmp_str_ci(&a.description, &b.description),
            ServiceSortColumn::Status => {
                let rank = |s: ServiceStatus| match s {
                    ServiceStatus::Running => 5u8,
                    ServiceStatus::StartPending => 4u8,
                    ServiceStatus::StopPending => 3u8,
                    ServiceStatus::Paused => 2u8,
                    ServiceStatus::Stopped => 1u8,
                    ServiceStatus::Other => 0u8,
                };
                rank(a.status).cmp(&rank(b.status))
            }
            ServiceSortColumn::Group => cmp_str_ci(&a.group, &b.group),
        };
        let ordered = if sort.ascending { ord } else { ord.reverse() };
        ordered.then_with(|| cmp_str_ci(&a.name, &b.name))
    });
    out
}

/// Build flattened expandable rows for the Users (`Benutzer`) tab.
pub fn build_user_rows(
    sessions: &[UserSessionRow],
    all_rows: &[ProcessRow],
    filter: &str,
    expanded_users: &HashSet<u32>,
) -> Vec<UserDisplayRow> {
    let q = filter.trim().to_lowercase();
    let mut out = Vec::new();
    for s in sessions {
        let matching_procs: Vec<ProcessRow> = all_rows
            .iter()
            .filter(|r| {
                r.session == s.session_id
                    && (q.is_empty()
                        || contains_ci(&s.user_name, &q)
                        || contains_ci(&r.display_name, &q)
                        || contains_ci(&r.name, &q)
                        || r.pid.to_string().contains(&q))
            })
            .cloned()
            .collect();
        if !q.is_empty() && !contains_ci(&s.user_name, &q) && matching_procs.is_empty() {
            continue;
        }
        let expanded = expanded_users.contains(&s.session_id);
        out.push(UserDisplayRow::Session {
            session_id: s.session_id,
            user_name: s.user_name.clone(),
            status: s.status.clone(),
            process_count: s.process_count,
            expanded,
            cpu_percent: s.cpu_percent,
            memory_bytes: s.memory_bytes,
            disk_bytes_per_sec: s.disk_bytes_per_sec,
            net_bytes_per_sec: s.net_bytes_per_sec,
        });
        if expanded {
            let mut procs = matching_procs;
            procs.sort_by(|a, b| {
                b.cpu_percent
                    .total_cmp(&a.cpu_percent)
                    .then_with(|| cmp_str_ci(&a.display_name, &b.display_name))
            });
            for p in procs {
                out.push(UserDisplayRow::Process(p));
            }
        }
    }
    out
}

/// Complete portable state of Reforge Task Manager.
#[derive(Clone, Debug)]
pub struct TaskMgrState {
    pub summary: SystemSummary,
    pub mem_details: MemoryDetails,
    pub perf: PerfSample,
    pub cpu_hw: CpuHwInfo,
    pub gpu_mem: Option<GpuMemInfo>,
    pub disk_cards: Vec<DiskCardState>,
    pub rows: Vec<ProcessRow>,
    pub display_rows: Vec<DisplayRow>,
    pub details_rows: Vec<ProcessRow>,
    pub app_history: AppHistoryTracker,
    pub app_history_rows: Vec<AppHistoryRow>,
    pub app_history_only_packaged: bool,
    pub packaged_exes: HashSet<String>,
    pub sort_app_history: AppHistorySort,
    pub sort_app_history_asc: bool,
    pub bios_time_ms: Option<u32>,
    pub startup_entries: Vec<StartupEntry>,
    pub startup_rows: Vec<StartupEntry>,
    pub sort_startup: StartupSortSpec,
    pub services: Vec<ServiceEntry>,
    pub service_rows: Vec<ServiceEntry>,
    pub sort_services: ServiceSortSpec,
    pub user_sessions: Vec<UserSessionRow>,
    pub user_rows: Vec<UserDisplayRow>,
    pub expanded_users: HashSet<u32>,
    pub expanded_groups: HashSet<String>,
    pub selected_row: Option<usize>,
    pub selected_pid: Option<u32>,
    pub scroll_px: i32,
    pub filter: String,
    pub search_focused: bool,
    pub cpu_history: HistoryRing,
    pub mem_history: HistoryRing,
    pub disk_history: HistoryRing,
    pub net_history: HistoryRing,
    pub gpu_history: HistoryRing,
    pub page: Page,
    pub default_page: Page,
    pub refresh_speed: RefreshSpeed,
    pub perf_window: PerfGraphWindow,
    pub always_on_top: bool,
    pub perf_kind: PerfKind,
    pub nav_collapsed: bool,
    pub proc_col_widths: [i32; 7],
    pub mem_as_percent: bool,
    pub disk_as_percent: bool,
    pub net_as_percent: bool,
    pub sort_processes: SortSpec,
    pub sort_details: SortSpec,
    pub status_message: Option<String>,
}

impl Default for TaskMgrState {
    fn default() -> Self {
        Self::from_settings(&TaskMgrSettings::default())
    }
}

impl TaskMgrState {
    /// Initialize state from saved preferences.
    pub fn from_settings(settings: &TaskMgrSettings) -> Self {
        let mut app_history = AppHistoryTracker::new();
        app_history.set_include_background(true);
        Self {
            summary: SystemSummary::default(),
            mem_details: MemoryDetails::default(),
            perf: PerfSample::default(),
            cpu_hw: CpuHwInfo::default(),
            gpu_mem: None,
            disk_cards: Vec::new(),
            rows: Vec::new(),
            display_rows: Vec::new(),
            details_rows: Vec::new(),
            app_history,
            app_history_rows: Vec::new(),
            app_history_only_packaged: settings.app_history_only_packaged,
            packaged_exes: HashSet::new(),
            sort_app_history: AppHistorySort::Name,
            sort_app_history_asc: true,
            bios_time_ms: None,
            startup_entries: Vec::new(),
            startup_rows: Vec::new(),
            sort_startup: StartupSortSpec::new(StartupSortColumn::Status),
            services: Vec::new(),
            service_rows: Vec::new(),
            sort_services: ServiceSortSpec::new(ServiceSortColumn::Name),
            user_sessions: Vec::new(),
            user_rows: Vec::new(),
            expanded_users: HashSet::new(),
            expanded_groups: HashSet::new(),
            selected_row: None,
            selected_pid: None,
            scroll_px: 0,
            filter: String::new(),
            search_focused: false,
            cpu_history: HistoryRing::new(240),
            mem_history: HistoryRing::new(240),
            disk_history: HistoryRing::new(240),
            net_history: HistoryRing::new(240),
            gpu_history: HistoryRing::new(240),
            page: settings.page,
            default_page: settings.default_page,
            refresh_speed: settings.refresh_speed,
            perf_window: settings.perf_window,
            always_on_top: settings.always_on_top,
            perf_kind: PerfKind::Memory,
            nav_collapsed: settings.nav_collapsed,
            proc_col_widths: settings
                .proc_col_widths
                .map(clamp_proc_col_widths)
                .unwrap_or(theme::PROC_COL_WIDTHS),
            mem_as_percent: settings.mem_as_percent,
            disk_as_percent: settings.disk_as_percent,
            net_as_percent: settings.net_as_percent,
            sort_processes: settings.processes_sort.into(),
            sort_details: settings.details_sort.into(),
            status_message: None,
        }
    }

    /// Snapshot persistable settings.
    pub fn to_settings(&self, window: Option<WindowRect>) -> TaskMgrSettings {
        TaskMgrSettings {
            window,
            page: self.page,
            default_page: self.default_page,
            refresh_speed: self.refresh_speed,
            perf_window: self.perf_window,
            always_on_top: self.always_on_top,
            processes_sort: self.sort_processes.into(),
            details_sort: self.sort_details.into(),
            nav_collapsed: self.nav_collapsed,
            proc_col_widths: Some(self.proc_col_widths),
            mem_as_percent: self.mem_as_percent,
            disk_as_percent: self.disk_as_percent,
            net_as_percent: self.net_as_percent,
            app_history_only_packaged: self.app_history_only_packaged,
        }
    }

    /// Apply a fresh process snapshot and system summary, preserving selection and scroll bounds.
    pub fn apply_snapshot(
        &mut self,
        summary: SystemSummary,
        rows: Vec<ProcessRow>,
        viewport_h: i32,
    ) {
        self.summary = summary;
        self.rows = rows;
        self.cpu_history.push(summary.cpu_percent);
        self.mem_history.push(summary.memory.load_percent as f32);
        self.rebuild_views(viewport_h);
    }

    /// Apply a fresh `PerfSample` and push its metrics into the Disk, Network, and GPU history rings.
    pub fn apply_perf(&mut self, perf: PerfSample) {
        self.disk_history.push(perf.disk.busy_percent);
        // Update per-disk history rings keyed by PDH instance name.
        for d in &perf.disks {
            if let Some(card) = self
                .disk_cards
                .iter_mut()
                .find(|c| c.instance == d.instance)
            {
                card.label = d.label.clone();
                card.kind = d.kind.clone();
                card.busy_percent = d.busy_percent;
                card.bytes_per_sec = d.bytes_per_sec;
                card.history.push(d.busy_percent);
            } else {
                let mut history = HistoryRing::new(240);
                history.push(d.busy_percent);
                self.disk_cards.push(DiskCardState {
                    instance: d.instance.clone(),
                    label: d.label.clone(),
                    kind: d.kind.clone(),
                    busy_percent: d.busy_percent,
                    bytes_per_sec: d.bytes_per_sec,
                    history,
                });
            }
        }
        if !perf.disks.is_empty() {
            self.disk_cards
                .retain(|c| perf.disks.iter().any(|d| d.instance == c.instance));
        }
        let net_mbps = if perf.net.bytes_per_sec.is_finite() && perf.net.bytes_per_sec > 0.0 {
            (perf.net.bytes_per_sec * 8.0 / 1_000_000.0) as f32
        } else {
            0.0
        };
        self.net_history.push(net_mbps);
        self.gpu_history.push(perf.gpu.total_percent);
        self.perf = perf;
    }

    /// Cycle the persisted default start page across the 7 primary tabs.
    pub fn cycle_default_page(&mut self) {
        let idx = Page::NAV_ITEMS
            .iter()
            .position(|&p| p == self.default_page)
            .unwrap_or(0);
        self.default_page = Page::NAV_ITEMS[(idx + 1) % Page::NAV_ITEMS.len()];
    }

    /// Compute Memory Compression working set bytes directly from current process rows.
    pub fn compressed_memory_bytes(&self) -> u64 {
        self.rows
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case("Memory Compression"))
            .map_or(0, |r| r.working_set_bytes)
    }

    /// Record one elapsed tick into the session App History tracker and refresh its view.
    pub fn record_app_history(&mut self, rows: &[ProcessRow], cores: u32, dt_secs: f64) {
        self.app_history.record_tick(rows, cores, dt_secs);
        self.rebuild_app_history_rows();
    }

    /// Clear accumulated App History usage data ("Auslastungsverlauf löschen").
    pub fn reset_app_history(&mut self, viewport_h: i32) {
        self.app_history.reset();
        self.app_history_rows.clear();
        if self.page == Page::AppHistory {
            self.selected_row = None;
            self.clamp_scroll(viewport_h);
        }
    }

    /// Toggle sort column for the App History tab.
    pub fn toggle_app_history_sort(&mut self, col: AppHistorySort, viewport_h: i32) {
        if self.sort_app_history == col {
            self.sort_app_history_asc = !self.sort_app_history_asc;
        } else {
            self.sort_app_history = col;
            self.sort_app_history_asc = col == AppHistorySort::Name;
        }
        self.rebuild_app_history_rows();
        self.clamp_scroll(viewport_h);
    }

    /// Set whether App History shows only packaged UWP/MSIX apps.
    pub fn set_app_history_only_packaged(&mut self, only: bool, viewport_h: i32) {
        self.app_history_only_packaged = only;
        self.rebuild_app_history_rows();
        self.clamp_scroll(viewport_h);
    }

    /// Record normalized lowercase packaged exe keys discovered via `GetPackageFullName`.
    pub fn set_packaged_exes(&mut self, keys: HashSet<String>) {
        self.packaged_exes = keys;
        self.rebuild_app_history_rows();
    }

    fn rebuild_app_history_rows(&mut self) {
        let q = self.filter.trim().to_lowercase();
        let all = self
            .app_history
            .rows_sorted(self.sort_app_history, self.sort_app_history_asc);
        self.app_history_rows = all
            .into_iter()
            .filter(|r| {
                if self.app_history_only_packaged {
                    let path_match = r
                        .exe_path
                        .as_deref()
                        .is_some_and(|p| self.packaged_exes.contains(&p.to_lowercase()));
                    let name_match = self.packaged_exes.contains(&r.exe_name.to_lowercase());
                    if !path_match && !name_match {
                        return false;
                    }
                }
                q.is_empty() || contains_ci(&r.name, &q) || contains_ci(&r.exe_name, &q)
            })
            .collect();
    }

    /// Currently selected startup entry when on the Startup tab.
    pub fn selected_startup_entry(&self) -> Option<&StartupEntry> {
        if self.page != Page::Startup {
            return None;
        }
        self.startup_rows.get(self.selected_row?)
    }

    /// Whether the Startup "Aktivieren" command bar button should be enabled.
    pub fn can_enable_startup(&self) -> bool {
        matches!(
            self.selected_startup_entry(),
            Some(e) if e.status == StartupStatus::Disabled
        )
    }

    /// Whether the Startup "Deaktivieren" command bar button should be enabled.
    pub fn can_disable_startup(&self) -> bool {
        matches!(
            self.selected_startup_entry(),
            Some(e) if e.status == StartupStatus::Enabled
        )
    }

    /// Currently selected service entry when on the Services tab.
    pub fn selected_service(&self) -> Option<&ServiceEntry> {
        if self.page != Page::Services {
            return None;
        }
        self.service_rows.get(self.selected_row?)
    }

    /// Whether the Services "Starten" command bar button should be enabled.
    pub fn can_start_service(&self) -> bool {
        matches!(
            self.selected_service(),
            Some(s) if matches!(s.status, ServiceStatus::Stopped | ServiceStatus::Paused)
        )
    }

    /// Whether the Services "Beenden" command bar button should be enabled.
    pub fn can_stop_service(&self) -> bool {
        matches!(
            self.selected_service(),
            Some(s) if matches!(s.status, ServiceStatus::Running | ServiceStatus::Paused)
        )
    }

    /// Whether the Services "Neu starten" command bar button should be enabled.
    pub fn can_restart_service(&self) -> bool {
        matches!(
            self.selected_service(),
            Some(s) if matches!(s.status, ServiceStatus::Running | ServiceStatus::Paused)
        )
    }

    /// Replace the Startup entries list and rebuild filtered/sorted rows.
    pub fn set_startup_entries(&mut self, entries: Vec<StartupEntry>, viewport_h: i32) {
        self.startup_entries = entries;
        self.startup_rows =
            build_startup_rows(&self.startup_entries, &self.filter, self.sort_startup);
        self.clamp_scroll(viewport_h);
    }

    /// Replace the Services list and rebuild filtered/sorted rows.
    pub fn set_services(&mut self, entries: Vec<ServiceEntry>, viewport_h: i32) {
        self.services = entries;
        self.service_rows = build_service_rows(&self.services, &self.filter, self.sort_services);
        self.clamp_scroll(viewport_h);
    }

    /// Replace aggregated user sessions and rebuild expandable rows.
    pub fn set_user_sessions(&mut self, sessions: Vec<UserSessionRow>, viewport_h: i32) {
        self.user_sessions = sessions;
        self.user_rows = build_user_rows(
            &self.user_sessions,
            &self.rows,
            &self.filter,
            &self.expanded_users,
        );
        self.clamp_scroll(viewport_h);
    }

    /// Rebuild all flattened views after sort, filter, or expand changes.
    pub fn rebuild_views(&mut self, viewport_h: i32) {
        self.display_rows = build_processes_tree(
            &self.rows,
            &self.filter,
            self.sort_processes,
            &self.expanded_groups,
        );
        self.details_rows = build_details_rows(&self.rows, &self.filter, self.sort_details);
        self.rebuild_app_history_rows();
        self.startup_rows =
            build_startup_rows(&self.startup_entries, &self.filter, self.sort_startup);
        self.service_rows = build_service_rows(&self.services, &self.filter, self.sort_services);
        self.user_rows = build_user_rows(
            &self.user_sessions,
            &self.rows,
            &self.filter,
            &self.expanded_users,
        );
        self.reconcile_selection();
        self.clamp_scroll(viewport_h);
    }

    fn reconcile_selection(&mut self) {
        let Some(pid) = self.selected_pid else {
            if self.selected_row.is_some_and(|i| i >= self.row_count()) {
                self.selected_row = None;
            }
            return;
        };
        let found = match self.page {
            Page::Processes => self.display_rows.iter().position(|r| match r {
                DisplayRow::SingleProcess(p) | DisplayRow::ChildProcess(p) => p.pid == pid,
                DisplayRow::GroupHeader { pid: lead, .. } => *lead == pid,
                DisplayRow::CategoryHeader { .. } => false,
            }),
            Page::Details => self.details_rows.iter().position(|p| p.pid == pid),
            Page::Users => self.user_rows.iter().position(|r| match r {
                UserDisplayRow::Process(p) => p.pid == pid,
                UserDisplayRow::Session { .. } => false,
            }),
            _ => return,
        };
        match found {
            Some(idx) => self.selected_row = Some(idx),
            None => {
                self.selected_row = None;
                if matches!(self.page, Page::Processes | Page::Details) {
                    self.selected_pid = None;
                }
            }
        }
    }

    /// Switch active page, resetting scroll and preserving selected PID when possible.
    pub fn set_page(&mut self, page: Page, viewport_h: i32) {
        if self.page != page {
            self.page = page;
            self.scroll_px = 0;
            if !matches!(page, Page::Processes | Page::Details) {
                self.selected_row = None;
            }
            self.reconcile_selection();
            self.clamp_scroll(viewport_h);
        }
    }

    /// Select row `idx` if it represents a selectable row on the active page.
    pub fn select_row(&mut self, idx: usize) {
        match self.page {
            Page::Processes => match self.display_rows.get(idx) {
                Some(DisplayRow::SingleProcess(p) | DisplayRow::ChildProcess(p)) => {
                    self.selected_row = Some(idx);
                    self.selected_pid = Some(p.pid);
                }
                Some(DisplayRow::GroupHeader { pid, .. }) => {
                    self.selected_row = Some(idx);
                    self.selected_pid = Some(*pid);
                }
                _ => {}
            },
            Page::Details => {
                if let Some(p) = self.details_rows.get(idx) {
                    self.selected_row = Some(idx);
                    self.selected_pid = Some(p.pid);
                }
            }
            Page::AppHistory => {
                if idx < self.app_history_rows.len() {
                    self.selected_row = Some(idx);
                    self.selected_pid = None;
                }
            }
            Page::Startup => {
                if idx < self.startup_rows.len() {
                    self.selected_row = Some(idx);
                    self.selected_pid = None;
                }
            }
            Page::Users => match self.user_rows.get(idx) {
                Some(UserDisplayRow::Session { .. }) => {
                    self.selected_row = Some(idx);
                    self.selected_pid = None;
                }
                Some(UserDisplayRow::Process(p)) => {
                    self.selected_row = Some(idx);
                    self.selected_pid = Some(p.pid);
                }
                None => {}
            },
            Page::Services => {
                if let Some(s) = self.service_rows.get(idx) {
                    self.selected_row = Some(idx);
                    self.selected_pid = s.pid;
                }
            }
            _ => {}
        }
    }

    /// Select a specific PID and switch to Details view if requested.
    pub fn jump_to_details(&mut self, pid: u32, viewport_h: i32) {
        self.selected_pid = Some(pid);
        self.page = Page::Details;
        self.scroll_px = 0;
        self.reconcile_selection();
        self.ensure_selected_visible(viewport_h);
    }

    /// Currently selected PID (if a process or group is selected on Processes/Details).
    pub fn selected_process_pid(&self) -> Option<u32> {
        let idx = self.selected_row?;
        match self.page {
            Page::Processes => match self.display_rows.get(idx)? {
                DisplayRow::SingleProcess(p) | DisplayRow::ChildProcess(p) => Some(p.pid),
                DisplayRow::GroupHeader { pid, .. } => Some(*pid),
                DisplayRow::CategoryHeader { .. } => None,
            },
            Page::Details => self.details_rows.get(idx).map(|p| p.pid),
            Page::Users => match self.user_rows.get(idx)? {
                UserDisplayRow::Process(p) => Some(p.pid),
                UserDisplayRow::Session { .. } => None,
            },
            _ => None,
        }
    }

    /// Executable path for the currently selected row, if known.
    pub fn selected_exe_path(&self) -> Option<String> {
        let pid = self.selected_process_pid()?;
        self.rows
            .iter()
            .find(|r| r.pid == pid)
            .and_then(|r| r.exe_path.clone())
    }

    /// Group key and expanded state if the selected row is a `GroupHeader`.
    pub fn selected_group_key(&self) -> Option<(String, bool)> {
        if self.page != Page::Processes {
            return None;
        }
        let idx = self.selected_row?;
        match self.display_rows.get(idx)? {
            DisplayRow::GroupHeader {
                group_key,
                expanded,
                ..
            } => Some((group_key.clone(), *expanded)),
            _ => None,
        }
    }

    /// Session ID and expanded state if the selected row is a `UserDisplayRow::Session`.
    pub fn selected_user_session(&self) -> Option<(u32, bool)> {
        if self.page != Page::Users {
            return None;
        }
        let idx = self.selected_row?;
        match self.user_rows.get(idx)? {
            UserDisplayRow::Session {
                session_id,
                expanded,
                ..
            } => Some((*session_id, *expanded)),
            _ => None,
        }
    }

    /// Toggle expansion of a grouped process row.
    pub fn toggle_group(&mut self, group_key: &str, viewport_h: i32) {
        if !self.expanded_groups.remove(group_key) {
            self.expanded_groups.insert(group_key.to_string());
        }
        self.rebuild_views(viewport_h);
    }

    /// Toggle expansion of a user session row.
    pub fn toggle_user_session(&mut self, session_id: u32, viewport_h: i32) {
        if !self.expanded_users.remove(&session_id) {
            self.expanded_users.insert(session_id);
        }
        self.user_rows = build_user_rows(
            &self.user_sessions,
            &self.rows,
            &self.filter,
            &self.expanded_users,
        );
        self.clamp_scroll(viewport_h);
    }

    /// Toggle active sort column for Processes/Details.
    pub fn toggle_sort(&mut self, col: SortColumn, viewport_h: i32) {
        match self.page {
            Page::Processes => self.sort_processes.toggle(col),
            Page::Details => self.sort_details.toggle(col),
            _ => return,
        }
        self.rebuild_views(viewport_h);
    }

    /// Toggle sort column for the Startup tab.
    pub fn toggle_startup_sort(&mut self, col: StartupSortColumn, viewport_h: i32) {
        self.sort_startup.toggle(col);
        self.startup_rows =
            build_startup_rows(&self.startup_entries, &self.filter, self.sort_startup);
        self.clamp_scroll(viewport_h);
    }

    /// Toggle sort column for the Services tab.
    pub fn toggle_service_sort(&mut self, col: ServiceSortColumn, viewport_h: i32) {
        self.sort_services.toggle(col);
        self.service_rows = build_service_rows(&self.services, &self.filter, self.sort_services);
        self.clamp_scroll(viewport_h);
    }

    /// Active sort spec for Processes/Details.
    pub fn active_sort(&self) -> SortSpec {
        match self.page {
            Page::Details => self.sort_details,
            _ => self.sort_processes,
        }
    }

    /// Replace the search filter text and rebuild views.
    pub fn set_filter(&mut self, filter: String, viewport_h: i32) {
        self.filter = filter;
        self.scroll_px = 0;
        self.rebuild_views(viewport_h);
    }

    /// Append one printable filter character.
    pub fn push_filter_char(&mut self, ch: char, viewport_h: i32) {
        if is_printable_filter_char(ch) {
            self.filter.push(ch);
            self.scroll_px = 0;
            self.rebuild_views(viewport_h);
        }
    }

    /// Remove the last character from the search filter.
    pub fn pop_filter_char(&mut self, viewport_h: i32) {
        if self.filter.pop().is_some() {
            self.scroll_px = 0;
            self.rebuild_views(viewport_h);
        }
    }

    /// Total number of rows currently shown on the active tabular page.
    pub fn row_count(&self) -> usize {
        match self.page {
            Page::Processes => self.display_rows.len(),
            Page::Details => self.details_rows.len(),
            Page::AppHistory => self.app_history_rows.len(),
            Page::Startup => self.startup_rows.len(),
            Page::Users => self.user_rows.len(),
            Page::Services => self.service_rows.len(),
            _ => 0,
        }
    }

    /// Row height for uniform-height tabular pages.
    pub fn row_height(&self) -> i32 {
        match self.page {
            Page::Details => theme::DETAILS_ROW_H,
            Page::AppHistory => theme::APP_HISTORY_ROW_H,
            Page::Startup => theme::STARTUP_ROW_H,
            Page::Users => theme::USERS_ROW_H,
            Page::Services => theme::SERVICES_ROW_H,
            _ => theme::PROC_ROW_H,
        }
    }

    /// Total pixel height of all rows on the active tabular page.
    pub fn content_height(&self) -> i32 {
        match self.page {
            Page::Processes => self.display_rows.iter().fold(0i32, |acc, r| {
                acc + match r {
                    DisplayRow::CategoryHeader { .. } => theme::PROC_GROUP_H,
                    _ => theme::PROC_ROW_H,
                }
            }),
            Page::Details => self.details_rows.len() as i32 * theme::DETAILS_ROW_H,
            Page::AppHistory => self.app_history_rows.len() as i32 * theme::APP_HISTORY_ROW_H,
            Page::Startup => self.startup_rows.len() as i32 * theme::STARTUP_ROW_H,
            Page::Users => self.user_rows.len() as i32 * theme::USERS_ROW_H,
            Page::Services => self.service_rows.len() as i32 * theme::SERVICES_ROW_H,
            _ => 0,
        }
    }

    /// Content-space vertical span `(y_top, y_bottom)` for row `idx`.
    pub fn row_y_span(&self, idx: usize) -> Option<(i32, i32)> {
        match self.page {
            Page::Processes => {
                if idx >= self.display_rows.len() {
                    return None;
                }
                let mut y = 0i32;
                for (i, r) in self.display_rows.iter().enumerate() {
                    let h = match r {
                        DisplayRow::CategoryHeader { .. } => theme::PROC_GROUP_H,
                        _ => theme::PROC_ROW_H,
                    };
                    if i == idx {
                        return Some((y, y + h));
                    }
                    y += h;
                }
                None
            }
            Page::Details | Page::AppHistory | Page::Startup | Page::Users | Page::Services => {
                if idx >= self.row_count() {
                    return None;
                }
                let rh = self.row_height();
                let y = idx as i32 * rh;
                Some((y, y + rh))
            }
            _ => None,
        }
    }

    /// Row index at viewport-relative `y_in_viewport` (taking `scroll_px` into account).
    pub fn row_at_y(&self, y_in_viewport: i32) -> Option<usize> {
        if y_in_viewport < 0 {
            return None;
        }
        let target_y = self.scroll_px.saturating_add(y_in_viewport);
        match self.page {
            Page::Processes => {
                let mut y = 0i32;
                for (i, r) in self.display_rows.iter().enumerate() {
                    let h = match r {
                        DisplayRow::CategoryHeader { .. } => theme::PROC_GROUP_H,
                        _ => theme::PROC_ROW_H,
                    };
                    if target_y >= y && target_y < y + h {
                        return Some(i);
                    }
                    y += h;
                }
                None
            }
            Page::Details | Page::AppHistory | Page::Startup | Page::Users | Page::Services => {
                let rh = self.row_height();
                let idx = (target_y / rh) as usize;
                (idx < self.row_count()).then_some(idx)
            }
            _ => None,
        }
    }

    /// Maximum valid vertical scroll offset in pixels.
    pub fn max_scroll(&self, viewport_h: i32) -> i32 {
        (self.content_height() - viewport_h.max(0)).max(0)
    }

    /// Clamp `scroll_px` into `0..=max_scroll(viewport_h)`.
    pub fn clamp_scroll(&mut self, viewport_h: i32) {
        self.scroll_px = self.scroll_px.clamp(0, self.max_scroll(viewport_h));
    }

    /// Scroll by `delta_px` (positive scrolls down) and clamp.
    pub fn scroll_by(&mut self, delta_px: i32, viewport_h: i32) {
        self.scroll_px = self.scroll_px.saturating_add(delta_px);
        self.clamp_scroll(viewport_h);
    }

    /// Scroll minimally so `selected_row` lies inside `[0, viewport_h)`.
    pub fn ensure_selected_visible(&mut self, viewport_h: i32) {
        if let Some(idx) = self.selected_row
            && let Some((y0, y1)) = self.row_y_span(idx)
        {
            if y0 < self.scroll_px {
                self.scroll_px = y0;
            } else if y1 > self.scroll_px + viewport_h {
                self.scroll_px = y1 - viewport_h;
            }
            self.clamp_scroll(viewport_h);
        }
    }

    fn is_selectable_row(&self, idx: usize) -> bool {
        match self.page {
            Page::Processes => matches!(
                self.display_rows.get(idx),
                Some(
                    DisplayRow::GroupHeader { .. }
                        | DisplayRow::SingleProcess(_)
                        | DisplayRow::ChildProcess(_)
                )
            ),
            Page::Details | Page::AppHistory | Page::Startup | Page::Users | Page::Services => {
                idx < self.row_count()
            }
            _ => false,
        }
    }

    fn move_selection(&mut self, delta: isize, viewport_h: i32) -> bool {
        let count = self.row_count();
        if count == 0 {
            return false;
        }
        let step = if delta >= 0 { 1isize } else { -1isize };
        let steps = delta.unsigned_abs().max(1);
        let mut cur = self
            .selected_row
            .map(|i| i as isize)
            .unwrap_or(if step > 0 { -1 } else { count as isize });
        let mut last_valid = self.selected_row;
        let mut moved = 0usize;
        while moved < steps {
            let next = cur + step;
            if next < 0 || next >= count as isize {
                break;
            }
            cur = next;
            if self.is_selectable_row(cur as usize) {
                last_valid = Some(cur as usize);
                moved += 1;
            }
        }
        if let Some(idx) = last_valid
            && self.selected_row != Some(idx)
        {
            self.select_row(idx);
            self.ensure_selected_visible(viewport_h);
            return true;
        }
        false
    }

    fn select_first(&mut self, viewport_h: i32) -> bool {
        if let Some(idx) = (0..self.row_count()).find(|&i| self.is_selectable_row(i)) {
            self.select_row(idx);
            self.ensure_selected_visible(viewport_h);
            return true;
        }
        false
    }

    fn select_last(&mut self, viewport_h: i32) -> bool {
        if let Some(idx) = (0..self.row_count())
            .rev()
            .find(|&i| self.is_selectable_row(i))
        {
            self.select_row(idx);
            self.ensure_selected_visible(viewport_h);
            return true;
        }
        false
    }

    /// Process Win32 virtual key codes (`VK_*`) for keyboard navigation and shortcuts.
    pub fn handle_key(
        &mut self,
        vk: u16,
        ctrl: bool,
        _shift: bool,
        alt: bool,
        viewport_h: i32,
    ) -> KeyAction {
        const VK_BACK: u16 = 0x08;
        const VK_RETURN: u16 = 0x0D;
        const VK_ESCAPE: u16 = 0x1B;
        const VK_PRIOR: u16 = 0x21; // PageUp
        const VK_NEXT: u16 = 0x22; // PageDown
        const VK_END: u16 = 0x23;
        const VK_HOME: u16 = 0x24;
        const VK_LEFT: u16 = 0x25;
        const VK_UP: u16 = 0x26;
        const VK_RIGHT: u16 = 0x27;
        const VK_DOWN: u16 = 0x28;
        const VK_DELETE: u16 = 0x2E;
        const VK_F: u16 = 0x46;

        if alt {
            return KeyAction::None;
        }
        if ctrl && vk == VK_F {
            self.search_focused = true;
            return KeyAction::Repaint;
        }
        if vk == VK_ESCAPE {
            if !self.filter.is_empty() {
                self.filter.clear();
                self.scroll_px = 0;
                self.rebuild_views(viewport_h);
                return KeyAction::Repaint;
            }
            if self.search_focused {
                self.search_focused = false;
                return KeyAction::Repaint;
            }
            return KeyAction::None;
        }
        if vk == VK_BACK && self.search_focused {
            self.pop_filter_char(viewport_h);
            return KeyAction::Repaint;
        }
        let page_rows = (viewport_h / self.row_height().max(1)).max(1) as isize;
        match vk {
            VK_UP => {
                if self.move_selection(-1, viewport_h) {
                    KeyAction::Repaint
                } else {
                    KeyAction::None
                }
            }
            VK_DOWN => {
                if self.move_selection(1, viewport_h) {
                    KeyAction::Repaint
                } else {
                    KeyAction::None
                }
            }
            VK_PRIOR => {
                if self.move_selection(-page_rows, viewport_h) {
                    KeyAction::Repaint
                } else {
                    KeyAction::None
                }
            }
            VK_NEXT => {
                if self.move_selection(page_rows, viewport_h) {
                    KeyAction::Repaint
                } else {
                    KeyAction::None
                }
            }
            VK_HOME if !self.search_focused => {
                if self.select_first(viewport_h) {
                    KeyAction::Repaint
                } else {
                    KeyAction::None
                }
            }
            VK_END if !self.search_focused => {
                if self.select_last(viewport_h) {
                    KeyAction::Repaint
                } else {
                    KeyAction::None
                }
            }
            VK_RETURN | VK_RIGHT if self.page == Page::Processes => {
                if let Some((key, expanded)) = self.selected_group_key()
                    && (vk == VK_RETURN || !expanded)
                {
                    self.toggle_group(&key, viewport_h);
                    return KeyAction::Repaint;
                }
                KeyAction::None
            }
            VK_LEFT if self.page == Page::Processes => {
                if let Some((key, true)) = self.selected_group_key() {
                    self.toggle_group(&key, viewport_h);
                    return KeyAction::Repaint;
                }
                KeyAction::None
            }
            VK_RETURN | VK_RIGHT if self.page == Page::Users => {
                if let Some((sid, expanded)) = self.selected_user_session()
                    && (vk == VK_RETURN || !expanded)
                {
                    self.toggle_user_session(sid, viewport_h);
                    return KeyAction::Repaint;
                }
                KeyAction::None
            }
            VK_LEFT if self.page == Page::Users => {
                if let Some((sid, true)) = self.selected_user_session() {
                    self.toggle_user_session(sid, viewport_h);
                    return KeyAction::Repaint;
                }
                KeyAction::None
            }
            VK_DELETE if !self.search_focused && self.selected_process_pid().is_some() => {
                KeyAction::EndSelectedTask
            }
            _ => KeyAction::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reforge_procs::{MemoryStatus, StartupScope};

    fn mk_row(
        pid: u32,
        name: &str,
        display_name: &str,
        category: ProcessCategory,
        cpu: f32,
        mem_bytes: u64,
    ) -> ProcessRow {
        ProcessRow {
            pid,
            parent_pid: 0,
            created: 1,
            name: name.to_string(),
            display_name: display_name.to_string(),
            exe_path: Some(format!("C:\\bin\\{name}")),
            user_name: Some("derfa".to_string()),
            arch: Some("x64"),
            category,
            cpu_percent: cpu,
            memory_bytes: mem_bytes,
            working_set_bytes: mem_bytes + 4096,
            disk_bytes_per_sec: 0.0,
            gpu_percent: 0.0,
            net_bytes_per_sec: 0.0,
            threads: 4,
            handles: 40,
            session: 1,
            eco_qos: false,
            suspended: false,
        }
    }

    fn sample_rows() -> Vec<ProcessRow> {
        vec![
            mk_row(
                100,
                "opera.exe",
                "Opera GX",
                ProcessCategory::App,
                5.2,
                500_000_000,
            ),
            mk_row(
                101,
                "opera.exe",
                "Opera GX",
                ProcessCategory::App,
                1.3,
                200_000_000,
            ),
            mk_row(
                200,
                "notepad.exe",
                "Editor",
                ProcessCategory::App,
                0.0,
                15_000_000,
            ),
            mk_row(
                300,
                "svchost.exe",
                "svchost.exe",
                ProcessCategory::Windows,
                0.4,
                25_000_000,
            ),
            mk_row(
                400,
                "helper.exe",
                "Helper",
                ProcessCategory::Background,
                0.0,
                8_000_000,
            ),
        ]
    }

    fn sample_summary() -> SystemSummary {
        SystemSummary {
            cpu_percent: 12.5,
            memory: MemoryStatus {
                total_phys: 64 * 1024 * 1024 * 1024,
                avail_phys: 40 * 1024 * 1024 * 1024,
                used_phys: 24 * 1024 * 1024 * 1024,
                load_percent: 37,
            },
            logical_cores: 16,
            uptime_secs: 3661,
            processes: 5,
            threads: 20,
            handles: 200,
        }
    }

    #[test]
    fn layout_matches_measured_geometry() {
        let layout = Layout::compute(1264, 792, false);
        assert_eq!(layout.top_bar.h, 52);
        assert_eq!(layout.nav_rail.w, 240);
        assert_eq!(layout.search_box.x, 404);
        assert_eq!(layout.search_box.y, 10);
        assert_eq!(layout.search_box.w, 427);
        assert_eq!(layout.search_box.h, 32);
        assert_eq!(layout.nav_items[0].h, 36);
        assert_eq!(layout.nav_items[1].y - layout.nav_items[0].y, 40);
        assert_eq!(layout.cmd_bar.h, 48);
        assert_eq!(layout.proc_header_bar.h, 51);
        assert_eq!(layout.details_header_bar.h, 24);
        assert_eq!(layout.proc_cols[0].1.w, 234);
        assert_eq!(layout.proc_cols[1].1.w, 120);
        assert_eq!(layout.proc_cols[2].1.w, 73);
        assert_eq!(layout.proc_cols[6].1.w, 73);
        assert_eq!(layout.details_cols[0].1.w, 145);
        assert_eq!(layout.details_cols[1].1.w, 50);
        assert_eq!(layout.details_cols[6].1.w, 60);
        assert!(layout.details_cols[7].1.w > 200);
        assert_eq!(layout.app_history_header_bar.y, 160);
        assert_eq!(layout.app_history_header_bar.h, 34);
        assert_eq!(layout.app_history_cols[0].1.w, 198);
        assert_eq!(layout.app_history_cols[1].1.w, 107);
        assert_eq!(layout.app_history_cols[2].1.w, 107);
        assert_eq!(layout.app_history_cols[3].1.w, 107);
        assert_eq!(layout.startup_header_bar.y, 151);
        assert_eq!(layout.startup_header_bar.h, 34);
        assert_eq!(layout.users_header_bar.h, 49);
        assert_eq!(layout.services_header_bar.h, 24);
        assert_eq!(layout.services_cols[0].1.w, 180);
        assert_eq!(layout.services_cols[1].1.w, 50);
        assert_eq!(layout.services_cols[2].1.w, 575);
        assert_eq!(layout.services_cols[3].1.w, 100);
        assert_eq!(layout.services_cols[4].1.w, 100);
        assert_eq!(layout.perf_card_rects(2).len(), 6);

        let collapsed = Layout::compute(1264, 792, true);
        assert_eq!(collapsed.nav_rail.w, 48);
        assert_eq!(collapsed.panel.x, 49);
    }

    #[test]
    fn hit_testing_covers_all_primary_controls() {
        let mut st = TaskMgrState::default();
        st.apply_snapshot(sample_summary(), sample_rows(), 500);
        let layout = Layout::compute(1264, 792, false);

        assert_eq!(
            layout.hit_test(&st, layout.search_box.x + 10, layout.search_box.y + 10),
            HitTarget::Search
        );
        assert_eq!(
            layout.hit_test(&st, layout.hamburger_btn.x + 5, layout.hamburger_btn.y + 5),
            HitTarget::Hamburger
        );
        assert_eq!(
            layout.hit_test(&st, layout.nav_items[5].x + 10, layout.nav_items[5].y + 10),
            HitTarget::Nav(Page::Details)
        );
        assert_eq!(
            layout.hit_test(
                &st,
                layout.settings_item.x + 10,
                layout.settings_item.y + 10
            ),
            HitTarget::Nav(Page::Settings)
        );
        assert_eq!(
            layout.hit_test(&st, layout.run_task_btn.x + 10, layout.run_task_btn.y + 10),
            HitTarget::RunTask
        );
        let end_r = layout.end_task_rect(Page::Processes);
        assert_eq!(
            layout.hit_test(&st, end_r.x + 10, end_r.y + 10),
            HitTarget::EndTask
        );
        assert_eq!(
            layout.hit_test(&st, layout.eff_mode_btn.x + 10, layout.eff_mode_btn.y + 10),
            HitTarget::EfficiencyMode
        );
        assert_eq!(
            layout.hit_test(&st, layout.more_btn.x + 10, layout.more_btn.y + 10),
            HitTarget::MoreMenu
        );
        assert_eq!(
            layout.hit_test(
                &st,
                layout.proc_cols[3].1.x + 10,
                layout.proc_cols[3].1.y + 10
            ),
            HitTarget::ColumnHeader(SortColumn::Cpu)
        );
        // Row 0 is CategoryHeader("Apps"), Row 1 is Editor (single), Row 2 is Opera GX (group).
        let group_idx = st
            .display_rows
            .iter()
            .position(|r| matches!(r, DisplayRow::GroupHeader { .. }))
            .unwrap();
        let (y0, _) = st.row_y_span(group_idx).unwrap();
        assert_eq!(
            layout.hit_test(
                &st,
                layout.proc_list_area.x + 20,
                layout.proc_list_area.y + y0 + 10
            ),
            HitTarget::RowChevron(group_idx)
        );
        assert_eq!(
            layout.hit_test(
                &st,
                layout.proc_list_area.x + 90,
                layout.proc_list_area.y + y0 + 10
            ),
            HitTarget::Row(group_idx)
        );
    }

    #[test]
    fn sort_toggle_and_group_expand_collapse() {
        let mut st = TaskMgrState::default();
        st.apply_snapshot(sample_summary(), sample_rows(), 500);
        let before = st.display_rows.len();

        let group_key = match st
            .display_rows
            .iter()
            .find(|r| matches!(r, DisplayRow::GroupHeader { .. }))
            .unwrap()
        {
            DisplayRow::GroupHeader { group_key, .. } => group_key.clone(),
            _ => unreachable!(),
        };
        st.toggle_group(&group_key, 500);
        assert_eq!(st.display_rows.len(), before + 2);
        st.toggle_group(&group_key, 500);
        assert_eq!(st.display_rows.len(), before);

        st.toggle_sort(SortColumn::Cpu, 500);
        assert_eq!(st.sort_processes.column, SortColumn::Cpu);
        assert!(!st.sort_processes.ascending);
        st.toggle_sort(SortColumn::Cpu, 500);
        assert!(st.sort_processes.ascending);
    }

    #[test]
    fn filter_typing_and_keyboard_navigation() {
        let mut st = TaskMgrState::default();
        st.apply_snapshot(sample_summary(), sample_rows(), 500);

        // Ctrl+F focuses search.
        assert_eq!(
            st.handle_key(0x46, true, false, false, 500),
            KeyAction::Repaint
        );
        assert!(st.search_focused);

        st.push_filter_char('o', 500);
        st.push_filter_char('p', 500);
        assert_eq!(st.filter, "op");
        assert!(st.display_rows.iter().all(|r| match r {
            DisplayRow::CategoryHeader { category, .. } => *category == ProcessCategory::App,
            DisplayRow::GroupHeader { name, .. } => name.to_lowercase().contains("op"),
            DisplayRow::SingleProcess(p) | DisplayRow::ChildProcess(p) => {
                p.display_name.to_lowercase().contains("op")
            }
        }));

        // Esc clears filter first, second Esc unfocuses.
        assert_eq!(
            st.handle_key(0x1B, false, false, false, 500),
            KeyAction::Repaint
        );
        assert!(st.filter.is_empty());
        assert!(st.search_focused);
        assert_eq!(
            st.handle_key(0x1B, false, false, false, 500),
            KeyAction::Repaint
        );
        assert!(!st.search_focused);

        // Down selects first selectable row, Enter expands group if on GroupHeader.
        st.handle_key(0x28, false, false, false, 500);
        assert!(st.selected_process_pid().is_some());
        let first_pid = st.selected_process_pid();
        st.handle_key(0x28, false, false, false, 500);
        assert_ne!(st.selected_process_pid(), first_pid);
    }

    #[test]
    fn selection_tracks_pid_across_refresh_and_scroll_clamps() {
        let mut st = TaskMgrState::default();
        st.apply_snapshot(sample_summary(), sample_rows(), 60);
        st.selected_pid = Some(200);
        st.rebuild_views(60);
        assert_eq!(st.selected_process_pid(), Some(200));

        // Re-order by memory descending; PID 200 stays selected even at a new row index.
        let mut next = sample_rows();
        next[2].memory_bytes = 999_000_000;
        st.toggle_sort(SortColumn::Memory, 60);
        st.apply_snapshot(sample_summary(), next, 60);
        assert_eq!(st.selected_process_pid(), Some(200));
        assert_eq!(st.cpu_history.len(), 2);
        assert_eq!(st.mem_history.len(), 2);

        // Scroll clamps properly.
        st.scroll_by(999_999, 60);
        assert_eq!(st.scroll_px, st.max_scroll(60));
        st.scroll_by(-999_999, 60);
        assert_eq!(st.scroll_px, 0);

        // Removing selected PID clears selection.
        let without_200: Vec<ProcessRow> =
            sample_rows().into_iter().filter(|r| r.pid != 200).collect();
        st.apply_snapshot(sample_summary(), without_200, 60);
        assert_eq!(st.selected_row, None);
        assert_eq!(st.selected_pid, None);
    }

    #[test]
    fn german_formatting_helpers_match_reference_style() {
        assert_eq!(format_int_de(0), "0");
        assert_eq!(format_int_de(900), "900");
        assert_eq!(format_int_de(20_832), "20.832");
        assert_eq!(format_int_de(1_234_567), "1.234.567");
        assert_eq!(format_memory_k_de(20_832 * 1024), "20.832 K");
        assert_eq!(
            format_memory_mb_de(2_707 * 1024 * 1024 + 204_800),
            "2.707,2 MB"
        );
        assert_eq!(
            format_memory_gb_de((22.8 * 1024.0 * 1024.0 * 1024.0) as u64),
            "22,8 GB"
        );
        assert_eq!(format_header_pct(35.4), "35%");
        assert_eq!(format_row_pct_de(0.01), "0%");
        assert_eq!(format_row_pct_de(1.34), "1,3%");
        assert_eq!(format_details_cpu(0.2), "00");
        assert_eq!(format_details_cpu(12.4), "12");
        assert_eq!(format_disk_de(0.0), "0 MB/s");
        assert_eq!(format_disk_de(150_000.0), "0,1 MB/s");
    }

    #[test]
    fn perf_kind_switching_and_history_rings() {
        use reforge_procs::{DiskSummary, GpuSummary, NetSummary};

        let mut st = TaskMgrState::default();
        assert_eq!(st.perf_kind, PerfKind::Memory);
        let perf = PerfSample {
            gpu: GpuSummary {
                total_percent: 23.5,
                per_pid: Default::default(),
                adapter_name: "RTX Test".to_string(),
                temperature_c: Some(64),
            },
            net: NetSummary {
                bytes_per_sec: 1_250_000.0, // 10 MBit/s
                recv_bytes_per_sec: 1_000_000.0,
                send_bytes_per_sec: 250_000.0,
                adapter_name: "Ethernet".to_string(),
                per_pid: Default::default(),
            },
            disk: DiskSummary {
                busy_percent: 14.0,
                bytes_per_sec: 5_242_880.0,
            },
            disks: vec![
                reforge_procs::DiskInstance {
                    instance: "0 C:".to_string(),
                    label: "Datentr\u{00E4}ger 0 (C:)".to_string(),
                    kind: "SSD (NVMe)".to_string(),
                    busy_percent: 12.0,
                    bytes_per_sec: 4_000_000.0,
                },
                reforge_procs::DiskInstance {
                    instance: "1 X:".to_string(),
                    label: "Datentr\u{00E4}ger 1 (X:)".to_string(),
                    kind: "SSD (NVMe)".to_string(),
                    busy_percent: 2.0,
                    bytes_per_sec: 1_242_880.0,
                },
            ],
            cpu_ghz: Some(3.20),
        };
        st.apply_perf(perf);
        assert_eq!(st.disk_history.latest(), Some(14.0));
        assert_eq!(st.disk_cards.len(), 2);
        assert_eq!(st.gpu_history.latest(), Some(23.5));
        assert!((st.net_history.latest().unwrap() - 10.0).abs() < 0.01);
        assert_eq!(format_net_rate_de(1_250_000.0), "10,0 MBit/s");
        assert_eq!(format_ghz_de(3.20), "3,20 GHz");
        assert_eq!(
            proc_display_label("AcPowerNotification", Some("x86")),
            "AcPowerNotification (32 Bit)"
        );
        assert_eq!(proc_display_label("AI OS", Some("x64")), "AI OS");
        assert_eq!(net_util_percent(0.0), 0.0);
        assert_eq!(net_util_percent(12_500.0), 1.0);

        let layout = Layout::compute(1264, 792, false);
        st.set_page(Page::Performance, layout.list_area(Page::Performance).h);
        // Search box is hidden (not hit-testable) on Performance and Settings pages.
        assert_eq!(
            layout.hit_test(&st, layout.search_box.x + 20, layout.search_box.y + 10),
            HitTarget::None
        );
        for (kind, r) in layout.perf_card_rects(st.disk_cards.len()) {
            assert_eq!(
                layout.hit_test(&st, r.x + 10, r.y + 10),
                HitTarget::PerfCard(kind)
            );
            st.perf_kind = kind;
            assert_eq!(st.perf_kind, kind);
        }
    }

    #[test]
    fn startup_filtering_and_sorting() {
        let mut st = TaskMgrState::default();
        let entries = vec![
            StartupEntry {
                name: "Discord".to_string(),
                command: r#""C:\Discord\Discord.exe""#.to_string(),
                publisher: "Discord Inc.".to_string(),
                source: "HKCU Run".to_string(),
                impact: "Nicht gemessen".to_string(),
                status: StartupStatus::Enabled,
                reg_scope: StartupScope::HkcuRun,
                reg_value_name: "Discord".to_string(),
            },
            StartupEntry {
                name: "Alpha".to_string(),
                command: r"C:\Alpha\alpha.exe".to_string(),
                publisher: "Acme".to_string(),
                source: "HKLM Run".to_string(),
                impact: "Keine".to_string(),
                status: StartupStatus::Disabled,
                reg_scope: StartupScope::HklmRun,
                reg_value_name: "Alpha".to_string(),
            },
            StartupEntry {
                name: "Zebra".to_string(),
                command: r"C:\Zebra\zebra.exe".to_string(),
                publisher: "Beta Corp".to_string(),
                source: "HKCU Run".to_string(),
                impact: "Nicht gemessen".to_string(),
                status: StartupStatus::Enabled,
                reg_scope: StartupScope::HkcuRun,
                reg_value_name: "Zebra".to_string(),
            },
        ];
        st.set_page(Page::Startup, 400);
        st.bios_time_ms = Some(9_300);
        assert_eq!(st.bios_time_ms, Some(9_300));
        st.set_startup_entries(entries, 400);
        assert!(!st.can_enable_startup());
        assert!(!st.can_disable_startup());
        // Default sort is Status descending: Enabled first (Discord, Zebra), then Disabled (Alpha).
        assert_eq!(st.startup_rows[0].name, "Discord");
        assert_eq!(st.startup_rows[2].name, "Alpha");
        st.select_row(0);
        assert!(!st.can_enable_startup());
        assert!(st.can_disable_startup());
        st.select_row(2);
        assert!(st.can_enable_startup());
        assert!(!st.can_disable_startup());

        st.toggle_startup_sort(StartupSortColumn::Name, 400);
        assert_eq!(st.startup_rows[0].name, "Alpha");
        assert_eq!(st.startup_rows[2].name, "Zebra");

        st.toggle_startup_sort(StartupSortColumn::Publisher, 400);
        assert_eq!(st.startup_rows[0].publisher, "Acme");

        st.set_filter("discord".to_string(), 400);
        assert_eq!(st.startup_rows.len(), 1);
        assert_eq!(st.startup_rows[0].name, "Discord");
    }

    #[test]
    fn services_filtering_and_sorting() {
        let mut st = TaskMgrState::default();
        let entries = vec![
            ServiceEntry {
                name: "Spooler".to_string(),
                pid: Some(1200),
                description: "Druckwarteschlange".to_string(),
                status: ServiceStatus::Running,
                group: "SpoolerGroup".to_string(),
            },
            ServiceEntry {
                name: "AudioSrv".to_string(),
                pid: Some(800),
                description: "Windows-Audio".to_string(),
                status: ServiceStatus::Running,
                group: "AudioGroup".to_string(),
            },
            ServiceEntry {
                name: "BITS".to_string(),
                pid: None,
                description: "Intelligenter Hintergrundtransfer".to_string(),
                status: ServiceStatus::Stopped,
                group: "netsvcs".to_string(),
            },
        ];
        st.set_page(Page::Services, 400);
        st.set_services(entries, 400);
        assert!(!st.can_start_service());
        assert!(!st.can_stop_service());
        assert!(!st.can_restart_service());
        assert_eq!(st.service_rows[0].name, "AudioSrv");
        st.select_row(0);
        assert!(!st.can_start_service());
        assert!(st.can_stop_service());
        assert!(st.can_restart_service());

        st.toggle_service_sort(ServiceSortColumn::Pid, 400);
        assert_eq!(st.service_rows[0].name, "BITS");
        assert_eq!(st.service_rows[2].name, "Spooler");
        st.select_row(0);
        assert!(st.can_start_service());
        assert!(!st.can_stop_service());
        assert!(!st.can_restart_service());

        st.toggle_service_sort(ServiceSortColumn::Group, 400);
        assert_eq!(st.service_rows[0].group, "AudioGroup");

        st.set_filter("druck".to_string(), 400);
        assert_eq!(st.service_rows.len(), 1);
        assert_eq!(st.service_rows[0].name, "Spooler");
    }

    #[test]
    fn users_rows_expand_collapse_and_gpu_sort() {
        let mut st = TaskMgrState::default();
        let mut rows = sample_rows();
        rows[0].gpu_percent = 1.5;
        rows[2].gpu_percent = 18.0;
        st.apply_snapshot(sample_summary(), rows, 400);

        // GPU sort round-trip through SavedSort.
        st.toggle_sort(SortColumn::Gpu, 400);
        assert_eq!(st.sort_processes.column, SortColumn::Gpu);
        assert!(!st.sort_processes.ascending);
        let saved = st.to_settings(None);
        assert_eq!(saved.processes_sort.column, SavedSortColumn::Gpu);
        let restored = TaskMgrState::from_settings(&saved);
        assert_eq!(restored.sort_processes.column, SortColumn::Gpu);

        // Users tab expand/collapse.
        st.set_page(Page::Users, 400);
        let sessions = vec![UserSessionRow {
            session_id: 1,
            user_name: "derfa".to_string(),
            status: "Aktiv".to_string(),
            process_count: 5,
            cpu_percent: 6.9,
            memory_bytes: 748_000_000,
            disk_bytes_per_sec: 0.0,
            net_bytes_per_sec: 0.0,
        }];
        st.set_user_sessions(sessions, 400);
        assert_eq!(st.user_rows.len(), 1);

        st.toggle_user_session(1, 400);
        assert_eq!(st.user_rows.len(), 6);
        assert!(matches!(
            st.user_rows[0],
            UserDisplayRow::Session { expanded: true, .. }
        ));
        st.toggle_user_session(1, 400);
        assert_eq!(st.user_rows.len(), 1);
    }

    #[test]
    fn app_history_tracking_sort_filter_and_reset() {
        let mut st = TaskMgrState::default();
        st.set_page(Page::AppHistory, 400);
        let mut rows = sample_rows();
        rows[0].net_bytes_per_sec = 5_000.0;
        rows[4].net_bytes_per_sec = 50_000.0;
        rows[4].cpu_percent = 20.0;
        st.record_app_history(&rows, 8, 2.0);
        // Includes App (Opera GX, Editor) + Background (Helper), skips Windows (svchost.exe).
        assert_eq!(st.app_history_rows.len(), 3);
        assert_eq!(st.app_history_rows[0].name, "Editor");
        assert_eq!(st.app_history_rows[1].name, "Helper");
        assert_eq!(st.app_history_rows[2].name, "Opera GX");

        // Sort by CPU descending -> Helper first.
        st.toggle_app_history_sort(AppHistorySort::CpuTime, 400);
        assert!(!st.sort_app_history_asc);
        assert_eq!(st.app_history_rows[0].name, "Helper");
        st.toggle_app_history_sort(AppHistorySort::CpuTime, 400);
        assert!(st.sort_app_history_asc);
        assert_eq!(st.app_history_rows[0].name, "Editor");

        // Sort by Network descending -> Helper first.
        st.toggle_app_history_sort(AppHistorySort::NetBytes, 400);
        assert!(!st.sort_app_history_asc);
        assert_eq!(st.app_history_rows[0].name, "Helper");

        // Filter narrows results.
        st.set_filter("opera".to_string(), 400);
        assert_eq!(st.app_history_rows.len(), 1);
        assert_eq!(st.app_history_rows[0].name, "Opera GX");
        st.set_filter(String::new(), 400);
        assert_eq!(st.app_history_rows.len(), 3);

        // Reset clears rows and selection.
        st.select_row(0);
        let layout = Layout::compute(1264, 792, false);
        assert_eq!(
            layout.hit_test(
                &st,
                layout.app_history_reset_link.x + 10,
                layout.app_history_reset_link.y + 8
            ),
            HitTarget::AppHistoryReset
        );
        st.reset_app_history(400);
        assert!(st.app_history_rows.is_empty());
        assert!(st.app_history.is_empty());
        assert_eq!(st.selected_row, None);
    }

    #[test]
    fn perf_window_resource_modes_resize_and_helpers() {
        let mut st = TaskMgrState::default();
        assert_eq!(st.perf_window, PerfGraphWindow::Minutes4);
        assert_eq!(st.perf_window.samples(), 240);
        assert_eq!(st.perf_window.axis_label(RefreshSpeed::Normal), "4 Minuten");
        assert_eq!(
            PerfGraphWindow::Seconds60.axis_label(RefreshSpeed::Normal),
            "60 Sekunden"
        );
        assert_eq!(
            st.perf_window.axis_label(RefreshSpeed::Paused),
            "Angehalten"
        );
        let vals: Vec<f32> = (0..100).map(|i| i as f32).collect();
        assert_eq!(
            slice_for_window(&vals, PerfGraphWindow::Minutes4).len(),
            100
        );
        assert_eq!(
            slice_for_window(&vals, PerfGraphWindow::Seconds60).len(),
            60
        );
        assert_eq!(slice_for_window(&vals, PerfGraphWindow::Seconds60)[0], 40.0);

        // Column width clamping and resize border hit-test.
        let layout = Layout::compute_with_cols(1264, 792, false, [10, 120, 999, 73, 73, 73, 73]);
        assert_eq!(layout.proc_cols[0].1.w, theme::PROC_COL_MIN_W);
        assert_eq!(layout.proc_cols[2].1.w, theme::PROC_COL_MAX_W);
        assert_eq!(
            layout
                .proc_col_resize_hit(layout.proc_cols[0].1.right(), layout.proc_header_bar.y + 10),
            Some(0)
        );
        assert_eq!(
            layout.proc_col_resize_hit(layout.proc_cols[0].1.x + 20, layout.proc_header_bar.y + 10),
            None
        );

        // Resource value formatters (values vs percentages).
        assert_eq!(
            format_proc_mem(512 * 1024 * 1024, 1024 * 1024 * 1024, true),
            "50,0%"
        );
        assert_eq!(
            format_proc_mem(100 * 1024 * 1024, 1024 * 1024 * 1024, false),
            "100,0 MB"
        );
        assert_eq!(
            format_proc_disk(5_000_000.0, 10_000_000.0, 20.0, true),
            "10,0%"
        );
        assert_eq!(format_proc_disk(0.0, 0.0, 0.0, false), "0 MB/s");
        assert_eq!(format_proc_net(0.0, false), "0 MBit/s");
        assert_eq!(format_proc_net(12_500_000.0, true), "10,0%");

        // Packaged-app filter on App-Verlauf.
        let mut rows = sample_rows();
        rows[0].cpu_percent = 5.0;
        st.record_app_history(&rows, 8, 1.0);
        assert_eq!(st.app_history_rows.len(), 3);
        let mut pkgs = HashSet::new();
        pkgs.insert("c:\\bin\\opera.exe".to_string());
        st.set_packaged_exes(pkgs);
        st.set_app_history_only_packaged(true, 400);
        assert_eq!(st.app_history_rows.len(), 1);
        assert_eq!(st.app_history_rows[0].name, "Opera GX");
        st.set_app_history_only_packaged(false, 400);
        assert_eq!(st.app_history_rows.len(), 3);

        // Online search URL encoding.
        assert_eq!(
            online_search_url("svchost.exe service"),
            "https://www.bing.com/search?q=svchost.exe+service"
        );

        // User display name substitution.
        let mut sessions = vec![UserSessionRow {
            session_id: 1,
            user_name: "derfa".to_string(),
            status: "Aktiv".to_string(),
            process_count: 10,
            cpu_percent: 1.0,
            memory_bytes: 1024,
            disk_bytes_per_sec: 0.0,
            net_bytes_per_sec: 0.0,
        }];
        apply_user_display_name(&mut sessions, Some("DERFA"), Some("derfayber@gmail.com"));
        assert_eq!(sessions[0].user_name, "derfayber@gmail.com");

        // Affinity mask helpers.
        assert_eq!(affinity_mask_for_count(4), 0b1111);
        assert_eq!(toggle_affinity_bit(0b1111, 2, 0b1111), Some(0b1011));
        assert_eq!(toggle_affinity_bit(0b0100, 2, 0b1111), None);

        // Settings round-trip preserves new fields.
        st.perf_window = PerfGraphWindow::Seconds60;
        st.mem_as_percent = true;
        st.disk_as_percent = true;
        st.net_as_percent = true;
        st.app_history_only_packaged = true;
        st.proc_col_widths = [250, 110, 73, 73, 80, 73, 73];
        let saved = st.to_settings(None);
        let restored = TaskMgrState::from_settings(&saved);
        assert_eq!(restored.perf_window, PerfGraphWindow::Seconds60);
        assert!(restored.mem_as_percent && restored.disk_as_percent && restored.net_as_percent);
        assert!(restored.app_history_only_packaged);
        assert_eq!(restored.proc_col_widths[0], 250);
    }

    #[test]
    fn no_em_dash_in_portable_sources() {
        for (name, src) in [
            ("theme.rs", include_str!("theme.rs")),
            ("state.rs", include_str!("state.rs")),
            ("main.rs", include_str!("main.rs")),
            ("sys_ext.rs", include_str!("sys_ext.rs")),
            ("window.rs", include_str!("window.rs")),
        ] {
            assert!(!src.contains('\u{2014}'), "em-dash found in {name}");
        }
    }

    fn loaded_state() -> TaskMgrState {
        let mut st = TaskMgrState::default();
        let mut rows = sample_rows();
        rows.push(mk_row(
            500,
            "monitor.exe",
            "\u{00DC}berwachung f\u{00FC}r Ger\u{00E4}te",
            ProcessCategory::Background,
            0.0,
            8_000_000,
        ));
        st.apply_snapshot(sample_summary(), rows, 400);
        st.set_services(
            vec![ServiceEntry {
                name: "AppIDSvc".to_string(),
                pid: Some(4711),
                description: "Anwendungsidentit\u{00E4}t".to_string(),
                status: ServiceStatus::Running,
                group: "netsvcs".to_string(),
            }],
            400,
        );
        st
    }

    #[test]
    fn search_without_results_is_empty_and_escape_restores() {
        const VK_DOWN: u16 = 0x28;
        const VK_END: u16 = 0x23;
        const VK_ESCAPE: u16 = 0x1B;
        let mut st = loaded_state();
        let before = st.display_rows.len();
        st.select_row(1);
        st.search_focused = true;
        st.set_filter("zzzz_no_such_process".to_string(), 400);
        assert!(st.display_rows.is_empty());
        assert!(st.details_rows.is_empty());
        assert!(st.service_rows.is_empty());
        assert_eq!(st.row_count(), 0);
        assert_eq!(st.selected_row, None);
        assert_eq!(st.selected_pid, None);
        for vk in [VK_DOWN, VK_END] {
            st.handle_key(vk, false, false, false, 400);
        }
        assert_eq!(st.scroll_px, 0);
        // The first Esc clears the text, the second leaves the search box.
        st.handle_key(VK_ESCAPE, false, false, false, 400);
        assert!(st.filter.is_empty());
        assert!(st.search_focused);
        assert_eq!(st.display_rows.len(), before);
        st.handle_key(VK_ESCAPE, false, false, false, 400);
        assert!(!st.search_focused);
    }

    #[test]
    fn search_handles_umlauts_and_numeric_pids() {
        let mut st = loaded_state();
        for query in [
            "\u{00FC}ber",
            "\u{00DC}BER",
            "GER\u{00C4}TE",
            " f\u{00FC}r ",
        ] {
            st.set_filter(query.to_string(), 400);
            assert_eq!(st.details_rows.len(), 1, "query {query:?}");
            assert_eq!(st.details_rows[0].pid, 500);
        }
        st.set_filter("IDENTIT\u{00C4}T".to_string(), 400);
        assert_eq!(st.service_rows.len(), 1);
        st.set_filter("500".to_string(), 400);
        assert_eq!(st.details_rows.len(), 1);
        assert_eq!(st.details_rows[0].pid, 500);
        st.set_filter("4711".to_string(), 400);
        assert_eq!(st.service_rows.len(), 1);
    }

    #[test]
    fn rapid_tab_switching_keeps_selection_and_scroll_in_bounds() {
        let mut st = loaded_state();
        let pages = [
            Page::Processes,
            Page::Performance,
            Page::AppHistory,
            Page::Startup,
            Page::Users,
            Page::Details,
            Page::Services,
            Page::Settings,
        ];
        for i in 0..2_000_usize {
            st.set_page(pages[(i * 5 + 3) % pages.len()], 400);
            if i % 3 == 0 && st.row_count() > 0 {
                st.select_row(i % st.row_count());
            }
            if i % 7 == 0 {
                let text = if i % 14 == 0 { "opera" } else { "" };
                st.set_filter(text.to_string(), 400);
            }
            assert!(st.selected_row.is_none_or(|r| r < st.row_count().max(1)));
            assert!(st.scroll_px >= 0);
        }
    }

    #[test]
    fn column_sort_does_not_depend_on_input_order() {
        let mut forward = loaded_state();
        let mut reversed = TaskMgrState::default();
        let mut rows = forward.rows.clone();
        rows.reverse();
        reversed.apply_snapshot(sample_summary(), rows, 400);
        let order =
            |st: &TaskMgrState| -> Vec<u32> { st.details_rows.iter().map(|r| r.pid).collect() };
        forward.set_page(Page::Details, 400);
        reversed.set_page(Page::Details, 400);
        for column in [
            SortColumn::Name,
            SortColumn::Cpu,
            SortColumn::Memory,
            SortColumn::Pid,
            SortColumn::Disk,
        ] {
            forward.toggle_sort(column, 400);
            reversed.toggle_sort(column, 400);
            let first = order(&forward);
            assert_eq!(first, order(&reversed), "{column:?}");
            // Two more toggles return to the same direction and the same order.
            forward.toggle_sort(column, 400);
            forward.toggle_sort(column, 400);
            reversed.toggle_sort(column, 400);
            reversed.toggle_sort(column, 400);
            assert_eq!(order(&forward), first, "{column:?}");
        }
    }
}
