//! Windows structured queries and indexed text. Always constrain results to the
//! original folder and its visibility settings. Never navigate an index URL.
use super::*;
use reforge_win::search::{crawl_scope, in_apartment, search_paths};
use std::collections::{HashMap, HashSet};
use std::os::windows::fs::MetadataExt;

type Roots = Vec<(String, String)>;
static INDEXED: Mutex<Option<(String, Instant, bool)>> = Mutex::new(None);

fn cached_scope(root: &str) -> Option<bool> {
    let cache = INDEXED.lock().ok()?;
    let (path, when, indexed) = cache.as_ref()?;
    (path == root && when.elapsed().as_secs() < 30).then_some(*indexed)
}

fn indexed(root: &str) -> bool {
    if let Some(b) = cached_scope(root) {
        return b;
    }
    let Ok(b) = crawl_scope(root) else {
        return false;
    };
    *INDEXED.lock().unwrap() = Some((root.to_owned(), Instant::now(), b));
    b
}

fn allowed(attrs: u32, v: ExplorerVisibility, system: bool) -> bool {
    if attrs & crate::ATTR_SYSTEM != 0 && !system {
        return false;
    }
    if attrs & crate::ATTR_HIDDEN == 0 {
        return true;
    }
    if attrs & crate::ATTR_SYSTEM != 0 {
        v.show_super_hidden
    } else {
        v.show_hidden
    }
}

fn candidate(
    root: &(String, String),
    path: &str,
    query: &SearchQuery,
    v: ExplorerVisibility,
) -> Option<SearchHit> {
    let (base, label) = root;
    if !path.get(..base.len())?.eq_ignore_ascii_case(base) {
        return None;
    }
    let rel = &path[base.len()..];
    let (parent, leaf) = rel.rsplit_once('\\').unwrap_or(("", rel));
    let options = query.options();
    if leaf.is_empty()
        || (!options.subfolders && !parent.is_empty())
        || rel
            .split('\\')
            .any(|p| matches!(p, "." | "..") || p.contains(['/', ':']))
    {
        return None;
    }
    let meta = std::fs::symlink_metadata(path).ok()?;
    let attrs = meta.file_attributes();
    if !allowed(attrs, v, options.system_files) {
        return None;
    }
    let name_utf16: Vec<_> = leaf.encode_utf16().collect();
    let info = EntryInfo {
        size: if meta.is_dir() { 0 } else { meta.file_size() },
        modified: meta.last_write_time(),
        kind: query
            .needs_kind()
            .then(|| kind_of(&name_utf16, meta.is_dir())),
    };
    if !query.needs_native_parser() && query.matches_entry_utf16(&name_utf16, meta.is_dir(), &info)
    {
        return None;
    }
    let mut full_dir = base.clone();
    if !parent.is_empty() {
        for part in parent.split('\\') {
            full_dir.push_str(part);
            let dir = std::fs::symlink_metadata(&full_dir).ok()?;
            if !dir.is_dir()
                || dir.file_attributes() & crate::ATTR_REPARSE_POINT != 0
                || !allowed(dir.file_attributes(), v, options.system_files)
            {
                return None;
            }
            full_dir.push('\\');
        }
    }
    let rel_dir = match (label.is_empty(), parent.is_empty()) {
        (true, _) => parent.to_owned(),
        (_, true) => label.clone(),
        _ => format!("{label}\\{parent}"),
    };
    Some(SearchHit {
        name_utf16,
        dir: Arc::new(SearchDir { full_dir, rel_dir }),
        attrs,
        size: info.size,
        modified: info.modified,
    })
}

/// Feed native-only results directly to the UI. For a plain indexed search the
/// walker owns matching file names and we supply only the extra indexed hits.
pub(super) fn visit(
    roots: &[(String, String)],
    query: &SearchQuery,
    visibility: ExplorerVisibility,
    cancel: &AtomicBool,
    mut emit: impl FnMut(SearchHit) -> bool,
) {
    let advanced = query.needs_native_parser();
    let _ = in_apartment(|| {
        let mut seen = HashSet::new();
        let mut more = true;
        for root in roots {
            if !more || cancel.load(Ordering::Relaxed) {
                break;
            }
            if !advanced && (root.0.starts_with("\\\\") || !indexed(&root.0)) {
                continue;
            }
            let _ = search_paths(
                &root.0,
                query.raw(),
                query.options().subfolders,
                !advanced,
                cancel,
                |path| {
                    if cancel.load(Ordering::Relaxed) {
                        return false;
                    }
                    if let Some(hit) = candidate(root, &path, query, visibility)
                        && seen.insert(path)
                    {
                        more = emit(hit);
                    }
                    more
                },
            );
        }
        Ok(())
    });
}

/// Run index enrichment alongside the direct scan. Excluded scopes skip thread startup.
pub(super) fn start(
    roots: &Roots,
    query: &SearchQuery,
    visibility: ExplorerVisibility,
    cancel: &Arc<AtomicBool>,
    limit: usize,
) -> Option<std::thread::JoinHandle<Vec<SearchHit>>> {
    if !query.use_index()
        || roots
            .iter()
            .all(|(p, _)| p.starts_with("\\\\") || cached_scope(p) == Some(false))
    {
        return None;
    }
    let roots = roots.clone();
    let query = query.clone();
    let cancel = cancel.clone();
    std::thread::Builder::new()
        .name("search-index".into())
        .spawn(move || {
            let mut hits = Vec::new();
            visit(&roots, &query, visibility, &cancel, |hit| {
                hits.push(hit);
                hits.len() <= limit
            });
            hits
        })
        .ok()
}

/// Candidate paths for formats that require a Windows format handler. Group by
/// the exact still-missing terms in an OR branch so a single provider query can
/// serve all matching documents. Only paths already approved by the walker qualify.
#[derive(Default)]
pub(super) struct Documents(Mutex<HashMap<Vec<String>, HashSet<String>>>);

impl Documents {
    pub fn defer(&self, path: &str, terms: &[String]) {
        self.0
            .lock()
            .unwrap()
            .entry(terms.to_vec())
            .or_default()
            .insert(path.to_owned());
    }
    pub fn finish(
        self,
        roots: &Roots,
        query: &SearchQuery,
        visibility: ExplorerVisibility,
        cancel: &AtomicBool,
        limit: usize,
    ) -> Vec<SearchHit> {
        let groups = self.0.into_inner().unwrap();
        let mut hits = Vec::new();
        if groups.is_empty() {
            return hits;
        }
        let _ = in_apartment(|| {
            let mut seen = HashSet::new();
            for (terms, paths) in groups {
                let text = terms
                    .iter()
                    .map(|t| format!("System.Search.Contents:\"{}\"", t.replace('"', " ")))
                    .collect::<Vec<_>>()
                    .join(" ");
                for root in roots {
                    if cancel.load(Ordering::Relaxed) || hits.len() > limit {
                        return Ok(());
                    }
                    let _ = search_paths(
                        &root.0,
                        &text,
                        query.options().subfolders,
                        false,
                        cancel,
                        |path| {
                            if cancel.load(Ordering::Relaxed) {
                                return false;
                            }
                            if paths.contains(&path)
                                && let Some(hit) = candidate(root, &path, query, visibility)
                                && seen.insert(path)
                            {
                                hits.push(hit);
                            }
                            hits.len() <= limit
                        },
                    );
                }
            }
            Ok(())
        });
        hits
    }
}
