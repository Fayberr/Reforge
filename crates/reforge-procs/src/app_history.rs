//! App History (App-Verlauf) live session accumulator and formatting helpers.
//!
//! Portable across all hosts. Accumulates per-app CPU time and network bytes from `ProcessRow`
//! samples across ticks, grouping multiple processes belonging to the same executable or app name.

use std::cmp::Ordering;
use std::collections::HashMap;

use crate::{ProcessCategory, ProcessRow};

/// One accumulated row in the App History tab.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppHistoryRow {
    pub name: String,
    pub exe_name: String,
    pub exe_path: Option<String>,
    pub cpu_time_secs: f64,
    pub net_bytes: u64,
    pub notifications: u64,
}

/// Sort column for `AppHistoryTracker::rows_sorted`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppHistorySort {
    Name,
    CpuTime,
    NetBytes,
}

/// Session-scoped accumulator of per-app CPU time and network transfer.
#[derive(Clone, Debug, Default)]
pub struct AppHistoryTracker {
    entries: HashMap<String, AppHistoryRow>,
    include_background: bool,
}

impl AppHistoryTracker {
    /// Create a new empty tracker that records `ProcessCategory::App` entries by default.
    pub fn new() -> Self {
        Self::default()
    }

    /// Control whether `ProcessCategory::Background` processes are included alongside apps.
    pub fn set_include_background(&mut self, include: bool) {
        self.include_background = include;
    }

    /// Returns whether `ProcessCategory::Background` processes are currently included.
    pub fn include_background(&self) -> bool {
        self.include_background
    }

    /// Returns the number of distinct apps tracked in the current session.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no app rows have been recorded yet (or right after `reset`).
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Accumulate CPU time and network bytes for one tick of `dt_secs` seconds.
    ///
    /// Non-positive or non-finite `dt_secs` values are ignored. `cores` is clamped to at least 1.
    pub fn record_tick(&mut self, rows: &[ProcessRow], cores: u32, dt_secs: f64) {
        if dt_secs <= 0.0 || !dt_secs.is_finite() {
            return;
        }
        let cores_f = cores.max(1) as f64;

        for row in rows {
            let include = row.category == ProcessCategory::App
                || (self.include_background && row.category == ProcessCategory::Background);
            if !include {
                continue;
            }

            let key = row
                .exe_path
                .as_deref()
                .filter(|p| !p.trim().is_empty())
                .unwrap_or(&row.name)
                .to_lowercase();

            let display = if !row.display_name.trim().is_empty() {
                row.display_name.as_str()
            } else {
                row.name.as_str()
            };

            let cpu_delta = if row.cpu_percent.is_finite() && row.cpu_percent > 0.0 {
                row.cpu_percent as f64 * cores_f * dt_secs / 100.0
            } else {
                0.0
            };
            let net_delta = if row.net_bytes_per_sec.is_finite() && row.net_bytes_per_sec > 0.0 {
                (row.net_bytes_per_sec * dt_secs).round().max(0.0) as u64
            } else {
                0
            };

            let entry = self.entries.entry(key).or_insert_with(|| AppHistoryRow {
                name: display.to_string(),
                exe_name: row.name.clone(),
                exe_path: row.exe_path.clone(),
                cpu_time_secs: 0.0,
                net_bytes: 0,
                notifications: 0,
            });
            if entry.name.is_empty() && !display.is_empty() {
                entry.name = display.to_string();
            }
            if entry.exe_path.is_none() && row.exe_path.is_some() {
                entry.exe_path = row.exe_path.clone();
            }
            entry.cpu_time_secs += cpu_delta;
            entry.net_bytes = entry.net_bytes.saturating_add(net_delta);
        }
    }

    /// Clear all accumulated session usage data ("Auslastungsverlauf löschen").
    pub fn reset(&mut self) {
        self.entries.clear();
    }

    /// Return all tracked rows sorted by name ascending (matching Task Manager's default sort).
    pub fn rows(&self) -> Vec<AppHistoryRow> {
        self.rows_sorted(AppHistorySort::Name, true)
    }

    /// Return all tracked rows sorted by the requested column and direction.
    pub fn rows_sorted(&self, sort: AppHistorySort, ascending: bool) -> Vec<AppHistoryRow> {
        let mut out: Vec<AppHistoryRow> = self.entries.values().cloned().collect();
        out.sort_by(|a, b| {
            let cmp = match sort {
                AppHistorySort::Name => cmp_name(a, b),
                AppHistorySort::CpuTime => a
                    .cpu_time_secs
                    .total_cmp(&b.cpu_time_secs)
                    .then_with(|| cmp_name(a, b)),
                AppHistorySort::NetBytes => {
                    a.net_bytes.cmp(&b.net_bytes).then_with(|| cmp_name(a, b))
                }
            };
            if ascending { cmp } else { cmp.reverse() }
        });
        out
    }
}

fn cmp_name(a: &AppHistoryRow, b: &AppHistoryRow) -> Ordering {
    a.name
        .to_lowercase()
        .cmp(&b.name.to_lowercase())
        .then_with(|| a.exe_name.to_lowercase().cmp(&b.exe_name.to_lowercase()))
}

