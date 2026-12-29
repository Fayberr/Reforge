//! Portable and Windows data layer for Reforge Center.
//!
//! Reads live state strictly read-only (`disabled` kill-switch, `manifest-*.json`, `bin/reforge-*.exe`,
//! `cache/` size, `launcher.log`, `watcher.log`). Mutating helpers only run when explicitly invoked
//! by a user click or inside an isolated scratch directory during `--selftest`.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;

/// Maximum number of log lines kept in memory per log file.
pub const MAX_LOG_LINES: usize = 120;

/// Root directory containing Reforge runtime state (`%LOCALAPPDATA%\Reforge` by default).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReforgeRoot {
    pub dir: PathBuf,
}

impl ReforgeRoot {
    pub fn from_dir(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn default_root() -> Self {
        let dir = std::env::var_os("LOCALAPPDATA")
            .map(|base| PathBuf::from(base).join("Reforge"))
            .unwrap_or_else(|| PathBuf::from("Reforge"));
        Self { dir }
    }

    pub fn disabled_path(&self) -> PathBuf {
        self.dir.join("disabled")
    }

    pub fn bin_dir(&self) -> PathBuf {
        self.dir.join("bin")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.dir.join("cache")
    }

    pub fn launcher_log_path(&self) -> PathBuf {
        self.dir.join("launcher.log")
    }

    pub fn watcher_log_path(&self) -> PathBuf {
        self.dir.join("watcher.log")
    }

    pub fn settings_path(&self) -> PathBuf {
        resolve_settings_path(
            &self.dir,
            std::env::var_os("REFORGE_CENTER_SETTINGS").as_deref(),
        )
    }
}

/// Resolve the settings JSON path, honoring a non-empty `REFORGE_CENTER_SETTINGS` override.
pub fn resolve_settings_path(root_dir: &Path, env_override: Option<&OsStr>) -> PathBuf {
    if let Some(path) = env_override
        && !path.is_empty()
    {
        return PathBuf::from(path);
    }
    root_dir.join("center.json")
}

/// Logical identifier for each Reforge component shown in Reforge Center.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ComponentId {
    Explorer,
    TaskMgr,
    Photos,
    Player,
    Taskbar,
    Flyouts,
    Rf,
}

/// Static honest metadata for a Reforge component.
#[derive(Clone, Copy, Debug)]
pub struct ComponentCard {
    pub id: ComponentId,
    pub key: &'static str,
    pub title: &'static str,
    pub exe_name: Option<&'static str>,
    pub subtitle: &'static str,
    pub status_detail: &'static str,
    pub hookable: bool,
    pub planned: bool,
    pub glyph: &'static str,
}

/// Hookable component IDs checked by read-only `reforge.exe status <component>`.
pub const HOOK_COMPONENTS: [&str; 4] = ["explorer", "explorer-watch", "photos", "player"];

