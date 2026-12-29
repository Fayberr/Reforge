//! Zero-allocation, idle-free hover animation engine for Windows 11 dark-mode feedback.
//!
//! Generic over any `Copy + Eq` target identifier so every Reforge program can drive smooth
//! Fluent hover fades with partial dirty-rect repaints and zero idle CPU.

#[cfg_attr(not(windows), allow(unused_imports))]
pub use crate::color::{DirtyRect, blend_rgb};
#[cfg(windows)]
pub use crate::draw;

/// Maximum concurrent fading elements tracked inline without heap allocation.
pub const MAX_SLOTS: usize = 12;

/// Fluent-style snappy fade-in duration in milliseconds.
pub const FADE_IN_MS: f32 = 75.0;

/// Smooth fade-out duration in milliseconds.
pub const FADE_OUT_MS: f32 = 120.0;

/// Hover fills measured from stock Explorer on the real screen (dark theme, 2026-12-19). Each is
/// the colour the element settles at, blended in over the element's resting background.
pub const ROW_HOVER: u32 = 0x4d4d4d;
pub const HEADER_HOVER: u32 = 0x434343;
pub const NAV_ROW_HOVER: u32 = 0x4d4d4d;
pub const NAV_BUTTON_HOVER: u32 = 0x2c2c2c;
pub const CMD_BUTTON_HOVER: u32 = 0x272727;
/// Hover of the new-tab button and of the minimize and maximize buttons on the tab strip.
pub const STRIP_BUTTON_HOVER: u32 = 0x181818;

/// Ease-out cubic curve: `1 - (1 - t)^3`, clamped to `[0.0, 1.0]`.
#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    1.0 - inv * inv * inv
}

/// Union of an optional dirty rectangle with `b`, ignoring empty rectangles.
#[inline]
pub fn union_rect(a: Option<DirtyRect>, b: DirtyRect) -> Option<DirtyRect> {
    if b.2 <= b.0 || b.3 <= b.1 {
        return a;
    }
    Some(match a {
        None => b,
        Some(r) => (r.0.min(b.0), r.1.min(b.1), r.2.max(b.2), r.3.max(b.3)),
    })
}

/// True when two half-open rectangles `(x0, y0, x1, y1)` have non-empty overlap.
#[inline]
pub fn rects_intersect(a: DirtyRect, b: DirtyRect) -> bool {
    a.0 < b.2 && a.2 > b.0 && a.1 < b.3 && a.3 > b.1
}

/// Intersection of `r` with `bounds`, or `None` if empty.
#[inline]
pub fn intersect_rect(r: DirtyRect, bounds: DirtyRect) -> Option<DirtyRect> {
    let x0 = r.0.max(bounds.0);
    let y0 = r.1.max(bounds.1);
    let x1 = r.2.min(bounds.2);
    let y1 = r.3.min(bounds.3);
    (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
}

#[derive(Clone, Copy, Debug)]
struct FadeSlot<T: Copy + Eq> {
    target: Option<T>,
    rect: DirtyRect,
    start_alpha: f32,
    target_alpha: f32,
    alpha: f32,
    elapsed_ms: f32,
    duration_ms: f32,
}

impl<T: Copy + Eq> FadeSlot<T> {
    const EMPTY: Self = Self {
        target: None,
        rect: (0, 0, 0, 0),
        start_alpha: 0.0,
        target_alpha: 0.0,
        alpha: 0.0,
        elapsed_ms: 0.0,
        duration_ms: 0.0,
    };

    #[inline]
    fn is_animating(&self) -> bool {
        self.target.is_some()
            && (self.elapsed_ms < self.duration_ms || (self.alpha - self.target_alpha).abs() > 1e-4)
    }
}

/// Outcome of updating the current hover target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetResult {
    /// True only when the active target actually changed.
    pub changed: bool,
    /// Bounding rect that needs repainting immediately (e.g. from slot eviction or instant clear).
    pub dirty: Option<DirtyRect>,
    /// True when at least one slot is actively transitioning and the 60 Hz timer must run.
    pub needs_timer: bool,
}

/// Outcome of advancing all active hover transitions by `dt_ms`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickResult {
    /// Union of dirty rectangles for all slots whose alpha changed during this tick.
    pub dirty: Option<DirtyRect>,
    /// True while transitions remain in flight; false means the timer MUST be killed.
    pub keep_running: bool,
}

/// Fixed-size, zero-allocation hover transition state machine.
#[derive(Clone, Debug)]
pub struct HoverEngine<T: Copy + Eq> {
    current: Option<T>,
    slots: [FadeSlot<T>; MAX_SLOTS],
    active_count: usize,
}

impl<T: Copy + Eq> Default for HoverEngine<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy + Eq> HoverEngine<T> {
    pub const fn new() -> Self {
        Self {
            current: None,
            slots: [FadeSlot::EMPTY; MAX_SLOTS],
            active_count: 0,
        }
    }

