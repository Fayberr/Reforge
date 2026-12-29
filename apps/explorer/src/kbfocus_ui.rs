//! Keyboard focus outside the list, on the real window: gathers the controls, handles Tab, F6,
//! Alt, F10, the arrow keys, Enter, Space and Esc, draws stock's focus frames and says where the
//! focus is to UI Automation. The order and the arrow rules are `kbfocus` (tested on the host);
//! this file is only the connection to the window. A child of `window` so it can use the app's
//! private state.

use reforge_ui::Canvas;
use windows::Win32::{
    Foundation::HWND,
    UI::Input::KeyboardAndMouse::{
        VK_DOWN, VK_END, VK_ESCAPE, VK_F6, VK_F10, VK_HOME, VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT,
        VK_SPACE, VK_TAB, VK_UP,
    },
};

use super::{App, CONTENT_X, Rect, invalidate, on_click, search, start_edit, with_app};
use crate::{
    frame::{Button, STATUS_H},
    hover::CmdButton,
    kbfocus::{Arrow, NavKey, NavOutcome, Shape, Stop},
    nav::Location,
};

/// Where the keyboard focus is.
pub(crate) struct KbState {
    pub stop: Stop,
    /// The frame is shown: a key moved the focus last (a click hides it).
    pub shown: bool,
    /// The focused row of the navigation pane.
    pub nav_row: Option<usize>,
    /// The next click comes from here, not from the mouse.
    synthetic: bool,
    type_ahead: crate::selection_ui::TypeAhead,
    /// Alt went down alone and is waiting for its release.
    pub alt_alone: bool,
}

impl Default for KbState {
    fn default() -> Self {
        KbState {
            stop: Stop::List,
            shown: false,
            nav_row: None,
            synthetic: false,
            type_ahead: Default::default(),
            alt_alone: false,
        }
    }
}

impl KbState {
    /// A real mouse press: the focus goes back to the list (or where the click puts it).
    pub fn on_mouse(&mut self) {
        if std::mem::take(&mut self.synthetic) {
            return;
        }
        self.stop = Stop::List;
        self.shown = false;
        self.type_ahead.reset();
    }
}

/// A crumb of the address bar with the `>` behind it.
pub(crate) struct CrumbMember {
    pub name: String,
    pub label: Rect,
    pub chevron: Option<Rect>,
    pub ring: Rect,
}

/// The crumbs in order from the left, each with its `>`; the "..." counts as one.
pub(crate) fn crumb_members(app: &App) -> Vec<CrumbMember> {
    let hits = &app.frame.hits;
    let mut labels: Vec<(Rect, String)> = hits
        .crumbs
        .iter()
        .map(|(r, loc)| (*r, crumb_name(app, loc)))
        .collect();
    if let Some(r) = hits.overflow {
        labels.push((r, "Mehr".to_owned()));
    }
    labels.sort_by_key(|(r, _)| r.0);
    labels
        .into_iter()
        .map(|(label, name)| {
            let chevron = hits
                .chevrons
                .iter()
                .map(|(r, _)| *r)
                .filter(|r| r.0 >= label.0 && r.0 < label.2 + 24)
                .min_by_key(|r| r.0);
            let right = chevron.map_or(label.2, |c| c.2.max(label.2));
            CrumbMember {
                name,
                label,
                chevron,
                ring: (label.0, label.1, right, label.3),
            }
        })
        .collect()
}

fn crumb_name(app: &App, loc: &Location) -> String {
    match loc {
        Location::ThisPc => "Dieser PC".to_owned(),
        Location::Folder(path) => crate::tooltip::folder_display_name(path),
        _ => app.tabs[app.active].title.clone(),
    }
}

/// The enabled navigation buttons, left to right.
fn nav_buttons(app: &App) -> Vec<(Rect, Button)> {
    let history = &app.tabs[app.active].history;
    let mut v: Vec<(Rect, Button)> = app
        .frame
        .hits
        .buttons
        .iter()
        .filter(|(_, b)| match b {
            Button::Back => history.can_back(),
            Button::Forward => history.can_forward(),
            Button::Up => super::places::parent_location(app).is_some(),
            Button::Refresh => true,
        })
        .map(|(r, b)| (*r, *b))
        .collect();
    v.sort_by_key(|(r, _)| r.0);
    v
}

