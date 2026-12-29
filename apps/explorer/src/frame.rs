//! The window around the list: navigation row (buttons, address bar, search box) and the
//! backgrounds of the other regions, positioned from the measured reference screenshot.
//!
//! All coordinates are the reference window's. Labels use runtime Segoe UI Variable coverage
//! and measured premultiplied surfaces. Navigation symbols use the installed Fluent font;
//! their shapes and the field backgrounds still have measured differences.

use std::collections::HashMap;

use reforge_ui::Canvas;

use crate::{
    chrome::Chrome,
    commandbar::{CmdButton, CommandBar, CommandBarState},
    crumbs,
    field::Field,
    nav::{self, Location},
};

/// x0, y0, x1, y1 (x1 and y1 exclusive).
pub type Rect = (i32, i32, i32, i32);

pub const NAV_ROW_TOP: i32 = 40;
const NAV_ROW_H: i32 = 48;
const ROW_BG: u32 = 0x1f1f1f;
const FIELD_BG: u32 = 0x2c2c2c;
pub const STATUS_H: i32 = 24;
/// Left edge of the window contents in reference coordinates.
pub const CONTENT_X: i32 = 8;
const FIELD_TOP: i32 = 48;
const FIELD_H: i32 = 32;
const ADDRESS_X0: i32 = 209;
const GLYPH_COLOR: u32 = 0xffffff;
/// A disabled button is the same white, fainter (measured on the Forward arrow).
const GLYPH_DISABLED_OPACITY: u8 = 93;

pub use crate::hover::NavButton as Button;

/// Button centers (x) in the reference.
const BUTTONS: [(Button, i32, char); 4] = [
    (Button::Back, 35, '\u{E72B}'),
    (Button::Forward, 83, '\u{E72A}'),
    (Button::Up, 131, '\u{E74A}'),
    (Button::Refresh, 179, '\u{E72C}'),
];
const CHEVRON: char = '\u{E974}';
/// The "..." in front of the crumbs that stay when the path does not fit.
const OVERFLOW: char = '\u{E712}';
/// A chevron turns down while its dropdown is open.
const CHEVRON_OPEN: char = '\u{E70D}';
/// Fill of a pressed or open crumb button (measured: 52 on the field's 44).
const PRESSED_BG: u32 = 0x343434;
/// The clear button in the address field while typing.
const CLEAR: char = '\u{E711}';
/// The address field while typing: fill, border and the two rows of the accent underline
/// (measured). Also the edit control's background.
pub const EDIT_BG: u32 = 0x232323;
const EDIT_BORDER: u32 = 0x3b3b3b;
const EDIT_UNDERLINE: [u32; 2] = [0x4cc2ff, 0x4cc2ff];
/// The search field cuts its text off this far left of its right edge.
const SEARCH_CLIP_INSET: i32 = 45;
const SEARCH: char = '\u{E721}';

/// The dropdown that is open in the address bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrumbMenu {
    /// "...": the hidden leading segments.
    Overflow,
    /// The chevron with this index in `Hits::chevrons`: that location's folders.
    Chevron(usize),
}

/// What can be clicked, filled in by the last `paint`.
#[derive(Default)]
pub struct Hits {
    pub buttons: Vec<(Rect, Button)>,
    pub crumbs: Vec<(Rect, Location)>,
    /// The "..." button, when leading crumbs are hidden.
    pub overflow: Option<Rect>,
    /// The hidden leading segments (name, location), root first.
    pub hidden: Vec<(String, Location)>,
    /// The clear button of the address field while typing.
    pub clear: Option<Rect>,
    /// The `>` after a crumb (or after the monitor, location `None`): clicking lists that
    /// location's folders.
    pub chevrons: Vec<(Rect, Option<Location>)>,
    pub cmdbar_buttons: Vec<(Rect, CmdButton)>,
    /// The whole address field, used to start typing.
    pub address: Rect,
    /// The whole search field, used to start searching.
    pub search: Rect,
    /// The clear (`X`) button inside the search field while showing search results.
    pub search_clear: Option<Rect>,
}

fn inside(r: &Rect, x: i32, y: i32) -> bool {
    x >= r.0 && x < r.2 && y >= r.1 && y < r.3
}

impl Hits {
    pub fn button_at(&self, x: i32, y: i32) -> Option<Button> {
        self.buttons
            .iter()
            .find(|(r, _)| inside(r, x, y))
            .map(|(_, b)| *b)
    }

    pub fn button_hit_at(&self, x: i32, y: i32) -> Option<(Button, Rect)> {
        self.buttons
            .iter()
            .find(|(r, _)| inside(r, x, y))
            .map(|(r, b)| (*b, *r))
    }

    pub fn crumb_at(&self, x: i32, y: i32) -> Option<Location> {
        self.crumbs
            .iter()
            .find(|(r, _)| inside(r, x, y))
            .map(|(_, l)| l.clone())
    }

    pub fn crumb_hit_at(&self, x: i32, y: i32) -> Option<(usize, Rect)> {
        self.crumbs
            .iter()
            .enumerate()
            .find(|(_, (r, _))| inside(r, x, y))
            .map(|(idx, (r, _))| (idx, *r))
    }

    pub fn in_overflow(&self, x: i32, y: i32) -> bool {
        self.overflow.is_some_and(|r| inside(&r, x, y))
    }

    pub fn chevron_hit_at(&self, x: i32, y: i32) -> Option<(usize, Rect)> {
        self.chevrons
            .iter()
            .enumerate()
            .find(|(_, (r, _))| inside(r, x, y))
            .map(|(idx, (r, _))| (idx, *r))
    }

    pub fn cmdbar_at(&self, x: i32, y: i32) -> Option<CmdButton> {
        self.cmdbar_buttons
            .iter()
            .find(|(r, _)| inside(r, x, y))
            .map(|(_, b)| *b)
    }

    pub fn cmdbar_rect(&self, btn: CmdButton) -> Option<Rect> {
        self.cmdbar_buttons
            .iter()
            .find(|(_, b)| *b == btn)
            .map(|(r, _)| *r)
    }

    pub fn in_address(&self, x: i32, y: i32) -> bool {
        inside(&self.address, x, y)
    }

    pub fn in_search(&self, x: i32, y: i32) -> bool {
        inside(&self.search, x, y)
    }

