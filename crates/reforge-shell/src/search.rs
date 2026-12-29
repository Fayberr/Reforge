//! Fast parallel recursive directory search using bulk `GetFileInformationByHandleEx`,
//! plus a single-threaded `IShellFolder` baseline for measurements.

mod native;
mod snapshot;

use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::Instant,
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND},
        Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FULL_DIR_INFO, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE, FileFullDirectoryInfo, FileFullDirectoryRestartInfo,
            GetFileInformationByHandleEx, OPEN_EXISTING,
        },
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree},
            SystemServices::{SFGAO_FOLDER, SFGAO_HIDDEN, SFGAO_LINK, SFGAO_STREAM},
            Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL},
        },
        UI::Shell::{
            Common::{ITEMIDLIST, STRRET},
            IEnumIDList, IShellFolder, SHCONTF_FOLDERS, SHCONTF_INCLUDEHIDDEN, SHCONTF_NONFOLDERS,
            SHELLFLAGSTATE, SHGDN_INFOLDER, SHGDNF, SHGetDesktopFolder, SHGetSettings,
            SSF_SHOWALLOBJECTS, SSF_SHOWSYSFILES, StrRetToBufW,
        },
    },
    core::PCWSTR,
};

use crate::{
    search_query::{Clock, EntryInfo, SearchQuery},
    zip_list::ZipEntry,
};

/// The current time and the local offset, for the date filters of a query.
pub fn system_clock() -> Clock {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    // A FILETIME counts 100 ns ticks since 1601; Unix time starts 11,644,473,600 s later.
    let since_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let now = (since_unix.as_secs() + 11_644_473_600) * 10_000_000
        + u64::from(since_unix.subsec_nanos() / 100);
    let mut zone = TIME_ZONE_INFORMATION::default();
    // SAFETY: the call only writes to the local passed to it.
    let id = unsafe { GetTimeZoneInformation(&mut zone) };
    // Bias is UTC minus local in minutes; daylight time adds its own bias.
    let extra = if id == 2 {
        zone.DaylightBias
    } else {
        zone.StandardBias
    };
    let bias = i64::from(zone.Bias + extra);
    Clock {
        now,
        utc_offset: -bias * 60 * 10_000_000,
    }
}

pub const DEFAULT_MAX_RESULTS: usize = 100_000;
const WORKER_BUF_BYTES: usize = 128 * 1024;
const BATCH_LIMIT: usize = 64;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Shared folder metadata for matched entries in the same directory.
#[derive(Clone, Debug)]
pub struct SearchDir {
    /// Full folder path with trailing backslash (e.g. `X:\.Development\sub\`).
    pub full_dir: String,
    /// Path relative to the search root (e.g. `""`, `"sub"`, or `"C:\sub"` for This PC).
    pub rel_dir: String,
}

