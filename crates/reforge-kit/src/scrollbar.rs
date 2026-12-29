//! Interactive dark-mode scrollbars: pure geometry, hit-testing, drag math, and Fluent painting.
//!
//! Draws nothing when content fits (`max_scroll <= 0`), preserving exact reference pixel parity.

/// Track thickness in pixels (width for vertical bars, height for horizontal bars). Measured from
/// stock Explorer on the real screen: 17 px, always drawn when the content overflows.
pub const TRACK_SIZE: i32 = 17;
/// Minimum draggable thumb length in pixels.
pub const MIN_THUMB_LEN: i32 = 17;
/// Thumb thickness at rest (a thin line).
pub const THUMB_REST_THICKNESS: i32 = 2;
/// Thumb thickness while the pointer is over the bar or the thumb is dragged.
pub const THUMB_HOVER_THICKNESS: i32 = 6;
/// Room at each end of the track for the arrow glyphs that show on hover.
pub const TRACK_PAD: i32 = 17;

// Colours measured from stock Explorer (dark, 100 percent): track `#171717`, thumb and arrows `#959595`.
#[cfg(windows)]
const TRACK_BG: u32 = 0x171717;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarId {
    ListV,
    ListH,
    NavV,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrackRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl TrackRect {
    pub fn contains(&self, px: i32, py: i32) -> bool {
        self.w > 0
            && self.h > 0
            && px >= self.x
            && px < self.x + self.w
            && py >= self.y
            && py < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThumbGeometry {
    pub track: TrackRect,
    pub thumb: TrackRect,
    pub orient: Orientation,
    pub track_start: i32,
    pub track_len: i32,
    pub thumb_len: i32,
    pub max_scroll: i32,
    pub viewport: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitPart {
    None,
    Thumb,
    TrackBefore,
    TrackAfter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarDrag {
    pub bar: BarId,
    pub orient: Orientation,
    pub grab_offset: i32,
    pub track_start: i32,
    pub track_len: i32,
    pub thumb_len: i32,
    pub max_scroll: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrollBarsState {
    pub hovered: Option<(BarId, HitPart)>,
    pub drag: Option<BarDrag>,
}

impl ScrollBarsState {
    pub fn cancel(&mut self) {
        self.drag = None;
    }

    pub fn hover_for(&self, id: BarId) -> HitPart {
        match self.hovered {
            Some((b, part)) if b == id => part,
            _ => HitPart::None,
        }
    }

    pub fn is_expanded(&self, id: BarId) -> bool {
        self.hover_for(id) != HitPart::None || self.drag.is_some_and(|d| d.bar == id)
    }

    pub fn is_dragging_bar(&self, id: BarId) -> bool {
        self.drag.is_some_and(|d| d.bar == id)
    }
}

/// Compute track rectangles for optional vertical and horizontal scrollbars in a pane.
/// Leaves a `TRACK_SIZE x TRACK_SIZE` corner free when both bars are visible.
pub fn compute_pane_tracks(
    pane_left: i32,
    pane_top: i32,
    pane_right: i32,
    pane_bottom: i32,
    has_v: bool,
    has_h: bool,
) -> (Option<TrackRect>, Option<TrackRect>) {
    let pw = (pane_right - pane_left).max(0);
    let ph = (pane_bottom - pane_top).max(0);
    let corner_w = if has_v { TRACK_SIZE } else { 0 };
    let corner_h = if has_h { TRACK_SIZE } else { 0 };

    let v = if has_v && pw >= TRACK_SIZE && ph > corner_h + 12 {
        Some(TrackRect {
            x: pane_right - TRACK_SIZE,
            y: pane_top,
            w: TRACK_SIZE,
            h: ph - corner_h,
        })
    } else {
        None
    };

    let h = if has_h && ph >= TRACK_SIZE && pw > corner_w + 12 {
        Some(TrackRect {
            x: pane_left,
            y: pane_bottom - TRACK_SIZE,
            w: pw - corner_w,
            h: TRACK_SIZE,
        })
    } else {
        None
    };

    (v, h)
}

/// Compute scrollbar thumb geometry. Returns `None` when `max_scroll <= 0` so nothing is drawn.
#[cfg_attr(not(test), allow(dead_code))]
pub fn compute_thumb(
    track: TrackRect,
    orient: Orientation,
    scroll: i32,
    max_scroll: i32,
    viewport: i32,
    expanded: bool,
) -> Option<ThumbGeometry> {
    compute_thumb_with(track, orient, scroll, max_scroll, viewport, expanded, None)
}

/// Like `compute_thumb`, with an optional `(viewport, content)` pair used only for the thumb's
/// length (stock sizes the thumb from slightly different numbers than it scrolls by; the position
/// and the drag math still use the real `max_scroll`).
pub fn compute_thumb_with(
    track: TrackRect,
    orient: Orientation,
    scroll: i32,
    max_scroll: i32,
    viewport: i32,
    expanded: bool,
    basis: Option<(i32, i32)>,
) -> Option<ThumbGeometry> {
    if max_scroll <= 0 || viewport <= 0 || track.w <= 0 || track.h <= 0 {
        return None;
    }
    let (track_start, track_len) = match orient {
        Orientation::Vertical => (track.y + TRACK_PAD, (track.h - 2 * TRACK_PAD).max(0)),
        Orientation::Horizontal => (track.x + TRACK_PAD, (track.w - 2 * TRACK_PAD).max(0)),
    };
    if track_len < 8 {
        return None;
    }
    // With a `basis` the length is sized for a track 2 px shorter than the one it moves on (that is
    // how stock's thumb behaves: 798 px of travel, lengths computed for 796).
    let (basis_view, basis_content, sizing_len) = match basis {
        Some((v, c)) => (v, c, track_len - 2),
        None => (viewport, viewport + max_scroll, track_len),
    };
    let min_t = MIN_THUMB_LEN.min(track_len);
    let thumb_len = ((sizing_len as i64 * basis_view as i64) / basis_content.max(1) as i64)
        .clamp(min_t as i64, track_len as i64) as i32;
    let travel = (track_len - thumb_len).max(0);
    let clamped_scroll = scroll.clamp(0, max_scroll);
    let pos = if travel == 0 {
        0
    } else {
        ((clamped_scroll as i64 * travel as i64 + max_scroll as i64 / 2) / max_scroll as i64)
            .clamp(0, travel as i64) as i32
    };
    let thick = if expanded {
        THUMB_HOVER_THICKNESS
    } else {
        THUMB_REST_THICKNESS
    };
    // The thumb is centred in the track: columns 8 and 9 of 17 at rest, 6 to 11 when expanded.
    let thumb = match orient {
        Orientation::Vertical => TrackRect {
            x: track.x + 9 - thick / 2,
            y: track_start + pos,
            w: thick,
            h: thumb_len,
        },
        Orientation::Horizontal => TrackRect {
            x: track_start + pos,
            y: track.y + 9 - thick / 2,
            w: thumb_len,
            h: thick,
        },
    };
    Some(ThumbGeometry {
        track,
        thumb,
        orient,
        track_start,
        track_len,
        thumb_len,
        max_scroll,
        viewport,
    })
}

/// Hit-test a point against a scrollbar track and thumb.
/// The thumb hit band spans the full track thickness so thin resting thumbs are easy to grab.
pub fn hit_test(geom: &ThumbGeometry, px: i32, py: i32) -> HitPart {
    if !geom.track.contains(px, py) {
        return HitPart::None;
    }
    match geom.orient {
        Orientation::Vertical => {
            if py < geom.thumb.y {
                HitPart::TrackBefore
            } else if py < geom.thumb.y + geom.thumb.h {
                HitPart::Thumb
            } else {
                HitPart::TrackAfter
            }
        }
        Orientation::Horizontal => {
            if px < geom.thumb.x {
                HitPart::TrackBefore
            } else if px < geom.thumb.x + geom.thumb.w {
                HitPart::Thumb
            } else {
                HitPart::TrackAfter
            }
        }
    }
}

/// Create drag state when the user presses down on the thumb.
pub fn begin_drag(bar: BarId, geom: &ThumbGeometry, px: i32, py: i32) -> BarDrag {
    let grab_offset = match geom.orient {
        Orientation::Vertical => py - geom.thumb.y,
        Orientation::Horizontal => px - geom.thumb.x,
    };
    BarDrag {
        bar,
        orient: geom.orient,
        grab_offset,
        track_start: geom.track_start,
        track_len: geom.track_len,
        thumb_len: geom.thumb_len,
        max_scroll: geom.max_scroll,
    }
}

/// Convert a pointer coordinate during a thumb drag into a clamped scroll offset.
pub fn scroll_for_drag(drag: BarDrag, px: i32, py: i32) -> i32 {
    let travel = drag.track_len - drag.thumb_len;
    if travel <= 0 || drag.max_scroll <= 0 {
        return 0;
    }
    let pointer = match drag.orient {
        Orientation::Vertical => py,
        Orientation::Horizontal => px,
    };
    let pos = (pointer - drag.grab_offset - drag.track_start).clamp(0, travel);
    ((pos as i64 * drag.max_scroll as i64 + travel as i64 / 2) / travel as i64)
        .clamp(0, drag.max_scroll as i64) as i32
}

/// Compute the next scroll offset for a track click (page up / page down).
pub fn page_scroll(scroll: i32, max_scroll: i32, viewport: i32, step_back: bool) -> i32 {
    if max_scroll <= 0 {
        return 0;
    }
    let page = (viewport - 28).max(28);
    if step_back {
        (scroll - page).clamp(0, max_scroll)
    } else {
        (scroll + page).clamp(0, max_scroll)
    }
}

/// Top cap rows of the expanded thumb (columns 1 to 4, then 0 to 5, then 0 to 5), measured.
#[cfg(windows)]
const HOVER_CAP: [&[(i32, u8)]; 3] = [
    &[(1, 86), (2, 141), (3, 141), (4, 94)],
    &[(0, 94), (1, 149), (2, 149), (3, 149), (4, 149), (5, 85)],
    &[(0, 141), (1, 149), (2, 149), (3, 149), (4, 149), (5, 141)],
];

/// Bottom cap rows of the expanded thumb, counted from its last row (measured; not an exact mirror).
#[cfg(windows)]
const HOVER_CAP_END: [&[(i32, u8)]; 3] = [
    &[(1, 93), (2, 141), (3, 141), (4, 85)],
    &[(0, 86), (1, 149), (2, 149), (3, 149), (4, 149), (5, 93)],
    &[(0, 141), (1, 149), (2, 149), (3, 149), (4, 149), (5, 141)],
];

/// Left and right cap rows of the expanded thumb of a horizontal bar (measured; each differs by a
/// few levels from the vertical bar's caps).
#[cfg(windows)]
const HOVER_CAP_H: [&[(i32, u8)]; 3] = [
    &[(1, 94), (2, 141), (3, 141), (4, 86)],
    &[(0, 86), (1, 149), (2, 149), (3, 149), (4, 149), (5, 93)],
    &[(0, 141), (1, 149), (2, 149), (3, 149), (4, 149), (5, 141)],
];
#[cfg(windows)]
const HOVER_CAP_H_END: [&[(i32, u8)]; 3] = [
    &[(1, 85), (2, 141), (3, 141), (4, 93)],
    &[(0, 94), (1, 149), (2, 149), (3, 149), (4, 149), (5, 85)],
    &[(0, 141), (1, 149), (2, 149), (3, 149), (4, 149), (5, 141)],
];

/// The arrow shown at the start of an expanded bar, 6 rows: `(first column, grey values)`.
#[cfg(windows)]
const ARROW_START: [(i32, &[u8]); 6] = [
    (7, &[47, 134, 134, 47]),
    (6, &[27, 129, 149, 149, 129, 27]),
    (6, &[92, 149, 149, 149, 149, 92]),
    (5, &[54, 149, 149, 149, 149, 149, 149, 54]),
    (5, &[133, 149, 149, 149, 149, 149, 149, 133]),
    (5, &[127, 149, 149, 149, 149, 149, 149, 128]),
];

/// The arrow at the end of an expanded bar (the start arrow turned over, with its own last row).
#[cfg(windows)]
const ARROW_END: [(i32, &[u8]); 6] = [
    (5, &[127, 149, 149, 149, 149, 149, 149, 128]),
    (5, &[133, 149, 149, 149, 149, 149, 149, 133]),
    (5, &[54, 149, 149, 149, 149, 149, 149, 54]),
    (6, &[92, 149, 149, 149, 149, 92]),
    (6, &[27, 129, 149, 149, 129, 27]),
    (7, &[47, 136, 137, 47]),
];

/// Paint the scrollbar like stock: the track, the thumb (a 2 px line at rest, 6 px with arrows
/// while the pointer is over the bar). Horizontal bars use the same pixels turned by 90 degrees.
#[cfg(windows)]
pub fn paint_scrollbar(
    canvas: &mut reforge_ui::Canvas,
    geom: &ThumbGeometry,
    hover: HitPart,
    dragging: bool,
) {
    let expanded = hover != HitPart::None || dragging;
    let (tr, t) = (geom.track, geom.thumb);
    canvas.fill_rect(tr.x, tr.y, tr.w, tr.h, TRACK_BG);
    let vertical = geom.orient == Orientation::Vertical;
    let grey = |g: u8| u32::from(g) * 0x0001_0101;
    // `a` runs across the bar (thickness), `b` along it; the bar's own origin is `(ox, oy)`.
    let put = |canvas: &mut reforge_ui::Canvas, ox: i32, oy: i32, a: i32, b: i32, g: u8| {
        let (x, y) = if vertical {
            (ox + a, oy + b)
        } else {
            (ox + b, oy + a)
        };
        canvas.fill_rect(x, y, 1, 1, grey(g));
    };
    let len = if vertical { t.h } else { t.w };
    let (ox, oy) = (t.x, t.y);
    if expanded {
        for b in 0..len {
            let from_end = len - 1 - b;
            let cap = b.min(from_end);
            if cap < 3 {
                let table = match (vertical, b <= from_end) {
                    (true, true) => &HOVER_CAP,
                    (true, false) => &HOVER_CAP_END,
                    (false, true) => &HOVER_CAP_H,
                    (false, false) => &HOVER_CAP_H_END,
                };
                for &(a, g) in table[cap as usize] {
                    put(canvas, ox, oy, a, b, g);
                }
            } else {
                for a in 0..THUMB_HOVER_THICKNESS {
                    put(canvas, ox, oy, a, b, 149);
                }
            }
        }
        // Arrows in the 17 px zones at both ends of the track.
        let (tx, ty) = (tr.x, tr.y);
        let end = if vertical { tr.h } else { tr.w } - TRACK_PAD;
        // The start arrow is 6 px into the zone on a vertical bar and 5 px on a horizontal one.
        let start_off = if vertical { 6 } else { 5 };
        for (rows, start_b) in [(&ARROW_START, start_off), (&ARROW_END, end + 6)] {
            for (row, &(first, greys)) in rows.iter().enumerate() {
                for (i, &g) in greys.iter().enumerate() {
                    put(canvas, tx, ty, first + i as i32, start_b + row as i32, g);
                }
            }
        }
    } else {
        for b in 0..len {
            let g = if b == 0 || b == len - 1 { 133 } else { 149 };
            for a in 0..THUMB_REST_THICKNESS {
                put(canvas, ox, oy, a, b, g);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_thumb_when_content_fits() {
        let track = TrackRect {
            x: 1898,
            y: 166,
            w: TRACK_SIZE,
            h: 880,
        };
        assert_eq!(
            compute_thumb(track, Orientation::Vertical, 0, 0, 880, false),
            None
        );
        assert_eq!(
            compute_thumb(track, Orientation::Vertical, 0, -10, 880, false),
            None
        );
    }

    #[test]
    fn thumb_scales_with_viewport_and_enforces_min_length() {
        let track = TrackRect {
            x: 1898,
            y: 100,
            w: TRACK_SIZE,
            h: 400 + 2 * TRACK_PAD,
        };
        // Viewport = 400, max_scroll = 400 -> content = 800 -> 50 percent of 400 px track = 200 px.
        let g = compute_thumb(track, Orientation::Vertical, 0, 400, 400, false).unwrap();
        assert_eq!(g.track_len, 400);
        assert_eq!(g.thumb_len, 200);
        assert_eq!(g.thumb.y, 100 + TRACK_PAD);
        assert_eq!(g.thumb.w, THUMB_REST_THICKNESS);
        // Centred in the 17 px track: columns 8 and 9 at rest, 6 to 11 expanded (measured on stock).
        assert_eq!(g.thumb.x, 1898 + 8);

        // At max scroll, thumb bottom aligns with track end.
        let g_end = compute_thumb(track, Orientation::Vertical, 400, 400, 400, true).unwrap();
        assert_eq!(g_end.thumb.y + g_end.thumb.h, 100 + TRACK_PAD + 400);
        assert_eq!(g_end.thumb.w, THUMB_HOVER_THICKNESS);
        assert_eq!(g_end.thumb.x, 1898 + 6);

        // Huge overflow clamps to MIN_THUMB_LEN.
        let g_huge = compute_thumb(track, Orientation::Vertical, 0, 100_000, 400, false).unwrap();
        assert_eq!(g_huge.thumb_len, MIN_THUMB_LEN);
    }

    #[test]
    fn hit_test_and_drag_math_round_trip() {
        let track = TrackRect {
            x: 500,
            y: 100,
            w: TRACK_SIZE,
            h: 400 + 2 * TRACK_PAD,
        };
        let g = compute_thumb(track, Orientation::Vertical, 200, 400, 400, false).unwrap();
        // Midpoint: track_start = 117, thumb_len = 200, travel = 200, scroll 200/400 -> pos = 100 -> y = 217..417.
        assert_eq!(g.thumb.y, 217);
        assert_eq!(hit_test(&g, 499, 250), HitPart::None);
        assert_eq!(hit_test(&g, 502, 150), HitPart::TrackBefore);
        // Clicking on left side of track inside thumb y-span hits Thumb even when resting thumb is thin.
        assert_eq!(hit_test(&g, 501, 250), HitPart::Thumb);
        assert_eq!(hit_test(&g, 505, 450), HitPart::TrackAfter);

        let drag = begin_drag(BarId::ListV, &g, 505, 252);
        assert_eq!(drag.grab_offset, 35);
        assert_eq!(scroll_for_drag(drag, 505, 252), 200);
        assert_eq!(scroll_for_drag(drag, 505, 152), 0);
        assert_eq!(scroll_for_drag(drag, 505, 0), 0);
        assert_eq!(scroll_for_drag(drag, 505, 352), 400);
        assert_eq!(scroll_for_drag(drag, 505, 999), 400);
    }

    #[test]
    fn horizontal_scrollbar_and_dual_tracks() {
        let (v, h) = compute_pane_tracks(277, 166, 1277, 766, true, true);
        let v = v.unwrap();
        let h = h.unwrap();
        assert_eq!(v.x, 1277 - TRACK_SIZE);
        assert_eq!(v.h, 600 - TRACK_SIZE);
        assert_eq!(h.y, 766 - TRACK_SIZE);
        assert_eq!(h.w, 1000 - TRACK_SIZE);

        let g = compute_thumb(h, Orientation::Horizontal, 100, 500, 500, true).unwrap();
        assert_eq!(hit_test(&g, g.thumb.x + 2, h.y + 1), HitPart::Thumb);
        let drag = begin_drag(BarId::ListH, &g, g.thumb.x + 5, h.y + 4);
        assert_eq!(scroll_for_drag(drag, g.thumb.x + 5, h.y + 4), 100);
    }

    #[test]
    fn page_scroll_clamps_bounds() {
        assert_eq!(page_scroll(0, 1000, 300, false), 272);
        assert_eq!(page_scroll(900, 1000, 300, false), 1000);
        assert_eq!(page_scroll(100, 1000, 300, true), 0);
        assert_eq!(page_scroll(500, 1000, 300, true), 228);
    }

    #[test]
    fn no_em_dash_in_source() {
        assert!(!include_str!("scrollbar.rs").contains('\u{2014}'));
    }
}