    pub fn in_search_clear(&self, x: i32, y: i32) -> bool {
        self.search_clear.is_some_and(|r| inside(&r, x, y))
    }
}

pub struct Frame {
    pub tabs: crate::tabs::TabStrip,
    text: crate::uitext::UiText,
    glyphs: crate::nav_glyphs::Glyphs,
    /// The "..." button's glyph is larger than the other navigation symbols.
    dots: crate::nav_glyphs::Glyphs,
    chrome: Chrome,
    cmdbar: CommandBar,
    names: HashMap<String, String>,
    shell_crumbs: HashMap<String, Vec<(String, Location)>>,
    shell_selection: HashMap<String, Location>,
    /// The active tab's marked navigation item; see `Tab::nav_mark`.
    pub nav_mark: Option<Location>,
    this_pc: String,
    pub hits: Hits,
    pub status: (usize, usize, Option<u64>),
    /// The active tab is still loading its location: Refresh shows as Stop.
    pub loading: bool,
    /// A hosted Windows page draws its own bottom area: no status bar of ours.
    pub status_hidden: bool,
    pub cmdbar_state: CommandBarState,
    pub nav_right: i32,
    /// False when the user hid the navigation pane (Anzeigen > Einblenden).
    pub nav_visible: bool,
    pub nav_sb_hover: crate::scrollbar::HitPart,
    pub nav_sb_dragging: bool,
    /// Does the current folder contain folders? Stock shows a `>` after its crumb only then.
    pub has_subfolders: bool,
    pub crumb_menu: Option<CrumbMenu>,
    pub search_clear_hover: bool,
    /// The window is not the active one: the navigation row takes stock's inactive colour.
    pub inactive: bool,
    /// True in F11 full-screen mode: top chrome (tabs, navigation row, command bar) is hidden.
    pub hide_top_chrome: bool,
}

impl Frame {
    /// With `notify`, the navigation pane's items are looked up on a background thread and
    /// `notify` is called when they are ready.
    pub fn new(notify: Option<std::sync::Arc<dyn Fn() + Send + Sync>>) -> Frame {
        Frame {
            tabs: crate::tabs::TabStrip::new(),
            text: crate::uitext::UiText::new(14, 400),
            glyphs: crate::nav_glyphs::Glyphs::new(12),
            dots: crate::nav_glyphs::Glyphs::new(14),
            chrome: match notify {
                Some(n) => Chrome::new_async(n),
                None => Chrome::new(),
            },
            cmdbar: CommandBar::new(),
            names: HashMap::new(),
            shell_crumbs: HashMap::new(),
            loading: false,
            shell_selection: HashMap::new(),
            nav_mark: None,
            this_pc: reforge_shell::this_pc_name(),
            hits: Hits::default(),
            status: (0, 0, None),
            status_hidden: false,
            cmdbar_state: CommandBarState::default(),
            nav_right: crate::chrome::NAV_PANE_RIGHT,
            nav_visible: true,
            nav_sb_hover: crate::scrollbar::HitPart::None,
            nav_sb_dragging: false,
            has_subfolders: true,
            crumb_menu: None,
            search_clear_hover: false,
            inactive: false,
            hide_top_chrome: false,
        }
    }

    /// Scroll the navigation pane to the marked item at the next paint.
    pub fn reveal_nav_mark(&mut self) {
        self.chrome.nav_reveal = true;
    }

    /// Cancel any pending navigation-pane reveal from an outgoing tab.
    pub fn clear_nav_reveal(&mut self) {
        self.chrome.nav_reveal = false;
    }

    /// Resolve `loc` against the currently visible navigation-pane items. Returns `Some(loc)`
    /// when it matches an item directly (using `shell_selection` for shell locations) or `None`
    /// so stale highlights are cleared.
    pub fn nav_mark_for(&self, loc: &Location) -> Option<Location> {
        let effective = match loc {
            Location::Shell(key) => self.shell_selection.get(key).unwrap_or(loc),
            _ => loc,
        };
        let rows = self.chrome.nav_rows();
        crate::nav_tree::match_nav_mark(&rows, effective).map(|_| loc.clone())
    }

    pub fn cache_shell(&mut self, loc: &Location, data: &reforge_win::namespace::NamespaceListing) {
        if let Location::Shell(key) = loc {
            // `Start` and `Galerie` are places of their own in the navigation pane, however their
            // ID is spelled. Other shell folders are marked where their files are.
            let id = &data.target.id;
            let mark = if crate::home_view::is_home_namespace_id(id) {
                Location::Shell("shell:Home".into())
            } else if id.eq_ignore_ascii_case("shell:Gallery") {
                Location::Shell("shell:Gallery".into())
            } else if is_network(loc) || is_network(&Location::Shell(id.clone())) {
                // Network and every server below it are marked on the pane's "Netzwerk".
                Location::Shell("shell:NetworkPlacesFolder".into())
            } else if let Some(path) = &data.writable_path {
                Location::folder(path)
            } else {
                // Inside an archive the drive that holds it is marked.
                data.target
                    .filesystem
                    .as_deref()
                    .and_then(|p| nav::drive_mark(&Location::folder(p)))
                    .unwrap_or_else(|| loc.clone())
            };
            self.shell_selection.insert(key.clone(), mark);
            self.names.insert(key.clone(), data.target.name.clone());
            let shell_chain = nav::strip_desktop_root(
                data.breadcrumbs
                    .iter()
                    .map(|c| (c.name.clone(), Location::Shell(c.id.clone())))
                    .collect(),
            );
            // A known folder directly on the desktop (Downloads, Dokumente) stands alone in stock.
            // Any other place with a path on a drive reads like a folder: This PC, the drive and the
            // names of the folders as the file system has them (the profile folder is "user",
            // not the shell's friendly "User Name"). The rest keeps the shell's own chain.
            let on_drive = data.target.filesystem.as_deref().filter(|p| {
                let b = p.as_bytes();
                shell_chain.len() > 1 && b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
            });
            let crumbs = if let Some(path) = on_drive {
                let mut v = vec![(self.this_pc.clone(), Location::ThisPc)];
                for prefix in nav::breadcrumb_paths(path) {
                    let name = self.display(&prefix);
                    let at = nav::parse_typed(&prefix, &str::to_string)
                        .unwrap_or_else(|| Location::folder(&prefix));
                    v.push((name, at));
                }
                v
            } else {
                shell_chain
            };
            self.shell_crumbs.insert(key.clone(), crumbs);
        }
    }