#[derive(Clone, Debug)]
pub struct SearchHit {
    pub name_utf16: Vec<u16>,
    pub dir: Arc<SearchDir>,
    pub attrs: u32,
    pub size: u64,
    pub modified: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SearchStats {
    pub reused: bool,
    pub native_hits: usize,
    pub dirs_visited: usize,
    pub entries_scanned: usize,
    pub matches_found: usize,
    pub threads_used: usize,
    pub truncated: bool,
    pub cancelled: bool,
    pub first_result_ms: Option<f64>,
    pub elapsed_ms: f64,
}

#[derive(Clone, Debug)]
pub enum SearchEvent {
    Batch(Vec<SearchHit>),
    Done(SearchStats),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExplorerVisibility {
    pub show_hidden: bool,
    pub show_super_hidden: bool,
}

/// Read Explorer's current hidden/protected-OS-file visibility via `SHGetSettings`.
pub fn explorer_visibility() -> ExplorerVisibility {
    let mut state = SHELLFLAGSTATE::default();
    // SAFETY: `state` is a valid out struct; `SHGetSettings` reads current user Explorer flags.
    unsafe {
        SHGetSettings(&mut state, (SSF_SHOWALLOBJECTS | SSF_SHOWSYSFILES).0);
    }
    // SHELLFLAGSTATE bit 0 = fShowAllObjects, bit 3 = fShowSysFiles.
    ExplorerVisibility {
        show_hidden: (state._bitfield & 0x1) != 0,
        show_super_hidden: (state._bitfield & 0x8) != 0,
    }
}

struct WorkQueue {
    dirs: VecDeque<(String, String)>,
    active_workers: usize,
}

pub struct SearchHandle {
    cancel: Arc<AtomicBool>,
    queue: Arc<(Mutex<WorkQueue>, Condvar)>,
}

impl SearchHandle {
    pub fn cancel(&self) {
        let (lock, cvar) = &*self.queue;
        let _guard = lock.lock();
        self.cancel.store(true, Ordering::SeqCst);
        cvar.notify_all();
    }
}

/// Force a fresh directory walk on an explicit refresh.
pub fn clear_snapshot() {
    snapshot::clear();
}

/// Start a parallel recursive search across `roots` (each `(full_dir_with_slash, rel_dir)`).
/// Streams `SearchEvent::Batch` and a final `SearchEvent::Done` on `tx`, calling `notify` when
/// new results or completion are posted.
pub fn start_search(
    roots: Vec<(String, String)>,
    query: SearchQuery,
    max_results: usize,
    visibility: ExplorerVisibility,
    tx: mpsc::Sender<SearchEvent>,
    notify: Arc<dyn Fn() + Send + Sync>,
) -> SearchHandle {
    let mut query = query;
    query.set_clock(system_clock());
    let cancel = Arc::new(AtomicBool::new(false));
    let mut initial = VecDeque::new();
    for (mut full, rel) in roots {
        if !full.is_empty() {
            if !full.ends_with('\\') {
                full.push('\\');
            }
            initial.push_back((full, rel));
        }
    }
    let scopes: Vec<_> = initial.iter().cloned().collect();
    let queue = Arc::new((
        Mutex::new(WorkQueue {
            dirs: initial,
            active_workers: 0,
        }),
        Condvar::new(),
    ));
    let handle = SearchHandle {
        cancel: cancel.clone(),
        queue: queue.clone(),
    };

    let worker_count = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 16);

