//! Non-Details view modes: List, Small/Medium/Large/ExtraLarge Icons, Tiles, and Content.
//!
//! Measurements are for the dark 100 percent Windows 11 references. See
//! docs/experiments/views-parity.md for the icon grids. Details lives in view.rs.

use crate::settings::ViewMode;

/// Reference left edge of the list pane.
pub const PANE_X: i32 = 277;
/// Top border line below the command bar.
pub const HEADER_LINE_Y: i32 = 135;
/// Top y of the item area in non-Details modes (no column header strip).
pub const ITEMS_TOP: i32 = HEADER_LINE_Y + 6;
pub const GRID_PAD_X: i32 = 12;
pub const GRID_PAD_Y: i32 = 4;
/// Space the vertical scrollbar takes from the grid's width (measured: it lowers the column pitch).
pub const GRID_SCROLLBAR_W: i32 = 17;
/// Line height of item names in the icon modes (measured).
pub const LINE_H: i32 = 15;

/// Geometry of the three icon modes, measured from stock Explorer (build 26300.9711, 100 percent
/// scale, dark), relative to the item cell. See docs/experiments/views-parity.md.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IconSpec {
    pub cell_w: i32,
    /// Smallest column pitch. The free width is shared out, so the real pitch is often wider.
    pub min_pitch: i32,
    /// Cell height with a one-line name; every further line adds `LINE_H`.
    pub base_h: i32,
    pub text_top: i32,
    pub max_lines: usize,
    /// Width names are wrapped to.
    pub wrap_w: i32,
    /// Size of the shell icon canvas and where it sits.
    pub icon: i32,
    pub icon_at: (i32, i32),
    /// Side of the square thumbnails are fitted into (bottom aligned), and where it sits.
    pub thumb: i32,
    pub thumb_at: (i32, i32),
}

pub const fn icon_spec(mode: ViewMode) -> Option<IconSpec> {
    match mode {
        ViewMode::MediumIcons => Some(IconSpec {
            cell_w: 74,
            // Fitted to stock at five window widths (9 to 13 columns, 2026-12-19): the column count
            // is floor(width / min_pitch) and the free width is shared out, which allows 73.1 to
            // 75.2 here. The earlier 76 fitted one column fewer than stock at 1280 px.
            min_pitch: 75,
            base_h: 71,
            text_top: 50,
            max_lines: 4,
            wrap_w: 61,
            icon: 48,
            icon_at: (13, 2),
            thumb: 45,
            thumb_at: (13, 2),
        }),
        ViewMode::LargeIcons => Some(IconSpec {
            cell_w: 105,
            // Stock showed 6, 7, 8, 9, 9 and 10 columns at client widths 984 to 1404 (2026-12-19);
            // floor(width / min_pitch) allows only 104.1 to 106.8, so 106 (cell 105 plus a gap).
            // Live Win11 26300 selection box measures 116 px tall (1 line), 131 px (2 lines).
            min_pitch: 106,
            base_h: 116,
            text_top: 98,
            max_lines: 4,
            wrap_w: 92,
            icon: 96,
            icon_at: (4, 2),
            thumb: 90,
            thumb_at: (6, 4),
        }),
        ViewMode::ExtraLargeIcons => Some(IconSpec {
            cell_w: 271,
            min_pitch: 273,
            base_h: 276,
            text_top: 258,
            max_lines: 4,
            wrap_w: 258,
            icon: 256,
            icon_at: (7, 2),
            thumb: 244,
            thumb_at: (11, 6),
        }),
        _ => None,
    }
}

// ---- UNMEASURED layout constants of the remaining modes (100 percent scale) ----------------

pub const LIST_COL_W: i32 = 240;
pub const LIST_ROW_H: i32 = 32;
pub const LIST_GAP_X: i32 = 10;
pub const LIST_ICON_SIZE: i32 = 16;

pub const SMALL_CELL_W: i32 = 308;
pub const SMALL_CELL_H: i32 = 30;
pub const SMALL_GAP_X: i32 = 1;
pub const SMALL_GAP_Y: i32 = 1;
pub const SMALL_ICON_SIZE: i32 = 16;
/// List and Small icons: left edge of the 16 px icon and of the name inside an item, and the room
/// after the longest name of a List column (all measured on stock).
pub const ROW_ICON_X: i32 = 32;
pub const ROW_TEXT_X: i32 = 50;
pub const LIST_TEXT_PAD: i32 = 6;

/// Vertical offset of the first text line inside a Tiles cell.
/// Three lines fill the tile from the top (`y0 + 2`); two lines with a detail line start at
/// `y0 + 10`; a lone name starts at `y0 + 9` (measured on stock, 2026-12-19). A wrapped two-line
/// name with no detail lines (`shell:AppsFolder` row 3) starts at `y0 + 2`.
pub(crate) fn tile_text_top_offset(line_count: usize, all_primary: bool) -> i32 {
    match line_count {
        0 | 1 => 9,
        2 if all_primary => 2,
        2 => 10,
        _ => 2,
    }
}

pub const TILE_ICON_SIZE: i32 = 48;
pub const TILE_CELL_W: i32 = 250;
pub const TILE_CELL_H: i32 = 52;
pub const TILE_GAP_X: i32 = 4;
pub const TILE_GAP_Y: i32 = 4;
/// Tiles: thumbnails fit a 45 px box, text lines are 16 px apart (all measured on stock).
pub const TILE_THUMB: i32 = 45;
pub const TILE_THUMB_AT: (i32, i32) = (4, 1);
pub const TILE_ICON_AT: (i32, i32) = (4, 2);
pub const TILE_TEXT_X: i32 = 57;
pub const TILE_WRAP_W: i32 = 187;
pub const TILE_LINE_H: i32 = 16;

/// Content rows (measured on stock, 100 percent): 59 px pitch with a 1 px divider at the bottom,
/// a 48 px icon, pictures fitted into a 45 px box, 14 px names and 12 px detail lines.
pub const CONTENT_ICON_SIZE: i32 = 48;
pub const CONTENT_ROW_H: i32 = 59;
pub const CONTENT_GAP_Y: i32 = 0;
pub const CONTENT_THUMB: i32 = 45;
/// Icon box position inside a row.
pub const CONTENT_ICON_AT: (i32, i32) = (50, 6);
/// Left edge of the name and the line below it.
pub const CONTENT_TEXT_X: i32 = 105;
/// Top of the 14 px name inside a row.
pub const CONTENT_NAME_Y: i32 = 4;
/// Top of the first and second 12 px detail line inside a row.
pub const CONTENT_LINE_Y: [i32; 2] = [9, 26];
/// A row is 7 px narrower than the pane, starts 2 px left of it, and the column rules were
/// measured against a list 8 px wider than a row.
pub const CONTENT_TRIM: i32 = 7;
/// Relative to a 975 px pane, the border covers x 14..=957. The separator
/// ends nine pixels earlier, even when the list is short enough to hide its scrollbar.
pub(crate) fn content_frame(left: i32, right: i32, y: i32) -> (i32, i32, i32, i32) {
    (
        left + 14,
        y - 1,
        (right - left - 14 - GRID_SCROLLBAR_W).max(0),
        CONTENT_ROW_H + 1,
    )
}

/// Union of a Content row's item rect with its full selection/hover pill frame, clamped to the
/// pane so partial dirty-rect hover repaints never clip the pill's top 1 px or right 9 px.
pub(crate) fn content_hover_dirty_rect(
    item_rect: (i32, i32, i32, i32),
    left: i32,
    right: i32,
    bottom: i32,
    min_top: i32,
) -> (i32, i32, i32, i32) {
    let (fx, fy, fw, fh) = content_frame(left, right, item_rect.1);
    (
        item_rect.0.min(fx).max(left),
        item_rect.1.min(fy).max(min_top),
        item_rect.2.max(fx + fw).min(right),
        item_rect.3.max(fy + fh).min(bottom),
    )
}
pub const CONTENT_LIST_PAD: i32 = 8;
/// Colour of the property labels ("Typ:", "Größe:"); the values are white.
pub const CONTENT_LABEL_COLOR: u32 = 0xdedede;
/// Gap between a label's colon and its value (measured on stock: 5 px).
pub const CONTENT_VALUE_GAP: i32 = 4;

#[derive(Clone, Copy, Debug)]
pub struct GridMetrics {
    pub cell_w: i32,
    pub cell_h: i32,
    pub gap_x: i32,
    pub gap_y: i32,
    pub thumb_size: i32,
    pub horizontal_flow: bool,
}

pub fn metrics_in(mode: ViewMode, pane_left: i32, pane_right: i32) -> GridMetrics {
    let uniform = |cell_w, cell_h, gap_x, gap_y, thumb_size, horizontal_flow| GridMetrics {
        cell_w,
        cell_h,
        gap_x,
        gap_y,
        thumb_size,
        horizontal_flow,
    };
    if let Some(s) = icon_spec(mode) {
        return uniform(
            s.cell_w,
            s.base_h,
            s.min_pitch - s.cell_w,
            1,
            s.thumb,
            false,
        );
    }
    match mode {
        ViewMode::List => uniform(LIST_COL_W, LIST_ROW_H, LIST_GAP_X, 1, LIST_ICON_SIZE, true),
        ViewMode::SmallIcons => uniform(
            SMALL_CELL_W,
            SMALL_CELL_H,
            SMALL_GAP_X,
            SMALL_GAP_Y,
            SMALL_ICON_SIZE,
            false,
        ),
        ViewMode::Tiles => uniform(
            TILE_CELL_W,
            TILE_CELL_H,
            TILE_GAP_X,
            TILE_GAP_Y,
            TILE_ICON_SIZE,
            false,
        ),
        ViewMode::Content => uniform(
            (pane_right - pane_left - CONTENT_TRIM).max(200),
            CONTENT_ROW_H,
            0,
            CONTENT_GAP_Y,
            CONTENT_ICON_SIZE,
            false,
        ),
        _ => uniform((pane_right - pane_left).max(200), 28, 0, 0, 16, false),
    }
}

/// Where every item of one listing sits in one pane. All coordinates are document space
/// (reference coordinates before scrolling).
#[derive(Clone, Debug)]
pub struct Grid {
    pub mode: ViewMode,
    pub left: i32,
    pub right: i32,
    pub bottom: i32,
    len: usize,
    x0: i32,
    y0: i32,
    cell_w: i32,
    pitch_x: i32,
    gap_y: i32,
    cols: usize,
    rows_per_col: usize,
    horizontal: bool,
    base_h: i32,
    /// Name lines per item (icon modes only, empty elsewhere).
    lines: Vec<u8>,
    /// Top of each row (icon modes only, empty elsewhere).
    row_top: Vec<i32>,
    /// Name top inside each row (icon modes only): higher than usual in picture rows.
    text_tops: Vec<i32>,
    /// List: each item's name width, and each column's left edge (one past the last as well).
    names: Vec<i32>,
    col_x: Vec<i32>,
    /// Name top each item needs, 0 while unknown (see `with_picture_rows`).
    needed: Vec<u16>,
    /// Bottom of the last row (icon modes only).
    end: i32,
    /// The list shows search results (Content rows then show the folder of each hit).
    pub search: bool,
    /// The list shows `shell:Recent` (whole-KB sizes and no shortcut arrow overlays).
    pub is_recent: bool,
    /// The list shows `shell:AppsFolder` (app icons render at full 48 px with no picture shadow).
    pub is_apps_folder: bool,
}

impl Grid {
    /// `measure(i)` is asked in the icon modes for the number of name lines of item `i` (a row is as
    /// tall as its longest name) and in List for the width of its name (each column is as wide as
    /// its own longest one, as in stock).
    pub fn new(
        mode: ViewMode,
        left: i32,
        right: i32,
        bottom: i32,
        len: usize,
        mut measure: impl FnMut(usize) -> i32,
    ) -> Grid {
        let m = metrics_in(mode, left, right);
        let spec = icon_spec(mode);
        let mut g = Grid {
            mode,
            left,
            right,
            bottom,
            len,
            x0: left + GRID_PAD_X,
            y0: ITEMS_TOP + GRID_PAD_Y,
            cell_w: m.cell_w,
            pitch_x: m.cell_w + m.gap_x,
            gap_y: m.gap_y,
            cols: 1,
            rows_per_col: 1,
            horizontal: m.horizontal_flow,
            base_h: m.cell_h,
            lines: Vec::new(),
            row_top: Vec::new(),
            text_tops: Vec::new(),
            names: Vec::new(),
            col_x: Vec::new(),
            needed: Vec::new(),
            end: 0,
            search: false,
            is_recent: false,
            is_apps_folder: false,
        };
        if mode == ViewMode::Content {
            g.x0 = left - 2;
            g.y0 = ITEMS_TOP + 2;
            g.cell_w -= GRID_SCROLLBAR_W;
        }
        let row_major = matches!(mode, ViewMode::SmallIcons | ViewMode::Tiles);
        if spec.is_some() || row_major || mode == ViewMode::List {
            g.x0 = left + 14;
            g.y0 = ITEMS_TOP + 1;
        }
        if g.horizontal {
            g.names = (0..len).map(measure).collect();
            // The widest column, for paging.
            g.cell_w = ROW_TEXT_X + g.names.iter().copied().max().unwrap_or(0) + LIST_TEXT_PAD;
            g.pitch_x = g.cell_w + m.gap_x;
            let rows = |height: i32| ((height + m.gap_y) / (m.cell_h + m.gap_y)).max(1) as usize;
            g.rows_per_col = rows(bottom - g.y0);
            g.layout_list();
            if g.content_right() > right {
                g.rows_per_col = rows(bottom - g.y0 - GRID_SCROLLBAR_W);
                g.layout_list();
            }
        } else if let Some(s) = spec {
            g.lines = (0..len)
                .map(|i| measure(i).clamp(1, u8::MAX.into()) as u8)
                .collect();
            g.needed = vec![0; len];
            g.layout_rows(s);
        } else if row_major {
            let cols = |width: i32| ((width + m.gap_x) / g.pitch_x).max(1) as usize;
            g.cols = cols(right - g.x0);
            if g.content_bottom() > bottom {
                g.cols = cols(right - g.x0 - GRID_SCROLLBAR_W);
            }
        } else if mode != ViewMode::Content && mode != ViewMode::Details {
            let avail = (right - left - 2 * GRID_PAD_X).max(m.cell_w);
            g.cols = ((avail + m.gap_x) / (m.cell_w + m.gap_x)).max(1) as usize;
        }
        g
    }

    fn layout_list(&mut self) {
        self.col_x.clear();
        let mut x = self.x0;
        for column in self.names.chunks(self.rows_per_col) {
            self.col_x.push(x);
            let longest = column.iter().copied().max().unwrap_or(0);
            x += ROW_TEXT_X + longest + LIST_TEXT_PAD + LIST_GAP_X;
        }
        self.col_x.push(x);
    }

