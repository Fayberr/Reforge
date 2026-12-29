//! Windows 11 dark Fluent flyout popup menu.
//!
//! Geometry and colors are measured from stock Windows 11 build 26300 Explorer's dark `Anzeigen`
//! menu: `#2c2c2c` surface, 32 px item rows, 3 px separator slots (1 px `#3d3d3d` line), 2 px top
//! and bottom padding, 14 px Segoe UI Variable Regular labels, Windows `Segoe Fluent Icons` glyphs,
//! exact 6x6 anti-aliased radio dot, rounded hover pill (`#383838`), and DWM `DWMWCP_ROUND` outer
//! corners with `#121212` rim and native drop shadow.

use std::cmp::max;

pub const MENU_PAD_Y: i32 = 2;
pub const ITEM_H: i32 = 32;
pub const SEP_H: i32 = 3;
pub const QUICK_BAR_H: i32 = 44;
pub const QUICK_BTN_W: i32 = 36;
pub const QUICK_BTN_H: i32 = 32;
pub const QUICK_BTN_GAP: i32 = 4;
pub const QUICK_PAD_X: i32 = 8;
pub const QUICK_MAX_ACTIONS: usize = 5;
/// The labelled strip of stock's context menus: a panel of its own, 60 px tall, directly above the
/// menu (measured on the hidden desktop: the strip window's panel ends on the row where the menu's
/// panel begins; the "8" that shows in the window rectangles is the shadow offset).
pub const STRIP_H: i32 = 60;
/// The strip's panel is 2 px shorter than the block it takes: stock leaves a gap to the menu that
/// shows what is behind (measured on a stock capture, 2026-12-23).
pub const STRIP_PANEL_H: i32 = STRIP_H - 2;
/// Strip geometry, measured on stock through UI Automation (2026-12-23): a button is as wide as its
/// label's width rounded up (at least 56), 4 px lie before the first one, 7 px between two (with the 1 px
/// rule in the middle) and 6 px after the last. The highlight is 48 px tall, 6 px below the top.
pub const STRIP_MIN_BTN: i32 = 56;
pub const STRIP_LABEL_PAD: i32 = 0;
pub const STRIP_LEFT: i32 = 4;
pub const STRIP_GAP: i32 = 7;
pub const STRIP_RIGHT: i32 = 6;
/// A labelled strip inside the menu's own panel (the background menu with files on the clipboard,
/// measured 2026-12-25): the strip fills 58 px, a 1 px rule follows it, and the rows start 59 px
/// lower than in a menu without it.
pub const INLINE_STRIP_BAR_H: i32 = 59;
/// Its buttons are drawn one pixel to the right of those of the separate strip panel (measured
/// against the stock menu with a 1 px scan of the icon and the label).
const INLINE_STRIP_DX: i32 = 1;
const INLINE_STRIP_DY: i32 = 0;
pub const BG: u32 = 0x2c2c2c;
pub const HOVER_BG: u32 = 0x383838;
pub const PRESSED_BG: u32 = 0x323232;
pub const SEP_COLOR: u32 = 0x3d3d3d;
pub const TEXT_COLOR: u32 = 0xffffff;
pub const TEXT_DISABLED: u32 = 0x787878;
pub const QUICK_DISABLED_COLOR: u32 = 0x666666;
pub const SHORTCUT_COLOR: u32 = 0xa0a0a0;
pub const ICON_COLOR: u32 = 0xe0e0e0;
pub const BULLET_COLOR: u32 = 0xcfcfcf;
pub const CHEVRON_COLOR: u32 = 0xc3c3c3;
pub const SCROLL_TRACK: u32 = 0x2c2c2c;
pub const SCROLL_THUMB: u32 = 0x6a6a6a;

/// Coverage of the submenu chevron (U+E974) as stock draws it, derived from a capture of its
/// pixels on the menu surface: `(value - 44) / (195 - 44)`.
const CHEVRON_MASK: [[u8; 6]; 10] = [
    [66, 140, 0, 0, 0, 0],
    [34, 245, 159, 0, 0, 0],
    [0, 34, 245, 159, 0, 0],
    [0, 0, 34, 245, 159, 0],
    [0, 0, 0, 34, 245, 140],
    [0, 0, 0, 34, 245, 159],
    [0, 0, 34, 245, 159, 0],
    [0, 34, 245, 159, 0, 0],
    [34, 245, 159, 0, 0, 0],
    [66, 140, 0, 0, 0, 0],
];

/// Popup paints that did not reach the screen. Must stay 0 (`--flyout-selftest`).
static DROPPED_PAINTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Number of nested `flyout_menu::show` loops currently active.
static OPEN_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many popup paints were lost so far.
pub fn dropped_paints() -> usize {
    DROPPED_PAINTS.load(std::sync::atomic::Ordering::Relaxed)
}

/// True while any `flyout_menu::show` modal popup loop is active.
pub fn is_open() -> bool {
    OPEN_COUNT.load(std::sync::atomic::Ordering::Acquire) > 0
}

/// Decrements [`OPEN_COUNT`] on drop so early returns and unwinds never leave `is_open()` stuck.
#[cfg_attr(not(windows), allow(dead_code))]
struct OpenGuard;

#[cfg_attr(not(windows), allow(dead_code))]
impl OpenGuard {
    fn enter() -> Self {
        OPEN_COUNT.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        Self
    }
}