    let _ = std::thread::Builder::new()
        .name("reforge-search-coord".into())
        .spawn(move || {
            let started = Instant::now();
            if query.needs_native_parser() {
                let mut stats = SearchStats {
                    threads_used: 1,
                    ..Default::default()
                };
                let mut batch = Vec::new();
                native::visit(&scopes, &query, visibility, &cancel, |hit| {
                    if stats.matches_found >= max_results {
                        stats.truncated = true;
                        return false;
                    }
                    stats.matches_found += 1;
                    batch.push(hit);
                    if stats.matches_found == 1 || batch.len() == BATCH_LIMIT {
                        stats
                            .first_result_ms
                            .get_or_insert_with(|| started.elapsed().as_secs_f64() * 1000.);
                        let _ = tx.send(SearchEvent::Batch(std::mem::take(&mut batch)));
                        notify();
                    }
                    true
                });
                if !batch.is_empty() {
                    let _ = tx.send(SearchEvent::Batch(batch));
                }
                stats.native_hits = stats.matches_found;
                stats.cancelled = cancel.load(Ordering::Relaxed);
                stats.elapsed_ms = started.elapsed().as_secs_f64() * 1000.;
                let _ = tx.send(SearchEvent::Done(stats));
                notify();
                return;
            }
            let native = native::start(&scopes, &query, visibility, &cancel, max_results);
            let documents = native::Documents::default();
            let finish = |mut stats: SearchStats, documents: native::Documents| {
                let mut extra = native.and_then(|job| job.join().ok()).unwrap_or_default();
                if !cancel.load(Ordering::Relaxed) {
                    extra.extend(documents.finish(
                        &scopes,
                        &query,
                        visibility,
                        &cancel,
                        max_results,
                    ));
                }
                if !cancel.load(Ordering::Relaxed) && !extra.is_empty() {
                    let remaining = max_results.saturating_sub(stats.matches_found);
                    stats.truncated |= extra.len() > remaining;
                    extra.truncate(remaining);
                    stats.native_hits = extra.len();
                    stats.matches_found += extra.len();
                    if !extra.is_empty() {
                        stats
                            .first_result_ms
                            .get_or_insert_with(|| started.elapsed().as_secs_f64() * 1000.);
                        let _ = tx.send(SearchEvent::Batch(extra));
                    }
                }
                stats.cancelled = cancel.load(Ordering::Relaxed) && !stats.truncated;
                stats.elapsed_ms = started.elapsed().as_secs_f64() * 1000.;
                let _ = tx.send(SearchEvent::Done(stats));
                notify();
            };
            let key = snapshot::Key::new(&scopes, &query, visibility);
            if let Some((mut hits, scanned)) = key
                .as_ref()
                .and_then(|k| snapshot::lookup(k, &query, &cancel, max_results))
            {
                let truncated = hits.len() > max_results;
                hits.truncate(max_results);
                let mut stats = SearchStats {
                    reused: true,
                    entries_scanned: scanned,
                    truncated,
                    ..Default::default()
                };
                if !cancel.load(Ordering::Relaxed) && !hits.is_empty() {
                    stats.first_result_ms = Some(started.elapsed().as_secs_f64() * 1000.);
                    stats.matches_found = hits.len();
                    let _ = tx.send(SearchEvent::Batch(hits));
                    notify();
                }
                finish(stats, documents);
                return;
            }
            let builder = key.and_then(snapshot::Builder::start);
            let dirs_visited = AtomicUsize::new(0);
            let entries_scanned = AtomicUsize::new(0);
            let matches_found = AtomicUsize::new(0);
            let threads_used = AtomicUsize::new(0);
            let truncated = AtomicBool::new(false);
            let first_ms_bits = std::sync::atomic::AtomicU64::new(u64::MAX);
            let queue_len = AtomicUsize::new(1);

            std::thread::scope(|scope| {
                for worker_id in 0..worker_count {
                    let cancel = &cancel;
                    let queue = &queue;
                    let query = &query;
                    let tx = &tx;
                    let notify = &notify;
                    let dirs_visited = &dirs_visited;
                    let entries_scanned = &entries_scanned;
                    let matches_found = &matches_found;
                    let threads_used = &threads_used;
                    let truncated = &truncated;
                    let first_ms_bits = &first_ms_bits;
                    let queue_len = &queue_len;
                    let builder = builder.as_ref();
                    let documents = &documents;

                    let _ = std::thread::Builder::new()
                        .name(format!("reforge-search-{worker_id}"))
                        .spawn_scoped(scope, move || {
                            // A big search uses every core; keep it below the window and other programs.
                            // SAFETY: lowers the priority of this worker thread only.
                            let _ = unsafe {
                                SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL)
                            };
                            let mut buf = vec![0u8; WORKER_BUF_BYTES];
                            let mut local_stack: Vec<(String, String)> = Vec::with_capacity(64);
                            let mut did_work = false;
                            let mut is_active = false;

                            loop {
                                if cancel.load(Ordering::Relaxed) {
                                    break;
                                }
                                let next_dir = if let Some(d) = local_stack.pop() {
                                    Some(d)
                                } else {
                                    let (lock, cvar) = &**queue;
                                    let mut guard = match lock.lock() {
                                        Ok(g) => g,
                                        Err(_) => break,
                                    };
                                    if is_active {
                                        guard.active_workers -= 1;
                                        is_active = false;
                                    }
                                    loop {
                                        if cancel.load(Ordering::Relaxed) {
                                            break None;
                                        }
                                        if let Some(d) = guard.dirs.pop_front() {
                                            queue_len.store(guard.dirs.len(), Ordering::Relaxed);
                                            guard.active_workers += 1;
                                            is_active = true;
                                            break Some(d);
                                        }
                                        if guard.active_workers == 0 {
                                            cvar.notify_all();
                                            break None;
                                        }
                                        guard = match cvar.wait(guard) {
                                            Ok(g) => g,
                                            Err(_) => break None,
                                        };
                                    }
                                };

                                let Some((full_dir, rel_dir)) = next_dir else {
                                    break;
                                };

                                if !did_work {
                                    did_work = true;
                                    threads_used.fetch_add(1, Ordering::Relaxed);
                                }

                                let dir_arc = Arc::new(SearchDir {
                                    full_dir: full_dir.clone(),
                                    rel_dir,
                                });
                                let subdirs_before = local_stack.len();
                                scan_directory(
                                    &dir_arc,
                                    builder,
                                    documents,
                                    query,
                                    visibility,
                                    max_results,
                                    cancel,
                                    truncated,
                                    matches_found,
                                    entries_scanned,
                                    dirs_visited,
                                    first_ms_bits,
                                    started,
                                    &mut buf,
                                    &mut local_stack,
                                    tx,
                                    notify,
                                );

                                // Share surplus subdirectories when the shared queue is low so all
                                // threads stay fed without locking on every directory.
                                let added = local_stack.len().saturating_sub(subdirs_before);
                                if added > 0
                                    && local_stack.len() > 1
                                    && queue_len.load(Ordering::Relaxed) < worker_count * 2
                                {
                                    let share_count = (local_stack.len() / 2).max(1);
                                    let split_at = local_stack.len() - share_count;
                                    let (lock, cvar) = &**queue;
                                    if let Ok(mut guard) = lock.lock() {
                                        for item in local_stack.drain(split_at..) {
                                            guard.dirs.push_back(item);
                                        }
                                        queue_len.store(guard.dirs.len(), Ordering::Relaxed);
                                        cvar.notify_all();
                                    }
                                }
                            }

                            if is_active {
                                let (lock, cvar) = &**queue;
                                if let Ok(mut guard) = lock.lock() {
                                    guard.active_workers = guard.active_workers.saturating_sub(1);
                                    if guard.dirs.is_empty() && guard.active_workers == 0 {
                                        cvar.notify_all();
                                    }
                                }
                            }
                        });
                }
            });

            if !cancel.load(Ordering::Relaxed)
                && dirs_visited.load(Ordering::Relaxed) > 0
                && let Some(b) = builder
            {
                b.publish(entries_scanned.load(Ordering::Relaxed));
            }
            let first_bits = first_ms_bits.load(Ordering::Relaxed);
            let first_result_ms = (first_bits != u64::MAX).then(|| f64::from_bits(first_bits));
            let final_matches = matches_found.load(Ordering::Relaxed).min(max_results);
            let stats = SearchStats {
                reused: false,
                native_hits: 0,
                dirs_visited: dirs_visited.load(Ordering::Relaxed),
                entries_scanned: entries_scanned.load(Ordering::Relaxed),
                matches_found: final_matches,
                threads_used: threads_used.load(Ordering::Relaxed),
                truncated: truncated.load(Ordering::Relaxed),
                cancelled: cancel.load(Ordering::Relaxed) && !truncated.load(Ordering::Relaxed),
                first_result_ms,
                elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
            };
            finish(stats, documents);
        });

