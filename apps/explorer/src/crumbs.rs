//! Which breadcrumbs the address bar shows and where, measured from stock Explorer
//! (docs/experiments/breadcrumb-parity.md). Pure arithmetic, no Windows calls.
//!
//! All coordinates are reference coordinates (client x + 8).

/// Text origin of the first crumb after the monitor and its chevron.
pub const FIRST_X: i32 = 282;
/// Room the collapsed "..." button takes; the next crumb starts this much further right.
pub const OVERFLOW_W: i32 = 31;
/// From one crumb's text origin to the next, on top of the text width.
pub const PITCH: i32 = 42;
/// What the chevron after a crumb accounts for in `PITCH`. A last crumb without one is narrower.
pub const CHEVRON_W: i32 = 23;
/// Free space stock keeps after the last crumb before it collapses one more.
pub const RESERVE: i32 = 19;
/// Everything in the address bar is cut off this far left of the field's right edge.
pub const CLIP_INSET: i32 = 28;

/// One visible crumb.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    /// Index into the full list of segments.
    pub index: usize,
    /// Left edge of its text.
    pub x: i32,
    /// Width of its text.
    pub text_w: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    /// How many leading segments are behind the "..." button.
    pub hidden: usize,
    /// The visible tail, never empty when there are segments.
    pub items: Vec<Item>,
    /// Whether a chevron follows the last item (the folder has folders in it).
    pub trailing_chevron: bool,
    /// Nothing is painted at or right of this.
    pub clip: i32,
}

impl Layout {
    /// Text origin just after the last item, where the next crumb would start.
    pub fn end(&self) -> i32 {
        self.items
            .last()
            .map_or(FIRST_X, |i| i.x + i.text_w + PITCH)
    }
}

/// Room that segments `from..` need, counted from the first text origin.
fn needed(widths: &[i32], from: usize, trailing_chevron: bool) -> i32 {
    let tail: i32 = widths[from..].iter().map(|w| w + PITCH).sum();
    tail - if trailing_chevron { 0 } else { CHEVRON_W } + RESERVE
}

/// Lay out crumbs with these text widths in an address field whose right edge is `field_right`.
///
/// Everything is shown if it fits. Otherwise the leading segments go behind "..." and as many of
/// the last ones as fit are shown, always at least the current folder (cut off if it is too long).
pub fn layout(widths: &[i32], trailing_chevron: bool, field_right: i32) -> Layout {
    let n = widths.len();
    let mut from = 0;
    if n > 0 && FIRST_X + needed(widths, 0, trailing_chevron) > field_right {
        let room = field_right - FIRST_X - OVERFLOW_W;
        from = (1..n)
            .find(|&k| needed(widths, k, trailing_chevron) <= room)
            .unwrap_or(n - 1);
        // A single segment has nothing to hide.
    }
    let mut x = FIRST_X + if from > 0 { OVERFLOW_W } else { 0 };
    let items = (from..n)
        .map(|index| {
            let item = Item {
                index,
                x,
                text_w: widths[index],
            };
            x += widths[index] + PITCH;
            item
        })
        .collect();
    Layout {
        hidden: from,
        items,
        trailing_chevron,
        clip: field_right - CLIP_INSET,
    }
}

/// Width of the search field in a window whose content ends at `right` (client width + 8).
/// Stock makes it 0.3 x client width - 77.2 pixels, halves rounded down.
pub fn search_width(right: i32) -> i32 {
    ((3 * (right - 8) - 772 + 4) / 10).max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The widths measured on stock for `AppData Local Temp reforge-w-crumbs t alpha bravo charlie
    /// delta echo foxtrot` are not all known; these are the two used by the threshold captures.
    const ECHO_FOXTROT: [i32; 4] = [50, 60, 29, 41];

    fn shown(l: &Layout) -> Vec<usize> {
        l.items.iter().map(|i| i.index).collect()
    }

    #[test]
    fn everything_fits() {
        let l = layout(&[61, 24], true, 1398);
        assert_eq!(l.hidden, 0);
        assert_eq!(
            l.items.iter().map(|i| i.x).collect::<Vec<_>>(),
            vec![FIRST_X, FIRST_X + 61 + PITCH]
        );
    }

    #[test]
    fn measured_collapse_point_with_chevron() {
        // Stock shows "... echo foxtrot >" from a field ending at 486, only "... foxtrot >" at 485.
        let wide = layout(&ECHO_FOXTROT, true, 486);
        assert_eq!(shown(&wide), vec![2, 3]);
        assert_eq!(wide.items[0].x, FIRST_X + OVERFLOW_W);
        assert_eq!(wide.items[1].x, 384);
        assert_eq!(shown(&layout(&ECHO_FOXTROT, true, 485)), vec![3]);
    }

    #[test]
    fn leaf_folder_needs_no_room_for_a_chevron() {
        let widths = [200, 34, 21, 25];
        let limit = FIRST_X + OVERFLOW_W + (34 + 21 + 25) + 3 * PITCH - CHEVRON_W + RESERVE;
        assert_eq!(shown(&layout(&widths, false, limit)), vec![1, 2, 3]);
        assert_eq!(shown(&layout(&widths, false, limit - 1)), vec![2, 3]);
    }

    #[test]
    fn current_folder_is_always_shown() {
        let l = layout(&[80, 90, 900], true, 500);
        assert_eq!(l.hidden, 2);
        assert_eq!(shown(&l), vec![2]);
        assert_eq!(l.clip, 500 - CLIP_INSET);
    }

    #[test]
    fn one_segment_is_never_hidden() {
        let l = layout(&[900], true, 500);
        assert_eq!(l.hidden, 0);
        assert_eq!(l.items[0].x, FIRST_X);
    }

    #[test]
    fn collapsing_starts_exactly_when_the_full_path_does_not_fit() {
        let widths = [61, 150, 57];
        let limit = FIRST_X + (61 + 150 + 57) + 3 * PITCH + RESERVE;
        assert_eq!(layout(&widths, true, limit).hidden, 0);
        assert_eq!(layout(&widths, true, limit - 1).hidden, 1);
    }

    #[test]
    fn search_widths_measured_on_stock() {
        // (client width, search field width)
        for (client, width) in [
            (484, 68),
            (584, 98),
            (597, 102),
            (599, 102),
            (609, 105),
            (646, 117),
            (659, 120),
            (984, 218),
            (1584, 398),
            (1627, 411),
            (1659, 420),
            (1884, 488),
            (1902, 493),
        ] {
            assert_eq!(search_width(client + 8), width, "client {client}");
        }
    }
}
