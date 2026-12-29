//! Explorer-style selection interactions: rubber-band marquee and type-ahead jump.

use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

#[cfg(windows)]
use reforge_ui::Canvas;

pub const TYPE_AHEAD_TIMEOUT: Duration = Duration::from_millis(1000);
const RUBBER_BAND_THRESHOLD: i32 = 4;
const EDGE_SCROLL_ZONE: i32 = 24;

/// Incremental prefix jump on printable key presses, with a 1-second reset timeout.
#[derive(Default, Debug)]
pub struct TypeAhead {
    query: String,
    last_input: Option<Instant>,
}

impl TypeAhead {
    pub fn reset(&mut self) {
        self.query.clear();
        self.last_input = None;
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// True if a type-ahead query is active (non-empty and not timed out at `now`).
    pub fn is_active(&self, now: Instant) -> bool {
        !self.query.is_empty()
            && self
                .last_input
                .is_some_and(|t| now.duration_since(t) <= TYPE_AHEAD_TIMEOUT)
    }

    /// Process a typed character `ch` at `now` and return the matching item index, if any.
    pub fn push_char(
        &mut self,
        ch: char,
        now: Instant,
        len: usize,
        focus: Option<usize>,
        mut name_at: impl FnMut(usize) -> String,
    ) -> Option<usize> {
        if ch.is_control() {
            return None;
        }
        if self
            .last_input
            .is_none_or(|t| now.duration_since(t) > TYPE_AHEAD_TIMEOUT)
        {
            self.query.clear();
        }
        self.last_input = Some(now);
        for lc in ch.to_lowercase() {
            self.query.push(lc);
        }
        if len == 0 || self.query.is_empty() {
            return None;
        }

        let char_count = self.query.chars().count();
        if char_count == 1 {
            let start = focus.map_or(0, |f| (f + 1) % len);
            return find_prefix(len, start, &self.query, &mut name_at);
        }

        // Multi-character prefix: match starting from current focus first so typing stays on the
        // matching item while refining the prefix.
        let start = focus.unwrap_or(0) % len;
        if let Some(hit) = find_prefix(len, start, &self.query, &mut name_at) {
            return Some(hit);
        }

        // Repeated identical key (e.g. "pp") cycles items starting with that single character when
        // no item starts with "pp".
        let mut chars = self.query.chars();
        if let Some(first) = chars.next()
            && chars.all(|c| c == first)
        {
            let mut single = String::new();
            single.push(first);
            let cycle_start = focus.map_or(0, |f| (f + 1) % len);
            return find_prefix(len, cycle_start, &single, &mut name_at);
        }

        None
    }
}

fn find_prefix(
    len: usize,
    start: usize,
    needle_lower: &str,
    name_at: &mut impl FnMut(usize) -> String,
) -> Option<usize> {
    for offset in 0..len {
        let i = (start + offset) % len;
        let name = name_at(i).to_lowercase();
        if name.starts_with(needle_lower) {
            return Some(i);
        }
    }
    None
}

/// Document-space rubber-band rectangle drag state.
#[derive(Default, Debug)]
pub struct RubberBand {
    active: bool,
    dragging: bool,
    anchor_doc: (i32, i32),
    current_doc: (i32, i32),
    last_pointer: (i32, i32),
    ctrl: bool,
    pre_rows: BTreeSet<usize>,
}

impl RubberBand {
    pub fn is_pressed(&self) -> bool {
        self.active
    }

    pub fn is_dragging(&self) -> bool {
        self.active && self.dragging
    }

    pub fn last_pointer(&self) -> (i32, i32) {
        self.last_pointer
    }

    pub fn pre_rows(&self) -> &BTreeSet<usize> {
        &self.pre_rows
    }

    pub fn begin(
        &mut self,
        rx: i32,
        ry: i32,
        scroll: (i32, i32),
        ctrl: bool,
        existing_rows: &BTreeSet<usize>,
    ) {
        let doc = (rx + scroll.0, ry + scroll.1);
        self.active = true;
        self.dragging = false;
        self.anchor_doc = doc;
        self.current_doc = doc;
        self.last_pointer = (rx, ry);
        self.ctrl = ctrl;
        self.pre_rows = if ctrl {
            existing_rows.clone()
        } else {
            BTreeSet::new()
        };
    }

    pub fn update_pointer(&mut self, rx: i32, ry: i32, scroll: (i32, i32)) -> bool {
        if !self.active {
            return false;
        }
        self.last_pointer = (rx, ry);
        let doc = (rx + scroll.0, ry + scroll.1);
        let changed = self.current_doc != doc;
        self.current_doc = doc;
        if !self.dragging
            && ((doc.0 - self.anchor_doc.0).abs() >= RUBBER_BAND_THRESHOLD
                || (doc.1 - self.anchor_doc.1).abs() >= RUBBER_BAND_THRESHOLD)
        {
            self.dragging = true;
            return true;
        }
        self.dragging && changed
    }

    /// Document-space rectangle `(x0, y0, x1, y1)` with `x0 <= x1` and `y0 <= y1`.
    pub fn doc_rect(&self) -> (i32, i32, i32, i32) {
        (
            self.anchor_doc.0.min(self.current_doc.0),
            self.anchor_doc.1.min(self.current_doc.1),
            self.anchor_doc.0.max(self.current_doc.0),
            self.anchor_doc.1.max(self.current_doc.1),
        )
    }

