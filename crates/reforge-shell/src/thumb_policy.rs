//! Portable queue, notification-batching and jumbo-icon helpers for shell thumbnails and icons.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// Minimum time between background thumbnail repaint notifications when items decode slowly.
pub const DEFAULT_NOTIFY_INTERVAL: Duration = Duration::from_millis(16);
/// Maximum number of completed items between repaint notifications during fast bursts.
pub const DEFAULT_NOTIFY_BATCH: usize = 16;

/// Coalesces background worker completions so Explorer repaints in smooth batches instead of
/// once per decoded item.
pub struct NotifyBatcher {
    last_notify: Instant,
    completed_since: usize,
    min_interval: Duration,
    batch_count: usize,
}

impl NotifyBatcher {
    pub fn new(min_interval: Duration, batch_count: usize) -> Self {
        Self {
            last_notify: Instant::now(),
            completed_since: 0,
            min_interval,
            batch_count: batch_count.max(1),
        }
    }

    pub fn default_batcher() -> Self {
        Self::new(DEFAULT_NOTIFY_INTERVAL, DEFAULT_NOTIFY_BATCH)
    }

    /// Record one completed item. Returns `true` when listeners should be notified now.
    pub fn on_complete(&mut self, queue_empty: bool, now: Instant) -> bool {
        self.completed_since += 1;
        let should_notify = queue_empty
            || self.completed_since >= self.batch_count
            || now.duration_since(self.last_notify) >= self.min_interval;
        if should_notify {
            self.completed_since = 0;
            self.last_notify = now;
        }
        should_notify
    }
}

/// Bounded two-lane FIFO queue: visible items from the current viewport decode in
/// top-to-bottom order strictly ahead of offscreen prefetch items.
pub struct PriorityQueue<T> {
    visible: VecDeque<T>,
    prefetch: VecDeque<T>,
    max_len: usize,
}

impl<T> PriorityQueue<T> {
    pub fn new(max_len: usize) -> Self {
        Self {
            visible: VecDeque::new(),
            prefetch: VecDeque::new(),
            max_len: max_len.max(1),
        }
    }

    pub fn len(&self) -> usize {
        self.visible.len() + self.prefetch.len()
    }

    pub fn is_empty(&self) -> bool {
        self.visible.is_empty() && self.prefetch.is_empty()
    }

    pub fn visible_is_empty(&self) -> bool {
        self.visible.is_empty()
    }

    /// Enqueue an item for the current visible viewport (FIFO). If full, drops the oldest
    /// prefetch item first, or the oldest visible item if no prefetch items remain.
    pub fn push_visible(&mut self, item: T) -> Option<T> {
        let dropped = if self.visible.len() >= self.max_len {
            self.prefetch
                .pop_front()
                .or_else(|| self.visible.pop_front())
        } else {
            None
        };
        self.visible.push_back(item);
        dropped
    }

    /// Enqueue an offscreen prefetch item (FIFO). Drops the oldest prefetch item when full,
    /// never evicting visible items.
    pub fn push_prefetch(&mut self, item: T) -> Option<T> {
        let dropped = if self.prefetch.len() >= self.max_len {
            self.prefetch.pop_front()
        } else {
            None
        };
        self.prefetch.push_back(item);
        dropped
    }

    /// Pop the next item to decode: visible viewport FIFO first, then prefetch items.
    pub fn pop_next(&mut self) -> Option<T> {
        self.visible
            .pop_front()
            .or_else(|| self.prefetch.pop_front())
    }

    /// Drain all queued unstarted visible and prefetch items when the viewport scrolls so
    /// workers immediately stop decoding screens the user already scrolled past.
    pub fn drop_stale_on_scroll(&mut self) -> Vec<T> {
        self.drain_all()
    }

    /// Promote a matching item from the prefetch lane to the back of the visible lane (updating
    /// it in place), or update a matching item already queued in the visible lane.
    pub fn promote_to_visible(
        &mut self,
        pred: impl Fn(&T) -> bool,
        update: impl FnOnce(&mut T),
    ) -> bool {
        if let Some(pos) = self.prefetch.iter().position(&pred)
            && let Some(mut item) = self.prefetch.remove(pos)
        {
            update(&mut item);
            self.visible.push_back(item);
            return true;
        }
        if let Some(item) = self.visible.iter_mut().find(|item| pred(item)) {
            update(item);
            return true;
        }
        false
    }

    /// Remove and return all queued items.
    pub fn drain_all(&mut self) -> Vec<T> {
        let mut out = Vec::with_capacity(self.len());
        out.extend(self.visible.drain(..));
        out.extend(self.prefetch.drain(..));
        out
    }

    pub fn clear(&mut self) {
        self.visible.clear();
        self.prefetch.clear();
    }
}