/// Canonical list of all Reforge suite components with honest status notes.
pub const COMPONENTS: [ComponentCard; 7] = [
    ComponentCard {
        id: ComponentId::Explorer,
        key: "explorer",
        title: "File Explorer",
        exe_name: Some("reforge-explorer.exe"),
        subtitle: "Schneller Ersatz für Ordnerfenster, Tabs, Suche und Vorschau",
        status_detail: "Hooks: explorer (Ordner/Laufwerke) und explorer-watch (Win+E)",
        hookable: true,
        planned: false,
        glyph: "\u{E8B7}",
    },
    ComponentCard {
        id: ComponentId::TaskMgr,
        key: "taskmgr",
        title: "Task-Manager",
        exe_name: Some("reforge-taskmgr.exe"),
        subtitle: "Prozesse, Leistung, Autostart, Benutzer, Details und Dienste",
        status_detail: "Alle 7 Tabs live, kein Hook installiert",
        hookable: false,
        planned: false,
        glyph: "\u{E9D9}",
    },
    ComponentCard {
        id: ComponentId::Photos,
        key: "photos",
        title: "Photos (Bildbetrachter)",
        exe_name: Some("reforge-photos.exe"),
        subtitle: "Sofortige Bildanzeige mit Zoom, Prefetch und Filmstreifen",
        status_detail: "Hook: photos (PNG, JPG, WebP, BMP, GIF)",
        hookable: true,
        planned: false,
        glyph: "\u{EB9F}",
    },
    ComponentCard {
        id: ComponentId::Player,
        key: "player",
        title: "Video-Player",
        exe_name: Some("reforge-player.exe"),
        subtitle: "Nativer Media-Foundation-Player ohne externe DLLs",
        status_detail: "Hook: player (MP4, MKV, MOV, WebM, AVI)",
        hookable: true,
        planned: false,
        glyph: "\u{E714}",
    },
    ComponentCard {
        id: ComponentId::Flyouts,
        key: "quicksettings",
        title: "Schnelleinstellungen",
        exe_name: Some("reforge-quicksettings.exe"),
        subtitle: "Netzwerk, Audio, Lautstärkemixer, Helligkeit, Bluetooth und Energiemodus",
        status_detail: "Eigenständiges Flyout, Normal- oder Resident-Modus (--resident)",
        hookable: false,
        planned: false,
        glyph: "\u{E713}",
    },
    ComponentCard {
        id: ComponentId::Rf,
        key: "rf",
        title: "Schnelle Befehle (rf.exe)",
        exe_name: Some("rf.exe"),
        subtitle: "Native CLI-Befehle für ps, svc, net, ls, cat, find, grep und which",
        status_detail: "Eigenständige CLI (rf.exe), kein Hook erforderlich",
        hookable: false,
        planned: false,
        glyph: "\u{E756}",
    },
    ComponentCard {
        id: ComponentId::Taskbar,
        key: "taskbar",
        title: "Taskleiste & Infobereich",
        exe_name: None,
        subtitle: "Ersatz für Taskleiste, Infobereich und Fensterknöpfe",
        status_detail: "Geplant (Shell-Ersetzung, höchste Sicherheitsstufe)",
        hookable: false,
        planned: true,
        glyph: "\u{E7F4}",
    },
];

/// Read-only registry drift status reported by `reforge.exe status <component>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DriftState {
    Active,
    Drift(Vec<String>),
    Inactive,
    Unknown(String),
}

impl DriftState {
    pub fn badge_label(&self) -> &'static str {
        match self {
            DriftState::Active => "Aktiv",
            DriftState::Drift(_) => "Drift erkannt",
            DriftState::Inactive => "Inaktiv",
            DriftState::Unknown(_) => "Unbekannt",
        }
    }

    pub fn detail_text(&self) -> Option<String> {
        match self {
            DriftState::Active => Some("Registry entspricht dem Reforge-Plan".to_string()),
            DriftState::Drift(notes) if !notes.is_empty() => Some(notes.join(" | ")),
            DriftState::Drift(_) => {
                Some("Abweichende oder unvollständige Registry-Werte erkannt".to_string())
            }
            DriftState::Inactive => Some("Kein aktiver Registry-Hook".to_string()),
            DriftState::Unknown(err) => Some(err.clone()),
        }
    }
}

/// Parse stdout of read-only `reforge.exe status <component>`.
pub fn parse_reforge_status_output(output: &str) -> DriftState {
    let mut lines = output.lines();
    while let Some(raw) = lines.next() {
        let trimmed = raw.trim();
        let Some(rest) = trimmed
            .strip_prefix("current state:")
            .or_else(|| trimmed.strip_prefix("Current state:"))
        else {
            continue;
        };
        let state = rest.trim();
        let lower = state.to_ascii_lowercase();
        if lower == "installed" {
            return DriftState::Active;
        }
        if lower == "not installed" {
            return DriftState::Inactive;
        }
        if lower.starts_with("partial") || lower.contains("changed by something else") {
            let mut notes = Vec::new();
            for next in lines {
                if next.starts_with("    ") || next.starts_with('\t') {
                    let note = next.trim();
                    if !note.is_empty() {
                        notes.push(note.to_string());
                    }
                } else {
                    break;
                }
            }
            return DriftState::Drift(notes);
        }
        if let Some(inner) = state
            .strip_prefix("unknown (")
            .and_then(|s| s.strip_suffix(')'))
        {
            return DriftState::Unknown(inner.trim().to_string());
        }
        return DriftState::Unknown(state.to_string());
    }
    DriftState::Unknown("Kein Status in Ausgabe gefunden".to_string())
}