    #[inline]
    pub fn current(&self) -> Option<T> {
        self.current
    }

    /// True if any element currently has an active or fading hover slot.
    #[inline]
    pub fn is_active(&self) -> bool {
        self.active_count > 0
    }

    /// Number of occupied fade slots (0 when completely idle).
    #[inline]
    pub fn active_slot_count(&self) -> usize {
        self.active_count
    }

    /// True if any slot is still transitioning and requires the animation timer.
    #[inline]
    pub fn needs_timer(&self) -> bool {
        if self.active_count == 0 {
            return false;
        }
        self.slots.iter().any(FadeSlot::is_animating)
    }

    /// Current eased hover alpha in `[0.0, 1.0]` for `target`.
    /// Fast path returns `0.0` immediately when no slots are active.
    #[inline]
    pub fn alpha_for(&self, target: T) -> f32 {
        if self.active_count == 0 {
            return 0.0;
        }
        for slot in &self.slots {
            if slot.target == Some(target) {
                return slot.alpha;
            }
        }
        0.0
    }

    /// Update the hovered target and its bounding rect.
    /// Moving within the same target returns `changed = false` with zero repaints or timer work.
    pub fn set_target(&mut self, next: Option<(T, DirtyRect)>) -> SetResult {
        let next_target = next.map(|(t, _)| t);
        if next_target == self.current {
            return SetResult {
                changed: false,
                dirty: None,
                needs_timer: self.needs_timer(),
            };
        }

        let mut dirty: Option<DirtyRect> = None;

        // Begin smooth fade-out on the previous target.
        if let Some(prev) = self.current
            && let Some(idx) = self.find_slot(prev)
        {
            let cur_alpha = self.slots[idx].alpha;
            if cur_alpha <= 1e-4 {
                self.slots[idx] = FadeSlot::EMPTY;
                self.active_count -= 1;
            } else {
                self.slots[idx].start_alpha = cur_alpha;
                self.slots[idx].target_alpha = 0.0;
                self.slots[idx].elapsed_ms = 0.0;
                self.slots[idx].duration_ms = (FADE_OUT_MS * cur_alpha).max(40.0);
            }
        }

        // Begin smooth fade-in on the new target.
        if let Some((target, rect)) = next {
            if let Some(idx) = self.find_slot(target) {
                let cur_alpha = self.slots[idx].alpha;
                let old_rect = self.slots[idx].rect;
                if old_rect != rect && cur_alpha > 0.0 {
                    dirty = union_rect(dirty, old_rect);
                }
                self.slots[idx].rect = rect;
                self.slots[idx].start_alpha = cur_alpha;
                self.slots[idx].target_alpha = 1.0;
                self.slots[idx].elapsed_ms = 0.0;
                self.slots[idx].duration_ms = (FADE_IN_MS * (1.0 - cur_alpha)).max(1.0);
            } else {
                let (idx, evicted) = self.alloc_slot(next_target);
                if let Some(evicted_rect) = evicted {
                    dirty = union_rect(dirty, evicted_rect);
                }
                self.slots[idx] = FadeSlot {
                    target: Some(target),
                    rect,
                    start_alpha: 0.0,
                    target_alpha: 1.0,
                    alpha: 0.0,
                    elapsed_ms: 0.0,
                    duration_ms: FADE_IN_MS,
                };
            }
        }

        self.current = next_target;
        SetResult {
            changed: true,
            dirty,
            needs_timer: self.needs_timer(),
        }
    }

    /// Clear hover only if the current target matches `predicate` (used to separate
    /// client `WM_MOUSELEAVE` from non-client `WM_NCMOUSELEAVE`).
    pub fn leave_if(&mut self, predicate: impl FnOnce(T) -> bool) -> SetResult {
        if let Some(cur) = self.current
            && predicate(cur)
        {
            return self.set_target(None);
        }
        SetResult {
            changed: false,
            dirty: None,
            needs_timer: self.needs_timer(),
        }
    }

