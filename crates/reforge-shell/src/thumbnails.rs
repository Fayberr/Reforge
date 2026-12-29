//! Shared background shell thumbnail and large-icon loader with a bounded O(1) RAM LRU cache
//! and a bounded persistent disk cache. Image decoding runs in parallel on pooled workers using
//! direct in-process WIC first, with `IShellItemImageFactory` fallback.

use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::Instant,
};

mod prewarm;

use crate::{
    thumb_disk_cache::{self, ThumbDiskCache},
    thumb_policy::{NotifyBatcher, PriorityQueue},
};
pub use prewarm::{PrewarmItem, PrewarmStats};
use reforge_win::media_meta::MediaWorker;
pub use reforge_win::media_meta::{
    GALLERY_THUMB_SIZE, ImageSource, ThumbBitmap, is_direct_wic_extension, is_thumbnail_extension,
    is_video_extension,
};

const MAX_CACHE_ENTRIES: usize = 8192;
const MAX_CACHE_BYTES: usize = 160 * 1024 * 1024;
const MAX_QUEUE_LEN: usize = 256;

fn worker_count() -> usize {
    let n = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    ((n * 3) / 4).clamp(4, 12)
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct CacheKey {
    key: String,
    size: i32,
    modified: u64,
}

struct CacheEntry {
    bitmap: Option<Arc<ThumbBitmap>>,
    bytes: usize,
    stamp: u64,
}

struct LruCache {
    map: HashMap<CacheKey, CacheEntry>,
    order: VecDeque<(CacheKey, u64)>,
    total_bytes: usize,
    clock: u64,
}

impl LruCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            total_bytes: 0,
            clock: 0,
        }
    }

    fn contains(&self, key: &CacheKey) -> bool {
        self.map.contains_key(key)
    }

    fn touch_order(&mut self, key: CacheKey, stamp: u64) {
        self.order.push_back((key, stamp));
        // Compact stale aging entries when repeated hits cause the queue to outgrow the map.
        if self.order.len() > self.map.len().saturating_mul(4).saturating_add(1024) {
            let map = &self.map;
            self.order
                .retain(|(k, s)| map.get(k).is_some_and(|e| e.stamp == *s));
        }
    }

    fn get(&mut self, key: &CacheKey) -> Option<Option<Arc<ThumbBitmap>>> {
        let (bitmap, stamp) = {
            let entry = self.map.get_mut(key)?;
            self.clock += 1;
            entry.stamp = self.clock;
            (entry.bitmap.clone(), self.clock)
        };
        self.touch_order(key.clone(), stamp);
        Some(bitmap)
    }

    /// Find the smallest cached non-icon bitmap for the same item that is strictly larger than
    /// `target_size`, so zooming down can show a clean downscaled preview immediately.
    fn find_larger(
        &mut self,
        key_str: &str,
        target_size: i32,
        modified: u64,
    ) -> Option<Arc<ThumbBitmap>> {
        let best_key = self
            .map
            .iter()
            .filter_map(|(k, e)| {
                if k.key == key_str && k.modified == modified && k.size > target_size {
                    let bmp = e.bitmap.as_ref()?;
                    (bmp.source != ImageSource::Icon && bmp.w.max(bmp.h) > target_size)
                        .then_some((k.size, k))
                } else {
                    None
                }
            })
            .min_by_key(|(sz, _)| *sz)
            .map(|(_, k)| k.clone())?;
        let (bitmap, stamp) = {
            let entry = self.map.get_mut(&best_key)?;
            self.clock += 1;
            entry.stamp = self.clock;
            (entry.bitmap.clone(), self.clock)
        };
        self.touch_order(best_key, stamp);
        bitmap
    }

    fn insert(&mut self, key: CacheKey, bitmap: Option<Arc<ThumbBitmap>>) {
        let bytes = bitmap.as_ref().map_or(0, |b| b.byte_len());
        if let Some(old) = self.map.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
        self.clock += 1;
        let stamp = self.clock;
        self.total_bytes += bytes;
        self.map.insert(
            key.clone(),
            CacheEntry {
                bitmap,
                bytes,
                stamp,
            },
        );
        self.touch_order(key, stamp);
        self.evict_if_needed();
    }

    fn evict_if_needed(&mut self) {
        while self.map.len() > MAX_CACHE_ENTRIES || self.total_bytes > MAX_CACHE_BYTES {
            let Some((oldest_key, stamp)) = self.order.pop_front() else {
                break;
            };
            let is_live = self.map.get(&oldest_key).is_some_and(|e| e.stamp == stamp);
            if is_live && let Some(old) = self.map.remove(&oldest_key) {
                self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
            }
        }
    }
}