/// Parsed summary of a single `manifest-<component>.json` undo record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestSummary {
    pub file_name: String,
    pub component: String,
    pub change_count: usize,
    pub file_bytes: u64,
    pub path: PathBuf,
}

/// Discovered Reforge executable inside `%LOCALAPPDATA%\Reforge\bin` or sibling folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledBin {
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub from_bin_dir: bool,
}

/// Complete read-only snapshot of the Reforge installation.
#[derive(Clone, Debug, Default)]
pub struct SuiteSnapshot {
    pub root_dir: PathBuf,
    pub bin_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub disabled_path: PathBuf,
    pub kill_switch_active: bool,
    pub manifests: Vec<ManifestSummary>,
    pub installed_bins: Vec<InstalledBin>,
    pub cache_bytes: u64,
    pub cache_files: usize,
    pub launcher_log: Vec<String>,
    pub watcher_log: Vec<String>,
}

impl SuiteSnapshot {
    pub fn active_hook_count(&self) -> usize {
        self.manifests.len()
    }

    pub fn has_manifest(&self, component: &str) -> bool {
        self.manifests
            .iter()
            .any(|m| m.component.eq_ignore_ascii_case(component))
    }

    pub fn find_bin(&self, exe_name: &str) -> Option<&InstalledBin> {
        self.installed_bins
            .iter()
            .find(|b| b.name.eq_ignore_ascii_case(exe_name))
    }

    pub fn has_reforge_cli(&self) -> bool {
        self.find_bin("reforge.exe").is_some()
    }

    pub fn bin_total_bytes(&self) -> u64 {
        self.installed_bins.iter().map(|b| b.size_bytes).sum()
    }
}

/// Read all Reforge status data from `root` strictly read-only.
/// If `extra_bin_dir` is provided (typically the directory of the running `reforge-center.exe`),
/// sibling `reforge-*.exe` binaries are also discovered when not already found in `root/bin`.
pub fn load_snapshot(root: &ReforgeRoot, extra_bin_dir: Option<&Path>) -> SuiteSnapshot {
    let bin_dir = root.bin_dir();
    let cache_dir = root.cache_dir();
    let disabled_path = root.disabled_path();
    let kill_switch_active = disabled_path.exists();
    let manifests = scan_manifests(&root.dir);
    let installed_bins = scan_bins(&bin_dir, extra_bin_dir);
    let (cache_files, cache_bytes) = dir_stats(&cache_dir);
    let launcher_log = read_last_lines(&root.launcher_log_path(), MAX_LOG_LINES);
    let watcher_log = read_last_lines(&root.watcher_log_path(), MAX_LOG_LINES);

    SuiteSnapshot {
        root_dir: root.dir.clone(),
        bin_dir,
        cache_dir,
        disabled_path,
        kill_switch_active,
        manifests,
        installed_bins,
        cache_bytes,
        cache_files,
        launcher_log,
        watcher_log,
    }
}

/// Scan `root_dir` for `manifest-*.json` files and parse each into a [`ManifestSummary`].
pub fn scan_manifests(root_dir: &Path) -> Vec<ManifestSummary> {
    let Ok(entries) = fs::read_dir(root_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("manifest-") || !name.ends_with(".json") {
            continue;
        }
        if let Some(summary) = parse_manifest(&path) {
            out.push(summary);
        }
    }
    out.sort_by(|a, b| {
        a.component
            .cmp(&b.component)
            .then(a.file_name.cmp(&b.file_name))
    });
    out
}

/// Parse a `manifest-*.json` file. Supports Reforge CLI's `{ "component": "...", "undo": [...] }`
/// schema and falls back gracefully to `changes` or `entries` arrays when present.
pub fn parse_manifest(path: &Path) -> Option<ManifestSummary> {
    let file_name = path.file_name()?.to_string_lossy().into_owned();
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let fallback_comp = file_name
        .strip_prefix("manifest-")
        .and_then(|s| s.strip_suffix(".json"))
        .unwrap_or("unknown")
        .to_string();

    let (component, change_count) = match serde_json::from_slice::<Value>(&bytes) {
        Ok(val) => {
            let comp = val
                .get("component")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or(fallback_comp);
            let count = val
                .get("undo")
                .and_then(Value::as_array)
                .or_else(|| val.get("changes").and_then(Value::as_array))
                .or_else(|| val.get("entries").and_then(Value::as_array))
                .map_or(0, Vec::len);
            (comp, count)
        }
        Err(_) => (fallback_comp, 0),
    };

    Some(ManifestSummary {
        file_name,
        component,
        change_count,
        file_bytes: meta.len(),
        path: path.to_path_buf(),
    })
}

