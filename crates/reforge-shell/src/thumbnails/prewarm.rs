//! Idle background pre-warming of one folder's thumbnails into the persistent disk cache.
//!
//! When nothing visible is being decoded and the user has not scrolled for a moment, a few
//! workers in Windows background mode (lowest CPU, disk and memory priority) decode the folder's
//! remaining images and store them in the disk cache only, never in the RAM cache, so scrolling
//! later finds them on disk instead of decoding them cold. The gate is checked before every
//! item, so scrolling, a visible request, a folder change or closing stops it within one item.

use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use reforge_win::media_meta::MediaWorker;

use super::{CacheKey, LruCache};
use crate::{
    thumb_disk_cache::{PutResult, ThumbDiskCache, should_cache_path},
    thumb_policy::{PREWARM_QUIET, PrewarmBudget, prewarm_may_run},
};

/// One folder entry to pre-warm.
#[derive(Clone, Debug)]
pub struct PrewarmItem {
    pub path: String,
    pub extension: String,
    pub modified: u64,
}

/// What the current pre-warm list has done so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrewarmStats {
    pub total: usize,
    /// Decoded and handed to the disk cache.
    pub done: usize,
    /// Already in the RAM or disk cache.
    pub skipped_cached: usize,
    /// Left out because the per-folder budget ran out.
    pub skipped_budget: usize,
    /// Could not be decoded or stored.
    pub failed: usize,
    /// Payload bytes handed to the disk cache.
    pub bytes_written: u64,
}

impl PrewarmStats {
    pub fn finished(&self) -> usize {
        self.done + self.skipped_cached + self.skipped_budget + self.failed
    }
}

/// Time since anything visible was last asked for, shared with the decode workers.
pub(super) struct Activity {
    epoch: Instant,
    last_ms: AtomicU64,
}

impl Activity {
    pub(super) fn new() -> Self {
        Self {
            epoch: Instant::now(),
            last_ms: AtomicU64::new(0),
        }
    }