    fn display(&mut self, path: &str) -> String {
        self.names
            .entry(path.to_string())
            .or_insert_with(|| reforge_shell::display_name(path))
            .clone()
    }

    /// True once the navigation pane has its items.
    pub fn nav_ready(&self) -> bool {
        self.chrome.ready()
    }

    pub fn nav_loading(&self) -> bool {
        self.chrome.nav_loading()
    }

    pub fn nav_row_count(&self) -> usize {
        self.chrome.nav_row_count()
    }

    pub fn nav_scroll_px(&self) -> i32 {
        self.chrome.nav_scroll_px
    }

    pub fn nav_scroll_by(&mut self, delta_px: i32, status_top: i32) {
        self.chrome.nav_scroll_by(delta_px, status_top);
    }

    pub fn nav_set_scroll(&mut self, scroll_px: i32, status_top: i32) {
        self.chrome.nav_set_scroll(scroll_px, status_top);
    }

    /// Restore a tab's saved navigation-pane scroll position, clamped to valid bounds once the
    /// navigation tree is ready.
    pub fn restore_nav_scroll(&mut self, scroll_px: i32, status_top: i32) {
        if self.nav_ready() {
            self.nav_set_scroll(scroll_px, status_top);
        } else {
            self.chrome.nav_scroll_px = scroll_px.max(0);
        }
    }

    pub fn nav_scrollbar_geom(
        &self,
        status_top: i32,
        expanded: bool,
    ) -> Option<crate::scrollbar::ThumbGeometry> {
        self.chrome
            .nav_scrollbar_geom(self.nav_right, status_top, expanded)
    }

    /// Hit-test a click at reference (x, y) in the navigation pane (chevron toggle or navigate).
    pub fn nav_click(&self, x: i32, y: i32, status_top: i32) -> Option<crate::nav_tree::NavClick> {
        self.chrome.nav_click_at(x, y, self.nav_right, status_top)
    }

    pub fn nav_rows(&self) -> Vec<crate::nav_tree::VisibleNavRow> {
        self.chrome.nav_rows()
    }

    pub fn nav_row_rect(&self, idx: usize, status_top: i32) -> Option<Rect> {
        self.chrome.nav_row_rect(idx, self.nav_right, status_top)
    }

    pub fn nav_ensure_visible(&mut self, idx: usize, status_top: i32) {
        self.chrome.nav_ensure_visible(idx, status_top);
    }

    pub fn nav_find_target_row(&self, loc: Option<&Location>) -> Option<usize> {
        self.chrome.nav_find_target_row(loc)
    }

    pub fn toggle_nav_node(&self, node_id: u64) {
        self.chrome.toggle_nav_node(node_id);
    }

    pub fn nav_find_target(
        &self,
        loc: &Location,
    ) -> Option<(usize, i32, crate::nav_tree::Chevron)> {
        self.chrome.nav_find_target(loc)
    }

    /// The location a click at reference (x, y) in the navigation pane leads to.
    pub fn nav_target(&self, x: i32, y: i32) -> Option<Location> {
        self.chrome.nav_target_at(x, y, self.nav_right, i32::MAX)
    }

    /// Whether the sidebar row leading to `target` is pinned.
    pub fn nav_is_pinned(&self, target: &Location) -> bool {
        self.chrome.nav_is_pinned(target)
    }

    /// The location a click at reference (x, y) in the navigation pane leads to, bounded by
    /// `status_top`.
    pub fn nav_target_bounded(&self, x: i32, y: i32, status_top: i32) -> Option<Location> {
        self.chrome.nav_target_at(x, y, self.nav_right, status_top)
    }

    /// Draw the muted empty-folder label centered horizontally across the list pane.
    pub fn paint_empty_message(
        &self,
        canvas: &mut Canvas,
        layout: crate::view::Layout,
        is_details: bool,
        no_results: bool,
    ) {
        self.chrome
            .paint_empty_message(canvas, layout, is_details, no_results);
    }

    /// O(1) hover hit-test for navigation pane rows.
    pub fn nav_row_at(
        &self,
        x: i32,
        y: i32,
        status_top: i32,
    ) -> Option<(usize, crate::hover::DirtyRect)> {
        self.chrome.nav_row_at(x, y, self.nav_right, status_top)
    }

    /// View mode button on the right of the status bar, if `(x, y)` hits one.
    pub fn status_view_at(
        right: i32,
        bottom: i32,
        x: i32,
        y: i32,
    ) -> Option<crate::settings::ViewMode> {
        match Self::status_view_hit(right, bottom, x, y)?.0 {
            0 => Some(crate::settings::ViewMode::Details),
            _ => Some(crate::settings::ViewMode::LargeIcons),
        }
    }

    /// Hover hit-test for bottom-right status bar view buttons: `(index, rect)`.
    pub fn status_view_hit(right: i32, bottom: i32, x: i32, y: i32) -> Option<(usize, Rect)> {
        let top = bottom - STATUS_H;
        if !(top..bottom).contains(&y) {
            return None;
        }
        let btn1_x = right - 52;
        if (btn1_x..btn1_x + 24).contains(&x) {
            Some((0, (btn1_x, top, btn1_x + 24, bottom)))
        } else if (btn1_x + 24..right - 4).contains(&x) {
            Some((1, (btn1_x + 24, top, (btn1_x + 48).min(right), bottom)))
        } else {
            None
        }
    }

    /// The address field's rectangle for a window whose content ends at `right`.
    pub fn address_rect(right: i32) -> Rect {
        (
            ADDRESS_X0,
            FIELD_TOP,
            (right - 19 - crumbs::search_width(right)).max(ADDRESS_X0 + 96),
            FIELD_TOP + FIELD_H,
        )
    }

    /// The search field's rectangle for a window whose content ends at `right`, if there is room.
    pub fn search_rect(right: i32) -> Option<Rect> {
        let field = Self::address_rect(right);
        let width = crumbs::search_width(right);
        let search = (
            right - 11 - width,
            FIELD_TOP,
            right - 11,
            FIELD_TOP + FIELD_H,
        );
        (width >= 40 && search.0 > field.2 + 4).then_some(search)
    }