    handle
}

thread_local! {
    /// Kind of each extension, looked up once per worker thread.
    static KINDS: std::cell::RefCell<std::collections::HashMap<String, String>> = Default::default();
}

/// The kind Windows files an entry under (`document`, `email;communication`, `folder`).
fn kind_of(name: &[u16], is_dir: bool) -> String {
    if is_dir {
        return "folder".to_string();
    }
    let name = String::from_utf16_lossy(name);
    let Some((_, ext)) = name.rsplit_once('.') else {
        return "unknown".to_string();
    };
    let ext = ext.to_lowercase();
    KINDS.with(|cache| {
        cache
            .borrow_mut()
            .entry(ext.clone())
            .or_insert_with(|| {
                reforge_win::item_props::kind_of_extension(&format!(".{ext}"))
                    .unwrap_or_else(|| "unknown".to_string())
            })
            .clone()
    })
}

fn document_matches(
    dir: &SearchDir,
    name: &[u16],
    info: &EntryInfo,
    query: &SearchQuery,
    documents: &native::Documents,
    cancel: &AtomicBool,
) -> bool {
    use crate::search_content::{contains, office, office_property};
    let name = String::from_utf16_lossy(name);
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_lowercase())
        .unwrap_or_default();
    let path = format!("{}{}", dir.full_dir, name);
    let open = || std::fs::File::open(crate::namespace_path::extended_path(&path)).ok();
    let mut pending = Vec::new();
    let matched = query.matches_document(
        &name,
        info,
        |key| {
            if office(&ext)
                && let Some(value) = open().and_then(|f| office_property(f, key))
            {
                return Some(value);
            }
            reforge_win::search::in_apartment(|| {
                Ok(reforge_win::item_props::property_texts(&path, &[key])
                    .pop()
                    .flatten())
            })
            .ok()
            .flatten()
        },
        |terms| {
            if info.size == 0 {
                return false;
            }
            if matches!(
                ext.as_str(),
                "pdf" | "doc" | "xls" | "ppt" | "rtf" | "odt" | "ods" | "odp"
            ) {
                pending.push(terms.to_vec());
                return false;
            }
            open().is_some_and(|f| contains(f, &ext, terms, cancel))
        },
    );
    if !matched {
        for terms in pending {
            documents.defer(&path, &terms);
        }
    }
    matched
}

