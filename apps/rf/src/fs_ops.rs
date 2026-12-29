//! Fast filesystem operations: `ls`, `cat`, `which`, `find`, `grep`, `du`.
//!
//! Uses `FindFirstFileExW` with `FindExInfoBasic` and `FIND_FIRST_EX_LARGE_FETCH` on Windows
//! to skip 8.3 short-name generation and fetch directory entries in larger batches.
//! Recursive operations fan out across subdirectories with `std::thread::scope`.

use std::cmp::Ordering;
use std::collections::VecDeque;
use std::ffi::OsStr;
#[cfg(any(not(windows), test))]
use std::fs;
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::AtomicBool, atomic::AtomicUsize, atomic::Ordering as AtomOrd};
#[cfg(any(not(windows), test))]
use std::time::{SystemTime, UNIX_EPOCH};

use crate::args::LsSort;

const IO_BUF_SIZE: usize = 256 * 1024;
const BINARY_PROBE_BYTES: usize = 4 * 1024;
const NOISY_DIRS: &[&str] = &[".git", "node_modules", "target"];

/// Single directory entry captured during listing or traversal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntryInfo {
    pub name: String,
    pub is_dir: bool,
    pub is_hidden: bool,
    pub is_reparse: bool,
    pub size: u64,
    pub mtime_unix_secs: i64,
}

/// Format a byte count into a compact human-readable string (`B`, `KB`, `MB`, `GB`, `TB`).
pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;

    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else if b < TB {
        format!("{:.2} GB", b / GB)
    } else {
        format!("{:.2} TB", b / TB)
    }
}

/// Convert a Unix timestamp in seconds to a compact UTC `YYYY-MM-DD HH:MM` string.
/// Uses Howard Hinnant's civil-from-days algorithm (zero external dependencies).
pub fn format_unix_time(unix_secs: i64) -> String {
    if unix_secs <= 0 {
        return "---- -- -- --:--".to_string();
    }
    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);

    format!("{year:04}-{m:02}-{d:02} {hour:02}:{minute:02}")
}

fn is_noisy_dir(name: &str) -> bool {
    NOISY_DIRS.iter().any(|d| name.eq_ignore_ascii_case(d))
}

#[cfg(windows)]
fn read_dir_fast(dir: &Path) -> io::Result<Vec<DirEntryInfo>> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT,
        FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic, FindExSearchNameMatch,
        FindFirstFileExW, FindNextFileW, WIN32_FIND_DATAW,
    };
    use windows::core::PCWSTR;

    struct FindHandle(HANDLE);
    impl Drop for FindHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: `self.0` was returned by a successful `FindFirstFileExW` call.
                let _ = unsafe { FindClose(self.0) };
            }
        }
    }

    let mut pattern: Vec<u16> = dir.as_os_str().encode_wide().collect();
    if let Some(&last) = pattern.last() {
        if last != b'\\' as u16 && last != b'/' as u16 {
            pattern.push(b'\\' as u16);
        }
    } else {
        pattern.push(b'.' as u16);
        pattern.push(b'\\' as u16);
    }
    pattern.push(b'*' as u16);
    pattern.push(0);

    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: `pattern` is a NUL-terminated UTF-16 glob and `data` is a writable stack struct.
    let handle = unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            (&mut data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    }
    .map_err(|e| io::Error::other(e.to_string()))?;
    let guard = FindHandle(handle);

    let mut entries = Vec::with_capacity(64);
    loop {
        let len = data
            .cFileName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(data.cFileName.len());
        let name_slice = &data.cFileName[..len];
        let is_dot = name_slice == [b'.' as u16] || name_slice == [b'.' as u16, b'.' as u16];
        if !is_dot {
            let name = String::from_utf16_lossy(name_slice);
            let attrs = data.dwFileAttributes;
            let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0;
            let is_hidden = (attrs & FILE_ATTRIBUTE_HIDDEN.0) != 0;
            let is_reparse = (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0;
            let size = ((data.nFileSizeHigh as u64) << 32) | (data.nFileSizeLow as u64);
            let ft = ((data.ftLastWriteTime.dwHighDateTime as u64) << 32)
                | (data.ftLastWriteTime.dwLowDateTime as u64);
            // Convert Windows FILETIME (100 ns since 1601-01-01) to Unix epoch seconds.
            const FILETIME_UNIX_EPOCH: i64 = 11_644_473_600;
            let mtime_unix_secs = (ft / 10_000_000) as i64 - FILETIME_UNIX_EPOCH;
            entries.push(DirEntryInfo {
                name,
                is_dir,
                is_hidden,
                is_reparse,
                size,
                mtime_unix_secs,
            });
        }

        // SAFETY: `guard.0` is a valid search handle and `data` is writable.
        if unsafe { FindNextFileW(guard.0, &mut data) }.is_err() {
            break;
        }
    }
    Ok(entries)
}