    /// "<folder> durchsuchen", shown in the empty search field (German literal, TODO: read it
    /// from the shell's resources).
    pub fn search_placeholder(&mut self, loc: &Location) -> String {
        let folder_name = match loc {
            Location::Search { root, .. } if root.is_empty() => self.this_pc.clone(),
            Location::Search { root, .. } => self.display(root),
            _ => self.location_name(loc),
        };
        format!("{folder_name} durchsuchen")
    }

    /// The name of a location as the breadcrumb and title show it.
    pub fn location_name(&mut self, loc: &Location) -> String {
        match loc {
            Location::ThisPc => self.this_pc.clone(),
            Location::Shell(s) => self.names.get(s).cloned().unwrap_or_default(),
            Location::Folder(p) => self.display(p),
            Location::Search { root, .. } => {
                let folder = if root.is_empty() {
                    self.this_pc.clone()
                } else {
                    self.display(root)
                };
                // TODO: read localized search title format from Windows shell/MUI resources.
                format!("Suchergebnisse in \"{folder}\"")
            }
        }
    }

    /// The text of a tab: for search results the query comes first (`report - Suchergebnisse in
    /// "Mixed"`), as stock writes it.
    pub fn tab_title(&mut self, loc: &Location) -> String {
        match loc {
            Location::Search { query, .. } if !query.trim().is_empty() => {
                format!("{} - {}", query.trim(), self.location_name(loc))
            }
            _ => self.location_name(loc),
        }
    }

    /// The segments of a location's path, root first.
    pub fn segments(&mut self, loc: &Location) -> Vec<(String, Location)> {
        let mut segments: Vec<(String, Location)> = vec![(self.this_pc.clone(), Location::ThisPc)];
        match loc {
            Location::ThisPc => {}
            Location::Shell(s) => {
                segments = self.shell_crumbs.get(s).cloned().unwrap_or_default();
            }
            Location::Folder(p) => {
                for path in nav::breadcrumb_paths(p) {
                    let name = self.display(&path);
                    segments.push((name, Location::Folder(path)));
                }
            }
            Location::Search { .. } => {
                // Stock shows only the label after the monitor, not the path searched.
                let label = self.location_name(loc);
                segments = vec![(label, loc.clone())];
            }
        }
        segments
    }

    /// The crumbs, their chevrons and the "..." button inside the address field.
    fn paint_crumbs(
        &mut self,
        canvas: &mut Canvas,
        loc: &Location,
        field: Rect,
        addr_fill: u32,
        addr_ha: f32,
        hover: &crate::hover::HoverEngine,
    ) {
        use crate::hover::{HoverTarget, blend_rgb, draw as hdraw};

        let segments = self.segments(loc);
        let (widths, insets): (Vec<i32>, Vec<i32>) = segments
            .iter()
            .map(|(n, _)| self.text.crumb_width(n))
            .unzip();
        // Start has nothing below it: stock draws no `>` after its name.
        let trailing =
            !matches!(loc, Location::Search { .. }) && !is_start(loc) && self.has_subfolders;
        let layout = crumbs::layout(&widths, trailing, field.2);
        let clip = layout.clip;
        let open = self.crumb_menu;
        // The rounded fill behind a hovered, pressed or open button.
        let pill = |canvas: &mut Canvas, x0: i32, x1: i32, rows: (i32, i32), fill: u32| {
            let rect = (x0.max(field.0 + 3), rows.0, x1.min(clip), rows.1);
            hdraw::rounded_rect(canvas, rect, fill, addr_fill);
        };
        let crumb_rows = (FIELD_TOP + 3, FIELD_TOP + FIELD_H - 3);
        let button_rows = (FIELD_TOP + 4, FIELD_TOP + FIELD_H - 4);

        // The `>` after the monitor, 1 px further left than those between names.
        self.chevron_button(
            canvas,
            (crumbs::FIRST_X - 28, 7, 19),
            None,
            addr_fill,
            clip,
            field,
            hover,
        );

        if layout.hidden > 0 {
            let x = crumbs::FIRST_X;
            let ha = hover.alpha_for(HoverTarget::CrumbOverflow);
            if open == Some(CrumbMenu::Overflow) {
                pill(canvas, x - 9, x + 22, button_rows, PRESSED_BG);
            } else if ha > 0.0 {
                let fill = blend_rgb(addr_fill, 0x3a3a3a, ha);
                pill(canvas, x - 9, x + 22, button_rows, fill);
            }
            let surface = crate::strip_surfaces::FIELD;
            self.dots.draw(
                canvas,
                (x, 56),
                &OVERFLOW.to_string(),
                GLYPH_COLOR,
                255,
                surface,
            );
            self.hits.overflow = Some((x - 9, FIELD_TOP, x + 22, FIELD_TOP + FIELD_H));
            self.hits.hidden = segments[..layout.hidden].to_vec();
        }

        let count = layout.items.len();
        for (n, item) in layout.items.iter().enumerate() {
            let (name, target) = &segments[item.index];
            let (x, tw) = (item.x, item.text_w);
            let crumb_ha = hover.alpha_for(HoverTarget::Crumb(n));
            let has_chevron = n + 1 < count || layout.trailing_chevron;
            let chev_index = self.hits.chevrons.len();
            let chev_ha = if has_chevron {
                hover.alpha_for(HoverTarget::CrumbChevron(chev_index))
            } else {
                0.0
            };
            let chev_open = has_chevron && open == Some(CrumbMenu::Chevron(chev_index));
            if has_chevron && (crumb_ha > 0.0 || chev_ha > 0.0 || chev_open) {
                // Stock outlines the name and its `>` as one button and lights up the hovered half.
                let cx = x + tw + crumbs::PITCH - 27;
                Self::split_button(
                    canvas,
                    (x - 8, cx - 6, cx + 18),
                    addr_fill,
                    (crumb_ha, chev_ha, chev_open),
                    clip,
                    field,
                );
            } else if crumb_ha > 0.0 {
                let fill = blend_rgb(addr_fill, 0x3a3a3a, crumb_ha);
                pill(canvas, x - 8, x + tw + 8, crumb_rows, fill);
            }
            let text_x = x + insets[item.index];
            let name = self.text.overhang(name, clip - text_x);
            if crumb_ha > 0.0 || addr_ha > 0.0 {
                self.text.draw(canvas, text_x, 54, name, 0xffffff);
            } else {
                self.text.draw_on_surface(
                    canvas,
                    (text_x, 54),
                    name,
                    0xffffff,
                    255,
                    crate::strip_surfaces::FIELD,
                );
            }
            self.hits.crumbs.push((
                (
                    x - 10,
                    FIELD_TOP,
                    (x + tw + 10).min(clip),
                    FIELD_TOP + FIELD_H,
                ),
                target.clone(),
            ));
            if n + 1 < count || layout.trailing_chevron {
                let cx = x + tw + crumbs::PITCH - 27;
                self.chevron_button(
                    canvas,
                    (cx, 5, 17),
                    Some(target.clone()),
                    addr_fill,
                    clip,
                    field,
                    hover,
                );
            }
        }

        // Stock cuts off what does not fit, it does not add an ellipsis.
        if layout.end() > clip {
            canvas.fill_rect(
                clip,
                FIELD_TOP + 3,
                field.2 - 3 - clip,
                FIELD_H - 6,
                addr_fill,
            );
        }
    }