    pub(super) fn touch(&self) {
        self.last_ms
            .store(self.epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    fn since(&self) -> Duration {
        let now = self.epoch.elapsed().as_millis() as u64;
        Duration::from_millis(now.saturating_sub(self.last_ms.load(Ordering::Relaxed)))
    }
}

struct State {
    items: Vec<PrewarmItem>,
    next: usize,
    size: i32,
    /// Service generation the list was handed over in; a folder change makes it stale.
    generation: u64,
    /// `(generation, size)` the caller already handed a list for.
    armed: Option<(u64, i32)>,
    token: u64,
    budget: PrewarmBudget,
    stats: PrewarmStats,
    in_progress: usize,
    closed: bool,
}

impl State {
    fn clear_list(&mut self) {
        self.items.clear();
        self.next = 0;
        self.token += 1;
        self.stats = PrewarmStats::default();
    }
}

/// What the workers share with the service.
#[derive(Clone)]
pub(super) struct Context {
    pub cache: Arc<Mutex<LruCache>>,
    pub disk: Arc<ThumbDiskCache>,
    pub generation: Arc<AtomicU64>,
    pub pending: Arc<AtomicUsize>,
    pub activity: Arc<Activity>,
}

pub(super) struct Prewarm {
    state: Mutex<State>,
    cvar: Condvar,
    spawned: std::sync::atomic::AtomicBool,
}

struct Job {
    item: PrewarmItem,
    size: i32,
    token: u64,
}

enum Outcome {
    Done(usize),
    SkippedCached,
    Failed,
}

fn thread_count() -> usize {
    let n = thread::available_parallelism().map_or(4, |n| n.get());
    (n / 4).clamp(2, 4)
}

impl Prewarm {
    pub(super) fn new() -> Self {
        Self {
            state: Mutex::new(State {
                items: Vec::new(),
                next: 0,
                size: 0,
                generation: 0,
                armed: None,
                token: 0,
                budget: PrewarmBudget::default(),
                stats: PrewarmStats::default(),
                in_progress: 0,
                closed: false,
            }),
            cvar: Condvar::new(),
            spawned: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Has no list been handed over yet for this folder generation and thumbnail size?
    pub(super) fn wanted(&self, generation: u64, size: i32) -> bool {
        self.state
            .lock()
            .is_ok_and(|st| !st.closed && st.armed != Some((generation, size)))
    }

    /// Replace the list and start the workers on first use.
    pub(super) fn set_list(
        self: &Arc<Self>,
        ctx: &Context,
        mut items: Vec<PrewarmItem>,
        size: i32,
    ) {
        let generation = ctx.generation.load(Ordering::Relaxed);
        items.retain(|i| should_cache_path(&i.path));
        let items_empty = items.is_empty();
        if let Ok(mut st) = self.state.lock() {
            if st.closed {
                return;
            }
            st.clear_list();
            st.stats.total = items.len();
            st.items = items;
            st.size = size;
            st.generation = generation;
            st.armed = Some((generation, size));
            st.budget = PrewarmBudget::default();
        }
        if !items_empty && !self.spawned.swap(true, Ordering::AcqRel) {
            for idx in 0..thread_count() {
                let (me, ctx) = (self.clone(), ctx.clone());
                let _ = thread::Builder::new()
                    .name(format!("reforge-prewarm-{idx}"))
                    .spawn(move || me.run(&ctx));
            }
        }
        self.cvar.notify_all();
    }

    pub(super) fn cancel(&self) {
        if let Ok(mut st) = self.state.lock() {
            st.clear_list();
        }
        self.cvar.notify_all();
    }

    pub(super) fn close(&self) {
        if let Ok(mut st) = self.state.lock() {
            st.closed = true;
            st.clear_list();
        }
        self.cvar.notify_all();
    }

    pub(super) fn stats(&self) -> PrewarmStats {
        self.state
            .lock()
            .map_or_else(|_| PrewarmStats::default(), |st| st.stats)
    }

    /// Block until every item of the current list is accounted for, or `timeout` passes.
    pub(super) fn wait_finished(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let Ok(mut st) = self.state.lock() else {
            return false;
        };
        loop {
            if st.stats.finished() >= st.stats.total && st.in_progress == 0 {
                return true;
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            st = match self
                .cvar
                .wait_timeout(st, left.min(Duration::from_millis(20)))
            {
                Ok((g, _)) => g,
                Err(_) => return false,
            };
        }
    }

    fn run(self: Arc<Self>, ctx: &Context) {
        let Ok(worker) = MediaWorker::start() else {
            return;
        };
        worker.enter_background_mode();
        ctx.disk.wait_ready();
        while let Some(job) = self.next_job(ctx) {
            let outcome = process(&self, ctx, &worker, &job);
            self.finish(&job, &outcome);
        }
    }

    /// Wait until an item may start, then hand it out. `None` means shut down.
    fn next_job(&self, ctx: &Context) -> Option<Job> {
        let mut st = self.state.lock().ok()?;
        loop {
            if st.closed {
                return None;
            }
            if !st.items.is_empty() && st.generation != ctx.generation.load(Ordering::Relaxed) {
                // The folder or the view size changed since the list was handed over.
                st.clear_list();
            }
            if st.next < st.items.len() {
                if st.budget.exhausted() {
                    let left = st.items.len() - st.next;
                    st.stats.skipped_budget += left;
                    st.next = st.items.len();
                    self.cvar.notify_all();
                    continue;
                }
                if prewarm_may_run(
                    ctx.pending.load(Ordering::SeqCst),
                    ctx.activity.since(),
                    PREWARM_QUIET,
                ) {
                    let item = st.items[st.next].clone();
                    st.next += 1;
                    st.in_progress += 1;
                    return Some(Job {
                        item,
                        size: st.size,
                        token: st.token,
                    });
                }
                st = self
                    .cvar
                    .wait_timeout(st, Duration::from_millis(25))
                    .ok()?
                    .0;
                continue;
            }
            st = self.cvar.wait(st).ok()?;
        }
    }

    fn finish(&self, job: &Job, outcome: &Outcome) {
        if let Ok(mut st) = self.state.lock() {
            st.in_progress = st.in_progress.saturating_sub(1);
            if st.token == job.token {
                match outcome {
                    Outcome::Done(bytes) => {
                        st.stats.done += 1;
                        st.stats.bytes_written += *bytes as u64;
                        st.budget.spend(*bytes);
                    }
                    Outcome::SkippedCached => st.stats.skipped_cached += 1,
                    Outcome::Failed => st.stats.failed += 1,
                }
            }
        }
        self.cvar.notify_all();
    }

    fn is_stale(&self, job: &Job, ctx: &Context) -> bool {
        self.state.lock().map_or(true, |st| {
            st.closed
                || st.token != job.token
                || st.generation != ctx.generation.load(Ordering::Relaxed)
        })
    }
}

fn process(prewarm: &Prewarm, ctx: &Context, worker: &MediaWorker, job: &Job) -> Outcome {
    let (path, size, modified) = (&job.item.path, job.size, job.item.modified);
    let key = CacheKey {
        key: path.clone(),
        size,
        modified,
    };
    if ctx.cache.lock().is_ok_and(|c| c.contains(&key)) || ctx.disk.contains(path, size, modified) {
        return Outcome::SkippedCached;
    }
    let Some(bmp) = worker.decode_wic_thumbnail(path, size, &job.item.extension) else {
        return Outcome::Failed;
    };
    // The disk writer takes at most a few hundred records in flight. Wait for room instead of
    // dropping the result, but give up as soon as the list is stale.
    for _ in 0..200 {
        match ctx.disk.try_put(
            path, size, modified, bmp.w, bmp.h, &bmp.bgra, bmp.opaque, false,
        ) {
            PutResult::Queued(bytes) => return Outcome::Done(bytes),
            PutResult::Rejected => return Outcome::Failed,
            PutResult::Full => {
                if prewarm.is_stale(job, ctx) {
                    return Outcome::Failed;
                }
                thread::sleep(Duration::from_millis(4));
            }
        }
    }
    Outcome::Failed
}