    /// The List column at document `x`.
    fn list_column(&self, x: i32) -> usize {
        let columns = self.col_x.len().saturating_sub(1);
        self.col_x
            .partition_point(|&left| left <= x)
            .saturating_sub(1)
            .min(columns.saturating_sub(1))
    }

    fn layout_rows(&mut self, s: IconSpec) {
        self.fit_columns(self.right - self.x0, s);
        if self.content_bottom() > self.bottom {
            self.fit_columns(self.right - self.x0 - GRID_SCROLLBAR_W, s);
        }
    }

    fn fit_columns(&mut self, width: i32, s: IconSpec) {
        let width = width.max(s.min_pitch);
        self.cols = (width / s.min_pitch).max(1) as usize;
        self.pitch_x = width / self.cols as i32;
        let mut top = self.y0;
        self.end = top;
        self.row_top.clear();
        self.text_tops.clear();
        for (row, needed) in self
            .lines
            .chunks(self.cols)
            .zip(self.needed.chunks(self.cols))
        {
            // A row moves its names up only when every item in it is a picture of known size.
            let text_top = if needed.iter().all(|&n| n > 0) {
                i32::from(needed.iter().copied().max().unwrap_or(0)).min(s.text_top)
            } else {
                s.text_top
            };
            let most = row.iter().copied().max().unwrap_or(1).max(1);
            let height = self.base_h - (s.text_top - text_top) + i32::from(most - 1) * LINE_H;
            // Stock's shortened Medium rows overlap by one pixel (measured).
            let gap = if text_top < s.text_top && self.mode == ViewMode::MediumIcons {
                -1
            } else {
                self.gap_y
            };
            self.row_top.push(top);
            self.text_tops.push(text_top);
            self.end = top + height;
            top += height + gap;
        }
        self.row_top.push(top);
    }

    /// Whether the name top item `i` needs is already known.
    pub fn knows_picture(&self, i: usize) -> bool {
        self.needed.get(i).is_some_and(|&n| n > 0)
    }

    pub fn item_count(&self) -> usize {
        self.len
    }

    /// The same grid with picture rows shortened for these `(item, needed name top)` pairs.
    pub fn with_picture_rows(&self, pictures: &[(usize, u16)]) -> Grid {
        let mut g = self.clone();
        for &(i, top) in pictures {
            if let Some(n) = g.needed.get_mut(i) {
                *n = top;
            }
        }
        if let Some(s) = icon_spec(g.mode) {
            g.layout_rows(s);
        }
        g
    }

    /// Where the name of item `i` starts below the item's top (icon modes).
    pub fn text_top(&self, i: usize) -> i32 {
        self.text_tops
            .get(i / self.cols)
            .copied()
            .or_else(|| icon_spec(self.mode).map(|s| s.text_top))
            .unwrap_or(0)
    }

    /// The inactive List view hides its horizontal track and uses the full height.
    pub fn hide_list_track(&mut self) {
        if self.horizontal {
            self.rows_per_col = ((self.bottom - self.y0 + 1) / (LIST_ROW_H + 1)).max(1) as usize;
            self.layout_list();
        }
    }

    /// Right edge of the last column of a column-flowing view.
    fn content_right(&self) -> i32 {
        match self.col_x.last() {
            Some(&end) if self.len > 0 => end - LIST_GAP_X,
            _ => self.x0,
        }
    }

    #[cfg(test)]
    pub fn cols(&self) -> usize {
        self.cols
    }

    fn height(&self, i: usize) -> i32 {
        match self.lines.get(i) {
            Some(&n) => {
                let lift = icon_spec(self.mode).map_or(0, |s| s.text_top - self.text_top(i));
                self.base_h - lift + i32::from(n.max(1) - 1) * LINE_H
            }
            None => self.base_h,
        }
    }

    fn row_top_of(&self, row: usize) -> i32 {
        match self.row_top.get(row) {
            Some(&top) => top,
            None => self.y0 + row as i32 * (self.base_h + self.gap_y),
        }
    }

    /// Row containing document y, or the one below the gap before it.
    fn row_at(&self, y: i32) -> usize {
        if self.row_top.len() > 1 {
            self.row_top[..self.row_top.len() - 1]
                .partition_point(|&top| top <= y)
                .saturating_sub(1)
        } else {
            ((y - self.y0).max(0) / (self.base_h + self.gap_y)) as usize
        }
    }

    fn content_bottom(&self) -> i32 {
        if self.row_top.len() > 1 {
            self.end
        } else if self.len == 0 {
            self.y0
        } else {
            let rows = self.len.div_ceil(self.cols);
            self.row_top_of(rows) - self.gap_y
        }
    }

    /// Document-space rectangle `(x0, y0, x1, y1)` of item `i`.
    pub fn item_rect(&self, i: usize) -> (i32, i32, i32, i32) {
        let (col, row) = if self.horizontal {
            (i / self.rows_per_col, i % self.rows_per_col)
        } else {
            (i % self.cols, i / self.cols)
        };
        let (x, width) = if self.horizontal {
            let x = self.col_x.get(col).copied().unwrap_or(self.x0);
            let next = self.col_x.get(col + 1).copied().unwrap_or(x);
            (x, next - x - LIST_GAP_X)
        } else {
            (self.x0 + col as i32 * self.pitch_x, self.cell_w)
        };
        let y = self.row_top_of(row);
        (x, y, x + width, y + self.height(i))
    }

    /// Maximum `(max_scroll_x, max_scroll_y)`.
    pub fn max_scroll(&self) -> (i32, i32) {
        if self.len == 0 {
            return (0, 0);
        }
        if self.horizontal {
            ((self.content_right() - self.right).max(0), 0)
        } else {
            (
                0,
                (self.content_bottom() + self.scroll_pad() - self.bottom).max(0),
            )
        }
    }

    /// Y coordinate of the top edge of the first item (document space).
    pub fn items_origin_y(&self) -> i32 {
        self.y0
    }

    /// Total pixel height of all items inside this grid (from `y0` to bottom of last item).
    pub fn total_items_height(&self) -> i32 {
        (self.content_bottom() - self.y0).max(0)
    }

    /// Room kept below the last row when scrolled to the end.
    fn scroll_pad(&self) -> i32 {
        if icon_spec(self.mode).is_some()
            || matches!(self.mode, ViewMode::SmallIcons | ViewMode::Tiles)
        {
            0
        } else {
            GRID_PAD_Y
        }
    }

    /// Hit test in reference screen coordinates.
    pub fn item_at(&self, rx: i32, ry: i32, scroll: (i32, i32)) -> Option<usize> {
        if self.len == 0
            || rx < self.left
            || rx >= self.right
            || ry < ITEMS_TOP
            || ry >= self.bottom
        {
            return None;
        }
        let (x, y) = (rx + scroll.0, ry + scroll.1);
        if x < self.x0 || y < self.y0 {
            return None;
        }
        let col = if self.horizontal {
            self.list_column(x)
        } else {
            ((x - self.x0) / self.pitch_x) as usize
        };
        let row = self.row_at(y);
        let i = if self.horizontal {
            if row >= self.rows_per_col {
                return None;
            }
            col * self.rows_per_col + row
        } else {
            if col >= self.cols {
                return None;
            }
            row * self.cols + col
        };
        if i >= self.len {
            return None;
        }
        let r = self.item_rect(i);
        (x >= r.0 && x < r.2 && y >= r.1 && y < r.3).then_some(i)
    }

    /// Items whose rectangle intersects the document rectangle, in O(visible).
    pub fn items_in_doc_rect(&self, rect: (i32, i32, i32, i32)) -> Vec<usize> {
        let mut out = Vec::new();
        if self.len == 0 || rect.2 <= rect.0 || rect.3 <= rect.1 {
            return out;
        }
        if rect.2 <= self.x0 || rect.3 <= self.y0 {
            return out;
        }
        let column = |x: i32| {
            if self.horizontal {
                self.list_column(x)
            } else {
                ((x - self.x0).max(0) / self.pitch_x) as usize
            }
        };
        let (col0, col1) = (column(rect.0), column(rect.2 - 1));
        let row0 = self.row_at(rect.1.max(self.y0));
        let row1 = self.row_at((rect.3 - 1).max(self.y0));
        let mut add = |i: usize| {
            if i < self.len && rects_intersect(rect, self.item_rect(i)) {
                out.push(i);
            }
        };
        if self.horizontal {
            let last = (self.len - 1) / self.rows_per_col;
            for c in col0..=col1.min(last) {
                for r in row0..=row1.min(self.rows_per_col - 1) {
                    add(c * self.rows_per_col + r);
                }
            }
        } else {
            let last = (self.len - 1) / self.cols;
            for r in row0..=row1.min(last) {
                for c in col0..=col1.min(self.cols - 1) {
                    add(r * self.cols + c);
                }
            }
        }
        out
    }

    /// Target item of a keyboard step.
    pub fn step(&self, cur: Option<usize>, dir: NavDir) -> Option<usize> {
        if self.len == 0 {
            return None;
        }
        let last = self.len - 1;
        // With nothing focused yet the hidden focus is on the first item (as in stock): the first
        // arrow key moves from it. Home and End are absolute.
        let i = cur.map_or(0, |idx| idx.min(last));
        let single = self.mode == ViewMode::Details || self.mode == ViewMode::Content;
        let (cols, rpc) = (self.cols, self.rows_per_col);
        let page = || {
            if self.horizontal {
                ((self.right - self.left) / self.pitch_x).max(1) as usize * rpc
            } else {
                let rows = (self.bottom - ITEMS_TOP) / (self.base_h + self.gap_y);
                rows.max(1) as usize * cols
            }
        };
        Some(match dir {
            NavDir::Home => 0,
            NavDir::End => last,
            NavDir::Left if self.horizontal => i.saturating_sub(rpc),
            NavDir::Right if self.horizontal => {
                if i + rpc < self.len {
                    i + rpc
                } else {
                    i
                }
            }
            NavDir::Left | NavDir::Right if single => i,
            NavDir::Left => i.saturating_sub(1),
            NavDir::Right => (i + 1).min(last),
            NavDir::Up if self.horizontal || single => i.saturating_sub(1),
            NavDir::Up => {
                if i >= cols {
                    i - cols
                } else {
                    i
                }
            }
            NavDir::Down if self.horizontal || single => (i + 1).min(last),
            NavDir::Down => {
                if i + cols < self.len {
                    i + cols
                } else if i / cols < last / cols {
                    last
                } else {
                    i
                }
            }
            NavDir::PageUp => i.saturating_sub(page()),
            NavDir::PageDown => (i + page()).min(last),
        })
    }

    /// Scroll just enough so item `i` is visible inside the pane.
    pub fn ensure_visible(&self, i: usize, scroll: (i32, i32)) -> (i32, i32) {
        let (x0, y0, x1, y1) = self.item_rect(i);
        let (mut sx, mut sy) = scroll;
        let pad = self.scroll_pad();
        if self.horizontal {
            if x0 - self.x0 < sx {
                sx = x0 - self.x0;
            } else if x1 - self.right > sx {
                sx = x1 - self.right;
            }
        } else if y0 - self.y0 < sy {
            sy = (y0 - self.y0 - pad).max(0);
        } else if y1 - self.bottom > sy {
            sy = y1 - self.bottom + pad;
        }
        let (mx, my) = self.max_scroll();
        (sx.clamp(0, mx), sy.clamp(0, my))
    }

    /// Rename box `(x, y, w, h)` in reference coordinates for item `i`.
    pub fn rename_rect(&self, i: usize, scroll: (i32, i32)) -> (i32, i32, i32, i32) {
        let (dx0, dy0, dx1, dy1) = self.item_rect(i);
        let (x0, y0, x1, y1) = (
            dx0 - scroll.0,
            dy0 - scroll.1,
            dx1 - scroll.0,
            dy1 - scroll.1,
        );
        if icon_spec(self.mode).is_some() {
            return (x0 + 2, y0 + self.text_top(i) - 2, x1 - x0 - 4, 22);
        }
        match self.mode {
            ViewMode::Tiles => (x0 + TILE_TEXT_X - 4, y0 + 8, TILE_WRAP_W + 8, 22),
            ViewMode::Content => (x0 + CONTENT_TEXT_X - 4, y0 + 3, 260, 24),
            ViewMode::Details => (x0, y0, (x1 - x0).max(40), (y1 - y0).max(20)),
            _ => (
                x0 + ROW_TEXT_X - 4,
                y0 + (y1 - y0 - 20) / 2,
                (x1 - x0 - ROW_TEXT_X).max(40),
                20,
            ),
        }
    }
}