/// The enabled command bar buttons, left to right ("Details" is the last).
fn cmd_buttons(app: &App) -> Vec<(Rect, CmdButton)> {
    let mut v: Vec<(Rect, CmdButton)> = app
        .frame
        .hits
        .cmdbar_buttons
        .iter()
        .filter(|(_, b)| app.frame.cmdbar_state.is_enabled(*b))
        .map(|(r, b)| (*r, *b))
        .collect();
    v.sort_by_key(|(r, _)| r.0);
    v
}

fn details_columns(app: &App) -> usize {
    let view = app.view();
    if view.view_mode == crate::settings::ViewMode::Details
        && !view.use_this_pc_tiles()
        && !view.is_home()
        && view.this_pc.is_none()
    {
        view.visible_columns().len()
    } else {
        0
    }
}

pub(crate) fn shape(app: &App) -> Shape {
    let (right, _) = app.extent();
    let full = app.fullscreen.is_active();
    Shape {
        header_cols: details_columns(app),
        status_views: right > 400,
        checked_view: usize::from(app.view().view_mode == crate::settings::ViewMode::LargeIcons),
        tabs: if full { 0 } else { app.tabs.len() },
        active_tab: app.active,
        nav_buttons: if full { 0 } else { nav_buttons(app).len() },
        address: !full && app.frame.hits.address.2 > app.frame.hits.address.0,
        crumbs: if full { 0 } else { crumb_members(app).len() },
        search: !full && app.frame.hits.search.2 > app.frame.hits.search.0,
        cmds: if full { 0 } else { cmd_buttons(app).len() },
        nav_pane: app.frame.nav_visible,
    }
}

/// The rectangle of a stop in reference coordinates and how its frame looks.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Look {
    /// White band of 2 px with a dark line outside (buttons, tabs).
    Ring { radius: f32 },
    /// A line of 1 px in this colour.
    Line { color: u32, radius: f32 },
}

pub(crate) fn rect_of(app: &App, stop: Stop) -> Option<(Rect, Look)> {
    let ring = Look::Ring { radius: 4.0 };
    let (right, bottom) = app.extent();
    Some(match stop {
        Stop::List | Stop::Address | Stop::Search => return None,
        Stop::Header(i) => {
            let cols = app.view().visible_columns();
            let col = cols.get(i)?;
            (
                (
                    col.cell_left,
                    crate::chrome::NAV_TOP_Y + 1,
                    col.divider_x + 1,
                    crate::chrome::NAV_TOP_Y + 26,
                ),
                Look::Line {
                    color: 0xac_acac,
                    radius: 1.0,
                },
            )
        }
        Stop::StatusView(i) => {
            let x = right - 52 + 24 * i as i32;
            let top = bottom - STATUS_H + (STATUS_H - 24) / 2;
            (
                (x, top, x + 24, top + 24),
                Look::Line {
                    color: 0xc3_c3c3,
                    radius: 4.0,
                },
            )
        }
        Stop::Tab(i) => (
            app.frame.tabs.geometry.hit_rect(crate::tabs::Hit::Tab(i))?,
            Look::Ring { radius: 8.0 },
        ),
        Stop::TabClose(i) => (
            app.frame
                .tabs
                .geometry
                .hit_rect(crate::tabs::Hit::CloseTab(i))?,
            ring,
        ),
        Stop::TabAdd => (
            app.frame.tabs.geometry.hit_rect(crate::tabs::Hit::Add)?,
            ring,
        ),
        Stop::NavButton(i) => (nav_buttons(app).get(i)?.0, ring),
        Stop::Crumb(i) => (crumb_members(app).get(i)?.ring, ring),
        Stop::Cmd(i) => {
            // Measured on stock (command bar at its usual size): a labelled button's frame is 3 px
            // wider on the left and 4 px on the right than the hover box, an icon button's 1 px
            // each side, "..." 2 and 7; vertically 3 above and 5 below.
            let (r, b) = *cmd_buttons(app).get(i)?;
            let (dl, dr) = match b {
                CmdButton::Cut
                | CmdButton::Copy
                | CmdButton::Paste
                | CmdButton::Rename
                | CmdButton::Share
                | CmdButton::Delete => (1, 1),
                CmdButton::More => (2, 7),
                _ => (3, 4),
            };
            ((r.0 - dl, r.1 - 3, r.2 + dr, r.3 + 5), ring)
        }
        Stop::NavPane => {
            let row = app.kb.nav_row?;
            let rect = app.frame.nav_row_rect(row, bottom - STATUS_H)?;
            (
                (rect.0, rect.1, rect.2 + 1, rect.3),
                Look::Line {
                    color: 0xc3_c3c3,
                    radius: 1.0,
                },
            )
        }
    })
}