#[cfg(not(windows))]
fn read_dir_fast(dir: &Path) -> io::Result<Vec<DirEntryInfo>> {
    let mut entries = Vec::new();
    for item in fs::read_dir(dir)? {
        let Ok(entry) = item else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let is_reparse = ft.is_symlink();
        let is_dir = ft.is_dir();
        let is_hidden = name.starts_with('.');
        let (size, mtime_unix_secs) = match entry.metadata() {
            Ok(meta) => {
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(system_time_to_unix_secs)
                    .unwrap_or(0);
                (if is_dir { 0 } else { meta.len() }, mtime)
            }
            Err(_) => (0, 0),
        };
        entries.push(DirEntryInfo {
            name,
            is_dir,
            is_hidden,
            is_reparse,
            size,
            mtime_unix_secs,
        });
    }
    Ok(entries)
}

#[cfg(not(windows))]
fn system_time_to_unix_secs(t: SystemTime) -> Option<i64> {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => Some(d.as_secs() as i64),
        Err(e) => Some(-(e.duration().as_secs() as i64)),
    }
}

/// Sort directory entries with directories first, then by `sort`.
pub fn sort_entries(entries: &mut [DirEntryInfo], sort: LsSort) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| match sort {
                LsSort::Name => cmp_ascii_ci(&a.name, &b.name),
                LsSort::Size => b.size.cmp(&a.size),
                LsSort::Time => b.mtime_unix_secs.cmp(&a.mtime_unix_secs),
            })
            .then_with(|| cmp_ascii_ci(&a.name, &b.name))
    });
}

fn cmp_ascii_ci(a: &str, b: &str) -> Ordering {
    let mut ai = a.bytes().map(|c| c.to_ascii_lowercase());
    let mut bi = b.bytes().map(|c| c.to_ascii_lowercase());
    loop {
        match (ai.next(), bi.next()) {
            (Some(x), Some(y)) => match x.cmp(&y) {
                Ordering::Equal => continue,
                ord => return ord,
            },
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return Ordering::Equal,
        }
    }
}

/// Run `rf ls` and write output into `out`.
pub fn cmd_ls(path: &Path, all: bool, sort: LsSort, out: &mut impl Write) -> io::Result<usize> {
    let mut entries = read_dir_fast(path)?;
    if !all {
        entries.retain(|e| !e.is_hidden);
    }
    sort_entries(&mut entries, sort);

    let mut w = BufWriter::with_capacity(IO_BUF_SIZE, out);
    let mut count = 0usize;
    for e in &entries {
        let ts = format_unix_time(e.mtime_unix_secs);
        if e.is_dir {
            writeln!(w, "d {:>10}  {}  {}/", "<DIR>", ts, e.name)?;
        } else {
            writeln!(w, "- {:>10}  {}  {}", format_size(e.size), ts, e.name)?;
        }
        count += 1;
    }
    w.flush()?;
    Ok(count)
}

