//! A background thread that reads per-item properties (length of a video, size of a picture, the
//! description inside a program), so painting never waits for a file's property handler.
//!
//! Painting asks for a property and gets nothing until the worker has it; `notify` then asks the
//! window to repaint. Results are keyed by path and the file's modification stamp, so an edited
//! file is read again.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, mpsc},
    thread,
};

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

type Key = (String, u64, String);

struct Job {
    path: String,
    stamp: u64,
    names: Vec<String>,
}

/// More entries than this and the oldest results are dropped wholesale.
const CACHE_LIMIT: usize = 40_000;

pub struct PropService {
    tx: mpsc::Sender<Job>,
    results: Arc<Mutex<HashMap<Key, Option<String>>>>,
    requested: HashSet<Key>,
}

impl PropService {
    /// Start the worker. `notify` is called from the worker after each item's properties arrive,
    /// so it must be cheap and thread safe.
    pub fn start(notify: Arc<dyn Fn() + Send + Sync>) -> PropService {
        let (tx, rx) = mpsc::channel::<Job>();
        let results: Arc<Mutex<HashMap<Key, Option<String>>>> = Arc::default();
        let worker_results = results.clone();
        let _ = thread::Builder::new()
            .name("reforge-props".into())
            .spawn(move || {
                // SAFETY: plain COM initialisation for this thread; property handlers need it.
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                while let Ok(job) = rx.recv() {
                    let texts: Vec<Option<String>> = job
                        .names
                        .iter()
                        .map(|name| {
                            if name == crate::content_spec::FOLDER_LABEL {
                                reforge_win::item_props::folder_path_label(&job.path)
                            } else {
                                reforge_win::item_props::property_texts(&job.path, &[name])
                                    .pop()
                                    .flatten()
                            }
                        })
                        .collect();
                    if let Ok(mut r) = worker_results.lock() {
                        for (name, text) in job.names.iter().zip(texts) {
                            r.insert((job.path.clone(), job.stamp, name.clone()), text);
                        }
                    }
                    notify();
                }
            });
        PropService {
            tx,
            results,
            requested: HashSet::new(),
        }
    }

    /// The text of one property if it has been read: `Some(None)` means the item has none.
    pub fn get(&self, path: &str, stamp: u64, name: &str) -> Option<Option<String>> {
        self.results
            .lock()
            .ok()?
            .get(&(path.to_string(), stamp, name.to_string()))
            .cloned()
    }

    /// Ask for these properties of `path` (each only once).
    pub fn request(&mut self, path: &str, stamp: u64, names: &[&str]) {
        if self.requested.len() > CACHE_LIMIT {
            self.requested.clear();
            if let Ok(mut r) = self.results.lock() {
                r.clear();
            }
        }
        let missing: Vec<String> = names
            .iter()
            .filter(|name| {
                self.requested
                    .insert((path.to_string(), stamp, (**name).to_string()))
            })
            .map(|name| (*name).to_string())
            .collect();
        if missing.is_empty() {
            return;
        }
        let _ = self.tx.send(Job {
            path: path.to_string(),
            stamp,
            names: missing,
        });
    }
}