/// What `paint` draws over the finished window.
pub(crate) struct Overlay {
    rect: Rect,
    look: Look,
    /// The row of the navigation pane the frame sits on is the open folder's.
    fill: Option<u32>,
}

pub(crate) fn overlay(app: &App) -> Option<Overlay> {
    if !app.kb.shown || app.kb.stop == Stop::List || app.edit.is_some() {
        return None;
    }
    let (rect, look) = rect_of(app, app.kb.stop)?;
    let fill = (app.kb.stop == Stop::NavPane
        && app
            .frame
            .nav_find_target_row(app.tabs[app.active].nav_mark.as_ref())
            == app.kb.nav_row)
        .then_some(0x50_5050);
    Some(Overlay { rect, look, fill })
}

impl Overlay {
    /// Does the frame (with its outer line) touch the dirty rectangle?
    pub fn intersects(&self, d: (i32, i32, i32, i32)) -> bool {
        let r = self.rect;
        r.0 - 1 < d.2 && r.2 + 1 > d.0 && r.1 - 1 < d.3 && r.3 + 1 > d.1
    }

    pub fn draw(&self, canvas: &mut Canvas) {
        let (x0, y0, x1, y1) = self.rect;
        if let Some(color) = self.fill {
            canvas.fill_rect(x0 + 1, y0 + 1, x1 - x0 - 2, y1 - y0 - 2, color);
        }
        match self.look {
            Look::Ring { radius } => reforge_kit::focus_ring::draw(canvas, self.rect, radius, true),
            Look::Line { color, radius } => {
                for (x, y, a) in reforge_kit::focus_ring::coverage(x1 - x0, y1 - y0, radius, 1.0) {
                    canvas.blend_pixel(x0 + x, y0 + y, color, a);
                }
            }
        }
    }
}

/// Move the focus to `stop`: show the frame and its tooltip, and keep the dim list selection in
/// step. The address and search boxes take real focus instead of a frame.
fn goto(hwnd: HWND, stop: Stop) {
    let mut edit = None;
    with_app(|app| {
        app.kb.stop = stop;
        app.kb.shown = true;
        app.kb.type_ahead.reset();
        app.list_focus = stop == Stop::List;
        match stop {
            Stop::Address | Stop::Search => {
                app.kb.stop = Stop::List;
                app.kb.shown = false;
                edit = Some(stop);
            }
            Stop::NavPane => {
                let rows = app.frame.nav_rows();
                let marked = app
                    .frame
                    .nav_find_target_row(app.tabs[app.active].nav_mark.as_ref());
                let row = app
                    .kb
                    .nav_row
                    .filter(|&r| r < rows.len())
                    .or(marked)
                    .or_else(|| crate::kbfocus::nav_first(&rows));
                app.kb.nav_row = row;
                if let Some(row) = row {
                    app.frame.nav_ensure_visible(row, app.extent().1 - STATUS_H);
                }
            }
            _ => {}
        }
        // The focused control shows its tooltip (stock does too); it appears after the usual delay.
        if let Some((r, _)) = rect_of(app, app.kb.stop).filter(|_| app.kb.stop != Stop::List) {
            let (cx, cy) = ((r.0 + r.2) / 2, (r.1 + r.3) / 2);
            crate::tooltip::ItemTooltip::hover(hwnd, app, cx, cy);
        } else {
            app.tooltip.dismiss(hwnd);
        }
    });
    match edit {
        Some(Stop::Address) => start_edit(hwnd),
        Some(_) => search::start_edit(hwnd),
        None => {}
    }
    invalidate(hwnd);
}

