//! Measured title strip and tab geometry. All positions are reference coordinates.
//! One tab is measured; shrinking multiple tabs is provisional until stock is captured.

pub type Rect = (i32, i32, i32, i32);
pub const HEIGHT: i32 = 40;
pub const BACKDROP: u32 = 0x0a0a0a;
const TAB_BG: u32 = 0x1f1f1f;
/// The rule between two unselected tabs, over `BACKDROP`.
const TAB_SEPARATOR: u32 = 0x1e1e1e;
/// Caption glyph ink of an inactive window, as a share of the active one, before the inactive
/// strip colour is applied: it ends at stock's 121 over `#202020`.
const INACTIVE_CAPTION_INK: f32 = 0.398;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Tab(usize),
    CloseTab(usize),
    Add,
    /// The arrows at the ends of a strip with more tabs than fit.
    ScrollLeft,
    ScrollRight,
    Minimize,
    Maximize,
    CloseWindow,
}

fn inside(r: Rect, x: i32, y: i32) -> bool {
    x >= r.0 && x < r.2 && y >= r.1 && y < r.3
}

/// Tabs never get narrower than this; with more of them the strip scrolls (measured on stock,
/// 2026-12-25: 10 tabs at 101 px fit in a 1260 px window, 13 scroll at exactly 100).
pub const MIN_TAB_W: i32 = 100;
const TAB_W_MAX: i32 = 240;
/// The strip's first x, and where the scrolled tabs may show (between the two arrows).
const STRIP_X: i32 = 16;
const VIEW_X: i32 = 48;
/// Distance from the strip's end to the end of the scrolled tabs.
const VIEW_END_GAP: i32 = 41;

#[derive(Default)]
pub struct Geometry {
    pub tabs: Vec<Rect>,
    pub add: Rect,
    pub captions: [Rect; 3],
    /// The scroll arrows, when the tabs do not fit.
    pub arrows: Option<[Rect; 2]>,
    /// The x range the tabs show in while the strip scrolls.
    pub view: (i32, i32),
    /// How far the tabs are scrolled, and the furthest they can go.
    pub scroll: i32,
    pub max_scroll: i32,
}

impl Geometry {
    /// Every tab at its natural width, the strip scrolled to its end.
    #[cfg(test)]
    pub fn new(count: usize, right: i32) -> Self {
        Self::scrolled(count, right, i32::MAX, count.saturating_sub(1))
    }

    /// `scroll` is how far the strip is scrolled (kept so that tab `keep` is in view).
    ///
    /// The strip's room is the content's width minus 242 (the window's minus 250). Tabs share
    /// that room up to 240 px each; below `MIN_TAB_W` they stop shrinking and scroll between two
    /// arrows instead, the "+" staying where the strip ends.
    pub fn scrolled(count: usize, right: i32, scroll: i32, keep: usize) -> Self {
        let caption_start = right - 138;
        let n = count.max(1) as i32;
        let room = (right - 242).max(1);
        let captions = std::array::from_fn(|i| {
            let x = caption_start + i as i32 * 46;
            (x, 1, x + 46, 31)
        });
        // Whole pixels per tab: 7 tabs in 1010 px are 144 wide, not 144.3.
        let tab_w = (room / n).min(TAB_W_MAX);
        if tab_w >= MIN_TAB_W {
            let tabs: Vec<_> = (0..count as i32)
                .map(|i| (STRIP_X + tab_w * i, 8, STRIP_X + tab_w * (i + 1), HEIGHT))
                .collect();
            let end = tabs.last().map_or(STRIP_X, |r| r.2);
            return Self {
                tabs,
                add: (end + 6, 8, (end + 38).min(caption_start), 40),
                captions,
                ..Self::default()
            };
        }
        let end = STRIP_X + room;
        let view = (VIEW_X, end - VIEW_END_GAP);
        let view_w = view.1 - view.0;
        let max_scroll = (n * MIN_TAB_W - view_w).max(0);
        let mut scroll = scroll.clamp(0, max_scroll);
        let k = keep.min(count.saturating_sub(1)) as i32;
        if k * MIN_TAB_W < scroll {
            scroll = k * MIN_TAB_W;
        } else if (k + 1) * MIN_TAB_W > scroll + view_w {
            scroll = ((k + 1) * MIN_TAB_W - view_w).min(max_scroll);
        }
        let tabs: Vec<_> = (0..count as i32)
            .map(|i| {
                let x = VIEW_X - scroll + i * MIN_TAB_W;
                (x, 8, x + MIN_TAB_W, HEIGHT)
            })
            .collect();
        Self {
            tabs,
            add: (end + 6, 8, (end + 38).min(caption_start), 40),
            captions,
            arrows: Some([(STRIP_X, 8, VIEW_X, 40), (end - 38, 8, end - 6, 40)]),
            view,
            scroll,
            max_scroll,
        }
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        for (r, hit) in self
            .captions
            .iter()
            .zip([Hit::Minimize, Hit::Maximize, Hit::CloseWindow])
        {
            if inside(*r, x, y) {
                return Some(hit);
            }
        }
        if inside(self.add, x, y) {
            return Some(Hit::Add);
        }
        if let Some([left, right]) = self.arrows {
            if inside(left, x, y) {
                return Some(Hit::ScrollLeft);
            }
            if inside(right, x, y) {
                return Some(Hit::ScrollRight);
            }
            if x < self.view.0 || x >= self.view.1 {
                return None;
            }
        }
        for (i, r) in self.tabs.iter().enumerate() {
            if inside(*r, x, y) {
                if r.2 - r.0 >= 48 && inside((r.2 - 32, 12, r.2 - 8, 36), x, y) {
                    return Some(Hit::CloseTab(i));
                }
                return Some(Hit::Tab(i));
            }
        }
        None
    }