    /// Screen-space rectangle for painting, clipped to `clip`.
    pub fn screen_rect(
        &self,
        scroll: (i32, i32),
        clip: (i32, i32, i32, i32),
    ) -> Option<(i32, i32, i32, i32)> {
        if !self.is_dragging() {
            return None;
        }
        let d = self.doc_rect();
        let sx0 = (d.0 - scroll.0).max(clip.0);
        let sy0 = (d.1 - scroll.1).max(clip.1);
        let sx1 = (d.2 - scroll.0).min(clip.2);
        let sy1 = (d.3 - scroll.1).min(clip.3);
        (sx0 < sx1 && sy0 < sy1).then_some((sx0, sy0, sx1, sy1))
    }

    pub fn finish(&mut self) -> Option<bool> {
        if !self.active {
            return None;
        }
        let was_dragging = self.dragging;
        self.cancel();
        Some(was_dragging)
    }

    pub fn cancel(&mut self) {
        self.active = false;
        self.dragging = false;
        self.pre_rows.clear();
    }
}

/// Auto-scroll step in pixels when pointer is near or outside `pane` edges.
pub fn edge_scroll_delta(rx: i32, ry: i32, pane: (i32, i32, i32, i32), horizontal: bool) -> i32 {
    let (pos, lo, hi) = if horizontal {
        (rx, pane.0, pane.2)
    } else {
        (ry, pane.1, pane.3)
    };
    if pos < lo + EDGE_SCROLL_ZONE {
        let dist = (lo + EDGE_SCROLL_ZONE - pos).clamp(1, 48);
        -(8 + dist / 2)
    } else if pos > hi - EDGE_SCROLL_ZONE {
        let dist = (pos - (hi - EDGE_SCROLL_ZONE)).clamp(1, 48);
        8 + dist / 2
    } else {
        0
    }
}

/// Paint the translucent selection marquee over the canvas.
#[cfg(windows)]
pub fn paint_marquee(canvas: &mut Canvas, rect: (i32, i32, i32, i32), origin_x: i32) {
    let origin_y = -canvas.origin().1;
    let (x0, y0, x1, y1) = (
        (rect.0 - origin_x).max(0),
        (rect.1 - origin_y).max(0),
        (rect.2 - origin_x).min(canvas.width),
        (rect.3 - origin_y).min(canvas.height),
    );
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    // Translucent #0078D4 fill (alpha ~ 68/255) over current canvas pixels.
    let stride = canvas.width as usize;
    let pixels = canvas.pixels_mut();
    let (fr, fg, fb) = (0x00u32, 0x78u32, 0xd4u32);
    let alpha = 68u32;
    let inv = 255 - alpha;
    for y in y0..y1 {
        let row = &mut pixels[y as usize * stride + x0 as usize..y as usize * stride + x1 as usize];
        for p in row {
            let r = ((*p >> 16) & 0xff) * inv + fr * alpha;
            let g = ((*p >> 8) & 0xff) * inv + fg * alpha;
            let b = (*p & 0xff) * inv + fb * alpha;
            *p = ((r >> 8) << 16) | ((g >> 8) << 8) | (b >> 8);
        }
    }
    // 1 px border in reference coordinates (Canvas has origin -CONTENT_X).
    canvas.stroke_rect(rect.0, rect.1, rect.2 - rect.0, rect.3 - rect.1, 0x3399ff);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_ahead_prefix_cycle_and_timeout() {
        let items = ["alpha", "beta", "gamma", "guava", "pineapple"];
        let name_at = |i: usize| items[i].to_string();
        let mut ta = TypeAhead::default();
        let t0 = Instant::now();

        assert_eq!(ta.push_char('g', t0, items.len(), None, name_at), Some(2));
        assert_eq!(
            ta.push_char(
                'u',
                t0 + Duration::from_millis(200),
                items.len(),
                Some(2),
                name_at
            ),
            Some(3)
        );
        assert_eq!(ta.query(), "gu");

        // After timeout (> 1s), buffer resets and single-char cycles from current focus.
        let t2 = t0 + Duration::from_millis(1300);
        assert_eq!(
            ta.push_char('g', t2, items.len(), Some(2), name_at),
            Some(3)
        );
        assert_eq!(
            ta.push_char(
                'g',
                t2 + Duration::from_millis(100),
                items.len(),
                Some(3),
                name_at
            ),
            Some(2)
        );
    }

    #[test]
    fn rubber_band_tracks_document_coords_across_scroll() {
        let mut rb = RubberBand::default();
        let existing: BTreeSet<usize> = [1].into();
        rb.begin(400, 200, (0, 0), true, &existing);
        assert!(!rb.is_dragging());
        assert!(rb.update_pointer(420, 260, (0, 56)));
        assert!(rb.is_dragging());
        assert_eq!(rb.doc_rect(), (400, 200, 420, 316));
        assert_eq!(rb.pre_rows(), &existing);
    }

    #[test]
    fn edge_scroll_triggers_near_top_and_bottom() {
        let pane = (277, 166, 1200, 800);
        assert!(edge_scroll_delta(400, 170, pane, false) < 0);
        assert_eq!(edge_scroll_delta(400, 400, pane, false), 0);
        assert!(edge_scroll_delta(400, 795, pane, false) > 0);
    }
}