    /// One `>` with its button: `(glyph box x, pill left of it, pill right of it)`.
    /// The hover look of a crumb: one rounded outline around the name and its `>` (measured on stock:
    /// 24 px tall, `#393939` ring, a ring-coloured divider in front of the `>`), the hovered half
    /// filled `#393939`, the other half staying at the field colour (the `>` half 1 level lighter).
    fn split_button(
        canvas: &mut Canvas,
        (left, divider, right): (i32, i32, i32),
        addr_fill: u32,
        (name_ha, chev_ha, chev_open): (f32, f32, bool),
        clip: i32,
        field: Rect,
    ) {
        use crate::hover::{blend_rgb, draw as hdraw};
        const HOT: u32 = 0x393939;
        let (top, bottom) = (FIELD_TOP + 4, FIELD_TOP + FIELD_H - 4);
        let (l, r) = (left.max(field.0 + 3), right.min(clip));
        if r <= l + 2 {
            return;
        }
        let ring_ha = name_ha.max(chev_ha).max(if chev_open { 1.0 } else { 0.0 });
        let ring = blend_rgb(addr_fill, HOT, ring_ha);
        hdraw::aa_rounded_rect(canvas, (l, top, r, bottom), ring, addr_fill, &hdraw::R4);
        let name_fill = blend_rgb(addr_fill, HOT, name_ha);
        let chev_fill = if chev_open {
            PRESSED_BG
        } else {
            blend_rgb(blend_rgb(addr_fill, 0x2d2d2d, ring_ha), HOT, chev_ha)
        };
        canvas.fill_rect(
            l + 1,
            top + 1,
            (divider - l - 1).max(0),
            bottom - top - 2,
            name_fill,
        );
        canvas.fill_rect(
            divider + 1,
            top + 1,
            (r - 1 - divider - 1).max(0),
            bottom - top - 2,
            chev_fill,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn chevron_button(
        &mut self,
        canvas: &mut Canvas,
        (cx, left, right): (i32, i32, i32),
        target: Option<Location>,
        addr_fill: u32,
        clip: i32,
        field: Rect,
        hover: &crate::hover::HoverEngine,
    ) {
        use crate::hover::{HoverTarget, blend_rgb, draw as hdraw};
        let index = self.hits.chevrons.len();
        let open = self.crumb_menu == Some(CrumbMenu::Chevron(index));
        let ha = hover.alpha_for(HoverTarget::CrumbChevron(index));
        let rect = (
            (cx - left).max(field.0 + 3),
            FIELD_TOP + 4,
            (cx + right).min(clip),
            FIELD_TOP + FIELD_H - 4,
        );
        if target.is_none() && rect.2 > rect.0 && (open || ha > 0.0) {
            let fill = if open {
                PRESSED_BG
            } else {
                blend_rgb(addr_fill, 0x3a3a3a, ha)
            };
            hdraw::rounded_rect(canvas, rect, fill, addr_fill);
        }
        self.chevron(canvas, cx, open);
        if cx + 12 <= clip {
            self.hits.chevrons.push((
                (cx - left, FIELD_TOP, cx + right, FIELD_TOP + FIELD_H),
                target,
            ));
        }
    }

    /// A field with the text cursor in it: darker, with a border and the accent underline.
    pub(crate) fn paint_focus_box(canvas: &mut Canvas, field: Rect) {
        use crate::hover::draw as hdraw;

        hdraw::rounded_field_bordered(canvas, field, EDIT_BG, EDIT_BORDER, ROW_BG);
        let width = field.2 - field.0;
        for (row, color) in (30..).zip(EDIT_UNDERLINE) {
            // The lower row is rounded at its ends.
            let inset = if row == 30 { 2 } else { 4 };
            canvas.fill_rect(field.0 + inset, field.1 + row, width - 2 * inset, 1, color);
        }
    }

    /// The address field while typing. The edit control with the text sits on top of it.
    fn paint_edit_field(&mut self, canvas: &mut Canvas, field: Rect) {
        Self::paint_focus_box(canvas, field);
        self.glyphs.draw(
            canvas,
            (field.2 - 27, 58),
            &CLEAR.to_string(),
            0xcdcdcd,
            255,
            reforge_ui::TextSurface {
                premultiplied: 0x1d1d1d,
                alpha: 213,
                backdrop: ROW_BG,
            },
        );
        self.hits.clear = Some((field.2 - 36, FIELD_TOP + 2, field.2 - 6, FIELD_TOP + 30));
    }

    /// The `>` between two breadcrumb segments.
    fn chevron(&self, canvas: &mut Canvas, x: i32, open: bool) {
        let glyph = if open { CHEVRON_OPEN } else { CHEVRON };
        self.glyphs.draw(
            canvas,
            (x, 58),
            &glyph.to_string(),
            GLYPH_COLOR,
            255,
            crate::strip_surfaces::FIELD,
        );
    }

    /// Paint the navigation row and the regions around the list.
    /// `right` and `bottom` are the end of the window contents in reference coordinates.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        canvas: &mut Canvas,
        loc: &Location,
        can: [bool; 3],
        right: i32,
        bottom: i32,
        editing: bool,
        search_editing: bool,
    ) {
        let idle = crate::hover::HoverEngine::new();
        self.paint_dirty(
            canvas,
            loc,
            can,
            right,
            bottom,
            editing,
            search_editing,
            &idle,
            None,
        );
    }

    /// Paint only the frame regions intersecting `dirty` (or all regions when `dirty` is `None`).
    #[allow(clippy::too_many_arguments)]
    pub fn paint_dirty(
        &mut self,
        canvas: &mut Canvas,
        loc: &Location,
        can: [bool; 3],
        right: i32,
        bottom: i32,
        editing: bool,
        search_editing: bool,
        hover: &crate::hover::HoverEngine,
        dirty: Option<crate::hover::DirtyRect>,
    ) {
        use crate::hover::{HoverTarget, blend_rgb, draw as hdraw, rects_intersect};

        let w = right - CONTENT_X;
        let status_top = bottom - if self.status_hidden { 0 } else { STATUS_H };

        if !self.hide_top_chrome
            && dirty.is_none_or(|d| rects_intersect(d, (CONTENT_X, 0, right, crate::tabs::HEIGHT)))
        {
            self.tabs.paint(canvas, right, hover);
        }

        if !self.hide_top_chrome
            && dirty.is_none_or(|d| {
                rects_intersect(
                    d,
                    (
                        CONTENT_X,
                        crate::commandbar::TOP_LINE_Y,
                        right,
                        crate::commandbar::BOTTOM_LINE_Y + 1,
                    ),
                )
            })
        {
            self.hits.cmdbar_buttons =
                self.cmdbar
                    .paint(canvas, CONTENT_X, right, self.cmdbar_state, hover);
        }

        if self.nav_visible
            && dirty.is_none_or(|d| {
                rects_intersect(
                    d,
                    (
                        CONTENT_X,
                        crate::chrome::NAV_TOP_Y,
                        self.nav_right,
                        status_top,
                    ),
                )
            })
        {
            let shown = self.nav_mark.as_ref().unwrap_or(loc);
            let selected = match shown {
                Location::Shell(key) => self.shell_selection.get(key).unwrap_or(shown),
                _ => shown,
            };
            self.chrome.paint_nav_pane(
                canvas,
                selected,
                status_top,
                self.nav_right,
                self.nav_sb_hover,
                self.nav_sb_dragging,
                hover,
                dirty,
            );
        }

        if !self.status_hidden
            && dirty.is_none_or(|d| rects_intersect(d, (CONTENT_X, status_top, right, bottom)))
        {
            self.chrome.paint_status_bar(
                canvas,
                right,
                bottom,
                self.status,
                self.cmdbar_state.view_mode,
                !self.cmdbar_state.is_home && !self.cmdbar_state.is_gallery,
                hover,
            );
        }

        if self.hide_top_chrome {
            self.hits.buttons.clear();
            self.hits.crumbs.clear();
            self.hits.overflow = None;
            self.hits.hidden.clear();
            self.hits.clear = None;
            self.hits.chevrons.clear();
            self.hits.cmdbar_buttons.clear();
            self.hits.address = (0, 0, 0, 0);
            self.hits.search = (0, 0, 0, 0);
            self.hits.search_clear = None;
            return;
        }

        if !dirty.is_none_or(|d| {
            rects_intersect(d, (CONTENT_X, NAV_ROW_TOP, right, NAV_ROW_TOP + NAV_ROW_H))
        }) {
            return;
        }

        // Navigation row background, buttons, address field, and search field.
        canvas.fill_rect(CONTENT_X, NAV_ROW_TOP, w, NAV_ROW_H, ROW_BG);

        self.hits.buttons.clear();
        for (button, cx, glyph) in BUTTONS {
            // While a location loads, Refresh turns into Stop.
            let glyph = if button == Button::Refresh && self.loading {
                CLEAR
            } else {
                glyph
            };
            let enabled = match button {
                Button::Back => can[0],
                Button::Forward => can[1],
                Button::Up => can[2],
                Button::Refresh => true,
            };
            if enabled {
                let ha = hover.alpha_for(HoverTarget::NavButton(button));
                if ha > 0.0 {
                    let bg = blend_rgb(ROW_BG, crate::hover::NAV_BUTTON_HOVER, ha);
                    hdraw::rounded_rect(canvas, (cx - 16, 48, cx + 16, 80), bg, ROW_BG);
                }
            }
            let opacity = if enabled { 255 } else { GLYPH_DISABLED_OPACITY };
            self.glyphs.draw(
                canvas,
                (cx - 6, 58),
                &glyph.to_string(),
                GLYPH_COLOR,
                opacity,
                crate::strip_surfaces::NAV_ROW,
            );
            self.hits
                .buttons
                .push(((cx - 24, FIELD_TOP, cx + 24, FIELD_TOP + FIELD_H), button));
        }

        // Address field with breadcrumb.
        let field = Frame::address_rect(right);
        self.hits.address = field;
        let addr_ha = if editing {
            0.0
        } else {
            hover.alpha_for(HoverTarget::AddressField)
        };
        self.hits.clear = None;
        let addr_fill = if editing {
            self.paint_edit_field(canvas, field);
            EDIT_BG
        } else if addr_ha > 0.0 {
            let fill = blend_rgb(FIELD_BG, 0x323232, addr_ha);
            let border = blend_rgb(FIELD_BG, 0x2f2f2f, addr_ha);
            hdraw::rounded_field_bordered(canvas, field, fill, border, ROW_BG);
            fill
        } else {
            crate::field::paint(canvas, field, Field::Address, FIELD_BG, ROW_BG);
            FIELD_BG
        };
        self.hits.crumbs.clear();
        self.hits.overflow = None;
        self.hits.hidden.clear();
        self.hits.chevrons.clear();
        if !editing {
            if is_start(loc) {
                paint_home(canvas, (field.0 + 14, FIELD_TOP + 9), addr_fill);
            } else if crate::settings::is_gallery_location(loc) {
                paint_gallery_mark(canvas, field.0 + 13, FIELD_TOP + 8);
            } else if is_network(loc) {
                paint_network_mark(canvas, (field.0 + 13, FIELD_TOP + 8), addr_fill);
            } else {
                crate::field::paint_monitor(canvas, (field.0 + 13, FIELD_TOP + 8), addr_fill);
            }
            self.paint_crumbs(canvas, loc, field, addr_fill, addr_ha, hover);
        }

        // Search field.
        let search_rect = Frame::search_rect(right);
        self.hits.search = search_rect.unwrap_or((0, 0, 0, 0));
        self.hits.search_clear = None;
        if let Some(search) = search_rect {
            let show_clear = search_editing
                && matches!(loc, Location::Search { query, .. } if !query.is_empty())
                && search.2 - search.0 >= 90;
            let clip_inset = if show_clear { 69 } else { SEARCH_CLIP_INSET };
            let search_ha = if search_editing {
                0.0
            } else {
                hover.alpha_for(HoverTarget::SearchField)
            };
            let search_fill = if search_editing {
                Self::paint_focus_box(canvas, search);
                EDIT_BG
            } else if search_ha > 0.0 {
                let fill = blend_rgb(FIELD_BG, 0x323232, search_ha);
                let border = blend_rgb(FIELD_BG, 0x2f2f2f, search_ha);
                hdraw::rounded_field_bordered(canvas, search, fill, border, ROW_BG);
                fill
            } else {
                crate::field::paint(canvas, search, Field::Search, FIELD_BG, ROW_BG);
                FIELD_BG
            };
            if !search_editing {
                if let Location::Search { query, .. } = loc
                    && !query.is_empty()
                {
                    let shown = self
                        .text
                        .overhang(query, search.2 - clip_inset - search.0 - 11);
                    if search_ha > 0.0 {
                        self.text.draw(canvas, search.0 + 11, 54, shown, 0xffffff);
                    } else {
                        self.text.draw_on_surface(
                            canvas,
                            (search.0 + 11, 54),
                            shown,
                            0xffffff,
                            255,
                            crate::strip_surfaces::FIELD,
                        );
                    }
                } else {
                    // White at 197/255 opacity, measured by the text worker.
                    let place = self.search_placeholder(loc);
                    let place = self
                        .text
                        .overhang(&place, search.2 - clip_inset - search.0 - 11);
                    if search_ha > 0.0 {
                        self.text.draw_with_opacity(
                            canvas,
                            search.0 + 11,
                            54,
                            place,
                            0xffffff,
                            197,
                        );
                    } else {
                        self.text.draw_on_surface(
                            canvas,
                            (search.0 + 11, 54),
                            place,
                            0xffffff,
                            197,
                            crate::strip_surfaces::FIELD,
                        );
                    }
                }
            }
            let cut = search.2 - clip_inset;
            if !search_editing && cut < search.2 - 30 {
                canvas.fill_rect(
                    cut,
                    FIELD_TOP + 3,
                    search.2 - 6 - cut,
                    FIELD_H - 6,
                    search_fill,
                );
            }
            if show_clear {
                let clear_rect = (
                    search.2 - 65,
                    FIELD_TOP + 5,
                    search.2 - 43,
                    FIELD_TOP + FIELD_H - 5,
                );
                let clear_bg = if self.search_clear_hover {
                    let fill = 0x424242;
                    hdraw::rounded_rect(canvas, clear_rect, fill, search_fill);
                    fill
                } else {
                    search_fill
                };
                let clear_color = if self.search_clear_hover {
                    0xffffff
                } else {
                    0xcdcdcd
                };
                self.glyphs.draw(
                    canvas,
                    (search.2 - 60, 58),
                    &CLEAR.to_string(),
                    clear_color,
                    255,
                    reforge_ui::TextSurface {
                        premultiplied: clear_bg,
                        alpha: 255,
                        backdrop: clear_bg,
                    },
                );
                self.hits.search_clear = Some(clear_rect);
            }
            let search_surface = if search_editing {
                reforge_ui::TextSurface {
                    premultiplied: EDIT_BG,
                    alpha: 255,
                    backdrop: EDIT_BG,
                }
            } else {
                crate::strip_surfaces::FIELD
            };
            let search_color = if search_editing {
                0xc0c0c0
            } else {
                GLYPH_COLOR
            };
            self.glyphs.draw(
                canvas,
                (search.2 - 25, 58),
                &SEARCH.to_string(),
                search_color,
                255,
                search_surface,
            );
        }

        if self.inactive {
            // The field being typed in keeps its own colours.
            let keep = if editing {
                Some(field)
            } else {
                search_rect.filter(|_| search_editing)
            };
            tint_inactive_row(canvas, right, keep);
        }
    }
}

/// The address field's mark for the Gallery: a picture in front of a second one.
fn paint_gallery_mark(canvas: &mut Canvas, x: i32, y: i32) {
    const INK: u32 = 0xc8c8c8;
    const BEHIND: u32 = 0x8a8a8a;
    // Front picture, corners left open so they read as round.
    canvas.fill_rect(x + 2, y, 10, 1, INK);
    canvas.fill_rect(x + 2, y + 12, 10, 1, INK);
    canvas.fill_rect(x, y + 2, 1, 9, INK);
    canvas.fill_rect(x + 12, y + 2, 1, 9, INK);
    for (dx, dy) in [(1, 1), (11, 1), (1, 11), (11, 11)] {
        canvas.fill_rect(x + dx, y + dy, 1, 1, INK);
    }
    // Sun and mountain.
    canvas.fill_rect(x + 8, y + 3, 2, 2, INK);
    for step in 0..5 {
        canvas.fill_rect(x + 2 + step, y + 10 - step, 1, 1, INK);
        canvas.fill_rect(x + 6 + step, y + 6 + step, 1, 1, INK);
    }
    // The picture behind shows on the right and below.
    canvas.fill_rect(x + 15, y + 4, 1, 9, BEHIND);
    canvas.fill_rect(x + 5, y + 15, 8, 1, BEHIND);
    canvas.fill_rect(x + 14, y + 13, 1, 1, BEHIND);
    canvas.fill_rect(x + 13, y + 14, 1, 1, BEHIND);
}

/// The address field's mark for the network: a globe with a small screen in front. Coverage over
/// the field, measured from stock's icon (build 26300, dark, 100 %).
const NETWORK_ICON: [[u8; 16]; 16] = [
    [0, 0, 0, 0, 69, 122, 160, 191, 162, 128, 76, 0, 0, 0, 0, 0],
    [
        0, 0, 23, 140, 169, 179, 128, 19, 109, 191, 156, 150, 25, 0, 0, 0,
    ],
    [0, 23, 184, 97, 47, 169, 6, 0, 0, 150, 69, 79, 186, 25, 0, 0],
    [0, 140, 103, 0, 112, 82, 0, 0, 0, 56, 137, 0, 79, 150, 0, 0],
    [
        69, 197, 150, 150, 186, 160, 150, 150, 150, 153, 193, 150, 150, 191, 76, 0,
    ],
    [
        122, 82, 25, 25, 179, 25, 25, 25, 25, 25, 160, 47, 25, 69, 134, 0,
    ],
    [160, 35, 0, 25, 169, 0, 0, 0, 0, 0, 144, 50, 0, 13, 173, 0],
    [191, 4, 0, 29, 150, 0, 0, 0, 0, 0, 63, 25, 0, 0, 94, 0],
    [
        162, 31, 0, 25, 166, 0, 0, 10, 88, 100, 100, 100, 100, 100, 100, 56,
    ],
    [
        128, 79, 25, 29, 179, 25, 17, 88, 199, 199, 199, 199, 199, 199, 199, 193,
    ],
    [
        76, 197, 175, 175, 193, 179, 109, 100, 199, 199, 199, 199, 199, 199, 199, 199,
    ],
    [
        0, 150, 82, 0, 122, 73, 0, 100, 199, 199, 199, 199, 199, 199, 199, 199,
    ],
    [
        0, 25, 186, 73, 53, 160, 4, 100, 199, 199, 199, 199, 199, 199, 199, 199,
    ],
    [
        0, 0, 25, 150, 147, 179, 106, 60, 199, 199, 199, 199, 199, 199, 199, 175,
    ],
    [
        0, 0, 0, 0, 76, 134, 169, 60, 17, 25, 134, 199, 199, 47, 25, 6,
    ],
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 66, 199, 199, 199, 173, 4, 0],
];