struct ThumbReq {
    cache_key: CacheKey,
    path: String,
    extension: String,
    thumbnail_first: bool,
    fallback_to_icon: bool,
    is_prefetch: bool,
    epoch: u64,
    viewport_epoch: u64,
}

#[derive(Clone, Copy)]
struct Flight {
    vp_epoch: u64,
    visible: bool,
}

struct QueueState {
    queue: PriorityQueue<ThumbReq>,
    in_flight: HashMap<CacheKey, Flight>,
    batcher: NotifyBatcher,
    closed: bool,
}

pub struct ThumbnailService {
    cache: Arc<Mutex<LruCache>>,
    disk: Option<Arc<ThumbDiskCache>>,
    state: Arc<(Mutex<QueueState>, Condvar)>,
    generation: Arc<AtomicU64>,
    viewport_epoch: Arc<AtomicU64>,
    pending: Arc<AtomicUsize>,
    activity: Arc<prewarm::Activity>,
    prewarm: Arc<prewarm::Prewarm>,
}

impl ThumbnailService {
    pub fn start(notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self::start_with_cache_dir(notify, thumb_disk_cache::default_cache_dir())
    }

    /// Start the thumbnail service using an explicit persistent cache directory (`None` disables
    /// disk caching cleanly for isolated benchmarks and tests).
    pub fn start_with_cache_dir(
        notify: Arc<dyn Fn() + Send + Sync>,
        cache_dir: Option<PathBuf>,
    ) -> Self {
        let cache = Arc::new(Mutex::new(LruCache::new()));
        let disk = cache_dir.and_then(ThumbDiskCache::open).map(Arc::new);
        let state = Arc::new((
            Mutex::new(QueueState {
                queue: PriorityQueue::new(MAX_QUEUE_LEN),
                in_flight: HashMap::new(),
                batcher: NotifyBatcher::default_batcher(),
                closed: false,
            }),
            Condvar::new(),
        ));
        let generation = Arc::new(AtomicU64::new(1));
        let viewport_epoch = Arc::new(AtomicU64::new(1));
        let pending = Arc::new(AtomicUsize::new(0));
        let threads = worker_count();

        for idx in 0..threads {
            let w_cache = cache.clone();
            let w_disk = disk.clone();
            let w_state = state.clone();
            let w_gen = generation.clone();
            let w_vp = viewport_epoch.clone();
            let w_pending = pending.clone();
            let w_notify = notify.clone();
            let _ = thread::Builder::new()
                .name(format!("reforge-thumbs-{idx}"))
                .spawn(move || {
                    let worker = MediaWorker::start().ok();
                    loop {
                        let req = {
                            let (lock, cvar) = &*w_state;
                            let mut guard = match lock.lock() {
                                Ok(g) => g,
                                Err(_) => break,
                            };
                            while guard.queue.is_empty() && !guard.closed {
                                guard = match cvar.wait(guard) {
                                    Ok(g) => g,
                                    Err(_) => return,
                                };
                            }
                            if guard.closed && guard.queue.is_empty() {
                                break;
                            }
                            guard.queue.pop_next()
                        };
                        let Some(req) = req else { continue };
                        // Visible work runs at normal priority so it does not stall behind a
                        // busy CPU; offscreen lookahead stays below normal.
                        if let Some(worker) = worker.as_ref() {
                            worker.set_foreground(!req.is_prefetch);
                        }
                        // Lock-free fast check; if viewport moved, consult `in_flight` so items
                        // renewed by the new viewport keep decoding while scrolled-past items drop.
                        let current = || {
                            if req.epoch != w_gen.load(Ordering::Relaxed) {
                                return false;
                            }
                            let cur_vp = w_vp.load(Ordering::Relaxed);
                            if req.viewport_epoch == cur_vp {
                                return true;
                            }
                            w_state
                                .0
                                .lock()
                                .ok()
                                .and_then(|g| g.in_flight.get(&req.cache_key).copied())
                                .is_some_and(|f| f.vp_epoch == cur_vp)
                        };

                        let mut from_disk = false;
                        let bmp = if current() {
                            if let Some(hit) = w_disk.as_ref().and_then(|d| {
                                d.get(&req.path, req.cache_key.size, req.cache_key.modified)
                            }) {
                                from_disk = true;
                                Some(Arc::new(ThumbBitmap {
                                    w: hit.w,
                                    h: hit.h,
                                    bgra: hit.bgra,
                                    source: ImageSource::OsCache,
                                    opaque: hit.opaque,
                                    video: hit.video,
                                }))
                            } else {
                                worker
                                    .as_ref()
                                    .and_then(|worker| load_image(worker, &req, current))
                                    .map(Arc::new)
                            }
                        } else {
                            None
                        };

                        let same_folder = req.epoch == w_gen.load(Ordering::Relaxed);
                        if !from_disk
                            && same_folder
                            && let Some(ref b) = bmp
                            && b.source != ImageSource::Icon
                            && let Some(ref d) = w_disk
                        {
                            d.put(
                                &req.path,
                                req.cache_key.size,
                                req.cache_key.modified,
                                b.w,
                                b.h,
                                &b.bgra,
                                b.opaque,
                                b.video,
                            );
                        }

                        // Evaluate `current()` before locking `w_state.0` because `current()` may
                        // acquire `w_state.0` when `viewport_epoch` has moved.
                        let should_cache = same_folder && (bmp.is_some() || current());
                        let should_notify = if let Ok(mut guard) = w_state.0.lock() {
                            let flight = guard.in_flight.remove(&req.cache_key);
                            let was_visible = !req.is_prefetch || flight.is_some_and(|f| f.visible);
                            if should_cache && let Ok(mut cache) = w_cache.lock() {
                                cache.insert(req.cache_key.clone(), bmp);
                            }
                            if was_visible && same_folder {
                                let vis_empty = guard.queue.visible_is_empty();
                                guard.batcher.on_complete(vis_empty, Instant::now())
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        w_pending.fetch_sub(1, Ordering::SeqCst);
                        if should_notify {
                            w_notify();
                        }
                    }
                });
        }

        Self {
            cache,
            disk,
            state,
            generation,
            viewport_epoch,
            pending,
            activity: Arc::new(prewarm::Activity::new()),
            prewarm: Arc::new(prewarm::Prewarm::new()),
        }
    }

    /// Has no pre-warm list been handed over yet for this folder and thumbnail `size`? Cheap
    /// enough to ask on every paint; false when there is no disk cache to warm.
    pub fn prewarm_wanted(&self, size: i32) -> bool {
        self.disk.is_some()
            && self
                .prewarm
                .wanted(self.generation.load(Ordering::Relaxed), size)
    }

    /// Hand over the current folder's images, nearest to the viewport first. They are decoded
    /// into the disk cache while nothing else is going on; see the `prewarm` module.
    pub fn prewarm_folder(&self, items: Vec<PrewarmItem>, size: i32) {
        if self.disk.is_some() {
            self.prewarm.set_list(&self.prewarm_context(), items, size);
        }
    }

    /// Stop pre-warming and forget the list.
    pub fn cancel_prewarm(&self) {
        self.prewarm.cancel();
    }

    pub fn prewarm_stats(&self) -> PrewarmStats {
        self.prewarm.stats()
    }

    /// Wait until the current pre-warm list is fully accounted for (benchmarks and self tests).
    pub fn wait_prewarm(&self, timeout: std::time::Duration) -> bool {
        self.prewarm.wait_finished(timeout)
    }

    fn prewarm_context(&self) -> prewarm::Context {
        prewarm::Context {
            cache: self.cache.clone(),
            disk: self.disk.clone().expect("checked by the callers"),
            generation: self.generation.clone(),
            pending: self.pending.clone(),
            activity: self.activity.clone(),
        }
    }

    /// Look up `(key, size)` in the LRU cache, or enqueue a background decode if absent.
    /// Never blocks on disk or shell calls.
    pub fn get_or_request(
        &self,
        cache_key_str: &str,
        real_path: &str,
        size: i32,
        modified: u64,
        extension: &str,
        thumbnail_first: bool,
    ) -> Option<Option<Arc<ThumbBitmap>>> {
        self.get_or_request_with_fallback(
            cache_key_str,
            real_path,
            size,
            modified,
            extension,
            thumbnail_first,
            true,
        )
        .0
    }

    /// Like `get_or_request`, also returning a downscaled preview from a larger cached
    /// thumbnail when zooming down while the exact size decodes in the background.
    #[allow(clippy::too_many_arguments)]
    pub fn get_or_request_with_fallback(
        &self,
        cache_key_str: &str,
        real_path: &str,
        size: i32,
        modified: u64,
        extension: &str,
        thumbnail_first: bool,
        fallback_to_icon: bool,
    ) -> (Option<Option<Arc<ThumbBitmap>>>, Option<Arc<ThumbBitmap>>) {
        let key = CacheKey {
            key: cache_key_str.to_string(),
            size,
            modified,
        };
        let (lock, cvar) = &*self.state;
        let Ok(mut guard) = lock.lock() else {
            return (None, None);
        };
        let fallback = if let Ok(mut cache) = self.cache.lock() {
            if let Some(hit) = cache.get(&key) {
                return (Some(hit), None);
            }
            thumbnail_first
                .then(|| cache.find_larger(cache_key_str, size, modified))
                .flatten()
                .map(|larger| Arc::new(larger.scaled_into(size)))
        } else {
            None
        };
        self.activity.touch();
        let vp = self.viewport_epoch.load(Ordering::Relaxed);
        if let Some(flight) = guard.in_flight.get_mut(&key) {
            flight.vp_epoch = vp;
            flight.visible = true;
            guard.queue.promote_to_visible(
                |req| req.cache_key == key,
                |req| {
                    req.is_prefetch = false;
                    req.viewport_epoch = vp;
                },
            );
        } else {
            guard.in_flight.insert(
                key.clone(),
                Flight {
                    vp_epoch: vp,
                    visible: true,
                },
            );
            if let Some(dropped) = guard.queue.push_visible(ThumbReq {
                cache_key: key,
                path: real_path.to_string(),
                extension: extension.to_owned(),
                thumbnail_first,
                fallback_to_icon,
                is_prefetch: false,
                epoch: self.generation.load(Ordering::Relaxed),
                viewport_epoch: vp,
            }) {
                guard.in_flight.remove(&dropped.cache_key);
                self.pending.fetch_sub(1, Ordering::SeqCst);
            }
            self.pending.fetch_add(1, Ordering::SeqCst);
            cvar.notify_one();
        }
        (None, fallback)
    }

    /// Enqueue an offscreen lookahead decode into the lower-priority prefetch lane.
    /// Does nothing if already cached in RAM or in flight; completions never repaint the UI.
    #[allow(clippy::too_many_arguments)]
    pub fn prefetch(
        &self,
        cache_key_str: &str,
        real_path: &str,
        size: i32,
        modified: u64,
        extension: &str,
        thumbnail_first: bool,
        fallback_to_icon: bool,
    ) {
        let key = CacheKey {
            key: cache_key_str.to_string(),
            size,
            modified,
        };
        if let Ok(cache) = self.cache.lock()
            && cache.contains(&key)
        {
            return;
        }
        let (lock, cvar) = &*self.state;
        let Ok(mut guard) = lock.lock() else {
            return;
        };
        if guard.in_flight.contains_key(&key) {
            return;
        }
        self.activity.touch();
        let vp = self.viewport_epoch.load(Ordering::Relaxed);
        guard.in_flight.insert(
            key.clone(),
            Flight {
                vp_epoch: vp,
                visible: false,
            },
        );
        if let Some(dropped) = guard.queue.push_prefetch(ThumbReq {
            cache_key: key,
            path: real_path.to_string(),
            extension: extension.to_owned(),
            thumbnail_first,
            fallback_to_icon,
            is_prefetch: true,
            epoch: self.generation.load(Ordering::Relaxed),
            viewport_epoch: vp,
        }) {
            guard.in_flight.remove(&dropped.cache_key);
            self.pending.fetch_sub(1, Ordering::SeqCst);
        }
        self.pending.fetch_add(1, Ordering::SeqCst);
        cvar.notify_one();
    }

    /// Call when the viewport scrolls: bump viewport epoch and immediately drop unstarted queued
    /// work so workers stop decoding screens the user already scrolled past.
    pub fn prioritize_frame(&self) {
        self.activity.touch();
        let (lock, _) = &*self.state;
        if let Ok(mut guard) = lock.lock() {
            self.viewport_epoch.fetch_add(1, Ordering::Relaxed);
            let drained = guard.queue.drop_stale_on_scroll();
            let dropped = drained.len();
            for item in drained {
                guard.in_flight.remove(&item.cache_key);
            }
            if dropped > 0 {
                self.pending.fetch_sub(dropped, Ordering::SeqCst);
            }
        }
    }

    /// Drop queued stale work when changing folders or view sizes. Keeps cached entries bounded.
    pub fn cancel_pending(&self) {
        self.activity.touch();
        self.prewarm.cancel();
        let (lock, _) = &*self.state;
        if let Ok(mut guard) = lock.lock() {
            self.generation.fetch_add(1, Ordering::Relaxed);
            let drained = guard.queue.drain_all();
            let dropped = drained.len();
            for item in drained {
                guard.in_flight.remove(&item.cache_key);
            }
            if dropped > 0 {
                self.pending.fetch_sub(dropped, Ordering::SeqCst);
            }
        }
    }

    pub fn pending(&self) -> usize {
        self.pending.load(Ordering::SeqCst)
    }

    pub fn cache_stats(&self) -> (usize, usize) {
        self.cache
            .lock()
            .map_or((0, 0), |c| (c.map.len(), c.total_bytes))
    }

    /// Wait for the persistent disk cache index scan to complete.
    pub fn wait_disk_ready(&self) {
        if let Some(ref d) = self.disk {
            d.wait_ready();
        }
    }

    /// Number of thumbnails the persistent disk cache currently holds.
    pub fn disk_entry_count(&self) -> usize {
        self.disk.as_ref().map_or(0, |d| d.entry_count())
    }

    /// Wait for all queued persistent disk cache writes to flush.
    pub fn flush_disk(&self) {
        if let Some(ref d) = self.disk {
            d.flush();
        }
    }
}

impl Drop for ThumbnailService {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.state;
        if let Ok(mut guard) = lock.lock() {
            self.generation.fetch_add(1, Ordering::Relaxed);
            guard.closed = true;
            guard.queue.clear();
            cvar.notify_all();
        }
        self.prewarm.close();
    }
}

fn load_image(
    worker: &MediaWorker,
    req: &ThumbReq,
    current: impl Fn() -> bool,
) -> Option<ThumbBitmap> {
    let image = load_image_raw(worker, req, current)?;
    // The 45 px thumbnails (Tiles, Content, Medium icons) show tiny pictures enlarged.
    Some(
        if req.cache_key.size == 45 && image.source != ImageSource::Icon && !image.video {
            image.enlarged_when_tiny(45)
        } else {
            image
        },
    )
}

fn load_image_raw(
    worker: &MediaWorker,
    req: &ThumbReq,
    current: impl Fn() -> bool,
) -> Option<ThumbBitmap> {
    let size = req.cache_key.size;
    // The icon views draw thumbnails a little smaller than the shell cache size they come from
    // (48, 96, 256 drawn at 45, 90, 244). Stock scales in those two steps, which also decides the
    // rounding: 1000 x 694 is 96 x 67 in the cache and so 90 x 63 on screen, not 62.
    let shell_size = match size {
        45 => 48,
        90 => 96,
        244 => 256,
        other => other,
    };
    // Fast path: decode supported image files directly in-process via WIC (parallel, lock-free).
    let direct = || {
        if !(req.thumbnail_first
            && !req.path.starts_with("pidl:")
            && is_direct_wic_extension(&req.extension)
            && current())
        {
            return None;
        }
        let bmp = worker.decode_wic_thumbnail(&req.path, shell_size, &req.extension)?;
        Some(if shell_size != size {
            bmp.scale_into(size)
        } else {
            bmp
        })
    };
    // The Gallery shows the shell's own thumbnail, so there the direct decode only steps in when
    // the shell has none.
    if size == GALLERY_THUMB_SIZE {
        load_shell_image(worker, req, shell_size, &current).or_else(direct)
    } else {
        direct().or_else(|| load_shell_image(worker, req, shell_size, &current))
    }
}

/// `IShellItemImageFactory`: videos, documents, folders, pidls and whatever else is not decoded
/// directly.
fn load_shell_image(
    worker: &MediaWorker,
    req: &ThumbReq,
    shell_size: i32,
    current: impl Fn() -> bool,
) -> Option<ThumbBitmap> {
    let size = req.cache_key.size;
    let item = worker.item(&req.path)?;
    let ext = if req.thumbnail_first && req.path.starts_with("pidl:") {
        let parsed = item.extension();
        if parsed.is_empty() {
            req.extension.clone()
        } else {
            parsed
        }
    } else {
        req.extension.clone()
    };
    let image = item.image_with_fallback(
        shell_size,
        req.thumbnail_first,
        &ext,
        req.fallback_to_icon,
        &current,
    )?;
    current().then(|| {
        if shell_size != size && image.source != ImageSource::Icon {
            image.scale_into(size)
        } else {
            image.fit(shell_size, shell_size)
        }
    })
}
