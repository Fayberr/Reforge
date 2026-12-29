//! A background thread that asks the shell for per-item icons, so painting never waits for them.
//!
//! The shell can take a few milliseconds per folder or program icon (it may read the disk and load
//! handlers). Painting asks for an icon, gets a generic one at once if the real one is not ready,
//! and is told by `notify` when real ones have arrived so it can repaint.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

use crate::{Icon, win::lookup_icon};

pub struct IconService {
    tx: mpsc::Sender<String>,
    results: Arc<Mutex<HashMap<String, Option<Icon>>>>,
    requested: HashSet<String>,
    pending: Arc<AtomicUsize>,
}

impl IconService {
    /// Start the worker thread. `notify` is called from that thread after each icon arrives, so
    /// it must be cheap and thread safe (for example, post a window message).
    pub fn start(notify: Arc<dyn Fn() + Send + Sync>) -> IconService {
        let (tx, rx) = mpsc::channel::<String>();
        let results: Arc<Mutex<HashMap<String, Option<Icon>>>> = Arc::default();
        let pending = Arc::new(AtomicUsize::new(0));
        let (worker_results, worker_pending) = (results.clone(), pending.clone());
        let _ = thread::Builder::new()
            .name("reforge-icons".into())
            .spawn(move || {
                // SAFETY: plain COM initialisation for this thread; the shell needs it for icons.
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                while let Ok(path) = rx.recv() {
                    // Keys: "\u{1}dir" is the generic folder icon, "\u{1}ext:<ext>" the icon for an
                    // extension, anything else is a real path.
                    let icon = if let Some(ext) = path.strip_prefix("\u{1}ext:") {
                        lookup_icon(&format!("x.{ext}"), true)
                    } else if path == "\u{1}dir" {
                        lookup_icon("\u{1}dir", true)
                    } else {
                        lookup_icon(&path, false)
                    };
                    if let Ok(mut r) = worker_results.lock() {
                        r.insert(path, icon);
                    }
                    worker_pending.fetch_sub(1, Ordering::SeqCst);
                    notify();
                }
            });
        IconService {
            tx,
            results,
            requested: HashSet::new(),
            pending,
        }
    }

    /// The icon for `path` if it has been looked up: `Some(None)` means the shell has none.
    pub fn get(&self, path: &str) -> Option<Option<Icon>> {
        self.results.lock().ok()?.get(path).copied()
    }

    /// Ask for the icon of `path` (once).
    pub fn request(&mut self, path: &str) {
        if self.requested.insert(path.to_string()) {
            self.pending.fetch_add(1, Ordering::SeqCst);
            if self.tx.send(path.to_string()).is_err() {
                self.pending.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }

    /// Number of requested icons that have not arrived yet.
    pub fn pending(&self) -> usize {
        self.pending.load(Ordering::SeqCst)
    }

    /// Forget everything (called when the folder changes). Lookups still in flight are harmless:
    /// their results are keyed by full path.
    pub fn clear(&mut self) {
        // The generic and per-extension icons stay: they do not depend on the folder.
        self.requested.retain(|k| k.starts_with('\u{1}'));
        if let Ok(mut r) = self.results.lock() {
            r.retain(|k, _| k.starts_with('\u{1}'));
        }
    }
}