    pub fn hit_rect(&self, hit: Hit) -> Option<Rect> {
        match hit {
            Hit::Tab(i) => self.tabs.get(i).copied(),
            Hit::CloseTab(i) => self
                .tabs
                .get(i)
                .filter(|r| r.2 - r.0 >= 48)
                .map(|r| (r.2 - 32, 12, r.2 - 8, 36)),
            Hit::Add => (self.add.2 > self.add.0).then_some(self.add),
            Hit::ScrollLeft => self.arrows.map(|a| a[0]),
            Hit::ScrollRight => self.arrows.map(|a| a[1]),
            Hit::Minimize => Some(self.captions[0]),
            Hit::Maximize => Some(self.captions[1]),
            Hit::CloseWindow => Some(self.captions[2]),
        }
    }
}

/// Pointer ownership stays with the original tab while its vector index changes.
#[derive(Default, Debug)]
pub struct TabDrag {
    press: Option<(usize, i32)>,
    dragging: bool,
    tear_out: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DragRelease {
    None,
    Click(usize),
    Reordered,
    TearOut(usize),
}

/// Remap any index that follows an item moved by remove/insert.
pub fn moved_index(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < to && index > from && index <= to {
        index - 1
    } else if to < from && index >= to && index < from {
        index + 1
    } else {
        index
    }
}

impl TabDrag {
    pub fn press(&mut self, hit: Hit, x: i32) -> bool {
        *self = Self::default();
        if let Hit::Tab(i) = hit {
            self.press = Some((i, x));
            true
        } else {
            false
        }
    }

    pub fn is_active(&self) -> bool {
        self.press.is_some()
    }

    /// Return one live vector move when the pointer crosses sibling midpoints.
    pub fn motion(&mut self, geometry: &Geometry, x: i32, y: i32) -> Option<(usize, usize)> {
        let (index, start) = self.press?;
        let rect = *geometry.tabs.get(index)?;
        self.tear_out = geometry.tabs.len() > 1 && (y < rect.1 - 42 || y > rect.3 + 42);
        self.dragging |= x.abs_diff(start) > 6 || self.tear_out;
        if !self.dragging || y < rect.1 || y >= rect.3 {
            return None;
        }
        let mut to = index;
        while to + 1 < geometry.tabs.len() {
            let r = geometry.tabs[to + 1];
            if x <= (r.0 + r.2) / 2 {
                break;
            }
            to += 1;
        }
        while to > 0 {
            let r = geometry.tabs[to - 1];
            if x >= (r.0 + r.2) / 2 {
                break;
            }
            to -= 1;
        }
        if to == index {
            return None;
        }
        self.press = Some((to, start));
        Some((index, to))
    }

    pub fn release(&mut self) -> DragRelease {
        let old = std::mem::take(self);
        match old.press {
            Some((i, _)) if old.tear_out => DragRelease::TearOut(i),
            Some(_) if old.dragging => DragRelease::Reordered,
            Some((i, _)) => DragRelease::Click(i),
            None => DragRelease::None,
        }
    }
}

/// Preserve the search query separately because the ordinary launch wire form stores its root.
pub fn tear_out_args(location: &crate::nav::Location) -> Vec<String> {
    let mut args = vec![
        "--new-window".into(),
        crate::launch::encode(&crate::launch::Launch {
            location: location.search_root_location(),
            select: None,
        }),
    ];
    if let crate::nav::Location::Search { query, .. } = location {
        args.extend(["--search-query".into(), query.clone()]);
    }
    args
}

#[cfg(test)]
mod drag_tests {
    use super::*;
    #[test]
    fn tear_out_keeps_virtual_locations_and_search_queries() {
        use crate::nav::Location;
        assert_eq!(
            tear_out_args(&Location::ThisPc),
            ["--new-window", "This PC"]
        );
        assert_eq!(
            tear_out_args(&Location::search("", "ext:png 旅行")),
            ["--new-window", "This PC", "--search-query", "ext:png 旅行"]
        );
        assert_eq!(
            tear_out_args(&Location::Shell("pidl:abc".into())),
            ["--new-window", "pidl:abc"]
        );
        assert_eq!(
            tear_out_args(&Location::search("C:\\Pictures", "sun")),
            ["--new-window", "C:\\Pictures\\", "--search-query", "sun"]
        );
    }
    #[test]
    fn threshold_and_midpoints() {
        let g = Geometry::new(3, 1200);
        let mut drag = TabDrag::default();
        assert!(drag.press(Hit::Tab(0), 50));
        assert_eq!(drag.motion(&g, 56, 20), None);
        assert_eq!(drag.motion(&g, 377, 20), Some((0, 1)));
        assert_eq!(drag.motion(&g, 700, 20), Some((1, 2)));
        assert_eq!(drag.motion(&g, 60, 20), Some((2, 0)));
        assert_eq!(drag.release(), DragRelease::Reordered);
        assert!(!drag.is_active());
    }
    #[test]
    fn click_close_and_cancel() {
        let mut d = TabDrag::default();
        assert!(!d.press(Hit::CloseTab(0), 50));
        assert_eq!(d.release(), DragRelease::None);
        d.press(Hit::Tab(1), 300);
        assert_eq!(d.release(), DragRelease::Click(1));
    }
    #[test]
    fn tear_out_requires_multiple_tabs_and_can_be_reversed() {
        let mut d = TabDrag::default();
        let g = Geometry::new(2, 1200);
        d.press(Hit::Tab(0), 50);
        d.motion(&g, 50, 82);
        assert_eq!(d.release(), DragRelease::Click(0));
        d.press(Hit::Tab(0), 50);
        d.motion(&g, 50, 83);
        assert_eq!(d.release(), DragRelease::TearOut(0));
        d.press(Hit::Tab(0), 50);
        d.motion(&g, 50, -35);
        d.motion(&g, 50, 20);
        assert_eq!(d.release(), DragRelease::Reordered);
        d.press(Hit::Tab(0), 50);
        d.motion(&Geometry::new(1, 1200), 50, 200);
        assert_eq!(d.release(), DragRelease::Click(0));
    }
    #[test]
    fn remap_preserves_every_logical_tab() {
        for from in 0..5 {
            for to in 0..5 {
                let mut ids = vec![0, 1, 2, 3, 4];
                let item = ids.remove(from);
                ids.insert(to, item);
                for i in 0..5 {
                    assert_eq!(ids[moved_index(i, from, to)], i);
                }
            }
        }
    }
}

/// Decide whether a tab's cached icon should be resolved right now.
/// Active tabs always refresh so async stand-ins upgrade to real icons; inactive tabs resolve
/// when they have no icon yet. Tabs that are still loading defer until navigation completes.
pub fn should_resolve_tab_icon(is_active: bool, has_icon: bool, loading: bool) -> bool {
    if loading {
        return false;
    }
    is_active || !has_icon
}

/// Save the outgoing tab's navigation-pane scroll position and return the incoming tab's
/// scroll position clamped to `[0, max_scroll_px]`.
pub fn transfer_nav_scroll(
    outgoing_scroll: &mut i32,
    incoming_scroll: i32,
    current_scroll_px: i32,
    max_scroll_px: i32,
) -> i32 {
    *outgoing_scroll = current_scroll_px.max(0);
    incoming_scroll.clamp(0, max_scroll_px.max(0))
}

#[cfg(windows)]
pub struct Tab {
    pub view: crate::view::ListView,
    pub history: crate::nav::History,
    pub title: String,
    pub icon: Option<reforge_shell::Icon>,
    pub search: Option<crate::search::ActiveSearch>,
    /// The navigation pane item that stays marked, whatever is browsed to. `None` follows the
    /// folder shown.
    pub nav_mark: Option<crate::nav::Location>,
    /// Scroll the navigation pane to the marked item at the next paint.
    pub nav_reveal: bool,
    /// Saved vertical scroll position of the navigation pane for this tab.
    pub nav_scroll_px: i32,
}

#[cfg(windows)]
#[derive(Clone)]
pub struct Label {
    pub title: String,
    pub icon: Option<reforge_shell::Icon>,
    /// The tab shows search results and wears the magnifier instead of a folder icon.
    pub search: bool,
    /// The location is still loading: a progress ring takes the place of the icon.
    pub loading: bool,
}

#[cfg(windows)]
pub struct TabStrip {
    text: crate::uitext::UiText,
    text_active: crate::uitext::UiText,
    caption_glyphs: crate::nav_glyphs::Glyphs,
    pub labels: Vec<Label>,
    pub active: usize,
    pub geometry: Geometry,
    /// How far the tabs are scrolled (`i32::MAX`: to the end).
    pub scroll: i32,
    pub maximized: bool,
    pub inactive: bool,
    /// Glass is enabled only on a composited interactive desktop. Offscreen stays opaque.
    pub glass: bool,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
}

#[cfg(windows)]
impl TabStrip {
    pub fn new() -> Self {
        Self {
            text: crate::uitext::UiText::new(12, 400),
            text_active: crate::uitext::UiText::new(12, 600),
            caption_glyphs: crate::nav_glyphs::Glyphs::new(10),
            labels: Vec::new(),
            active: 0,
            geometry: Geometry::default(),
            scroll: i32::MAX,
            maximized: false,
            inactive: false,
            glass: false,
            hover: None,
            pressed: None,
        }
    }