fn rects_intersect(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> bool {
    a.0 < b.2 && a.2 > b.0 && a.1 < b.3 && a.3 > b.1
}

/// One grouped section inside a non-Details view (`view_modes`).
#[derive(Clone, Debug)]
pub struct GroupedGridSection {
    pub key: String,
    pub label: String,
    pub collapsed: bool,
    pub header_y: i32,
    pub items_top: i32,
    pub indices: Vec<usize>,
    pub grid: Option<Grid>,
}

/// Vertically stacked collapsible sections reusing `Grid` layout math per section.
#[derive(Clone, Debug)]
pub struct GroupedGrid {
    pub mode: ViewMode,
    pub left: i32,
    pub right: i32,
    pub bottom: i32,
    pub sections: Vec<GroupedGridSection>,
    pub total_h: i32,
}

/// Gap between a group header block and its first row: one pixel, two in Content (measured on
/// stock: header to first row 31 px, group to group 91 px for one-row groups).
fn grouped_items_gap(mode: ViewMode) -> i32 {
    if mode == ViewMode::Content { 2 } else { 1 }
}

impl GroupedGrid {
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        mode: ViewMode,
        left: i32,
        right: i32,
        bottom: i32,
        sections_in: &[crate::grouping::GroupSection],
        collapsed: &std::collections::HashSet<String>,
        mut measure: impl FnMut(usize) -> i32,
    ) -> Self {
        let mut sections = Vec::with_capacity(sections_in.len());
        let mut y = ITEMS_TOP;
        // For List mode inside groups, stack horizontally-laid sections vertically using SmallIcons metrics.
        let grid_mode = if mode == ViewMode::List {
            ViewMode::SmallIcons
        } else {
            mode
        };
        for sec in sections_in {
            let is_collapsed = collapsed.contains(&sec.key);
            let header_y = y;
            y += crate::grouping::GROUP_ICON_HEADER_H;
            let items_top = y + grouped_items_gap(mode);
            let grid = if !is_collapsed && !sec.indices.is_empty() {
                let mut g = Grid::new(grid_mode, left, right, bottom, sec.indices.len(), |local| {
                    measure(sec.indices[local])
                });
                // Stock Explorer keeps fixed 107 px column pitch inside grouped Large Icons rows.
                if let Some(s) = icon_spec(grid_mode)
                    && grid_mode == ViewMode::LargeIcons
                {
                    g.pitch_x = s.min_pitch + 1;
                }
                y = items_top + g.total_items_height() + 2;
                Some(g)
            } else {
                y += 4;
                None
            };
            sections.push(GroupedGridSection {
                key: sec.key.clone(),
                label: sec.label.clone(),
                collapsed: is_collapsed,
                header_y,
                items_top,
                indices: sec.indices.clone(),
                grid,
            });
        }
        Self {
            mode,
            left,
            right,
            bottom,
            sections,
            total_h: (y - ITEMS_TOP).max(0),
        }
    }

    pub fn max_scroll(&self) -> (i32, i32) {
        let view_h = (self.bottom - ITEMS_TOP).max(1);
        (0, (self.total_h - view_h).max(0))
    }

    pub fn knows_picture(&self, item_idx: usize) -> bool {
        for sec in &self.sections {
            let Some(g) = &sec.grid else { continue };
            if let Some(local) = sec.indices.iter().position(|&i| i == item_idx) {
                return g.knows_picture(local);
            }
        }
        false
    }

    /// Return a copy with picture-only rows inside sections shortened, shifting subsequent group
    /// headers upward to match stock Windows 11 Explorer.
    pub fn with_picture_rows(&self, pictures: &[(usize, u16)]) -> Self {
        let mut out = self.clone();
        let grid_mode = if out.mode == ViewMode::List {
            ViewMode::SmallIcons
        } else {
            out.mode
        };
        let mut y = ITEMS_TOP;
        for sec in &mut out.sections {
            sec.header_y = y;
            y += crate::grouping::GROUP_ICON_HEADER_H;
            sec.items_top = y + grouped_items_gap(out.mode);
            if let Some(g) = &mut sec.grid {
                let mut local_pics = Vec::new();
                for &(item_idx, top) in pictures {
                    if let Some(local) = sec.indices.iter().position(|&i| i == item_idx) {
                        local_pics.push((local, top));
                    }
                }
                if !local_pics.is_empty() {
                    let mut fitted = g.with_picture_rows(&local_pics);
                    if let Some(s) = icon_spec(grid_mode)
                        && grid_mode == ViewMode::LargeIcons
                    {
                        fitted.pitch_x = s.min_pitch + 1;
                    }
                    *g = fitted;
                }
                y = sec.items_top + g.total_items_height() + 2;
            } else {
                y += 4;
            }
        }
        out.total_h = (y - ITEMS_TOP).max(0);
        out
    }

    pub fn header_key_at(&self, rx: i32, ry: i32, scroll_y: i32) -> Option<&str> {
        if rx < self.left || rx >= self.right || ry < ITEMS_TOP || ry >= self.bottom {
            return None;
        }
        let doc_y = ry + scroll_y;
        self.sections
            .iter()
            .find(|s| {
                doc_y >= s.header_y && doc_y < s.header_y + crate::grouping::GROUP_ICON_HEADER_H
            })
            .map(|s| s.key.as_str())
    }

    pub fn item_rect(&self, item_idx: usize) -> Option<(i32, i32, i32, i32)> {
        for sec in &self.sections {
            let Some(g) = &sec.grid else { continue };
            if let Some(local) = sec.indices.iter().position(|&i| i == item_idx) {
                let r = g.item_rect(local);
                let dy = sec.items_top - g.items_origin_y();
                return Some((r.0, r.1 + dy, r.2, r.3 + dy));
            }
        }
        None
    }

    pub fn rename_rect(&self, item_idx: usize, scroll_y: i32) -> Option<(i32, i32, i32, i32)> {
        for section in &self.sections {
            let Some(grid) = &section.grid else { continue };
            if let Some(local) = section.indices.iter().position(|&i| i == item_idx) {
                let offset = section.items_top - grid.items_origin_y();
                return Some(grid.rename_rect(local, (0, scroll_y - offset)));
            }
        }
        None
    }

    pub fn item_at(&self, rx: i32, ry: i32, scroll_y: i32) -> Option<usize> {
        if rx < self.left || rx >= self.right || ry < ITEMS_TOP || ry >= self.bottom {
            return None;
        }
        let doc_y = ry + scroll_y;
        for sec in &self.sections {
            let Some(g) = &sec.grid else { continue };
            if doc_y < sec.items_top {
                continue;
            }
            let local_rect = g.items_in_doc_rect((
                rx,
                doc_y - (sec.items_top - g.items_origin_y()),
                rx + 1,
                doc_y - (sec.items_top - g.items_origin_y()) + 1,
            ));
            if let Some(&local) = local_rect.first() {
                return Some(sec.indices[local]);
            }
        }
        None
    }

    pub fn items_in_doc_rect(&self, doc_rect: (i32, i32, i32, i32)) -> Vec<usize> {
        let mut out = Vec::new();
        for sec in &self.sections {
            let Some(g) = &sec.grid else { continue };
            let dy = sec.items_top - g.items_origin_y();
            let shifted = (doc_rect.0, doc_rect.1 - dy, doc_rect.2, doc_rect.3 - dy);
            for local in g.items_in_doc_rect(shifted) {
                out.push(sec.indices[local]);
            }
        }
        out
    }

    pub fn visible_items(&self) -> Vec<usize> {
        let mut out = Vec::new();
        for sec in &self.sections {
            if !sec.collapsed {
                out.extend_from_slice(&sec.indices);
            }
        }
        out
    }

    pub fn ensure_visible(&self, item_idx: usize, scroll_y: i32) -> i32 {
        let Some((_, y0, _, y1)) = self.item_rect(item_idx) else {
            return scroll_y;
        };
        let mut sy = scroll_y;
        if y0 - ITEMS_TOP < sy {
            sy = (y0 - ITEMS_TOP).max(0);
        } else if y1 - self.bottom > sy {
            sy = y1 - self.bottom;
        }
        sy.clamp(0, self.max_scroll().1)
    }

    pub fn step(&self, cur: Option<usize>, dir: NavDir) -> Option<usize> {
        let order = self.visible_items();
        if order.is_empty() {
            return None;
        }
        let pos = cur
            .and_then(|c| order.iter().position(|&i| i == c))
            .unwrap_or(0);
        let next = match dir {
            NavDir::Home => 0,
            NavDir::End => order.len() - 1,
            NavDir::Left | NavDir::Up => pos.saturating_sub(1),
            NavDir::Right | NavDir::Down => (pos + 1).min(order.len() - 1),
            NavDir::PageUp => pos.saturating_sub(8),
            NavDir::PageDown => (pos + 8).min(order.len() - 1),
        };
        Some(order[next])
    }
}