/// Scan `bin_dir` (preferred) and optional `extra_bin_dir` for `reforge*.exe` files.
pub fn scan_bins(bin_dir: &Path, extra_bin_dir: Option<&Path>) -> Vec<InstalledBin> {
    let mut map: BTreeMap<String, InstalledBin> = BTreeMap::new();
    let mut collect = |dir: &Path, from_bin_dir: bool| {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let name = name.to_string();
            let lower = name.to_ascii_lowercase();
            let is_reforge_exe = lower == "reforge.exe"
                || lower == "rf.exe"
                || (lower.starts_with("reforge-") && lower.ends_with(".exe"));
            if !is_reforge_exe {
                continue;
            }
            map.entry(lower).or_insert_with(|| InstalledBin {
                name,
                path,
                size_bytes: meta.len(),
                from_bin_dir,
            });
        }
    };
    collect(bin_dir, true);
    if let Some(extra) = extra_bin_dir
        && extra != bin_dir
    {
        collect(extra, false);
    }
    map.into_values().collect()
}

/// Read-only recursive walk computing `(file_count, total_bytes)` under `dir`.
pub fn dir_stats(dir: &Path) -> (usize, u64) {
    if !dir.is_dir() {
        return (0, 0);
    }
    let mut files = 0usize;
    let mut bytes = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file()
                && let Ok(meta) = entry.metadata()
            {
                files += 1;
                bytes = bytes.saturating_add(meta.len());
            }
        }
    }
    (files, bytes)
}

/// Read the last `max_lines` lines of a text log file without loading huge logs entirely.
pub fn read_last_lines(path: &Path, max_lines: usize) -> Vec<String> {
    if max_lines == 0 {
        return Vec::new();
    }
    let Ok(mut file) = File::open(path) else {
        return Vec::new();
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return Vec::new();
    };
    const TAIL_WINDOW: u64 = 128 * 1024;
    let start = len.saturating_sub(TAIL_WINDOW);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.lines().collect();
    if start > 0 && !lines.is_empty() {
        // Drop the potentially partial first line when seeking into the middle of a file.
        lines.remove(0);
    }
    let skip = lines.len().saturating_sub(max_lines);
    lines
        .into_iter()
        .skip(skip)
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect()
}

/// Enable or disable the Reforge kill-switch (`<root>/disabled`).
pub fn set_kill_switch(root: &ReforgeRoot, active: bool) -> io::Result<()> {
    let path = root.disabled_path();
    if active {
        fs::create_dir_all(&root.dir)?;
        File::create(&path)?;
    } else if path.exists() {
        fs::remove_file(&path)?;
    }
    Ok(())
}

/// Safely delete cached files strictly inside `<root>/cache/`, leaving `<root>/cache/` intact.
/// Returns `(removed_files, removed_bytes)`.
pub fn clear_cache(root: &ReforgeRoot) -> io::Result<(usize, u64)> {
    let cache = root.cache_dir();
    if !cache.exists() {
        return Ok((0, 0));
    }
    let canon_root = fs::canonicalize(&root.dir)?;
    let canon_cache = fs::canonicalize(&cache)?;
    if !canon_cache.starts_with(&canon_root) || canon_cache == canon_root {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "cache path is not strictly inside Reforge root",
        ));
    }
    remove_cache_contents(&canon_cache, &canon_cache)
}

fn remove_cache_contents(base: &Path, dir: &Path) -> io::Result<(usize, u64)> {
    let mut removed_files = 0usize;
    let mut removed_bytes = 0u64;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.starts_with(base) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "refusing to delete path outside cache directory",
            ));
        }
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            let (f, b) = remove_cache_contents(base, &path)?;
            removed_files += f;
            removed_bytes = removed_bytes.saturating_add(b);
            let _ = fs::remove_dir(&path);
        } else if ft.is_file() {
            let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
            fs::remove_file(&path)?;
            removed_files += 1;
            removed_bytes = removed_bytes.saturating_add(len);
        }
    }
    Ok((removed_files, removed_bytes))
}