    /// The title of a tab: semibold when it is the selected tab, cut off at a whole character
    /// (no ellipsis) if too long, as stock does.
    fn title(
        &self,
        canvas: &mut reforge_ui::Canvas,
        x: i32,
        title: &str,
        right: i32,
        active: bool,
    ) {
        let font = if active {
            &self.text_active
        } else {
            &self.text
        };
        let x = x + 2;
        let title = font.clip_chars(title, (right - x).max(0));
        if active {
            font.draw_on_surface(
                canvas,
                (x, 16),
                &title,
                0xffffff,
                255,
                crate::strip_surfaces::ACTIVE_TAB,
            );
        } else {
            // Unselected titles use Windows' secondary text colour: white at 197/255.
            font.draw_with_opacity(canvas, x, 16, &title, 0xffffff, 197);
        }
    }

    pub fn paint(
        &mut self,
        canvas: &mut reforge_ui::Canvas,
        right: i32,
        hover: &crate::hover::HoverEngine,
    ) {
        use crate::hover::{HoverTarget, blend_rgb, draw as hdraw};
        self.geometry = Geometry::scrolled(self.labels.len(), right, self.scroll, self.active);
        self.scroll = self.geometry.scroll;
        canvas.fill_rect(8, 0, right - 8, HEIGHT, BACKDROP);
        canvas.fill_rect(8, 39, right - 8, 1, 0x090909);
        // App icons are drawn after the inactive colours are applied, so they stay unchanged.
        let mut icons = Vec::with_capacity(self.labels.len());
        let hovered: Vec<bool> = (0..self.labels.len())
            .map(|i| {
                hover
                    .alpha_for(HoverTarget::Tab(Hit::Tab(i)))
                    .max(hover.alpha_for(HoverTarget::Tab(Hit::CloseTab(i))))
                    > 0.0
            })
            .collect();
        for (i, (r, label)) in self.geometry.tabs.iter().zip(&self.labels).enumerate() {
            let w = r.2 - r.0;
            if w < 24 {
                continue;
            }
            // Stock insets the contents of an unselected tab by 1 px on both sides.
            let inset = i32::from(i != self.active);
            let tab_bg = if i == self.active {
                canvas.fill_rect(r.0, 8, w, 32, TAB_BG);
                canvas.fill_rect(r.0 + 8, 8, w - 16, 1, 0x1c1c1c);
                sprite(canvas, r.0 - 4, 8, 12, &TAB_LEFT);
                sprite(canvas, r.2 - 9, 8, 13, &TAB_RIGHT);
                TAB_BG
            } else {
                let tab_ha = hover
                    .alpha_for(HoverTarget::Tab(Hit::Tab(i)))
                    .max(hover.alpha_for(HoverTarget::Tab(Hit::CloseTab(i))));
                if tab_ha > 0.0 {
                    let fill = blend_rgb(BACKDROP, 0x1c1c1c, tab_ha);
                    hdraw::rounded_rect(canvas, (r.0, 8, r.2, 39), fill, BACKDROP);
                    fill
                } else {
                    BACKDROP
                }
            };
            icons.push((i, r.0 + 8 + inset));
            if w >= 80 {
                self.title(
                    canvas,
                    r.0 + 32 + inset,
                    &label.title,
                    r.2 - 36 - inset,
                    i == self.active,
                );
            }
            if w >= 48 {
                let close_x = r.2 - 25 - inset;
                let close_ha = hover.alpha_for(HoverTarget::Tab(Hit::CloseTab(i)));
                let close_bg = if close_ha > 0.0 {
                    let close_rc = (r.2 - 32 - inset, 12, r.2 - 8 - inset, 36);
                    let pill = blend_rgb(tab_bg, 0x323232, close_ha);
                    hdraw::rounded_rect(canvas, close_rc, pill, tab_bg);
                    pill
                } else {
                    tab_bg
                };
                if close_bg == TAB_BG {
                    sprite(canvas, close_x, 19, 9, &TAB_CLOSE);
                } else {
                    hdraw::sprite_on_bg(canvas, close_x, 19, 9, &TAB_CLOSE, 0x1f, close_bg);
                }
            }
            // A thin rule separates unselected tabs from another unselected tab or the "+" button
            // (stock: x = the tab's last column, y 16..32, white at about 8 percent).
            let next = i + 1;
            if i != self.active
                && !hovered[i]
                && (next == self.labels.len() || (next != self.active && !hovered[next]))
            {
                canvas.fill_rect(r.2 - 1, 16, 1, 16, TAB_SEPARATOR);
            }
        }
        let add_ha = hover.alpha_for(HoverTarget::Tab(Hit::Add));
        if add_ha > 0.0 && self.geometry.add.2 > self.geometry.add.0 + 6 {
            let pill = blend_rgb(BACKDROP, crate::hover::STRIP_BUTTON_HOVER, add_ha);
            let add_rc = (self.geometry.add.0, 13, self.geometry.add.0 + 32, 37);
            hdraw::rounded_rect(canvas, add_rc, pill, BACKDROP);
            hdraw::sprite_on_bg(canvas, self.geometry.add.0 + 11, 19, 11, &ADD, 0x0a, pill);
        } else {
            sprite(canvas, self.geometry.add.0 + 11, 19, 11, &ADD);
        }
        for (i, r) in self.geometry.captions.iter().enumerate() {
            let hit = [Hit::Minimize, Hit::Maximize, Hit::CloseWindow][i];
            let cap_ha = hover.alpha_for(HoverTarget::Tab(hit));
            if cap_ha > 0.0 {
                let target_bg = if i == 2 {
                    0xc42b1c
                } else {
                    crate::hover::STRIP_BUTTON_HOVER
                };
                let fill = blend_rgb(BACKDROP, target_bg, cap_ha);
                canvas.fill_rect(r.0, r.1, r.2 - r.0, r.3 - r.1, fill);
                match i {
                    0 => hdraw::sprite_on_bg(canvas, r.0 + 19, 15, 10, &MINIMIZE, 0x0a, fill),
                    1 if self.maximized => {
                        let surface = reforge_ui::TextSurface {
                            premultiplied: fill,
                            alpha: 255,
                            backdrop: fill,
                        };
                        self.caption_glyphs.draw(
                            canvas,
                            (r.0 + 18, 10),
                            "\u{e923}",
                            0xffffff,
                            255,
                            surface,
                        );
                    }
                    1 => hdraw::sprite_on_bg(canvas, r.0 + 18, 10, 10, &MAXIMIZE, 0x0a, fill),
                    _ => hdraw::sprite_on_bg(canvas, r.0 + 17, 10, 11, &WINDOW_CLOSE, 0x0a, fill),
                }
            } else {
                match i {
                    0 => sprite(canvas, r.0 + 19, 15, 10, &MINIMIZE),
                    1 if self.maximized => {
                        let surface = reforge_ui::TextSurface {
                            premultiplied: BACKDROP,
                            alpha: 255,
                            backdrop: BACKDROP,
                        };
                        self.caption_glyphs.draw(
                            canvas,
                            (r.0 + 18, 10),
                            "\u{e923}",
                            0xffffff,
                            255,
                            surface,
                        );
                    }
                    1 => sprite(canvas, r.0 + 18, 10, 10, &MAXIMIZE),
                    _ => sprite(canvas, r.0 + 17, 10, 11, &WINDOW_CLOSE),
                }
            }
        }
        // A zero RGB pixel exposes the DWM backdrop. Non-background pixels are kept opaque:
        // GDI normally leaves alpha zero, which would turn text and the active tab into glass.
        // When maximized, DWM still draws native caption buttons behind alpha=0 pixels; keeping
        // the caption button zone opaque prevents them from doubling behind our own glyphs.
        reforge_win::frame::flush();
        let width = canvas.width as usize;
        let caption_x = width.saturating_sub(138);
        let active_tab = self.geometry.tabs.get(self.active).copied();
        let glass = self.glass;
        let strip_rows = canvas
            .pixels_mut()
            .chunks_mut(width)
            .take(if self.inactive { HEIGHT as usize } else { 0 });
        for (y, row) in strip_rows.enumerate() {
            for (x, p) in row.iter_mut().enumerate() {
                // Stock inactive caption ink is 121 over 32, versus 255 over 10 when active.
                if x >= caption_x && y < 32 && *p != BACKDROP && self.hover.is_none() {
                    *p = blend_rgb(BACKDROP, *p, INACTIVE_CAPTION_INK);
                }
                // With glass the material draws its own inactive colour behind these pixels.
                if glass && (*p == BACKDROP || *p == 0x090909) {
                    continue;
                }
                let ref_x = x as i32 + crate::frame::CONTENT_X;
                let in_tab = active_tab
                    .is_some_and(|r| y as i32 >= r.1 && ref_x >= r.0 - 4 && ref_x < r.2 + 4);
                *p = if in_tab {
                    crate::sel_dim::lift_tab(*p)
                } else {
                    crate::sel_dim::lift(
                        *p,
                        crate::sel_dim::STRIP_ACTIVE,
                        crate::sel_dim::STRIP_INACTIVE,
                    )
                };
            }
        }
        for (i, x) in icons {
            let Some(label) = self.labels.get(i) else {
                continue;
            };
            if label.loading {
                paint_progress_ring(canvas, x, 16);
            } else if label.search {
                let lifted = self.inactive && i == self.active;
                for (row, line) in TAB_SEARCH_ICON.iter().enumerate() {
                    for (col, &rgb) in line.iter().enumerate() {
                        if rgb != 0 {
                            let rgb = if lifted {
                                crate::sel_dim::lift(
                                    rgb,
                                    crate::sel_dim::ROW_ACTIVE,
                                    crate::sel_dim::ROW_INACTIVE,
                                )
                            } else {
                                rgb
                            };
                            canvas.fill_rect(x + col as i32, 16 + row as i32, 1, 1, rgb);
                        }
                    }
                }
            } else if let Some(icon) = label.icon {
                reforge_shell::draw_icon(&icon, canvas.hdc(), x, 16, false);
            }
        }
        // Scrolled tabs run under the arrows: cover both ends, then draw the arrows.
        if let Some([left, right_arrow]) = self.geometry.arrows {
            let (view_l, view_r) = self.geometry.view;
            canvas.fill_rect(STRIP_X - 8, 8, view_l - STRIP_X + 8, 32, BACKDROP);
            canvas.fill_rect(view_r, 8, right_arrow.2 + 7 - view_r, 32, BACKDROP);
            let enabled = [
                self.geometry.scroll > 0,
                self.geometry.scroll < self.geometry.max_scroll,
            ];
            for (i, r) in [left, right_arrow].into_iter().enumerate() {
                let ink = if enabled[i] { 0xc7 } else { 0x55 };
                let ha = hover.alpha_for(HoverTarget::Tab(if i == 0 {
                    Hit::ScrollLeft
                } else {
                    Hit::ScrollRight
                }));
                let fill = blend_rgb(BACKDROP, crate::hover::STRIP_BUTTON_HOVER, ha);
                if ha > 0.0 && enabled[i] {
                    hdraw::rounded_rect(canvas, (r.0, 13, r.2, 37), fill, BACKDROP);
                }
                for (row, line) in ARROW.iter().enumerate() {
                    for (col, &cover) in line.iter().enumerate() {
                        if cover == 0 {
                            continue;
                        }
                        let col = if i == 0 { col } else { 5 - col };
                        let v = 0x0a + (ink - 0x0a) * cover as i32 / 255;
                        let rgb = (v as u32) * 0x010101;
                        let bgp = if ha > 0.0 && enabled[i] {
                            fill
                        } else {
                            BACKDROP
                        };
                        let px = blend_rgb(bgp, rgb, 1.0);
                        canvas.fill_rect(r.0 + 15 + col as i32, 21 + row as i32, 1, 1, px);
                    }
                }
            }
        }
        reforge_win::frame::flush();
        for (y, row) in canvas
            .pixels_mut()
            .chunks_mut(width)
            .take(HEIGHT as usize)
            .enumerate()
        {
            for (x, p) in row.iter_mut().enumerate() {
                let opaque_caption = self.maximized && x >= caption_x && y < 32;
                *p = if glass && !opaque_caption && (*p == BACKDROP || *p == 0x090909) {
                    0
                } else {
                    *p | 0xff000000
                };
            }
        }
    }
}

/// The ring that stands in for the icon while a tab loads: an accent coloured arc that turns
/// once a second. Stock's is animated, see docs/experiments/places-2026-12-25.md.
#[cfg(windows)]
fn paint_progress_ring(canvas: &mut reforge_ui::Canvas, x: i32, y: i32) {
    const ACCENT: u32 = 0x4cc2ff;
    let turn = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() % 1000) as f32)
        / 1000.0;
    let start = turn * std::f32::consts::TAU;
    for step in 0..60 {
        let angle = start + step as f32 / 60.0 * std::f32::consts::TAU * 0.75;
        let (px, py) = (
            x as f32 + 8.0 + 6.5 * angle.cos(),
            y as f32 + 8.0 + 6.5 * angle.sin(),
        );
        canvas.fill_rect(px.round() as i32, py.round() as i32, 2, 2, ACCENT);
    }
}
/// The scroll arrow's coverage (0..=255), pointing left, 6 columns by 8 rows; the right one is
/// mirrored. Measured on stock: ink 0xc7 on the strip's 0x0a.
#[cfg(windows)]
#[rustfmt::skip]
const ARROW: [[u8; 6]; 8] = [
    [0, 0, 0, 0x56, 0xe3, 0xe3],
    [0, 0, 0xb2, 0xff, 0xff, 0xff],
    [0x56, 0xe3, 0xff, 0xff, 0xff, 0xff],
    [0xec, 0xff, 0xff, 0xff, 0xff, 0xff],
    [0xec, 0xff, 0xff, 0xff, 0xff, 0xff],
    [0x56, 0xe3, 0xff, 0xff, 0xff, 0xff],
    [0, 0, 0xb2, 0xff, 0xff, 0xff],
    [0, 0, 0, 0x56, 0xe3, 0xe3],
];