/// Stream one or more files directly to `out` in `256 KiB` chunks.
pub fn cmd_cat(files: &[PathBuf], out: &mut impl Write) -> io::Result<u64> {
    let mut buf = vec![0u8; IO_BUF_SIZE];
    let mut w = BufWriter::with_capacity(IO_BUF_SIZE, out);
    let mut total = 0u64;
    for path in files {
        let mut f = File::open(path)?;
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            w.write_all(&buf[..n])?;
            total += n as u64;
        }
    }
    w.flush()?;
    Ok(total)
}

/// Resolve an executable name against explicit `path_var` and `pathext_var` lists.
pub fn resolve_which(name: &str, path_var: &OsStr, pathext_var: Option<&OsStr>) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return found;
    }

    let has_ext = Path::new(trimmed).extension().is_some();
    let exts: Vec<String> = if cfg!(windows) {
        let raw = pathext_var
            .and_then(|s| s.to_str())
            .unwrap_or(".COM;.EXE;.BAT;.CMD");
        let mut list: Vec<String> = raw
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        if list.is_empty() {
            list = vec![".EXE".into(), ".CMD".into(), ".BAT".into(), ".COM".into()];
        }
        list
    } else {
        Vec::new()
    };

    for dir in std::env::split_paths(path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let direct = dir.join(trimmed);
        if is_runnable_file(&direct) && !found.contains(&direct) {
            found.push(direct);
        }
        if cfg!(windows) && !has_ext {
            for ext in &exts {
                let candidate = dir.join(format!("{trimmed}{ext}"));
                if candidate.is_file() && !found.contains(&candidate) {
                    found.push(candidate);
                }
            }
        }
    }
    found
}

#[cfg(unix)]
fn is_runnable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
}

#[cfg(not(unix))]
fn is_runnable_file(path: &Path) -> bool {
    path.is_file()
}

/// Run `rf which` using the process `PATH` and `PATHEXT` environment variables.
pub fn cmd_which(name: &str, out: &mut impl Write) -> io::Result<bool> {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let pathext_var = std::env::var_os("PATHEXT");
    let matches = resolve_which(name, &path_var, pathext_var.as_deref());
    let mut w = BufWriter::new(out);
    for m in &matches {
        writeln!(w, "{}", m.display())?;
    }
    w.flush()?;
    Ok(!matches.is_empty())
}

fn worker_count() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 8))
        .unwrap_or(4)
}

fn contains_bytes_ci(haystack: &[u8], needle_lower: &[u8]) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.len() < needle_lower.len() {
        return false;
    }
    haystack
        .windows(needle_lower.len())
        .any(|w| w.eq_ignore_ascii_case(needle_lower))
}

/// Parallel recursive filename search using `std::thread::scope`.
pub fn cmd_find(
    pattern: &str,
    root: &Path,
    all: bool,
    limit: usize,
    out: &mut impl Write,
) -> io::Result<usize> {
    // Fail cleanly with OS error when root path does not exist or is not readable.
    let _ = read_dir_fast(root)?;
    let needle_lower = if pattern.is_ascii() {
        pattern.to_ascii_lowercase()
    } else {
        pattern.to_lowercase()
    };
    let results = find_paths(root, &needle_lower, all, limit);
    let mut w = BufWriter::with_capacity(IO_BUF_SIZE, out);
    for p in &results {
        writeln!(w, "{}", p.display())?;
    }
    w.flush()?;
    Ok(results.len())
}