/// Press the focused control: a click in its middle, through the window's own mouse handling.
fn press(hwnd: HWND, stop: Stop) {
    let target = with_app(|app| {
        let (r, _) = rect_of(app, stop)?;
        let (mut x, y) = ((r.0 + r.2) / 2, (r.1 + r.3) / 2);
        match stop {
            Stop::Header(_) => x = r.0 + 24,
            Stop::NavPane => x = r.0 + 100,
            Stop::Crumb(i) => {
                let m = crumb_members(app);
                let m = m.get(i)?;
                x = (m.label.0 + m.label.2) / 2;
            }
            _ => {}
        }
        app.kb.synthetic = true;
        Some((x, y))
    })
    .flatten();
    if let Some((x, y)) = target {
        on_click(hwnd, x - CONTENT_X, y, false);
        with_app(|app| app.kb.synthetic = false);
    }
}

/// Down on a crumb opens the menu of its `>`.
fn press_chevron(hwnd: HWND, i: usize) {
    let target = with_app(|app| {
        let m = crumb_members(app);
        let c = m.get(i)?.chevron?;
        app.kb.synthetic = true;
        Some(((c.0 + c.2) / 2, (c.1 + c.3) / 2))
    })
    .flatten();
    if let Some((x, y)) = target {
        on_click(hwnd, x - CONTENT_X, y, false);
        with_app(|app| app.kb.synthetic = false);
    }
}

fn nav_key_for(vk: u16) -> Option<NavKey> {
    Some(match vk {
        x if x == VK_UP.0 => NavKey::Up,
        x if x == VK_DOWN.0 => NavKey::Down,
        x if x == VK_LEFT.0 => NavKey::Left,
        x if x == VK_RIGHT.0 => NavKey::Right,
        x if x == VK_HOME.0 => NavKey::Home,
        x if x == VK_END.0 => NavKey::End,
        x if x == VK_RETURN.0 => NavKey::Enter,
        _ => return None,
    })
}

/// A key in the navigation pane. Returns true when handled.
fn nav_pane_key(hwnd: HWND, key: NavKey) -> bool {
    enum Do {
        Move(usize),
        Toggle(u64),
        Open,
        Nothing,
    }
    let todo = with_app(|app| {
        let rows = app.frame.nav_rows();
        let at = app.kb.nav_row.unwrap_or(0);
        match crate::kbfocus::nav_key(&rows, at, key) {
            NavOutcome::Focus(i) => Do::Move(i),
            NavOutcome::Toggle(id) => Do::Toggle(id),
            NavOutcome::Open(_) => Do::Open,
            NavOutcome::Nothing => Do::Nothing,
        }
    })
    .unwrap_or(Do::Nothing);
    match todo {
        Do::Move(i) => {
            with_app(|app| {
                app.kb.nav_row = Some(i);
                app.kb.shown = true;
                app.frame.nav_ensure_visible(i, app.extent().1 - STATUS_H);
            });
            invalidate(hwnd);
        }
        Do::Toggle(id) => {
            with_app(|app| app.frame.toggle_nav_node(id));
            invalidate(hwnd);
        }
        Do::Open => press(hwnd, Stop::NavPane),
        Do::Nothing => {}
    }
    true
}

/// A typed character in the navigation pane: jump to the next row whose name starts with what was
/// typed. Returns true when the focus is in the pane (the list must not take the letter).
pub(crate) fn on_char(hwnd: HWND, ch: char) -> bool {
    let moved = with_app(|app| {
        if app.kb.stop == Stop::List || !app.kb.shown {
            return None;
        }
        if app.kb.stop != Stop::NavPane {
            return Some(false);
        }
        let rows = app.frame.nav_rows();
        let at = app.kb.nav_row;
        let now = std::time::Instant::now();
        let hit = app.kb.type_ahead.push_char(ch, now, rows.len(), at, |i| {
            crate::kbfocus::nav_label(&rows, i)
        });
        if let Some(i) = hit {
            app.kb.nav_row = Some(i);
            app.frame.nav_ensure_visible(i, app.extent().1 - STATUS_H);
        }
        Some(hit.is_some())
    })
    .flatten();
    if moved == Some(true) {
        invalidate(hwnd);
    }
    moved.is_some()
}