#[cfg(windows)]
fn sprite(canvas: &mut reforge_ui::Canvas, x: i32, y: i32, width: usize, pixels: &[u32]) {
    for (i, &rgb) in pixels.iter().enumerate() {
        canvas.fill_rect(x + (i % width) as i32, y + (i / width) as i32, 1, 1, rgb);
    }
}

/// The tab icon of search results, a magnifier: measured at x=16..32, y=16..32 of a stock search
/// window (hidden desktop, flat tab colour `#2c2c2c`) and moved onto the real active tab colour
/// `#1f1f1f` by keeping each pixel's distance from the background. `0` is transparent.
#[rustfmt::skip]
pub const TAB_SEARCH_ICON: [[u32; 16]; 16] = [
    [0x000000, 0x000000, 0x3d3e40, 0x8e9499, 0xa4acb2, 0xabb3b9, 0xa3aab0, 0x7a7f83, 0x313232, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000],
    [0x000000, 0x5a5d5f, 0xafb8bf, 0xaebfcb, 0x9fbacc, 0x88a9c0, 0x7c9cb3, 0x879dad, 0xa2acb3, 0x565a5c, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000],
    [0x333434, 0xaeb7be, 0xafc5d5, 0x9bb8cd, 0x85a6bd, 0x7396af, 0x6589a2, 0x5a7d97, 0x617e92, 0xa0a9b0, 0x3a3c3d, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000],
    [0x7d8387, 0xaabcc9, 0x99b6cb, 0x83a4bb, 0x7194ad, 0x62869f, 0x577b93, 0x52738b, 0x4d6c82, 0x788a97, 0x878d92, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000],
    [0xa5adb3, 0x96b2c5, 0x80a1b8, 0x6e91aa, 0x5f829c, 0x557891, 0x507189, 0x4c6b80, 0x4a667a, 0x546c7c, 0x9ea5ab, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000],
    [0xabb3b9, 0x7d9fb6, 0x6c8fa7, 0x5d8199, 0x54758e, 0x507087, 0x4d6a80, 0x4a6579, 0x475f71, 0x475d6c, 0xa4acb2, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000],
    [0xa2aab0, 0x7291a8, 0x5c7f98, 0x53758d, 0x4e6e84, 0x4b687d, 0x496376, 0x475e6f, 0x445969, 0x50616e, 0x9da4aa, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000],
    [0x8a9195, 0x8196a5, 0x51728a, 0x4d6b82, 0x4b677b, 0x486274, 0x455c6d, 0x415664, 0x3d4f5c, 0x76818a, 0x787d81, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000],
    [0x3b3d3f, 0xa1aab1, 0x5e788a, 0x4a6679, 0x476072, 0x445a6a, 0x415463, 0x3d4e5b, 0x55626c, 0x9ea6ac, 0x313232, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000],
    [0x000000, 0x575a5c, 0x9fa9af, 0x778893, 0x516574, 0x425563, 0x4e5e69, 0x768189, 0x9ea6ac, 0x90969b, 0x353637, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000],
    [0x000000, 0x000000, 0x303132, 0x787d81, 0x9da5ab, 0xa4acb2, 0x9da5ab, 0x868c91, 0x3a3b3d, 0x434647, 0x798288, 0x697177, 0x000000, 0x000000, 0x000000, 0x000000],
    [0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x60686e, 0x86949d, 0x697177, 0x000000, 0x000000, 0x000000],
    [0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x5d676d, 0x7c8b95, 0x636d72, 0x000000, 0x000000],
    [0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x566067, 0x73838d, 0x5e676e, 0x000000],
    [0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x4d585e, 0x6a7a85, 0x596167],
    [0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x444c52, 0x50575c],
];