/// Subtle horizontal row divider color in Content view, matching stock dark Explorer.
pub const CONTENT_DIVIDER_COLOR: u32 = 0x2b2b2b;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavDir {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

/// Characters between which a line may break without a space (stock breaks Korean, Chinese and
/// Japanese names between any two characters; measured with "한국어 파일.txt" on 2026-12-20).
fn breaks_between(ch: char) -> bool {
    matches!(ch as u32,
        0x1100..=0x11FF   // Hangul Jamo
        | 0x2E80..=0x2FDF // CJK radicals
        | 0x3040..=0x30FF // Hiragana, Katakana
        | 0x3130..=0x318F // Hangul compatibility Jamo
        | 0x3400..=0x4DBF // CJK extension A
        | 0x4E00..=0x9FFF // CJK unified ideographs
        | 0xA960..=0xA97F // Hangul Jamo extended A
        | 0xAC00..=0xD7FF // Hangul syllables
        | 0xF900..=0xFAFF // CJK compatibility ideographs
        | 0xFF00..=0xFFEF // half and fullwidth forms
        | 0x20000..=0x2FFFF)
}

/// Wrap a name the way stock Explorer does in the icon modes: lines break at spaces and between
/// Korean, Chinese and Japanese characters, a word wider than the line breaks between characters,
/// and the last allowed line ends in "..." when the rest does not fit.
pub fn wrap_name(
    label: &str,
    max_w: i32,
    max_lines: usize,
    mut measure: impl FnMut(&str) -> i32,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut rest = label.trim_end();
    while !rest.is_empty() {
        if measure(rest) <= max_w {
            lines.push(rest.to_string());
            break;
        }
        // Longest prefix that fits, and the last place at or before its end where a line may
        // break: a space (the cut goes before it) or between two such characters.
        let mut fit = 0;
        let mut space = None;
        let mut between = None;
        let mut chars = rest.char_indices().peekable();
        while let Some((at, ch)) = chars.next() {
            let end = at + ch.len_utf8();
            if ch == ' ' {
                space = Some(at);
            }
            if measure(rest[..end].trim_end()) > max_w {
                break;
            }
            fit = end;
            if breaks_between(ch) && chars.peek().is_some_and(|&(_, next)| breaks_between(next)) {
                between = Some(end);
            }
        }
        if lines.len() + 1 >= max_lines {
            let mut end = fit;
            while end > 0 && measure(&format!("{}...", rest[..end].trim_end())) > max_w {
                end = rest[..end].char_indices().next_back().map_or(0, |(i, _)| i);
            }
            lines.push(format!("{}...", rest[..end].trim_end()));
            break;
        }
        let cut = match (space.filter(|&at| at > 0), between) {
            (Some(at), Some(end)) => at.max(end),
            (Some(at), None) => at,
            (None, Some(end)) => end,
            (None, None) => fit.max(rest.chars().next().map_or(1, char::len_utf8)),
        };
        lines.push(rest[..cut].trim_end().to_string());
        rest = rest[cut..].trim_start();
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[cfg(windows)]
pub mod render {
    use super::*;
    use reforge_shell::{
        Icon, Listing, ShellInfo, draw_icon,
        thumb_policy::{PREWARM_MAX_ITEMS, nearest_first},
        thumbnails::{
            ImageSource, PrewarmItem, ThumbBitmap, ThumbnailService, is_direct_wic_extension,
            is_thumbnail_extension,
        },
    };
    use reforge_ui::{Canvas, TextRenderer, theme};
    use reforge_win::media_meta::{file_ext_lower, is_video_extension};

    use crate::film_strip;
    use crate::selection::Selection;
    use reforge_shell::content_spec::{ContentSpec, Prop, content_columns};

    /// The font Content rows draw item names in: DirectWrite ClearType, Segoe UI 15 px with
    /// natural (unhinted) advances, which is what stock's widths and glyph sizes match (measured
    /// with `--text-fit` against six stock names; GDI at 14 or 15 px is 10 percent too narrow or
    /// too wide). GDI 14 px is the fallback when DirectWrite cannot be created.
    pub struct ContentNameFont {
        modern: Option<reforge_ui::modern_text::ModernText>,
        fallback: TextRenderer,
    }

    impl ContentNameFont {
        fn new() -> ContentNameFont {
            // Live Stock Win11 Build 26300 draws Content filenames with the exact GDI ClearType
            // ramp (25, 72, 113, 151, 186, 221, 255) matching `Typ:` / `Größe:` / `Änderungsdatum:`.
            ContentNameFont {
                modern: None,
                fallback: TextRenderer::new("Segoe UI", 15),
            }
        }

        pub fn width(&self, text: &str) -> i32 {
            match &self.modern {
                Some(m) => m
                    .width(text)
                    .map_or_else(|_| self.fallback.width(text), |w| w.round() as i32),
                None => self.fallback.width(text),
            }
        }

        /// Shorten `text` with an ellipsis so it fits `avail` pixels.
        pub fn fit(&self, text: &str, avail: i32) -> String {
            if self.width(text) <= avail {
                return text.to_string();
            }
            let chars: Vec<char> = text.chars().collect();
            for n in (0..chars.len()).rev() {
                let candidate: String = chars[..n].iter().collect::<String>() + "\u{2026}";
                if self.width(&candidate) <= avail {
                    return candidate;
                }
            }
            "\u{2026}".to_string()
        }

        /// Draw with the top left of the text box at (x, y) in drawing coordinates, leaving
        /// every pixel outside `clip` as it was. `origin_x` converts drawing x to canvas pixels.
        pub fn draw(
            &self,
            canvas: &mut Canvas,
            (x, y): (i32, i32),
            text: &str,
            rgb: u32,
            clip: (i32, i32, i32, i32),
            origin_x: i32,
        ) {
            let Some(modern) = &self.modern else {
                self.fallback
                    .draw_clipped(canvas.hdc(), x, y, text, rgb, clip);
                return;
            };
            let origin_y = -canvas.origin().1;
            let (px, py) = (x - origin_x, y - origin_y);
            let text_w = self.width(text) + 8;
            let bounds = (
                (px - 4).max(0),
                (py - 2).max(0),
                (px + text_w).min(canvas.width),
                (py + 26).min(canvas.height),
            );
            let keep = (
                clip.0 - origin_x,
                clip.1 - origin_y,
                clip.2 - origin_x,
                clip.3 - origin_y,
            );
            let stride = canvas.width as usize;
            // Pixels the text box covers outside the clip, put back after drawing.
            let mut saved: Vec<(usize, u32)> = Vec::new();
            for yy in bounds.1..bounds.3 {
                for xx in bounds.0..bounds.2 {
                    if xx < keep.0 || xx >= keep.2 || yy < keep.1 || yy >= keep.3 {
                        let at = yy as usize * stride + xx as usize;
                        saved.push((at, canvas.pixels()[at]));
                    }
                }
            }
            // Direct2D applies the canvas's viewport origin itself, so it takes drawing
            // coordinates, not canvas pixels.
            if modern
                .draw_direct(canvas, x as f32, y as f32, text, rgb)
                .is_err()
            {
                self.fallback
                    .draw_clipped(canvas.hdc(), x, y, text, rgb, clip);
            }
            let pixels = canvas.pixels_mut();
            for (at, value) in saved {
                pixels[at] = value;
            }
        }
    }

    thread_local! {
        /// Content rows draw the item name in this font; everything else in the list is 12 px.
        static CONTENT_NAME_TEXT: std::cell::RefCell<Option<ContentNameFont>> = const { std::cell::RefCell::new(None) };
    }

    /// Run `f` with the font Content rows draw names in.
    pub fn with_content_name_font<R>(f: impl FnOnce(&ContentNameFont) -> R) -> R {
        CONTENT_NAME_TEXT.with(|slot| {
            if slot.borrow().is_none() {
                slot.replace(Some(ContentNameFont::new()));
            }
            f(slot.borrow().as_ref().expect("initialized above"))
        })
    }

    /// Drop the WARP-backed font before the software renderer and COM apartment shut down.
    pub(crate) fn release_content_font() {
        CONTENT_NAME_TEXT.with(|slot| drop(slot.take()));
    }

    /// The name Windows knows the file by: a namespace item's display name may leave out the
    /// extension that decides its type (a shortcut on the Desktop).
    fn file_name<'a>(path: &'a str, name: &'a str) -> &'a str {
        if path.starts_with("pidl:") {
            return name;
        }
        path.rsplit('\\')
            .next()
            .filter(|file| !file.is_empty())
            .unwrap_or(name)
    }

    /// The text a Content row shows for `prop`, or `None` when the item has none (or it is not
    /// read yet: the window repaints when it arrives).
    fn content_value(
        shell: &mut ShellInfo,
        prop: &Prop,
        entry: &reforge_shell::Entry,
        name: &str,
        path: &str,
        is_dir: bool,
        is_recent: bool,
    ) -> Option<String> {
        match prop {
            Prop::TypeText => {
                Some(shell.type_name(file_name(path, name), is_dir)).filter(|t| !t.is_empty())
            }
            Prop::Modified => {
                (entry.modified != 0).then(|| reforge_shell::date_time(entry.modified))
            }
            Prop::Size => (!is_dir).then(|| {
                if is_recent {
                    crate::polish::format_kb_size(entry.size)
                } else {
                    reforge_shell::size(entry.size)
                }
            }),
            Prop::FolderPath | Prop::Named(_) => {
                if path.starts_with("pidl:") {
                    return None;
                }
                shell
                    .prop_texts(path, entry.modified, &[prop.canonical()])
                    .pop()
                    .flatten()
            }
        }
    }

    /// The label Windows gives `prop` ("Typ", "Änderungsdatum", "Länge"), in the user's language.
    fn content_label(shell: &mut ShellInfo, prop: &Prop) -> String {
        shell.prop_label(prop.canonical()).unwrap_or_else(|| {
            prop.canonical()
                .rsplit('.')
                .next()
                .unwrap_or("")
                .to_string()
        })
    }

    /// Selection and focus frame of an icon cell: 1 px subtle border with 4 px rounded corners.
    struct Frame {
        fill: Option<u32>,
        edge: u32,
    }

    /// The selection of a list without keyboard focus (see `sel_dim`).
    const DIM: Frame = Frame {
        fill: Some(crate::sel_dim::FILL),
        edge: crate::sel_dim::EDGE,
    };

    /// Fill the pixels of `(x, y, w, h)` inside `clip`.
    fn put_clipped(
        canvas: &mut Canvas,
        (x, y, w, h): (i32, i32, i32, i32),
        clip: (i32, i32, i32, i32),
        rgb: u32,
    ) {
        let (x0, y0) = (x.max(clip.0), y.max(clip.1));
        let (x1, y1) = ((x + w).min(clip.2), (y + h).min(clip.3));
        if x0 < x1 && y0 < y1 {
            canvas.fill_rect(x0, y0, x1 - x0, y1 - y0, rgb);
        }
    }

    /// Set the same corner pixels in all four corners, given as offsets from the corner.
    fn put_corners(
        canvas: &mut Canvas,
        (x, y, w, h): (i32, i32, i32, i32),
        clip: (i32, i32, i32, i32),
        pixels: &[(i32, i32, u32)],
    ) {
        for &(dx, dy, rgb) in pixels {
            for px in [x + dx, x + w - 1 - dx] {
                for py in [y + dy, y + h - 1 - dy] {
                    put_clipped(canvas, (px, py, 1, 1), clip, rgb);
                }
            }
        }
    }

    /// A one pixel ring just inside `(x, y, w, h)`.
    fn put_ring(
        canvas: &mut Canvas,
        (x, y, w, h): (i32, i32, i32, i32),
        clip: (i32, i32, i32, i32),
        rgb: u32,
    ) {
        put_clipped(canvas, (x, y, w, 1), clip, rgb);
        put_clipped(canvas, (x, y + h - 1, w, 1), clip, rgb);
        put_clipped(canvas, (x, y, 1, h), clip, rgb);
        put_clipped(canvas, (x + w - 1, y, 1, h), clip, rgb);
    }

    /// The outline stock keeps on the focused item when it is not selected, in Details and the
    /// icon views alike (measured 2026-12-24). `bare` adds the faint inner line stock shows over
    /// the plain list.
    pub(crate) fn draw_focus_outline(
        canvas: &mut Canvas,
        rect: (i32, i32, i32, i32),
        clip: (i32, i32, i32, i32),
        bare: bool,
    ) {
        let (x, y, w, h) = rect;
        put_ring(canvas, rect, clip, 0xf3f3f3);
        if bare {
            put_ring(canvas, (x + 1, y + 1, w - 2, h - 2), clip, 0x1d1d1d);
            put_corners(canvas, rect, clip, &[(1, 1, 0x2f2f2f)]);
        }
        put_corners(
            canvas,
            rect,
            clip,
            &[(0, 0, 0x636363), (1, 0, 0xe2e2e2), (0, 1, 0xe2e2e2)],
        );
    }

    /// A selected item, as in Details: the focused one grey with a light edge, the others lighter
    /// grey with stock's blue edge.
    fn draw_selected_cell(
        canvas: &mut Canvas,
        rect: (i32, i32, i32, i32),
        clip: (i32, i32, i32, i32),
        fill: u32,
        focused: bool,
    ) {
        // The edge, the corner pixel, the two beside it and the one inside it.
        let [edge, corner, beside, inside] = if focused {
            [0xc3c3c3, 0xebebeb, 0xc7c7c7, 0x737373]
        } else {
            [0x60cdff, 0x315667, 0x5abfed, 0x5a5a5a]
        };
        put_clipped(canvas, rect, clip, fill);
        put_ring(canvas, rect, clip, edge);
        put_corners(
            canvas,
            rect,
            clip,
            &[
                (0, 0, corner),
                (1, 0, beside),
                (0, 1, beside),
                (1, 1, inside),
            ],
        );
    }

    /// The flat rounded box under the pointer in the icon views; `ha` is how far it has faded in.
    fn draw_hover_cell(
        canvas: &mut Canvas,
        rect: (i32, i32, i32, i32),
        clip: (i32, i32, i32, i32),
        ha: f32,
    ) {
        use crate::hover::blend_rgb;
        let at = |rgb| blend_rgb(theme::LIST_BG, rgb, ha);
        put_clipped(canvas, rect, clip, at(0x4d4d4d));
        put_corners(
            canvas,
            rect,
            clip,
            &[
                (0, 0, at(0x2a2a2a)),
                (1, 0, at(0x494949)),
                (0, 1, at(0x494949)),
            ],
        );
    }

    fn draw_frame(
        canvas: &mut Canvas,
        (x, y, w, h): (i32, i32, i32, i32),
        clip: (i32, i32, i32, i32),
        f: &Frame,
    ) {
        use crate::hover::blend_rgb;
        if w <= 0 || h <= 0 {
            return;
        }
        let put = |canvas: &mut Canvas, px: i32, py: i32, pw: i32, ph: i32, rgb: u32| {
            let (x0, y0) = (px.max(clip.0), py.max(clip.1));
            let (x1, y1) = ((px + pw).min(clip.2), (py + ph).min(clip.3));
            if x0 < x1 && y0 < y1 {
                canvas.fill_rect(x0, y0, x1 - x0, y1 - y0, rgb);
            }
        };
        let bg = theme::LIST_BG;
        if let Some(fill) = f.fill {
            put(canvas, x + 1, y + 1, w - 2, h - 2, fill);
            // Straight border edges between the 4 px rounded corners.
            put(canvas, x + 4, y, w - 8, 1, f.edge);
            put(canvas, x + 4, y + h - 1, w - 8, 1, f.edge);
            put(canvas, x, y + 4, 1, h - 8, f.edge);
            put(canvas, x + w - 1, y + 4, 1, h - 8, f.edge);
            // Fill the inner shoulder pixels right beside the 4 px corners so no gaps show.
            put(canvas, x + 2, y + 1, w - 4, 1, fill);
            put(canvas, x + 2, y + h - 2, w - 4, 1, fill);
            put(canvas, x + 1, y + 2, 1, h - 4, fill);
            put(canvas, x + w - 2, y + 2, 1, h - 4, fill);
        } else {
            put(canvas, x + 4, y, w - 8, 1, f.edge);
            put(canvas, x + 4, y + h - 1, w - 8, 1, f.edge);
            put(canvas, x, y + 4, 1, h - 8, f.edge);
            put(canvas, x + w - 1, y + 4, 1, h - 8, f.edge);
        }
        // Anti-aliased 4x4 corner pixels for a smooth radius-4 hairline border.
        let inner_bg = f.fill.unwrap_or(bg);
        let corner: [(i32, i32, u32); 9] = [
            (0, 0, bg),
            (1, 0, bg),
            (0, 1, bg),
            (2, 0, blend_rgb(bg, f.edge, 0.35)),
            (0, 2, blend_rgb(bg, f.edge, 0.35)),
            (3, 0, blend_rgb(bg, f.edge, 0.85)),
            (0, 3, blend_rgb(bg, f.edge, 0.85)),
            (1, 1, blend_rgb(inner_bg, f.edge, 0.85)),
            (2, 1, blend_rgb(inner_bg, f.edge, 0.90)),
        ];
        let extra: [(i32, i32, u32); 1] = [(1, 2, blend_rgb(inner_bg, f.edge, 0.90))];
        if w >= 8 && h >= 8 {
            for (dx, dy, rgb) in corner.into_iter().chain(extra) {
                put(canvas, x + dx, y + dy, 1, 1, rgb);
                put(canvas, x + w - 1 - dx, y + dy, 1, 1, rgb);
                put(canvas, x + dx, y + h - 1 - dy, 1, 1, rgb);
                put(canvas, x + w - 1 - dx, y + h - 1 - dy, 1, 1, rgb);
            }
        }
    }

    /// Lays one of stock's fitted film strips over the video frame whose origin is `(x, y)`
    /// (see `film_strip.rs`).
    fn draw_film_strip(
        canvas: &mut Canvas,
        (x, y): (i32, i32),
        strip: &film_strip::Strip,
        clip: (i32, i32, i32, i32),
        origin_x: i32,
    ) {
        let origin_y = -canvas.origin().1;
        let stride = canvas.width;
        let height = canvas.height;
        let pixels = canvas.pixels_mut();
        for ty in 0..strip.h {
            let py = y + ty;
            let cy = py - origin_y;
            if py < clip.1 || py >= clip.3 || cy < 0 || cy >= height {
                continue;
            }
            for tx in 0..strip.w {
                let Some((alpha, grey)) = strip.overlay(tx, ty) else {
                    continue;
                };
                let px = x + tx;
                let cx = px - origin_x;
                if px < clip.0 || px >= clip.2 || cx < 0 || cx >= stride {
                    continue;
                }
                let p = &mut pixels[(cy * stride + cx) as usize];
                let ch = |v: u32| film_strip::blend(v, alpha, grey);
                *p = (ch((*p >> 16) & 0xff) << 16) | (ch((*p >> 8) & 0xff) << 8) | ch(*p & 0xff);
            }
        }
    }

    /// Drop shadow stock draws around picture thumbnails: black with measured alpha values.
    /// Large icons were measured over the selection background and checked over the list
    /// background. Medium and Extra large were measured over the list background only, and their
    /// corners are the product of the two edges, which is an approximation.
    fn thumb_shadow(
        canvas: &mut Canvas,
        mode: ViewMode,
        (x, y, w, h): (i32, i32, i32, i32),
        clip: (i32, i32, i32, i32),
        origin_x: i32,
    ) {
        // Right of the picture (columns w, w+1, w+2), by row from y-1; later rows are the last.
        const SIDE: [[u8; 3]; 5] = [
            [8, 5, 0],
            [23, 11, 5],
            [44, 23, 8],
            [60, 31, 11],
            [68, 34, 11],
        ];
        // Bottom right: columns w-1, w, w+1, w+2 for rows h, h+1, h+2.
        const CORNER: [[u8; 4]; 3] = [[60, 44, 23, 8], [31, 23, 11, 5], [11, 8, 5, 0]];
        let origin_y = -canvas.origin().1;
        let stride = canvas.width;
        let height = canvas.height;
        let pixels = canvas.pixels_mut();
        let mut dim = |px: i32, py: i32, a: u8| {
            if a == 0 || px < clip.0 || px >= clip.2 || py < clip.1 || py >= clip.3 {
                return;
            }
            let cx = px - origin_x;
            let cy = py - origin_y;
            if cx < 0 || cx >= stride || cy < 0 || cy >= height {
                return;
            }
            let p = &mut pixels[(cy * stride + cx) as usize];
            let keep = 255 - u32::from(a);
            let ch = |v: u32| (v * keep + 127) / 255;
            *p = (ch((*p >> 16) & 0xff) << 16) | (ch((*p >> 8) & 0xff) << 8) | ch(*p & 0xff);
        };
        if mode != ViewMode::LargeIcons {
            // (alpha by distance from the right and bottom edges, percent of it by position from
            // the top or left end, alpha of the faint top and left line)
            let (far, ramp, near): (&[u8], &[u32], u8) = if mode == ViewMode::MediumIcons {
                (&[71, 31], &[0, 30, 85, 100], 0)
            } else {
                (&[82, 61, 41, 20, 10], &[30, 45, 60, 75, 85, 90, 100], 10)
            };
            let at = |t: i32| ramp[(t.max(0) as usize).min(ramp.len() - 1)];
            for (k, &a) in far.iter().enumerate() {
                for j in 0..h {
                    dim(x + w + k as i32, y + j, (u32::from(a) * at(j) / 100) as u8);
                }
                for i in 0..w {
                    dim(x + i, y + h + k as i32, (u32::from(a) * at(i) / 100) as u8);
                }
                for (m, &b) in far.iter().enumerate() {
                    let corner = u32::from(a) * u32::from(b) / u32::from(far[0]);
                    dim(x + w + k as i32, y + h + m as i32, corner as u8);
                }
            }
            if near > 0 {
                for i in 0..w {
                    dim(x + i, y - 1, near);
                }
                for j in 0..h {
                    dim(x - 1, y + j, near);
                }
            }
            return;
        }
        // Top and left edges: one faint row and column.
        for i in 0..=w + 1 {
            let a = match i {
                0 => 5,
                1 => 8,
                i if i == w => 8,
                i if i == w + 1 => 5,
                _ => 11,
            };
            if i < w {
                dim(x + i, y - 1, a);
            }
        }
        for j in 0..=h + 1 {
            let a = match j {
                0 => 5,
                1 => 8,
                j if j == h => 8,
                j if j == h + 1 => 5,
                _ => 11,
            };
            dim(x - 1, y + j, a);
        }
        for j in -1..h {
            let row = SIDE[(j + 1).min(4) as usize];
            for (k, &a) in row.iter().enumerate() {
                dim(x + w + k as i32, y + j, a);
            }
        }
        for i in 0..w - 1 {
            let col = SIDE[(i + 1).min(4) as usize];
            for (k, &a) in col.iter().enumerate() {
                dim(x + i, y + h + k as i32, a);
            }
        }
        for (j, row) in CORNER.iter().enumerate() {
            for (k, &a) in row.iter().enumerate() {
                dim(x + w - 1 + k as i32, y + h + j as i32, a);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint_non_details(
        canvas: &mut Canvas,
        grid: &Grid,
        listing: &Listing,
        selection: &Selection,
        scroll: (i32, i32),
        scroll_dir: i32,
        text: &TextRenderer,
        shell: &mut ShellInfo,
        thumbs: Option<&ThumbnailService>,
        mut small_icon_for: impl FnMut(&mut ShellInfo, usize) -> Option<Icon>,
        full_path_for: impl Fn(usize) -> String,
        localized_names: &std::collections::HashMap<String, String>,
        show_extensions: bool,
        origin_x: i32,
        hover: &crate::hover::HoverEngine,
        dirty: Option<crate::hover::DirtyRect>,
    ) {
        use crate::hover::{HoverTarget, blend_rgb, intersect_rect};

        let (mode, pane_left, pane_right, pane_bottom) =
            (grid.mode, grid.left, grid.right, grid.bottom);
        let pane_rect = (pane_left, HEADER_LINE_Y, pane_right, pane_bottom);
        let clear_rect = match dirty {
            Some(d) => match intersect_rect(d, pane_rect) {
                Some(r) => r,
                None => return,
            },
            None => pane_rect,
        };

        canvas.fill_rect(
            clear_rect.0,
            clear_rect.1,
            clear_rect.2 - clear_rect.0,
            clear_rect.3 - clear_rect.1,
            theme::LIST_BG,
        );
        if clear_rect.1 <= HEADER_LINE_Y {
            canvas.fill_rect(
                clear_rect.0,
                HEADER_LINE_Y,
                clear_rect.2 - clear_rect.0,
                1,
                theme::HEADER_LINE,
            );
        }

        if listing.is_empty() {
            return;
        }
        let query_rect = (
            clear_rect.0.max(pane_left) + scroll.0,
            clear_rect.1.max(ITEMS_TOP) + scroll.1,
            clear_rect.2.min(pane_right) + scroll.0,
            clear_rect.3.min(pane_bottom) + scroll.1,
        );
        let spec = icon_spec(mode);

        for i in grid.items_in_doc_rect(query_rect) {
            let (dx0, dy0, dx1, dy1) = grid.item_rect(i);
            let (x0, y0, x1, y1) = (
                dx0 - scroll.0,
                dy0 - scroll.1,
                dx1 - scroll.0,
                dy1 - scroll.1,
            );
            let w = x1 - x0;
            let h = y1 - y0;
            let sx0 = x0.max(pane_left);
            let sy0 = y0.max(ITEMS_TOP);
            let sx1 = x1.min(pane_right);
            let sy1 = y1.min(pane_bottom);
            if sx0 >= sx1 || sy0 >= sy1 {
                continue;
            }
            let clip = (sx0, sy0, sx1, sy1);
            // In partial dirty-rect mode, clear the whole redrawn cell so text never double-blends.
            if dirty.is_some() {
                canvas.fill_rect(sx0, sy0, sx1 - sx0, sy1 - sy0, theme::LIST_BG);
            }
            let ha = hover.alpha_for(HoverTarget::ListItem(i));
            let selected = selection.rows.contains(&i);
            let focused = selection.focus == Some(i);
            let (fx, fy, fw, fh) = if mode == ViewMode::Content {
                content_frame(pane_left, pane_right, y0)
            } else {
                (x0, y0, w, h)
            };
            let frame_clip = if mode == ViewMode::Content {
                (sx0, fy.max(ITEMS_TOP - 1), pane_right, sy1)
            } else {
                clip
            };
            if crate::filework::edited_row() == Some(i) && !crate::sel_dim::is_dim() {
                draw_selected_cell(canvas, (fx, fy, fw, fh), frame_clip, 0x626262, false);
            } else if selected {
                if crate::sel_dim::is_dim() {
                    draw_frame(canvas, (fx, fy, fw, fh), frame_clip, &DIM);
                } else {
                    let cell = (fx, fy, fw, fh);
                    let base = if focused { 0x505050 } else { 0x626262 };
                    let fill = blend_rgb(base, 0x5c5c5c, ha);
                    draw_selected_cell(canvas, cell, frame_clip, fill, focused);
                }
            } else {
                if ha > 0.0 {
                    let cell = if mode == ViewMode::Content {
                        (fx, fy, fw, fh)
                    } else {
                        let top = sy0.max(fy);
                        (fx, top, fw, (sy1 - top).min(fh))
                    };
                    draw_hover_cell(canvas, cell, frame_clip, ha);
                }
                if focused && !crate::sel_dim::is_dim() {
                    draw_focus_outline(canvas, (fx, fy, fw, fh), frame_clip, ha == 0.0);
                }
            }

            let entry = *listing.entry(i);
            let name = listing.name(i);
            let label = if entry.is_dir() {
                localized_names.get(&name).map_or_else(
                    || crate::polish::display_name(&name, true, show_extensions),
                    String::as_str,
                )
            } else {
                crate::polish::display_name(&name, false, show_extensions)
            };
            paint_item_contents(
                canvas,
                grid,
                i,
                mode,
                spec,
                (x0, y0, w, h),
                clip,
                clear_rect.2.min(pane_right),
                &entry,
                &name,
                label,
                text,
                shell,
                thumbs,
                &mut small_icon_for,
                &full_path_for,
                origin_x,
                selected,
                false,
            );
        }

        // Prefetch ~2.5 screenfuls ahead in scroll_dir and ~0.5 screenfuls behind on full paints.
        if dirty.is_none()
            && let Some(thumbs) = thumbs
            && !matches!(mode, ViewMode::List | ViewMode::SmallIcons)
        {
            const MAX_PREFETCH_ITEMS: usize = 160;
            let view_h = (pane_bottom - ITEMS_TOP).max(1);
            let ahead_h = view_h * 5 / 2;
            let behind_h = view_h / 2;
            let vis_x0 = pane_left + scroll.0;
            let vis_y0 = ITEMS_TOP + scroll.1;
            let vis_x1 = pane_right + scroll.0;
            let vis_y1 = pane_bottom + scroll.1;
            let (ahead_rect, behind_rect) = if scroll_dir >= 0 {
                (
                    (vis_x0, vis_y1, vis_x1, vis_y1 + ahead_h),
                    (vis_x0, (vis_y0 - behind_h).max(ITEMS_TOP), vis_x1, vis_y0),
                )
            } else {
                (
                    (vis_x0, (vis_y0 - ahead_h).max(ITEMS_TOP), vis_x1, vis_y0),
                    (vis_x0, vis_y1, vis_x1, vis_y1 + behind_h),
                )
            };
            let mut ahead = grid.items_in_doc_rect(ahead_rect);
            if scroll_dir < 0 {
                // Enqueue rows nearest the top edge of the viewport first when scrolling up.
                ahead.reverse();
            }
            let behind = grid.items_in_doc_rect(behind_rect);
            let mut sent = 0usize;
            for i in ahead.into_iter().chain(behind) {
                if sent >= MAX_PREFETCH_ITEMS {
                    break;
                }
                let entry = *listing.entry(i);
                let name = listing.name(i);
                let path = full_path_for(i);
                if enqueue_prefetch_for_item(thumbs, mode, spec, &path, &name, &entry) {
                    sent += 1;
                }
            }
            maybe_prewarm_folder(thumbs, mode, spec, listing, &full_path_for, || {
                grid.items_in_doc_rect((vis_x0, vis_y0, vis_x1, vis_y1))
                    .first()
                    .copied()
                    .unwrap_or(0)
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint_grouped_non_details(
        canvas: &mut Canvas,
        grouped: &GroupedGrid,
        listing: &Listing,
        selection: &Selection,
        scroll_y: i32,
        scroll_dir: i32,
        text: &TextRenderer,
        shell: &mut ShellInfo,
        thumbs: Option<&ThumbnailService>,
        mut small_icon_for: impl FnMut(&mut ShellInfo, usize) -> Option<Icon>,
        full_path_for: impl Fn(usize) -> String,
        localized_names: &std::collections::HashMap<String, String>,
        show_extensions: bool,
        origin_x: i32,
        hover: &crate::hover::HoverEngine,
        dirty: Option<crate::hover::DirtyRect>,
    ) {
        use crate::hover::{HoverTarget, blend_rgb, intersect_rect};

        let (pane_left, pane_right, pane_bottom) = (grouped.left, grouped.right, grouped.bottom);
        let pane_rect = (pane_left, HEADER_LINE_Y, pane_right, pane_bottom);
        let clear_rect = match dirty {
            Some(d) => match intersect_rect(d, pane_rect) {
                Some(r) => r,
                None => return,
            },
            None => pane_rect,
        };
        canvas.fill_rect(
            clear_rect.0,
            clear_rect.1,
            clear_rect.2 - clear_rect.0,
            clear_rect.3 - clear_rect.1,
            theme::LIST_BG,
        );
        if clear_rect.1 <= HEADER_LINE_Y {
            canvas.fill_rect(
                clear_rect.0,
                HEADER_LINE_Y,
                clear_rect.2 - clear_rect.0,
                1,
                theme::HEADER_LINE,
            );
        }

        let pane_clip = (
            clear_rect.0.max(pane_left),
            clear_rect.1.max(ITEMS_TOP),
            clear_rect.2.min(pane_right),
            clear_rect.3.min(pane_bottom),
        );
        if pane_clip.0 >= pane_clip.2 || pane_clip.1 >= pane_clip.3 {
            return;
        }

        let eff_mode = if grouped.mode == ViewMode::List {
            ViewMode::SmallIcons
        } else {
            grouped.mode
        };
        let spec = icon_spec(eff_mode);
        for sec in &grouped.sections {
            let hy = sec.header_y - scroll_y;
            if hy + crate::grouping::GROUP_ICON_HEADER_H > pane_clip.1 && hy < pane_clip.3 {
                crate::grouping::draw_group_header_clean(
                    canvas,
                    pane_left,
                    pane_right,
                    hy,
                    &sec.label,
                    sec.collapsed,
                    pane_clip,
                );
            }
            let Some(grid) = &sec.grid else { continue };
            let dy = sec.items_top - grid.items_origin_y();
            let query_rect = (
                pane_clip.0,
                pane_clip.1 + scroll_y - dy,
                pane_clip.2,
                pane_clip.3 + scroll_y - dy,
            );
            for local in grid.items_in_doc_rect(query_rect) {
                let i = sec.indices[local];
                let (dx0, dy0, dx1, dy1) = grid.item_rect(local);
                let (x0, y0, x1, y1) = (dx0, dy0 + dy - scroll_y, dx1, dy1 + dy - scroll_y);
                let w = x1 - x0;
                let h = y1 - y0;
                let sx0 = x0.max(pane_clip.0);
                let sy0 = y0.max(pane_clip.1);
                let sx1 = x1.min(pane_clip.2);
                let sy1 = y1.min(pane_clip.3);
                if sx0 >= sx1 || sy0 >= sy1 {
                    continue;
                }
                let clip = (sx0, sy0, sx1, sy1);
                if dirty.is_some() {
                    canvas.fill_rect(sx0, sy0, sx1 - sx0, sy1 - sy0, theme::LIST_BG);
                }
                let ha = hover.alpha_for(HoverTarget::ListItem(i));
                let selected = selection.rows.contains(&i);
                let focused = selection.focus == Some(i);
                let (fx, fy, fw, fh) = if eff_mode == ViewMode::Content {
                    content_frame(grid.left, grid.right, y0)
                } else {
                    (x0, y0, w, h)
                };
                let frame_clip = if eff_mode == ViewMode::Content {
                    (sx0, fy.max(pane_clip.1), grid.right.min(pane_clip.2), sy1)
                } else {
                    clip
                };
                if crate::filework::edited_row() == Some(i) && !crate::sel_dim::is_dim() {
                    draw_selected_cell(canvas, (fx, fy, fw, fh), frame_clip, 0x626262, false);
                } else if selected {
                    if crate::sel_dim::is_dim() {
                        draw_frame(canvas, (fx, fy, fw, fh), frame_clip, &DIM);
                    } else {
                        let cell = (fx, fy, fw, fh);
                        let base = if focused { 0x505050 } else { 0x626262 };
                        let fill = blend_rgb(base, 0x5c5c5c, ha);
                        draw_selected_cell(canvas, cell, frame_clip, fill, focused);
                    }
                } else {
                    if ha > 0.0 {
                        let cell = if eff_mode == ViewMode::Content {
                            (fx, fy, fw, fh)
                        } else {
                            let top = sy0.max(fy);
                            (fx, top, fw, (sy1 - top).min(fh))
                        };
                        draw_hover_cell(canvas, cell, frame_clip, ha);
                    }
                    if focused && !crate::sel_dim::is_dim() {
                        draw_focus_outline(canvas, (fx, fy, fw, fh), frame_clip, ha == 0.0);
                    }
                }

                let entry = *listing.entry(i);
                let name = listing.name(i);
                let label = if entry.is_dir() {
                    localized_names.get(&name).map_or_else(
                        || crate::polish::display_name(&name, true, show_extensions),
                        String::as_str,
                    )
                } else {
                    crate::polish::display_name(&name, false, show_extensions)
                };
                paint_item_contents(
                    canvas,
                    grid,
                    local,
                    eff_mode,
                    spec,
                    (x0, y0, w, h),
                    clip,
                    pane_clip.2,
                    &entry,
                    &name,
                    label,
                    text,
                    shell,
                    thumbs,
                    &mut |sh, _local| small_icon_for(sh, i),
                    &|_| full_path_for(i),
                    origin_x,
                    selected,
                    true,
                );
            }
        }

        if dirty.is_none()
            && let Some(thumbs) = thumbs
            && !matches!(eff_mode, ViewMode::List | ViewMode::SmallIcons)
        {
            const MAX_PREFETCH_ITEMS: usize = 160;
            let view_h = (pane_bottom - ITEMS_TOP).max(1);
            let ahead_h = view_h * 5 / 2;
            let behind_h = view_h / 2;
            let vis_y0 = ITEMS_TOP + scroll_y;
            let vis_y1 = pane_bottom + scroll_y;
            let (ahead_rect, behind_rect) = if scroll_dir >= 0 {
                (
                    (pane_left, vis_y1, pane_right, vis_y1 + ahead_h),
                    (
                        pane_left,
                        (vis_y0 - behind_h).max(ITEMS_TOP),
                        pane_right,
                        vis_y0,
                    ),
                )
            } else {
                (
                    (
                        pane_left,
                        (vis_y0 - ahead_h).max(ITEMS_TOP),
                        pane_right,
                        vis_y0,
                    ),
                    (pane_left, vis_y1, pane_right, vis_y1 + behind_h),
                )
            };
            let mut ahead = grouped.items_in_doc_rect(ahead_rect);
            if scroll_dir < 0 {
                ahead.reverse();
            }
            let behind = grouped.items_in_doc_rect(behind_rect);
            let mut sent = 0usize;
            for i in ahead.into_iter().chain(behind) {
                if sent >= MAX_PREFETCH_ITEMS {
                    break;
                }
                let entry = *listing.entry(i);
                let name = listing.name(i);
                let path = full_path_for(i);
                if enqueue_prefetch_for_item(thumbs, eff_mode, spec, &path, &name, &entry) {
                    sent += 1;
                }
            }
            maybe_prewarm_folder(thumbs, eff_mode, spec, listing, &full_path_for, || {
                grouped
                    .items_in_doc_rect((pane_left, vis_y0, pane_right, vis_y1))
                    .first()
                    .copied()
                    .unwrap_or(0)
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_item_contents(
        canvas: &mut Canvas,
        grid: &Grid,
        i: usize,
        mode: ViewMode,
        spec: Option<IconSpec>,
        (x0, y0, w, h): (i32, i32, i32, i32),
        clip: (i32, i32, i32, i32),
        pane_clip_right: i32,
        entry: &reforge_shell::Entry,
        name: &str,
        label: &str,
        text: &TextRenderer,
        shell: &mut ShellInfo,
        thumbs: Option<&ThumbnailService>,
        small_icon_for: &mut impl FnMut(&mut ShellInfo, usize) -> Option<Icon>,
        full_path_for: &impl Fn(usize) -> String,
        origin_x: i32,
        selected: bool,
        grouped: bool,
    ) {
        let x1 = x0 + w;
        let y1 = y0 + h;
        let mut entry = *entry;
        if crate::cut_state::any() && crate::cut_state::is_cut(&full_path_for(i)) {
            // A cut item is drawn like a hidden one: half transparent.
            entry.attrs |= 0x2;
        }
        let compressed = !entry.is_dir() && entry.attrs & 0x0800 != 0;
        {
            if let Some(s) = spec {
                let path = full_path_for(i);
                let ext = item_extension(&path, name);
                let is_shortcut = crate::polish::show_shortcut_overlay(grid.is_recent)
                    && !entry.is_dir()
                    && ext == "lnk";
                let media =
                    !entry.is_dir() && (is_thumbnail_extension(&ext) || path.starts_with("pidl:"));
                let want_async = needs_async_thumbnail(&path, &ext, entry.is_dir());
                // Keep the 96 px request for every Large video aspect ratio.
                let video = media && mode == ViewMode::LargeIcons && is_video_extension(&ext);
                let want = if media && !video { s.thumb } else { s.icon };
                let mut bmp = if want_async {
                    request_item_bitmap_or_fallback(thumbs, &path, name, &entry, want)
                } else {
                    None
                };
                if want_async
                    && want != s.icon
                    && bmp.as_ref().is_some_and(|b| b.source == ImageSource::Icon)
                {
                    // No thumbnail for this file: draw its icon at the icon size.
                    bmp = request_item_bitmap_or_fallback(thumbs, &path, name, &entry, s.icon);
                }
                // A portrait video is a picture to stock: take the picture sized thumbnail.
                let portrait = bmp
                    .as_ref()
                    .is_some_and(|b| b.source != ImageSource::Icon && b.h > b.w);
                if video && portrait {
                    let picture =
                        request_item_bitmap_or_fallback(thumbs, &path, name, &entry, s.thumb);
                    if let Some(picture) = picture.filter(|b| b.source != ImageSource::Icon) {
                        bmp = Some(picture);
                    }
                }
                let video = video && !portrait;
                if let Some(bmp) = bmp {
                    if media && bmp.source != ImageSource::Icon {
                        let bx = x0 + s.thumb_at.0 + (s.thumb - bmp.w) / 2;
                        let text_top = grid.text_top(i);
                        let bottom = if text_top < s.text_top {
                            text_top - picture_gap(mode)
                        } else {
                            s.thumb_at.1 + s.thumb
                        };
                        let by = if mode == ViewMode::LargeIcons && (bmp.video || video) {
                            y0 + (bottom - bmp.h).max(3)
                        } else {
                            y0 + bottom - bmp.h
                        };
                        if !bmp.video && !video {
                            thumb_shadow(canvas, mode, (bx, by, bmp.w, bmp.h), clip, origin_x);
                        }
                        let frame = if mode == ViewMode::LargeIcons && (bmp.video || video) {
                            film_strip::WideFrame::large(bmp.w, bmp.h)
                        } else if bmp.video {
                            film_strip::WideFrame::for_video(bmp.w, bmp.h)
                        } else {
                            None
                        };
                        let by = if mode == ViewMode::MediumIcons
                            && frame.is_some()
                            && text_top < s.text_top
                        {
                            by - 2
                        } else {
                            by
                        };
                        // Stock frames a video thumbnail like film in Large icons, and for
                        // 4:3 and 16:9 the frames were measured whole.
                        let strip = (mode == ViewMode::LargeIcons && (bmp.video || video))
                            .then(|| film_strip::fitted((bmp.w, bmp.h)))
                            .flatten()
                            .map(|strip| {
                                let at = if std::ptr::eq(strip, &film_strip::STANDARD) {
                                    // The box starts one right of and one above the thumbnail.
                                    (
                                        x0 + film_strip::CELL_AT.0 + 1,
                                        y0 + film_strip::CELL_AT.1 - 1,
                                    )
                                } else {
                                    (bx + 2, by - 3)
                                };
                                (strip, at)
                            });
                        let box_of = |left: i32, top: i32, w: i32, h: i32| {
                            (
                                clip.0.max(left),
                                clip.1.max(top),
                                clip.2.min(left + w),
                                clip.3.min(top + h),
                            )
                        };
                        let (picture_at, picture_clip) = if let Some((strip, (fx, fy))) = strip {
                            let at = strip.picture_at;
                            ((fx + at.0, fy + at.1), box_of(fx, fy, strip.w, strip.h))
                        } else {
                            let framed = frame
                                .as_ref()
                                .map_or(clip, |f| box_of(bx + f.dx, by + f.dy, f.w, f.h));
                            ((bx, by), framed)
                        };
                        blit_thumb(
                            canvas,
                            &bmp,
                            picture_at.0,
                            picture_at.1,
                            picture_clip,
                            entry.is_hidden(),
                            origin_x,
                        );
                        if let Some((strip, at)) = strip {
                            draw_film_strip(canvas, at, strip, clip, origin_x);
                        }
                        if let Some(frame) = frame {
                            let left = bx + frame.dx;
                            let top = by + frame.dy;
                            for py in top.max(clip.1)..(top + frame.h).min(clip.3) {
                                for px in left.max(clip.0)..(left + frame.w).min(clip.2) {
                                    if let Some(grey) = frame.grey(px - left, py - top) {
                                        canvas.fill_rect(px, py, 1, 1, u32::from(grey) * 0x010101);
                                    }
                                }
                            }
                        }
                    } else {
                        let bx = x0 + s.icon_at.0 + (s.icon - bmp.w) / 2;
                        let by = y0 + s.icon_at.1 + (s.icon - bmp.h) / 2;
                        blit_thumb(canvas, &bmp, bx, by, clip, entry.is_hidden(), origin_x);
                        if is_shortcut {
                            draw_shortcut_overlay(
                                canvas,
                                shell,
                                (bx, by, bmp.w, bmp.h),
                                clip,
                                entry.is_hidden(),
                                origin_x,
                            );
                        }
                    }
                    if compressed && let Some(icon) = small_icon_for(shell, i) {
                        compressed_overlay(
                            canvas,
                            shell,
                            (icon, name),
                            (x0 + s.icon_at.0, y0 + s.icon_at.1, s.icon),
                            clip,
                            entry.is_hidden(),
                            origin_x,
                        );
                    }
                } else if let Some(icon) = small_icon_for(shell, i) {
                    draw_shell_icon_sized(
                        canvas,
                        shell,
                        &icon,
                        x0 + s.icon_at.0,
                        y0 + s.icon_at.1,
                        s.icon,
                        clip,
                        entry.is_hidden(),
                        is_shortcut,
                        origin_x,
                    );
                }

                let lines = wrap_name(label, s.wrap_w, s.max_lines, |t| text.width(t));
                for (n, line) in lines.iter().enumerate() {
                    let ly = y0 + grid.text_top(i) + n as i32 * LINE_H;
                    let lx = x0 + (w - text.width(line) + 1).div_euclid(2);
                    text.draw_clipped(canvas.hdc(), lx, ly, line, theme::TEXT_PRIMARY, clip);
                }
                return;
            }

            match mode {
                ViewMode::List | ViewMode::SmallIcons => {
                    if let Some(icon) = small_icon_for(shell, i) {
                        let iy = y0 + (h - 16) / 2;
                        draw_icon(&icon, canvas.hdc(), x0 + ROW_ICON_X, iy, entry.is_hidden());
                    }
                    let tx = x0 + ROW_TEXT_X;
                    let ty = y0 + (h - LINE_H) / 2;
                    let fitted = text.fit_end_ellipsis(label, (x1 - tx - LIST_TEXT_PAD).max(8));
                    text.draw_clipped(canvas.hdc(), tx, ty, &fitted, theme::TEXT_PRIMARY, clip);
                }
                ViewMode::Tiles => {
                    let path = full_path_for(i);
                    let ext = item_extension(&path, name);
                    let is_shortcut = crate::polish::show_shortcut_overlay(grid.is_recent)
                        && !entry.is_dir()
                        && ext == "lnk";
                    let media = !entry.is_dir()
                        && !grid.is_apps_folder
                        && (is_thumbnail_extension(&ext) || path.starts_with("pidl:"));
                    let want_async = needs_async_thumbnail(&path, &ext, entry.is_dir());
                    let want = ROW_PREVIEW;
                    let bmp = if want_async {
                        request_item_bitmap_or_fallback(thumbs, &path, name, &entry, want)
                    } else {
                        None
                    };

                    if let Some(bmp) = bmp {
                        if media && bmp.source != ImageSource::Icon {
                            let bmp = fit_preview(bmp, TILE_THUMB);
                            let bx = x0 + TILE_THUMB_AT.0 + (TILE_THUMB - bmp.w) / 2;
                            let by = y0 + TILE_THUMB_AT.1 + (TILE_THUMB - bmp.h) / 2;
                            if !bmp.video {
                                let rect = (bx, by, bmp.w, bmp.h);
                                thumb_shadow(canvas, ViewMode::MediumIcons, rect, clip, origin_x);
                            }
                            blit_thumb(canvas, &bmp, bx, by, clip, entry.is_hidden(), origin_x);
                        } else {
                            let bx = x0 + TILE_ICON_AT.0 + (TILE_ICON_SIZE - bmp.w) / 2;
                            let by = y0 + TILE_ICON_AT.1 + (TILE_ICON_SIZE - bmp.h) / 2;
                            blit_thumb(canvas, &bmp, bx, by, clip, entry.is_hidden(), origin_x);
                            if is_shortcut {
                                draw_shortcut_overlay(
                                    canvas,
                                    shell,
                                    (bx, by, bmp.w, bmp.h),
                                    clip,
                                    entry.is_hidden(),
                                    origin_x,
                                );
                            }
                        }
                        if compressed && let Some(icon) = small_icon_for(shell, i) {
                            let (dx, dy) = TILE_ICON_AT;
                            compressed_overlay(
                                canvas,
                                shell,
                                (icon, name),
                                (x0 + dx, y0 + dy, ROW_PREVIEW),
                                clip,
                                entry.is_hidden(),
                                origin_x,
                            );
                        }
                    } else if let Some(icon) = small_icon_for(shell, i) {
                        draw_shell_icon_sized(
                            canvas,
                            shell,
                            &icon,
                            x0 + TILE_ICON_AT.0,
                            y0 + TILE_ICON_AT.1,
                            TILE_ICON_SIZE,
                            clip,
                            entry.is_hidden(),
                            is_shortcut,
                            origin_x,
                        );
                    }

                    // Up to two name lines, then the lines of the file type's tile list (the type,
                    // length of a video, description of a program, ...), three lines at most. Folders
                    // and archives list only a title, so they show the name alone.
                    let mut lines: Vec<(String, u32)> =
                        wrap_name(label, TILE_WRAP_W, 2, |t| text.width(t))
                            .into_iter()
                            .map(|l| (l, theme::TEXT_PRIMARY))
                            .collect();
                    // A shell folder says itself what its rows show under the name.
                    if let Some(own) = shell.row_tiles.as_ref().map(|r| r.get(i)) {
                        for value in own.into_iter().flatten() {
                            if lines.len() >= 3 {
                                break;
                            }
                            lines.push((
                                text.fit_end_ellipsis(value, TILE_WRAP_W),
                                theme::TEXT_SECONDARY,
                            ));
                        }
                    } else {
                        let info = shell.ext_info(file_name(&path, name), entry.is_dir());
                        for prop in &info.tile {
                            if lines.len() >= 3 {
                                break;
                            }
                            if let Some(value) = content_value(
                                shell,
                                prop,
                                &entry,
                                name,
                                &path,
                                entry.is_dir(),
                                grid.is_recent,
                            ) {
                                lines.push((
                                    text.fit_end_ellipsis(&value, TILE_WRAP_W),
                                    theme::TEXT_SECONDARY,
                                ));
                            }
                        }
                    }
                    let all_primary = lines.iter().all(|(_, c)| *c == theme::TEXT_PRIMARY);
                    let mut ly = y0 + tile_text_top_offset(lines.len(), all_primary);
                    for (n, (line, color)) in lines.iter().enumerate() {
                        if n > 0 {
                            // A wrapped name stays at the name's own line height.
                            ly += if *color == theme::TEXT_PRIMARY {
                                LINE_H
                            } else {
                                TILE_LINE_H
                            };
                        }
                        text.draw_clipped(canvas.hdc(), x0 + TILE_TEXT_X, ly, line, *color, clip);
                    }
                }
                ViewMode::Content => {
                    let path = full_path_for(i);
                    let ext = item_extension(&path, name);
                    let is_shortcut = crate::polish::show_shortcut_overlay(grid.is_recent)
                        && !entry.is_dir()
                        && ext == "lnk";
                    let media = !entry.is_dir()
                        && !grid.is_apps_folder
                        && (is_thumbnail_extension(&ext) || path.starts_with("pidl:"));
                    let want_async = needs_async_thumbnail(&path, &ext, entry.is_dir());
                    // Stock fits a picture in a 45 px box one pixel above the 48 px icon box.
                    let want = ROW_PREVIEW;
                    let bmp = if want_async {
                        request_item_bitmap_or_fallback(thumbs, &path, name, &entry, want)
                    } else {
                        None
                    };

                    let (ix, iy) = (x0 + CONTENT_ICON_AT.0, y0 + CONTENT_ICON_AT.1);
                    if let Some(bmp) = bmp {
                        if media && bmp.source != ImageSource::Icon {
                            let bmp = fit_preview(bmp, CONTENT_THUMB);
                            let bx = ix + (CONTENT_THUMB - bmp.w) / 2;
                            let by = iy - 1 + (CONTENT_THUMB - bmp.h + 1) / 2;
                            blit_thumb(canvas, &bmp, bx, by, clip, entry.is_hidden(), origin_x);
                        } else {
                            let bx = ix + (CONTENT_ICON_SIZE - bmp.w) / 2;
                            let by = iy + (CONTENT_ICON_SIZE - bmp.h) / 2;
                            blit_thumb(canvas, &bmp, bx, by, clip, entry.is_hidden(), origin_x);
                            if is_shortcut {
                                draw_shortcut_overlay(
                                    canvas,
                                    shell,
                                    (bx, by, bmp.w, bmp.h),
                                    clip,
                                    entry.is_hidden(),
                                    origin_x,
                                );
                            }
                        }
                        if compressed && let Some(icon) = small_icon_for(shell, i) {
                            let (dx, dy) = CONTENT_ICON_AT;
                            compressed_overlay(
                                canvas,
                                shell,
                                (icon, name),
                                (x0 + dx, y0 + dy, ROW_PREVIEW),
                                clip,
                                entry.is_hidden(),
                                origin_x,
                            );
                        }
                    } else if let Some(icon) = small_icon_for(shell, i) {
                        draw_shell_icon_sized(
                            canvas,
                            shell,
                            &icon,
                            ix,
                            iy,
                            CONTENT_ICON_SIZE,
                            clip,
                            entry.is_hidden(),
                            is_shortcut,
                            origin_x,
                        );
                    }

                    let tx = x0 + CONTENT_TEXT_X;
                    let info = shell.ext_info(file_name(&path, name), entry.is_dir());
                    let search = grid.search;
                    let spec = if search {
                        ContentSpec::search(info.kind)
                    } else {
                        ContentSpec::browse(info.kind)
                    };
                    // Stock expands Content rows into the scrollbar lane whenever no vertical
                    // scrollbar is visible (both search and regular browse views), aligning
                    // right-column metadata and dividers 17 px further right on 1280 px.
                    let scrollbar_extra = if grid.max_scroll().1 == 0 {
                        GRID_SCROLLBAR_W
                    } else {
                        0
                    };
                    let eff_w = w + scrollbar_extra;
                    let cols = content_columns(eff_w + CONTENT_LIST_PAD);
                    let middle_x = x0 + 1 + cols.middle_x;
                    let right_x = x0 + 1 + cols.right_x;
                    let right_w = (x0 + eff_w - 8 - right_x).max(20);
                    let has_middle_line1 = cols.middle_w > 0 && spec.middle[0].is_some();
                    let name_right = if has_middle_line1 { middle_x } else { right_x } - 12;
                    with_content_name_font(|font| {
                        let n = font.fit(label, (name_right - tx).max(40));
                        font.draw(
                            canvas,
                            (tx, y0 + CONTENT_NAME_Y),
                            &n,
                            theme::TEXT_PRIMARY,
                            clip,
                            origin_x,
                        );
                    });
                    let is_dir = entry.is_dir();
                    let line = |canvas: &mut Canvas,
                                shell: &mut ShellInfo,
                                prop: &Prop,
                                x: i32,
                                row: usize,
                                avail: i32| {
                        let Some(value) =
                            content_value(shell, prop, &entry, name, &path, is_dir, grid.is_recent)
                        else {
                            return;
                        };
                        let y = y0 + CONTENT_LINE_Y[row];
                        if matches!(prop, Prop::FolderPath) {
                            let v = text.fit_end_ellipsis(&value, avail);
                            text.draw_clipped(canvas.hdc(), x, y, &v, theme::TEXT_PRIMARY, clip);
                            return;
                        }
                        let label = content_label(shell, prop);
                        // The value starts 4 px after the colon on Stock (measured err=0.00 on
                        // Abmessungen, Größe, Änderungsdatum); GDI lacks the +1 px DirectWrite
                        // kerning pair on "Ty" in "Typ:", so keep "Typ:"'s value aligned.
                        let head = format!("{label}:");
                        let ty_kern = i32::from(matches!(prop, Prop::TypeText));
                        let lw = text.width(&head) + CONTENT_VALUE_GAP + ty_kern;
                        if lw >= avail {
                            let v = text.fit_end_ellipsis(&head, avail);
                            text.draw_clipped(canvas.hdc(), x, y, &v, CONTENT_LABEL_COLOR, clip);
                            return;
                        }
                        text.draw_clipped(canvas.hdc(), x, y, &head, CONTENT_LABEL_COLOR, clip);
                        let v = text.fit_end_ellipsis(&value, avail - lw);
                        text.draw_clipped(canvas.hdc(), x + lw, y, &v, theme::TEXT_PRIMARY, clip);
                    };
                    if let Some(prop) = &spec.subtitle {
                        line(
                            canvas,
                            shell,
                            prop,
                            tx,
                            1,
                            (name_right.max(right_x - 12)) - tx,
                        );
                    }
                    if cols.middle_w > 0 {
                        for (row, prop) in spec.middle.iter().enumerate() {
                            if let Some(prop) = prop {
                                line(canvas, shell, prop, middle_x, row, cols.middle_w);
                            }
                        }
                    }
                    for (row, prop) in spec.right.iter().enumerate() {
                        if let Some(prop) = prop {
                            line(canvas, shell, prop, right_x, row, right_w);
                        }
                    }
                    // x 18..=948 in a 975 px pane; stock omits the trailing divider on the last
                    // search result row, and extends dividers across the scrollbar lane when no
                    // scrollbar is shown.
                    let dy = y1 - 1;
                    let div_clip_r = if scrollbar_extra > 0 {
                        pane_clip_right
                    } else {
                        clip.2
                    };
                    let (dx0, dx1) = ((x0 + 20).max(clip.0), (x0 + eff_w).min(div_clip_r));
                    let show_divider =
                        !selected && !grouped && (!search || i + 1 < grid.item_count());
                    if show_divider && dy >= clip.1 && dy < clip.3 && dx0 < dx1 {
                        canvas.fill_rect(dx0, dy, dx1 - dx0, 1, CONTENT_DIVIDER_COLOR);
                    }
                }
                _ => {}
            }
        }
    }

    /// Room between a picture and its name in a shortened row.
    fn picture_gap(mode: ViewMode) -> i32 {
        if mode == ViewMode::MediumIcons { 4 } else { 8 }
    }

    /// The name top stock gives a row whose tallest content is this picture, in the modes where
    /// picture rows shrink (Medium and Extra large, measured; Large keeps its height).
    pub(crate) fn picture_text_top(mode: ViewMode, bmp: &ThumbBitmap) -> Option<u16> {
        let extra = match mode {
            ViewMode::MediumIcons
                if bmp.video && film_strip::WideFrame::for_video(bmp.w, bmp.h).is_some() =>
            {
                10
            }
            ViewMode::MediumIcons => 8,
            // A video's film strip reaches lower than its picture.
            ViewMode::ExtraLargeIcons if bmp.video => 27,
            ViewMode::ExtraLargeIcons => 16,
            _ => return None,
        };
        u16::try_from(bmp.h + extra).ok()
    }

    /// Name top for grouped icon views, where Stock Windows 11 26300 also shortens picture-only
    /// rows inside Large Icons groups (such as `Letzten Monat`).
    pub(crate) fn grouped_picture_text_top(mode: ViewMode, bmp: &ThumbBitmap) -> Option<u16> {
        if mode == ViewMode::LargeIcons && !bmp.video {
            return u16::try_from(bmp.h + 12).ok();
        }
        picture_text_top(mode, bmp)
    }

    pub(crate) fn item_extension(path: &str, name: &str) -> String {
        file_ext_lower(if path.starts_with("pidl:") {
            name
        } else {
            path
        })
    }

    /// Thumbnail bitmaps bypass the normal path-specific system icon. Recover only the
    /// pixels Windows adds for the compression badge, leaving the preview underneath intact.
    fn compressed_overlay(
        canvas: &mut Canvas,
        shell: &mut ShellInfo,
        (icon, name): (Icon, &str),
        (x, y, size): (i32, i32, i32),
        clip: (i32, i32, i32, i32),
        ghost: bool,
        origin_x: i32,
    ) {
        // Windows may bake the arrows into a separate system image index. In that case
        // ask for the undecorated extension icon, without looking up another real file.
        let plain = if icon.overlay > 0 {
            Icon { overlay: 0, ..icon }
        } else {
            let (Some(plain), true) = shell.icon_or_placeholder("", name, false) else {
                return;
            };
            if plain.index == icon.index {
                return;
            }
            plain
        };
        let Some(marked) = shell.sized_icon_bitmap(&icon, size) else {
            return;
        };
        let Some(base) = shell.sized_icon_bitmap(&plain, size) else {
            return;
        };
        if (marked.w, marked.h) != (base.w, base.h) {
            return;
        }
        // Limit the mask to the upper-right quadrant so a lower-left
        // shortcut badge cannot overwrite the thumbnail.
        let w = marked.w / 2;
        let h = marked.h / 2;
        let mut bgra = Vec::with_capacity((w * h) as usize);
        for row in 0..h {
            let end = ((row + 1) * marked.w) as usize;
            for k in end - w as usize..end {
                let p = marked.bgra[k];
                bgra.push(if p == base.bgra[k] { 0 } else { p });
            }
        }
        let badge = ThumbBitmap {
            w,
            h,
            source: ImageSource::Icon,
            opaque: false,
            video: false,
            bgra,
        };
        blit_thumb(canvas, &badge, x + size - w, y, clip, ghost, origin_x);
    }

    /// The shared 45 px request deliberately enlarges tiny images for Medium.
    /// Request a native preview for the two row views, then only shrink to fit.
    const ROW_PREVIEW: i32 = 48;
    fn fit_preview(bmp: std::sync::Arc<ThumbBitmap>, bound: i32) -> std::sync::Arc<ThumbBitmap> {
        if bmp.w.max(bmp.h) > bound {
            std::sync::Arc::new(bmp.scaled_into(bound))
        } else {
            bmp
        }
    }

    /// Draw Windows' real shortcut arrow overlay badge (`SIID_LINK`) at the bottom-left corner
    /// of an icon rectangle in Medium/Large/ExtraLarge/Tiles/Content views.
    fn draw_shortcut_overlay(
        canvas: &mut Canvas,
        shell: &mut ShellInfo,
        icon_rect: (i32, i32, i32, i32),
        clip: (i32, i32, i32, i32),
        ghost: bool,
        origin_x: i32,
    ) {
        let (ix, iy, iw, ih) = icon_rect;
        if let Some(ov) = shell.link_overlay_for_icon(iw) {
            blit_thumb(canvas, &ov, ix, iy + ih - ov.h, clip, ghost, origin_x);
        }
    }

    /// Draw a full-size shell icon centered inside `(box_x, box_y, box_size, box_size)`.
    /// Uses the cached BGRA extraction from `SHIL_LARGE` / `SHIL_EXTRALARGE` / `SHIL_JUMBO` so
    /// every folder and file renders crisp at its target size on frame 1.
    #[allow(clippy::too_many_arguments)]
    fn draw_shell_icon_sized(
        canvas: &mut Canvas,
        shell: &mut ShellInfo,
        icon: &Icon,
        box_x: i32,
        box_y: i32,
        box_size: i32,
        clip: (i32, i32, i32, i32),
        ghost: bool,
        is_shortcut: bool,
        origin_x: i32,
    ) {
        let (bx, by, bw, bh) = if let Some(bmp) = shell.sized_icon_bitmap(icon, box_size) {
            let bx = box_x + (box_size - bmp.w) / 2;
            let by = box_y + (box_size - bmp.h) / 2;
            blit_thumb(canvas, &bmp, bx, by, clip, ghost, origin_x);
            (bx, by, bmp.w, bmp.h)
        } else {
            reforge_shell::draw_sized_icon(icon, canvas.hdc(), box_x, box_y, box_size, ghost);
            (box_x, box_y, box_size, box_size)
        };
        if is_shortcut && icon.overlay == 0 {
            draw_shortcut_overlay(canvas, shell, (bx, by, bw, bh), clip, ghost, origin_x);
        }
    }

    pub(crate) fn needs_async_thumbnail(path: &str, ext: &str, is_dir: bool) -> bool {
        if is_dir || path.starts_with("pidl:") || is_thumbnail_extension(ext) {
            return true;
        }
        matches!(
            ext,
            "exe"
                | "lnk"
                | "ico"
                | "cur"
                | "ani"
                | "icl"
                | "scr"
                | "url"
                | "msi"
                | "dll"
                | "ttf"
                | "otf"
                | "ttc"
                | "woff"
                | "woff2"
        )
    }

    pub(crate) fn request_item_bitmap(
        thumbs: Option<&ThumbnailService>,
        path: &str,
        name: &str,
        entry: &reforge_shell::Entry,
        size: i32,
    ) -> Option<std::sync::Arc<ThumbBitmap>> {
        let thumbs = thumbs?;
        let is_dir = entry.is_dir();
        let ext = if is_dir {
            String::new()
        } else {
            item_extension(path, name)
        };
        if !needs_async_thumbnail(path, &ext, is_dir) {
            return None;
        }
        let is_media = is_thumbnail_extension(&ext) || path.starts_with("pidl:");
        let thumbnail_first = is_dir || is_media;
        let fallback_to_icon = !is_dir;
        thumbs
            .get_or_request_with_fallback(
                path,
                path,
                size,
                entry.modified,
                &ext,
                thumbnail_first,
                fallback_to_icon,
            )
            .0
            .flatten()
    }

    pub(crate) fn request_item_bitmap_or_fallback(
        thumbs: Option<&ThumbnailService>,
        path: &str,
        name: &str,
        entry: &reforge_shell::Entry,
        size: i32,
    ) -> Option<std::sync::Arc<ThumbBitmap>> {
        let thumbs = thumbs?;
        let is_dir = entry.is_dir();
        let ext = if is_dir {
            String::new()
        } else {
            item_extension(path, name)
        };
        if !needs_async_thumbnail(path, &ext, is_dir) {
            return None;
        }
        let is_media = is_thumbnail_extension(&ext) || path.starts_with("pidl:");
        let thumbnail_first = is_dir || is_media;
        let fallback_to_icon = !is_dir;
        let (exact, fallback) = thumbs.get_or_request_with_fallback(
            path,
            path,
            size,
            entry.modified,
            &ext,
            thumbnail_first,
            fallback_to_icon,
        );
        exact.flatten().or(fallback)
    }

    pub(crate) fn prefetch_item_bitmap(
        thumbs: Option<&ThumbnailService>,
        path: &str,
        name: &str,
        entry: &reforge_shell::Entry,
        size: i32,
    ) -> bool {
        let Some(thumbs) = thumbs else {
            return false;
        };
        let is_dir = entry.is_dir();
        let ext = if is_dir {
            String::new()
        } else {
            item_extension(path, name)
        };
        if !needs_async_thumbnail(path, &ext, is_dir) {
            return false;
        }
        let is_media = is_thumbnail_extension(&ext) || path.starts_with("pidl:");
        let thumbnail_first = is_dir || is_media;
        let fallback_to_icon = !is_dir;
        thumbs.prefetch(
            path,
            path,
            size,
            entry.modified,
            &ext,
            thumbnail_first,
            fallback_to_icon,
        );
        true
    }

    /// Thumbnail or icon size the view draws an item at in `mode`, or `None` when the mode does
    /// not show one. One place decides it so prefetch and pre-warming use the same cache keys.
    fn wanted_thumb_size(
        mode: ViewMode,
        spec: Option<IconSpec>,
        media: bool,
        ext: &str,
    ) -> Option<i32> {
        if let Some(s) = spec {
            let video = media && mode == ViewMode::LargeIcons && is_video_extension(ext);
            return Some(if media && !video { s.thumb } else { s.icon });
        }
        match mode {
            ViewMode::Tiles | ViewMode::Content => Some(ROW_PREVIEW),
            _ => None,
        }
    }

    fn enqueue_prefetch_for_item(
        thumbs: &ThumbnailService,
        mode: ViewMode,
        spec: Option<IconSpec>,
        path: &str,
        name: &str,
        entry: &reforge_shell::Entry,
    ) -> bool {
        let ext = item_extension(path, name);
        let media = !entry.is_dir() && (is_thumbnail_extension(&ext) || path.starts_with("pidl:"));
        let Some(want) = wanted_thumb_size(mode, spec, media, &ext) else {
            return false;
        };
        prefetch_item_bitmap(Some(thumbs), path, name, entry, want)
    }

    /// Hand the folder's still uncached images to the idle pre-warmer, once per folder and
    /// thumbnail size. Does nothing when the view does not draw image thumbnails, or when the
    /// pre-warmer was already given this folder.
    fn maybe_prewarm_folder(
        thumbs: &ThumbnailService,
        mode: ViewMode,
        spec: Option<IconSpec>,
        listing: &Listing,
        full_path_for: &impl Fn(usize) -> String,
        anchor: impl FnOnce() -> usize,
    ) {
        let Some(size) = wanted_thumb_size(mode, spec, true, "png") else {
            return;
        };
        if !thumbs.prewarm_wanted(size) {
            return;
        }
        let mut items = Vec::new();
        for i in nearest_first(listing.len(), anchor()) {
            if items.len() >= PREWARM_MAX_ITEMS {
                break;
            }
            if listing.entry(i).is_dir() {
                continue;
            }
            let extension = file_ext_lower(&listing.name(i));
            // `ico` goes through the shell; everything else WIC decodes directly is fair game.
            if extension == "ico" || !is_direct_wic_extension(&extension) {
                continue;
            }
            items.push(PrewarmItem {
                path: full_path_for(i),
                extension,
                modified: listing.entry(i).modified,
            });
        }
        thumbs.prewarm_folder(items, size);
    }

    pub(crate) fn play_badge(canvas: &mut Canvas, x: i32, y: i32, clip: (i32, i32, i32, i32)) {
        for row in 0i32..14 {
            let inset = (3 - row.min(13 - row)).max(0);
            let left = (x + inset).max(clip.0);
            let right = (x + 22 - inset).min(clip.2);
            if left < right && (clip.1..clip.3).contains(&(y + row)) {
                canvas.fill_rect(left, y + row, right - left, 1, 0x292929);
            }
        }
        for col in 0i32..6 {
            let half = (6 - col) / 2;
            let top = (y + 6 - half).max(clip.1);
            let bottom = (y + 7 + half).min(clip.3);
            if top < bottom && (clip.0..clip.2).contains(&(x + 9 + col)) {
                canvas.fill_rect(x + 9 + col, top, 1, bottom - top, 0xf2f2f2);
            }
        }
    }

    pub(crate) fn blit_thumb(
        canvas: &mut Canvas,
        bmp: &ThumbBitmap,
        rx: i32,
        ry: i32,
        clip: (i32, i32, i32, i32),
        ghost: bool,
        origin_x: i32,
    ) {
        let origin_y = -canvas.origin().1;
        let x0 = rx.max(clip.0).max(origin_x);
        let y0 = ry.max(clip.1).max(origin_y);
        let x1 = (rx + bmp.w).min(clip.2).min(origin_x + canvas.width);
        let y1 = (ry + bmp.h).min(clip.3).min(origin_y + canvas.height);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let stride = canvas.width as usize;
        let width = (x1 - x0) as usize;
        let pixels = canvas.pixels_mut();
        let opaque = bmp.opaque && !ghost;
        for y in y0..y1 {
            let src = (y - ry) as usize * bmp.w as usize + (x0 - rx) as usize;
            let dst = (y - origin_y) as usize * stride + (x0 - origin_x) as usize;
            let source = &bmp.bgra[src..src + width];
            let dest = &mut pixels[dst..dst + width];
            if opaque {
                for (dst, &src) in dest.iter_mut().zip(source) {
                    *dst = src & 0x00ff_ffff;
                }
                continue;
            }
            for (dst, &p) in dest.iter_mut().zip(source) {
                let mut a = (p >> 24) & 0xff;
                if a == 0 {
                    continue;
                }
                if a == 255 && !ghost {
                    *dst = p & 0x00ff_ffff;
                    continue;
                }
                let mut r = (p >> 16) & 0xff;
                let mut g = (p >> 8) & 0xff;
                let mut b = p & 0xff;
                if ghost {
                    a /= 2;
                    r /= 2;
                    g /= 2;
                    b /= 2;
                }
                let background = *dst;
                let inv = 255 - a;
                let dr = (r + (((background >> 16) & 0xff) * inv + 127) / 255).min(255);
                let dg = (g + (((background >> 8) & 0xff) * inv + 127) / 255).min(255);
                let db = (b + ((background & 0xff) * inv + 127) / 255).min(255);
                *dst = (dr << 16) | (dg << 8) | db;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn grouped_blocks_follow_stock_spacing() {
        use crate::grouping::{GROUP_ICON_HEADER_H, GroupSection};
        let sections: Vec<GroupSection> = (0..2)
            .map(|i| GroupSection {
                key: format!("g{i}"),
                label: format!("G{i}"),
                subtitle: None,
                indices: vec![i],
            })
            .collect();
        let build =
            |mode| GroupedGrid::build(mode, 0, 975, 700, &sections, &Default::default(), |_| 1);
        // Header to first row: 1 px, 2 px in Content (measured on stock).
        for (mode, gap) in [(ViewMode::LargeIcons, 1), (ViewMode::Content, 2)] {
            let g = build(mode);
            let s = &g.sections[0];
            assert_eq!(s.items_top, s.header_y + GROUP_ICON_HEADER_H + gap);
        }
        // The second header sits below the first block, whatever the mode.
        let g = build(ViewMode::Content);
        assert!(g.sections[1].header_y > g.sections[0].items_top);
    }
    use super::*;

    fn grid(mode: ViewMode, len: usize, lines: impl FnMut(usize) -> i32) -> Grid {
        Grid::new(mode, PANE_X, 1592, 968, len, lines)
    }

    #[test]
    fn content_frame_reaches_past_the_divider_with_or_without_a_scrollbar() {
        for count in [1, 100] {
            let g = Grid::new(ViewMode::Content, 0, 975, 768, count, |_| 1);
            let (x, y, right, _) = g.item_rect(0);
            let (fx, fy, fw, fh) = content_frame(g.left, g.right, y);
            assert_eq!((fx, fy - 136, fx + fw, fh), (14, 6, 958, 60));
            assert_eq!((x + 20, right), (18, 949));
        }
    }

    #[test]
    fn content_hover_dirty_rect_covers_full_pill_width_and_top_pixel() {
        // Matches the 1260x800 dates capture: pane x 277..1252, row y 353..412, item x 275..1226.
        let dirty = content_hover_dirty_rect((275, 353, 1226, 412), 277, 1252, 776, ITEMS_TOP);
        assert_eq!(dirty, (277, 352, 1235, 412));
    }

    #[test]
    fn large_icons_match_the_measured_stock_layout() {
        let g = grid(ViewMode::LargeIcons, 21, |i| if i == 3 { 4 } else { 1 });
        assert_eq!(g.cols(), 12);
        assert_eq!(g.item_rect(0), (291, 142, 396, 258));
        assert_eq!(g.item_rect(3), (615, 142, 720, 303));
        // The next row starts below the tallest item of the first one.
        assert_eq!(g.item_rect(12), (291, 304, 396, 420));
        assert_eq!(g.max_scroll(), (0, 0));
        assert_eq!(g.item_at(300, 150, (0, 0)), Some(0));
        assert_eq!(g.item_at(397, 150, (0, 0)), None);
        assert_eq!(g.item_at(300, 290, (0, 0)), None);
        assert_eq!(g.item_at(620, 290, (0, 0)), Some(3));
    }

    #[test]
    fn a_scrollbar_narrows_the_column_pitch() {
        let g = grid(ViewMode::LargeIcons, 156, |_| 1);
        assert_eq!(g.cols(), 12);
        assert_eq!(g.item_rect(1).0, 291 + 107);
        // 13 rows of 116 with 1 px gaps, ending at the pane bottom.
        assert_eq!(g.max_scroll(), (0, 142 + 13 * 117 - 1 - 968));
        assert_eq!(g.ensure_visible(155, (0, 0)), (0, g.max_scroll().1));
    }

    #[test]
    fn grid_navigation_moves_by_cell_and_row() {
        let g = grid(ViewMode::LargeIcons, 30, |_| 1);
        let cols = g.cols();
        assert_eq!(g.step(Some(0), NavDir::Right), Some(1));
        assert_eq!(g.step(Some(0), NavDir::Down), Some(cols));
        assert_eq!(g.step(Some(cols), NavDir::Up), Some(0));
        assert_eq!(g.items_in_doc_rect((291, 142, 500, 200)), vec![0, 1]);
    }

    #[test]
    fn list_mode_flows_in_vertical_columns() {
        let mut names = Grid::new(ViewMode::List, PANE_X, 1252, 768, 21, |_| 750);
        names.hide_list_track();
        assert_eq!(names.step(Some(0), NavDir::Right), Some(19));
        let g = Grid::new(ViewMode::List, PANE_X, 900, 400, 50, |_| 1);
        let second = g.step(Some(0), NavDir::Right).unwrap_or(0);
        assert!(second >= 5);
        assert_eq!(g.step(Some(second), NavDir::Left), Some(0));
    }

    #[test]
    fn list_columns_are_as_wide_as_their_own_names() {
        // How many rows fit a column here, from a list of equal names.
        let plain = grid(ViewMode::List, 200, |_| 30);
        let left = plain.item_rect(0).0;
        let rows = (1..200)
            .find(|&i| plain.item_rect(i).0 != left)
            .expect("more than one column");
        // Three columns; only the second holds a long name.
        let g = grid(ViewMode::List, rows * 3, |i| {
            if i == rows + 2 { 90 } else { 30 }
        });
        let [first, second, third] = [0, rows, rows * 2].map(|i| g.item_rect(i));
        assert_eq!(second.0, first.2 + LIST_GAP_X);
        assert_eq!(second.2 - second.0, first.2 - first.0 + 60);
        assert_eq!(third.2 - third.0, first.2 - first.0);
        let at = |x: i32| g.item_at(x, first.1 + 1, (0, 0));
        assert_eq!(at(second.2 - 1), Some(rows));
        assert_eq!(at(second.2 + 1), None);
        assert_eq!(at(third.0), Some(rows * 2));
    }

    #[test]
    fn small_icons_and_list_match_the_measured_stock_layout() {
        let g = grid(ViewMode::SmallIcons, 21, |_| 1);
        assert_eq!(g.cols(), 4);
        assert_eq!(g.item_rect(0), (291, 142, 599, 172));
        assert_eq!(g.item_rect(5), (600, 173, 908, 203));
        let g = grid(ViewMode::List, 21, |_| 90);
        assert_eq!(g.item_rect(0), (291, 142, 437, 174));
        assert_eq!(g.item_rect(20), (291, 802, 437, 834));
        // 156 items need more width than the pane has, so the scrollbar takes a row.
        let g = grid(ViewMode::List, 156 * 2, |_| 90);
        assert_eq!(g.item_rect(24).0, 291 + 156);
    }

    #[test]
    fn rows_of_pictures_move_their_names_up() {
        let g = grid(ViewMode::ExtraLargeIcons, 8, |_| 1);
        assert_eq!(g.cols(), 4);
        assert_eq!(g.item_rect(4).1, 142 + 277);
        let g = g.with_picture_rows(&[(0, 210), (1, 210), (2, 199), (3, 199), (4, 199)]);
        assert_eq!(g.text_top(0), 210);
        assert_eq!(g.item_rect(0), (291, 142, 562, 370));
        assert_eq!(g.item_rect(4).1, 371);
        // One unknown item keeps its row at the full height.
        assert_eq!(g.text_top(4), 258);
    }

    #[test]
    fn tiles_match_the_measured_stock_layout() {
        let g = grid(ViewMode::Tiles, 21, |_| 1);
        assert_eq!(g.cols(), 5);
        assert_eq!(g.item_rect(0), (291, 142, 541, 194));
        assert_eq!(g.item_rect(6), (545, 198, 795, 250));
        assert_eq!(tile_text_top_offset(0, true), 9);
        assert_eq!(tile_text_top_offset(1, true), 9);
        assert_eq!(tile_text_top_offset(2, true), 2);
        assert_eq!(tile_text_top_offset(2, false), 10);
        assert_eq!(tile_text_top_offset(3, false), 2);
    }

    #[test]
    fn names_wrap_at_spaces_then_characters_and_end_in_dots() {
        let w = |s: &str| s.chars().count() as i32 * 10;
        assert_eq!(wrap_name("ab cd", 100, 4, w), ["ab cd"]);
        assert_eq!(
            wrap_name("report-2026-final (copy).txt", 170, 4, w),
            ["report-2026-final", "(copy).txt"]
        );
        assert_eq!(
            wrap_name("abcdefghij_klm", 100, 4, w),
            ["abcdefghij", "_klm"]
        );
        assert_eq!(
            wrap_name("aaaa bbbb cccc dddd eeee", 40, 3, w),
            ["aaaa", "bbbb", "c..."]
        );
    }

    #[test]
    fn korean_names_break_between_syllables_and_dots_follow_the_text_directly() {
        let w = |s: &str| s.chars().count() as i32 * 10;
        // Measured on stock: "한국어 파일.txt" in a narrow cell breaks after 파, not at the space.
        assert_eq!(
            wrap_name("한국어 파일.txt", 50, 4, w),
            ["한국어 파", "일.txt"]
        );
        // A Latin name keeps breaking at its spaces only.
        assert_eq!(wrap_name("aaa bbb ccc", 70, 4, w), ["aaa bbb", "ccc"]);
        // The last line never leaves a space in front of the dots.
        assert_eq!(wrap_name("aa bb cc dd ee ff", 60, 2, w), ["aa bb", "cc..."]);
    }
}