    /// Advance all animating slots by `dt_ms` milliseconds.
    /// Zero heap allocations; frees slots that finish fading out to `0.0`.
    pub fn tick(&mut self, dt_ms: f32) -> TickResult {
        if self.active_count == 0 || dt_ms <= 0.0 {
            return TickResult {
                dirty: None,
                keep_running: self.needs_timer(),
            };
        }

        let mut dirty: Option<DirtyRect> = None;
        let mut any_animating = false;

        for slot in &mut self.slots {
            if slot.target.is_none() {
                continue;
            }
            if !slot.is_animating() {
                if slot.target_alpha == 0.0 && slot.alpha <= 1e-4 {
                    *slot = FadeSlot::EMPTY;
                    self.active_count -= 1;
                }
                continue;
            }

            slot.elapsed_ms = (slot.elapsed_ms + dt_ms).min(slot.duration_ms);
            let t = if slot.duration_ms > 0.0 {
                (slot.elapsed_ms / slot.duration_ms).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let new_alpha = if t >= 1.0 {
                slot.target_alpha
            } else {
                let eased = ease_out_cubic(t);
                (slot.start_alpha + (slot.target_alpha - slot.start_alpha) * eased).clamp(0.0, 1.0)
            };

            if (new_alpha - slot.alpha).abs() > 1e-5 || t >= 1.0 {
                slot.alpha = new_alpha;
                dirty = union_rect(dirty, slot.rect);
            }

            if t >= 1.0 {
                slot.alpha = slot.target_alpha;
                if slot.target_alpha == 0.0 {
                    *slot = FadeSlot::EMPTY;
                    self.active_count -= 1;
                }
            } else {
                any_animating = true;
            }
        }

        TickResult {
            dirty,
            keep_running: any_animating,
        }
    }

    /// Immediately drop all hover state (e.g. on scroll, navigation, resize, tab switch).
    /// Returns the union of dirty rects of any slots that were visibly lit.
    pub fn clear(&mut self) -> Option<DirtyRect> {
        let mut dirty = None;
        if self.active_count > 0 {
            for slot in &mut self.slots {
                if slot.target.is_some() {
                    if slot.alpha > 0.0 {
                        dirty = union_rect(dirty, slot.rect);
                    }
                    *slot = FadeSlot::EMPTY;
                }
            }
            self.active_count = 0;
        }
        self.current = None;
        dirty
    }

    fn find_slot(&self, target: T) -> Option<usize> {
        self.slots.iter().position(|s| s.target == Some(target))
    }

    /// Find an empty slot, or evict the dimmest fading-out slot when all `MAX_SLOTS` are full.
    fn alloc_slot(&mut self, protect: Option<T>) -> (usize, Option<DirtyRect>) {
        if let Some(idx) = self.slots.iter().position(|s| s.target.is_none()) {
            self.active_count += 1;
            return (idx, None);
        }
        // Evict the lowest-alpha slot (preferring fading-out slots, never the protected target).
        let mut best_idx = 0usize;
        let mut best_score = f32::INFINITY;
        for (i, slot) in self.slots.iter().enumerate() {
            if slot.target == protect {
                continue;
            }
            let penalty = if slot.target_alpha > 0.0 { 2.0 } else { 0.0 };
            let score = slot.alpha + penalty;
            if score < best_score {
                best_score = score;
                best_idx = i;
            }
        }
        let evicted = (self.slots[best_idx].alpha > 0.0).then_some(self.slots[best_idx].rect);
        (best_idx, evicted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Target {
        Row(usize),
        Caption,
    }

    #[test]
    fn generic_fade_in_and_out_settle_to_idle() {
        let mut engine = HoverEngine::<Target>::new();
        let rect = (10, 20, 200, 48);
        assert!(!engine.is_active());

        let set = engine.set_target(Some((Target::Row(0), rect)));
        assert!(set.changed);
        assert!(set.needs_timer);

        let mid = engine.tick(FADE_IN_MS * 0.5);
        assert_eq!(mid.dirty, Some(rect));
        assert!(mid.keep_running);
        assert!((engine.alpha_for(Target::Row(0)) - 0.875).abs() < 1e-4);

        let done = engine.tick(FADE_IN_MS * 0.5);
        assert!(!done.keep_running);
        assert_eq!(engine.alpha_for(Target::Row(0)), 1.0);

        engine.set_target(None);
        let out = engine.tick(FADE_OUT_MS);
        assert!(!out.keep_running);
        assert!(!engine.is_active());
        assert_eq!(engine.active_slot_count(), 0);
    }

    #[test]
    fn leave_if_respects_predicate() {
        let mut engine = HoverEngine::<Target>::new();
        engine.set_target(Some((Target::Caption, (0, 0, 40, 30))));
        engine.tick(FADE_IN_MS);

        assert!(!engine.leave_if(|t| !matches!(t, Target::Caption)).changed);
        assert_eq!(engine.alpha_for(Target::Caption), 1.0);

        let left = engine.leave_if(|t| matches!(t, Target::Caption));
        assert!(left.changed);
        assert!(left.needs_timer);
    }

    #[test]
    fn eviction_caps_slots_and_reports_dirty() {
        let mut engine = HoverEngine::<usize>::new();
        let mut saw_dirty = false;
        for i in 0..20 {
            let res = engine.set_target(Some((i, (0, i as i32 * 20, 100, (i as i32 + 1) * 20))));
            if i >= MAX_SLOTS && res.dirty.is_some() {
                saw_dirty = true;
            }
            engine.tick(2.0);
            assert!(engine.active_slot_count() <= MAX_SLOTS);
        }
        assert!(saw_dirty);
        assert_eq!(engine.current(), Some(19));
    }
}