// Only non-text geometry, scanned from the reference at 100 percent scale.
#[cfg(windows)]
const TAB_LEFT: [u32; 384] = [
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0d0d0d,
    0x131313, 0x171717, 0x1b1b1b, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0b0b0b, 0x121212, 0x1b1b1b, 0x1e1e1e, 0x1e1e1e, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x171717, 0x1e1e1e, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x121212, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0d0d0d, 0x1e1e1e,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x131313, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x171717, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x090909, 0x1c1c1c, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x090909, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x090909, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x090909, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x090909, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x090909, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x090909, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x090909, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x090909, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x090909, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x090909, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x090909, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x090909, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x090909, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x090909, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x090909, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x090909, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x090909, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x090909, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x090909, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0c0c0c, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x111111, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1c1c1c, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0c0c0c, 0x111111, 0x1c1c1c, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
];
#[cfg(windows)]
const TAB_RIGHT: [u32; 416] = [
    0x1c1c1c, 0x1a1a1a, 0x171717, 0x151515, 0x0d0d0d, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1e1e1e, 0x1e1e1e, 0x1b1b1b,
    0x121212, 0x0b0b0b, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1e1e1e, 0x171717, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x121212, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1d1d1d, 0x0d0d0d, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x131313, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x171717, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1c1c1c, 0x090909, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x090909, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x090909, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x090909, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x090909,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x090909, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x090909, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x090909, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x090909, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x090909, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x090909, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x090909, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x090909, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x090909,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x090909, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x090909, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x090909, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x090909, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x090909, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x090909, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x0c0c0c, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x111111,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1d1d1d, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1d1d1d,
    0x111111, 0x0b0b0b,
];
#[cfg(windows)]
const TAB_CLOSE: [u32; 81] = [
    0x808080, 0x6c6c6c, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x3b3b3b, 0xa0a0a0,
    0x6c6c6c, 0xeeeeee, 0x6c6c6c, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x3b3b3b, 0xe7e7e7, 0xa0a0a0,
    0x1f1f1f, 0x6c6c6c, 0xeeeeee, 0x6c6c6c, 0x1f1f1f, 0x3b3b3b, 0xe6e6e6, 0xa0a0a0, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x6c6c6c, 0xededed, 0x808080, 0xe7e7e7, 0xa0a0a0, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x808080, 0xffffff, 0xbbbbbb, 0x202020, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x1f1f1f, 0x3b3b3b, 0xe7e7e7, 0xbbbbbb, 0xeeeeee, 0x6c6c6c, 0x1f1f1f, 0x1f1f1f,
    0x1f1f1f, 0x3b3b3b, 0xe7e7e7, 0xa0a0a0, 0x1f1f1f, 0x6c6c6c, 0xededed, 0x6c6c6c, 0x1f1f1f,
    0x3b3b3b, 0xe7e7e7, 0xa0a0a0, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x6c6c6c, 0xeeeeee, 0x6c6c6c,
    0xa0a0a0, 0xa0a0a0, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x1f1f1f, 0x6c6c6c, 0xc4c4c4,
];
#[cfg(windows)]
const ADD: [u32; 121] = [
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x5e5e5e, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0xdbdbdb, 0x0b0b0b,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0xdbdbdb, 0x0b0b0b, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0xdbdbdb, 0x0b0b0b, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0xdbdbdb, 0x0b0b0b, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x5e5e5e, 0xdbdbdb, 0xdbdbdb, 0xdbdbdb, 0xdbdbdb, 0xf5f5f5, 0xdbdbdb, 0xdbdbdb,
    0xdbdbdb, 0xdbdbdb, 0x979797, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0xdbdbdb,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0xdbdbdb, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0xdbdbdb, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0xdbdbdb, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x979797, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
];
#[cfg(windows)]
const MINIMIZE: [u32; 10] = [
    0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff,
    0xffffff,
];
#[cfg(windows)]
const MAXIMIZE: [u32; 100] = [
    0x969696, 0xfcfcfc, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xfcfcfc,
    0x969696, 0xfcfcfc, 0x333333, 0x191919, 0x191919, 0x191919, 0x191919, 0x191919, 0x191919,
    0x2d2d2d, 0xfcfcfc, 0xffffff, 0x191919, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0xffffff, 0xffffff, 0x191919, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0xffffff, 0xffffff, 0x191919, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0xffffff, 0xffffff, 0x191919, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0xffffff, 0xffffff, 0x191919, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0xffffff, 0xffffff, 0x191919,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0xffffff, 0xfcfcfc,
    0x2d2d2d, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x242424, 0xfcfcfc,
    0x969696, 0xfcfcfc, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xfcfcfc,
    0x969696,
];
#[cfg(windows)]
const WINDOW_CLOSE: [u32; 121] = [
    0x0a0a0a, 0xdedcdb, 0x484747, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x484747, 0xdddbda, 0x0a0a0a, 0x484747, 0xe7e7e6, 0x484747, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x484747, 0xe7e7e6, 0x484747, 0x0a0a0a, 0x0a0a0a, 0x484747, 0xe7e7e6, 0x484747,
    0x0a0a0a, 0x0a0a0a, 0x484747, 0xe7e7e6, 0x484747, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x484747, 0xe7e7e6, 0x484747, 0x484747, 0xe7e7e6, 0x484747, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x484747, 0xe7e7e6, 0xe7e7e6, 0x484747, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x484747, 0xe7e7e6, 0xe7e7e6, 0x484747,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x484747, 0xe7e7e6, 0x484747,
    0x484747, 0xe7e7e6, 0x484747, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x484747, 0xe7e7e6,
    0x484747, 0x0a0a0a, 0x0a0a0a, 0x484747, 0xe7e7e6, 0x484747, 0x0a0a0a, 0x0a0a0a, 0x484747,
    0xe7e7e6, 0x484747, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x484747, 0xe7e7e6, 0x484747,
    0x0b0b0b, 0xdddbda, 0x484747, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x484747, 0xdedcdb, 0x0a0a0a, 0x0b0b0b, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
    0x0a0a0a, 0x0a0a0a, 0x0a0a0a, 0x0a0a0a,
];