pub fn find_paths(root: &Path, needle_lower: &str, all: bool, limit: usize) -> Vec<PathBuf> {
    let needle_is_ascii = needle_lower.is_ascii();
    let needle_norm = if needle_is_ascii {
        needle_lower.to_ascii_lowercase()
    } else {
        needle_lower.to_lowercase()
    };
    let queue = Arc::new(Mutex::new(VecDeque::from([root.to_path_buf()])));
    let found = Arc::new(Mutex::new(Vec::new()));
    let active = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicBool::new(false));
    let threads = worker_count();
    let max_items = if limit == 0 { usize::MAX } else { limit };

    std::thread::scope(|s| {
        for _ in 0..threads {
            let queue = Arc::clone(&queue);
            let found = Arc::clone(&found);
            let active = Arc::clone(&active);
            let done = Arc::clone(&done);
            let needle_norm = &needle_norm;
            s.spawn(move || {
                loop {
                    if done.load(AtomOrd::Relaxed) {
                        return;
                    }
                    let next_dir = {
                        let mut q = queue.lock().unwrap();
                        if let Some(d) = q.pop_front() {
                            active.fetch_add(1, AtomOrd::SeqCst);
                            Some(d)
                        } else if active.load(AtomOrd::SeqCst) == 0 {
                            done.store(true, AtomOrd::Relaxed);
                            return;
                        } else {
                            None
                        }
                    };
                    let Some(dir) = next_dir else {
                        std::thread::yield_now();
                        continue;
                    };

                    if let Ok(entries) = read_dir_fast(&dir) {
                        let mut subdirs = Vec::new();
                        let mut local_hits = Vec::new();
                        for e in entries {
                            if !all && e.is_dir && is_noisy_dir(&e.name) {
                                continue;
                            }
                            let full = dir.join(&e.name);
                            let name_matches = if needle_is_ascii {
                                e.name.to_ascii_lowercase().contains(needle_norm.as_str())
                            } else {
                                e.name.to_lowercase().contains(needle_norm.as_str())
                            };
                            if name_matches {
                                local_hits.push(full.clone());
                            }
                            if e.is_dir && !e.is_reparse {
                                subdirs.push(full);
                            }
                        }
                        if !local_hits.is_empty() {
                            let mut f = found.lock().unwrap();
                            for hit in local_hits {
                                if f.len() >= max_items {
                                    done.store(true, AtomOrd::Relaxed);
                                    break;
                                }
                                f.push(hit);
                            }
                        }
                        if !subdirs.is_empty() && !done.load(AtomOrd::Relaxed) {
                            let mut q = queue.lock().unwrap();
                            q.extend(subdirs);
                        }
                    }

                    active.fetch_sub(1, AtomOrd::SeqCst);
                }
            });
        }
    });

    let mut out = Arc::try_unwrap(found).unwrap().into_inner().unwrap();
    out.sort();
    out
}

/// Returns `true` if `data` appears to be binary (contains a NUL byte in the first 4 KB).
pub fn is_probably_binary(data: &[u8]) -> bool {
    let probe_len = data.len().min(BINARY_PROBE_BYTES);
    data[..probe_len].contains(&0)
}

/// Parallel recursive text search (`file:line:text`), skipping binary files.
pub fn cmd_grep(
    pattern: &str,
    root: &Path,
    case_insensitive: bool,
    all: bool,
    limit: usize,
    out: &mut impl Write,
) -> io::Result<usize> {
    // Fail cleanly with OS error when root path does not exist.
    let _ = std::fs::metadata(root)?;
    let hits = grep_tree(root, pattern, case_insensitive, all, limit);
    let mut w = BufWriter::with_capacity(IO_BUF_SIZE, out);
    for (path, line_no, text) in &hits {
        writeln!(w, "{}:{}:{}", path.display(), line_no, text)?;
    }
    w.flush()?;
    Ok(hits.len())
}