/// List a .zip file by path (see `zip_list`).
fn zip_entries(path: &str) -> Vec<ZipEntry> {
    std::fs::File::open(crate::namespace_path::extended_path(path))
        .map(|mut file| crate::zip_list::list(&mut file))
        .unwrap_or_default()
}

fn is_zip_name(name: &[u16]) -> bool {
    name.len() > 4
        && name[name.len() - 4..]
            .iter()
            .zip(b".zip")
            .all(|(&c, &z)| c < 128 && (c as u8).to_ascii_lowercase() == z)
}

#[allow(clippy::too_many_arguments)]
fn scan_directory(
    dir: &Arc<SearchDir>,
    builder: Option<&snapshot::Builder>,
    documents: &native::Documents,
    query: &SearchQuery,
    visibility: ExplorerVisibility,
    max_results: usize,
    cancel: &AtomicBool,
    truncated: &AtomicBool,
    matches_found: &AtomicUsize,
    entries_scanned: &AtomicUsize,
    dirs_visited: &AtomicUsize,
    first_ms_bits: &std::sync::atomic::AtomicU64,
    started: Instant,
    buf: &mut [u8],
    local_stack: &mut Vec<(String, String)>,
    tx: &mpsc::Sender<SearchEvent>,
    notify: &Arc<dyn Fn() + Send + Sync>,
) {
    let p = wide(&crate::namespace_path::extended_path(&dir.full_dir));
    // SAFETY: `p` is NUL-terminated UTF-16 outliving the call. Unreadable folders fail cleanly.
    let Ok(h) = (unsafe {
        CreateFileW(
            PCWSTR(p.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }) else {
        if let Some(b) = builder {
            b.invalidate();
        }
        return;
    };
    let mut listing = crate::Listing::default();
    dirs_visited.fetch_add(1, Ordering::Relaxed);

    let mut batch: Vec<SearchHit> = Vec::new();
    let mut class = FileFullDirectoryRestartInfo;
    let mut scanned_here = 0usize;

    loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        // SAFETY: `h` is a live directory handle and `buf` is writable for `buf.len()` bytes.
        let ok = unsafe {
            GetFileInformationByHandleEx(h, class, buf.as_mut_ptr().cast(), buf.len() as u32)
        };
        if let Err(e) = ok {
            if e.code() != windows::Win32::Foundation::ERROR_NO_MORE_FILES.to_hresult()
                && let Some(b) = builder
            {
                b.invalidate();
            }
            break;
        }
        class = FileFullDirectoryInfo;
        let mut at = 0usize;
        loop {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            // SAFETY: `GetFileInformationByHandleEx` writes aligned `FILE_FULL_DIR_INFO` records
            // into `buf`, chained by `NextEntryOffset`.
            let info = unsafe { &*(buf.as_ptr().add(at).cast::<FILE_FULL_DIR_INFO>()) };
            let n = info.FileNameLength as usize / 2;
            // SAFETY: `FileNameLength` bytes of UTF-16 follow the fixed header of the record.
            let name = unsafe { std::slice::from_raw_parts(info.FileName.as_ptr(), n) };
            if name != [b'.' as u16] && name != [b'.' as u16, b'.' as u16] {
                scanned_here += 1;
                let attrs = info.FileAttributes;
                let is_dir = attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
                let is_hidden = attrs & FILE_ATTRIBUTE_HIDDEN.0 != 0;
                let is_system = attrs & FILE_ATTRIBUTE_SYSTEM.0 != 0;
                let is_reparse = attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0;

                let options = query.options();
                let visible = if is_hidden && is_system {
                    visibility.show_super_hidden
                } else if is_hidden {
                    visibility.show_hidden
                } else {
                    true
                } && (options.system_files || !is_system);

                if visible {
                    if is_dir && !is_reparse && options.subfolders {
                        let sub_name = String::from_utf16_lossy(name);
                        let sub_full = format!("{}{}\\", dir.full_dir, sub_name);
                        let sub_rel = if dir.rel_dir.is_empty() {
                            sub_name
                        } else {
                            format!("{}\\{}", dir.rel_dir, sub_name)
                        };
                        local_stack.push((sub_full, sub_rel));
                    }
                    let size = info.EndOfFile as u64;
                    let modified = info.LastWriteTime as u64;
                    if let Some(b) = builder
                        && b.valid()
                    {
                        listing.push(name, attrs, size, modified);
                        if listing.len() == 1024 {
                            b.push(dir, std::mem::take(&mut listing));
                        }
                    }
                    let entry_info = EntryInfo {
                        size,
                        modified,
                        kind: query.needs_kind().then(|| kind_of(name, is_dir)),
                    };
                    let mut matched = query.matches_entry_utf16(name, is_dir, &entry_info);
                    // Never read through a junction, a cloud placeholder or an offline file.
                    if !matched
                        && query.needs_documents()
                        && !is_dir
                        && !is_reparse
                        && attrs & (0x1000 | 0x40000 | 0x400000) == 0
                    {
                        matched =
                            document_matches(dir, name, &entry_info, query, documents, cancel);
                    }
                    if matched {
                        let prev = matches_found.fetch_add(1, Ordering::Relaxed);
                        if prev >= max_results {
                            truncated.store(true, Ordering::Relaxed);
                            cancel.store(true, Ordering::Relaxed);
                            break;
                        }
                        if prev == 0 {
                            let ms = started.elapsed().as_secs_f64() * 1000.0;
                            let _ = first_ms_bits.compare_exchange(
                                u64::MAX,
                                ms.to_bits(),
                                Ordering::Relaxed,
                                Ordering::Relaxed,
                            );
                        }
                        batch.push(SearchHit {
                            name_utf16: name.to_vec(),
                            dir: dir.clone(),
                            attrs,
                            size,
                            modified,
                        });
                        if prev == 0 || batch.len() >= BATCH_LIMIT {
                            let send_batch = std::mem::take(&mut batch);
                            let _ = tx.send(SearchEvent::Batch(send_batch));
                            notify();
                        }
                    }
                    if options.zip_files
                        && !is_dir
                        && !is_reparse
                        && attrs & (0x1000 | 0x40000 | 0x400000) == 0
                        && is_zip_name(name)
                    {
                        let zip_path =
                            format!("{}{}", dir.full_dir, String::from_utf16_lossy(name));
                        let mut archive = if options.contents {
                            std::fs::File::open(crate::namespace_path::extended_path(&zip_path))
                                .ok()
                                .and_then(crate::search_content::Archive::new)
                        } else {
                            None
                        };
                        for entry in zip_entries(&zip_path) {
                            if !crate::search_content::safe_member(&entry.path) {
                                continue;
                            }
                            if cancel.load(Ordering::Relaxed) {
                                break;
                            }
                            let (inner_dir, leaf) = match entry.path.rsplit_once('\\') {
                                Some((d, l)) => (format!("{zip_path}\\{d}\\"), l.to_string()),
                                None => (format!("{zip_path}\\"), entry.path.clone()),
                            };
                            let leaf_utf16: Vec<u16> = leaf.encode_utf16().collect();
                            let inner_info = EntryInfo {
                                size: entry.size,
                                modified: entry.modified,
                                kind: query
                                    .needs_kind()
                                    .then(|| kind_of(&leaf_utf16, entry.is_dir)),
                            };
                            if !query.matches_entry_utf16(&leaf_utf16, entry.is_dir, &inner_info)
                                && (entry.is_dir
                                    || !archive.as_mut().is_some_and(|reader| {
                                        query.matches_document(
                                            &leaf,
                                            &inner_info,
                                            |_| None,
                                            |terms| reader.matches(&entry.path, terms, cancel),
                                        )
                                    }))
                            {
                                continue;
                            }
                            let prev = matches_found.fetch_add(1, Ordering::Relaxed);
                            if prev >= max_results {
                                truncated.store(true, Ordering::Relaxed);
                                cancel.store(true, Ordering::Relaxed);
                                break;
                            }
                            if prev == 0 {
                                first_ms_bits.store(
                                    (started.elapsed().as_secs_f64() * 1000.).to_bits(),
                                    Ordering::Relaxed,
                                );
                            }
                            batch.push(SearchHit {
                                name_utf16: leaf_utf16,
                                dir: Arc::new(SearchDir {
                                    rel_dir: format!(
                                        "{}\\{}",
                                        dir.rel_dir,
                                        inner_dir[dir.full_dir.len()..].trim_end_matches('\\')
                                    ),
                                    full_dir: inner_dir,
                                }),
                                attrs: if entry.is_dir {
                                    FILE_ATTRIBUTE_DIRECTORY.0
                                } else {
                                    0
                                },
                                size: entry.size,
                                modified: entry.modified,
                            });
                            if prev == 0 || batch.len() >= BATCH_LIMIT {
                                let send_batch = std::mem::take(&mut batch);
                                let _ = tx.send(SearchEvent::Batch(send_batch));
                                notify();
                            }
                        }
                    }
                }
            }
            if info.NextEntryOffset == 0 {
                break;
            }
            at += info.NextEntryOffset as usize;
        }
    }

    entries_scanned.fetch_add(scanned_here, Ordering::Relaxed);
    // SAFETY: `h` was opened by `CreateFileW` above and is closed once.
    let _ = unsafe { CloseHandle(h) };

    if let Some(b) = builder {
        b.push(dir, listing);
    }
    if !batch.is_empty() && (!cancel.load(Ordering::Relaxed) || truncated.load(Ordering::Relaxed)) {
        let _ = tx.send(SearchEvent::Batch(batch));
        notify();
    }
}

/// Blocking single-threaded `IShellFolder` recursive search baseline (proxy for stock Explorer's
/// namespace enumeration, matching Experiment 3's methodology).
pub fn shell_search_baseline(
    root: &str,
    query: &SearchQuery,
) -> windows::core::Result<SearchStats> {
    // SAFETY: standard STA COM initialization on calling thread for IShellFolder calls.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let started = Instant::now();
    // SAFETY: `SHGetDesktopFolder` returns the root shell namespace folder.
    let desktop: IShellFolder = unsafe { SHGetDesktopFolder()? };
    let p = wide(root.trim_end_matches('\\'));
    let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    // SAFETY: `p` is NUL-terminated; `pidl` is freed via `CoTaskMemFree` below.
    unsafe {
        desktop.ParseDisplayName(
            HWND::default(),
            None,
            PCWSTR(p.as_ptr()),
            None,
            &mut pidl,
            std::ptr::null_mut(),
        )?;
    }
    // SAFETY: `pidl` is a valid PIDL from `ParseDisplayName`.
    let root_folder: IShellFolder = unsafe { desktop.BindToObject(pidl, None) }?;
    // SAFETY: `pidl` was allocated by the shell task allocator.
    unsafe { CoTaskMemFree(Some(pidl.cast())) };

    let mut stats = SearchStats {
        threads_used: 1,
        ..Default::default()
    };
    let visibility = explorer_visibility();
    shell_walk_recursive(&root_folder, query, visibility, started, &mut stats);
    stats.elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    Ok(stats)
}

fn shell_walk_recursive(
    folder: &IShellFolder,
    query: &SearchQuery,
    visibility: ExplorerVisibility,
    started: Instant,
    stats: &mut SearchStats,
) {
    stats.dirs_visited += 1;
    let flags = (SHCONTF_FOLDERS.0
        | SHCONTF_NONFOLDERS.0
        | if visibility.show_hidden {
            SHCONTF_INCLUDEHIDDEN.0
        } else {
            0
        }) as u32;
    let mut en: Option<IEnumIDList> = None;
    // SAFETY: `folder` is a live `IShellFolder` on this STA thread.
    if unsafe { folder.EnumObjects(HWND::default(), flags, &mut en) }.is_err() {
        return;
    }
    let Some(en) = en else {
        return;
    };

    let mut subdirs: Vec<*mut ITEMIDLIST> = Vec::new();
    let mut name_buf = [0u16; 520];
    loop {
        let mut batch = [std::ptr::null_mut::<ITEMIDLIST>(); 256];
        let mut fetched = 0u32;
        // SAFETY: `batch` has 256 slots; `fetched` receives the count populated.
        let _ = unsafe { en.Next(&mut batch, Some(&mut fetched)) };
        if fetched == 0 {
            break;
        }
        for &child in &batch[..fetched as usize] {
            stats.entries_scanned += 1;
            let mut sr = STRRET::default();
            // SAFETY: `child` is a valid child PIDL returned by `en.Next`.
            let got_name = unsafe {
                folder
                    .GetDisplayNameOf(child, SHGDNF(SHGDN_INFOLDER.0), &mut sr)
                    .is_ok()
                    && StrRetToBufW(&mut sr, Some(child), &mut name_buf).is_ok()
            };
            let mut sfgao = (SFGAO_FOLDER | SFGAO_STREAM | SFGAO_LINK | SFGAO_HIDDEN).0;
            let child_arr = [child.cast_const()];
            // SAFETY: `child_arr` holds 1 valid child PIDL; `sfgao` is initialized with masks.
            let _ = unsafe { folder.GetAttributesOf(&child_arr, &mut sfgao) };
            let is_dir = (sfgao & SFGAO_FOLDER.0) != 0 && (sfgao & SFGAO_STREAM.0) == 0;
            let is_link = (sfgao & SFGAO_LINK.0) != 0;
            let is_hidden = (sfgao & SFGAO_HIDDEN.0) != 0;

            if got_name && (!is_hidden || visibility.show_hidden) {
                let n = name_buf
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(name_buf.len());
                if query.matches_utf16(&name_buf[..n], is_dir) {
                    if stats.matches_found == 0 {
                        stats.first_result_ms = Some(started.elapsed().as_secs_f64() * 1000.0);
                    }
                    stats.matches_found += 1;
                }
            }
            if is_dir && !is_link && (!is_hidden || visibility.show_hidden) {
                subdirs.push(child);
            } else {
                // SAFETY: `child` was allocated by `IEnumIDList::Next`.
                unsafe { CoTaskMemFree(Some(child.cast())) };
            }
        }
    }

    for sub in subdirs {
        // SAFETY: `sub` is a valid child folder PIDL of `folder`.
        if let Ok(child_folder) = unsafe { folder.BindToObject::<_, IShellFolder>(sub, None) } {
            shell_walk_recursive(&child_folder, query, visibility, started, stats);
        }
        // SAFETY: `sub` was allocated by `IEnumIDList::Next` and is freed once.
        unsafe { CoTaskMemFree(Some(sub.cast())) };
    }
}

/// Current and peak working set bytes of this process (`(working_set, peak_working_set)`).
pub fn process_memory_bytes() -> Option<(u64, u64)> {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut pmc = PROCESS_MEMORY_COUNTERS::default();
    // SAFETY: `GetCurrentProcess()` returns a pseudo-handle valid for the current process,
    // and `pmc` is a valid writable out buffer of the stated size.
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut pmc,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
    };
    ok.is_ok()
        .then_some((pmc.WorkingSetSize as u64, pmc.PeakWorkingSetSize as u64))
}