/// Format cumulative CPU duration as `H:MM:SS` (for example `"0:00:00"` or `"0:04:12"`).
pub fn format_cpu_duration(secs: f64) -> String {
    let total = if secs.is_finite() && secs > 0.0 {
        secs.floor() as u64
    } else {
        0
    };
    let hours = total / 3_600;
    let mins = (total % 3_600) / 60;
    let rem = total % 60;
    format!("{hours}:{mins:02}:{rem:02}")
}

/// Format byte usage in German App History style (`"0 MB"` below 0.05 MB, else `"12,4 MB"`).
pub fn format_mb_int_de(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb < 0.05 {
        "0 MB".to_string()
    } else {
        format!("{} MB", format!("{mb:.1}").replace('.', ","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        pid: u32,
        name: &str,
        display_name: &str,
        exe_path: Option<&str>,
        category: ProcessCategory,
        cpu_percent: f32,
        net_bytes_per_sec: f64,
    ) -> ProcessRow {
        ProcessRow {
            pid,
            parent_pid: 0,
            created: 1,
            name: name.to_string(),
            display_name: display_name.to_string(),
            exe_path: exe_path.map(str::to_string),
            user_name: None,
            arch: None,
            category,
            cpu_percent,
            memory_bytes: 0,
            working_set_bytes: 0,
            disk_bytes_per_sec: 0.0,
            gpu_percent: 0.0,
            net_bytes_per_sec,
            threads: 1,
            handles: 1,
            session: 1,
            eco_qos: false,
            suspended: false,
        }
    }

    #[test]
    fn tracker_accumulates_cpu_and_net_and_groups_by_exe() {
        let mut tracker = AppHistoryTracker::new();
        let tick1 = vec![
            row(
                1,
                "chrome.exe",
                "Google Chrome",
                Some(r"C:\Apps\Chrome\chrome.exe"),
                ProcessCategory::App,
                25.0,
                1_000.0,
            ),
            row(
                2,
                "chrome.exe",
                "Google Chrome",
                Some(r"c:\apps\chrome\chrome.exe"),
                ProcessCategory::App,
                12.5,
                500.0,
            ),
            row(
                3,
                "bg.exe",
                "Background",
                None,
                ProcessCategory::Background,
                50.0,
                2_000.0,
            ),
            row(
                4,
                "svchost.exe",
                "svchost.exe",
                None,
                ProcessCategory::Windows,
                10.0,
                999.0,
            ),
        ];

        // 8 cores, dt = 2.0 s:
        // Chrome CPU = (25 + 12.5) * 8 * 2 / 100 = 6.0 s
        // Chrome Net = (1000 + 500) * 2 = 3000 bytes
        tracker.record_tick(&tick1, 8, 2.0);
        tracker.record_tick(&tick1, 8, 0.0);
        tracker.record_tick(&tick1, 8, -1.0);
        tracker.record_tick(&tick1, 8, f64::NAN);

        let rows = tracker.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Google Chrome");
        assert_eq!(rows[0].exe_name, "chrome.exe");
        assert!((rows[0].cpu_time_secs - 6.0).abs() < 0.001);
        assert_eq!(rows[0].net_bytes, 3_000);
        assert_eq!(rows[0].notifications, 0);

        // Including background picks up bg.exe but still skips Windows processes.
        tracker.set_include_background(true);
        assert!(tracker.include_background());
        tracker.record_tick(&tick1, 8, 1.0);
        assert_eq!(tracker.len(), 2);

        let by_cpu = tracker.rows_sorted(AppHistorySort::CpuTime, false);
        assert_eq!(by_cpu[0].name, "Google Chrome");
        assert!((by_cpu[0].cpu_time_secs - 9.0).abs() < 0.001);
        assert_eq!(by_cpu[0].net_bytes, 4_500);
        assert_eq!(by_cpu[1].name, "Background");
        assert!((by_cpu[1].cpu_time_secs - 4.0).abs() < 0.001);
        assert_eq!(by_cpu[1].net_bytes, 2_000);

        let by_net = tracker.rows_sorted(AppHistorySort::NetBytes, true);
        assert_eq!(by_net[0].name, "Background");
        assert_eq!(by_net[1].name, "Google Chrome");

        let by_name = tracker.rows();
        assert_eq!(by_name[0].name, "Background");
        assert_eq!(by_name[1].name, "Google Chrome");

        tracker.reset();
        assert!(tracker.is_empty());
        assert!(tracker.rows().is_empty());
    }

    #[test]
    fn format_cpu_duration_matches_taskmgr_style() {
        assert_eq!(format_cpu_duration(0.0), "0:00:00");
        assert_eq!(format_cpu_duration(-5.0), "0:00:00");
        assert_eq!(format_cpu_duration(f64::NAN), "0:00:00");
        assert_eq!(format_cpu_duration(4.9), "0:00:04");
        assert_eq!(format_cpu_duration(252.0), "0:04:12");
        assert_eq!(format_cpu_duration(3_661.0), "1:01:01");
    }

    #[test]
    fn format_mb_int_de_matches_zero_and_decimal_comma() {
        assert_eq!(format_mb_int_de(0), "0 MB");
        assert_eq!(format_mb_int_de(1024), "0 MB");
        assert_eq!(format_mb_int_de(1024 * 1024), "1,0 MB");
        let bytes_12_4 = (12.4 * 1024.0 * 1024.0) as u64;
        assert_eq!(format_mb_int_de(bytes_12_4), "12,4 MB");
    }
}