impl Drop for OpenGuard {
    fn drop(&mut self) {
        OPEN_COUNT.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

const PILL_INSET_X: i32 = 4;
const PILL_INSET_Y: i32 = 2;
const SHORTCUT_GAP: i32 = 24;
/// Stock's context menus keep 36 px between the longest label and its shortcut (measured on the
/// folder menu: 326 px wide with `Strg+Umschalttaste+C`).
const CONTEXT_SHORTCUT_GAP: i32 = 36;
/// Extra room below the last row of a context menu (measured: 5 px against 2 px in the View menu).
const CONTEXT_BOTTOM_EXTRA: i32 = 3;
/// A context menu without a strip starts its rows one pixel lower than one with a strip.
const CONTEXT_PLAIN_TOP_EXTRA: i32 = 1;
/// Stock draws the shortcuts of its context menus brighter than those of its other menus
/// (measured: ink sum 35,388 against 25,562 at `#a0a0a0`).
const CONTEXT_SHORTCUT_COLOR: u32 = 0xcecece;
const SCROLLBAR_W: i32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Indicator {
    None,
    Radio,
    Check,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    Separator,
    Item {
        id: usize,
        label: String,
        shortcut: Option<String>,
        icon: Option<char>,
        /// A vector icon drawn the way stock draws the View menu's icons (`menu_icons`).
        vicon: Option<crate::menu_icons::MenuIcon>,
        /// An application icon (an `HICON`) drawn in the icon slot, for "Öffnen".
        hicon: Option<isize>,
        indicator: Indicator,
        checked: bool,
        enabled: bool,
        submenu: Option<Vec<MenuEntry>>,
        /// Resource number (plus one) of a shell text shown as help after a short hover.
        help_id: Option<u32>,
    },
}

impl MenuEntry {
    pub fn item(id: usize, label: impl Into<String>) -> Self {
        Self::Item {
            id,
            label: label.into(),
            shortcut: None,
            icon: None,
            vicon: None,
            hicon: None,
            indicator: Indicator::None,
            checked: false,
            enabled: true,
            submenu: None,
            help_id: None,
        }
    }

    /// Show this shell text (resource number) as a tooltip after a short hover.
    pub fn help_id(mut self, id: Option<u32>) -> Self {
        if let Self::Item { help_id, .. } = &mut self {
            *help_id = id;
        }
        self
    }

    /// Draw this application icon (an `HICON`; the menu does not own it) in the icon slot.
    pub fn app_icon(mut self, handle: isize) -> Self {
        if let Self::Item { hicon, .. } = &mut self {
            *hicon = Some(handle);
        }
        self
    }

    pub fn shortcut(mut self, text: impl Into<String>) -> Self {
        if let Self::Item { shortcut, .. } = &mut self {
            *shortcut = Some(text.into());
        }
        self
    }

    pub fn icon(mut self, glyph: char) -> Self {
        if let Self::Item { icon, .. } = &mut self {
            *icon = Some(glyph);
        }
        self
    }

    pub fn vector_icon(mut self, icon: crate::menu_icons::MenuIcon) -> Self {
        if let Self::Item { vicon, .. } = &mut self {
            *vicon = Some(icon);
        }
        self
    }

    pub fn radio(mut self, is_checked: bool) -> Self {
        if let Self::Item {
            indicator, checked, ..
        } = &mut self
        {
            *indicator = Indicator::Radio;
            *checked = is_checked;
        }
        self
    }

    pub fn check(mut self, is_checked: bool) -> Self {
        if let Self::Item {
            indicator, checked, ..
        } = &mut self
        {
            *indicator = Indicator::Check;
            *checked = is_checked;
        }
        self
    }

    pub fn enabled(mut self, is_enabled: bool) -> Self {
        if let Self::Item { enabled, .. } = &mut self {
            *enabled = is_enabled;
        }
        self
    }

    pub fn submenu(mut self, entries: Vec<MenuEntry>) -> Self {
        if let Self::Item { submenu, .. } = &mut self {
            *submenu = Some(entries);
        }
        self
    }

    pub fn is_selectable(&self) -> bool {
        matches!(self, Self::Item { enabled: true, .. })
    }

    pub fn is_checked(&self) -> bool {
        matches!(self, Self::Item { checked: true, .. })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickAction {
    pub id: usize,
    pub glyph: char,
    pub label: String,
    pub enabled: bool,
    /// Baked icon of the labelled strip, used instead of the glyph when set.
    pub sprite: Option<crate::menu_icons::CtxIcon>,
    /// Stock leaves 2 px more after `Freigabe` than between the other buttons.
    pub wide_gap_after: bool,
}

impl QuickAction {
    pub fn new(id: usize, glyph: char, label: impl Into<String>) -> Self {
        Self {
            id,
            glyph,
            label: label.into(),
            enabled: true,
            sprite: None,
            wide_gap_after: false,
        }
    }

    pub fn wide_gap_after(mut self) -> Self {
        self.wide_gap_after = true;
        self
    }

    pub fn sprite(mut self, icon: crate::menu_icons::CtxIcon) -> Self {
        self.sprite = Some(icon);
        self
    }

    pub fn enabled(mut self, is_enabled: bool) -> Self {
        self.enabled = is_enabled;
        self
    }
}

#[derive(Clone, Debug)]
pub struct MenuSpec {
    pub entries: Vec<MenuEntry>,
    pub min_width: i32,
    /// Optional maximum popup width in pixels. When `None`, defaults to 480.
    pub max_width: Option<i32>,
    /// Optional maximum popup height in pixels. Taller menus cap to this height and scroll.
    pub max_height: Option<i32>,
    pub quick_actions: Vec<QuickAction>,
    /// Show the quick actions as stock's context menus do: a separate panel above the menu, eight
    /// pixels away from it, with a label under each icon.
    pub labeled_strip: bool,
    /// With `labeled_strip`: draw the quick actions inside the menu panel, above the rows and
    /// separated from them by a rule, instead of in a panel of their own.
    pub inline_strip: bool,
    /// The point passed to `show` is the menu's right edge instead of its left one (the "..."
    /// menu of the command bar hangs from the right edge of its button).
    pub anchor_right: bool,
    /// Heights of the separators in order (stock's context menu separators are 9 to 10 px, the
    /// ones of the View menu 3). Separators past the end of the list use `SEP_H`.
    pub separator_heights: Vec<i32>,
    /// The menu was opened with a key (Shift+F10, the menu key): the first entry has the keyboard
    /// focus frame and the access keys show as letter badges beside the entries.
    pub by_key: bool,
    /// The access key of each entry (same order as `entries`), the letter stock's menu shows.
    pub entry_keys: Vec<Option<char>>,
    /// The access key of each quick action.
    pub quick_keys: Vec<Option<char>>,
}

impl MenuSpec {
    pub fn new(entries: Vec<MenuEntry>) -> Self {
        Self {
            entries,
            min_width: 160,
            max_width: None,
            max_height: None,
            quick_actions: Vec::new(),
            labeled_strip: false,
            inline_strip: false,
            anchor_right: false,
            separator_heights: Vec::new(),
            by_key: false,
            entry_keys: Vec::new(),
            quick_keys: Vec::new(),
        }
    }

    /// Letters that press an entry or quick action when typed (`None`: no letter). Two entries
    /// with the same letter are told apart by a digit typed after it, as stock does (`M1`, `M2`).
    pub fn access_keys(mut self, entries: Vec<Option<char>>, quick: Vec<Option<char>>) -> Self {
        self.entry_keys = entries;
        self.quick_keys = quick;
        self
    }

    /// Open the way a key opens it: focus frame on the first entry, letter badges shown.
    pub fn by_key(mut self, by_key: bool) -> Self {
        self.by_key = by_key;
        self
    }

    /// The badge texts: quick actions first, then the entries (as stock numbers them), each
    /// `(is_quick, index, text)`. Only enabled targets get one. A letter used more than once is
    /// followed by 1, 2, ... in that order.
    pub fn keytips(&self) -> Vec<(bool, usize, String)> {
        let mut found: Vec<(bool, usize, char)> = Vec::new();
        for (i, key) in self.quick_keys.iter().enumerate() {
            if let (Some(k), Some(a)) = (key, self.quick_actions.get(i))
                && a.enabled
            {
                found.push((true, i, k.to_uppercase().next().unwrap_or(*k)));
            }
        }
        for (i, key) in self.entry_keys.iter().enumerate() {
            if let (Some(k), Some(e)) = (key, self.entries.get(i))
                && matches!(e, MenuEntry::Item { enabled: true, .. })
            {
                found.push((false, i, k.to_uppercase().next().unwrap_or(*k)));
            }
        }
        let mut out = Vec::with_capacity(found.len());
        for (n, &(quick, i, ch)) in found.iter().enumerate() {
            let same = found.iter().filter(|f| f.2 == ch).count();
            let text = if same > 1 {
                let nth = found[..=n].iter().filter(|f| f.2 == ch).count();
                format!("{ch}{nth}")
            } else {
                ch.to_string()
            };
            out.push((quick, i, text));
        }
        out
    }

    pub fn labeled_strip(mut self, heights: Vec<i32>) -> Self {
        self.labeled_strip = true;
        self.separator_heights = heights;
        self
    }

    pub fn anchor_right(mut self) -> Self {
        self.anchor_right = true;
        self
    }

    pub fn inline_strip(mut self) -> Self {
        self.inline_strip = true;
        self
    }

    pub fn min_width(mut self, w: i32) -> Self {
        self.min_width = w;
        self
    }

    pub fn max_width(mut self, w: i32) -> Self {
        self.max_width = Some(w);
        self
    }

    pub fn max_height(mut self, h: i32) -> Self {
        self.max_height = Some(h);
        self
    }

    pub fn quick_actions(mut self, mut actions: Vec<QuickAction>) -> Self {
        actions.truncate(QUICK_MAX_ACTIONS);
        self.quick_actions = actions;
        self
    }

    pub fn item_count(&self) -> usize {
        self.entries.len()
    }

    pub fn is_checked(&self, index: usize) -> bool {
        self.entries.get(index).is_some_and(MenuEntry::is_checked)
    }

    /// Labels in menu order (`""` for separators, `"Label\tShortcut"` when a shortcut is set).
    pub fn labels(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|e| match e {
                MenuEntry::Separator => String::new(),
                MenuEntry::Item {
                    label, shortcut, ..
                } => match shortcut {
                    Some(sc) => format!("{label}\t{sc}"),
                    None => label.clone(),
                },
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowGeom {
    pub y: i32,
    pub h: i32,
}

#[derive(Clone, Debug)]
pub struct MenuLayout {
    pub width: i32,
    pub content_height: i32,
    pub indicator_x: i32,
    pub icon_x: i32,
    pub label_x: i32,
    #[cfg_attr(not(test), allow(dead_code))]
    pub items_top_y: i32,
    pub quick_buttons: Vec<(i32, i32, i32, i32)>,
    pub rows: Vec<RowGeom>,
    /// The quick actions form a panel of their own (`MenuSpec::labeled_strip`): their buttons are
    /// in that panel's coordinates and the menu has no bar at its top.
    pub strip: bool,
    /// The quick actions are a labelled strip at the top of the menu panel (`MenuSpec::inline_strip`).
    pub inline_strip: bool,
    /// Laid out as stock's context menus are (`MenuSpec::labeled_strip`).
    pub context: bool,
}

impl MenuLayout {
    pub fn compute(
        spec: &MenuSpec,
        mut measure_label: impl FnMut(&str) -> i32,
        mut measure_shortcut: impl FnMut(&str) -> i32,
    ) -> Self {
        let mut has_indicator = false;
        let mut has_icon = false;
        let mut max_row_w = 0;
        // Widest label among the rows that have a shortcut, and widest shortcut (context menus
        // share one shortcut column: the background menu is as wide as its longest undo label
        // plus the longest shortcut, "Alt+Eingabetaste").
        let mut max_shortcut_label_w = 0;
        let mut max_shortcut_w = 0;
        let mut widest_label_row = 0;
        let mut widest_shortcut_row = 0;

        let quick_count = spec.quick_actions.len().min(QUICK_MAX_ACTIONS);
        let context = spec.labeled_strip;
        let inline_strip = context && spec.inline_strip && quick_count > 0;
        let strip = context && quick_count > 0 && !inline_strip;
        let mut quick_buttons = Vec::with_capacity(quick_count);
        let mut strip_natural_w = 0;
        let items_top_y = if strip || inline_strip {
            // Buttons side by side, each as wide as its label needs, with a rule in each gap.
            let mut x = STRIP_LEFT;
            for action in spec.quick_actions.iter().take(quick_count) {
                let w = max(
                    STRIP_MIN_BTN,
                    measure_shortcut(&action.label) + STRIP_LABEL_PAD,
                );
                quick_buttons.push((x, 0, x + w, STRIP_H));
                x += w + STRIP_GAP + if action.wide_gap_after { 2 } else { 0 };
            }
            strip_natural_w = x - STRIP_GAP + STRIP_RIGHT;
            if inline_strip {
                MENU_PAD_Y + CONTEXT_PLAIN_TOP_EXTRA + INLINE_STRIP_BAR_H
            } else {
                MENU_PAD_Y
            }
        } else if quick_count > 0 {
            let btn_y = (QUICK_BAR_H - QUICK_BTN_H) / 2;
            for i in 0..quick_count {
                let bx = QUICK_PAD_X + i as i32 * (QUICK_BTN_W + QUICK_BTN_GAP);
                quick_buttons.push((bx, btn_y, bx + QUICK_BTN_W, btn_y + QUICK_BTN_H));
            }
            QUICK_BAR_H + SEP_H + MENU_PAD_Y
        } else if context {
            MENU_PAD_Y + CONTEXT_PLAIN_TOP_EXTRA
        } else {
            MENU_PAD_Y
        };

        let mut rows = Vec::with_capacity(spec.entries.len());
        let mut y = items_top_y;
        let mut separators = 0;
        for entry in &spec.entries {
            match entry {
                MenuEntry::Separator => {
                    let h = spec
                        .separator_heights
                        .get(separators)
                        .copied()
                        .unwrap_or(SEP_H);
                    separators += 1;
                    rows.push(RowGeom { y, h });
                    y += h;
                }
                MenuEntry::Item {
                    label,
                    shortcut,
                    icon,
                    vicon,
                    hicon,
                    indicator,
                    submenu,
                    ..
                } => {
                    if *indicator != Indicator::None {
                        has_indicator = true;
                    }
                    if icon.is_some() || vicon.is_some() || hicon.is_some() {
                        has_icon = true;
                    }
                    let label_w = measure_label(label);
                    let sc_w = shortcut.as_deref().map_or(0, &mut measure_shortcut);
                    // Stock reserves 16 px right of the widest plain label (measured: the View menu is
                    // 216 px wide with a 128 px label starting at x = 72).
                    let right_need = if submenu.is_some() {
                        26
                    } else if sc_w > 0 {
                        let gap = if context {
                            CONTEXT_SHORTCUT_GAP
                        } else {
                            SHORTCUT_GAP
                        };
                        gap + sc_w + 16
                    } else {
                        16
                    };
                    max_row_w = max(max_row_w, label_w + right_need);
                    if sc_w > 0 {
                        if label_w > max_shortcut_label_w {
                            max_shortcut_label_w = label_w;
                            widest_label_row = rows.len();
                        }
                        if sc_w > max_shortcut_w {
                            max_shortcut_w = sc_w;
                            widest_shortcut_row = rows.len();
                        }
                    }
                    rows.push(RowGeom { y, h: ITEM_H });
                    y += ITEM_H;
                }
            }
        }
        let content_height = y + MENU_PAD_Y + if context { CONTEXT_BOTTOM_EXTRA } else { 0 };
        if context && max_shortcut_w > 0 {
            // When the longest label and the longest shortcut are in different rows, stock's
            // column is 2 px wider than the sum of the two rows' own measures (background menu:
            // 399 px, measured; a row that has both is 326 px in the folder menu).
            let cross_row = if widest_label_row == widest_shortcut_row {
                0
            } else {
                2
            };
            max_row_w = max(
                max_row_w,
                max_shortcut_label_w + CONTEXT_SHORTCUT_GAP + max_shortcut_w + 16 + cross_row,
            );
        }

        // Column x positions measured from stock Windows 11 Explorer's dark View menu.
        let (indicator_x, icon_x, label_x) = match (has_indicator, has_icon) {
            (true, true) => (18, 43, 72),
            (true, false) => (15, 0, 38),
            (false, true) if context => (0, 15, 43),
            (false, true) => (0, 14, 42),
            (false, false) => (0, 0, 14),
        };

        let quick_min_w = if strip || inline_strip {
            strip_natural_w
        } else if quick_count > 0 {
            QUICK_PAD_X * 2
                + quick_count as i32 * QUICK_BTN_W
                + (quick_count.saturating_sub(1)) as i32 * QUICK_BTN_GAP
        } else {
            0
        };
        let sb_extra = if spec.max_height.is_some_and(|mh| content_height > mh) {
            SCROLLBAR_W + 2
        } else {
            0
        };
        let width_cap = spec.max_width.unwrap_or(480).max(1);
        let width = max(
            max(spec.min_width, quick_min_w),
            label_x + max_row_w + sb_extra,
        )
        .min(width_cap);

        Self {
            width,
            content_height,
            indicator_x,
            icon_x,
            label_x,
            items_top_y,
            quick_buttons,
            rows,
            strip,
            inline_strip,
            context,
        }
    }

    /// Height of the quick-action bar at the top of the menu (none for a separate strip).
    pub fn top_bar_h(&self) -> i32 {
        if self.inline_strip {
            INLINE_STRIP_BAR_H
        } else if self.quick_buttons.is_empty() || self.strip {
            0
        } else {
            QUICK_BAR_H + SEP_H
        }
    }

    /// Hit-test the pinned quick-action bar at menu-local `(x, y)`.
    pub fn hit_quick(&self, actions: &[QuickAction], x: i32, y: i32) -> Option<usize> {
        self.quick_buttons
            .iter()
            .enumerate()
            .find_map(|(i, &(x0, y0, x1, y1))| {
                if x >= x0 && x < x1 && y >= y0 && y < y1 && i < actions.len() {
                    Some(i)
                } else {
                    None
                }
            })
    }

    pub fn hit(&self, entries: &[MenuEntry], x: i32, y: i32, scroll_y: i32) -> Option<usize> {
        if x < 0 || x >= self.width || y < 0 {
            return None;
        }
        if y < self.top_bar_h() {
            return None;
        }
        let cy = y + scroll_y;
        self.rows.iter().enumerate().find_map(|(i, r)| {
            if cy >= r.y && cy < r.y + r.h && !matches!(entries[i], MenuEntry::Separator) {
                Some(i)
            } else {
                None
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Position a root popup menu inside `work`, clamping horizontally and vertically.
pub fn position_root(
    anchor_x: i32,
    anchor_y: i32,
    centered: bool,
    width: i32,
    content_height: i32,
    work: WorkRect,
) -> (i32, i32, i32) {
    let max_h = (work.bottom - work.top - 16).max(ITEM_H + MENU_PAD_Y * 2);
    let visible_h = content_height.min(max_h);
    let desired_x = if centered {
        anchor_x - width / 2
    } else {
        anchor_x
    };
    let max_x = (work.right - width - 4).max(work.left + 4);
    let x = desired_x.clamp(work.left + 4, max_x);

    let y = if anchor_y + visible_h <= work.bottom - 4 {
        anchor_y.max(work.top + 4)
    } else {
        let above = anchor_y - visible_h - 36;
        if above >= work.top + 4 {
            above
        } else {
            (work.bottom - visible_h - 4).max(work.top + 4)
        }
    };
    (x, y, visible_h)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RootPlacement {
    pub x: i32,
    pub strip_y: Option<i32>,
    pub menu_y: i32,
    pub visible_h: i32,
}

/// Clamp `content_height` by an optional caller-supplied `max_height` and the monitor's
/// available height `work_max_h`, always keeping room for at least one row.
pub fn clamp_max_height(content_height: i32, max_height: Option<i32>, work_max_h: i32) -> i32 {
    let min_h = ITEM_H + MENU_PAD_Y * 2;
    let cap = match max_height {
        Some(mh) => mh.min(work_max_h),
        None => work_max_h,
    }
    .max(min_h);
    content_height.min(cap)
}

/// Clamp a vertical scroll offset to `0..=max_scroll` for the given content and viewport heights.
pub fn clamp_scroll(scroll_y: i32, content_height: i32, visible_h: i32) -> i32 {
    let max_s = (content_height - visible_h).max(0);
    scroll_y.clamp(0, max_s)
}

/// Position a root popup menu inside `work`, respecting an optional `max_height` cap.
#[allow(clippy::too_many_arguments)]
pub fn position_root_capped(
    anchor_x: i32,
    anchor_y: i32,
    centered: bool,
    width: i32,
    content_height: i32,
    max_height: Option<i32>,
    work: WorkRect,
) -> (i32, i32, i32) {
    let work_max_h = (work.bottom - work.top - 16).max(ITEM_H + MENU_PAD_Y * 2);
    let visible_h = clamp_max_height(content_height, max_height, work_max_h);
    let (x, y, _) = position_root(anchor_x, anchor_y, centered, width, visible_h, work);
    (x, y, visible_h)
}

/// Position a root popup menu and an optional separate quick-action strip as one block inside
/// `work`, respecting an optional `max_height` cap on the menu body.
#[allow(clippy::too_many_arguments)]
pub fn position_root_with_strip_capped(
    anchor_x: i32,
    anchor_y: i32,
    centered: bool,
    width: i32,
    content_height: i32,
    max_height: Option<i32>,
    strip_h: i32,
    work: WorkRect,
) -> RootPlacement {
    let min_menu_h = ITEM_H + MENU_PAD_Y * 2;
    let strip_h = strip_h.max(0);
    let max_total_h = (work.bottom - work.top - 16).max(strip_h + min_menu_h);
    let work_max_menu_h = (max_total_h - strip_h).max(min_menu_h);
    let visible_h = clamp_max_height(content_height, max_height, work_max_menu_h);
    let block_h = visible_h + strip_h;
    let (x, block_y, _) = position_root(anchor_x, anchor_y, centered, width, block_h, work);
    RootPlacement {
        x,
        strip_y: (strip_h > 0).then_some(block_y),
        menu_y: block_y + strip_h,
        visible_h,
    }
}

/// Position a root popup menu and an optional separate quick-action strip as one block inside
/// `work`. When the combined height fits below `anchor_y`, the strip sits at the top of the block
/// and the menu starts `strip_h` pixels lower; when it does not, the whole block flips upward or
/// clamps cleanly inside `work` without overlap.
pub fn position_root_with_strip(
    anchor_x: i32,
    anchor_y: i32,
    centered: bool,
    width: i32,
    content_height: i32,
    strip_h: i32,
    work: WorkRect,
) -> RootPlacement {
    position_root_with_strip_capped(
        anchor_x,
        anchor_y,
        centered,
        width,
        content_height,
        None,
        strip_h,
        work,
    )
}

/// Clamp a keytip badge popup to `work` so it never extends past monitor edges.
pub fn clamp_badge_pos(x: i32, y: i32, w: i32, h: i32, work: WorkRect) -> (i32, i32) {
    let max_x = (work.right - w).max(work.left);
    let max_y = (work.bottom - h).max(work.top);
    (x.clamp(work.left, max_x), y.clamp(work.top, max_y))
}

/// Position a cascading submenu adjacent to `parent_x..parent_x+parent_w` at `row_screen_y`.
pub fn position_submenu(
    parent_x: i32,
    parent_w: i32,
    row_screen_y: i32,
    width: i32,
    content_height: i32,
    work: WorkRect,
) -> (i32, i32, i32) {
    let max_h = (work.bottom - work.top - 16).max(ITEM_H + MENU_PAD_Y * 2);
    let visible_h = content_height.min(max_h);
    let right_x = parent_x + parent_w - 4;
    let x = if right_x + width <= work.right - 4 {
        right_x
    } else {
        (parent_x - width + 4).max(work.left + 4)
    };
    let y = (row_screen_y - MENU_PAD_Y)
        .min(work.bottom - visible_h - 4)
        .max(work.top + 4);
    (x, y, visible_h)
}

/// Step keyboard selection forward (`dir > 0`) or backward (`dir < 0`), skipping separators and
/// disabled items.
pub fn step_selection(entries: &[MenuEntry], current: Option<usize>, dir: i32) -> Option<usize> {
    let n = entries.len();
    if n == 0 || !entries.iter().any(MenuEntry::is_selectable) {
        return None;
    }
    let start = match current {
        Some(i) => i as isize,
        None if dir >= 0 => -1,
        None => n as isize,
    };
    for step in 1..=n {
        let idx = (start + (step as isize) * (dir.signum() as isize)).rem_euclid(n as isize);
        if entries[idx as usize].is_selectable() {
            return Some(idx as usize);
        }
    }
    None
}

/// Move keyboard selection by `page_rows` selectable entries in `dir` (`>= 0` down, `< 0` up),
/// stopping at the first or last selectable entry instead of wrapping.
pub fn page_selection(
    entries: &[MenuEntry],
    current: Option<usize>,
    page_rows: usize,
    dir: i32,
) -> Option<usize> {
    let selectables: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| e.is_selectable().then_some(i))
        .collect();
    if selectables.is_empty() {
        return None;
    }
    let step = page_rows.max(1);
    let pos = match current {
        Some(cur) => selectables
            .iter()
            .position(|&i| i >= cur)
            .unwrap_or(selectables.len() - 1),
        None if dir >= 0 => return selectables.first().copied(),
        None => return selectables.last().copied(),
    };
    let next_pos = if dir >= 0 {
        (pos + step).min(selectables.len() - 1)
    } else {
        pos.saturating_sub(step)
    };
    selectables.get(next_pos).copied()
}

/// Whether a child submenu should close when the pointer moves relative to the menu windows.
pub fn should_close_submenu_on_leave(opened_by_key: bool, in_any_pane: bool) -> bool {
    !opened_by_key && !in_any_pane
}

/// What the menu knows about the world at one poll, see `should_leave`.
#[derive(Clone, Copy, Debug)]
pub struct Surroundings {
    /// The owner window still exists, is visible and is not minimized.
    pub owner_usable: bool,
    /// Root owner of the current foreground window, `None` when there is none.
    pub foreground_root: Option<isize>,
    /// Root owner of the menu's owner window.
    pub owner_root: isize,
    /// Some mouse button is held right now.
    pub button_down: bool,
    /// A poll already saw all buttons released (the click that opened the menu is over).
    pub buttons_were_up: bool,
    /// The cursor is inside one of the menu panes.
    pub cursor_in_menu: bool,
}

/// Should the open menu close because the user went elsewhere? True when the owner is gone or
/// hidden, when another application's window took the foreground (click elsewhere, Alt+Tab,
/// taskbar), or when a mouse button went down outside every pane after the opening click ended.
pub fn should_leave(s: Surroundings) -> bool {
    if !s.owner_usable {
        return true;
    }
    if s.foreground_root.is_some_and(|fg| fg != s.owner_root) {
        return true;
    }
    s.button_down && s.buttons_were_up && !s.cursor_in_menu
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::tooltip::{TooltipPopup, TooltipStyle};
    use crate::{diagnostic, draw as hover_draw, glyphs::Glyphs, uitext::UiText};
    use reforge_ui::{Canvas, TextSurface};
    use std::{cell::RefCell, sync::Once};
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
            Graphics::Gdi::{BitBlt, SRCCOPY},
            System::LibraryLoader::GetModuleHandleW,
            UI::{
                Input::KeyboardAndMouse::{
                    GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture, VK_DOWN, VK_ESCAPE,
                    VK_LBUTTON, VK_LEFT, VK_MBUTTON, VK_NEXT, VK_PRIOR, VK_RBUTTON, VK_RETURN,
                    VK_RIGHT, VK_SPACE, VK_UP,
                },
                WindowsAndMessaging::*,
            },
        },
        core::{PCWSTR, w},
    };

    const CLASS_NAME: PCWSTR = w!("ReforgeFlyoutMenu");
    /// Timer that polls for "the user left the menu" (see `should_dismiss`).
    const DISMISS_TIMER: usize = 0x5246;
    const DISMISS_POLL_MS: u32 = 40;
    static REGISTER_ONCE: Once = Once::new();

    /// Measured 6x6 anti-aliased radio bullet dot alpha mask (0..255) from stock's View menu.
    const BULLET_ALPHA: [[u8; 6]; 6] = [
        [0, 0, 86, 86, 0, 0],
        [0, 198, 255, 255, 198, 0],
        [86, 255, 255, 255, 255, 86],
        [86, 255, 255, 255, 255, 86],
        [0, 198, 255, 255, 198, 0],
        [0, 0, 86, 86, 0, 0],
    ];

    struct Painter {
        label_text: UiText,
        shortcut_text: UiText,
        icon_glyphs: Glyphs,
        /// 16 px glyphs for the few View menu icons whose outline is a real font glyph.
        icon16_glyphs: Glyphs,
        quick_glyphs: Glyphs,
        check_glyphs: Glyphs,
    }

    impl Painter {
        fn new() -> Self {
            Self {
                label_text: UiText::new(14, 400),
                shortcut_text: UiText::new(12, 400),
                icon_glyphs: Glyphs::new(15),
                icon16_glyphs: Glyphs::new(16),
                quick_glyphs: Glyphs::new(16),
                check_glyphs: Glyphs::new(12),
            }
        }

        fn layout(&self, spec: &MenuSpec) -> MenuLayout {
            MenuLayout::compute(
                spec,
                |s| self.label_text.width(s),
                // Strip buttons are sized like a WinUI control, shortcuts like the rows.
                |s| {
                    if spec.quick_actions.iter().any(|a| a.label == s) {
                        self.shortcut_text.width_ceil(s)
                    } else {
                        self.shortcut_text.width(s)
                    }
                },
            )
        }

        /// Draw one of the View menu's two-tone vector icons with its 16 x 16 box at `(x, y)`:
        /// the font outline first when the icon has one, then each shape layer over it.
        fn draw_vector_icon(
            &self,
            canvas: &mut Canvas,
            (x, y): (i32, i32),
            icon: crate::menu_icons::MenuIcon,
            surface: TextSurface,
        ) {
            use crate::menu_icons::{DIM, OUTLINE, PAD, rendered};
            let r = rendered(icon);
            if let Some(g) = r.glyph {
                let mut buf = [0u8; 4];
                let s = g.glyph.encode_utf8(&mut buf);
                self.icon16_glyphs
                    .draw(canvas, (x + g.dx, y + g.dy), s, OUTLINE, 255, surface);
            }
            let width = canvas.width;
            let height = canvas.height;
            let pixels = canvas.pixels_mut();
            for layer in &r.layers {
                let (fr, fg, fb) = (
                    (layer.color >> 16) & 255,
                    (layer.color >> 8) & 255,
                    layer.color & 255,
                );
                for gy in 0..DIM {
                    for gx in 0..DIM {
                        let cov = u32::from(layer.coverage[gy * DIM + gx]);
                        if cov == 0 {
                            continue;
                        }
                        let (px, py) = (x + gx as i32 - PAD as i32, y + gy as i32 - PAD as i32);
                        if px < 0 || py < 0 || px >= width || py >= height {
                            continue;
                        }
                        let p = &mut pixels[(py * width + px) as usize];
                        let mix = |from: u32, to: u32| (from * (255 - cov) + to * cov + 127) / 255;
                        *p = (mix((*p >> 16) & 255, fr) << 16)
                            | (mix((*p >> 8) & 255, fg) << 8)
                            | mix(*p & 255, fb);
                    }
                }
            }
        }

        /// The buttons of the labelled strip with their rules, `dy` pixels down from where the
        /// separate strip panel draws them.
        #[allow(clippy::too_many_arguments)]
        fn draw_strip_buttons(
            &self,
            canvas: &mut Canvas,
            spec: &MenuSpec,
            layout: &MenuLayout,
            hovered: Option<usize>,
            pressed: Option<usize>,
            ring: bool,
            (dx, dy): (i32, i32),
        ) {
            let last = layout.quick_buttons.len().saturating_sub(1);
            for (i, (action, &(x0, y0, x1, y1))) in spec
                .quick_actions
                .iter()
                .zip(&layout.quick_buttons)
                .enumerate()
            {
                let btn_bg = if action.enabled && pressed == Some(i) {
                    PRESSED_BG
                } else if action.enabled && hovered == Some(i) {
                    HOVER_BG
                } else {
                    BG
                };
                if btn_bg != BG {
                    hover_draw::aa_rounded_rect(
                        canvas,
                        (x0 + dx, y0 + 6 + dy, x1 + dx, y1 - 6 + dy),
                        btn_bg,
                        BG,
                        &hover_draw::R4,
                    );
                }
                if i < last {
                    canvas.fill_rect(x1 + dx + STRIP_GAP / 2, 12 + dy, 1, STRIP_H - 24, SEP_COLOR);
                }
                let cx = (x0 + x1) / 2;
                if let Some(icon) = action.sprite {
                    let dim = !action.enabled;
                    for (n, &rgb) in icon.pixels().iter().enumerate() {
                        if rgb != 0 {
                            let rgb = if dim { mix_rgb(BG, rgb, 90) } else { rgb };
                            canvas.fill_rect(
                                cx + dx - 8 + (n % 16) as i32,
                                13 + dy + (n / 16) as i32,
                                1,
                                1,
                                rgb,
                            );
                        }
                    }
                }
                let color = if action.enabled {
                    TEXT_COLOR
                } else {
                    TEXT_DISABLED
                };
                let label = self.shortcut_text.fit(&action.label, (x1 - x0).max(8));
                let w = self.shortcut_text.width(&label);
                let surface = TextSurface {
                    premultiplied: btn_bg,
                    alpha: 255,
                    backdrop: btn_bg,
                };
                self.shortcut_text.draw_on_surface(
                    canvas,
                    (cx + dx - w / 2, 35 + dy),
                    &label,
                    color,
                    255,
                    surface,
                );
                if ring && hovered == Some(i) {
                    draw_focus_ring(canvas, (x0 + dx, y0 + 6 + dy, x1 + dx, y1 - 6 + dy));
                }
            }
        }

        /// The panel of quick actions of a context menu: an icon over a label in each button, a
        /// 1 px rule between buttons (measured on stock, 2026-12-19).
        fn render_strip(
            &self,
            spec: &MenuSpec,
            layout: &MenuLayout,
            hovered: Option<usize>,
            pressed: Option<usize>,
            ring: bool,
        ) -> Option<Canvas> {
            if !layout.strip {
                return None;
            }
            let mut canvas = Canvas::new(layout.width, STRIP_PANEL_H).ok()?;
            canvas.fill_rect(0, 0, layout.width, STRIP_PANEL_H, BG);
            self.draw_strip_buttons(&mut canvas, spec, layout, hovered, pressed, ring, (0, 0));
            Some(canvas)
        }

        #[allow(clippy::too_many_arguments)]
        fn render(
            &self,
            spec: &MenuSpec,
            layout: &MenuLayout,
            visible_h: i32,
            hovered: Option<usize>,
            pressed: Option<usize>,
            hovered_quick: Option<usize>,
            pressed_quick: Option<usize>,
            scroll_y: i32,
            ring: bool,
        ) -> Option<Canvas> {
            let mut canvas = Canvas::new(layout.width, visible_h).ok()?;
            canvas.fill_rect(0, 0, layout.width, visible_h, BG);

            let has_quick = layout.top_bar_h() > 0 && !layout.inline_strip;
            let items_clip_top = layout.top_bar_h();
            let scrollable = layout.content_height > visible_h;
            let content_right = if scrollable {
                layout.width - SCROLLBAR_W - 2
            } else {
                layout.width
            };

            // Icons and shortcuts of stock's context menus sit one pixel lower than in its other
            // menus (measured against the text, whose position is the same).
            let icon_dy = i32::from(layout.context);
            for (i, (entry, row)) in spec.entries.iter().zip(&layout.rows).enumerate() {
                let ry = row.y - scroll_y;
                if ry + row.h <= items_clip_top || ry >= visible_h {
                    continue;
                }
                match entry {
                    MenuEntry::Separator => {
                        // The line sits 5 px down in a tall slot (9 or 10 px, measured), 2 px in a
                        // thin one.
                        let line = if row.h > SEP_H { 5 } else { 2 };
                        canvas.fill_rect(0, ry + line, content_right, 1, SEP_COLOR);
                    }
                    MenuEntry::Item {
                        label,
                        shortcut,
                        icon,
                        vicon,
                        hicon,
                        indicator,
                        checked,
                        enabled,
                        submenu,
                        ..
                    } => {
                        let is_hover = *enabled && hovered == Some(i);
                        let is_pressed = *enabled && pressed == Some(i);
                        let row_bg = if is_pressed {
                            PRESSED_BG
                        } else if is_hover {
                            HOVER_BG
                        } else {
                            BG
                        };
                        if row_bg != BG {
                            hover_draw::aa_rounded_rect(
                                &mut canvas,
                                (
                                    PILL_INSET_X,
                                    ry + PILL_INSET_Y,
                                    content_right - PILL_INSET_X,
                                    ry + row.h - PILL_INSET_Y,
                                ),
                                row_bg,
                                BG,
                                &hover_draw::R4,
                            );
                        }
                        let surface = TextSurface {
                            premultiplied: row_bg,
                            alpha: 255,
                            backdrop: row_bg,
                        };

                        if *checked {
                            match indicator {
                                Indicator::Radio => {
                                    draw_bullet(
                                        &mut canvas,
                                        layout.indicator_x + 1,
                                        ry + 14,
                                        row_bg,
                                        if *enabled {
                                            BULLET_COLOR
                                        } else {
                                            TEXT_DISABLED
                                        },
                                    );
                                }
                                Indicator::Check => {
                                    let mut buf = [0u8; 4];
                                    let s = '\u{E73E}'.encode_utf8(&mut buf);
                                    self.check_glyphs.draw(
                                        &mut canvas,
                                        (layout.indicator_x - 2, ry + 11),
                                        s,
                                        if *enabled {
                                            BULLET_COLOR
                                        } else {
                                            TEXT_DISABLED
                                        },
                                        255,
                                        surface,
                                    );
                                }
                                Indicator::None => {}
                            }
                        }

                        if let Some(handle) = hicon {
                            draw_app_icon(
                                &mut canvas,
                                (layout.icon_x + 1, ry + 8 + icon_dy),
                                *handle,
                            );
                        } else if let Some(crate::menu_icons::MenuIcon::Ctx(c)) = vicon {
                            draw_pixels(
                                &mut canvas,
                                (layout.icon_x + 1, ry + 8 + icon_dy),
                                c.pixels(),
                            );
                        } else if let Some(vi) = vicon {
                            // The box sits one pixel right of the font icons (measured on the
                            // stock View and search options menus).
                            self.draw_vector_icon(
                                &mut canvas,
                                (layout.icon_x + 1, ry + 8),
                                *vi,
                                surface,
                            );
                        } else if let Some(glyph) = icon {
                            let mut buf = [0u8; 4];
                            let s = glyph.encode_utf8(&mut buf);
                            self.icon_glyphs.draw(
                                &mut canvas,
                                (layout.icon_x, ry + 8),
                                s,
                                if *enabled { ICON_COLOR } else { TEXT_DISABLED },
                                255,
                                surface,
                            );
                        }

                        let text_color = if *enabled { TEXT_COLOR } else { TEXT_DISABLED };
                        let sc_w = shortcut
                            .as_deref()
                            .map_or(0, |s| self.shortcut_text.width(s) + SHORTCUT_GAP);
                        let right_reserve = if submenu.is_some() { 30 } else { 14 + sc_w };
                        let avail = (content_right - layout.label_x - right_reserve).max(24);
                        let fitted = self.label_text.fit(label, avail);
                        self.label_text.draw_on_surface(
                            &mut canvas,
                            // Stock starts the label of an icon row that opens a submenu one
                            // pixel to the left (measured on the search options menu).
                            (
                                layout.label_x
                                    - i32::from(
                                        submenu.is_some() && vicon.is_some() && !layout.context,
                                    ),
                                ry + 7,
                            ),
                            &fitted,
                            text_color,
                            255,
                            surface,
                        );

                        if let Some(sc) = shortcut {
                            let w = self.shortcut_text.width(sc);
                            let sx = content_right - if layout.context { 16 } else { 14 } - w;
                            self.shortcut_text.draw_on_surface(
                                &mut canvas,
                                (sx, ry + 8 + icon_dy),
                                sc,
                                if !*enabled {
                                    TEXT_DISABLED
                                } else if layout.context {
                                    CONTEXT_SHORTCUT_COLOR
                                } else {
                                    SHORTCUT_COLOR
                                },
                                255,
                                surface,
                            );
                        }

                        if submenu.is_some() {
                            // Stock's chevron: 6 x 10 pixels, 24 px from the right edge of the
                            // menu surface, 12 px below the row top (measured).
                            let color = if *enabled {
                                CHEVRON_COLOR
                            } else {
                                TEXT_DISABLED
                            };
                            for (cy, row) in CHEVRON_MASK.iter().enumerate() {
                                for (cx, &alpha) in row.iter().enumerate() {
                                    canvas.blend_pixel(
                                        content_right - if layout.context { 25 } else { 24 }
                                            + cx as i32,
                                        ry + 12 + cy as i32,
                                        color,
                                        alpha,
                                    );
                                }
                            }
                        }
                        if ring && *enabled && hovered == Some(i) && hovered_quick.is_none() {
                            draw_focus_ring(
                                &mut canvas,
                                (
                                    PILL_INSET_X,
                                    ry + PILL_INSET_Y,
                                    content_right - PILL_INSET_X,
                                    ry + row.h - PILL_INSET_Y,
                                ),
                            );
                        }
                    }
                }
            }

            if layout.inline_strip {
                canvas.fill_rect(0, 0, layout.width, INLINE_STRIP_BAR_H, BG);
                self.draw_strip_buttons(
                    &mut canvas,
                    spec,
                    layout,
                    hovered_quick,
                    pressed_quick,
                    ring,
                    (INLINE_STRIP_DX, INLINE_STRIP_DY),
                );
                canvas.fill_rect(0, INLINE_STRIP_BAR_H, layout.width, 1, SEP_COLOR);
            }
            if has_quick {
                canvas.fill_rect(0, 0, layout.width, QUICK_BAR_H + SEP_H, BG);
                for (i, (action, &(x0, y0, x1, y1))) in spec
                    .quick_actions
                    .iter()
                    .zip(&layout.quick_buttons)
                    .enumerate()
                {
                    let is_hover = action.enabled && hovered_quick == Some(i);
                    let is_pressed = action.enabled && pressed_quick == Some(i);
                    let btn_bg = if is_pressed {
                        PRESSED_BG
                    } else if is_hover {
                        HOVER_BG
                    } else {
                        BG
                    };
                    if btn_bg != BG {
                        hover_draw::aa_rounded_rect(
                            &mut canvas,
                            (x0, y0, x1, y1),
                            btn_bg,
                            BG,
                            &hover_draw::R4,
                        );
                    }
                    let surface = TextSurface {
                        premultiplied: btn_bg,
                        alpha: 255,
                        backdrop: btn_bg,
                    };
                    let mut buf = [0u8; 4];
                    let s = action.glyph.encode_utf8(&mut buf);
                    let gx = x0 + (QUICK_BTN_W - 16) / 2;
                    let gy = y0 + (QUICK_BTN_H - 16) / 2;
                    let color = if action.enabled {
                        ICON_COLOR
                    } else {
                        QUICK_DISABLED_COLOR
                    };
                    self.quick_glyphs
                        .draw(&mut canvas, (gx, gy), s, color, 255, surface);
                    if ring && hovered_quick == Some(i) {
                        draw_focus_ring(&mut canvas, (x0, y0, x1, y1));
                    }
                }
                canvas.fill_rect(0, QUICK_BAR_H + 1, layout.width, 1, SEP_COLOR);
            }

            if scrollable {
                let track_top = items_clip_top + 4;
                let track_x = layout.width - SCROLLBAR_W - 2;
                let track_h = (visible_h - track_top - 4).max(16);
                let content_items_h = (layout.content_height - items_clip_top).max(1);
                let visible_items_h = (visible_h - items_clip_top).max(1);
                let max_scroll = (content_items_h - visible_items_h).max(1);
                let clamped_scroll = scroll_y.clamp(0, max_scroll);
                let thumb_h =
                    ((visible_items_h * track_h) / content_items_h).clamp(track_h.min(24), track_h);
                let thumb_y = track_top + ((clamped_scroll * (track_h - thumb_h)) / max_scroll);
                canvas.fill_rect(track_x, track_top, SCROLLBAR_W, track_h, SCROLL_TRACK);
                hover_draw::aa_rounded_rect(
                    &mut canvas,
                    (
                        track_x + 1,
                        thumb_y,
                        track_x + SCROLLBAR_W - 1,
                        thumb_y + thumb_h,
                    ),
                    SCROLL_THUMB,
                    SCROLL_TRACK,
                    &hover_draw::R2,
                );
            }

            Some(canvas)
        }
    }

    /// The keyboard focus frame of stock's menus: 2 px, white, rounded, drawn over the inner edge of
    /// `rect` (the pill of a row, a strip button).
    fn draw_focus_ring(canvas: &mut Canvas, rect: (i32, i32, i32, i32)) {
        crate::focus_ring::draw(canvas, rect, 4.0, false);
    }

    /// Baked icon pixels at `(x, y)`; `0` is transparent.
    fn draw_pixels(canvas: &mut Canvas, (x, y): (i32, i32), pixels: &[u32; 256]) {
        for (i, &rgb) in pixels.iter().enumerate() {
            if rgb != 0 {
                canvas.fill_rect(x + (i % 16) as i32, y + (i / 16) as i32, 1, 1, rgb);
            }
        }
    }

    /// An application's icon (an `HICON` owned by the caller) at 16 x 16.
    fn draw_app_icon(canvas: &mut Canvas, (x, y): (i32, i32), handle: isize) {
        use windows::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DrawIconEx, HICON};
        reforge_win::frame::flush();
        // SAFETY: `handle` is an icon the caller keeps alive for the menu's lifetime; the canvas
        // device context is live and drawing coordinates follow its viewport origin.
        unsafe {
            let _ = DrawIconEx(
                canvas.hdc(),
                x,
                y,
                HICON(handle as *mut _),
                16,
                16,
                0,
                None,
                DI_NORMAL,
            );
        }
    }

    /// `to` over `from` at `percent` (0 to 100) coverage.
    fn mix_rgb(from: u32, to: u32, percent: u32) -> u32 {
        let ch = |shift: u32| {
            let (a, b) = ((from >> shift) & 255, (to >> shift) & 255);
            (a * (100 - percent) + b * percent + 50) / 100
        };
        (ch(16) << 16) | (ch(8) << 8) | ch(0)
    }

    fn draw_bullet(canvas: &mut Canvas, x: i32, y: i32, bg: u32, fg: u32) {
        let blend = |ch_shift: u32, a: u32| -> u32 {
            let b = (bg >> ch_shift) & 0xff;
            let f = (fg >> ch_shift) & 0xff;
            (b * (255 - a) + f * a + 127) / 255
        };
        for (dy, row) in BULLET_ALPHA.iter().enumerate() {
            for (dx, &a) in row.iter().enumerate() {
                if a == 0 {
                    continue;
                }
                let a = a as u32;
                let rgb = (blend(16, a) << 16) | (blend(8, a) << 8) | blend(0, a);
                canvas.fill_rect(x + dx as i32, y + dy as i32, 1, 1, rgb);
            }
        }
    }

    /// The separate panel of quick actions above a context menu.
    struct StripPane {
        hwnd: HWND,
        rect: RECT,
        canvas: Option<Canvas>,
    }

    struct PaneState {
        strip: Option<StripPane>,
        hwnd: HWND,
        spec: MenuSpec,
        layout: MenuLayout,
        rect: RECT,
        hovered: Option<usize>,
        pressed: Option<usize>,
        hovered_quick: Option<usize>,
        pressed_quick: Option<usize>,
        scroll_y: i32,
        canvas: Option<Canvas>,
        /// The keyboard focus frame is shown on the focused entry (a key moved the focus last).
        ring: bool,
        /// True when a child submenu was opened (or entered) with the keyboard rather than pointer.
        opened_by_key: bool,
    }

    impl PaneState {
        fn visible_h(&self) -> i32 {
            self.rect.bottom - self.rect.top
        }

        fn max_scroll(&self) -> i32 {
            (self.layout.content_height - self.visible_h()).max(0)
        }

        fn redraw(&mut self, painter: &Painter) {
            self.canvas = painter.render(
                &self.spec,
                &self.layout,
                self.visible_h(),
                self.hovered,
                self.pressed,
                self.hovered_quick,
                self.pressed_quick,
                self.scroll_y,
                self.ring,
            );
            if let Some(strip) = &mut self.strip {
                strip.canvas = painter.render_strip(
                    &self.spec,
                    &self.layout,
                    self.hovered_quick,
                    self.pressed_quick,
                    self.ring,
                );
                present(strip.hwnd, &strip.rect, strip.canvas.as_ref());
            }
            present(self.hwnd, &self.rect, self.canvas.as_ref());
        }

        fn in_rect(rect: &RECT, pt: POINT) -> bool {
            pt.x >= rect.left && pt.x < rect.right && pt.y >= rect.top && pt.y < rect.bottom
        }

        fn contains_screen(&self, pt: POINT) -> bool {
            Self::in_rect(&self.rect, pt)
                || self
                    .strip
                    .as_ref()
                    .is_some_and(|strip| Self::in_rect(&strip.rect, pt))
        }

        fn hit_screen(&self, pt: POINT) -> Option<usize> {
            if !Self::in_rect(&self.rect, pt) {
                return None;
            }
            self.layout.hit(
                &self.spec.entries,
                pt.x - self.rect.left,
                pt.y - self.rect.top,
                self.scroll_y,
            )
        }

        fn hit_quick_screen(&self, pt: POINT) -> Option<usize> {
            // The buttons of a separate strip are in that panel's coordinates.
            let rect = match &self.strip {
                Some(strip) => &strip.rect,
                None => &self.rect,
            };
            if !Self::in_rect(rect, pt) {
                return None;
            }
            self.layout
                .hit_quick(&self.spec.quick_actions, pt.x - rect.left, pt.y - rect.top)
        }

        fn ensure_visible(&mut self, idx: usize) {
            let Some(row) = self.layout.rows.get(idx) else {
                return;
            };
            let items_top = self.layout.top_bar_h();
            let vh = self.visible_h();
            let top_in_view = row.y - self.scroll_y;
            let bot_in_view = top_in_view + row.h;
            if top_in_view < items_top + MENU_PAD_Y {
                self.scroll_y = clamp_scroll(
                    row.y - items_top - MENU_PAD_Y,
                    self.layout.content_height,
                    vh,
                );
            } else if bot_in_view > vh - MENU_PAD_Y {
                self.scroll_y = clamp_scroll(
                    row.y + row.h - vh + MENU_PAD_Y,
                    self.layout.content_height,
                    vh,
                );
            }
        }
    }

    /// Show a rendered panel, with its frame, in its layered window.
    fn present(hwnd: HWND, rect: &RECT, canvas: Option<&Canvas>) {
        let shown = canvas.is_some_and(|canvas| {
            crate::popup_frame::present(
                hwnd,
                canvas,
                (rect.left, rect.top),
                crate::popup_frame::MENU_RADIUS,
            )
        });
        if !shown {
            DROPPED_PAINTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    struct TipState {
        popup: TooltipPopup,
        index: usize,
    }

    struct ActiveFlyout {
        painter: Painter,
        root: PaneState,
        subs: Vec<(usize, PaneState)>,
        tip: Option<TipState>,
        pending_help: Option<(usize, std::time::Instant)>,
        pending_quick: Option<(usize, std::time::Instant)>,
    }

    impl ActiveFlyout {
        fn pane(&self, depth: usize) -> &PaneState {
            if depth == 0 {
                &self.root
            } else {
                &self.subs[depth - 1].1
            }
        }

        fn pane_mut(&mut self, depth: usize) -> &mut PaneState {
            if depth == 0 {
                &mut self.root
            } else {
                &mut self.subs[depth - 1].1
            }
        }

        fn redraw_pane(&mut self, depth: usize) {
            if depth == 0 {
                self.root.redraw(&self.painter);
            } else {
                self.subs[depth - 1].1.redraw(&self.painter);
            }
        }

        /// The picture shown by the popup window `hwnd`.
        fn canvas_of(&self, hwnd: HWND) -> Option<&Canvas> {
            if let Some(strip) = self.root.strip.as_ref().filter(|s| s.hwnd == hwnd) {
                return strip.canvas.as_ref();
            }
            std::iter::once(&self.root)
                .chain(self.subs.iter().map(|(_, pane)| pane))
                .find(|pane| pane.hwnd == hwnd)
                .and_then(|pane| pane.canvas.as_ref())
        }

        fn deepest_depth(&self) -> usize {
            self.subs.len()
        }

        fn hide_tip(&mut self) {
            self.pending_help = None;
            self.pending_quick = None;
            // Dropping the tooltip destroys its window.
            if let Some(mut tip) = self.tip.take() {
                tip.popup.dismiss();
            }
        }

        /// The pointer moved on to another button of the strip: its tooltip follows after the
        /// usual rest.
        fn update_tip(&mut self, quick_idx: Option<usize>) {
            self.hide_tip();
            self.pending_quick = quick_idx.map(|idx| (idx, std::time::Instant::now()));
        }

        fn poll_help(&mut self, owner: HWND) {
            let due = |since: std::time::Instant| {
                since.elapsed().as_millis() >= u128::from(crate::tooltip::DWELL_MS)
            };
            if let Some((idx, since)) = self.pending_quick
                && due(since)
            {
                self.pending_quick = None;
                let label = self
                    .root
                    .spec
                    .quick_actions
                    .get(idx)
                    .map(|a| a.label.clone());
                if let Some(label) = label.filter(|_| self.root.hovered_quick == Some(idx)) {
                    self.show_tip(owner, idx, &label);
                }
            }
            let Some((idx, since)) = self.pending_help else {
                return;
            };
            if !due(since) {
                return;
            }
            self.pending_help = None;
            if self.root.hovered != Some(idx)
                || self.root.hovered_quick.is_some()
                || self.deepest_depth() > 0
            {
                return;
            }
            let Some(MenuEntry::Item {
                help_id: Some(id),
                submenu: None,
                ..
            }) = self.root.spec.entries.get(idx)
            else {
                return;
            };
            let Some(label) = reforge_win::search::shell_text(*id + 1) else {
                return;
            };
            self.show_tip(owner, QUICK_MAX_ACTIONS + idx, &label);
        }

        fn show_tip(&mut self, owner: HWND, idx: usize, label: &str) {
            if self.tip.as_ref().is_some_and(|t| t.index == idx) {
                return;
            }
            self.hide_tip();
            let mut pointer = POINT::default();
            // SAFETY: writes the cursor position into the local point.
            let _ = unsafe { GetCursorPos(&mut pointer) };
            let mut popup = TooltipPopup::default();
            if popup.show_at_pointer(owner, pointer, &[label.to_owned()], TooltipStyle::Chrome) {
                self.tip = Some(TipState { popup, index: idx });
            }
        }
    }

    thread_local! {
        static ACTIVE: RefCell<Option<ActiveFlyout>> = const { RefCell::new(None) };
    }

    fn register_class() {
        REGISTER_ONCE.call_once(|| {
            // SAFETY: registers our process-local popup window classes once with valid wndprocs.
            unsafe {
                let hinstance = GetModuleHandleW(None).unwrap_or_default();
                let wc = WNDCLASSW {
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(flyout_wndproc),
                    hInstance: hinstance.into(),
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    lpszClassName: CLASS_NAME,
                    ..Default::default()
                };
                let _ = RegisterClassW(&wc);
            }
        });
    }

    fn create_popup_hwnd(
        owner: HWND,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) -> windows::core::Result<HWND> {
        register_class();
        // SAFETY: creates a non-activating topmost tool popup owned by `owner`. It is layered: the
        // panel, its rounded corners and its shadow come from `present`, not from DWM.
        let hwnd = unsafe {
            let hinstance = GetModuleHandleW(None).unwrap_or_default();
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                CLASS_NAME,
                PCWSTR::null(),
                WS_POPUP | WS_CLIPSIBLINGS,
                x,
                y,
                w,
                h,
                Some(owner),
                None,
                Some(hinstance.into()),
                None,
            )?
        };
        Ok(hwnd)
    }

    unsafe extern "system" fn flyout_wndproc(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            // Layered windows are not sent `WM_PAINT`; this serves `PrintWindow` captures.
            WM_PRINTCLIENT => {
                let hdc = windows::Win32::Graphics::Gdi::HDC(wp.0 as *mut _);
                ACTIVE.with(|cell| {
                    if let Ok(guard) = cell.try_borrow()
                        && let Some(active) = guard.as_ref()
                        && let Some(canvas) = active.canvas_of(hwnd)
                    {
                        // SAFETY: copies our canvas into the caller's device context.
                        unsafe {
                            let _ = BitBlt(
                                hdc,
                                crate::popup_frame::SHADOW_LEFT,
                                crate::popup_frame::SHADOW_TOP,
                                canvas.width,
                                canvas.height,
                                Some(canvas.hdc()),
                                0,
                                0,
                                SRCCOPY,
                            );
                        }
                    }
                });
                LRESULT(0)
            }
            _ => {
                // SAFETY: default handling for all other messages on this popup window.
                unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
            }
        }
    }

    fn work_rect(pt: POINT) -> WorkRect {
        let r = reforge_win::dark_mode::monitor_work_area(pt);
        WorkRect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }

    fn open_submenu(
        owner: HWND,
        active: &mut ActiveFlyout,
        parent_depth: usize,
        parent_idx: usize,
        by_key: bool,
    ) {
        if let Some((idx, sub)) = active.subs.get_mut(parent_depth)
            && *idx == parent_idx
        {
            if by_key {
                sub.opened_by_key = true;
            }
            return;
        }
        close_submenus_from(active, parent_depth);
        let (parent_rect, parent_w, row_y, entries) = {
            let parent = active.pane(parent_depth);
            let Some(MenuEntry::Item {
                submenu: Some(entries),
                enabled: true,
                ..
            }) = parent.spec.entries.get(parent_idx)
            else {
                return;
            };
            let row_y = parent.rect.top + parent.layout.rows[parent_idx].y - parent.scroll_y;
            (parent.rect, parent.layout.width, row_y, entries.clone())
        };
        let sub_spec = MenuSpec::new(entries).min_width(180);
        let sub_layout = active.painter.layout(&sub_spec);
        let work = work_rect(POINT {
            x: parent_rect.left,
            y: row_y,
        });
        let (sx, sy, sh) = position_submenu(
            parent_rect.left,
            parent_w,
            row_y,
            sub_layout.width,
            sub_layout.content_height,
            work,
        );
        let Ok(sub_hwnd) = create_popup_hwnd(owner, sx, sy, sub_layout.width, sh) else {
            return;
        };
        let sub_w = sub_layout.width;
        let mut sub_pane = PaneState {
            strip: None,
            hwnd: sub_hwnd,
            spec: sub_spec,
            layout: sub_layout,
            rect: RECT {
                left: sx,
                top: sy,
                right: sx + sub_w,
                bottom: sy + sh,
            },
            hovered: None,
            pressed: None,
            hovered_quick: None,
            pressed_quick: None,
            scroll_y: 0,
            canvas: None,
            ring: false,
            opened_by_key: by_key,
        };
        sub_pane.redraw(&active.painter);
        // SAFETY: displays our newly created submenu without stealing activation.
        unsafe {
            let _ = ShowWindow(sub_hwnd, SW_SHOWNOACTIVATE);
        }
        active.subs.push((parent_idx, sub_pane));
    }

    fn close_submenus_from(active: &mut ActiveFlyout, depth: usize) {
        while active.subs.len() > depth {
            if let Some((_, sub)) = active.subs.pop() {
                // SAFETY: destroys only our own submenu window.
                unsafe {
                    let _ = DestroyWindow(sub.hwnd);
                }
            }
        }
    }

    /// Render a menu spec to an offscreen `Canvas` (for visual inspection and diagnostics).
    #[allow(dead_code)]
    pub fn render_offscreen(spec: &MenuSpec, hovered: Option<usize>) -> Option<Canvas> {
        let painter = Painter::new();
        let layout = painter.layout(spec);
        painter.render(
            spec,
            &layout,
            layout.content_height,
            hovered,
            None,
            None,
            None,
            0,
            false,
        )
    }

    /// Render the labelled strip of a context menu offscreen (`None` when the menu has no strip).
    #[allow(dead_code)]
    pub fn render_strip_offscreen(spec: &MenuSpec, hovered: Option<usize>) -> Option<Canvas> {
        let painter = Painter::new();
        let layout = painter.layout(spec);
        painter.render_strip(spec, &layout, hovered, None, false)
    }

    /// Has the user left the menu without choosing anything? Windows sends `WM_ACTIVATEAPP`,
    /// `WM_KILLFOCUS` and `WM_CAPTURECHANGED` straight to the window procedure instead of queueing
    /// them, so a modal loop on `GetMessage` never sees them. This polls the same facts instead:
    /// the owner went away, was minimized or hid, another application's window became the
    /// foreground window (click elsewhere, Alt+Tab, taskbar, Win key), or a mouse button went down
    /// outside every menu pane.
    fn should_dismiss(owner: HWND, buttons_were_up: &mut bool) -> bool {
        // SAFETY: plain queries about windows and the cursor, no pointers kept.
        let surroundings = unsafe {
            let fg = GetForegroundWindow();
            let down = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
                .iter()
                .any(|vk| GetAsyncKeyState(i32::from(vk.0)) < 0);
            if !down {
                *buttons_were_up = true;
            }
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            Surroundings {
                owner_usable: IsWindow(Some(owner)).as_bool()
                    && !IsIconic(owner).as_bool()
                    && IsWindowVisible(owner).as_bool(),
                foreground_root: (!fg.is_invalid())
                    .then(|| GetAncestor(fg, GA_ROOTOWNER).0 as isize),
                owner_root: GetAncestor(owner, GA_ROOTOWNER).0 as isize,
                button_down: down,
                buttons_were_up: *buttons_were_up,
                cursor_in_menu: ACTIVE.with(|cell| {
                    cell.try_borrow().ok().is_some_and(|guard| {
                        guard.as_ref().is_some_and(|active| {
                            (0..=active.deepest_depth()).any(|d| active.pane(d).contains_screen(pt))
                        })
                    })
                }),
            }
        };
        should_leave(surroundings)
    }

    /// Colour of the access key badges (measured on stock's menu opened with Shift+F10).
    const BADGE_BG: u32 = 0x767676;
    const BADGE_H: i32 = 24;

    /// Put stock's letter badges beside the entries and above the strip buttons: a grey box of 24 px
    /// height with white text, starting 4 px inside the menu's right edge. Returns the windows.
    fn show_badges(owner: HWND, tips: &[(bool, usize, String)]) -> Vec<HWND> {
        let mut out = Vec::new();
        let Some((root_rect, strip_rect, buttons, rows, scroll_y, top_bar_h)) =
            ACTIVE.with(|cell| {
                cell.borrow().as_ref().map(|a| {
                    (
                        a.root.rect,
                        a.root.strip.as_ref().map(|s| s.rect),
                        a.root.layout.quick_buttons.clone(),
                        a.root.layout.rows.clone(),
                        a.root.scroll_y,
                        a.root.layout.top_bar_h(),
                    )
                })
            })
        else {
            return out;
        };
        let work = work_rect(POINT {
            x: root_rect.left,
            y: root_rect.top,
        });
        let visible_h = root_rect.bottom - root_rect.top;
        let painter = Painter::new();
        for (quick, idx, text) in tips {
            let text_w = painter.label_text.width(text);
            let w = (text_w + 7).max(12);
            let (raw_x, raw_y) = if *quick {
                let Some(&(x0, _, x1, _)) = buttons.get(*idx) else {
                    continue;
                };
                let base = strip_rect.unwrap_or(root_rect);
                (base.left + (x0 + x1) / 2 - w / 2, base.top - 20)
            } else {
                let Some(row) = rows.get(*idx) else { continue };
                let ry = row.y - scroll_y;
                if ry + row.h <= top_bar_h || ry >= visible_h {
                    continue;
                }
                (
                    root_rect.right - 4,
                    root_rect.top + ry + (row.h - BADGE_H) / 2,
                )
            };
            let (x, y) = clamp_badge_pos(raw_x, raw_y, w, BADGE_H, work);
            let Ok(mut canvas) = Canvas::new(w, BADGE_H) else {
                continue;
            };
            canvas.fill_rect(0, 0, w, BADGE_H, BADGE_BG);
            let surface = TextSurface {
                premultiplied: BADGE_BG,
                alpha: 255,
                backdrop: BADGE_BG,
            };
            painter.shortcut_text.draw_on_surface(
                &mut canvas,
                ((w - painter.shortcut_text.width(text)) / 2, 5),
                text,
                0xffffff,
                255,
                surface,
            );
            let Ok(hwnd) = create_popup_hwnd(owner, x, y, w, BADGE_H) else {
                continue;
            };
            reforge_win::frame::flush();
            let pixels: Vec<u32> = canvas.pixels().iter().map(|p| p | 0xff00_0000).collect();
            if reforge_win::popup::present_layered(hwnd, (x, y), (w, BADGE_H), &pixels) {
                // SAFETY: shows our own popup without activating it.
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
                out.push(hwnd);
            } else {
                // SAFETY: destroys the popup that could not be drawn.
                let _ = unsafe { DestroyWindow(hwnd) };
            }
        }
        out
    }

    /// Display `spec` as a dark Win11 Fluent popup menu at `screen_pos` and return the chosen
    /// item's `id`, or `None` if dismissed. Immediately returns `Ok(None)` in diagnostic mode.
    pub fn show(
        owner: HWND,
        screen_pos: POINT,
        centered: bool,
        spec: MenuSpec,
    ) -> windows::core::Result<Option<usize>> {
        if diagnostic::is_diagnostic() || (spec.entries.is_empty() && spec.quick_actions.is_empty())
        {
            return Ok(None);
        }
        let _open_guard = OpenGuard::enter();

        let painter = Painter::new();
        let layout = painter.layout(&spec);
        let work = work_rect(screen_pos);
        let by_key = spec.by_key;
        let tips = spec.keytips();
        // The strip and the menu are placed as one block: the strip at the click point (or where
        // the block has to move to fit), the menu directly below it.
        let strip_h = if layout.strip { STRIP_H } else { 0 };
        let anchor_x = if spec.anchor_right {
            screen_pos.x - layout.width
        } else {
            screen_pos.x
        };
        let placed = position_root_with_strip_capped(
            anchor_x,
            screen_pos.y,
            centered,
            layout.width,
            layout.content_height,
            spec.max_height,
            strip_h,
            work,
        );
        let (x, y, visible_h) = (placed.x, placed.menu_y, placed.visible_h);
        let root_hwnd = create_popup_hwnd(owner, x, y, layout.width, visible_h)?;
        let root_w = layout.width;
        let strip = placed.strip_y.and_then(|block_y| {
            create_popup_hwnd(owner, x, block_y, root_w, STRIP_PANEL_H)
                .ok()
                .map(|hwnd| StripPane {
                    hwnd,
                    rect: RECT {
                        left: x,
                        top: block_y,
                        right: x + root_w,
                        bottom: block_y + STRIP_PANEL_H,
                    },
                    canvas: None,
                })
        });
        let mut root = PaneState {
            strip,
            hwnd: root_hwnd,
            spec,
            layout,
            rect: RECT {
                left: x,
                top: y,
                right: x + root_w,
                bottom: y + visible_h,
            },
            hovered: None,
            pressed: None,
            hovered_quick: None,
            pressed_quick: None,
            scroll_y: 0,
            canvas: None,
            ring: false,
            opened_by_key: false,
        };
        if by_key {
            // Opened with a key: the focus frame starts on the first thing that can be pressed.
            root.ring = true;
            let first_quick = root.spec.quick_actions.iter().position(|a| a.enabled);
            if first_quick.is_some() {
                root.hovered_quick = first_quick;
            } else {
                root.hovered = step_selection(&root.spec.entries, None, 1);
            }
        }
        root.redraw(&painter);
        if let Some(strip) = &root.strip {
            // SAFETY: shows our own strip popup without activating it.
            unsafe {
                let _ = ShowWindow(strip.hwnd, SW_SHOWNOACTIVATE);
            }
        }

        ACTIVE.with(|cell| {
            *cell.borrow_mut() = Some(ActiveFlyout {
                painter,
                root,
                subs: Vec::new(),
                tip: None,
                pending_help: None,
                pending_quick: None,
            });
        });

        // SAFETY: shows the popup without activating it and captures mouse input on our thread.
        unsafe {
            let _ = ShowWindow(root_hwnd, SW_SHOWNOACTIVATE);
            SetCapture(root_hwnd);
            SetTimer(Some(root_hwnd), DISMISS_TIMER, DISMISS_POLL_MS, None);
        }
        let badges = if by_key {
            show_badges(owner, &tips)
        } else {
            Vec::new()
        };
        let mut buttons_were_up = false;
        let mut typed = String::new();
        let mut last_pt = POINT::default();
        // SAFETY: writes the cursor position into the local point.
        let _ = unsafe { GetCursorPos(&mut last_pt) };

        let mut chosen: Option<usize> = None;
        let mut done = false;
        let mut moved_in_menu = false;
        let mut msg = MSG::default();

        // SAFETY: modal message loop for our live popup; exits on selection, dismissal or quit.
        unsafe {
            while !done {
                // 0 means WM_QUIT (the owner was closed while the menu was open). It has to go
                // back into the queue, or the program's own loop never sees it and the process
                // stays behind without a window.
                let got = GetMessageW(&mut msg, None, 0, 0).0;
                if got == 0 {
                    PostQuitMessage(msg.wParam.0 as i32);
                    break;
                }
                if got < 0 {
                    break;
                }
                match msg.message {
                    WM_TIMER if msg.hwnd == root_hwnd && msg.wParam.0 == DISMISS_TIMER => {
                        if should_dismiss(owner, &mut buttons_were_up) {
                            done = true;
                        } else {
                            ACTIVE.with(|cell| {
                                if let Some(active) = cell.borrow_mut().as_mut() {
                                    active.poll_help(owner);
                                }
                            });
                        }
                    }
                    WM_ACTIVATEAPP if msg.wParam.0 == 0 => {
                        done = true;
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    WM_CANCELMODE | WM_KILLFOCUS if msg.hwnd == owner || msg.hwnd == root_hwnd => {
                        done = true;
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    WM_CAPTURECHANGED => {
                        if GetCapture() != root_hwnd {
                            done = true;
                        }
                    }
                    WM_MOUSEMOVE => {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        if by_key {
                            // A menu that opens under a resting pointer must not take the focus
                            // from the key that opened it; only real movement counts.
                            if pt == last_pt {
                                continue;
                            }
                            last_pt = pt;
                            ACTIVE.with(|cell| {
                                if let Some(active) = cell.borrow_mut().as_mut() {
                                    let mut any = false;
                                    for d in 0..=active.deepest_depth() {
                                        any |= std::mem::take(&mut active.pane_mut(d).ring);
                                    }
                                    if any {
                                        for d in 0..=active.deepest_depth() {
                                            active.redraw_pane(d);
                                        }
                                    }
                                }
                            });
                        }
                        ACTIVE.with(|cell| {
                            let mut guard = cell.borrow_mut();
                            let Some(active) = guard.as_mut() else {
                                return;
                            };
                            let mut hit_depth: Option<usize> = None;
                            for d in (0..=active.deepest_depth()).rev() {
                                if active.pane(d).contains_screen(pt) {
                                    hit_depth = Some(d);
                                    break;
                                }
                            }
                            if let Some(d) = hit_depth {
                                moved_in_menu = true;
                                if d == 0 {
                                    let qhit = active.root.hit_quick_screen(pt);
                                    if qhit != active.root.hovered_quick {
                                        active.root.hovered_quick = qhit;
                                        if qhit.is_some() {
                                            active.root.hovered = None;
                                            close_submenus_from(active, 0);
                                        }
                                        active.root.redraw(&active.painter);
                                        active.update_tip(qhit);
                                    }
                                    if qhit.is_some() {
                                        return;
                                    }
                                } else {
                                    active.hide_tip();
                                }
                                let hit = active.pane(d).hit_screen(pt);
                                let changed = {
                                    let pane = active.pane_mut(d);
                                    let changed = hit != pane.hovered;
                                    if changed {
                                        pane.hovered = hit;
                                    }
                                    changed
                                };
                                if changed {
                                    active.hide_tip();
                                    if d == 0 {
                                        active.pending_help =
                                            hit.map(|idx| (idx, std::time::Instant::now()));
                                    }
                                    active.redraw_pane(d);
                                }
                                let opens_sub = hit.is_some_and(|idx| {
                                    matches!(
                                        active.pane(d).spec.entries.get(idx),
                                        Some(MenuEntry::Item {
                                            submenu: Some(_),
                                            enabled: true,
                                            ..
                                        })
                                    )
                                });
                                if let Some(idx) = hit {
                                    if opens_sub {
                                        open_submenu(owner, active, d, idx, false);
                                    } else if changed {
                                        close_submenus_from(active, d);
                                    }
                                }
                            } else {
                                active.hide_tip();
                                if active.root.hovered_quick.take().is_some() {
                                    active.root.redraw(&active.painter);
                                }
                                if let Some(first_mouse_sub) =
                                    active.subs.iter().position(|(_, sub)| {
                                        should_close_submenu_on_leave(sub.opened_by_key, false)
                                    })
                                {
                                    close_submenus_from(active, first_mouse_sub);
                                }
                                for d in 0..=active.deepest_depth() {
                                    if active.pane_mut(d).hovered.take().is_some() {
                                        active.redraw_pane(d);
                                    }
                                }
                            }
                        });
                    }
                    WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_NCLBUTTONDOWN
                    | WM_NCRBUTTONDOWN => {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        let mut outside = false;
                        ACTIVE.with(|cell| {
                            let mut guard = cell.borrow_mut();
                            let Some(active) = guard.as_mut() else {
                                outside = true;
                                return;
                            };
                            let mut hit_depth: Option<usize> = None;
                            for d in (0..=active.deepest_depth()).rev() {
                                if active.pane(d).contains_screen(pt) {
                                    hit_depth = Some(d);
                                    break;
                                }
                            }
                            let Some(d) = hit_depth else {
                                outside = true;
                                return;
                            };
                            if d == 0
                                && let Some(qhit) = active.root.hit_quick_screen(pt)
                            {
                                active.root.pressed_quick = Some(qhit);
                                active.root.hovered_quick = Some(qhit);
                                active.root.redraw(&active.painter);
                                return;
                            }
                            let hit = active.pane(d).hit_screen(pt);
                            {
                                let pane = active.pane_mut(d);
                                pane.pressed = hit;
                                pane.hovered = hit;
                            }
                            active.redraw_pane(d);
                            if let Some(idx) = hit
                                && matches!(
                                    active.pane(d).spec.entries.get(idx),
                                    Some(MenuEntry::Item {
                                        submenu: Some(_),
                                        enabled: true,
                                        ..
                                    })
                                )
                            {
                                open_submenu(owner, active, d, idx, false);
                            }
                        });
                        if outside {
                            done = true;
                        }
                    }
                    WM_LBUTTONUP => {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        ACTIVE.with(|cell| {
                            let mut guard = cell.borrow_mut();
                            let Some(active) = guard.as_mut() else {
                                return;
                            };
                            let mut hit_depth: Option<usize> = None;
                            for d in (0..=active.deepest_depth()).rev() {
                                if active.pane(d).contains_screen(pt) {
                                    hit_depth = Some(d);
                                    break;
                                }
                            }
                            let Some(d) = hit_depth else {
                                active.root.pressed = None;
                                active.root.pressed_quick = None;
                                for (_, s) in &mut active.subs {
                                    s.pressed = None;
                                }
                                return;
                            };
                            if d == 0
                                && let Some(qhit) = active.root.hit_quick_screen(pt)
                            {
                                let allow =
                                    active.root.pressed_quick == Some(qhit) || moved_in_menu;
                                active.root.pressed_quick = None;
                                if allow
                                    && let Some(action) = active.root.spec.quick_actions.get(qhit)
                                    && action.enabled
                                {
                                    chosen = Some(action.id);
                                    done = true;
                                }
                                return;
                            }
                            active.root.pressed_quick = None;
                            let hit = active.pane(d).hit_screen(pt);
                            let allow = active.pane(d).pressed == hit || moved_in_menu;
                            active.pane_mut(d).pressed = None;
                            if allow
                                && let Some(idx) = hit
                                && let Some(MenuEntry::Item {
                                    id,
                                    enabled: true,
                                    submenu,
                                    ..
                                }) = active.pane(d).spec.entries.get(idx)
                            {
                                if submenu.is_some() {
                                    open_submenu(owner, active, d, idx, false);
                                } else {
                                    chosen = Some(*id);
                                    done = true;
                                }
                            }
                        });
                    }
                    WM_MOUSEWHEEL => {
                        let delta = ((msg.wParam.0 >> 16) as i16) as i32;
                        if delta == 0 {
                            continue;
                        }
                        let step = if delta > 0 { -ITEM_H * 2 } else { ITEM_H * 2 };
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        ACTIVE.with(|cell| {
                            let mut guard = cell.borrow_mut();
                            let Some(active) = guard.as_mut() else {
                                return;
                            };
                            for d in (0..=active.deepest_depth()).rev() {
                                if active.pane(d).contains_screen(pt)
                                    && active.pane(d).max_scroll() > 0
                                {
                                    let pane = active.pane_mut(d);
                                    pane.scroll_y = clamp_scroll(
                                        pane.scroll_y + step,
                                        pane.layout.content_height,
                                        pane.visible_h(),
                                    );
                                    pane.hovered = pane.hit_screen(pt);
                                    active.redraw_pane(d);
                                    return;
                                }
                            }
                        });
                    }
                    WM_KEYDOWN | WM_SYSKEYDOWN => {
                        let vk = msg.wParam.0 as u16;
                        // Letters come back as WM_CHAR for the access keys.
                        let _ = TranslateMessage(&msg);
                        ACTIVE.with(|cell| {
                            let mut guard = cell.borrow_mut();
                            let Some(active) = guard.as_mut() else {
                                done = true;
                                return;
                            };
                            let d = active.deepest_depth();
                            let in_strip = d == 0 && active.root.hovered_quick.is_some();
                            let nav = [
                                VK_LEFT.0, VK_RIGHT.0, VK_UP.0, VK_DOWN.0, VK_PRIOR.0, VK_NEXT.0,
                            ]
                            .contains(&vk);
                            if nav {
                                typed.clear();
                                for dd in 0..=d {
                                    if !active.pane(dd).ring {
                                        active.pane_mut(dd).ring = true;
                                        active.redraw_pane(dd);
                                    }
                                }
                            }
                            if vk == VK_ESCAPE.0 || (vk == VK_LEFT.0 && !in_strip) {
                                if d > 0 {
                                    close_submenus_from(active, d - 1);
                                } else {
                                    done = true;
                                }
                            } else if (vk == VK_LEFT.0 || vk == VK_RIGHT.0) && in_strip {
                                let n = active.root.spec.quick_actions.len();
                                let dir: isize = if vk == VK_RIGHT.0 { 1 } else { -1 };
                                let mut i = active.root.hovered_quick.unwrap_or(0) as isize;
                                for _ in 0..n {
                                    i = (i + dir).rem_euclid(n as isize);
                                    if active.root.spec.quick_actions[i as usize].enabled {
                                        break;
                                    }
                                }
                                active.root.hovered_quick = Some(i as usize);
                                active.update_tip(Some(i as usize));
                                active.root.redraw(&active.painter);
                            } else if vk == VK_RIGHT.0 {
                                if let Some(idx) = active.pane(d).hovered {
                                    open_submenu(owner, active, d, idx, true);
                                    let nd = active.deepest_depth();
                                    if nd > d {
                                        let next =
                                            step_selection(&active.pane(nd).spec.entries, None, 1);
                                        active.pane_mut(nd).hovered = next;
                                        active.pane_mut(nd).ring = true;
                                        active.redraw_pane(nd);
                                    }
                                }
                            } else if vk == VK_PRIOR.0 || vk == VK_NEXT.0 {
                                let dir = if vk == VK_NEXT.0 { 1 } else { -1 };
                                if in_strip {
                                    active.root.hovered_quick = None;
                                    active.update_tip(None);
                                }
                                let pane = active.pane_mut(d);
                                let items_top = pane.layout.top_bar_h();
                                let page_rows =
                                    ((pane.visible_h() - items_top - MENU_PAD_Y * 2) / ITEM_H)
                                        .max(1) as usize;
                                let next = page_selection(
                                    &pane.spec.entries,
                                    pane.hovered,
                                    page_rows,
                                    dir,
                                );
                                pane.hovered = next;
                                if let Some(i) = next {
                                    pane.ensure_visible(i);
                                }
                                active.redraw_pane(d);
                            } else if vk == VK_UP.0 || vk == VK_DOWN.0 {
                                let dir = if vk == VK_DOWN.0 { 1 } else { -1 };
                                if in_strip {
                                    // Down leaves the strip for the first row, Up wraps to the
                                    // last one.
                                    active.root.hovered_quick = None;
                                    active.update_tip(None);
                                    let next = step_selection(&active.root.spec.entries, None, dir);
                                    active.root.hovered = next;
                                    if let Some(i) = next {
                                        active.root.ensure_visible(i);
                                    }
                                    active.root.redraw(&active.painter);
                                    return;
                                }
                                let current = active.pane(d).hovered;
                                let next =
                                    step_selection(&active.pane(d).spec.entries, current, dir);
                                // Up from the first row (or down past the last one) goes round
                                // through the strip, when there is one.
                                let wraps = match (current, next) {
                                    (Some(c), Some(n)) => {
                                        (dir > 0 && n <= c) || (dir < 0 && n >= c)
                                    }
                                    _ => false,
                                };
                                let strip_first = active
                                    .root
                                    .spec
                                    .quick_actions
                                    .iter()
                                    .position(|a| a.enabled);
                                if d == 0 && wraps && strip_first.is_some() {
                                    active.root.hovered = None;
                                    active.root.hovered_quick = if dir > 0 {
                                        strip_first
                                    } else {
                                        active
                                            .root
                                            .spec
                                            .quick_actions
                                            .iter()
                                            .rposition(|a| a.enabled)
                                    };
                                    active.update_tip(active.root.hovered_quick);
                                    active.root.redraw(&active.painter);
                                    return;
                                }
                                let pane = active.pane_mut(d);
                                pane.hovered = next;
                                if let Some(i) = next {
                                    pane.ensure_visible(i);
                                }
                                active.redraw_pane(d);
                            } else if vk == VK_RETURN.0 || vk == VK_SPACE.0 {
                                if in_strip {
                                    let pick = active
                                        .root
                                        .hovered_quick
                                        .and_then(|i| active.root.spec.quick_actions.get(i))
                                        .filter(|a| a.enabled)
                                        .map(|a| a.id);
                                    if let Some(id) = pick {
                                        chosen = Some(id);
                                        done = true;
                                    }
                                } else if let Some(idx) = active.pane(d).hovered {
                                    let info =
                                        active.pane(d).spec.entries.get(idx).and_then(
                                            |e| match e {
                                                MenuEntry::Item {
                                                    id,
                                                    enabled: true,
                                                    submenu,
                                                    ..
                                                } => Some((*id, submenu.is_some())),
                                                _ => None,
                                            },
                                        );
                                    if let Some((id, has_sub)) = info {
                                        if has_sub {
                                            open_submenu(owner, active, d, idx, true);
                                            let nd = active.deepest_depth();
                                            if nd > d {
                                                let next = step_selection(
                                                    &active.pane(nd).spec.entries,
                                                    None,
                                                    1,
                                                );
                                                active.pane_mut(nd).hovered = next;
                                                active.pane_mut(nd).ring = true;
                                                active.redraw_pane(nd);
                                            }
                                        } else {
                                            chosen = Some(id);
                                            done = true;
                                        }
                                    }
                                }
                            }
                        });
                    }
                    WM_CHAR => {
                        // An access key: its letter, then its digit when the letter is shared.
                        let Some(ch) = char::from_u32(msg.wParam.0 as u32)
                            .filter(|c| c.is_alphanumeric())
                            .map(|c| c.to_uppercase().next().unwrap_or(c))
                        else {
                            continue;
                        };
                        let tips: &Vec<(bool, usize, String)> = &tips;
                        typed.push(ch);
                        let mut hits: Vec<&(bool, usize, String)> =
                            tips.iter().filter(|t| t.2.starts_with(&typed)).collect();
                        if hits.is_empty() {
                            typed.clear();
                            typed.push(ch);
                            hits = tips.iter().filter(|t| t.2.starts_with(&typed)).collect();
                        }
                        if hits.is_empty() {
                            typed.clear();
                            continue;
                        }
                        let Some(&&(quick, idx, ref text)) = hits.first() else {
                            continue;
                        };
                        if hits.len() > 1 || *text != typed {
                            continue;
                        }
                        typed.clear();
                        ACTIVE.with(|cell| {
                            let mut guard = cell.borrow_mut();
                            let Some(active) = guard.as_mut() else {
                                return;
                            };
                            if active.deepest_depth() > 0 {
                                return;
                            }
                            if quick {
                                if let Some(a) = active.root.spec.quick_actions.get(idx) {
                                    chosen = Some(a.id);
                                    done = true;
                                }
                            } else if let Some(MenuEntry::Item { id, submenu, .. }) =
                                active.root.spec.entries.get(idx)
                            {
                                if submenu.is_some() {
                                    active.root.hovered_quick = None;
                                    active.root.hovered = Some(idx);
                                    open_submenu(owner, active, 0, idx, true);
                                    let nd = active.deepest_depth();
                                    if nd > 0 {
                                        let next =
                                            step_selection(&active.pane(nd).spec.entries, None, 1);
                                        active.pane_mut(nd).hovered = next;
                                        active.pane_mut(nd).ring = true;
                                        active.redraw_pane(nd);
                                    }
                                    active.root.ring = true;
                                    active.root.redraw(&active.painter);
                                } else {
                                    chosen = Some(*id);
                                    done = true;
                                }
                            }
                        });
                    }
                    _ => {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }

            let _ = KillTimer(Some(root_hwnd), DISMISS_TIMER);
            if GetCapture() == root_hwnd {
                let _ = ReleaseCapture();
            }
        }

        for badge in badges {
            // SAFETY: destroys a badge popup this function created.
            let _ = unsafe { DestroyWindow(badge) };
        }
        ACTIVE.with(|cell| {
            if let Some(mut active) = cell.borrow_mut().take() {
                active.hide_tip();
                close_submenus_from(&mut active, 0);
                // SAFETY: destroys our own root popup window and its strip.
                unsafe {
                    if let Some(strip) = &active.root.strip {
                        let _ = DestroyWindow(strip.hwnd);
                    }
                    let _ = DestroyWindow(active.root.hwnd);
                }
            }
        });

        Ok(chosen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calm() -> Surroundings {
        Surroundings {
            owner_usable: true,
            foreground_root: Some(7),
            owner_root: 7,
            button_down: false,
            buttons_were_up: true,
            cursor_in_menu: true,
        }
    }

    #[test]
    fn menu_stays_while_the_user_is_in_it() {
        assert!(!should_leave(calm()));
        // No foreground window at all (lock screen, hidden desktop): not a reason to close.
        assert!(!should_leave(Surroundings {
            foreground_root: None,
            ..calm()
        }));
        // A click inside the menu is fine, the opening click still held is fine.
        assert!(!should_leave(Surroundings {
            button_down: true,
            ..calm()
        }));
        assert!(!should_leave(Surroundings {
            button_down: true,
            buttons_were_up: false,
            cursor_in_menu: false,
            ..calm()
        }));
    }

    #[test]
    fn menu_closes_when_the_user_goes_elsewhere() {
        // Another application became the foreground window (click elsewhere, Alt+Tab, taskbar).
        assert!(should_leave(Surroundings {
            foreground_root: Some(99),
            ..calm()
        }));
        // The owner is gone, hidden or minimized.
        assert!(should_leave(Surroundings {
            owner_usable: false,
            ..calm()
        }));
        // A button went down outside every pane after the opening click ended.
        assert!(should_leave(Surroundings {
            button_down: true,
            cursor_in_menu: false,
            ..calm()
        }));
    }

    #[test]
    fn menu_width_is_label_plus_16_like_stock() {
        // Measured on stock: "Mittelgroße Symbole" is 128 px wide, the menu 216 px.
        let spec = MenuSpec::new(vec![
            MenuEntry::item(1, "Mittelgroße Symbole")
                .icon('\u{E8B9}')
                .radio(false),
            MenuEntry::item(2, "Kleine Symbole")
                .icon('\u{E80A}')
                .radio(false),
        ]);
        let layout =
            MenuLayout::compute(&spec, |s| if s.starts_with('M') { 128 } else { 90 }, |_| 0);
        assert_eq!(layout.width, 216);
        // Einblenden submenu: "Dateinamenerweiterungen" is 163 px wide, the menu about 251.
        let sub = MenuSpec::new(vec![
            MenuEntry::item(1, "Dateinamenerweiterungen")
                .icon('\u{E8A5}')
                .check(true),
        ]);
        let layout = MenuLayout::compute(&sub, |_| 163, |_| 0);
        assert!((250..=253).contains(&layout.width), "{}", layout.width);
    }

    #[test]
    fn stock_view_menu_height_matches_362px() {
        // 8 view modes + sep + 2 panes + sep + 1 submenu = 362 px exact (measured from stock).
        let mut entries = Vec::new();
        for i in 0..8 {
            entries.push(
                MenuEntry::item(100 + i, "Extra große Symbole")
                    .icon('\u{E80A}')
                    .radio(i == 0),
            );
        }
        entries.push(MenuEntry::Separator);
        entries.push(
            MenuEntry::item(200, "Detailbereich")
                .icon('\u{E90C}')
                .radio(false),
        );
        entries.push(
            MenuEntry::item(201, "Vorschaufenster")
                .icon('\u{E8A0}')
                .radio(true),
        );
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::item(202, "Einblenden").submenu(vec![
            MenuEntry::item(300, "Dateinamenerweiterungen").check(true),
            MenuEntry::item(301, "Ausgeblendete Elemente").check(true),
        ]));
        let spec = MenuSpec::new(entries).min_width(216);
        // Stock's widest label ("Extra große Symbole") measures 117 px at 14 px Segoe UI Variable.
        let layout = MenuLayout::compute(&spec, |s| if s.len() > 15 { 117 } else { 80 }, |_| 0);
        assert_eq!(layout.content_height, 362);
        assert_eq!(layout.width, 216);
        assert_eq!(layout.indicator_x, 18);
        assert_eq!(layout.icon_x, 43);
        assert_eq!(layout.label_x, 72);
        assert!(layout.quick_buttons.is_empty());
        assert_eq!(layout.items_top_y, MENU_PAD_Y);
    }

    #[test]
    fn quick_action_bar_layout_and_hit_testing() {
        let actions = vec![
            QuickAction::new(10, '\u{E8C6}', "Ausschneiden"),
            QuickAction::new(11, '\u{E8C8}', "Kopieren"),
            QuickAction::new(12, '\u{E8AC}', "Umbenennen").enabled(false),
            QuickAction::new(13, '\u{E72D}', "Freigeben"),
            QuickAction::new(14, '\u{E74D}', "Löschen"),
            QuickAction::new(15, '\u{E77F}', "Extra"), // truncated to 5
        ];
        let spec = MenuSpec::new(vec![
            MenuEntry::item(1, "Öffnen").icon('\u{E8E5}'),
            MenuEntry::item(2, "Eigenschaften").icon('\u{E946}'),
        ])
        .quick_actions(actions);
        assert_eq!(spec.quick_actions.len(), QUICK_MAX_ACTIONS);

        let layout = MenuLayout::compute(&spec, |_| 80, |_| 0);
        assert_eq!(layout.quick_buttons.len(), 5);
        assert_eq!(layout.items_top_y, QUICK_BAR_H + SEP_H + MENU_PAD_Y);
        assert_eq!(
            layout.content_height,
            QUICK_BAR_H + SEP_H + MENU_PAD_Y * 2 + ITEM_H * 2
        );
        // Min width for 5 buttons: 2*8 + 5*36 + 4*4 = 212
        assert!(layout.width >= 212);

        // Hit-testing each quick button
        assert_eq!(layout.hit_quick(&spec.quick_actions, 10, 10), Some(0));
        assert_eq!(layout.hit_quick(&spec.quick_actions, 50, 10), Some(1));
        assert_eq!(layout.hit_quick(&spec.quick_actions, 90, 10), Some(2));
        assert_eq!(layout.hit_quick(&spec.quick_actions, 130, 10), Some(3));
        assert_eq!(layout.hit_quick(&spec.quick_actions, 170, 10), Some(4));
        // Gap between buttons misses
        assert_eq!(layout.hit_quick(&spec.quick_actions, 45, 10), None);
        // Item hit ignores the quick bar region
        assert_eq!(layout.hit(&spec.entries, 20, 10, 0), None);
        assert_eq!(layout.hit(&spec.entries, 20, QUICK_BAR_H + 1, 0), None);
        // First item starts at items_top_y
        assert_eq!(
            layout.hit(&spec.entries, 20, layout.items_top_y + 4, 0),
            Some(0)
        );
        assert_eq!(
            layout.hit(&spec.entries, 20, layout.items_top_y + ITEM_H + 4, 0),
            Some(1)
        );
    }

    #[test]
    fn clamping_keeps_popup_inside_monitor_work_area() {
        let work = WorkRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let (x, y, h) = position_root(1900, 1000, false, 220, 300, work);
        assert!(x >= 4 && x + 220 <= 1916);
        assert!(y >= 4 && y + h <= 1036);
        assert_eq!(h, 300);

        // Tall dropdown gets clamped to work area height so it scrolls instead of clipping.
        let (_, _, h_tall) = position_root(200, 100, false, 200, 5000, work);
        assert_eq!(h_tall, 1024);
    }

    #[test]
    fn strip_and_menu_fit_below_when_space_available() {
        let work = WorkRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let p = position_root_with_strip(300, 200, false, 357, 409, STRIP_H, work);
        assert_eq!(p.x, 300);
        assert_eq!(p.strip_y, Some(200));
        assert_eq!(p.menu_y, 200 + STRIP_H);
        assert_eq!(p.visible_h, 409);
        assert!(p.strip_y.unwrap() + STRIP_PANEL_H < p.menu_y);
        assert!(p.menu_y + p.visible_h <= work.bottom - 4);
    }

    #[test]
    fn strip_and_menu_flip_above_near_bottom_edge() {
        let work = WorkRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        // Shift+F10 at y = 620 with strip (60) + zip menu (409) = 469 exceeds 1040 - 4 - 620.
        let p = position_root_with_strip(300, 620, false, 357, 409, STRIP_H, work);
        let sy = p.strip_y.expect("strip must stay placed");
        assert!(sy >= work.top + 4);
        assert_eq!(p.menu_y, sy + STRIP_H);
        assert!(sy + STRIP_PANEL_H < p.menu_y);
        assert_eq!(p.visible_h, 409);
        assert!(p.menu_y + p.visible_h <= 620);

        // Same anchor in an 800 px tall work area also flips cleanly above without clipping.
        let short = WorkRect {
            left: 0,
            top: 0,
            right: 1260,
            bottom: 800,
        };
        let p2 = position_root_with_strip(300, 620, false, 357, 409, STRIP_H, short);
        let sy2 = p2.strip_y.expect("strip must stay placed");
        assert!(sy2 >= short.top + 4);
        assert_eq!(p2.menu_y, sy2 + STRIP_H);
        assert!(sy2 + STRIP_PANEL_H < p2.menu_y);
        assert!(p2.menu_y + p2.visible_h <= short.bottom - 4);
    }

    #[test]
    fn strip_and_menu_clamp_and_scroll_in_short_work_area() {
        // Neither below nor above with 36 px gap fits, so the block clamps flush to bottom - 4.
        let medium = WorkRect {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 600,
        };
        let p = position_root_with_strip(300, 500, false, 357, 409, STRIP_H, medium);
        let sy = p.strip_y.unwrap();
        assert_eq!(sy, 127);
        assert_eq!(p.menu_y, 127 + STRIP_H);
        assert_eq!(p.visible_h, 409);
        assert_eq!(p.menu_y + p.visible_h, medium.bottom - 4);

        // Work area shorter than menu + strip: menu scrolls and keeps valid height.
        let tiny = WorkRect {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 400,
        };
        let pt = position_root_with_strip(300, 350, false, 357, 409, STRIP_H, tiny);
        let tsy = pt.strip_y.unwrap();
        assert!(tsy >= tiny.top + 4);
        assert_eq!(pt.menu_y, tsy + STRIP_H);
        assert_eq!(pt.visible_h, 324);
        assert!(pt.menu_y + pt.visible_h <= tiny.bottom - 4);

        // Degenerate work area shorter than strip + min menu row never produces <= 0 height.
        let micro = WorkRect {
            left: 0,
            top: 0,
            right: 640,
            bottom: 60,
        };
        let pm = position_root_with_strip(100, 30, false, 357, 409, STRIP_H, micro);
        assert!(pm.visible_h >= ITEM_H + MENU_PAD_Y * 2);
        assert_eq!(pm.menu_y, pm.strip_y.unwrap() + STRIP_H);
    }

    #[test]
    fn badge_pos_clamps_inside_work_area() {
        let work = WorkRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        assert_eq!(clamp_badge_pos(100, -16, 20, 24, work), (100, 0));
        assert_eq!(clamp_badge_pos(1916, 500, 24, 24, work), (1896, 500));
        assert_eq!(clamp_badge_pos(100, 1030, 20, 24, work), (100, 1016));
    }

    #[test]
    fn keyboard_step_skips_separators_and_disabled() {
        let entries = vec![
            MenuEntry::item(1, "A"),
            MenuEntry::Separator,
            MenuEntry::item(2, "B").enabled(false),
            MenuEntry::item(3, "C"),
        ];
        assert_eq!(step_selection(&entries, None, 1), Some(0));
        assert_eq!(step_selection(&entries, Some(0), 1), Some(3));
        assert_eq!(step_selection(&entries, Some(3), 1), Some(0));
        assert_eq!(step_selection(&entries, Some(0), -1), Some(3));
    }

    #[test]
    fn mixed_submenu_and_shortcut_width_prevents_truncation() {
        let entries = vec![
            MenuEntry::item(1, "Ansicht")
                .icon('\u{E8B9}')
                .submenu(vec![MenuEntry::item(10, "Details")]),
            MenuEntry::Separator,
            MenuEntry::item(2, "Weitere Optionen anzeigen")
                .shortcut("Umschalt+F10")
                .icon('\u{E712}'),
        ];
        let spec = MenuSpec::new(entries).min_width(260);
        let label_w = 175;
        let sc_w = 78;
        let layout = MenuLayout::compute(
            &spec,
            |s| {
                if s == "Weitere Optionen anzeigen" {
                    label_w
                } else {
                    52
                }
            },
            |s| if s == "Umschalt+F10" { sc_w } else { 0 },
        );
        let required = layout.label_x + label_w + SHORTCUT_GAP + sc_w + 16;
        assert_eq!(layout.width, required);
        // Renderer reserves 14 + sc_w + SHORTCUT_GAP; verify full label fits without ellipsis.
        let avail = layout.width - layout.label_x - (14 + sc_w + SHORTCUT_GAP);
        assert!(
            avail >= label_w,
            "label truncated: avail={avail} < {label_w}"
        );
    }

    #[test]
    fn labeled_strip_follows_stocks_geometry_and_balances_extra_width() {
        let labels = [
            "Ausschneiden",
            "Kopieren",
            "Umbenennen",
            "Freigabe",
            "Löschen",
        ];
        let widths = [75, 47, 74, 48, 44];
        let actions: Vec<QuickAction> = labels
            .iter()
            .enumerate()
            .map(|(i, &l)| {
                let action = QuickAction::new(10 + i, '\u{E8C6}', l);
                if l == "Freigabe" {
                    action.wide_gap_after()
                } else {
                    action
                }
            })
            .collect();
        let measure_sc = |s: &str| labels.iter().position(|&l| l == s).map_or(0, |i| widths[i]);
        let spec = MenuSpec::new(vec![
            MenuEntry::item(1, "Als Pfad kopieren").icon('\u{E8C8}'),
        ])
        .min_width(0)
        .quick_actions(actions)
        .labeled_strip(vec![9, 9]);
        let layout = MenuLayout::compute(&spec, |_| 120, measure_sc);
        assert!(layout.strip);
        // Stock's file menu: buttons 75, 56, 74, 56, 56 and a panel 357 wide.
        let boxes: Vec<(i32, i32)> = layout
            .quick_buttons
            .iter()
            .map(|&(x0, _, x1, _)| (x0, x1 - x0))
            .collect();
        assert_eq!(boxes, [(4, 75), (86, 56), (149, 74), (230, 56), (295, 56)]);
        assert_eq!(layout.width, 357);
        // A wider body leaves the buttons as they are: stock does not stretch them.
        let wide_spec = MenuSpec::new(vec![MenuEntry::item(1, "Wide row").icon('\u{E8C8}')])
            .min_width(450)
            .quick_actions(spec.quick_actions.clone())
            .labeled_strip(vec![9, 9]);
        let wide = MenuLayout::compute(&wide_spec, |_| 120, measure_sc);
        assert_eq!(wide.width, 450);
        assert_eq!(wide.quick_buttons, layout.quick_buttons);
    }

    #[test]
    fn submenu_flips_left_near_monitor_edge() {
        let work = WorkRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let (sx, _, _) = position_submenu(1720, 200, 300, 220, 100, work);
        assert_eq!(sx, 1504);
    }

    #[test]
    fn max_height_clamps_and_keeps_anchor_below_bar() {
        let work = WorkRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let entries: Vec<MenuEntry> = (0..50)
            .map(|i| MenuEntry::item(i + 1, format!("Ordner-{i:02}")))
            .collect();
        let spec = MenuSpec::new(entries).min_width(140).max_height(340);
        let layout = MenuLayout::compute(&spec, |_| 120, |_| 0);
        assert_eq!(layout.content_height, 50 * ITEM_H + MENU_PAD_Y * 2);
        assert!(layout.content_height > 340);
        // Anchored below the address bar at y=82: stays at y=82 with height capped to 340.
        let (x, y, vis_h) = position_root_capped(
            300,
            82,
            false,
            layout.width,
            layout.content_height,
            spec.max_height,
            work,
        );
        assert_eq!((x, y, vis_h), (300, 82, 340));
        // Smaller work area still wins over max_height.
        let tiny = WorkRect {
            left: 0,
            top: 0,
            right: 800,
            bottom: 200,
        };
        assert_eq!(clamp_max_height(1000, Some(340), tiny.bottom - 16), 184);
        // When content fits under max_height, popup keeps exact natural height.
        assert_eq!(clamp_max_height(132, Some(340), 1024), 132);
    }

    #[test]
    fn max_width_overrides_default_480_cap_and_truncates_wider() {
        let entries = vec![MenuEntry::item(1, "Very long folder name")];
        let default_layout = MenuLayout::compute(&MenuSpec::new(entries.clone()), |_| 620, |_| 0);
        assert_eq!(default_layout.width, 480);

        let crumb_spec = MenuSpec::new(entries.clone()).min_width(140).max_width(608);
        let wide_layout = MenuLayout::compute(&crumb_spec, |_| 620, |_| 0);
        assert_eq!(wide_layout.width, 608);

        let fit_spec = MenuSpec::new(entries).min_width(140).max_width(608);
        let fit_layout = MenuLayout::compute(&fit_spec, |_| 500, |_| 0);
        assert_eq!(fit_layout.width, 14 + 500 + 16);
    }

    #[test]
    fn scroll_offset_clamping_and_hit_testing_under_scroll() {
        let entries: Vec<MenuEntry> = (0..30)
            .map(|i| MenuEntry::item(i + 1, format!("Item {i}")))
            .collect();
        let spec = MenuSpec::new(entries.clone())
            .min_width(200)
            .max_height(340);
        let layout = MenuLayout::compute(&spec, |_| 80, |_| 0);
        let visible_h = 340;
        let max_s = layout.content_height - visible_h;
        assert!(max_s > 0);

        assert_eq!(clamp_scroll(-50, layout.content_height, visible_h), 0);
        assert_eq!(clamp_scroll(128, layout.content_height, visible_h), 128);
        assert_eq!(
            clamp_scroll(max_s + 500, layout.content_height, visible_h),
            max_s
        );
        // Non-scrollable content always clamps to 0.
        assert_eq!(clamp_scroll(200, 100, 340), 0);

        // At scroll_y = 0, row 0 sits at items_top_y.
        assert_eq!(layout.hit(&entries, 20, layout.items_top_y + 4, 0), Some(0));
        // After scrolling down by 3 rows, clicking the same y hits row 3.
        assert_eq!(
            layout.hit(&entries, 20, layout.items_top_y + 4, ITEM_H * 3),
            Some(3)
        );
        // Clicking the bottom visible area when scrolled to max_s hits the last row.
        assert_eq!(
            layout.hit(&entries, 20, visible_h - MENU_PAD_Y - 4, max_s),
            Some(29)
        );
    }

    #[test]
    fn page_selection_steps_and_clamps_without_wrapping() {
        let entries = vec![
            MenuEntry::item(1, "0"),
            MenuEntry::Separator,
            MenuEntry::item(2, "2").enabled(false),
            MenuEntry::item(3, "3"),
            MenuEntry::item(4, "4"),
            MenuEntry::item(5, "5"),
        ];
        assert_eq!(page_selection(&entries, None, 2, 1), Some(0));
        assert_eq!(page_selection(&entries, None, 2, -1), Some(5));
        assert_eq!(page_selection(&entries, Some(0), 2, 1), Some(4));
        assert_eq!(page_selection(&entries, Some(4), 10, 1), Some(5));
        assert_eq!(page_selection(&entries, Some(5), 2, -1), Some(3));
        assert_eq!(page_selection(&entries, Some(3), 10, -1), Some(0));
    }

    #[test]
    fn submenu_leave_and_open_guard_state() {
        assert!(should_close_submenu_on_leave(false, false));
        assert!(!should_close_submenu_on_leave(false, true));
        assert!(!should_close_submenu_on_leave(true, false));
        assert!(!should_close_submenu_on_leave(true, true));

        assert!(!is_open());
        {
            let _g1 = OpenGuard::enter();
            assert!(is_open());
            {
                let _g2 = OpenGuard::enter();
                assert!(is_open());
            }
            assert!(is_open());
        }
        assert!(!is_open());
    }
}