/// Format a leading 10-digit Unix epoch timestamp (e.g. `1798046008 replaced ...`) into local
/// `DD.MM.YYYY HH:MM:SS`, preserving non-timestamp lines verbatim.
pub fn format_log_line(line: &str) -> String {
    let bytes = line.as_bytes();
    if bytes.len() < 10 {
        return line.to_string();
    }
    if bytes[0] == b'0' || !bytes[..10].iter().all(u8::is_ascii_digit) {
        return line.to_string();
    }
    if bytes.len() > 10 && bytes[10] != b' ' && bytes[10] != b'\t' {
        return line.to_string();
    }
    let Ok(secs) = line[..10].parse::<i64>() else {
        return line.to_string();
    };
    let ts = format_unix_local(secs);
    let mut out = String::with_capacity(ts.len() + line.len() - 10);
    out.push_str(&ts);
    out.push_str(&line[10..]);
    out
}

/// Convert a Unix timestamp (seconds) into `DD.MM.YYYY HH:MM:SS` in local time.
/// Falls back to UTC if the OS timezone lookup fails.
pub fn format_unix_local(secs: i64) -> String {
    if let Some((y, m, d, hh, mm, ss)) = unix_to_local_parts(secs) {
        return format!("{d:02}.{m:02}.{y:04} {hh:02}:{mm:02}:{ss:02}");
    }
    format_unix_with_offset(secs, 0)
}

/// Convert a Unix timestamp (seconds) into `DD.MM.YYYY HH:MM:SS` with a fixed UTC offset.
pub fn format_unix_with_offset(secs: i64, offset_secs: i64) -> String {
    let shifted = secs.saturating_add(offset_secs);
    let days = shifted.div_euclid(86_400);
    let sod = shifted.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let hh = sod / 3_600;
    let mm = (sod % 3_600) / 60;
    let ss = sod % 60;
    format!("{d:02}.{m:02}.{y:04} {hh:02}:{mm:02}:{ss:02}")
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01 -> `(year, month, day)`).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as i64, d as i64)
}

#[cfg(unix)]
fn unix_to_local_parts(secs: i64) -> Option<(i32, u32, u32, u32, u32, u32)> {
    #[repr(C)]
    struct Tm {
        tm_sec: i32,
        tm_min: i32,
        tm_hour: i32,
        tm_mday: i32,
        tm_mon: i32,
        tm_year: i32,
        tm_wday: i32,
        tm_yday: i32,
        tm_isdst: i32,
        tm_gmtoff: isize,
        tm_zone: *const u8,
    }
    unsafe extern "C" {
        fn localtime_r(timep: *const i64, result: *mut Tm) -> *mut Tm;
    }
    let mut tm = Tm {
        tm_sec: 0,
        tm_min: 0,
        tm_hour: 0,
        tm_mday: 0,
        tm_mon: 0,
        tm_year: 0,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: 0,
        tm_gmtoff: 0,
        tm_zone: std::ptr::null(),
    };
    // SAFETY: `secs` and `tm` are valid local stack values matching POSIX `localtime_r`.
    let res = unsafe { localtime_r(&secs, &mut tm) };
    if res.is_null() {
        return None;
    }
    Some((
        tm.tm_year + 1900,
        (tm.tm_mon + 1) as u32,
        tm.tm_mday as u32,
        tm.tm_hour as u32,
        tm.tm_min as u32,
        tm.tm_sec as u32,
    ))
}

#[cfg(windows)]
fn unix_to_local_parts(secs: i64) -> Option<(i32, u32, u32, u32, u32, u32)> {
    #[repr(C)]
    struct Tm {
        tm_sec: i32,
        tm_min: i32,
        tm_hour: i32,
        tm_mday: i32,
        tm_mon: i32,
        tm_year: i32,
        tm_wday: i32,
        tm_yday: i32,
        tm_isdst: i32,
    }
    unsafe extern "C" {
        fn _localtime64_s(tm: *mut Tm, time: *const i64) -> i32;
    }
    let mut tm = Tm {
        tm_sec: 0,
        tm_min: 0,
        tm_hour: 0,
        tm_mday: 0,
        tm_mon: 0,
        tm_year: 0,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: 0,
    };
    // SAFETY: `tm` and `secs` are valid local stack values matching UCRT `_localtime64_s`.
    let err = unsafe { _localtime64_s(&mut tm, &secs) };
    if err != 0 {
        return None;
    }
    Some((
        tm.tm_year + 1900,
        (tm.tm_mon + 1) as u32,
        tm.tm_mday as u32,
        tm.tm_hour as u32,
        tm.tm_min as u32,
        tm.tm_sec as u32,
    ))
}