fn paint_network_mark(canvas: &mut Canvas, (x0, y0): (i32, i32), behind: u32) {
    for (y, row) in (0..).zip(&NETWORK_ICON) {
        for (x, &coverage) in (0..).zip(row) {
            if coverage == 0 {
                continue;
            }
            let rgb = crate::hover::blend_rgb(behind, 0xffffff, f32::from(coverage) / 255.0);
            canvas.fill_rect(x0 + x, y0 + y, 1, 1, rgb);
        }
    }
}

/// True under the network namespace: Network itself and a server or share (`\\server\...`).
fn is_network(loc: &Location) -> bool {
    match loc {
        Location::Shell(id) | Location::Folder(id) => {
            let lower = id.to_ascii_lowercase();
            (lower.starts_with("\\\\") && !lower.starts_with("\\\\?\\"))
                || lower == "shell:networkplacesfolder"
                || lower.contains("f02c1a0d-be21-4350-88b0-7367fc96ef3c")
        }
        _ => false,
    }
}

/// True for Explorer's Start page (matches both `"shell:Home"` and its namespace GUID).
fn is_start(loc: &Location) -> bool {
    matches!(
        loc,
        Location::Shell(id)
            if id.eq_ignore_ascii_case("shell:Home")
                || crate::home_view::is_home_namespace_id(id)
    )
}