/// Alt pressed or released on its own. Press arms, release (with no other key between) moves the
/// focus to the first command bar button like F10.
pub(crate) fn alt_event(hwnd: HWND, down: bool) -> bool {
    let go = with_app(|app| {
        if down {
            app.kb.alt_alone = app.edit.is_none() && app.search_ui.edit.is_none();
            false
        } else {
            std::mem::take(&mut app.kb.alt_alone)
        }
    })
    .unwrap_or(false);
    if go {
        let first = with_app(|app| shape(app).menu_bar()).flatten();
        if let Some(stop) = first {
            goto(hwnd, stop);
            return true;
        }
    }
    false
}

/// Handle a key before the list sees it. Returns true when it was used.
pub(crate) fn key(hwnd: HWND, vk: u16, alt: bool, ctrl: bool, shift: bool) -> bool {
    // Any other key cancels "Alt alone".
    with_app(|app| {
        if vk != VK_MENU.0 {
            app.kb.alt_alone = false;
        }
    });
    let Some((stop, editing)) = with_app(|app| {
        (
            app.kb.stop,
            app.edit.is_some() || app.search_ui.edit.is_some() || super::filework::editing(),
        )
    }) else {
        return false;
    };
    if editing || alt || ctrl {
        return false;
    }
    // With the focus in the list only these keys leave it. Every other key (each arrow press in
    // an ordinary folder) must not pay for gathering the controls.
    if stop == Stop::List && !matches!(vk, x if x == VK_TAB.0 || x == VK_F6.0 || x == VK_F10.0) {
        return false;
    }
    let Some(shape) = with_app(|app| shape(app)) else {
        return false;
    };
    if vk == VK_TAB.0 {
        let next = shape.tab(stop, shift);
        if next == Stop::List {
            with_app(super::focus_first_if_none);
        }
        goto(hwnd, next);
        return true;
    }
    if vk == VK_F6.0 {
        let next = shape.f6(stop, shift);
        if next == Stop::List {
            with_app(super::focus_first_if_none);
        }
        goto(hwnd, next);
        return true;
    }
    if vk == VK_F10.0 && !shift {
        if let Some(first) = shape.menu_bar() {
            goto(hwnd, first);
        }
        return true;
    }
    if stop == Stop::List {
        return false;
    }
    if vk == VK_ESCAPE.0 {
        goto(hwnd, Stop::List);
        with_app(|app| app.kb.shown = false);
        invalidate(hwnd);
        return true;
    }
    if stop == Stop::NavPane
        && let Some(k) = nav_key_for(vk)
    {
        return nav_pane_key(hwnd, k);
    }
    let arrow = match vk {
        x if x == VK_LEFT.0 => Some(Arrow::Left),
        x if x == VK_RIGHT.0 => Some(Arrow::Right),
        x if x == VK_UP.0 => Some(Arrow::Up),
        x if x == VK_DOWN.0 => Some(Arrow::Down),
        _ => None,
    };
    if let Some(a) = arrow {
        if let Some(next) = shape.arrow(stop, a) {
            goto(hwnd, next);
        } else if a == Arrow::Down {
            // Down opens what a button or crumb opens.
            match stop {
                Stop::Crumb(i) => press_chevron(hwnd, i),
                Stop::Cmd(_) => press(hwnd, stop),
                _ => {}
            }
        }
        return true;
    }
    if vk == VK_RETURN.0 || vk == VK_SPACE.0 {
        press(hwnd, stop);
        return true;
    }
    // A key that is not for this control must not reach the list behind it (Delete would remove
    // the selected files). The few that mean the same everywhere still pass.
    !matches!(vk, 0x72..=0x74 | 0x7a)
}

/// The navigation button behind the `i`-th enabled one.
pub(crate) fn nav_button_at(app: &App, i: usize) -> Option<Button> {
    nav_buttons(app).get(i).map(|(_, b)| *b)
}

/// The command bar button behind the `i`-th enabled one.
pub(crate) fn cmd_button_at(app: &App, i: usize) -> Option<CmdButton> {
    cmd_buttons(app).get(i).map(|(_, b)| *b)
}