pub fn grep_tree(
    root: &Path,
    pattern: &str,
    case_insensitive: bool,
    all: bool,
    limit: usize,
) -> Vec<(PathBuf, usize, String)> {
    if pattern.is_empty() {
        return Vec::new();
    }
    let ci_unicode = case_insensitive && !pattern.is_ascii();
    let needle_unicode = if ci_unicode {
        Some(pattern.to_lowercase())
    } else {
        None
    };
    let needle = if case_insensitive && !ci_unicode {
        pattern.to_ascii_lowercase().into_bytes()
    } else {
        pattern.as_bytes().to_vec()
    };

    let files = collect_files(root, all);
    let results = Arc::new(Mutex::new(Vec::new()));
    let next_idx = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicBool::new(false));
    let max_hits = if limit == 0 { usize::MAX } else { limit };
    let threads = worker_count().min(files.len().max(1));

    std::thread::scope(|s| {
        for _ in 0..threads {
            let files = &files;
            let needle = &needle;
            let needle_unicode = needle_unicode.as_deref();
            let results = Arc::clone(&results);
            let next_idx = Arc::clone(&next_idx);
            let done = Arc::clone(&done);
            s.spawn(move || {
                let mut probe = [0u8; BINARY_PROBE_BYTES];
                loop {
                    if done.load(AtomOrd::Relaxed) {
                        return;
                    }
                    let idx = next_idx.fetch_add(1, AtomOrd::Relaxed);
                    let Some(path) = files.get(idx) else {
                        return;
                    };
                    let Ok(mut f) = File::open(path) else {
                        continue;
                    };
                    let Ok(n) = f.read(&mut probe) else {
                        continue;
                    };
                    if is_probably_binary(&probe[..n]) {
                        continue;
                    }
                    let mut buf = Vec::with_capacity(n + 4096);
                    buf.extend_from_slice(&probe[..n]);
                    if f.read_to_end(&mut buf).is_err() {
                        continue;
                    }
                    let mut local = Vec::new();
                    for (line_idx, line) in buf.split(|&b| b == b'\n').enumerate() {
                        let line = line.strip_suffix(b"\r").unwrap_or(line);
                        let matched = if let Some(u) = needle_unicode {
                            String::from_utf8_lossy(line).to_lowercase().contains(u)
                        } else if case_insensitive {
                            contains_bytes_ci(line, needle)
                        } else {
                            line.windows(needle.len()).any(|w| w == needle.as_slice())
                        };
                        if matched {
                            let text = String::from_utf8_lossy(line).into_owned();
                            local.push((path.clone(), line_idx + 1, text));
                            if local.len() >= max_hits {
                                break;
                            }
                        }
                    }
                    if !local.is_empty() {
                        let mut r = results.lock().unwrap();
                        for hit in local {
                            if r.len() >= max_hits {
                                done.store(true, AtomOrd::Relaxed);
                                break;
                            }
                            r.push(hit);
                        }
                    }
                }
            });
        }
    });

    let mut out = Arc::try_unwrap(results).unwrap().into_inner().unwrap();
    out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    out
}

fn collect_files(root: &Path, all: bool) -> Vec<PathBuf> {
    if root.is_file() {
        return vec![root.to_path_buf()];
    }
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = read_dir_fast(&dir) else {
            continue;
        };
        for e in entries {
            if e.is_dir {
                if !e.is_reparse && (all || !is_noisy_dir(&e.name)) {
                    stack.push(dir.join(&e.name));
                }
            } else {
                files.push(dir.join(&e.name));
            }
        }
    }
    files
}

fn dir_size_recursive(root: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = read_dir_fast(&dir) else {
            continue;
        };
        for e in entries {
            if e.is_dir {
                if !e.is_reparse {
                    stack.push(dir.join(&e.name));
                }
            } else {
                total = total.saturating_add(e.size);
            }
        }
    }
    total
}