/// Compare the installed Fluent font with full glyphs inside generous comparison rectangles.
/// The alignment scan never selects an empty or clipped glyph as a spuriously low error.
#[cfg(windows)]
pub fn probe(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let reference = crate::parity::Reference::load(path)?;
    let mut canvas = reforge_ui::Canvas::new(reference.w as i32, reference.h as i32)?;
    for (name, glyph, target, bounds, bg) in [
        (
            "minimize",
            '\u{e921}',
            (1791, 15),
            (1780, 1, 1810, 35),
            BACKDROP,
        ),
        (
            "maximize",
            '\u{e922}',
            (1836, 10),
            (1825, 1, 1857, 35),
            BACKDROP,
        ),
        (
            "close caption",
            '\u{e8bb}',
            (1881, 10),
            (1870, 1, 1903, 35),
            BACKDROP,
        ),
        ("add", '\u{e710}', (273, 19), (262, 8, 298, 39), BACKDROP),
        (
            "cancel tab",
            '\u{e711}',
            (231, 19),
            (220, 12, 250, 36),
            TAB_BG,
        ),
    ] {
        let mut best = (usize::MAX, 0, 0, 0);
        for size in 8..=18 {
            let font = reforge_ui::TextRenderer::new("Segoe Fluent Icons", size);
            let mut sample = reforge_ui::Canvas::new(64, 64)?;
            sample.clear(bg);
            font.draw(sample.hdc(), 20, 20, &glyph.to_string(), 0xffffff);
            reforge_win::frame::flush();
            let ink: Vec<_> = sample
                .pixels()
                .iter()
                .enumerate()
                .filter(|(_, p)| **p & 0xffffff != bg)
                .map(|(i, _)| ((i % 64) as i32, (i / 64) as i32))
                .collect();
            let Some(left) = ink.iter().map(|p| p.0).min() else {
                continue;
            };
            let top = ink.iter().map(|p| p.1).min().unwrap();
            for dy in -2..=2 {
                for dx in -2..=2 {
                    let (x, y) = (target.0 - left + 20 + dx, target.1 - top + 20 + dy);
                    canvas.fill_rect(
                        bounds.0,
                        bounds.1,
                        bounds.2 - bounds.0,
                        bounds.3 - bounds.1,
                        bg,
                    );
                    font.draw(canvas.hdc(), x, y, &glyph.to_string(), 0xffffff);
                    reforge_win::frame::flush();
                    let n = reference.count(
                        &canvas,
                        bounds.0 as usize,
                        bounds.1 as usize,
                        bounds.2 as usize,
                        bounds.3 as usize,
                    );
                    if n < best.0 {
                        best = (n, size, x, y);
                    }
                }
            }
        }
        println!(
            "Fluent probe {name}: best differences {}, size {}, origin ({},{})",
            best.0, best.1, best.2, best.3
        );
    }
    let mut shell = reforge_shell::ShellInfo::new();
    if let Some(icon) = shell.icon("X:\\.Development", "", true) {
        if let Some(pixels) =
            reforge_win::frame::icon_pixels(icon.list, icon.index, icon.overlay, canvas.hdc())
        {
            let bytes: Vec<u8> = pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
            std::fs::write("tab-icon-source.bgra", bytes)?;
        }
        for mode in 0..3 {
            canvas.fill_rect(24, 16, 16, 16, if mode == 2 { 0 } else { TAB_BG });
            if mode == 0 {
                reforge_shell::draw_icon(&icon, canvas.hdc(), 24, 16, false);
            } else {
                reforge_win::frame::draw_hicon(icon.list, icon.index, canvas.hdc(), 24, 16);
            }
            reforge_win::frame::flush();
            println!(
                "tab icon mode {mode}: {} differences",
                reference.count(&canvas, 24, 16, 40, 32)
            );
            crate::parity::write_png(
                &format!("icon-mode-{mode}.png"),
                canvas.width as u32,
                canvas.height as u32,
                &canvas.to_rgba(),
            )?;
        }
    }
    canvas.clear(BACKDROP);
    for (i, glyph) in [
        '\u{e921}', '\u{e922}', '\u{e923}', '\u{e8bb}', '\u{e710}', '\u{e711}',
    ]
    .iter()
    .enumerate()
    {
        reforge_ui::TextRenderer::new("Segoe Fluent Icons", 16).draw(
            canvas.hdc(),
            20 + i as i32 * 40,
            50,
            &glyph.to_string(),
            0xffffff,
        );
    }
    reforge_win::frame::flush();
    crate::parity::write_png(
        "fluent-atlas.png",
        canvas.width as u32,
        canvas.height as u32,
        &canvas.to_rgba(),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_single_tab_hits_and_caption_exclusion() {
        let g = Geometry::new(1, 1910);
        assert_eq!(g.tabs, vec![(16, 8, 256, 40)]);
        assert_eq!(g.hit(235, 24), Some(Hit::CloseTab(0)));
        assert_eq!(g.hit(48, 24), Some(Hit::Tab(0)));
        assert_eq!(g.hit(279, 24), Some(Hit::Add));
        assert_eq!(g.hit(1841, 15), Some(Hit::Maximize));
        assert_eq!(g.hit(500, 20), None);
        assert_eq!(g.hit(48, 40), None);
    }

    /// Close buttons of the stock captures at 1260 px (content right edge 1252): the glyph sits
    /// 26 px before an unselected tab's right edge.
    #[test]
    fn tabs_share_the_room_like_stock() {
        for (count, closes) in [
            (4usize, vec![230, 470, 710, 951]),
            (7, vec![134, 278, 422, 566, 710, 854, 999]),
            (10, vec![91, 192, 293, 394, 495, 596, 697, 798, 899, 1001]),
        ] {
            let g = Geometry::new(count, 1252);
            for (i, want) in closes.into_iter().enumerate() {
                let inset = i32::from(i != count - 1);
                let got = g.tabs[i].2 - 25 - inset;
                assert!(
                    (got - want).abs() <= 1,
                    "{count} tabs, tab {i}: {got} vs {want}"
                );
            }
        }
    }

    #[test]
    fn thirteen_tabs_scroll_between_arrows() {
        let g = Geometry::new(13, 1252);
        assert!(g.tabs.iter().all(|r| r.2 - r.0 == MIN_TAB_W));
        assert!(g.arrows.is_some());
        // Stock: the last tab's close button at 959, the first full tab's at 158 (the one before it is cut by the arrow).
        assert!((g.tabs[12].2 - 25 - 959).abs() <= 1, "{:?}", g.tabs[12]);
        assert!((g.tabs[4].2 - 26 - 158).abs() <= 1, "{:?}", g.tabs[4]);
        assert_eq!(g.hit(34, 24), Some(Hit::ScrollLeft));
        assert_eq!(g.hit(1005, 24), Some(Hit::ScrollRight));
    }

    #[test]
    fn many_tabs_shrink_and_leave_caption_buttons_clickable() {
        let g = Geometry::new(12, 700);
        assert!(g.tabs.windows(2).all(|r| r[0].2 == r[1].0));
        assert!(g.tabs.last().unwrap().2 <= g.captions[0].0);
        assert_eq!(g.hit(680, 15), Some(Hit::CloseWindow));
    }

    #[test]
    fn tab_icon_sync_populates_inactive_tabs_and_skips_loading() {
        // Active tab always refreshes once finished loading (upgrades stand-in icons).
        assert!(should_resolve_tab_icon(true, false, false));
        assert!(should_resolve_tab_icon(true, true, false));
        // Inactive tab resolves when missing an icon (e.g. rapid Ctrl+T Start tabs).
        assert!(should_resolve_tab_icon(false, false, false));
        // Inactive tab with an icon keeps it without re-querying every paint.
        assert!(!should_resolve_tab_icon(false, true, false));
        // Tabs still loading show the progress ring instead of resolving an icon.
        assert!(!should_resolve_tab_icon(true, false, true));
        assert!(!should_resolve_tab_icon(false, false, true));
    }

    #[test]
    fn per_tab_nav_scroll_saves_restores_and_clamps() {
        let mut tab1_scroll = 0;
        let mut tab2_scroll = 0;
        // User scrolled tab 1 down to 166 px, then opens tab 2 (Start, starts at 0).
        let active_scroll = transfer_nav_scroll(&mut tab1_scroll, tab2_scroll, 166, 230);
        assert_eq!(tab1_scroll, 166);
        assert_eq!(active_scroll, 0);

        // User switches back to tab 1 (and tab 2 stayed at 0).
        let active_scroll = transfer_nav_scroll(&mut tab2_scroll, tab1_scroll, 0, 230);
        assert_eq!(tab2_scroll, 0);
        assert_eq!(active_scroll, 166);

        // If the window became taller and max scroll shrunk, restored scroll is clamped.
        let active_scroll = transfer_nav_scroll(&mut tab2_scroll, tab1_scroll, 0, 100);
        assert_eq!(active_scroll, 100);

        // Negative live scroll is normalized to 0 when saved.
        let _ = transfer_nav_scroll(&mut tab1_scroll, tab2_scroll, -12, 230);
        assert_eq!(tab1_scroll, 0);
    }
}