#[cfg(not(any(unix, windows)))]
fn unix_to_local_parts(_secs: i64) -> Option<(i32, u32, u32, u32, u32, u32)> {
    None
}

/// Format byte sizes in German decimal style (`0 B`, `420 B`, `12,4 KB`, `3,8 MB`, `1,25 GB`).
pub fn format_bytes_de(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MB {
        format_de_decimal(b / KB, 1, "KB")
    } else if b < GB {
        format_de_decimal(b / MB, 1, "MB")
    } else {
        format_de_decimal(b / GB, 2, "GB")
    }
}

fn format_de_decimal(value: f64, decimals: usize, unit: &str) -> String {
    let formatted = format!("{value:.decimals$}").replace('.', ",");
    format!("{formatted} {unit}")
}

/// Run `reforge.exe` from `bin_dir` with explicit arguments (without flashing a console window).
pub fn invoke_reforge_cli(bin_dir: &Path, args: &[&str]) -> io::Result<std::process::Output> {
    invoke_reforge_cli_path(&bin_dir.join("reforge.exe"), args)
}

/// Run an explicit `reforge.exe` path with arguments (without flashing a console window).
pub fn invoke_reforge_cli_path(cli_path: &Path, args: &[&str]) -> io::Result<std::process::Output> {
    let mut cmd = Command::new(cli_path);
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.output()
}

/// Run strictly read-only `reforge.exe status <component>` and parse live HKCU drift state.
pub fn check_hook_drift(cli_path: &Path, component: &str) -> DriftState {
    match invoke_reforge_cli_path(cli_path, &["status", component]) {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            parse_reforge_status_output(&stdout)
        }
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let msg = stderr.trim();
            DriftState::Unknown(if msg.is_empty() {
                format!("Status-Exit: {}", out.status)
            } else {
                msg.to_string()
            })
        }
        Err(e) => DriftState::Unknown(format!("reforge.exe nicht ausführbar: {e}")),
    }
}

/// Spawn a Reforge application executable with optional CLI arguments (only on explicit click).
pub fn launch_app_args(exe_path: &Path, args: &[String]) -> io::Result<()> {
    let mut cmd = Command::new(exe_path);
    cmd.args(args);
    if let Some(parent) = exe_path.parent() {
        cmd.current_dir(parent);
    }
    let _ = cmd.spawn()?;
    Ok(())
}