/// Move the navigation row to its inactive colour, except inside `keep` (given in reference
/// coordinates; `canvas.pixels_mut()` starts at reference `x = CONTENT_X`).
fn tint_inactive_row(canvas: &mut Canvas, right: i32, keep: Option<Rect>) {
    reforge_win::frame::flush();
    let width = canvas.width as usize;
    let take_w = (right - CONTENT_X).max(0) as usize;
    let rows = canvas
        .pixels_mut()
        .chunks_mut(width)
        .enumerate()
        .skip(NAV_ROW_TOP as usize)
        .take(NAV_ROW_H as usize);
    for (y, row) in rows {
        for (x, pixel) in row.iter_mut().enumerate().take(take_w) {
            let ref_x = x as i32 + CONTENT_X;
            if keep.is_some_and(|r| inside(&r, ref_x, y as i32)) {
                continue;
            }
            *pixel = crate::sel_dim::lift(
                *pixel,
                crate::sel_dim::ROW_ACTIVE,
                crate::sel_dim::ROW_INACTIVE,
            );
        }
    }
}

/// Stock's outline house in front of "Start", measured over `#383838` (coverage out of 255).
#[rustfmt::skip]
const HOME_ICON: [[u8; 14]; 15] = [
    [0, 0, 0, 0, 0, 9, 118, 122, 9, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 9, 154, 154, 154, 159, 18, 0, 0, 0, 0],
    [0, 0, 0, 18, 161, 144, 9, 9, 137, 169, 18, 0, 0, 0],
    [0, 0, 18, 169, 135, 3, 0, 0, 3, 135, 178, 31, 0, 0],
    [0, 31, 181, 135, 3, 0, 0, 0, 0, 3, 122, 181, 35, 0],
    [31, 181, 114, 3, 0, 0, 0, 0, 0, 0, 0, 111, 191, 41],
    [131, 118, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 118, 141],
    [174, 49, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 49, 174],
    [174, 49, 0, 0, 0, 0, 44, 44, 3, 0, 0, 0, 49, 174],
    [174, 49, 0, 0, 0, 155, 185, 185, 169, 3, 0, 0, 49, 174],
    [174, 49, 0, 0, 44, 185, 9, 9, 185, 47, 0, 0, 49, 174],
    [174, 49, 0, 0, 49, 174, 0, 0, 174, 49, 0, 0, 49, 174],
    [174, 49, 0, 0, 49, 174, 0, 0, 174, 49, 0, 0, 49, 174],
    [150, 100, 24, 24, 100, 155, 0, 0, 150, 100, 24, 24, 100, 155],
    [53, 178, 200, 200, 181, 62, 0, 0, 53, 178, 200, 200, 181, 62],
];

fn paint_home(canvas: &mut Canvas, (x0, y0): (i32, i32), behind: u32) {
    for (y, row) in (0..).zip(&HOME_ICON) {
        for (x, &coverage) in (0..).zip(row) {
            if coverage == 0 {
                continue;
            }
            let rgb = crate::hover::blend_rgb(behind, 0xffffff, f32::from(coverage) / 255.0);
            canvas.fill_rect(x0 + x, y0 + y, 1, 1, rgb);
        }
    }
}