/// Parallel recursive folder size breakdown (`top` largest subdirectories + total).
pub fn cmd_du(root: &Path, top: usize, out: &mut impl Write) -> io::Result<u64> {
    let entries = read_dir_fast(root)?;
    let mut direct_files = 0u64;
    let mut subdirs = Vec::new();
    for e in entries {
        if e.is_dir {
            if !e.is_reparse {
                subdirs.push((e.name.clone(), root.join(&e.name)));
            }
        } else {
            direct_files = direct_files.saturating_add(e.size);
        }
    }

    let next_idx = Arc::new(AtomicUsize::new(0));
    let sizes = Arc::new(Mutex::new(Vec::with_capacity(subdirs.len())));
    let threads = worker_count().min(subdirs.len().max(1));

    std::thread::scope(|s| {
        for _ in 0..threads {
            let subdirs = &subdirs;
            let next_idx = Arc::clone(&next_idx);
            let sizes = Arc::clone(&sizes);
            s.spawn(move || {
                loop {
                    let idx = next_idx.fetch_add(1, AtomOrd::Relaxed);
                    let Some((name, path)) = subdirs.get(idx) else {
                        return;
                    };
                    let sz = dir_size_recursive(path);
                    sizes.lock().unwrap().push((sz, name.clone()));
                }
            });
        }
    });

    let mut rows = Arc::try_unwrap(sizes).unwrap().into_inner().unwrap();
    let total = direct_files
        + rows
            .iter()
            .fold(0u64, |acc, (sz, _)| acc.saturating_add(*sz));
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    let mut w = BufWriter::new(out);
    let shown = if top == 0 { rows.len() } else { top };
    for (sz, name) in rows.iter().take(shown) {
        writeln!(w, "{:>10}  {}/", format_size(*sz), name)?;
    }
    if direct_files > 0 {
        writeln!(w, "{:>10}  (files)", format_size(direct_files))?;
    }
    writeln!(w, "{:>10}  TOTAL", format_size(total))?;
    w.flush()?;
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "reforge-rf-fs-test-{}-{tag}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn format_size_and_time_outputs() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(999), "999 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_size(2 * 1024 * 1024 * 1024), "2.00 GB");
        assert_eq!(format_unix_time(0), "---- -- -- --:--");
        assert_eq!(format_unix_time(1_700_000_000), "2023-11-14 22:13");
    }

    #[test]
    fn sort_entries_puts_dirs_first() {
        let mut entries = vec![
            DirEntryInfo {
                name: "zeta.txt".into(),
                is_dir: false,
                is_hidden: false,
                is_reparse: false,
                size: 100,
                mtime_unix_secs: 10,
            },
            DirEntryInfo {
                name: "alpha".into(),
                is_dir: true,
                is_hidden: false,
                is_reparse: false,
                size: 0,
                mtime_unix_secs: 5,
            },
            DirEntryInfo {
                name: "big.bin".into(),
                is_dir: false,
                is_hidden: false,
                is_reparse: false,
                size: 500,
                mtime_unix_secs: 20,
            },
        ];
        sort_entries(&mut entries, LsSort::Size);
        assert_eq!(entries[0].name, "alpha");
        assert_eq!(entries[1].name, "big.bin");
        assert_eq!(entries[2].name, "zeta.txt");

        sort_entries(&mut entries, LsSort::Name);
        assert_eq!(entries[0].name, "alpha");
        assert_eq!(entries[1].name, "big.bin");
        assert_eq!(entries[2].name, "zeta.txt");

        sort_entries(&mut entries, LsSort::Time);
        assert_eq!(entries[0].name, "alpha");
        assert_eq!(entries[1].name, "big.bin");
        assert_eq!(entries[2].name, "zeta.txt");
    }

    #[test]
    fn cat_streams_multiple_files() {
        let dir = temp_dir("cat");
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        fs::write(&a, b"hello ").unwrap();
        fs::write(&b, b"world\n").unwrap();

        let mut out = Vec::new();
        let bytes = cmd_cat(&[a, b], &mut out).unwrap();
        assert_eq!(bytes, 12);
        assert_eq!(out, b"hello world\n");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn which_resolves_executable_on_temp_path() {
        let dir = temp_dir("which");
        let exe_name = if cfg!(windows) {
            "mytool.CMD"
        } else {
            "mytool"
        };
        let exe = dir.join(exe_name);
        fs::write(&exe, b"echo ok\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&exe).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&exe, perms).unwrap();
        }

        let hits = resolve_which("mytool", dir.as_os_str(), Some(OsStr::new(".EXE;.CMD")));
        assert_eq!(hits, vec![exe]);
        assert!(resolve_which("missing_tool_xyz", dir.as_os_str(), None).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_skips_noisy_dirs_unless_all() {
        let dir = temp_dir("find");
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::create_dir_all(dir.join("node_modules")).unwrap();
        fs::write(dir.join("src").join("match_one.rs"), b"").unwrap();
        fs::write(dir.join("node_modules").join("match_two.js"), b"").unwrap();

        let filtered = find_paths(&dir, "match_", false, 100);
        assert_eq!(filtered.len(), 1);
        assert!(filtered[0].ends_with("match_one.rs"));

        let all = find_paths(&dir, "match_", true, 100);
        assert_eq!(all.len(), 2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn grep_matches_and_skips_binary_files() {
        let dir = temp_dir("grep");
        fs::write(dir.join("text.txt"), b"first\nHello Needle\nthird\n").unwrap();
        fs::write(dir.join("bin.dat"), b"\x00\x01Needle\x00\x02").unwrap();

        let hits_ci = grep_tree(&dir, "needle", true, false, 100);
        assert_eq!(hits_ci.len(), 1);
        assert_eq!(hits_ci[0].1, 2);
        assert_eq!(hits_ci[0].2, "Hello Needle");

        let hits_cs = grep_tree(&dir, "needle", false, false, 100);
        assert!(hits_cs.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn du_sums_subdirectories_and_direct_files() {
        let dir = temp_dir("du");
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("root.bin"), vec![1u8; 100]).unwrap();
        fs::write(dir.join("sub").join("nested.bin"), vec![2u8; 250]).unwrap();

        let mut out = Vec::new();
        let total = cmd_du(&dir, 5, &mut out).unwrap();
        assert_eq!(total, 350);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("sub/"));
        assert!(text.contains("TOTAL"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_and_grep_error_on_nonexistent_path() {
        let missing = temp_dir("missing").join("does_not_exist_r3");
        let mut out = Vec::new();
        assert!(cmd_find("abc", &missing, false, 10, &mut out).is_err());
        assert!(cmd_grep("abc", &missing, false, false, 10, &mut out).is_err());
        assert!(cmd_du(&missing, 5, &mut out).is_err());
        let _ = fs::remove_dir_all(missing.parent().unwrap());
    }

    #[test]
    fn find_and_grep_unicode_german_case_insensitive() {
        let dir = temp_dir("unicode_ci");
        let file = dir.join("Äpfel_und_Öl.txt");
        fs::write(&file, "Bitte ÖFFNEN Sie die Größe\n").unwrap();

        let fhits = find_paths(&dir, "äpfel", false, 10);
        assert_eq!(fhits.len(), 1);
        assert!(fhits[0].ends_with("Äpfel_und_Öl.txt"));

        let ghits = grep_tree(&dir, "öffnen", true, false, 10);
        assert_eq!(ghits.len(), 1);
        assert!(ghits[0].2.contains("ÖFFNEN"));

        let ghits_cs = grep_tree(&dir, "öffnen", false, false, 10);
        assert!(ghits_cs.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn grep_handles_100kb_line_and_skips_binary() {
        let dir = temp_dir("bigline");
        let big = format!("{}NEEDLE_100K", "a".repeat(102_000));
        fs::write(dir.join("big.txt"), &big).unwrap();
        fs::write(dir.join("bin.dat"), b"\x00NEEDLE_100K\x00").unwrap();
        fs::write(dir.join("empty.txt"), b"").unwrap();

        let hits = grep_tree(&dir, "NEEDLE_100K", false, false, 10);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].0.ends_with("big.txt"));
        assert_eq!(hits[0].1, 1);

        let _ = fs::remove_dir_all(&dir);
    }
}