/// Detect Windows' `SHIL_JUMBO` legacy-icon layout where a 32x32 or 48x48 icon occupies only
/// the top-left corner of a 256x256 slot with transparent space everywhere else.
pub fn is_jumbo_corner_stub(bgra: &[u32], w: i32, h: i32) -> bool {
    if w < 128 || h < 128 {
        return false;
    }
    let (uw, uh) = (w as usize, h as usize);
    if bgra.len() != uw * uh {
        return false;
    }
    let has_alpha = bgra.iter().any(|&p| (p >> 24) != 0);
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut any = false;
    for y in 0..uh {
        let row = &bgra[y * uw..(y + 1) * uw];
        for (x, &p) in row.iter().enumerate() {
            let visible = if has_alpha {
                (p >> 24) != 0
            } else {
                (p & 0x00ff_ffff) != 0
            };
            if visible {
                any = true;
                if x > max_x {
                    max_x = x;
                }
                if y > max_y {
                    max_y = y;
                }
                if max_x >= 56 || max_y >= 56 {
                    return false;
                }
            }
        }
    }
    any && max_x < 56 && max_y < 56
}

/// Apply a 1-bit Windows icon AND mask (top-down packed bits per row, padded to 16-bit WORDs)
/// to RGB pixels whose alpha channel is all zero.
pub fn apply_icon_mask(bgra: &mut [u32], w: usize, h: usize, mask_bits: &[u8], stride: usize) {
    for y in 0..h {
        let row_bits = &mask_bits[y * stride..];
        let row_px = &mut bgra[y * w..(y + 1) * w];
        for (x, px) in row_px.iter_mut().enumerate() {
            let byte = row_bits.get(x / 8).copied().unwrap_or(0xff);
            let transparent = (byte & (0x80 >> (x % 8))) != 0;
            if transparent {
                *px = 0;
            } else {
                *px |= 0xff00_0000;
            }
        }
    }
}

/// How long nothing visible may have been asked for before background pre-warming starts or
/// continues. A scroll or a fresh visible request restarts the wait.
pub const PREWARM_QUIET: Duration = Duration::from_millis(150);
/// At most this many items of one folder are pre-warmed per visit.
pub const PREWARM_MAX_ITEMS: usize = 20_000;
/// At most this many payload bytes are written per folder visit: about a third of the rotating
/// disk cache, so one huge folder cannot push out everything cached for other folders.
pub const PREWARM_MAX_BYTES: u64 = 40 * 1024 * 1024;

/// May a background pre-warm decode start now? Only when no visible or lookahead work is queued or
/// running and nothing visible was requested for `quiet`.
pub fn prewarm_may_run(pending: usize, since_activity: Duration, quiet: Duration) -> bool {
    pending == 0 && since_activity >= quiet
}

/// Folder indices nearest to `anchor` first, two ahead for every one behind (scrolling forward is
/// the common case), then whatever remains on either side. Every index in `0..len` appears once.
pub fn nearest_first(len: usize, anchor: usize) -> Vec<usize> {
    let anchor = anchor.min(len.saturating_sub(1));
    let mut order = Vec::with_capacity(len);
    if len == 0 {
        return order;
    }
    order.push(anchor);
    let (mut ahead, mut behind) = (anchor + 1, anchor);
    while ahead < len || behind > 0 {
        for _ in 0..2 {
            if ahead < len {
                order.push(ahead);
                ahead += 1;
            }
        }
        if behind > 0 {
            behind -= 1;
            order.push(behind);
        }
    }
    order
}

/// Counts what one folder's pre-warm has used of its item and byte allowance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrewarmBudget {
    pub items: usize,
    pub bytes: u64,
}

impl PrewarmBudget {
    pub fn exhausted(&self) -> bool {
        self.items >= PREWARM_MAX_ITEMS || self.bytes >= PREWARM_MAX_BYTES
    }

