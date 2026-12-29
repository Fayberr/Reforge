//! One short-lived tree of metadata. Each keystroke still evaluates the current query.
//! Never reuse a partial scan or a tree changed during enumeration or filtering.
use super::*;
use crate::{Entry, Listing};
use rayon::prelude::*;
use reforge_win::search::ChangeWatch;
use std::os::windows::fs::MetadataExt;
use std::time::Duration;

const LIMIT: usize = 32 * 1024 * 1024;
const TTL: Duration = Duration::from_secs(60);
static LAST: Mutex<Option<Arc<Tree>>> = Mutex::new(None);

#[derive(PartialEq)]
pub(super) struct Key {
    root: (String, String),
    created: u64,
    recursive: bool,
    system: bool,
    visibility: ExplorerVisibility,
}

impl Key {
    pub fn new(
        roots: &[(String, String)],
        query: &SearchQuery,
        visibility: ExplorerVisibility,
    ) -> Option<Self> {
        let [root] = roots else { return None };
        let options = query.options();
        if query.needs_native_parser()
            || query.needs_documents()
            || options.zip_files
            || !root.0.as_bytes().get(1..3).is_some_and(|s| s == b":\\")
        {
            return None;
        }
        let created = std::fs::metadata(&root.0).ok()?.creation_time();
        Some(Self {
            root: root.clone(),
            created,
            recursive: options.subfolders,
            system: options.system_files,
            visibility,
        })
    }
}

type Block = (Arc<SearchDir>, Listing);
struct Tree {
    key: Key,
    watch: Watch,
    at: Instant,
    blocks: Vec<Block>,
    scanned: usize,
}

// A change notification is also signalled when its issuing thread exits.
// Keep that thread alive only until the snapshot expires or is replaced.
struct Watch {
    handle: Arc<ChangeWatch>,
    _lifetime: mpsc::Sender<()>,
}
impl Watch {
    fn start(key: &Key) -> Option<Self> {
        let (ready, rx) = mpsc::channel();
        let (keep, stop) = mpsc::channel::<()>();
        let path = key.root.0.clone();
        let recursive = key.recursive;
        std::thread::Builder::new()
            .name("search-watch".into())
            .spawn(move || {
                let Some(watch) = ChangeWatch::start(&path, recursive) else {
                    return;
                };
                let handle = Arc::new(watch);
                if ready.send(handle.clone()).is_err() {
                    return;
                }
                if matches!(stop.recv_timeout(TTL), Err(mpsc::RecvTimeoutError::Timeout)) {
                    let mut slot = LAST.lock().unwrap();
                    if slot
                        .as_ref()
                        .is_some_and(|t| Arc::ptr_eq(&handle, &t.watch.handle))
                    {
                        *slot = None;
                    }
                }
            })
            .ok()?;
        Some(Self {
            handle: rx.recv().ok()?,
            _lifetime: keep,
        })
    }
    fn unchanged(&self) -> bool {
        self.handle.unchanged()
    }
}

pub(super) struct Builder {
    key: Key,
    watch: Watch,
    bytes: AtomicUsize,
    blocks: Mutex<Vec<Block>>,
}
impl Builder {
    pub fn start(key: Key) -> Option<Self> {
        let watch = Watch::start(&key)?;
        Some(Self {
            key,
            watch,
            bytes: AtomicUsize::new(0),
            blocks: Mutex::new(Vec::new()),
        })
    }
    pub fn valid(&self) -> bool {
        self.bytes.load(Ordering::Relaxed) < LIMIT
    }
    pub fn invalidate(&self) {
        self.bytes.store(LIMIT, Ordering::Relaxed);
    }
    pub fn push(&self, dir: &Arc<SearchDir>, listing: Listing) {
        if listing.is_empty() || !self.valid() {
            return;
        }
        let bytes = listing.arena.capacity() * 2
            + listing.entries.capacity() * size_of::<Entry>()
            + dir.full_dir.capacity()
            + dir.rel_dir.capacity()
            + size_of::<SearchDir>()
            + 2 * size_of::<Block>()
            + 64;
        if self.bytes.fetch_add(bytes, Ordering::Relaxed) + bytes < LIMIT {
            self.blocks.lock().unwrap().push((dir.clone(), listing));
        }
    }
    pub fn publish(self, scanned: usize) {
        if !self.valid() || !self.watch.unchanged() {
            return;
        }
        let tree = Arc::new(Tree {
            key: self.key,
            watch: self.watch,
            at: Instant::now(),
            blocks: self.blocks.into_inner().unwrap(),
            scanned,
        });
        let mut slot = LAST.lock().unwrap();
        *slot = Some(tree);
    }
}

pub(super) fn clear() {
    *LAST.lock().unwrap() = None;
}

pub(super) fn lookup(
    key: &Key,
    query: &SearchQuery,
    cancel: &AtomicBool,
    cap: usize,
) -> Option<(Vec<SearchHit>, usize)> {
    let tree = LAST.lock().unwrap().clone()?;
    if &tree.key != key || tree.at.elapsed() >= TTL || !tree.watch.unchanged() {
        return None;
    }
    let count = AtomicUsize::new(0);
    let kind = query.needs_kind();
    let hits = tree
        .blocks
        .par_iter()
        .flat_map_iter(|(dir, listing)| {
            let count = &count;
            (0..listing.len())
                .take_while(move |_| {
                    !cancel.load(Ordering::Relaxed) && count.load(Ordering::Relaxed) <= cap
                })
                .filter_map(move |i| {
                    let e = listing.entry(i);
                    let name = listing.name_utf16(i);
                    let info = EntryInfo {
                        size: e.size,
                        modified: e.modified,
                        kind: kind.then(|| kind_of(name, e.is_dir())),
                    };
                    if !query.matches_entry_utf16(name, e.is_dir(), &info)
                        || count.fetch_add(1, Ordering::Relaxed) > cap
                    {
                        return None;
                    }
                    Some(SearchHit {
                        name_utf16: name.to_vec(),
                        dir: dir.clone(),
                        attrs: e.attrs,
                        size: e.size,
                        modified: e.modified,
                    })
                })
        })
        .collect();
    tree.watch.unchanged().then_some((hits, tree.scanned))
}