/// Open a folder in Windows Explorer (only called on explicit user click).
pub fn open_folder(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        let _ = Command::new("explorer.exe").arg(path).spawn()?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "open_folder is only supported on Windows",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch(name: &str) -> ReforgeRoot {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "reforge-center-data-{name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        ReforgeRoot::from_dir(dir)
    }

    #[test]
    fn format_bytes_german_units() {
        assert_eq!(format_bytes_de(0), "0 B");
        assert_eq!(format_bytes_de(512), "512 B");
        assert_eq!(format_bytes_de(1024), "1,0 KB");
        assert_eq!(format_bytes_de(1536), "1,5 KB");
        assert_eq!(format_bytes_de(5 * 1024 * 1024 + 204_800), "5,2 MB");
        assert_eq!(format_bytes_de(2 * 1024 * 1024 * 1024), "2,00 GB");
    }

    #[test]
    fn kill_switch_creates_and_removes_marker() {
        let root = scratch("killswitch");
        assert!(!root.disabled_path().exists());
        set_kill_switch(&root, true).unwrap();
        assert!(root.disabled_path().exists());
        set_kill_switch(&root, false).unwrap();
        assert!(!root.disabled_path().exists());
        // Removing when already absent is a clean no-op.
        set_kill_switch(&root, false).unwrap();
        fs::remove_dir_all(&root.dir).unwrap();
    }

    #[test]
    fn cache_stats_and_clear_empties_strictly_inside_root() {
        let root = scratch("cache");
        let sub = root.cache_dir().join("thumbs");
        fs::create_dir_all(&sub).unwrap();
        fs::write(root.cache_dir().join("a.bin"), vec![1u8; 120]).unwrap();
        fs::write(sub.join("b.bin"), vec![2u8; 380]).unwrap();
        let sentinel = root.dir.join("keep.txt");
        fs::write(&sentinel, b"stay").unwrap();

        let (count, bytes) = dir_stats(&root.cache_dir());
        assert_eq!((count, bytes), (2, 500));

        let (rem_f, rem_b) = clear_cache(&root).unwrap();
        assert_eq!((rem_f, rem_b), (2, 500));
        assert_eq!(dir_stats(&root.cache_dir()), (0, 0));
        assert!(root.cache_dir().exists());
        assert!(sentinel.exists());
        fs::remove_dir_all(&root.dir).unwrap();
    }

    #[test]
    fn manifest_parser_handles_real_and_fallback_schemas() {
        let root = scratch("manifests");
        let real_manifest = root.dir.join("manifest-explorer.json");
        fs::write(
            &real_manifest,
            r#"{"component":"explorer","undo":[{"key":"HKCU\\Software\\a","name":"","previous":null,"created_keys":[]},{"key":"HKCU\\Software\\b","name":"DelegateExecute","previous":null,"created_keys":[]}]}"#,
        )
        .unwrap();
        let alt_manifest = root.dir.join("manifest-taskmgr.json");
        fs::write(
            &alt_manifest,
            r#"{"component":"taskmgr","changes":[1,2,3]}"#,
        )
        .unwrap();

        let list = scan_manifests(&root.dir);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].component, "explorer");
        assert_eq!(list[0].change_count, 2);
        assert_eq!(list[1].component, "taskmgr");
        assert_eq!(list[1].change_count, 3);
        fs::remove_dir_all(&root.dir).unwrap();
    }

    #[test]
    fn bin_scanner_prefers_bin_dir_and_reads_last_log_lines() {
        let root = scratch("bins");
        let bin = root.bin_dir();
        let extra = root.dir.join("sibling");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&extra).unwrap();
        fs::write(bin.join("reforge-explorer.exe"), vec![0u8; 200]).unwrap();
        fs::write(extra.join("reforge-explorer.exe"), vec![0u8; 50]).unwrap();
        fs::write(extra.join("reforge-photos.exe"), vec![0u8; 100]).unwrap();
        fs::write(extra.join("unrelated.exe"), vec![0u8; 10]).unwrap();

        let found = scan_bins(&bin, Some(&extra));
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, "reforge-explorer.exe");
        assert_eq!(found[0].size_bytes, 200);
        assert!(found[0].from_bin_dir);
        assert_eq!(found[1].name, "reforge-photos.exe");
        assert!(!found[1].from_bin_dir);

        let log_path = root.launcher_log_path();
        let content: String = (1..=150).map(|i| format!("line {i}\r\n")).collect();
        fs::write(&log_path, content).unwrap();
        let tail = read_last_lines(&log_path, 5);
        assert_eq!(
            tail,
            vec!["line 146", "line 147", "line 148", "line 149", "line 150"]
        );
        fs::remove_dir_all(&root.dir).unwrap();
    }

    #[test]
    fn settings_path_respects_env_override() {
        let root = Path::new("C:\\Data\\Reforge");
        assert_eq!(resolve_settings_path(root, None), root.join("center.json"));
        assert_eq!(
            resolve_settings_path(root, Some(OsStr::new(""))),
            root.join("center.json")
        );
        assert_eq!(
            resolve_settings_path(root, Some(OsStr::new("C:\\Temp\\custom.json"))),
            PathBuf::from("C:\\Temp\\custom.json")
        );
    }

    #[test]
    fn status_parser_classifies_active_inactive_drift_and_unknown() {
        let active = "explorer: ready\n  current state: INSTALLED\n";
        assert_eq!(parse_reforge_status_output(active), DriftState::Active);

        let inactive = "photos: ready\n  current state: not installed\n";
        assert_eq!(parse_reforge_status_output(inactive), DriftState::Inactive);

        let drift = "explorer: ready\n  current state: PARTIAL or changed by something else\n    HKCU\\Software\\a differs\n    HKCU\\Software\\b missing\n";
        assert_eq!(
            parse_reforge_status_output(drift),
            DriftState::Drift(vec![
                "HKCU\\Software\\a differs".to_string(),
                "HKCU\\Software\\b missing".to_string(),
            ])
        );

        let unknown = "player: ready\n  current state: unknown (access denied)\n";
        assert_eq!(
            parse_reforge_status_output(unknown),
            DriftState::Unknown("access denied".to_string())
        );
    }

    #[test]
    fn bin_scanner_includes_rf_exe() {
        let root = scratch("rfbin");
        let bin = root.bin_dir();
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("rf.exe"), vec![0u8; 321]).unwrap();
        fs::write(bin.join("reforge-explorer.exe"), vec![0u8; 200]).unwrap();
        fs::write(bin.join("other.exe"), vec![0u8; 10]).unwrap();
        let found = scan_bins(&bin, None);
        assert_eq!(found.len(), 2);
        assert!(
            found
                .iter()
                .any(|b| b.name == "rf.exe" && b.size_bytes == 321)
        );
        fs::remove_dir_all(&root.dir).unwrap();
    }

    #[test]
    fn corrupt_manifest_and_missing_dirs_handle_gracefully() {
        let root = scratch("corrupt");
        fs::write(root.dir.join("manifest-bad.json"), "{not json").unwrap();
        let snap = load_snapshot(&root, None);
        assert!(snap.installed_bins.is_empty());
        assert!(snap.launcher_log.is_empty());
        assert!(snap.watcher_log.is_empty());
        assert_eq!(snap.manifests.len(), 1);
        assert_eq!(snap.manifests[0].component, "bad");
        assert_eq!(snap.manifests[0].change_count, 0);
        fs::remove_dir_all(&root.dir).unwrap();
    }

    #[test]
    fn read_last_lines_preserves_long_line_over_2000_chars() {
        let root = scratch("longline");
        let log_path = root.launcher_log_path();
        let line = format!("START_{}_END", "a".repeat(2500));
        fs::write(&log_path, format!("first\r\n{line}\r\n")).unwrap();
        let got = read_last_lines(&log_path, 5);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], "first");
        assert_eq!(got[1], line);
        assert!(got[1].len() > 2500);
        fs::remove_dir_all(&root.dir).unwrap();
    }

    #[test]
    fn format_unix_and_log_line_handles_epoch_and_fallbacks() {
        // 1798046008 == 2026-12-23 17:13:28 UTC == 2026-12-23 18:13:28 CET (+01:00).
        assert_eq!(
            format_unix_with_offset(1_798_046_008, 0),
            "23.12.2026 17:13:28"
        );
        assert_eq!(
            format_unix_with_offset(1_798_046_008, 3_600),
            "23.12.2026 18:13:28"
        );
        // Leap day sanity check: 2024-02-29 00:00:00 UTC.
        assert_eq!(
            format_unix_with_offset(1_709_164_800, 0),
            "29.02.2024 00:00:00"
        );

        let expected = format!(
            "{} replaced X:\\.Development",
            format_unix_local(1_798_046_008)
        );
        assert_eq!(
            format_log_line("1798046008 replaced X:\\.Development"),
            expected
        );
        assert_eq!(
            format_log_line("1798046008\tstarted"),
            format!("{}\tstarted", format_unix_local(1_798_046_008))
        );
        assert_eq!(
            format_log_line("1798046008"),
            format_unix_local(1_798_046_008)
        );

        // Non-timestamp lines stay untouched.
        assert_eq!(
            format_log_line("2026-12-22 10:00:01 Primary: ok"),
            "2026-12-22 10:00:01 Primary: ok"
        );
        assert_eq!(
            format_log_line("0123456789 not-epoch"),
            "0123456789 not-epoch"
        );
        assert_eq!(format_log_line("1798046008123 ms"), "1798046008123 ms");
        assert_eq!(format_log_line("1798046008abc"), "1798046008abc");
        assert_eq!(format_log_line("plain text"), "plain text");
        assert_eq!(format_log_line(""), "");
    }

    #[test]
    fn no_em_dash_in_data_source() {
        assert!(!include_str!("data.rs").contains('\u{2014}'));
    }
}