    pub fn spend(&mut self, bytes: usize) {
        self.items += 1;
        self.bytes += bytes as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_queue_separates_visible_and_prefetch_lanes_fifo() {
        let mut q = PriorityQueue::new(6);
        assert_eq!(q.push_prefetch("p1"), None);
        assert_eq!(q.push_prefetch("p2"), None);
        assert_eq!(q.push_visible("v1"), None);
        assert_eq!(q.push_visible("v2"), None);

        assert!(!q.visible_is_empty());
        // Promoting a prefetched item moves it into visible FIFO behind v2.
        assert!(q.promote_to_visible(|&x| x == "p2", |_| {}));
        assert!(!q.promote_to_visible(|&x| x == "missing", |_| {}));

        assert_eq!(q.pop_next(), Some("v1"));
        assert_eq!(q.pop_next(), Some("v2"));
        assert_eq!(q.pop_next(), Some("p2"));
        assert!(q.visible_is_empty());
        assert_eq!(q.pop_next(), Some("p1"));
        assert_eq!(q.pop_next(), None);
    }

    #[test]
    fn priority_queue_drops_stale_items_on_scroll_and_bounds_prefetch() {
        let mut q = PriorityQueue::new(2);
        assert_eq!(q.push_visible("v1"), None);
        assert_eq!(q.push_prefetch("p1"), None);
        assert_eq!(q.push_prefetch("p2"), None);
        // Prefetch lane full: drops oldest prefetch item, leaving visible intact.
        assert_eq!(q.push_prefetch("p3"), Some("p1"));
        assert_eq!(q.len(), 3);

        let dropped = q.drop_stale_on_scroll();
        assert_eq!(dropped, vec!["v1", "p2", "p3"]);
        assert!(q.is_empty());
        assert!(q.visible_is_empty());
    }

    #[test]
    fn priority_queue_visible_overflow_drops_prefetch_before_visible() {
        let mut q = PriorityQueue::new(2);
        assert_eq!(q.push_prefetch("p1"), None);
        assert_eq!(q.push_visible("v1"), None);
        assert_eq!(q.push_visible("v2"), None);
        assert_eq!(q.push_visible("v3"), Some("p1"));
        assert_eq!(q.push_visible("v4"), Some("v1"));
        assert_eq!(q.pop_next(), Some("v2"));
        assert_eq!(q.pop_next(), Some("v3"));
        assert_eq!(q.pop_next(), Some("v4"));
    }

    #[test]
    fn notify_batcher_coalesces_bursts_and_flushes_on_empty_or_timeout() {
        let t0 = Instant::now();
        let mut b = NotifyBatcher::new(Duration::from_millis(16), 4);
        assert!(!b.on_complete(false, t0 + Duration::from_millis(2)));
        assert!(!b.on_complete(false, t0 + Duration::from_millis(4)));
        assert!(!b.on_complete(false, t0 + Duration::from_millis(6)));
        // 4th completion hits batch_count.
        assert!(b.on_complete(false, t0 + Duration::from_millis(8)));
        // Next completion after >= 16 ms hits min_interval.
        assert!(b.on_complete(false, t0 + Duration::from_millis(25)));
        // Queue becoming empty always flushes immediately.
        assert!(b.on_complete(true, t0 + Duration::from_millis(26)));
    }

    #[test]
    fn jumbo_corner_stub_detects_48px_icon_in_256px_slot() {
        let mut stub = vec![0u32; 256 * 256];
        for y in 0..48 {
            for x in 0..48 {
                stub[y * 256 + x] = 0xffff_8800;
            }
        }
        assert!(is_jumbo_corner_stub(&stub, 256, 256));

        let mut real = vec![0u32; 256 * 256];
        real[200 * 256 + 180] = 0xffff_8800;
        assert!(!is_jumbo_corner_stub(&real, 256, 256));

        let empty = vec![0u32; 256 * 256];
        assert!(!is_jumbo_corner_stub(&empty, 256, 256));

        let small = vec![0xffff_0000u32; 48 * 48];
        assert!(!is_jumbo_corner_stub(&small, 48, 48));
    }

    #[test]
    fn icon_mask_marks_opaque_and_transparent_pixels() {
        let mut bgra = vec![0x0011_2233, 0x0044_5566, 0x0077_8899, 0x00aa_bbcc];
        // Bits: 0 (opaque), 1 (transparent), 0 (opaque), 1 (transparent) => 0b0101_0000 = 0x50.
        apply_icon_mask(&mut bgra, 4, 1, &[0x50, 0x00], 2);
        assert_eq!(bgra, [0xff11_2233, 0, 0xff77_8899, 0]);
    }

    #[test]
    fn prewarm_waits_for_an_idle_queue_and_a_quiet_moment() {
        let quiet = Duration::from_millis(150);
        assert!(prewarm_may_run(0, Duration::from_millis(150), quiet));
        assert!(prewarm_may_run(0, Duration::from_secs(5), quiet));
        assert!(!prewarm_may_run(1, Duration::from_secs(5), quiet));
        assert!(!prewarm_may_run(0, Duration::from_millis(149), quiet));
        assert!(!prewarm_may_run(3, Duration::ZERO, quiet));
    }

    #[test]
    fn nearest_first_covers_every_index_once_and_leans_forward() {
        assert!(nearest_first(0, 5).is_empty());
        assert_eq!(nearest_first(1, 0), [0]);
        assert_eq!(nearest_first(7, 3), [3, 4, 5, 2, 6, 1, 0]);
        assert_eq!(nearest_first(5, 0), [0, 1, 2, 3, 4]);
        assert_eq!(nearest_first(4, 3), [3, 2, 1, 0]);
        // An anchor past the end clamps to the last item.
        assert_eq!(nearest_first(3, 99), [2, 1, 0]);
        for (len, anchor) in [(1000, 0), (1000, 500), (1000, 999), (37, 20)] {
            let mut order = nearest_first(len, anchor);
            assert_eq!(order.len(), len);
            order.sort_unstable();
            assert!(
                order.iter().copied().eq(0..len),
                "len {len} anchor {anchor}"
            );
        }
    }

    #[test]
    fn prewarm_budget_stops_on_items_or_bytes() {
        let mut budget = PrewarmBudget::default();
        assert!(!budget.exhausted());
        budget.spend(13_500);
        assert_eq!(budget.items, 1);
        assert!(!budget.exhausted());
        budget.spend(PREWARM_MAX_BYTES as usize);
        assert!(budget.exhausted());
        let items = PrewarmBudget {
            items: PREWARM_MAX_ITEMS,
            bytes: 0,
        };
        assert!(items.exhausted());
    }
}
