//! The interactive Explorer window: one Win32 window showing one memory bitmap.
//!
//! The canvas origin is set so everything keeps its reference coordinates: client (0, 0) is the
//! reference window's content at x 8, y 0, including the custom tab strip.

use std::cell::RefCell;

use reforge_ui::Canvas;
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{
            ANTIALIASED_QUALITY, BeginPaint, CLIP_DEFAULT_PRECIS, ClientToScreen, CreateFontW,
            CreateSolidBrush, DEFAULT_CHARSET, DEFAULT_PITCH, EndPaint, FW_NORMAL, HBRUSH, HDC,
            InvalidateRect, OUT_DEFAULT_PRECIS, PAINTSTRUCT, RDW_INVALIDATE, RDW_UPDATENOW,
            RedrawWindow, ScreenToClient, SetBkColor, SetTextColor, UpdateWindow,
        },
        System::{
            Diagnostics::Debug::MessageBeep,
            LibraryLoader::GetModuleHandleW,
            Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
        },
        UI::{
            Controls::WM_MOUSELEAVE,
            Input::KeyboardAndMouse::{
                GetKeyState, SetFocus, VK_BACK, VK_CONTROL, VK_DOWN, VK_END, VK_ESCAPE, VK_F3,
                VK_F4, VK_F5, VK_F10, VK_F11, VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR,
                VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_UP,
            },
            Shell::{DefSubclassProc, SetWindowSubclass, ShellExecuteW},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

use crate::{
    commandbar::{self, CmdButton, CommandBarState, SortChoice},
    filework,
    frame::{Button, CONTENT_X, Frame, Rect, STATUS_H},
    nav::{self, History, Location},
    parity, polish,
    search::{self, SearchUi},
    tabs::{Hit as TabHit, Label, Tab},
    view::{Layout, ListView, Open},
};

#[path = "dnd.rs"]
mod dnd;
pub(crate) use dnd::{UiLifetime, selftest as dnd_selftest};

#[path = "shell_places.rs"]
pub(crate) mod places;

#[path = "hosted_view.rs"]
pub(crate) mod hosted_view;

#[path = "kbfocus_ui.rs"]
pub(crate) mod kbui;

#[path = "address_list_ui.rs"]
mod addrui;

type R<T> = Result<T, Box<dyn std::error::Error>>;

/// Posted by the address edit control when Enter or Escape is pressed or focus is lost.
const WM_APP_COMMIT: u32 = WM_APP + 1;
const WM_APP_CANCEL: u32 = WM_APP + 2;
/// Posted by the icon thread when real icons have arrived.
const WM_APP_ICONS: u32 = WM_APP + 3;
/// Posted by the settings thread when async settings loading finishes.
const WM_APP_SETTINGS: u32 = WM_APP + 8;
/// Restore saved locations only after the first frame has been presented.
const WM_APP_RESTORE_TABS: u32 = WM_APP + 9;
/// Posted by thumbnail workers when visible thumbnails arrive (repaints only the list pane).
const WM_APP_THUMBS: u32 = WM_APP + 10;
/// The window became the foreground window, perhaps without a `WM_ACTIVATE`.
const WM_APP_FOREGROUND: u32 = WM_APP + 40;
/// Up or Down was pressed in the address field (`wParam` is the key), and a row of the drop-down
/// was clicked (`wParam` is the row).
const WM_APP_ADDR_KEY: u32 = WM_APP + 41;
const WM_APP_ADDR_PICK: u32 = WM_APP + 42;
/// The folders for the address drop-down have been read in the background.
const WM_APP_ADDR_FOLDERS: u32 = WM_APP + 43;
/// Column header filter popup toggled a bucket (`wParam == 0`) or closed (`wParam == 1`).
const WM_APP_COL_FILTER: u32 = WM_APP + 44;

/// The window the icon thread should notify (an HWND as an integer, 0 until the window exists).
static ICON_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static SETTINGS_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

fn settings_notifier() -> std::sync::Arc<dyn Fn() + Send + Sync> {
    std::sync::Arc::new(|| {
        let h = SETTINGS_HWND.load(std::sync::atomic::Ordering::SeqCst);
        if h != 0 {
            // SAFETY: posting a message to our own window handle from the settings loader thread.
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(h as *mut _)),
                    WM_APP_SETTINGS,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        }
    })
}

/// What the icon thread calls when real icons have arrived: wake the window, if it exists yet.
pub(crate) fn icon_notifier() -> std::sync::Arc<dyn Fn() + Send + Sync> {
    std::sync::Arc::new(|| {
        let h = ICON_HWND.load(std::sync::atomic::Ordering::SeqCst);
        if h != 0 {
            // SAFETY: posting a message to a window handle from another thread is allowed; if the
            // window is gone the call just fails.
            let _ = unsafe {
                PostMessageW(Some(HWND(h as *mut _)), WM_APP_ICONS, WPARAM(0), LPARAM(0))
            };
        }
    })
}

/// What thumbnail workers call when visible thumbnails arrive: invalidate only the list pane.
pub(crate) fn thumb_notifier() -> std::sync::Arc<dyn Fn() + Send + Sync> {
    std::sync::Arc::new(|| {
        let h = ICON_HWND.load(std::sync::atomic::Ordering::SeqCst);
        if h != 0 {
            // SAFETY: posting a message to our own window handle from a worker thread is allowed;
            // if the window is gone the call just fails.
            let _ = unsafe {
                PostMessageW(Some(HWND(h as *mut _)), WM_APP_THUMBS, WPARAM(0), LPARAM(0))
            };
        }
    })
}

/// Tell the icon thread which window to wake, and wake it once for anything that already arrived.
fn icons_window_ready(hwnd: HWND) {
    ICON_HWND.store(hwnd.0 as isize, std::sync::atomic::Ordering::SeqCst);
    // SAFETY: as above.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_ICONS, WPARAM(0), LPARAM(0)) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SplitterDrag {
    Nav,
    Preview,
}

pub(crate) struct App {
    pub(crate) tab_drag: crate::tabs::TabDrag,
    pub(crate) tooltip: crate::tooltip::ItemTooltip,
    pub(crate) right_pane: crate::details_pane::RightPaneMode,
    details: Option<crate::details_pane::DetailsPane>,
    pub(crate) tabs: Vec<Tab>,
    pub(crate) thumbnails: Option<std::sync::Arc<reforge_shell::thumbnails::ThumbnailService>>,
    pub(crate) active: usize,
    pub(crate) closed_tabs: polish::ClosedTabs,
    pub(crate) frame: Frame,
    canvas: Canvas,
    pub(crate) layout: Layout,
    /// The native edit control over the address field while the address is being typed.
    pub(crate) edit: Option<HWND>,
    /// Background brush for the edit control.
    edit_brush: HBRUSH,
    /// The address field is darker while typing than the other edit boxes.
    address_brush: HBRUSH,
    pub(crate) search_ui: SearchUi,
    /// Client size, used to size the frame.
    client: (i32, i32),
    /// Watches the open folder so changes made elsewhere show up.
    watch: Option<reforge_shell::watch::FolderWatch>,
    /// Folder path already known to be deleted/missing so the watch timer stops retrying it.
    watch_missing_dir: Option<String>,
    hovered_cmd: Option<CmdButton>,
    active_cmd_menu: Option<CmdButton>,
    clipboard_has_files: bool,
    /// The window is the active one (set by `WM_ACTIVATE`).
    window_active: bool,
    /// The list has the keyboard focus: a click in the list sets it, a click in the navigation
    /// pane, the address box or the search box clears it.
    list_focus: bool,
    /// Keyboard focus on the controls outside the list (Tab, F6, Alt, F10).
    pub(crate) kb: kbui::KbState,
    mouse_tracked: bool,
    nc_mouse_tracked: bool,
    pub(crate) hover: crate::hover::HoverEngine,
    hover_timer_active: bool,
    hover_last_tick: Option<std::time::Instant>,
    canvas_valid: bool,
    paint_count: u64,
    last_paint_total_ms: f64,
    last_paint_was_partial: bool,
    header_drag: crate::columns::HeaderDrag,
    rubber_band: crate::selection_ui::RubberBand,
    rubber_timer_active: bool,
    type_ahead: crate::selection_ui::TypeAhead,
    settings_loader: Option<crate::settings::SettingsLoader>,
    settings_saver: Option<crate::settings::SettingsSaver>,
    restore_saved_tabs: bool,
    restore_locations: Vec<(usize, Location)>,
    applied_locations: Vec<Location>,
    pub(crate) settings_state: crate::settings::Settings,
    pub(crate) explorer_preferences: reforge_win::explorer_prefs::ExplorerPreferences,
    pub(crate) nav_width: i32,
    pub(crate) preview_open: bool,
    /// The preview pane was used last (it decides the command bar's right button).
    pub(crate) preview_used: bool,
    pub(crate) preview_width: i32,
    pub(crate) preview: Option<crate::preview::win::PreviewPane>,
    pub(crate) scrollbars: crate::scrollbar::ScrollBarsState,
    splitter_drag: Option<SplitterDrag>,
    pub(crate) fullscreen: crate::fullscreen::FullscreenState,
}

impl App {
    fn present(&mut self, hdc: HDC) {
        hosted_view::exclude_cover(hdc);
        self.canvas.set_origin(0, 0);
        self.canvas.present(hdc);
        self.canvas
            .set_origin(-CONTENT_X, -self.fullscreen.top_shift());
    }

    fn present_rect(&mut self, hdc: HDC, rc: RECT) {
        hosted_view::exclude_cover(hdc);
        self.canvas.set_origin(0, 0);
        self.canvas
            .present_rect(hdc, rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top);
        self.canvas
            .set_origin(-CONTENT_X, -self.fullscreen.top_shift());
    }

    /// O(1) hit-test of every hoverable element in reference coordinates.
    pub(crate) fn resolve_hover(
        &self,
        rx: i32,
        ry: i32,
        nonclient: bool,
    ) -> Option<(crate::hover::HoverTarget, crate::hover::DirtyRect)> {
        use crate::hover::HoverTarget;
        if self.fullscreen.is_active() && (nonclient || ry < crate::view::HEADER_LINE_Y) {
            return None;
        }
        if nonclient {
            let hit = self.frame.tabs.geometry.hit(rx, ry)?;
            let target = HoverTarget::Tab(hit);
            if !target.is_nonclient() {
                return None;
            }
            let rect = self.frame.tabs.geometry.hit_rect(hit)?;
            return Some((target, rect));
        }

        // 1. Tab strip (client tabs, tab close button, '+' add tab).
        if (0..crate::tabs::HEIGHT).contains(&ry) {
            let hit = self.frame.tabs.geometry.hit(rx, ry)?;
            if hit == TabHit::Tab(self.active) {
                return None;
            }
            let rect = self.frame.tabs.geometry.hit_rect(hit)?;
            return Some((HoverTarget::Tab(hit), rect));
        }

        // 2. Navigation row (buttons, breadcrumbs, address field, search field).
        if (crate::frame::NAV_ROW_TOP..crate::frame::NAV_ROW_TOP + 48).contains(&ry) {
            if let Some((btn, rect)) = self.frame.hits.button_hit_at(rx, ry) {
                let enabled = match btn {
                    Button::Back => self.tabs[self.active].history.can_back(),
                    Button::Forward => self.tabs[self.active].history.can_forward(),
                    Button::Up => places::parent_location(self).is_some(),
                    Button::Refresh => true,
                };
                return enabled.then_some((HoverTarget::NavButton(btn), rect));
            }
            if self.edit.is_none() {
                // A crumb and its `>` light up as one button: repaint the whole field for both.
                if let Some((idx, _)) = self.frame.hits.crumb_hit_at(rx, ry) {
                    return Some((HoverTarget::Crumb(idx), self.frame.hits.address));
                }
                if let Some((idx, _)) = self.frame.hits.chevron_hit_at(rx, ry) {
                    return Some((HoverTarget::CrumbChevron(idx), self.frame.hits.address));
                }
                if self.frame.hits.in_overflow(rx, ry)
                    && let Some(rect) = self.frame.hits.overflow
                {
                    return Some((HoverTarget::CrumbOverflow, rect));
                }
                if self.frame.hits.in_address(rx, ry) {
                    return Some((HoverTarget::AddressField, self.frame.hits.address));
                }
            }
            if self.search_ui.edit.is_none() && self.frame.hits.in_search(rx, ry) {
                return Some((HoverTarget::SearchField, self.frame.hits.search));
            }
            return None;
        }

        // 3. Command bar (enabled buttons only).
        if (commandbar::BAR_TOP..commandbar::BAR_BOTTOM).contains(&ry) {
            let btn = self.frame.hits.cmdbar_at(rx, ry)?;
            if !self.cmdbar_state().is_enabled(btn) {
                return None;
            }
            // The fill reaches a column past the hit box and two rows below it, so a hover
            // repaint has to as well.
            let rect = self.frame.hits.cmdbar_rect(btn)?;
            return Some((
                HoverTarget::CmdButton(btn),
                (rect.0, rect.1, rect.2 + 1, rect.3 + 2),
            ));
        }

        let (right, bottom) = self.extent();
        let status_top = bottom - self.status_h();

        // 4. Status bar view toggle buttons.
        if ry >= status_top && !self.frame.status_hidden {
            if self.view().is_page() {
                return None;
            }
            let (idx, rect) = Frame::status_view_hit(right, bottom, rx, ry)?;
            return Some((HoverTarget::StatusViewBtn(idx), rect));
        }

        // Ignore pane splitters.
        if self.splitter_at(rx, ry).is_some() {
            return None;
        }

        // 5. Navigation pane rows.
        if rx >= CONTENT_X && rx < self.frame.nav_right {
            let (idx, rect) = self.frame.nav_row_at(rx, ry, status_top)?;
            return Some((HoverTarget::NavRow(idx), rect));
        }

        // 6. List pane (Details rows, column headers, and non-Details view cells).
        let layout = self.layout;
        if rx >= layout.left && rx < layout.right && ry >= crate::view::HEADER_LINE_Y {
            // Skip hover when cursor is over active list scrollbars.
            let (v_sb, h_sb) = self.view().scrollbar_geoms(layout, &self.scrollbars);
            if v_sb.is_some_and(|g| {
                crate::scrollbar::hit_test(&g, rx, ry) != crate::scrollbar::HitPart::None
            }) || h_sb.is_some_and(|g| {
                crate::scrollbar::hit_test(&g, rx, ry) != crate::scrollbar::HitPart::None
            }) {
                return None;
            }
            return self.view().hover_at(rx, ry, layout);
        }

        None
    }

    /// Right edge and bottom edge of the window contents in reference coordinates.
    pub(crate) fn extent(&self) -> (i32, i32) {
        (
            CONTENT_X + self.client.0,
            self.client.1 + self.fullscreen.top_shift(),
        )
    }

    /// The list of the active tab.
    pub(crate) fn view(&self) -> &ListView {
        &self.tabs[self.active].view
    }

    /// The list of the active tab, mutable.
    pub(crate) fn view_mut(&mut self) -> &mut ListView {
        &mut self.tabs[self.active].view
    }

    /// The selected items when every one of them is a file on a file system.
    /// The one selected `.zip` file of a normal folder: stock then offers "Alle extrahieren"
    /// on its command bar, in the slot it uses inside an archive.
    pub(crate) fn selected_zip(&self) -> Option<std::path::PathBuf> {
        if self.view().namespace.is_some() {
            return None;
        }
        let files = self.selected_files()?;
        match files.as_slice() {
            [only]
                if only
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("zip")) =>
            {
                Some(only.clone())
            }
            _ => None,
        }
    }

    fn selected_files(&self) -> Option<Vec<std::path::PathBuf>> {
        let view = self.view();
        if view.this_pc.is_some() || view.selection.rows.is_empty() {
            return None;
        }
        let mut files = Vec::with_capacity(view.selection.rows.len());
        for &row in view.selection.rows.iter() {
            if view.listing.entry(row).is_dir() {
                return None;
            }
            let path = match &view.namespace {
                Some(namespace) => {
                    std::path::PathBuf::from(namespace.row(row).filesystem.as_ref()?)
                }
                None => std::path::PathBuf::from(view.full_path(row)),
            };
            files.push(path);
        }
        Some(files)
    }

    /// Selected items are drawn dim while the list does not have the keyboard focus.
    fn list_dim(&self) -> bool {
        !self.window_active
            || self.frame.tabs.inactive
            || !self.list_focus
            || self.edit.is_some()
            || self.search_ui.edit.is_some()
    }

    fn wallpaper_path(&self) -> Option<std::path::PathBuf> {
        let view = self.view();
        if view.selection.rows.len() != 1 {
            return None;
        }
        let row = *view.selection.rows.first()?;
        let entry = view.listing.entry(row);
        if entry.is_dir() || !commandbar::is_wallpaper_image(&view.listing.name(row)) {
            return None;
        }
        if let Some(namespace) = &view.namespace {
            return namespace
                .row(row)
                .filesystem
                .as_ref()
                .map(std::path::PathBuf::from);
        }
        Some(view.full_path(row).into())
    }

    pub(crate) fn toggle_right_pane(&mut self, requested: crate::details_pane::RightPaneMode) {
        use crate::details_pane::RightPaneMode;
        let was_preview = self.right_pane == RightPaneMode::Preview || self.preview_open;
        self.right_pane = self.right_pane.toggle(requested);
        match self.right_pane {
            RightPaneMode::Details => self.preview_used = false,
            RightPaneMode::Preview => self.preview_used = true,
            RightPaneMode::None => self.preview_used = was_preview,
        }
        self.preview_open = self.right_pane == RightPaneMode::Preview;
        if !self.preview_open
            && let Some(pane) = &mut self.preview
        {
            pane.cancel();
        }
        if self.right_pane != RightPaneMode::Details
            && let Some(pane) = &mut self.details
        {
            pane.cancel();
        }
        self.recompute_layout();
        if self.preview_open {
            self.sync_preview();
        }
    }

    /// Whether a selection marquee is being dragged (`--views-selftest`).
    pub(crate) fn rubber_band_dragging(&self) -> bool {
        self.rubber_band.is_dragging()
    }

    pub(crate) fn cmdbar_state(&self) -> CommandBarState {
        let files = self.selected_files();
        let mut state = CommandBarState {
            shell_capabilities: None,
            is_this_pc: self.view().this_pc.is_some(),
            is_home: self.view().is_home(),
            is_bin: self.view().is_recycle_bin(),
            bin_has_items: self.view().is_recycle_bin() && !self.view().listing.is_empty(),
            is_gallery: self.view().is_gallery(),
            is_search: self.view().search.is_some(),
            searching: self.view().search.is_some(),
            in_archive: places::in_archive(self),
            zip_selected: self.selected_zip().is_some(),
            selection_count: self.view().selection.rows.len(),
            files_only: files.is_some(),
            wallpaper: self.wallpaper_path().is_some(),
            rotatable: files.as_ref().is_some_and(|files| {
                files.iter().all(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(commandbar::is_rotatable_image)
                })
            }),
            has_clipboard_files: self.clipboard_has_files,
            sort: self.view().sort,
            view_mode: self.view().view_mode,
            hovered: self.hovered_cmd,
            active_menu: self.active_cmd_menu,
            preview_open: self.preview_open,
            preview_used: self.preview_used || self.preview_open,
        };
        places::command_state(self, &mut state);
        state
    }

    pub(crate) fn recompute_layout(&mut self) {
        let (right, bottom) = self.extent();
        let max_nav =
            crate::chrome::NAV_WIDTH_MAX.min((right - 220).max(crate::chrome::NAV_WIDTH_MIN));
        let nav_visible = self.nav_wanted();
        // Without the navigation pane the list starts at the window's inner left edge.
        let nav_right = if nav_visible {
            self.nav_width.clamp(crate::chrome::NAV_WIDTH_MIN, max_nav)
        } else {
            CONTENT_X
        };
        let prefs = crate::polish::visibility(&self.settings_state, self.explorer_preferences);
        crate::density::set_compact(prefs.compact);
        crate::density::set_checkboxes(prefs.checkboxes);
        self.frame.nav_visible = nav_visible;
        self.frame.status_hidden = self.status_h() == 0;
        self.frame.hide_top_chrome = self.fullscreen.is_active();
        self.frame.nav_right = nav_right;
        let list_right = if self.right_pane != crate::details_pane::RightPaneMode::None {
            right - crate::preview::clamp_width(self.preview_width, right, nav_right)
        } else {
            right
        };
        self.layout = Layout {
            left: nav_right,
            right: list_right,
            bottom: bottom - self.status_h(),
        };
        let layout = self.layout;
        self.tabs[self.active].view.clamp_scroll(layout);
    }

    fn splitter_at(&self, rx: i32, ry: i32) -> Option<SplitterDrag> {
        if !(crate::chrome::NAV_TOP_Y + 1..self.layout.bottom).contains(&ry) {
            return None;
        }
        let nr = self.frame.nav_right;
        if self.frame.nav_visible && (nr - 5..=nr + 1).contains(&rx) {
            return Some(SplitterDrag::Nav);
        }
        if self.right_pane != crate::details_pane::RightPaneMode::None
            && (self.layout.right - 1..=self.layout.right + 5).contains(&rx)
        {
            return Some(SplitterDrag::Preview);
        }
        None
    }

    pub(crate) fn sync_preview(&mut self) {
        if !self.preview_open {
            return;
        }
        let (right, _) = self.extent();
        let pw = (right - self.layout.right).max(crate::preview::MIN_WIDTH);
        let tab = &mut self.tabs[self.active];
        let target = tab.view.preview_target(tab.title.clone());
        let pane = self
            .preview
            .get_or_insert_with(|| crate::preview::win::PreviewPane::new(icon_notifier()));
        pane.sync(target, pw, self.layout.bottom - crate::view::HEADER_LINE_Y);
    }
}

fn toggle_preview(hwnd: HWND) {
    with_app(|app| {
        app.toggle_right_pane(crate::details_pane::RightPaneMode::Preview);
        save_settings_async(hwnd, app);
    });
    invalidate(hwnd);
}

fn toggle_fullscreen(hwnd: HWND) {
    close_edit(hwnd);
    search::close_edit(hwnd);
    filework::finish_rename(false);
    clear_hover(hwnd);
    enum Action {
        Enter { style: u32, ex_style: u32 },
        Exit(crate::fullscreen::SavedWindow),
        None,
    }
    let already_active = with_app(|app| app.fullscreen.is_active()).unwrap_or(false);
    let action = if already_active {
        with_app(|app| {
            app.tab_drag = Default::default();
            app.tooltip.dismiss(hwnd);
            app.fullscreen.end().map_or(Action::None, Action::Exit)
        })
        .unwrap_or(Action::None)
    } else {
        let snap = crate::fullscreen::snapshot(hwnd);
        with_app(|app| {
            app.tab_drag = Default::default();
            app.tooltip.dismiss(hwnd);
            if app.fullscreen.begin_with_normal(
                snap.style,
                snap.ex_style,
                snap.maximized,
                snap.rect,
                snap.normal_rect,
            ) {
                Action::Enter {
                    style: snap.style,
                    ex_style: snap.ex_style,
                }
            } else {
                Action::None
            }
        })
        .unwrap_or(Action::None)
    };
    if !reforge_kit::diagnostic::is_diagnostic() {
        match action {
            Action::Enter { style, ex_style } => {
                crate::fullscreen::apply_enter(hwnd, style, ex_style);
            }
            Action::Exit(saved) => {
                crate::fullscreen::apply_exit(hwnd, saved);
            }
            Action::None => {}
        }
    }
    with_app(|app| {
        let dy = app.fullscreen.top_shift();
        app.canvas.set_origin(-CONTENT_X, -dy);
        app.frame.hide_top_chrome = app.fullscreen.is_active();
        app.canvas_valid = false;
        app.recompute_layout();
    });
    invalidate(hwnd);
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// Milliseconds the last paint spent in the frame, in the list, and presenting.
    static LAST_PAINT: std::cell::Cell<(f64, f64, f64)> = const { std::cell::Cell::new((0.0, 0.0, 0.0)) };
    /// Selftest windows must not start real programs or show "Open with" dialogs on the real desktop
    /// when a test presses Enter on a file. `test_window*` turn this on; `--open-selftest` turns it off.
    static BLOCK_SHELL_OPEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Selftests run on a private window station with no display surface, so a posted
    /// `WM_PAINT` has an empty update rectangle. `test_paint` sets this so the handler still
    /// lays out and paints the whole window, like the normal first paint.
    static FORCE_FULL_PAINT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn with_app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    // try_borrow_mut: shell dialogs and menus pump messages, which can re-enter the window
    // procedure while a handler is running; those nested calls are skipped instead of panicking.
    APP.with(|a| {
        a.try_borrow_mut()
            .ok()
            .and_then(|mut app| app.as_mut().map(f))
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn qpc() -> i64 {
    let mut t = 0i64;
    // SAFETY: `t` is a valid out pointer.
    let _ = unsafe { QueryPerformanceCounter(&mut t) };
    t
}

fn ms_between(a: i64, b: i64) -> f64 {
    let mut f = 0i64;
    // SAFETY: `f` is a valid out pointer.
    let _ = unsafe { QueryPerformanceFrequency(&mut f) };
    (b - a) as f64 * 1000.0 / f as f64
}

/// The window title as stock writes it: the tab's text, an en dash and the application's name
/// ("Rich – Datei-Explorer"). The class name stays Reforge's own, so nothing mistakes the window
/// for the stock one.
pub(crate) fn window_title(name: &str) -> String {
    // TODO: read the application name from the shell's resources.
    format!("{name} \u{2013} Datei-Explorer")
}

pub(crate) fn set_title(hwnd: HWND, name: &str) {
    let t = wide(&window_title(name));
    // SAFETY: `t` is NUL terminated and outlives the call; `hwnd` is our window.
    let _ = unsafe { SetWindowTextW(hwnd, PCWSTR(t.as_ptr())) };
}

pub(crate) fn invalidate(hwnd: HWND) {
    // SAFETY: `hwnd` is our window; None repaints the whole client area.
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

fn invalidate_ref_rect_shifted(hwnd: HWND, r: crate::hover::DirtyRect, dy: i32) {
    let rc = RECT {
        left: (r.0 - CONTENT_X).max(0),
        top: (r.1 - dy).max(0),
        right: (r.2 - CONTENT_X).max(0),
        bottom: (r.3 - dy).max(0),
    };
    if rc.right > rc.left && rc.bottom > rc.top {
        // SAFETY: `hwnd` is our window and `rc` is a live local RECT.
        let _ = unsafe { InvalidateRect(Some(hwnd), Some(&rc), false) };
    }
}

pub(crate) fn invalidate_ref_rect(hwnd: HWND, r: crate::hover::DirtyRect) {
    let dy = with_app(|app| app.fullscreen.top_shift()).unwrap_or(0);
    invalidate_ref_rect_shifted(hwnd, r, dy);
}

fn key_down(vk: u16) -> bool {
    // SAFETY: GetKeyState has no preconditions.
    unsafe { GetKeyState(vk as i32) < 0 }
}

fn shell_open(hwnd: HWND, path: &str) {
    if BLOCK_SHELL_OPEN.with(std::cell::Cell::get) {
        eprintln!("selftest: not opening {path}");
        return;
    }
    if path.encode_utf16().count() >= 248 {
        if let Err(e) = reforge_win::namespace::open_item(hwnd, path) {
            reforge_win::namespace::show_error(hwnd, e.code().0);
        }
        return;
    }
    let p = wide(path);
    // Explorer starts a file with its own folder as the working directory; scripts and programs
    // that use relative paths depend on it.
    let dir = std::path::Path::new(path)
        .parent()
        .map(|d| wide(&d.to_string_lossy()));
    let dir_ptr = dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr()));
    let run = |verb: PCWSTR| {
        // SAFETY: all strings are NUL terminated and outlive the call.
        unsafe {
            ShellExecuteW(
                Some(hwnd),
                verb,
                PCWSTR(p.as_ptr()),
                PCWSTR::null(),
                dir_ptr,
                SW_SHOWNORMAL,
            )
        }
        .0 as usize
    };
    let result = run(w!("open"));
    match result {
        // Above 32 means the shell accepted it.
        r if r > 32 => {}
        // No program is set for this kind of file (27, 31): ask the user, like Explorer does.
        27 | 31 => {
            run(w!("openas"));
        }
        // 2 file not found, 3 path not found, 5 access denied, 8 out of memory (Win32 codes).
        r @ (2 | 3 | 5 | 8) => {
            reforge_win::namespace::show_error(hwnd, (0x8007_0000u32 | r as u32) as i32);
        }
        _ => reforge_win::namespace::show_error(hwnd, 0x8000_4005u32 as i32),
    }
}

/// Replace `%NAME%` with the environment variable's value (unknown names stay as typed).
pub(crate) fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) => match std::env::var(&after[..j]) {
                Ok(v) => {
                    out.push_str(&v);
                    rest = &after[j + 1..];
                }
                Err(_) => {
                    out.push('%');
                    rest = after;
                }
            },
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

// ---- navigation ------------------------------------------------------------------------------

/// Keep the active tab's navigation-pane mark in sync with its current location.
/// Clears any stale mark (e.g. a previously clicked pinned item) when the new location does not
/// match a nav-pane item directly.
fn sync_nav_mark(app: &mut App) {
    let tab = &mut app.tabs[app.active];
    if tab.view.shell_pending.is_some() {
        tab.nav_mark = None;
    } else {
        let loc = tab.history.current();
        tab.nav_mark = app.frame.nav_mark_for(loc);
    }
    app.frame.nav_mark = tab.nav_mark.clone();
}

/// Treat the main window as active while one of its own column-filter dropdowns has focus.
fn effectively_active(app: &App, hwnd: HWND) -> bool {
    crate::col_filter_ui::open_column().is_some()
        || (app.window_active && reforge_win::frame::in_foreground(hwnd))
}

/// Show `loc`. With `push` it becomes a new history entry. Returns false if it could not be shown.
pub(crate) fn navigate_to(hwnd: HWND, loc: Location, select: Option<String>, push: bool) -> bool {
    crate::col_filter_ui::close();
    clear_hover(hwnd);
    dnd::cancel_rename(hwnd);
    let result = places::navigate(hwnd, loc, select, push);
    with_app(|app| {
        sync_folder_preferences(app);
        if result {
            sync_nav_mark(app);
        }
    });
    result
}

fn cmd_back(hwnd: HWND) {
    dnd::cancel_rename(hwnd);
    places::back(hwnd, false);
    with_app(|app| {
        sync_folder_preferences(app);
        sync_nav_mark(app);
    });
}
fn cmd_forward(hwnd: HWND) {
    dnd::cancel_rename(hwnd);
    places::back(hwnd, true);
    with_app(|app| {
        sync_folder_preferences(app);
        sync_nav_mark(app);
    });
}
fn cmd_up(hwnd: HWND) {
    dnd::cancel_rename(hwnd);
    places::up(hwnd);
    with_app(|app| {
        sync_folder_preferences(app);
        sync_nav_mark(app);
    });
}

pub(crate) fn cmd_refresh(hwnd: HWND) {
    if places::refresh(hwnd, true) {
        return;
    }
    let loc = with_app(|app| app.tabs[app.active].history.current().clone());
    match loc {
        Some(Location::Folder(_)) => {
            // refresh in place: keeps the selection and the scroll position
            with_app(|app| {
                app.watch_missing_dir = None;
                let layout = app.layout;
                let _ = app.tabs[app.active].view.refresh(layout);
            });
            invalidate(hwnd);
        }
        Some(Location::Search { .. }) => {
            search::refresh_search(hwnd);
        }
        Some(loc) => {
            navigate_to(hwnd, loc, None, false);
        }
        None => {}
    }
}

fn cmd_open_selected(hwnd: HWND) {
    dnd::cancel_rename(hwnd);
    places::open(hwnd);
    with_app(|app| {
        sync_folder_preferences(app);
        sync_nav_mark(app);
    });
}

fn open_col_filter_popup(hwnd: HWND, col: crate::settings::ColumnId) {
    let payload = with_app(|app| {
        let pane_left = app.layout.left;
        let dy = app.fullscreen.top_shift();
        let vis = app.view().visible_columns();
        let rect = crate::columns::header_rect_for(&vis, pane_left, col)?;
        let checked = app.view().col_filters.checked_set(col);
        let buckets = app.view_mut().filter_buckets_for(col);
        if buckets.is_empty() {
            return None;
        }
        Some((rect, dy, buckets, checked))
    })
    .flatten();
    let Some((rect, dy, buckets, checked)) = payload else {
        return;
    };
    let anchor_client = POINT {
        x: rect.2 - crate::col_filter::CHEVRON_ZONE_W - CONTENT_X,
        y: rect.3 - dy,
    };
    let screen_pt = reforge_win::namespace::screen_point(hwnd, anchor_client);
    let wa = reforge_win::dark_mode::monitor_work_area(screen_pt);
    let opened = crate::col_filter_ui::open(
        hwnd,
        WM_APP_COL_FILTER,
        col,
        buckets,
        checked,
        (screen_pt.x, screen_pt.y),
        Some((wa.left, wa.top, wa.right, wa.bottom)),
    );
    if opened {
        with_app(|app| app.view_mut().filter_open_col = Some(col));
        invalidate(hwnd);
    }
}

// ---- the address field -----------------------------------------------------------------------

thread_local! {
    static EDIT_COMMIT_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static EDIT_SWALLOW_NEXT_CR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    // SAFETY: plain window-handle queries and a message post to our own parent window.
    unsafe {
        let parent = GetParent(hwnd).ok();
        match msg {
            WM_KEYDOWN if wp.0 == VK_RETURN.0 as usize => {
                EDIT_SWALLOW_NEXT_CR.with(|c| c.set(true));
                if !EDIT_COMMIT_PENDING.with(|c| c.replace(true))
                    && let Some(p) = parent
                {
                    let _ = PostMessageW(Some(p), WM_APP_COMMIT, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => {
                EDIT_SWALLOW_NEXT_CR.with(|c| c.set(false));
                if let Some(p) = parent {
                    // wParam 1: Escape (the first one only closes an open drop-down).
                    let _ = PostMessageW(Some(p), WM_APP_CANCEL, WPARAM(1), LPARAM(0));
                }
                return LRESULT(0);
            }
            WM_KEYDOWN if wp.0 == VK_UP.0 as usize || wp.0 == VK_DOWN.0 as usize => {
                if let Some(p) = parent {
                    let _ = PostMessageW(Some(p), WM_APP_ADDR_KEY, wp, LPARAM(0));
                }
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                EDIT_SWALLOW_NEXT_CR.with(|c| c.set(false));
            }
            WM_CHAR if wp.0 == 13 => {
                if !EDIT_SWALLOW_NEXT_CR.with(|c| c.replace(false))
                    && !EDIT_COMMIT_PENDING.with(|c| c.replace(true))
                    && let Some(p) = parent
                {
                    let _ = PostMessageW(Some(p), WM_APP_COMMIT, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            // swallow the character message for Escape so the control does not beep
            WM_CHAR if wp.0 == 27 => return LRESULT(0),
            WM_KILLFOCUS => {
                if let Some(p) = parent {
                    let _ = PostMessageW(Some(p), WM_APP_CANCEL, WPARAM(0), LPARAM(0));
                }
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

/// Start typing an address: put an edit control over the address field.
fn start_edit(hwnd: HWND) {
    search::close_edit(hwnd);
    let info = with_app(|app| {
        if app.edit.is_some() {
            return None;
        }
        let (right, _) = app.extent();
        let field = crate::fullscreen::overlay_field_rect(
            app.fullscreen.is_active(),
            Frame::address_rect(right),
        );
        let text = match app.tabs[app.active].history.current() {
            Location::Shell(s) => s.clone(),
            Location::Folder(p) => p.trim_end_matches('\\').to_string(),
            Location::ThisPc => app.frame.location_name(&Location::ThisPc),
            Location::Search { root, .. } => {
                if root.is_empty() {
                    app.frame.location_name(&Location::ThisPc)
                } else {
                    root.trim_end_matches('\\').to_string()
                }
            }
        };
        Some((field, text))
    })
    .flatten();
    let Some((field, text)) = info else { return };
    // Stock starts the text 11 px in and leaves room for the clear button on the right.
    let (x, y) = (field.0 - CONTENT_X + 11, field.1 + 6);
    let (cw, ch) = (field.2 - field.0 - 11 - 40, 19);
    // SAFETY: creates a child EDIT control of our window and configures it; all strings are NUL
    // terminated and live across the calls.
    let edit = unsafe {
        let hinst = GetModuleHandleW(None).ok();
        let t = wide(&text);
        let Ok(edit) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            PCWSTR(t.as_ptr()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x80), // ES_AUTOHSCROLL
            x,
            y,
            cw,
            ch,
            Some(hwnd),
            None,
            hinst.map(Into::into),
            None,
        ) else {
            return;
        };
        let font = CreateFontW(
            -14,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            DEFAULT_PITCH.0 as u32,
            w!("Segoe UI Variable Text"),
        );
        SendMessageW(
            edit,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
        let _ = SetWindowSubclass(edit, Some(edit_proc), 1, 0);
        // EM_SETMARGINS (0xD3), EC_LEFTMARGIN (1): the control keeps a margin of its own, so the
        // text would start a few pixels right of where stock starts it.
        SendMessageW(edit, 0x00D3, Some(WPARAM(1)), Some(LPARAM(0)));
        // EM_SETSEL (0xB1): select all the text
        SendMessageW(edit, 0x00B1, Some(WPARAM(0)), Some(LPARAM(-1)));
        let _ = SetFocus(Some(edit));
        edit
    };
    with_app(|app| app.edit = Some(edit));
    EDIT_COMMIT_PENDING.with(|c| c.set(false));
    EDIT_SWALLOW_NEXT_CR.with(|c| c.set(false));
    polish::init_autocomplete(edit);
    addrui::open_recent(hwnd);
    invalidate(hwnd);
}

/// Remove the address edit control, if any.
pub(crate) fn close_edit(hwnd: HWND) {
    addrui::close();
    EDIT_COMMIT_PENDING.with(|c| c.set(false));
    EDIT_SWALLOW_NEXT_CR.with(|c| c.set(false));
    let edit = with_app(|app| app.edit.take()).flatten();
    if let Some(edit) = edit {
        // SAFETY: destroys the child control we created.
        let _ = unsafe { DestroyWindow(edit) };
        invalidate(hwnd);
    }
}

/// Enter was pressed in the address field.
fn commit_edit(hwnd: HWND) {
    let text = with_app(|app| app.edit).flatten().map(|edit| {
        let mut buf = [0u16; 2048];
        // SAFETY: `buf` is a valid writable buffer of the length passed.
        let n = unsafe { GetWindowTextW(edit, &mut buf) } as usize;
        String::from_utf16_lossy(&buf[..n])
    });
    let Some(text) = text else { return };
    match nav::parse_typed(&text, &expand_env) {
        Some(loc) => {
            if navigate_to(hwnd, loc.clone(), None, true) {
                with_app(|app| {
                    let mark = app
                        .frame
                        .nav_mark_for(&loc)
                        .or_else(|| nav::drive_mark(&loc));
                    let tab = &mut app.tabs[app.active];
                    tab.nav_reveal = mark.is_some();
                    tab.nav_mark = mark.clone();
                    app.frame.nav_mark = mark;
                });
                invalidate(hwnd);
            } else if TEST_PRIVATE_CLIPBOARD.get().is_none() {
                // could not open it: leave the edit open so the text can be fixed
                // SAFETY: plain system beep.
                let _ = unsafe { MessageBeep(MB_OK) };
            }
        }
        None if TEST_PRIVATE_CLIPBOARD.get().is_some() => {}
        None => {
            // SAFETY: plain system beep.
            let _ = unsafe { MessageBeep(MB_OK) };
        }
    }
}

// ---- input -----------------------------------------------------------------------------------

static TEST_PRIVATE_CLIPBOARD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

pub(crate) fn configure_selftest(private: bool) {
    TEST_PRIVATE_CLIPBOARD.get_or_init(|| private);
}

fn clipboard_files_available() -> bool {
    TEST_PRIVATE_CLIPBOARD.get() != Some(&false) && reforge_shell::ops::clipboard_has_files()
}

pub(crate) fn refresh_clipboard() {
    let has = clipboard_files_available();
    with_app(|app| app.clipboard_has_files = has);
}

/// Handle a key press. Returns true when something changed and the window must be repainted.
fn on_key(hwnd: HWND, vk: u16) -> bool {
    on_key_with_modifiers(
        hwnd,
        vk,
        key_down(VK_MENU.0),
        key_down(VK_CONTROL.0),
        key_down(VK_SHIFT.0),
    )
}

pub(crate) fn on_key_with_modifiers(
    hwnd: HWND,
    vk: u16,
    alt: bool,
    ctrl: bool,
    shift: bool,
) -> bool {
    let cancelled_drag = with_app(|app| {
        app.tooltip.dismiss(hwnd);
        let active = app.tab_drag.is_active();
        app.tab_drag = Default::default();
        active
    })
    .unwrap_or(false);
    if cancelled_drag {
        reforge_win::frame::release_mouse();
    }
    if cancelled_drag && vk == VK_ESCAPE.0 {
        return true;
    }
    if vk == VK_F11.0 && !alt && !ctrl && !shift {
        toggle_fullscreen(hwnd);
        return true;
    }
    if vk == VK_ESCAPE.0 && crate::col_filter_ui::open_column().is_some() {
        crate::col_filter_ui::close();
        invalidate(hwnd);
        return true;
    }
    if kbui::key(hwnd, vk, alt, ctrl, shift) {
        return true;
    }
    if alt && shift && !ctrl && vk == b'P' as u16 {
        with_app(|app| {
            app.toggle_right_pane(crate::details_pane::RightPaneMode::Details);
            save_settings_async(hwnd, app);
        });
        invalidate(hwnd);
        return true;
    }
    if polish::shortcut(hwnd, vk, alt, ctrl, shift) || (!alt && tab_key(hwnd, vk, ctrl, shift)) {
        return true;
    }
    if ctrl && shift && (b'1' as u16..=b'8' as u16).contains(&vk) {
        let mode = crate::settings::ViewMode::ALL[(vk - b'1' as u16) as usize];
        with_app(|app| {
            set_view_mode_and_save(hwnd, app, mode);
            focus_first_if_none(app);
        });
        invalidate(hwnd);
        return true;
    }
    if vk == VK_F3.0 || (vk == b'E' as u16 && ctrl) || (vk == b'F' as u16 && ctrl) {
        search::start_edit(hwnd);
        return true;
    }
    if vk == VK_ESCAPE.0
        && with_app(|app| {
            matches!(
                app.tabs[app.active].history.current(),
                Location::Search { .. }
            )
        })
        .unwrap_or(false)
    {
        search::cancel_and_return(hwnd);
        return true;
    }
    if vk == VK_ESCAPE.0 {
        let changed = with_app(|app| {
            if app.rubber_band.is_dragging() || app.rubber_band.is_pressed() {
                app.rubber_band.cancel();
                if app.rubber_timer_active {
                    app.rubber_timer_active = false;
                    // SAFETY: kills only our own rubber-band edge-scroll timer.
                    unsafe {
                        let _ = KillTimer(Some(hwnd), RUBBERBAND_TIMER);
                    }
                }
                return true;
            }
            // Esc first drops a pending cut (stock keeps the selection and the focus frame).
            if TEST_PRIVATE_CLIPBOARD.get() != Some(&false) && crate::cut_state::clear() {
                app.clipboard_has_files = false;
                return true;
            }
            // Without a cut, Esc leaves the selection alone (measured on stock).
            false
        })
        .unwrap_or(false);
        if changed {
            return true;
        }
    }
    if vk == VK_SPACE.0 && !alt && !shift {
        let toggled = with_app(|app| {
            if app.edit.is_some()
                || app.search_ui.edit.is_some()
                || app.type_ahead.is_active(std::time::Instant::now())
            {
                return false;
            }
            let v = app.view_mut();
            if let Some(focus) = v.selection.focus
                && focus < v.listing.len()
            {
                v.selection.click(focus, ctrl, false);
                return true;
            }
            false
        })
        .unwrap_or(false);
        if toggled {
            return true;
        }
    }
    let in_search = with_app(|app| app.view().search.is_some()).unwrap_or(false);
    if !(in_search && ((ctrl && vk == b'V' as u16) || (ctrl && shift && vk == b'N' as u16)))
        && filework::key(hwnd, vk, alt, ctrl, shift)
    {
        refresh_clipboard();
        return true;
    }
    match vk {
        x if x == VK_LEFT.0 && alt => cmd_back(hwnd),
        x if x == VK_RIGHT.0 && alt => cmd_forward(hwnd),
        x if x == VK_UP.0 && alt => cmd_up(hwnd),
        x if x == b'P' as u16 && alt => toggle_preview(hwnd),
        x if x == VK_BACK.0 => cmd_back(hwnd),
        x if x == VK_F4.0 || (x == b'L' as u16 && ctrl) || (x == b'D' as u16 && alt) => {
            start_edit(hwnd)
        }
        x if x == VK_F5.0 => cmd_refresh(hwnd),
        x if x == VK_RETURN.0 => cmd_open_selected(hwnd),
        _ => {
            return with_app(|app| {
                use crate::view_modes::NavDir;
                let layout = app.layout;
                let v = &mut app.tabs[app.active].view;
                match vk {
                    x if x == VK_DOWN.0 => v.move_selection_dir(NavDir::Down, layout, ctrl, shift),
                    x if x == VK_UP.0 => v.move_selection_dir(NavDir::Up, layout, ctrl, shift),
                    x if x == VK_LEFT.0 => v.move_selection_dir(NavDir::Left, layout, ctrl, shift),
                    x if x == VK_RIGHT.0 => {
                        v.move_selection_dir(NavDir::Right, layout, ctrl, shift)
                    }
                    x if x == VK_NEXT.0 => {
                        v.move_selection_dir(NavDir::PageDown, layout, ctrl, shift)
                    }
                    x if x == VK_PRIOR.0 => {
                        v.move_selection_dir(NavDir::PageUp, layout, ctrl, shift)
                    }
                    x if x == VK_HOME.0 => v.move_selection_dir(NavDir::Home, layout, ctrl, shift),
                    x if x == VK_END.0 => v.move_selection_dir(NavDir::End, layout, ctrl, shift),
                    x if x == b'A' as u16 && ctrl => v.selection.all(v.listing.len()),
                    _ => return false,
                }
                true
            })
            .unwrap_or(false);
        }
    }
    true
}

/// Mouse press. `double` is a double click. Coordinates are client pixels.
fn on_click(hwnd: HWND, x: i32, y: i32, double: bool) {
    with_app(|app| app.kb.on_mouse());
    filework::finish_rename(true);
    let dy = with_app(|app| app.fullscreen.top_shift()).unwrap_or(0);
    let (rx, ry) = (x + CONTENT_X, y + dy);
    // Where the keyboard focus goes: a click in the list gives it to the list, a click in the
    // navigation pane or the address and search boxes takes it away (the selection then shows dim).
    with_app(|app| {
        let layout = app.layout;
        let below_bars = ry >= crate::chrome::NAV_TOP_Y && ry < layout.bottom;
        if below_bars && rx >= layout.left && rx < layout.right {
            app.list_focus = true;
        } else if (below_bars && rx < layout.left)
            || app.frame.hits.in_address(rx, ry)
            || app.frame.hits.in_search(rx, ry)
        {
            app.list_focus = false;
        }
    });
    if dy == 0
        && let Some(hit) = with_app(|app| app.frame.tabs.geometry.hit(rx, ry)).flatten()
    {
        tab_action(hwnd, hit);
        if !double && with_app(|app| app.tab_drag.press(hit, rx)).unwrap_or(false) {
            reforge_win::frame::capture_mouse(hwnd);
        }
        return;
    }
    // The navigation row.
    enum NavHit {
        Btn(Button),
        Crumb(Location),
        Menu(crate::frame::CrumbMenu),
        /// The address field's clear button, with its edit control.
        Clear(HWND),
        Address,
        SearchClear,
        Search,
    }
    let nav_hit = with_app(|app| {
        if let Some(b) = app.frame.hits.button_at(rx, ry) {
            return Some(NavHit::Btn(b));
        }
        if app
            .frame
            .hits
            .clear
            .is_some_and(|r| rx >= r.0 && rx < r.2 && ry >= r.1 && ry < r.3)
            && let Some(edit) = app.edit
        {
            return Some(NavHit::Clear(edit));
        }
        if let Some(loc) = app.frame.hits.crumb_at(rx, ry) {
            if &loc != app.tabs[app.active].history.current() {
                return Some(NavHit::Crumb(loc));
            }
            return None;
        }
        if app.frame.hits.in_overflow(rx, ry) {
            return Some(NavHit::Menu(crate::frame::CrumbMenu::Overflow));
        }
        if let Some((i, _)) = app.frame.hits.chevron_hit_at(rx, ry) {
            return Some(NavHit::Menu(crate::frame::CrumbMenu::Chevron(i)));
        }
        if app.frame.hits.in_address(rx, ry) {
            return Some(NavHit::Address);
        }
        if app.frame.hits.in_search_clear(rx, ry) {
            return Some(NavHit::SearchClear);
        }
        if app.frame.hits.in_search(rx, ry) {
            return Some(NavHit::Search);
        }
        None
    })
    .flatten();
    match nav_hit {
        Some(NavHit::Btn(Button::Back)) => return cmd_back(hwnd),
        Some(NavHit::Btn(Button::Forward)) => return cmd_forward(hwnd),
        Some(NavHit::Btn(Button::Up)) => return cmd_up(hwnd),
        Some(NavHit::Btn(Button::Refresh)) => {
            // While the location loads the button is Stop: drop the request, keep what is shown.
            let loading = with_app(|app| {
                let pending = app.view_mut().shell_pending.take().is_some();
                app.frame.loading = false;
                pending
            })
            .unwrap_or(false);
            if loading {
                invalidate(hwnd);
                return;
            }
            return cmd_refresh(hwnd);
        }
        Some(NavHit::Crumb(loc)) => {
            navigate_to(hwnd, loc, None, true);
            return;
        }
        Some(NavHit::Menu(menu)) => return crate::crumb_menu::open(hwnd, menu),
        Some(NavHit::Clear(edit)) => {
            // SAFETY: our live child edit control; the text is a static NUL terminated string.
            unsafe {
                let _ = SetWindowTextW(edit, w!(""));
                let _ = SetFocus(Some(edit));
            }
            return;
        }
        Some(NavHit::Address) => return start_edit(hwnd),
        Some(NavHit::SearchClear) => return search::cancel_and_return(hwnd),
        Some(NavHit::Search) => return search::start_edit(hwnd),
        None => {}
    }
    // The command bar.
    let cmd_hit = with_app(|app| {
        let btn = app.frame.hits.cmdbar_at(rx, ry)?;
        let state = app.cmdbar_state();
        if !state.is_enabled(btn) {
            return None;
        }
        let rect = app.frame.hits.cmdbar_rect(btn)?;
        Some((btn, rect, state.sort, state.view_mode))
    })
    .flatten();
    if let Some((btn, rect, sort, view_mode)) = cmd_hit {
        if !double {
            on_cmdbar_click(hwnd, btn, rect, sort, view_mode);
        }
        return;
    }
    // The navigation pane.
    enum NavPaneHit {
        Toggle(u64),
        Go(Location),
    }
    let nav_pane = with_app(
        |app| match app.frame.nav_click(rx, ry, app.layout.bottom)? {
            crate::nav_tree::NavClick::ToggleChevron(id) => Some(NavPaneHit::Toggle(id)),
            crate::nav_tree::NavClick::Navigate(loc) => Some(NavPaneHit::Go(loc)),
        },
    )
    .flatten();
    match nav_pane {
        Some(NavPaneHit::Toggle(id)) => {
            if !double {
                with_app(|app| app.frame.toggle_nav_node(id));
                invalidate(hwnd);
            }
            return;
        }
        Some(NavPaneHit::Go(loc)) => {
            if navigate_to(hwnd, loc.clone(), None, true) {
                with_app(|app| {
                    app.tabs[app.active].nav_mark = Some(loc.clone());
                    app.frame.nav_mark = Some(loc);
                });
                invalidate(hwnd);
            }
            return;
        }
        None => {}
    }
    // Status bar view buttons.
    if let Some(mode) = with_app(|app| {
        if app.view().is_page() {
            return None;
        }
        let (right, bottom) = app.extent();
        Frame::status_view_at(right, bottom, rx, ry)
    })
    .flatten()
    {
        if !double {
            with_app(|app| set_view_mode_and_save(hwnd, app, mode));
            invalidate(hwnd);
        }
        return;
    }
    // Details pane interactive pills ("Teilen" / "Eigenschaften").
    let details_action = with_app(|app| {
        if app.right_pane != crate::details_pane::RightPaneMode::Details {
            return None;
        }
        let layout = app.layout;
        if rx < layout.right || ry < crate::view::HEADER_LINE_Y || ry >= layout.bottom {
            return None;
        }
        app.details.as_ref()?.hit_test(rx, ry)
    })
    .flatten();
    if let Some(action) = details_action {
        if !double {
            match action {
                crate::details_pane::DetailsAction::Share => {
                    crate::context_menu_ui::share_selection(hwnd);
                }
                crate::details_pane::DetailsAction::Properties => {
                    polish::properties(hwnd);
                }
            }
        }
        return;
    }
    // The list (ignore clicks inside the preview pane).
    let open = with_app(|app| {
        let layout = app.layout;
        if rx < layout.left || rx >= layout.right || ry >= layout.bottom {
            return None;
        }
        app.type_ahead.reset();
        let v = &mut app.tabs[app.active].view;
        let box_hit = v.checkbox_at(rx, ry, layout);
        if box_hit == Some(None) {
            if !double {
                v.toggle_select_all();
            }
        } else if let Some(col) = v.column_at(rx, ry) {
            if !double {
                let asc = if v.sort.0 == col {
                    !v.sort.1
                } else {
                    crate::view::ListView::default_sort_ascending(col)
                };
                sync_sort_and_save(hwnd, app, col, asc);
            }
        } else if !double && v.toggle_group_header_at(rx, ry, layout) {
            // Group or Home/This PC section header toggled.
        } else if let Some(i) = v.item_at(rx, ry, layout) {
            // A click on a row's box toggles that row, like Ctrl+click.
            let ctrl = key_down(VK_CONTROL.0) || box_hit.is_some();
            v.click_selection(i, layout, ctrl, key_down(VK_SHIFT.0));
            if double {
                return v.open_selected();
            }
        } else {
            v.selection.deselect();
        }
        None
    })
    .flatten();
    if open.is_some() {
        dnd::cancel_rename(hwnd);
        places::open(hwnd);
        with_app(|app| {
            sync_folder_preferences(app);
            sync_nav_mark(app);
        });
    }
    invalidate(hwnd);
}

/// A mouse press made on behalf of UI Automation: the same code as a real click at the point
/// `(x, y)` (client pixels).
pub(crate) fn uia_click(hwnd: HWND, x: i32, y: i32, double: bool) {
    on_click(hwnd, x, y, double);
}

/// Toggle one item of the selection on behalf of UI Automation (what Ctrl+click does).
pub(crate) fn uia_toggle_item(hwnd: HWND, i: usize) {
    with_app(|app| {
        let layout = app.layout;
        app.view_mut().click_selection(i, layout, true, false);
    });
    invalidate(hwnd);
}

/// A command of the bar that has no menu of its own, from the "..." menu.
pub(crate) fn click_plain_command(hwnd: HWND, btn: CmdButton) {
    if let Some((sort, view_mode)) = with_app(|app| (app.view().sort, app.view().view_mode)) {
        on_cmdbar_click(hwnd, btn, (0, 0, 0, 0), sort, view_mode);
    }
}

fn on_cmdbar_click(
    hwnd: HWND,
    btn: CmdButton,
    rect: Rect,
    sort: (crate::view::Column, bool),
    view_mode: crate::settings::ViewMode,
) {
    let blurred_edit = with_app(|app| {
        app.tooltip.dismiss(hwnd);
        app.edit.is_some() || app.search_ui.edit.is_some()
    })
    .unwrap_or(false);
    close_edit(hwnd);
    // Blur the search box without cancelling the active search query.
    search::close_edit(hwnd);
    if blurred_edit {
        // SAFETY: returns keyboard focus to our live main window after destroying a child edit.
        let _ = unsafe { SetFocus(Some(hwnd)) };
    }
    match btn {
        CmdButton::New => {
            if filework::is_diagnostic() {
                filework::perform(hwnd, filework::Action::NewFolder, false);
            } else {
                with_app(|app| app.active_cmd_menu = Some(CmdButton::New));
                paint_now(hwnd);
                let mut pt = POINT {
                    x: rect.0 - CONTENT_X,
                    y: commandbar::BAR_BOTTOM,
                };
                // SAFETY: transforms a local point using our live owner window.
                unsafe {
                    let _ = ClientToScreen(hwnd, &mut pt);
                }
                commandbar::show_new_menu(hwnd, pt);
                with_app(|app| {
                    app.active_cmd_menu = None;
                    app.list_focus = true;
                    if matches!(app.kb.stop, crate::kbfocus::Stop::Cmd(_)) {
                        app.kb.stop = crate::kbfocus::Stop::List;
                        app.kb.shown = false;
                    }
                });
                invalidate(hwnd);
            }
        }
        CmdButton::Cut => {
            filework::perform(hwnd, filework::Action::Cut, false);
            refresh_clipboard();
            invalidate(hwnd);
        }
        CmdButton::Copy => {
            filework::perform(hwnd, filework::Action::Copy, false);
            refresh_clipboard();
            invalidate(hwnd);
        }
        CmdButton::Paste => {
            filework::perform(hwnd, filework::Action::Paste, false);
            refresh_clipboard();
        }
        CmdButton::Rename => {
            filework::perform(hwnd, filework::Action::Rename, false);
        }
        CmdButton::Delete => {
            filework::perform(
                hwnd,
                filework::Action::Delete,
                key_down(VK_SHIFT.0) || filework::is_diagnostic(),
            );
        }
        CmdButton::Sort => {
            with_app(|app| app.active_cmd_menu = Some(CmdButton::Sort));
            paint_now(hwnd);
            let mut pt = POINT {
                x: (rect.0 + rect.2) / 2 - CONTENT_X,
                y: commandbar::BAR_BOTTOM,
            };
            // SAFETY: transforms a local point using our live owner window.
            unsafe {
                let _ = ClientToScreen(hwnd, &mut pt);
            }
            let group_by = with_app(|app| app.view().group_by).unwrap_or_default();
            if let Some(current) = with_app(|app| {
                app.view()
                    .this_pc
                    .is_some()
                    .then_some(app.view().this_pc_sort)
            })
            .flatten()
            {
                // "Dieser PC" has its own list of what to sort by.
                if let Ok(Some(cmd)) = crate::flyout_menu::show(
                    hwnd,
                    POINT {
                        x: pt.x,
                        y: pt.y + 6,
                    },
                    true,
                    crate::this_pc_sort::menu(current),
                ) && let Some(next) = crate::this_pc_sort::choose(cmd, current)
                {
                    with_app(|app| {
                        app.view_mut().this_pc_sort = next;
                        app.view_mut().show_this_pc();
                    });
                }
            } else if let Ok(Some(choice)) = commandbar::show_sort_menu(hwnd, pt, sort, group_by) {
                if matches!(choice, SortChoice::ChooseDetails) {
                    open_details_dialog(hwnd);
                } else {
                    with_app(|app| sort_choice(hwnd, app, sort, choice));
                }
            }
            with_app(|app| app.active_cmd_menu = None);
            invalidate(hwnd);
        }
        CmdButton::View => {
            with_app(|app| app.active_cmd_menu = Some(CmdButton::View));
            paint_now(hwnd);
            let mut pt = POINT {
                x: (rect.0 + rect.2) / 2 - CONTENT_X,
                y: commandbar::BAR_BOTTOM,
            };
            // SAFETY: transforms a local point using our live owner window.
            unsafe {
                let _ = ClientToScreen(hwnd, &mut pt);
            }
            let (prefs, right_pane, is_home) = with_app(|app| {
                (
                    polish::visibility(&app.settings_state, app.explorer_preferences),
                    app.right_pane,
                    app.view().is_page(),
                )
            })
            .unwrap_or_default();
            if let Ok(Some(choice)) =
                commandbar::show_view_menu(hwnd, pt, view_mode, prefs, right_pane, is_home)
            {
                with_app(|app| polish::view_choice(hwnd, app, choice));
            }
            with_app(|app| app.active_cmd_menu = None);
            invalidate(hwnd);
        }
        CmdButton::Filter => {
            with_app(|app| app.active_cmd_menu = Some(CmdButton::Filter));
            paint_now(hwnd);
            let point = reforge_win::namespace::screen_point(
                hwnd,
                POINT {
                    x: (rect.0 + rect.2) / 2 - CONTENT_X,
                    y: commandbar::BAR_BOTTOM,
                },
            );
            let current = with_app(|app| app.view().home_filter).unwrap_or_default();
            if let Ok(Some(filter)) = commandbar::show_filter_menu(hwnd, point, current) {
                with_app(|app| {
                    let layout = app.layout;
                    app.view_mut().set_home_filter(filter, layout);
                });
            }
            with_app(|app| app.active_cmd_menu = None);
            invalidate(hwnd);
        }
        CmdButton::Collection => {
            with_app(|app| app.active_cmd_menu = Some(CmdButton::Collection));
            paint_now(hwnd);
            let point = reforge_win::namespace::screen_point(
                hwnd,
                POINT {
                    x: (rect.0 + rect.2) / 2 - CONTENT_X,
                    y: commandbar::BAR_BOTTOM,
                },
            );
            let current = with_app(|app| app.view().gallery_root().map(str::to_string)).flatten();
            let folders = reforge_win::namespace::gallery_folders();
            if let Ok(Some(root)) =
                commandbar::show_collection_menu(hwnd, point, &folders, current.as_deref())
            {
                with_app(|app| {
                    let layout = app.layout;
                    app.view_mut().set_gallery_root(root, layout);
                });
            }
            with_app(|app| app.active_cmd_menu = None);
            invalidate(hwnd);
        }
        CmdButton::PhonePhotos => crate::context_menu_ui::open_phone_link(),
        CmdButton::EmptyBin => crate::context_menu_ui::empty_recycle_bin_button(hwnd),
        CmdButton::RestoreBin => places::restore_from_bin(hwnd),
        // `Start`, the Gallery and the Recycle Bin show "Details" there.
        CmdButton::Preview
            if with_app(|app| {
                app.view().is_page()
                    || app.view().is_recycle_bin()
                    // The button reads "Details" then too.
                    || (app.right_pane == crate::details_pane::RightPaneMode::None
                        && !app.preview_used
                        && !app.preview_open)
            })
            .unwrap_or(false) =>
        {
            with_app(|app| {
                app.toggle_right_pane(crate::details_pane::RightPaneMode::Details);
                save_settings_async(hwnd, app);
            });
            invalidate(hwnd);
        }
        CmdButton::Preview => {
            let close_details = with_app(|app| {
                if app.right_pane == crate::details_pane::RightPaneMode::Details {
                    app.toggle_right_pane(crate::details_pane::RightPaneMode::Details);
                    save_settings_async(hwnd, app);
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if close_details {
                invalidate(hwnd);
            } else {
                toggle_preview(hwnd);
            }
        }
        CmdButton::More => {
            with_app(|app| app.active_cmd_menu = Some(CmdButton::More));
            paint_now(hwnd);
            let point = reforge_win::namespace::screen_point(
                hwnd,
                POINT {
                    // The menu hangs from the button's right edge, 6 px beyond it (stock).
                    x: rect.2 + 6 - CONTENT_X,
                    y: commandbar::BAR_BOTTOM + 6,
                },
            );
            polish::show_more(hwnd, point);
            with_app(|app| app.active_cmd_menu = None);
            invalidate(hwnd);
        }
        CmdButton::Share => crate::context_menu_ui::share_selection(hwnd),
        CmdButton::Wallpaper => {
            if !filework::is_diagnostic()
                && let Some(path) = with_app(|app| app.wallpaper_path()).flatten()
                && let Err(error) = reforge_win::popup::set_wallpaper(&path)
            {
                eprintln!("Wallpaper: {error}");
            }
        }
        CmdButton::RotateLeft => crate::context_menu_ui::rotate_selection(hwnd, "rotate270"),
        CmdButton::SearchOptions => {
            with_app(|app| app.active_cmd_menu = Some(CmdButton::SearchOptions));
            paint_now(hwnd);
            let mut pt = POINT {
                x: (rect.0 + rect.2) / 2 - CONTENT_X,
                y: commandbar::BAR_BOTTOM,
            };
            // SAFETY: transforms a local point using our live owner window.
            unsafe {
                let _ = ClientToScreen(hwnd, &mut pt);
            }
            let options = with_app(|app| app.search_ui.options).unwrap_or_default();
            if let Ok(Some(choice)) = commandbar::show_search_options_menu(hwnd, pt, options) {
                search::apply_options_choice(hwnd, choice);
            }
            with_app(|app| app.active_cmd_menu = None);
            invalidate(hwnd);
        }
        CmdButton::CloseSearch => search::cancel_and_return(hwnd),
        CmdButton::ExtractAll => places::extract_all(hwnd),
    }
}

pub(crate) fn open_archive_menu(hwnd: HWND) {
    places::archive_menu(hwnd);
}

/// The smallest outer window size, the same as stock's (asked for 100 x 100, stock stays at
/// 161 x 243; measured 2026-12-25).
const MIN_WINDOW: (i32, i32) = (161, 243);

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Owner-drawn items in shell context menus (Send to, Open with) need these messages.
    if let Some(result) = reforge_shell::context_menu::forward_menu_message(msg, wp, lp) {
        return result;
    }
    if matches!(
        msg,
        WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_NCLBUTTONDOWN
            | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
            | WM_KEYDOWN
            | WM_SYSKEYDOWN
            | WM_CHAR
            | WM_CONTEXTMENU
            | WM_SIZE
    ) || msg == WM_ACTIVATE && wp.0 & 0xffff == WA_INACTIVE as usize
    {
        dnd::cancel_rename(hwnd);
        with_app(|app| app.tooltip.dismiss(hwnd));
    }
    if matches!(
        msg,
        WM_KILLFOCUS
            | WM_MOUSELEAVE
            | WM_NCMOUSELEAVE
            | WM_MBUTTONDOWN
            | WM_RBUTTONDOWN
            | WM_DESTROY
    ) {
        with_app(|app| app.tooltip.dismiss(hwnd));
    }
    match msg {
        WM_COMMAND => {
            // EN_CHANGE of the address field: list the folders that match what is typed.
            if (wp.0 >> 16) & 0xffff == 0x0300
                && with_app(|app| app.edit == Some(HWND(lp.0 as *mut _))).unwrap_or(false)
            {
                addrui::on_change(hwnd);
                return LRESULT(0);
            }
            if search::on_command(hwnd, wp, lp) {
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_GETOBJECT => match crate::uia::on_get_object(hwnd, wp, lp) {
            Some(result) => result,
            // SAFETY: the default procedure handles the object ids this window does not provide.
            None => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        },
        WM_NCACTIVATE => {
            // SAFETY: LPARAM(-1) updates activation state without repainting native caption chrome.
            unsafe { DefWindowProcW(hwnd, msg, wp, LPARAM(-1)) }
        }
        WM_ACTIVATE => {
            let raw_active = wp.0 & 0xffff != 0;
            let active = raw_active || crate::col_filter_ui::open_column().is_some();
            with_app(|app| {
                app.window_active = active;
                // An Alt that went down before the window lost the focus (Alt+Tab) must not move
                // the focus when it comes up later.
                app.kb.alt_alone = false;
                for tab in &mut app.tabs {
                    tab.view.set_track_hidden(!active);
                }
            });
            if raw_active {
                refresh_clipboard();
            }
            // The selection changes between its bright and dim look with the activation.
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            // SAFETY: for this message lParam points to a MINMAXINFO that this window may fill.
            let info = unsafe { &mut *(lp.0 as *mut MINMAXINFO) };
            info.ptMinTrackSize = POINT {
                x: MIN_WINDOW.0,
                y: MIN_WINDOW.1,
            };
            LRESULT(0)
        }
        WM_NCCALCSIZE if wp.0 != 0 => {
            // SAFETY: for this message Windows supplies a live NCCALCSIZE_PARAMS pointer.
            let params = unsafe { &mut *(lp.0 as *mut NCCALCSIZE_PARAMS) };
            let full = with_app(|app| app.fullscreen.is_active()).unwrap_or(false);
            if !full {
                reforge_win::frame::client_rect(hwnd, &mut params.rgrc[0]);
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            if with_app(|app| app.fullscreen.is_active()).unwrap_or(false) {
                return LRESULT(HTCLIENT as isize);
            }
            let point = POINT {
                x: lp.0 as i16 as i32,
                y: (lp.0 >> 16) as i16 as i32,
            };
            if let Some(hit) = reforge_win::frame::resize_hit(hwnd, point) {
                return hit;
            }
            let p = reforge_win::frame::client_point(hwnd, point);
            let hit = with_app(|app| app.frame.tabs.geometry.hit(p.x + CONTENT_X, p.y)).flatten();
            let native = match hit {
                Some(TabHit::Minimize) => HTMINBUTTON,
                Some(TabHit::Maximize) => HTMAXBUTTON,
                Some(TabHit::CloseWindow) => HTCLOSE,
                Some(_) => HTCLIENT,
                None if (0..crate::tabs::HEIGHT).contains(&p.y) => HTCAPTION,
                _ => HTCLIENT,
            };
            LRESULT(native as isize)
        }
        WM_NCLBUTTONDOWN if matches!(wp.0 as u32, HTMINBUTTON | HTMAXBUTTON | HTCLOSE) => {
            let hit = match wp.0 as u32 {
                HTMINBUTTON => TabHit::Minimize,
                HTMAXBUTTON => TabHit::Maximize,
                _ => TabHit::CloseWindow,
            };
            with_app(|app| app.frame.tabs.pressed = Some(hit));
            reforge_win::frame::capture_mouse(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_NCLBUTTONUP => {
            if msg == WM_LBUTTONUP {
                let release_x = lp.0 as i16 as i32 + CONTENT_X;
                let dy = with_app(|app| app.fullscreen.top_shift()).unwrap_or(0);
                if with_app(|app| app.tab_drag.is_active()).unwrap_or(false) {
                    tab_drag_motion(hwnd, release_x, (lp.0 >> 16) as i16 as i32 + dy);
                    let release = with_app(|app| app.tab_drag.release())
                        .unwrap_or(crate::tabs::DragRelease::None);
                    reforge_win::frame::release_mouse();
                    if let crate::tabs::DragRelease::TearOut(index) = release {
                        tear_out_tab(hwnd, index);
                    }
                    with_app(|app| save_settings_async(hwnd, app));
                    invalidate(hwnd);
                    return LRESULT(0);
                }
                let ended_split = with_app(|app| {
                    if app.splitter_drag.take().is_some() {
                        save_settings_async(hwnd, app);
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
                if ended_split {
                    reforge_win::frame::release_mouse();
                    invalidate(hwnd);
                    return LRESULT(0);
                }
                let ended_sb =
                    with_app(|app| app.scrollbars.drag.take().is_some()).unwrap_or(false);
                if ended_sb {
                    reforge_win::frame::release_mouse();
                    invalidate(hwnd);
                    return LRESULT(0);
                }
                let hdr = with_app(|app| {
                    if !app.header_drag.is_active() {
                        return None;
                    }
                    let mut drag = std::mem::take(&mut app.header_drag);
                    let res = {
                        let v = app.view_mut();
                        v.header_drag_visual = None;
                        drag.release(v.cols_mut(), release_x)
                    };
                    match res {
                        crate::columns::HeaderRelease::Sorted(col) => {
                            let current = app.view().sort;
                            let asc = if current.0 == col {
                                !current.1
                            } else {
                                crate::view::ListView::default_sort_ascending(col)
                            };
                            sync_sort_and_save(hwnd, app, col, asc);
                        }
                        crate::columns::HeaderRelease::Resized
                        | crate::columns::HeaderRelease::Reordered => {
                            sync_columns_and_save(hwnd, app);
                        }
                        crate::columns::HeaderRelease::None => {}
                    }
                    Some(())
                })
                .flatten();
                if hdr.is_some() {
                    reforge_win::frame::release_mouse();
                    invalidate(hwnd);
                    return LRESULT(0);
                }
                dnd::release(hwnd);
                let finished_rb = with_app(|app| {
                    let was = app.rubber_band.finish();
                    if app.rubber_timer_active {
                        app.rubber_timer_active = false;
                        // SAFETY: kills only our own rubber-band edge-scroll timer.
                        unsafe {
                            let _ = KillTimer(Some(hwnd), RUBBERBAND_TIMER);
                        }
                    }
                    was
                })
                .flatten();
                if finished_rb.is_some() {
                    reforge_win::frame::release_mouse();
                    invalidate(hwnd);
                    return LRESULT(0);
                }
            }
            let point = POINT {
                x: lp.0 as i16 as i32,
                y: (lp.0 >> 16) as i16 as i32,
            };
            let p = if msg == WM_NCLBUTTONUP {
                reforge_win::frame::client_point(hwnd, point)
            } else {
                point
            };
            let release = with_app(|app| {
                if app.fullscreen.is_active() {
                    app.frame.tabs.pressed = None;
                    return None;
                }
                let pressed = app.frame.tabs.pressed.take();
                pressed
                    .filter(|hit| app.frame.tabs.geometry.hit(p.x + CONTENT_X, p.y) == Some(*hit))
            })
            .flatten();
            reforge_win::frame::release_mouse();
            if let Some(hit) = release {
                tab_action(hwnd, hit);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            if msg == WM_CANCELMODE {
                dnd::cancel_rename(hwnd);
            }
            dnd::cancel();
            with_app(|app| {
                app.frame.tabs.pressed = None;
                app.tab_drag = crate::tabs::TabDrag::default();
                app.splitter_drag = None;
                app.scrollbars.cancel();
                app.header_drag.cancel();
                app.view_mut().header_drag_visual = None;
                app.rubber_band.cancel();
                if app.rubber_timer_active {
                    app.rubber_timer_active = false;
                    // SAFETY: kills only our own rubber-band edge-scroll timer.
                    unsafe {
                        let _ = KillTimer(Some(hwnd), RUBBERBAND_TIMER);
                    }
                }
            });
            if msg == WM_CANCELMODE {
                reforge_win::frame::release_mouse();
            }
            LRESULT(0)
        }
        WM_NCMOUSEMOVE | WM_NCMOUSELEAVE => {
            if msg == WM_NCMOUSEMOVE {
                let p = reforge_win::frame::client_point(
                    hwnd,
                    POINT {
                        x: lp.0 as i16 as i32,
                        y: (lp.0 >> 16) as i16 as i32,
                    },
                );
                update_hover(hwnd, p.x + CONTENT_X, p.y, true);
                // The window buttons are non-client area; anywhere else there this dismisses.
                with_app(|app| {
                    if app.active_cmd_menu.is_none() {
                        crate::tooltip::ItemTooltip::hover(hwnd, app, p.x + CONTENT_X, p.y);
                    } else {
                        app.tooltip.dismiss(hwnd);
                    }
                });
                if matches!(wp.0 as u32, HTMINBUTTON | HTMAXBUTTON | HTCLOSE) {
                    return LRESULT(0);
                }
            } else {
                leave_hover(hwnd, true);
                return LRESULT(0);
            }
            // SAFETY: default processing for non-caption non-client areas.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT => {
            let mut pt = POINT::default();
            // SAFETY: querying cursor position and converting to client coords on our live window.
            let resize_cursor =
                unsafe { GetCursorPos(&mut pt).is_ok() && ScreenToClient(hwnd, &mut pt).as_bool() }
                    && with_app(|app| {
                        let (rx, ry) = (pt.x + CONTENT_X, pt.y + app.fullscreen.top_shift());
                        app.splitter_drag.is_some()
                            || app.splitter_at(rx, ry).is_some()
                            || app.header_drag.is_resizing()
                            || app.view().divider_at(rx, ry).is_some()
                    })
                    .unwrap_or(false);
            if resize_cursor {
                // SAFETY: loads and sets the standard IDC_SIZEWE cursor.
                unsafe {
                    if let Ok(c) = LoadCursorW(None, IDC_SIZEWE) {
                        SetCursor(Some(c));
                    }
                }
                return LRESULT(1);
            }
            // SAFETY: default cursor handling for non-divider areas.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_MOUSEMOVE => {
            let (x, y) = (
                (lp.0 & 0xffff) as i16 as i32,
                ((lp.0 >> 16) & 0xffff) as i16 as i32,
            );
            let dy = with_app(|app| app.fullscreen.top_shift()).unwrap_or(0);
            let (rx, ry) = (x + CONTENT_X, y + dy);
            if tab_drag_motion(hwnd, rx, ry) {
                return LRESULT(0);
            }
            with_app(|app| {
                if wp.0 & 0x73 == 0 && app.active_cmd_menu.is_none() {
                    crate::tooltip::ItemTooltip::hover(hwnd, app, rx, ry);
                } else {
                    app.tooltip.dismiss(hwnd);
                }
            });
            let split_handled = with_app(|app| match app.splitter_drag {
                Some(SplitterDrag::Nav) => {
                    let (right, _) = app.extent();
                    let max_nav = crate::chrome::NAV_WIDTH_MAX
                        .min((right - 220).max(crate::chrome::NAV_WIDTH_MIN));
                    app.nav_width = rx.clamp(crate::chrome::NAV_WIDTH_MIN, max_nav);
                    app.recompute_layout();
                    true
                }
                Some(SplitterDrag::Preview) => {
                    let (right, _) = app.extent();
                    app.preview_width =
                        crate::preview::clamp_width(right - rx, right, app.frame.nav_right);
                    app.recompute_layout();
                    true
                }
                None => false,
            })
            .unwrap_or(false);
            if split_handled {
                invalidate(hwnd);
                return LRESULT(0);
            }
            let sb_drag_handled = with_app(|app| {
                let drag = app.scrollbars.drag?;
                let new_scroll = crate::scrollbar::scroll_for_drag(drag, rx, ry);
                let layout = app.layout;
                match drag.bar {
                    crate::scrollbar::BarId::ListV => {
                        app.tabs[app.active].view.set_scroll_y(new_scroll, layout);
                    }
                    crate::scrollbar::BarId::ListH => {
                        app.tabs[app.active].view.set_scroll_x(new_scroll, layout);
                    }
                    crate::scrollbar::BarId::NavV => {
                        app.frame.nav_set_scroll(new_scroll, layout.bottom);
                    }
                }
                Some(())
            })
            .flatten()
            .is_some();
            if sb_drag_handled {
                invalidate(hwnd);
                return LRESULT(0);
            }
            let hdr_repaint = with_app(|app| {
                if !app.header_drag.is_active() {
                    return None;
                }
                let rx = x + CONTENT_X;
                let mut drag = app.header_drag;
                let repaint = {
                    let v = app.view_mut();
                    let r = drag.move_to(v.cols_mut(), rx);
                    let vis = v.visible_columns();
                    v.header_drag_visual = drag.reorder_visual(&vis);
                    r
                };
                app.header_drag = drag;
                Some(repaint)
            })
            .flatten();
            if let Some(repaint) = hdr_repaint {
                if repaint {
                    invalidate(hwnd);
                }
                return LRESULT(0);
            }
            let rb_handled = with_app(|app| {
                if !app.rubber_band.is_pressed() {
                    return false;
                }
                let rx = x + CONTENT_X;
                let layout = app.layout;
                let scroll = app.view().scroll_offset();
                let changed = app.rubber_band.update_pointer(rx, ry, scroll);
                if app.rubber_band.is_dragging() {
                    let rb = std::mem::take(&mut app.rubber_band);
                    app.view_mut().apply_marquee(&rb, layout);
                    app.rubber_band = rb;
                    let clip = app.view().pane_content_clip(layout);
                    let horiz = app.view().view_mode == crate::settings::ViewMode::List;
                    let delta = crate::selection_ui::edge_scroll_delta(rx, ry, clip, horiz);
                    if delta != 0 && !app.rubber_timer_active {
                        app.rubber_timer_active = true;
                        // SAFETY: starts a short periodic timer on our live window while dragging at edge.
                        unsafe {
                            let _ = SetTimer(Some(hwnd), RUBBERBAND_TIMER, 35, None);
                        }
                    } else if delta == 0 && app.rubber_timer_active {
                        app.rubber_timer_active = false;
                        // SAFETY: stops our rubber-band edge-scroll timer.
                        unsafe {
                            let _ = KillTimer(Some(hwnd), RUBBERBAND_TIMER);
                        }
                    }
                }
                if changed || app.rubber_band.is_dragging() {
                    invalidate(hwnd);
                }
                true
            })
            .unwrap_or(false);
            if rb_handled {
                return LRESULT(0);
            }
            dnd::mouse_move(hwnd, wp, lp);
            let details_hover_changed = with_app(|app| {
                if app.right_pane != crate::details_pane::RightPaneMode::Details {
                    return false;
                }
                let layout = app.layout;
                let Some(pane) = app.details.as_mut() else {
                    return false;
                };
                if rx >= layout.right && ry >= crate::view::HEADER_LINE_Y && ry < layout.bottom {
                    pane.set_hover(rx, ry)
                } else {
                    pane.clear_hover()
                }
            })
            .unwrap_or(false);
            if details_hover_changed {
                invalidate(hwnd);
            }
            update_hover(hwnd, rx, ry, false);
            let sb_hover_changed = with_app(|app| {
                use crate::scrollbar::{BarId, HitPart, hit_test};
                let layout = app.layout;
                let mut found: Option<(BarId, HitPart)> = None;
                if let Some(g) = app
                    .frame
                    .nav_scrollbar_geom(layout.bottom, app.scrollbars.is_expanded(BarId::NavV))
                {
                    let p = hit_test(&g, rx, ry);
                    if p != HitPart::None {
                        found = Some((BarId::NavV, p));
                    }
                }
                if found.is_none() {
                    let (v, h) = app.view().scrollbar_geoms(layout, &app.scrollbars);
                    if let Some(g) = v {
                        let p = hit_test(&g, rx, ry);
                        if p != HitPart::None {
                            found = Some((BarId::ListV, p));
                        }
                    }
                    if found.is_none()
                        && let Some(g) = h
                    {
                        let p = hit_test(&g, rx, ry);
                        if p != HitPart::None {
                            found = Some((BarId::ListH, p));
                        }
                    }
                }
                let changed = app.scrollbars.hovered != found;
                app.scrollbars.hovered = found;
                changed
            })
            .unwrap_or(false);
            if sb_hover_changed {
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            leave_hover(hwnd, false);
            let sb_cleared = with_app(|app| {
                let had = app.scrollbars.hovered.is_some();
                app.scrollbars.hovered = None;
                had
            })
            .unwrap_or(false);
            if sb_cleared {
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_DWMCOMPOSITIONCHANGED | WM_THEMECHANGED => {
            let support = reforge_win::frame::configure(hwnd);
            with_app(|app| app.frame.tabs.glass = support.glass);
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_PRINTCLIENT => {
            with_app(|app| app.present(HDC(wp.0 as *mut _)));
            LRESULT(0)
        }
        WM_TIMER if wp.0 == dnd::RENAME_TIMER => {
            dnd::rename_timer(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wp.0 == crate::tooltip::TIMER => {
            let menu_open = with_app(|app| {
                if app.active_cmd_menu.is_some() {
                    app.tooltip.dismiss(hwnd);
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if !menu_open {
                crate::tooltip::ItemTooltip::tick(hwnd);
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == HOVER_ANIM_TIMER => {
            on_hover_timer(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wp.0 == RUBBERBAND_TIMER => {
            with_app(|app| {
                if !app.rubber_band.is_dragging() {
                    return;
                }
                let layout = app.layout;
                let (rx, ry) = app.rubber_band.last_pointer();
                let clip = app.view().pane_content_clip(layout);
                let horiz = app.view().view_mode == crate::settings::ViewMode::List;
                let delta = crate::selection_ui::edge_scroll_delta(rx, ry, clip, horiz);
                if delta != 0 {
                    app.view_mut().scroll_by(delta, layout);
                    let scroll = app.view().scroll_offset();
                    app.rubber_band.update_pointer(rx, ry, scroll);
                    let rb = std::mem::take(&mut app.rubber_band);
                    app.view_mut().apply_marquee(&rb, layout);
                    app.rubber_band = rb;
                    invalidate(hwnd);
                }
            });
            LRESULT(0)
        }
        WM_TIMER if wp.0 == WATCH_TIMER => {
            // Windows can activate the window a moment before it is the foreground window, with no
            // message afterwards. Repaint when the colours on screen no longer fit.
            let stale = with_app(|app| app.frame.inactive != !effectively_active(app, hwnd));
            if stale == Some(true) {
                invalidate(hwnd);
            }
            hosted_view::tick(hwnd);
            if !filework::editing() {
                let has_clip = clipboard_files_available();
                let mut refreshed = false;
                with_app(|app| {
                    if app.clipboard_has_files != has_clip {
                        app.clipboard_has_files = has_clip;
                        invalidate(hwnd);
                    }
                    if TEST_PRIVATE_CLIPBOARD.get() != Some(&false) && crate::cut_state::refresh() {
                        invalidate(hwnd);
                    }
                    // The This PC and Search lists have no single folder to watch.
                    if app.tabs[app.active].view.this_pc.is_some()
                        || app.tabs[app.active].view.search.is_some()
                        || app.view().namespace.is_some()
                        || app.view().shell_pending.is_some()
                        || app.view().pending_folder.is_some()
                    {
                        app.watch = None;
                        app.watch_missing_dir = None;
                        return;
                    }
                    let dir = app.tabs[app.active].view.dir.clone();
                    if app.watch_missing_dir.as_deref() == Some(dir.as_str()) {
                        return;
                    }
                    if app.watch_missing_dir.is_some() {
                        app.watch_missing_dir = None;
                    }
                    let folder_missing =
                        |path: &str| !path.is_empty() && !std::path::Path::new(path).is_dir();
                    if app.watch.as_ref().is_none_or(|w| w.dir != dir) {
                        app.watch = None;
                        if folder_missing(&dir) {
                            app.watch_missing_dir = Some(dir);
                            if app.tabs[app.active].view.clear_missing_folder() {
                                refreshed = true;
                            }
                            return;
                        }
                        app.watch = reforge_shell::watch::FolderWatch::new(&dir).ok();
                        if app.watch.is_none() && folder_missing(&dir) {
                            app.watch_missing_dir = Some(dir);
                            if app.tabs[app.active].view.clear_missing_folder() {
                                refreshed = true;
                            }
                            return;
                        }
                        // Close the gap between navigation and installing its new watcher.
                        match app.tabs[app.active]
                            .view
                            .refresh_live(app.layout, Some(Vec::new()))
                        {
                            Ok(()) => refreshed = true,
                            Err(_) if folder_missing(&dir) => {
                                app.watch = None;
                                app.watch_missing_dir = Some(dir);
                                if app.tabs[app.active].view.clear_missing_folder() {
                                    refreshed = true;
                                }
                                return;
                            }
                            Err(_) => {}
                        }
                    }
                    if let Some(watch) = app.watch.as_mut() {
                        match watch.changed() {
                            Ok(true) => {
                                // Stock keeps the list as it is while files change.
                                let changes = watch.take_changes();
                                if app.tabs[app.active]
                                    .view
                                    .refresh_live(app.layout, changes)
                                    .is_err()
                                    && folder_missing(&dir)
                                {
                                    app.watch = None;
                                    app.watch_missing_dir = Some(dir);
                                    if app.tabs[app.active].view.clear_missing_folder() {
                                        refreshed = true;
                                    }
                                    return;
                                }
                                refreshed = true;
                            }
                            Ok(false) => {}
                            Err(e) => {
                                eprintln!("folder watch: {e}");
                                app.watch = None;
                                if folder_missing(&dir) {
                                    app.watch_missing_dir = Some(dir);
                                    if app.tabs[app.active].view.clear_missing_folder() {
                                        refreshed = true;
                                    }
                                }
                            }
                        }
                    }
                });
                if refreshed {
                    clear_hover(hwnd);
                    invalidate(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_CONTEXTMENU => {
            let x = (lp.0 & 0xffff) as i16 as i32;
            let y = ((lp.0 >> 16) & 0xffff) as i16 as i32;
            let client = if x == -1 && y == -1 {
                None
            } else {
                let mut point = POINT { x, y };
                // SAFETY: local point and live window for coordinate conversion.
                unsafe {
                    let _ = ScreenToClient(hwnd, &mut point);
                }
                Some((point.x, point.y))
            };
            let Some((cx, cy)) = client else {
                // Keyboard invocation (Shift+F10 / Apps key): open the full classic shell menu.
                crate::context_menu_ui::show_list_menu(hwnd, None);
                return LRESULT(0);
            };
            let dy = with_app(|app| app.fullscreen.top_shift()).unwrap_or(0);
            let (rx, ry) = (cx + CONTENT_X, cy + dy);
            let screen_pt = POINT { x, y };

            // 1. Tab strip (never clears list selection).
            if dy == 0 && ry < crate::tabs::HEIGHT {
                let tab_hit = with_app(|app| app.frame.tabs.geometry.hit(rx, ry)).flatten();
                if let Some(TabHit::Tab(idx) | TabHit::CloseTab(idx)) = tab_hit {
                    crate::context_menu_ui::show_tab_menu(hwnd, idx, screen_pt);
                }
                return LRESULT(0);
            }

            // 2. Navigation pane (never clears list selection).
            let nav_hit = with_app(|app| {
                if rx < app.layout.left && ry >= crate::chrome::NAV_TOP_Y && ry < app.layout.bottom
                {
                    Some(app.frame.nav_target_bounded(rx, ry, app.layout.bottom))
                } else {
                    None
                }
            })
            .flatten();
            if let Some(target) = nav_hit {
                if let Some(loc) = target {
                    crate::context_menu_ui::show_nav_menu(hwnd, loc, screen_pt);
                }
                return LRESULT(0);
            }

            // 3. Column header menu.
            if (crate::columns::HEADER_HIT_TOP..crate::columns::HEADER_HIT_BOTTOM).contains(&ry)
                && with_app(|app| {
                    rx >= app.layout.left
                        && rx < app.layout.right
                        && app.view().this_pc.is_none()
                        && app.view().view_mode == crate::settings::ViewMode::Details
                })
                .unwrap_or(false)
            {
                use crate::columns::menu::HeaderChoice;
                let (specs, under) =
                    with_app(|app| (app.view().cols().to_vec(), app.view().column_at(rx, ry)))
                        .unwrap_or_default();
                if let Ok(Some(choice)) =
                    crate::columns::menu::show_header_menu(hwnd, screen_pt, &specs, under.is_some())
                {
                    if matches!(choice, HeaderChoice::More) {
                        open_details_dialog(hwnd);
                    } else {
                        with_app(|app| {
                            let layout = app.layout;
                            match choice {
                                HeaderChoice::Toggle(col) => {
                                    crate::columns::toggle_column_visibility(
                                        app.view_mut().cols_mut(),
                                        col,
                                    );
                                }
                                HeaderChoice::FitColumn => {
                                    if let Some(col) = under {
                                        app.view_mut().auto_fit_column(col, layout);
                                    }
                                }
                                HeaderChoice::FitAll => {
                                    let cols: Vec<_> =
                                        app.view().visible_columns().iter().map(|c| c.id).collect();
                                    for col in cols {
                                        app.view_mut().auto_fit_column(col, layout);
                                    }
                                }
                                HeaderChoice::More => {}
                            }
                            sync_columns_and_save(hwnd, app);
                        });
                        invalidate(hwnd);
                    }
                }
                return LRESULT(0);
            }

            // 4. Inside list pane: fast modern Windows 11 context menu.
            let in_list = with_app(|app| {
                rx >= app.layout.left
                    && rx < app.layout.right
                    && ry < app.layout.bottom
                    && (ry >= crate::view::ROWS_TOP
                        || app.view().group_header_at(rx, ry, app.layout).is_some())
            })
            .unwrap_or(false);
            if in_list {
                crate::context_menu_ui::show_list_menu(hwnd, Some((cx, cy)));
            }
            // 5. Anywhere else (address bar, command bar, status bar): do nothing and keep selection.
            LRESULT(0)
        }
        WM_SIZE => {
            let (w, h) = ((lp.0 & 0xffff) as i32, ((lp.0 >> 16) & 0xffff) as i32);
            if w > 0 && h > 0 {
                close_edit(hwnd);
                search::close_edit(hwnd);
                clear_hover(hwnd);
                with_app(|app| {
                    if let Ok(mut c) = Canvas::new(w, h) {
                        c.set_origin(-CONTENT_X, -app.fullscreen.top_shift());
                        app.canvas = c;
                        app.canvas_valid = false;
                        app.client = (w, h);
                        app.recompute_layout();
                    }
                });
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: standard paint bracket on our own window.
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let force_full = FORCE_FULL_PAINT.with(|f| f.replace(false));
            if force_full
                || (ps.rcPaint.right > ps.rcPaint.left && ps.rcPaint.bottom > ps.rcPaint.top)
            {
                with_app(|app| {
                    use crate::hover::rects_intersect;
                    hosted_view::prepare(hwnd, app);
                    let inactive = !effectively_active(app, hwnd);
                    app.frame.tabs.inactive = inactive;
                    app.frame.inactive = inactive;
                    app.view_mut().set_track_hidden(inactive);
                    let (right, bottom) = app.extent();
                    let layout = app.layout;
                    let full_rc = RECT {
                        left: 0,
                        top: 0,
                        right: app.client.0,
                        bottom: app.client.1,
                    };
                    let is_full = force_full
                        || !app.canvas_valid
                        || (ps.rcPaint.left <= 0
                            && ps.rcPaint.top <= 0
                            && ps.rcPaint.right >= app.client.0
                            && ps.rcPaint.bottom >= app.client.1);
                    let dy = app.fullscreen.top_shift();
                    let (dirty_opt, present_rc) = if is_full {
                        (None, full_rc)
                    } else {
                        (
                            Some((
                                ps.rcPaint.left + CONTENT_X,
                                ps.rcPaint.top + dy,
                                ps.rcPaint.right + CONTENT_X,
                                ps.rcPaint.bottom + dy,
                            )),
                            ps.rcPaint,
                        )
                    };
                    let can = [
                        app.tabs[app.active].history.can_back(),
                        app.tabs[app.active].history.can_forward(),
                        places::parent_location(app).is_some(),
                    ];
                    let editing = app.edit.is_some();
                    let search_editing = app.search_ui.edit.is_some();
                    let loc = app.tabs[app.active].history.current().clone();
                    let active = app.active;
                    if dirty_opt.is_none_or(|d| {
                        rects_intersect(d, (CONTENT_X, 0, right, crate::tabs::HEIGHT))
                    }) {
                        let active_has_async = app.tabs[active].view.has_async_icon_service();
                        for i in 0..app.tabs.len() {
                            let is_active = i == active;
                            let loading = app.tabs[i].view.shell_pending.is_some();
                            let has_icon = app.tabs[i].icon.is_some();
                            if !crate::tabs::should_resolve_tab_icon(is_active, has_icon, loading) {
                                continue;
                            }
                            let icon = match app.tabs[i].view.tab_icon_target() {
                                crate::view::TabIconTarget::None => None,
                                crate::view::TabIconTarget::Place(p) => crate::view::place_icon(p),
                                crate::view::TabIconTarget::Path(path) => {
                                    if is_active || active_has_async {
                                        app.tabs[active].view.resolve_shell_icon(&path)
                                    } else {
                                        None
                                    }
                                }
                            };
                            app.tabs[i].icon = icon;
                        }
                        app.frame.tabs.labels = app
                            .tabs
                            .iter()
                            .map(|t| Label {
                                title: t.title.clone(),
                                icon: t.icon,
                                search: t.view.search.is_some(),
                                loading: t.view.shell_pending.is_some(),
                            })
                            .collect();
                        app.frame.tabs.active = active;
                        app.frame.loading = app.tabs[active].view.shell_pending.is_some();
                        app.frame.tabs.maximized = reforge_win::frame::maximized(hwnd);
                    }
                    let status_top = bottom - app.status_h();
                    if dirty_opt
                        .is_none_or(|d| rects_intersect(d, (CONTENT_X, status_top, right, bottom)))
                    {
                        app.frame.status = (
                            if app.hosted_kind().is_some() {
                                hosted_view::status_count().unwrap_or_default()
                            } else {
                                app.view().status_count(app.layout)
                            },
                            app.tabs[app.active].view.selection.rows.len(),
                            app.view().selected_bytes(),
                        );
                        app.frame.cmdbar_state.view_mode = app.view().view_mode;
                    }
                    if dirty_opt.is_none_or(|d| {
                        rects_intersect(
                            d,
                            (
                                CONTENT_X,
                                commandbar::TOP_LINE_Y,
                                right,
                                commandbar::BOTTOM_LINE_Y + 1,
                            ),
                        )
                    }) {
                        app.frame.cmdbar_state = app.cmdbar_state();
                    }
                    app.frame.nav_sb_hover =
                        app.scrollbars.hover_for(crate::scrollbar::BarId::NavV);
                    app.frame.nav_sb_dragging = app
                        .scrollbars
                        .is_dragging_bar(crate::scrollbar::BarId::NavV);
                    let view = app.view();
                    app.frame.has_subfolders = view.this_pc.is_some()
                        || crate::subfolders::listing_has_browsable(&view.listing);
                    let t0 = qpc();
                    let _right_pane = commandbar::right_pane_context(app.right_pane);
                    crate::sel_dim::set(app.list_dim());
                    app.frame.nav_mark = app.tabs[active].nav_mark.clone();
                    if std::mem::take(&mut app.tabs[active].nav_reveal) {
                        app.frame.reveal_nav_mark();
                    }
                    app.frame.paint_dirty(
                        &mut app.canvas,
                        &loc,
                        can,
                        right,
                        bottom,
                        editing,
                        search_editing,
                        &app.hover,
                        dirty_opt,
                    );
                    let t1 = qpc();
                    let list_rect = (
                        layout.left,
                        crate::view::HEADER_LINE_Y,
                        layout.right,
                        layout.bottom,
                    );
                    if dirty_opt.is_none_or(|d| rects_intersect(d, list_rect)) {
                        let _highlight = search::highlight_query(match &loc {
                            Location::Search { query, .. } => query,
                            _ => "",
                        });
                        app.tabs[app.active].view.paint_dirty(
                            &mut app.canvas,
                            layout,
                            &app.hover,
                            dirty_opt,
                        );
                        let (v_sb, h_sb) = app.tabs[app.active]
                            .view
                            .scrollbar_geoms(layout, &app.scrollbars);
                        // Where both bars meet, stock shows the plain list background.
                        if let (Some(v), Some(_)) = (&v_sb, &h_sb) {
                            let size = crate::scrollbar::TRACK_SIZE;
                            let (cx, cy) = (v.track.x, v.track.y + v.track.h);
                            if dirty_opt
                                .is_none_or(|d| rects_intersect(d, (cx, cy, cx + size, cy + size)))
                            {
                                app.canvas.fill_rect(
                                    cx,
                                    cy,
                                    size,
                                    size,
                                    reforge_ui::theme::LIST_BG,
                                );
                            }
                        }
                        // Stock's `Start` shows its bar only while the pointer is on it.
                        let shown = !app.tabs[app.active].view.is_home()
                            || app.scrollbars.hover_for(crate::scrollbar::BarId::ListV)
                                != crate::scrollbar::HitPart::None
                            || app
                                .scrollbars
                                .is_dragging_bar(crate::scrollbar::BarId::ListV);
                        if let Some(g) = v_sb
                            && shown
                            && dirty_opt.is_none_or(|d| {
                                let tr = g.track;
                                rects_intersect(d, (tr.x, tr.y, tr.x + tr.w, tr.y + tr.h))
                            })
                        {
                            crate::scrollbar::paint_scrollbar(
                                &mut app.canvas,
                                &g,
                                app.scrollbars.hover_for(crate::scrollbar::BarId::ListV),
                                app.scrollbars
                                    .is_dragging_bar(crate::scrollbar::BarId::ListV),
                            );
                        }
                        if let Some(g) = h_sb
                            && dirty_opt.is_none_or(|d| {
                                let tr = g.track;
                                rects_intersect(d, (tr.x, tr.y, tr.x + tr.w, tr.y + tr.h))
                            })
                        {
                            crate::scrollbar::paint_scrollbar(
                                &mut app.canvas,
                                &g,
                                app.scrollbars.hover_for(crate::scrollbar::BarId::ListH),
                                app.scrollbars
                                    .is_dragging_bar(crate::scrollbar::BarId::ListH),
                            );
                        }
                        let view = app.view();
                        let searching = view.search.is_some();
                        let is_loading = view.shell_pending.is_some()
                            || view.pending_folder.is_some()
                            || (!searching && app.tabs[app.active].search.is_some());
                        let search_done = view.search.as_ref().is_none_or(|s| s.done);
                        let show_empty = view.listing.is_empty()
                            && view.this_pc.is_none()
                            && !is_loading
                            && search_done;
                        let is_details = view.view_mode == crate::settings::ViewMode::Details;
                        if show_empty {
                            app.frame.paint_empty_message(
                                &mut app.canvas,
                                layout,
                                is_details,
                                searching,
                            );
                        }
                    }
                    if app.right_pane == crate::details_pane::RightPaneMode::Details
                        && dirty_opt.is_none_or(|d| {
                            rects_intersect(
                                d,
                                (
                                    layout.right,
                                    crate::view::HEADER_LINE_Y,
                                    right,
                                    layout.bottom,
                                ),
                            )
                        })
                    {
                        let tab = &app.tabs[app.active];
                        let target = tab.view.preview_target(tab.title.clone());
                        let folder_path = tab.view.dir.clone();
                        let folder_icon = tab.icon;
                        let pane = app.details.get_or_insert_with(|| {
                            crate::details_pane::DetailsPane::new(icon_notifier())
                        });
                        pane.paint(
                            &mut app.canvas,
                            (
                                layout.right,
                                crate::view::HEADER_LINE_Y,
                                right,
                                layout.bottom,
                            ),
                            target,
                            &folder_path,
                            folder_icon,
                        );
                    }
                    if app.preview_open
                        && dirty_opt.is_none_or(|d| {
                            rects_intersect(
                                d,
                                (
                                    layout.right,
                                    crate::view::HEADER_LINE_Y,
                                    right,
                                    layout.bottom,
                                ),
                            )
                        })
                    {
                        app.sync_preview();
                        if let Some(pane) = &mut app.preview {
                            pane.paint(
                                &mut app.canvas,
                                layout.right,
                                crate::view::HEADER_LINE_Y,
                                right,
                                layout.bottom,
                                CONTENT_X,
                            );
                        }
                    }
                    let scroll = app.tabs[app.active].view.scroll_offset();
                    let clip = app.tabs[app.active].view.pane_content_clip(layout);
                    if let Some(rect) = app.rubber_band.screen_rect(scroll, clip)
                        && dirty_opt.is_none_or(|d| rects_intersect(d, rect))
                    {
                        crate::selection_ui::paint_marquee(&mut app.canvas, rect, CONTENT_X);
                    }
                    let t2 = qpc();
                    if let Some(o) = kbui::overlay(app)
                        && dirty_opt.is_none_or(|d| o.intersects(d))
                    {
                        o.draw(&mut app.canvas);
                    }
                    dnd::paint(&mut app.canvas);
                    filework::paint_rename_frame(&mut app.canvas);
                    // In full-screen mode the top chrome is hidden, so paint the floating focus
                    // box behind the active address/search edit overlay above the list header.
                    if app.fullscreen.is_active() {
                        let normal = if editing {
                            Some(Frame::address_rect(right))
                        } else if search_editing {
                            Frame::search_rect(right)
                        } else {
                            None
                        };
                        if let Some(n) = normal {
                            let r = crate::fullscreen::overlay_field_rect(true, n);
                            Frame::paint_focus_box(&mut app.canvas, (r.0, r.1 + dy, r.2, r.3 + dy));
                        }
                    }
                    app.present_rect(hdc, present_rc);
                    if is_full {
                        app.canvas_valid = true;
                    }
                    let t3 = qpc();
                    app.paint_count += 1;
                    app.last_paint_total_ms = ms_between(t0, t3);
                    app.last_paint_was_partial = !is_full;
                    LAST_PAINT.with(|l| {
                        l.set((ms_between(t0, t1), ms_between(t1, t2), ms_between(t2, t3)))
                    });
                });
            }
            // SAFETY: closes the bracket opened above.
            let _ = unsafe { EndPaint(hwnd, &ps) };
            dnd::after_paint(hwnd);
            if with_app(|app| !app.restore_locations.is_empty()).unwrap_or(false) {
                // SAFETY: queue a restore on our own window after EndPaint, never inside first paint.
                let _ =
                    unsafe { PostMessageW(Some(hwnd), WM_APP_RESTORE_TABS, WPARAM(0), LPARAM(0)) };
            }
            LRESULT(0)
        }
        WM_COPYDATA => {
            // A request from another Reforge process: open this folder in a new tab.
            match crate::single::parse_message(lp, &expand_env) {
                Some(request) => {
                    open_launch(hwnd, request);
                    LRESULT(1)
                }
                None => LRESULT(0),
            }
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wp.0 as *mut _);
            let control = HWND(lp.0 as *mut _);
            let (brush, color) = with_app(|app| {
                if filework::is_rename_control(control) {
                    (filework::rename_brush(), 0x0021_2121)
                } else if app.edit == Some(control) || app.search_ui.edit == Some(control) {
                    (app.address_brush, crate::frame::EDIT_BG)
                } else {
                    (app.edit_brush, 0x002c_2c2c)
                }
            })
            .map_or((None, 0x002c_2c2c), |(b, c)| (Some(b), c));
            // SAFETY: `hdc` is the device context the system passed for this control.
            unsafe {
                SetTextColor(hdc, COLORREF(0x00ff_ffff));
                SetBkColor(hdc, COLORREF(color));
            }
            LRESULT(brush.map_or(0, |b| b.0 as isize))
        }
        WM_APP_FOREGROUND => {
            // Always repaint: `WM_ACTIVATE` may have painted before the window was in front, and
            // that paint used the inactive colours.
            if reforge_win::frame::in_foreground(hwnd) {
                with_app(|app| app.window_active = true);
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_APP_COMMIT => {
            EDIT_COMMIT_PENDING.with(|c| c.set(false));
            commit_edit(hwnd);
            LRESULT(0)
        }
        WM_APP_CANCEL => {
            if wp.0 == 1 && addrui::close() {
                return LRESULT(0);
            }
            close_edit(hwnd);
            LRESULT(0)
        }
        WM_APP_ADDR_KEY => {
            addrui::key(hwnd, wp.0 as u16, wp.0 == VK_DOWN.0 as usize);
            LRESULT(0)
        }
        WM_APP_ADDR_PICK => {
            if addrui::apply_pick(wp.0) {
                commit_edit(hwnd);
            }
            LRESULT(0)
        }
        WM_APP_ADDR_FOLDERS => {
            addrui::on_folders(hwnd);
            LRESULT(0)
        }
        WM_APP_COL_FILTER => {
            if wp.0 == 0 {
                let toggles = crate::col_filter_ui::take_pending_toggles();
                if !toggles.is_empty() {
                    with_app(|app| {
                        let layout = app.layout;
                        let v = app.view_mut();
                        for (col, key) in toggles {
                            v.toggle_column_filter(col, &key, layout);
                        }
                    });
                    invalidate(hwnd);
                }
            } else {
                let active = reforge_win::frame::in_foreground(hwnd);
                with_app(|app| {
                    app.window_active = active;
                    for tab in &mut app.tabs {
                        tab.view.filter_open_col = None;
                        tab.view.set_track_hidden(!active);
                    }
                });
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_APP_ICONS => {
            places::poll(hwnd);
            with_app(sync_folder_preferences);
            with_app(ensure_home_thumbnails);
            polish::poll_folders(hwnd);
            with_app(|app| {
                for tab in &mut app.tabs {
                    tab.view.poll_property_sort();
                }
            });
            dnd::register_if_ready(hwnd);
            with_app(|app| {
                if let Some(pane) = &mut app.preview {
                    pane.poll();
                }
            });
            invalidate(hwnd);
            LRESULT(0)
        }
        crate::tooltip::WM_APP_INFOTIP => {
            crate::tooltip::ItemTooltip::info_tip_ready(hwnd);
            LRESULT(0)
        }
        hosted_view::WM_APP_HOSTED => {
            hosted_view::on_event(hwnd);
            LRESULT(0)
        }
        WM_APP_THUMBS => {
            if let Some((r, dy)) = with_app(|app| {
                (
                    (
                        app.layout.left,
                        crate::view_modes::ITEMS_TOP,
                        app.layout.right,
                        app.layout.bottom,
                    ),
                    app.fullscreen.top_shift(),
                )
            }) {
                invalidate_ref_rect_shifted(hwnd, r, dy);
            }
            LRESULT(0)
        }
        WM_APP_RESTORE_TABS => {
            restore_deferred_locations(hwnd);
            LRESULT(0)
        }
        WM_APP_SETTINGS => {
            apply_loaded_settings(hwnd);
            LRESULT(0)
        }
        msg if search::on_message(hwnd, msg, wp) => {
            with_app(sync_folder_preferences);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            filework::finish_rename(true);
            clear_hover(hwnd);
            let notches = ((wp.0 >> 16) as i16) as i32 / 120;
            let ctrl = (wp.0 & 0x0008) != 0 || key_down(VK_CONTROL.0);
            let mut wheel_pt = POINT {
                x: (lp.0 & 0xffff) as i16 as i32,
                y: ((lp.0 >> 16) & 0xffff) as i16 as i32,
            };
            // SAFETY: converts WM_MOUSEWHEEL screen coordinates into client coordinates for our window.
            let in_client = unsafe { ScreenToClient(hwnd, &mut wheel_pt).as_bool() };
            let dy = with_app(|app| app.fullscreen.top_shift()).unwrap_or(0);
            let (wrx, wry) = (wheel_pt.x + CONTENT_X, wheel_pt.y + dy);
            with_app(|app| {
                if ctrl && notches != 0 {
                    let steps = notches.abs().min(8);
                    let mut mode = app.view().view_mode;
                    for _ in 0..steps {
                        mode = mode.step_zoom(notches > 0);
                    }
                    set_view_mode_and_save(hwnd, app, mode);
                    return;
                }
                let layout = app.layout;
                if in_client
                    && (CONTENT_X..app.frame.nav_right).contains(&wrx)
                    && (crate::chrome::NAV_TOP_Y..layout.bottom).contains(&wry)
                {
                    app.frame
                        .nav_scroll_by(-notches * 3 * crate::density::nav_row_h(), layout.bottom);
                    return;
                }
                let step = if app.view().view_mode == crate::settings::ViewMode::List {
                    -notches * crate::view_modes::LIST_COL_W
                } else if app.view().view_mode == crate::settings::ViewMode::Details
                    && !app.view().is_grouped()
                    && !app.view().is_page()
                    && !app.view().use_this_pc_tiles()
                {
                    crate::density::details_wheel_delta(
                        notches,
                        app.view().scroll_px,
                        crate::density::row_h(),
                    )
                } else {
                    -notches * 3 * crate::density::row_h()
                };
                app.tabs[app.active].view.scroll_by(step, layout);
            });
            // Whatever rolled under the resting pointer lights up, as in stock.
            if in_client && !ctrl {
                update_hover(hwnd, wrx, wry, false);
            }
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            polish::middle_click(hwnd, lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
            LRESULT(0)
        }
        WM_XBUTTONDOWN => {
            match (wp.0 >> 16) & 0xffff {
                1 => cmd_back(hwnd),
                2 => cmd_forward(hwnd),
                _ => {}
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            filework::finish_rename(true);
            let (x, y) = (
                (lp.0 & 0xffff) as i16 as i32,
                ((lp.0 >> 16) & 0xffff) as i16 as i32,
            );
            let dy = with_app(|app| app.fullscreen.top_shift()).unwrap_or(0);
            let (rx, ry) = (x + CONTENT_X, y + dy);
            if msg == WM_LBUTTONDBLCLK {
                let fitted = with_app(|app| {
                    let layout = app.layout;
                    let col = app.view().divider_at(rx, ry)?;
                    app.view_mut().auto_fit_column(col, layout);
                    sync_columns_and_save(hwnd, app);
                    Some(())
                })
                .flatten();
                if fitted.is_some() {
                    invalidate(hwnd);
                    return LRESULT(0);
                }
            } else if msg == WM_LBUTTONDOWN {
                let started_split = with_app(|app| {
                    let s = app.splitter_at(rx, ry)?;
                    app.splitter_drag = Some(s);
                    Some(())
                })
                .flatten()
                .is_some();
                if started_split {
                    filework::finish_rename(true);
                    reforge_win::frame::capture_mouse(hwnd);
                    return LRESULT(0);
                }
                enum SbAction {
                    Drag,
                    Page,
                }
                let sb_action = with_app(|app| {
                    use crate::scrollbar::{BarId, HitPart, begin_drag, hit_test, page_scroll};
                    let layout = app.layout;
                    if let Some(g) = app
                        .frame
                        .nav_scrollbar_geom(layout.bottom, app.scrollbars.is_expanded(BarId::NavV))
                    {
                        match hit_test(&g, rx, ry) {
                            HitPart::Thumb => {
                                app.scrollbars.drag = Some(begin_drag(BarId::NavV, &g, rx, ry));
                                return Some(SbAction::Drag);
                            }
                            HitPart::TrackBefore | HitPart::TrackAfter => {
                                let back = hit_test(&g, rx, ry) == HitPart::TrackBefore;
                                let next = page_scroll(
                                    app.frame.nav_scroll_px(),
                                    g.max_scroll,
                                    g.viewport,
                                    back,
                                );
                                app.frame.nav_set_scroll(next, layout.bottom);
                                return Some(SbAction::Page);
                            }
                            HitPart::None => {}
                        }
                    }
                    let (v_sb, h_sb) = app.view().scrollbar_geoms(layout, &app.scrollbars);
                    if let Some(g) = v_sb {
                        match hit_test(&g, rx, ry) {
                            HitPart::Thumb => {
                                app.scrollbars.drag = Some(begin_drag(BarId::ListV, &g, rx, ry));
                                return Some(SbAction::Drag);
                            }
                            HitPart::TrackBefore | HitPart::TrackAfter => {
                                let back = hit_test(&g, rx, ry) == HitPart::TrackBefore;
                                let cur = app.view().scroll_px;
                                let next = page_scroll(cur, g.max_scroll, g.viewport, back);
                                app.view_mut().set_scroll_y(next, layout);
                                return Some(SbAction::Page);
                            }
                            HitPart::None => {}
                        }
                    }
                    if let Some(g) = h_sb {
                        match hit_test(&g, rx, ry) {
                            HitPart::Thumb => {
                                app.scrollbars.drag = Some(begin_drag(BarId::ListH, &g, rx, ry));
                                return Some(SbAction::Drag);
                            }
                            HitPart::TrackBefore | HitPart::TrackAfter => {
                                let back = hit_test(&g, rx, ry) == HitPart::TrackBefore;
                                let cur = app.view().scroll_x;
                                let next = page_scroll(cur, g.max_scroll, g.viewport, back);
                                app.view_mut().set_scroll_x(next, layout);
                                return Some(SbAction::Page);
                            }
                            HitPart::None => {}
                        }
                    }
                    None
                })
                .flatten();
                match sb_action {
                    Some(SbAction::Drag) => {
                        filework::finish_rename(true);
                        reforge_win::frame::capture_mouse(hwnd);
                        invalidate(hwnd);
                        return LRESULT(0);
                    }
                    Some(SbAction::Page) => {
                        filework::finish_rename(true);
                        invalidate(hwnd);
                        return LRESULT(0);
                    }
                    None => {}
                }
                // Only the folder views with column headers can drag or filter one. Elsewhere the
                // same band is ordinary content (the Start header, the first row of icons).
                let filter_col = if msg == WM_LBUTTONDOWN {
                    with_app(|app| {
                        if !app.view().supports_column_filter() {
                            return None;
                        }
                        if app.view().divider_at(rx, ry).is_some() {
                            return None;
                        }
                        app.view().filter_arrow_at(rx, ry)
                    })
                    .flatten()
                } else {
                    None
                };
                if let Some(col) = filter_col {
                    filework::finish_rename(true);
                    open_col_filter_popup(hwnd, col);
                    return LRESULT(0);
                }
                let started = with_app(|app| {
                    if app.view().this_pc.is_some()
                        || app.view().is_home()
                        || app.view().view_mode != crate::settings::ViewMode::Details
                    {
                        return false;
                    }
                    let vis = app.view().visible_columns();
                    app.header_drag.press(&vis, rx, ry)
                })
                .unwrap_or(false);
                if started {
                    filework::finish_rename(true);
                    reforge_win::frame::capture_mouse(hwnd);
                    return LRESULT(0);
                }
            }
            if !dnd::press(hwnd, x, y, msg == WM_LBUTTONDBLCLK) {
                if msg == WM_LBUTTONDOWN {
                    let scrubbed = with_app(|app| {
                        let layout = app.layout;
                        app.view_mut().gallery_scrub(rx, ry, layout)
                    })
                    .unwrap_or(false);
                    if scrubbed {
                        filework::finish_rename(true);
                        invalidate(hwnd);
                        return LRESULT(0);
                    }
                    let home_act = with_app(|app| {
                        let layout = app.layout;
                        if rx < layout.left || rx >= layout.right || ry >= layout.bottom {
                            return None;
                        }
                        let hovered = match app.hover.current() {
                            Some(crate::hover::HoverTarget::ListItem(i)) => Some(i),
                            _ => None,
                        };
                        let action = app.tabs[app.active]
                            .view
                            .home_action_at(rx, ry, layout, hovered)?;
                        match action {
                            crate::home_view::HomeAction::OpenParentFolder(i) => {
                                let (parent, name) =
                                    app.tabs[app.active].view.home_item_parent_and_name(i)?;
                                Some((action, Some((parent, name))))
                            }
                            crate::home_view::HomeAction::OpenRowMenu(i) => {
                                app.tabs[app.active].view.select(i, layout);
                                Some((action, None))
                            }
                            _ => {
                                app.tabs[app.active]
                                    .view
                                    .apply_home_tab_action(action, layout);
                                Some((action, None))
                            }
                        }
                    })
                    .flatten();
                    if let Some((action, target)) = home_act {
                        filework::finish_rename(true);
                        match action {
                            crate::home_view::HomeAction::OpenParentFolder(_) => {
                                if let Some((parent, name)) = target {
                                    navigate_to(
                                        hwnd,
                                        crate::nav::Location::folder(&parent),
                                        Some(name),
                                        true,
                                    );
                                }
                            }
                            crate::home_view::HomeAction::OpenRowMenu(_) => {
                                crate::context_menu_ui::show_list_menu(hwnd, Some((x, y)));
                            }
                            _ => {}
                        }
                        invalidate(hwnd);
                        return LRESULT(0);
                    }
                    let toggled_hdr = with_app(|app| {
                        let layout = app.layout;
                        if rx < layout.left || rx >= layout.right || ry >= layout.bottom {
                            return false;
                        }
                        let view = &mut app.tabs[app.active].view;
                        view.press_group_header(
                            rx,
                            ry,
                            layout,
                            msg == WM_LBUTTONDBLCLK,
                            key_down(VK_CONTROL.0),
                        ) || view.toggle_group_header_at(rx, ry, layout)
                    })
                    .unwrap_or(false);
                    if toggled_hdr {
                        filework::finish_rename(true);
                        invalidate(hwnd);
                        return LRESULT(0);
                    }
                    let started_rb = with_app(|app| {
                        let layout = app.layout;
                        let clip = app.view().pane_content_clip(layout);
                        let in_items = rx >= clip.0 && rx < clip.2 && ry >= clip.1 && ry < clip.3;
                        // Beside a name the press both selects the row and can start a marquee.
                        let blank = app.view().name_blank_at(rx, ry, layout);
                        if !in_items
                            || (app.view().item_at(rx, ry, layout).is_some() && blank.is_none())
                        {
                            return false;
                        }
                        app.type_ahead.reset();
                        let ctrl = key_down(VK_CONTROL.0);
                        let shift = key_down(VK_SHIFT.0);
                        let scroll = app.view().scroll_offset();
                        let existing = app.view().selection.rows.clone();
                        if let Some(i) = blank {
                            app.view_mut().click_selection(i, layout, ctrl, shift);
                        } else if !ctrl && !shift {
                            app.view_mut().selection.deselect();
                        }
                        app.rubber_band.begin(rx, ry, scroll, ctrl, &existing);
                        true
                    })
                    .unwrap_or(false);
                    if started_rb {
                        filework::finish_rename(true);
                        reforge_win::frame::capture_mouse(hwnd);
                        invalidate(hwnd);
                        return LRESULT(0);
                    }
                }
                on_click(hwnd, x, y, msg == WM_LBUTTONDBLCLK);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if on_key(hwnd, wp.0 as u16) {
                with_app(sync_folder_preferences);
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_CHAR => {
            if !key_down(VK_CONTROL.0)
                && !key_down(VK_MENU.0)
                && !filework::editing()
                && let Some(ch) = char::from_u32(wp.0 as u32)
            {
                if kbui::on_char(hwnd, ch) {
                    return LRESULT(0);
                }
                let matched = with_app(|app| {
                    if app.edit.is_some() || app.search_ui.edit.is_some() {
                        return false;
                    }
                    let layout = app.layout;
                    let now = std::time::Instant::now();
                    if ch == ' ' && app.type_ahead.query().is_empty() {
                        return false;
                    }
                    let len = app.tabs[app.active].view.listing.len();
                    let focus = app.tabs[app.active].view.selection.focus;
                    let ta = &mut app.type_ahead;
                    let v = &app.tabs[app.active].view;
                    if let Some(hit) = ta.push_char(ch, now, len, focus, |i| v.listing.name(i)) {
                        app.tabs[app.active].view.select(hit, layout);
                        return true;
                    }
                    false
                })
                .unwrap_or(false);
                if matched {
                    invalidate(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_SYSKEYUP if wp.0 == VK_F10.0 as usize && !key_down(VK_SHIFT.0) => {
            // F10 already moved the focus; the system must not start its menu mode.
            LRESULT(0)
        }
        WM_SYSKEYUP if wp.0 == VK_MENU.0 as usize => {
            // Alt on its own moves the focus to the command bar (like F10).
            if kbui::alt_event(hwnd, false) {
                return LRESULT(0);
            }
            // SAFETY: default handling for everything we do not use.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_SYSKEYDOWN => {
            if wp.0 == VK_MENU.0 as usize && lp.0 & (1 << 30) == 0 {
                kbui::alt_event(hwnd, true);
            }
            // Alt+Left, Alt+Right, Alt+Up, Alt+D and Alt+P arrive as system keys.
            if on_key(hwnd, wp.0 as u16) {
                with_app(sync_folder_preferences);
                invalidate(hwnd);
                return LRESULT(0);
            }
            // SAFETY: default handling for everything we do not use.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_SYSCHAR if matches!(wp.0, 0x50 | 0x70) => LRESULT(0),
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wp.0 != 0 {
                flush_settings_on_close(hwnd);
            }
            LRESULT(0)
        }
        WM_CLOSE if hosted_view::defer_close() => LRESULT(0),
        WM_DESTROY => {
            crate::col_filter_ui::close();
            hosted_view::close();
            crate::uia::on_destroy(hwnd);
            SETTINGS_HWND.store(0, std::sync::atomic::Ordering::SeqCst);
            flush_settings_on_close(hwnd);
            dnd::unregister();
            filework::finish_rename(false);
            search::close_edit(hwnd);
            // SAFETY: stops only this window's timers.
            unsafe {
                let _ = KillTimer(Some(hwnd), WATCH_TIMER);
                let _ = KillTimer(Some(hwnd), RUBBERBAND_TIMER);
                let _ = KillTimer(Some(hwnd), HOVER_ANIM_TIMER);
            }
            // SAFETY: ends the message loop of this thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Timer that checks the folder watcher.
const WATCH_TIMER: usize = 0xF016;
/// Timer for rubber-band edge auto-scroll.
const RUBBERBAND_TIMER: usize = 0xF018;
/// Timer for smooth 60 Hz hover fade transitions (killed immediately when settled).
pub(crate) const HOVER_ANIM_TIMER: usize = 0xF019;
const HOVER_TIMER_MS: u32 = 16;

// Message and timer ids are shared by every module that posts to or times this window. Two
// workers once picked the same number independently, so the build now refuses duplicates.
const _: () = {
    let msgs = [
        WM_APP_COMMIT,
        WM_APP_CANCEL,
        WM_APP_ICONS,
        crate::search::WM_APP_SEARCH,
        crate::search::WM_APP_SEARCH_COMMIT,
        crate::search::WM_APP_SEARCH_CANCEL,
        crate::search::WM_APP_SEARCH_BLUR,
        WM_APP_SETTINGS,
        WM_APP_RESTORE_TABS,
        WM_APP_THUMBS,
        crate::tooltip::WM_APP_INFOTIP,
        WM_APP_FOREGROUND,
        WM_APP_ADDR_KEY,
        WM_APP_ADDR_PICK,
        WM_APP_ADDR_FOLDERS,
        WM_APP_COL_FILTER,
    ];
    let timers = [
        WATCH_TIMER,
        RUBBERBAND_TIMER,
        HOVER_ANIM_TIMER,
        crate::tooltip::TIMER,
        dnd::RENAME_TIMER,
        crate::search::SEARCH_PAINT_TIMER,
    ];
    let mut i = 0;
    while i < msgs.len() {
        let mut j = i + 1;
        while j < msgs.len() {
            assert!(msgs[i] != msgs[j], "duplicate WM_APP message id");
            j += 1;
        }
        i += 1;
    }
    let mut i = 0;
    while i < timers.len() {
        let mut j = i + 1;
        while j < timers.len() {
            assert!(timers[i] != timers[j], "duplicate timer id");
            j += 1;
        }
        i += 1;
    }
};

/// Selected paths and the open folder, for the file-work code.
pub(crate) fn selection_snapshot() -> Option<(Vec<std::path::PathBuf>, std::path::PathBuf)> {
    with_app(|app| {
        let v = &app.tabs[app.active].view;
        if v.namespace.is_some() {
            return None;
        }
        let paths = v.selected_paths();
        let dir = if v.search.is_some() {
            paths
                .first()
                .and_then(|p| p.parent())
                .map(std::path::Path::to_path_buf)
                .unwrap_or_else(|| std::path::PathBuf::from(&v.dir))
        } else {
            std::path::PathBuf::from(&v.dir)
        };
        Some((paths, dir))
    })
    .flatten()
}

/// Reload the folder after a file operation and select `paths`.
pub(crate) fn refresh_after(hwnd: HWND, paths: &[std::path::PathBuf]) {
    if places::refresh(hwnd, false) {
        return;
    }
    let in_search = with_app(|app| app.tabs[app.active].view.search.is_some()).unwrap_or(false);
    if in_search {
        search::refresh_search(hwnd);
        return;
    }
    clear_hover(hwnd);
    with_app(|app| {
        // What the watcher already saw (renames, the order new items appeared in) goes first.
        let changes = match app.watch.as_mut() {
            Some(w) => {
                let _ = w.changed();
                w.take_changes()
            }
            None => Some(Vec::new()),
        };
        if let Err(e) = app.tabs[app.active].view.refresh_live(app.layout, changes) {
            eprintln!("refresh: {e}");
        }
        if !paths.is_empty() {
            app.tabs[app.active].view.select_new(paths, app.layout);
        }
    });
    invalidate(hwnd);
}

/// The single selected item and its name cell, in client coordinates.
pub(crate) fn rename_target() -> Option<crate::view::RenameTarget> {
    with_app(|app| {
        let dy = app.fullscreen.top_shift();
        app.tabs[app.active]
            .view
            .rename_target()
            .map(|(path, name, (x, y, w, h))| (path, name, (x - CONTENT_X, y - dy, w, h)))
    })
    .flatten()
}

/// The rename box of the item in row `row` (Tab in the rename box moves on to the next item).
pub(crate) fn rename_target_row(row: usize) -> Option<crate::view::RenameTarget> {
    with_app(|app| {
        let dy = app.fullscreen.top_shift();
        app.tabs[app.active]
            .view
            .rename_target_of(row)
            .map(|(path, name, (x, y, w, h))| (path, name, (x - CONTENT_X, y - dy, w, h)))
    })
    .flatten()
}

/// What a context menu needs: selected paths, the folder, and where to show it (client pixels).
/// A right click first selects the row under the pointer if it is not selected already.
pub(crate) fn menu_snapshot(
    client: Option<(i32, i32)>,
) -> Option<(Vec<std::path::PathBuf>, std::path::PathBuf, POINT)> {
    with_app(|app| {
        let dy = app.fullscreen.top_shift();
        let point = if let Some((x, y)) = client {
            let ry = y + dy;
            let blank = app.tabs[app.active]
                .view
                .name_blank_at(x + CONTENT_X, ry, app.layout)
                .is_some();
            if let Some(i) = app.tabs[app.active]
                .view
                .item_at(x + CONTENT_X, ry, app.layout)
                .filter(|_| !blank)
            {
                if !app.tabs[app.active].view.selection.rows.contains(&i) {
                    app.tabs[app.active].view.select(i, app.layout);
                }
            } else {
                app.tabs[app.active].view.selection.deselect();
            }
            POINT { x, y }
        } else {
            // From the keyboard: just below the focused row's name.
            let row = app.tabs[app.active].view.selection.focus.unwrap_or(0);
            let r = app.tabs[app.active].view.rename_target().map_or(
                (
                    315,
                    crate::view::ROWS_TOP + row as i32 * crate::density::row_h()
                        - app.tabs[app.active].view.scroll_px,
                    100,
                    crate::density::row_h(),
                ),
                |(_, _, rect)| rect,
            );
            POINT {
                x: r.0 - CONTENT_X,
                y: (r.1 + r.3 - dy).clamp(0, app.layout.bottom - dy),
            }
        };
        let v = &app.tabs[app.active].view;
        let mut paths = v.selected_paths();
        let dir = if v.search.is_some() {
            if paths.is_empty() {
                return None;
            }
            let first_parent = paths[0].parent()?.to_path_buf();
            if paths
                .iter()
                .any(|p| p.parent() != Some(first_parent.as_path()))
            {
                let focus_row = v.selection.focus.unwrap_or(0);
                let focus_path = std::path::PathBuf::from(v.full_path(focus_row));
                let focus_parent = focus_path.parent()?.to_path_buf();
                paths = vec![focus_path];
                focus_parent
            } else {
                first_parent
            }
        } else {
            std::path::PathBuf::from(&v.dir)
        };
        Some((paths, dir, point))
    })
    .flatten()
}

fn create_window(width: i32, height: i32, title: &str) -> R<HWND> {
    create_window_with_placement(width, height, title, None)
}

fn create_window_with_placement(
    width: i32,
    height: i32,
    title: &str,
    placement: Option<crate::settings::WindowRect>,
) -> R<HWND> {
    reforge_win::dark_mode::enable_dark_menus();
    reforge_win::frame::notify_on_foreground(WM_APP_FOREGROUND);
    // SAFETY: registers a window class and creates a window on this thread; all pointers are to
    // live local data or static strings.
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let class_name: Vec<_> = crate::single::class_name()
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let class = PCWSTR(class_name.as_ptr());
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let (wx, wy, ww, wh, show_cmd) = if let Some(wr) = placement {
            let (cx, cy, cw, ch) =
                crate::settings::clamp_to_monitors(wr.x, wr.y, wr.width, wr.height);
            (
                cx,
                cy,
                cw,
                ch,
                if wr.maximized {
                    SW_SHOWMAXIMIZED
                } else {
                    SW_SHOWNORMAL
                },
            )
        } else {
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            AdjustWindowRect(&mut rc, WS_OVERLAPPEDWINDOW, false)?;
            // The custom client starts at the outer top; keep only side and bottom insets.
            rc.top = 0;
            (
                100,
                100,
                rc.right - rc.left,
                rc.bottom - rc.top,
                SW_SHOWNORMAL,
            )
        };
        let t = wide(title);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR(t.as_ptr()),
            // Clipping children keeps the canvas from ever drawing over a hosted Windows view.
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            wx,
            wy,
            ww,
            wh,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;
        let support = reforge_win::frame::configure(hwnd);
        reforge_win::dark_mode::allow_dark_window(hwnd);
        // Windows' own File Explorer icon for the title bar and the taskbar button.
        let _ = reforge_win::app_icon::set_file_explorer_icon(hwnd);
        println!("custom frame: {support:?}");
        with_app(|app| app.frame.tabs.glass = support.glass);
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
        )?;
        // Configure the frame before the first show, avoiding a native-caption flash.
        let _ = ShowWindow(hwnd, show_cmd);
        SetTimer(Some(hwnd), WATCH_TIMER, 250, None);
        Ok(hwnd)
    }
}

fn install(view: ListView) -> R<()> {
    let canvas = Canvas::new(1, 1)?;
    // SAFETY: plain GDI brush creation; the brush lives for the whole run.
    let edit_brush = unsafe { CreateSolidBrush(COLORREF(0x002c_2c2c)) };
    // SAFETY: a plain solid brush, deleted with the process.
    let address_brush = unsafe { CreateSolidBrush(COLORREF(crate::frame::EDIT_BG)) };
    let start = Location::folder(&view.dir);
    let watch = reforge_shell::watch::FolderWatch::new(&view.dir).ok();
    let clipboard_has_files = clipboard_files_available();
    APP.with(|a| {
        *a.borrow_mut() = Some(App {
            tabs: vec![Tab {
                view,
                nav_mark: nav::drive_mark(&start),
                nav_reveal: true,
                nav_scroll_px: 0,
                history: History::new(start.clone()),
                title: reforge_shell::display_name(match &start {
                    Location::Folder(p) => p,
                    Location::Shell(_) | Location::ThisPc | Location::Search { .. } => "",
                }),
                icon: None,
                search: None,
            }],
            active: 0,
            tab_drag: Default::default(),
            tooltip: Default::default(),
            right_pane: if std::env::args().any(|a| a == "--details-pane") {
                crate::details_pane::RightPaneMode::Details
            } else {
                Default::default()
            },
            window_active: true,
            list_focus: true,
            kb: Default::default(),
            details: None,
            thumbnails: None,
            closed_tabs: polish::ClosedTabs::default(),
            frame: Frame::new(Some(icon_notifier())),
            canvas,
            layout: Layout::REFERENCE,
            edit: None,
            edit_brush,
            address_brush,
            search_ui: SearchUi::default(),
            client: (1, 1),
            watch,
            watch_missing_dir: None,
            hovered_cmd: None,
            active_cmd_menu: None,
            clipboard_has_files,
            mouse_tracked: false,
            nc_mouse_tracked: false,
            hover: crate::hover::HoverEngine::new(),
            hover_timer_active: false,
            hover_last_tick: None,
            canvas_valid: false,
            paint_count: 0,
            last_paint_total_ms: 0.0,
            last_paint_was_partial: false,
            header_drag: crate::columns::HeaderDrag::None,
            rubber_band: crate::selection_ui::RubberBand::default(),
            rubber_timer_active: false,
            type_ahead: crate::selection_ui::TypeAhead::default(),
            settings_loader: None,
            settings_saver: None,
            restore_saved_tabs: false,
            restore_locations: Vec::new(),
            applied_locations: Vec::new(),
            settings_state: crate::settings::Settings::default(),
            explorer_preferences: Default::default(),
            nav_width: crate::chrome::NAV_PANE_RIGHT,
            preview_open: false,
            preview_used: false,
            preview_width: crate::preview::DEFAULT_WIDTH,
            preview: None,
            scrollbars: crate::scrollbar::ScrollBarsState::default(),
            splitter_drag: None,
            fullscreen: crate::fullscreen::FullscreenState::new(),
        })
    });
    Ok(())
}

/// Open `launch` in a new tab and bring the window to the front: a request from another process
/// (a second start of the program, or Windows opening a folder). None just brings it to the front.
fn open_launch(hwnd: HWND, launch: Option<crate::launch::Launch>) {
    if let Some(l) = launch {
        let shell = matches!(l.location, Location::Shell(_) | Location::ThisPc);
        let opened = with_app(|app| {
            let path = match &l.location {
                Location::Folder(path) => path.as_str(),
                Location::Shell(_) | Location::ThisPc => ".",
                _ => return false,
            };
            let Ok(mut view) = ListView::open(path) else {
                return false;
            };
            view.saved_columns = app.settings_state.columns_for(&l.location);
            polish::apply_visibility(
                &mut view,
                polish::visibility(&app.settings_state, app.explorer_preferences),
                app.layout,
            );
            let (mode, sort) = app.settings_state.prefs_for(&l.location);
            let group_by = app.settings_state.group_by_for(&l.location);
            ensure_thumbnails(app, mode);
            view.set_sort(settings_column_to_view(sort.column), sort.ascending);
            view.set_group_by(group_by);
            view.set_view_mode(mode, app.layout);
            view.thumbs.clone_from(&app.thumbnails);
            if let Some(name) = &l.select {
                view.select_by_name(name, app.layout);
            }
            let title = app.frame.location_name(&l.location);
            app.tabs.push(Tab {
                view,
                nav_mark: nav::drive_mark(&l.location),
                nav_reveal: true,
                nav_scroll_px: 0,
                history: History::new(l.location.clone()),
                title,
                icon: None,
                search: None,
            });
            let last = app.tabs.len() - 1;
            activate(app, last);
            true
        });
        if shell && opened == Some(true) {
            places::start_at(hwnd, l.location, l.select);
        }
        if let Some(title) = with_app(|app| app.tabs[app.active].title.clone()) {
            set_title(hwnd, &title);
        }
        invalidate(hwnd);
    }
    // SAFETY: plain window calls on our own window; the sender granted the right to come forward.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

pub(crate) fn save_settings_async(hwnd: HWND, app: &App) {
    // Before the saved settings have arrived, a write would replace them with defaults.
    if app.settings_loader.is_some() {
        return;
    }
    if let Some(saver) = &app.settings_saver {
        saver.save_async(capture_settings_snapshot(hwnd, app));
    }
}

/// The columns belong to the folder shown (stock keeps them per folder).
fn sync_columns_and_save(hwnd: HWND, app: &mut App) {
    let location = app.tabs[app.active].history.current().clone();
    if matches!(location, Location::Folder(_)) {
        let cols = app.view().cols().to_vec();
        app.view_mut().saved_columns = Some(cols.clone());
        app.settings_state
            .update_folder(&location, |p| p.columns = Some(cols));
    }
    save_settings_async(hwnd, app);
}

/// Open the modal "Details auswählen" dialog outside any `with_app` borrow.
pub(crate) fn open_details_dialog(hwnd: HWND) {
    let specs = with_app(|app| app.view().cols().to_vec()).unwrap_or_default();
    if specs.is_empty() {
        return;
    }
    if let Some(updated) = crate::details_dialog_ui::show(hwnd, &specs) {
        with_app(|app| {
            *app.view_mut().cols_mut() = updated;
            sync_columns_and_save(hwnd, app);
        });
        invalidate(hwnd);
    }
}

/// Apply what was chosen in the Sortieren menu (from the button or from "...").
pub(crate) fn sort_choice(
    hwnd: HWND,
    app: &mut App,
    sort: (crate::view::Column, bool),
    choice: SortChoice,
) {
    match choice {
        SortChoice::Column(col) => {
            let asc = if col == sort.0 {
                sort.1
            } else {
                crate::view::ListView::default_sort_ascending(col)
            };
            sync_sort_and_save(hwnd, app, col, asc);
        }
        SortChoice::Ascending(asc) => {
            sync_sort_and_save(hwnd, app, sort.0, asc);
        }
        SortChoice::Group(group) => {
            set_group_by_and_save(hwnd, app, group);
        }
        SortChoice::ChooseDetails => {}
    }
}

pub(crate) fn sync_sort_and_save(hwnd: HWND, app: &mut App, col: crate::view::Column, asc: bool) {
    let location = app.tabs[app.active].history.current().clone();
    let sort = crate::settings::SavedSort {
        column: view_column_to_settings(col),
        ascending: asc,
    };
    let current = app.view().sort;
    if current.0 == col && asc != current.1 {
        app.view_mut().sort_by(col);
    } else {
        app.view_mut().set_sort(col, asc);
    }
    app.settings_state
        .update_folder(&location, |p| p.sort = Some(sort));
    dnd::cancel_rename(hwnd);
    save_settings_async(hwnd, app);
}

pub(crate) fn set_view_mode_and_save(hwnd: HWND, app: &mut App, mode: crate::settings::ViewMode) {
    app.hover.clear();
    let location = app.tabs[app.active].history.current().clone();
    let layout = app.layout;
    ensure_thumbnails(app, mode);
    app.settings_state
        .update_folder(&location, |p| p.view_mode = Some(mode));
    let tab = &mut app.tabs[app.active];
    tab.view.thumbs.clone_from(&app.thumbnails);
    tab.view.set_view_mode(mode, layout);
    dnd::cancel_rename(hwnd);
    save_settings_async(hwnd, app);
}

/// On keyboard view switches (`Ctrl+Shift+1..8`) or when Tab/Shift+Tab/F6 returns focus to the
/// list, stock places the 1 px focus outline on item 0 without selecting it if nothing is focused.
pub(crate) fn focus_first_if_none(app: &mut App) {
    if app.hosted_kind().is_some() {
        return;
    }
    let view = app.view_mut();
    if view.this_pc.is_some()
        || view.is_page()
        || view.listing.is_empty()
        || view.selection.focus.is_some()
    {
        return;
    }
    view.selection.focus = Some(0);
}

/// Group the list, as stock does: grouping by a property also sorts by it, in the group's order
/// (dates and sizes newest and largest first), and choosing the active property again turns the
/// order round.
pub(crate) fn set_group_by_and_save(hwnd: HWND, app: &mut App, group: crate::grouping::GroupBy) {
    use crate::grouping::GroupBy;
    app.hover.clear();
    if let Some(col) = match group {
        GroupBy::Modified => Some(crate::view::Column::Modified),
        GroupBy::Created => Some(crate::view::Column::Created),
        GroupBy::Name => Some(crate::view::Column::Name),
        GroupBy::Type => Some(crate::view::Column::Type),
        GroupBy::Size => Some(crate::view::Column::Size),
        GroupBy::Authors => Some(crate::view::Column::Authors),
        GroupBy::Tags => Some(crate::view::Column::Tags),
        GroupBy::Title => Some(crate::view::Column::Title),
        GroupBy::None | GroupBy::Folder => None,
    } {
        let view = app.view();
        let asc = if view.group_by == group {
            !view.group_ascending()
        } else {
            group.default_ascending()
        };
        sync_sort_and_save(hwnd, app, col, asc);
    }
    let location = app.tabs[app.active].history.current().clone();
    app.settings_state
        .update_folder(&location, |p| p.group_by = Some(group));
    app.tabs[app.active].view.set_group_by(group);
    dnd::cancel_rename(hwnd);
    save_settings_async(hwnd, app);
}

/// Apply overrides only after a location changes, preserving scroll and selection otherwise.
pub(crate) fn sync_folder_preferences(app: &mut App) {
    for i in 0..app.tabs.len() {
        let location = app.tabs[i].history.current();
        if app.applied_locations.get(i) == Some(location) {
            continue;
        }
        let location = location.clone();
        let (mut mode, sort) = app.settings_state.prefs_for(&location);
        // The view Windows opens this folder in (Tiles for Network, Large icons for a folder of
        // pictures) unless the user picked one.
        if let Some(opened) = app.tabs[i].view.view_default
            && !app.settings_state.has_explicit_mode(&location)
        {
            mode = opened;
        }
        let group_by = app.settings_state.group_by_for(&location);
        let columns = app.settings_state.columns_for(&location);
        ensure_thumbnails(app, mode);
        let tab = &mut app.tabs[i];
        tab.view.saved_columns = columns;
        tab.view
            .set_sort(settings_column_to_view(sort.column), sort.ascending);
        tab.view.set_group_by(group_by);
        tab.view.set_view_mode(mode, app.layout);
        tab.view.thumbs.clone_from(&app.thumbnails);
        if i < app.applied_locations.len() {
            app.applied_locations[i] = location;
        } else {
            app.applied_locations.push(location);
        }
    }
    app.applied_locations.truncate(app.tabs.len());
}

/// Switch tab `i` to the view Windows opens its folder in, unless the user picked one for it. For a
/// folder whose type is only known once its files are listed.
pub(crate) fn apply_view_default(app: &mut App, i: usize) {
    let Some(mode) = app.tabs[i].view.view_default else {
        return;
    };
    let location = app.tabs[i].history.current().clone();
    if app.settings_state.has_explicit_mode(&location) {
        return;
    }
    ensure_thumbnails(app, mode);
    let layout = app.layout;
    app.tabs[i].view.thumbs.clone_from(&app.thumbnails);
    app.tabs[i].view.set_view_mode(mode, layout);
}

fn ensure_thumbnails(app: &mut App, mode: crate::settings::ViewMode) {
    if mode != crate::settings::ViewMode::Details {
        app.thumbnails.get_or_insert_with(|| {
            std::sync::Arc::new(reforge_shell::thumbnails::ThumbnailService::start(
                thumb_notifier(),
            ))
        });
    }
}

/// Start and attach the shared thumbnail service to any tab showing `Start` (`Home`) so
/// `Neueste` rows display real `32x32` image/video thumbnails even in Details mode.
fn ensure_home_thumbnails(app: &mut App) {
    for tab in &mut app.tabs {
        if tab.view.is_page() && tab.view.thumbs.is_none() {
            let svc = app.thumbnails.get_or_insert_with(|| {
                std::sync::Arc::new(reforge_shell::thumbnails::ThumbnailService::start(
                    thumb_notifier(),
                ))
            });
            tab.view.thumbs = Some(svc.clone());
        }
    }
}

fn settings_column_to_view(col: crate::settings::ColumnId) -> crate::view::Column {
    col
}

fn view_column_to_settings(col: crate::view::Column) -> crate::settings::ColumnId {
    col
}

fn capture_settings_snapshot(hwnd: HWND, app: &App) -> crate::settings::Settings {
    let mut wp = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: `hwnd` is our live window and `wp.length` is initialized.
    let live_window = unsafe {
        if GetWindowPlacement(hwnd, &mut wp).is_ok() {
            let r = wp.rcNormalPosition;
            Some(crate::settings::WindowRect {
                x: r.left,
                y: r.top,
                width: (r.right - r.left).max(320),
                height: (r.bottom - r.top).max(240),
                maximized: IsZoomed(hwnd).as_bool() || wp.showCmd == SW_SHOWMAXIMIZED.0 as u32,
            })
        } else {
            app.settings_state.window
        }
    };
    let window = app.fullscreen.normal_rect_for_save(live_window);
    let tabs = app
        .tabs
        .iter()
        .map(|t| crate::settings::SavedLocation::from(t.history.current()))
        .collect();
    let mut s = app.settings_state.clone();
    s.version = crate::settings::CURRENT_VERSION;
    s.window = window;
    s.tabs = tabs;
    s.active_tab = app.active;
    s.nav_width = (app.nav_width != crate::chrome::NAV_PANE_RIGHT).then_some(app.nav_width);
    s.preview_open = app.preview_open;
    s.preview_width = (app.preview_width != default_preview_width(&app.explorer_preferences))
        .then_some(app.preview_width);
    s
}

fn flush_settings_on_close(hwnd: HWND) {
    let pair = with_app(|app| {
        let saver = app.settings_saver.take()?;
        // Closed before the saved settings arrived: leave the file as it is.
        if app.settings_loader.is_some() {
            return None;
        }
        let snap = capture_settings_snapshot(hwnd, app);
        Some((saver, snap))
    })
    .flatten();
    if let Some((saver, snap)) = pair {
        saver.flush_save(snap);
    }
}

/// The pane width a window starts with: the one Explorer saved, so the pane opens as wide as
/// it does in Explorer, until the pane is resized here.
fn default_preview_width(prefs: &reforge_win::explorer_prefs::ExplorerPreferences) -> i32 {
    prefs.pane_width.unwrap_or(crate::preview::DEFAULT_WIDTH)
}

fn apply_settings_to_app(app: &mut App, loaded: crate::settings::LoadedSettings) {
    let mut s = loaded.settings;
    s.show_hidden = app.settings_state.show_hidden.or(s.show_hidden);
    s.show_extensions = app.settings_state.show_extensions.or(s.show_extensions);
    s.show_nav_pane = app.settings_state.show_nav_pane.or(s.show_nav_pane);
    s.compact_view = app.settings_state.compact_view.or(s.compact_view);
    s.item_checkboxes = app.settings_state.item_checkboxes.or(s.item_checkboxes);
    app.explorer_preferences = loaded.explorer_preferences;
    app.settings_state = s.clone();
    app.nav_width = s
        .nav_width
        .unwrap_or(crate::chrome::NAV_PANE_RIGHT)
        .clamp(crate::chrome::NAV_WIDTH_MIN, crate::chrome::NAV_WIDTH_MAX);
    app.preview_open = s.preview_open;
    app.right_pane = if std::env::args().any(|a| a == "--details-pane") {
        crate::details_pane::RightPaneMode::Details
    } else if s.preview_open {
        crate::details_pane::RightPaneMode::Preview
    } else {
        crate::details_pane::RightPaneMode::None
    };
    app.preview_width = s
        .preview_width
        .unwrap_or_else(|| default_preview_width(&app.explorer_preferences))
        .clamp(crate::preview::MIN_WIDTH, crate::preview::MAX_WIDTH);
    app.recompute_layout();
    app.applied_locations.clear();
    app.restore_locations.clear();
    if app.restore_saved_tabs && !s.tabs.is_empty() {
        let mut restored_tabs = Vec::new();
        for (index, saved) in s.tabs.iter().enumerate() {
            let loc = saved.to_location().search_root_location();
            let view = ListView::empty(match &loc {
                Location::Folder(path) => path,
                _ => "",
            });
            let title = app.frame.location_name(&loc);
            app.restore_locations.push((index, loc.clone()));
            restored_tabs.push(Tab {
                view,
                nav_mark: nav::drive_mark(&loc),
                nav_reveal: true,
                nav_scroll_px: 0,
                history: History::new(loc),
                title,
                icon: None,
                search: None,
            });
        }
        let active = s.active_tab.min(restored_tabs.len() - 1);
        app.tabs[app.active]
            .view
            .swap_shell(&mut restored_tabs[active].view);
        app.tabs = restored_tabs;
        app.active = active;
        app.watch = None;
        app.watch_missing_dir = None;
    }
    sync_folder_preferences(app);
    polish::update_visibility(app);
}

fn restore_deferred_locations(hwnd: HWND) {
    let Some((active, locations)) =
        with_app(|app| (app.active, std::mem::take(&mut app.restore_locations)))
    else {
        return;
    };
    for (index, location) in locations {
        let ready = with_app(|app| {
            if app
                .tabs
                .get(index)
                .is_none_or(|t| t.history.current() != &location)
            {
                return false;
            }
            activate(app, index);
            true
        })
        .unwrap_or(false);
        if ready {
            navigate_to(hwnd, location, None, false);
        }
    }
    let title = with_app(|app| {
        activate(app, active.min(app.tabs.len() - 1));
        app.tabs[app.active].title.clone()
    });
    if let Some(title) = title {
        set_title(hwnd, &title);
    }
    invalidate(hwnd);
}

fn apply_loaded_settings(hwnd: HWND) {
    let loaded = with_app(|app| app.settings_loader.as_mut().and_then(|l| l.try_take())).flatten();
    let Some(s) = loaded else { return };
    if let Some(wr) = s.settings.window {
        let (cx, cy, cw, ch) = crate::settings::clamp_to_monitors(wr.x, wr.y, wr.width, wr.height);
        // SAFETY: updates our own live window position/size and maximize state.
        unsafe {
            let _ = SetWindowPos(hwnd, None, cx, cy, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE);
            if wr.maximized {
                let _ = ShowWindow(hwnd, SW_SHOWMAXIMIZED);
            }
        }
    }
    let title = with_app(|app| {
        app.settings_loader = None;
        apply_settings_to_app(app, s);
        app.tabs[app.active].title.clone()
    });
    if let Some(t) = title {
        set_title(hwnd, &t);
    }
    invalidate(hwnd);
}

/// Open the window and run until it is closed.
pub fn run(
    dir: &str,
    width: i32,
    height: i32,
    settings_file: Option<std::path::PathBuf>,
    has_explicit_dir: bool,
    initial_search: Option<String>,
) -> R<()> {
    // The shell's cold start is the longest wait of all: begin the pane's lookup before anything else.
    crate::chrome::prefetch_nav();
    let settings_path = crate::settings::resolve_settings_path(settings_file.as_deref());
    let mut loader =
        crate::settings::SettingsLoader::start(settings_path.clone(), Some(settings_notifier()));
    crate::uitext::warm_up();
    let shell_start = nav::parse_typed(dir, &expand_env).filter(|l| match l {
        // The Fonts folder is a path, but its view is Windows' own: it starts like a shell page.
        Location::Folder(path) => reforge_win::namespace::is_fonts_path(path),
        _ => true,
    });
    // A namespace location (a `shell:` name, This PC, an archive) is listed in the background. Until
    // that arrives the window shows nothing, never the program's own working directory.
    let mut view = if shell_start.is_some() {
        ListView::empty("")
    } else {
        ListView::open(dir)?
    };
    // Start the icon thread first: its warm-up then overlaps with creating the window.
    view.enable_async_icons(icon_notifier());
    view.prefetch_type_names();
    let title = window_title(&reforge_shell::display_name(&view.dir));
    install(view)?;
    let initial_loaded = loader.try_take();
    let initial_placement = initial_loaded.as_ref().and_then(|s| s.settings.window);
    with_app(|app| {
        app.restore_saved_tabs = !has_explicit_dir;
        app.settings_saver = settings_path.map(crate::settings::SettingsSaver::start);
        if let Some(s) = initial_loaded {
            apply_settings_to_app(app, s);
        } else {
            app.settings_loader = Some(loader);
        }
    });
    let hwnd = create_window_with_placement(width, height, &title, initial_placement)?;
    SETTINGS_HWND.store(hwnd.0 as isize, std::sync::atomic::Ordering::SeqCst);
    // Check once in case the background loader finished during create_window.
    apply_loaded_settings(hwnd);
    if let Some(t) = with_app(|app| app.tabs[app.active].title.clone()) {
        set_title(hwnd, &t);
    }
    icons_window_ready(hwnd);
    let initial_select = crate::single::take_initial_select();
    if let Some(start) = shell_start {
        // The mark was made for the folder that stood in while the window came up. A window opened
        // on a page marks that page, and keeps it when going up.
        with_app(|app| app.tabs[app.active].nav_mark = Some(start.clone()));
        // The window's first location: nothing to go back to.
        places::start_at(hwnd, start, initial_select);
        with_app(sync_folder_preferences);
    } else if let Some(name) = initial_select {
        with_app(|app| {
            let layout = app.layout;
            app.view_mut().select_by_name(&name, layout);
        });
    }
    if let Some(query) = initial_search {
        let root = with_app(|app| {
            match app.tabs[app.active]
                .history
                .current()
                .search_root_location()
            {
                Location::Folder(path) => path,
                _ => String::new(),
            }
        })
        .unwrap_or_default();
        navigate_to(hwnd, Location::search(&root, &query), None, true);
    }
    let mut msg = MSG::default();
    // SAFETY: the standard message loop.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR) {
                // Include keys sent to child edits and shortcuts consumed before DispatchMessage.
                dnd::cancel_rename(hwnd);
                with_app(|app| app.tooltip.dismiss(hwnd));
            }
            if msg.message == WM_KEYDOWN
                && !key_down(VK_MENU.0)
                && (polish::shortcut(
                    hwnd,
                    msg.wParam.0 as u16,
                    false,
                    key_down(VK_CONTROL.0),
                    key_down(VK_SHIFT.0),
                ) || tab_key(
                    hwnd,
                    msg.wParam.0 as u16,
                    key_down(VK_CONTROL.0),
                    key_down(VK_SHIFT.0),
                ))
            {
                continue;
            }
            if hosted_view::pre_translate(hwnd, &msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

/// Repaint now and return how long the repaint took, in milliseconds.
#[allow(dead_code)]
fn paint_now(hwnd: HWND) -> f64 {
    let t = qpc();
    // SAFETY: forces an immediate WM_PAINT for our window.
    let _ = unsafe { RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_UPDATENOW) };
    ms_between(t, qpc())
}

fn press(hwnd: HWND, vk: u16) {
    // SAFETY: sends a key message to our own window; it is handled synchronously.
    let _ = unsafe { SendMessageW(hwnd, WM_KEYDOWN, Some(WPARAM(vk as usize)), Some(LPARAM(0))) };
}

/// Drive the real window with scripted input and report timings. Nothing here fakes the work:
/// keys and clicks go through the window procedure and each step ends with a real repaint.
pub fn autotest(dir: &str, width: i32, height: i32, out_png: &str) -> R<()> {
    crate::uitext::warm_up();
    let t_start = qpc();
    let mut view = ListView::open(dir)?;
    view.enable_async_icons(icon_notifier());
    let entries = view.listing.len();
    let t_read = qpc();
    install(view)?;
    let t_installed = qpc();
    let hwnd = create_window(width, height, "Reforge Explorer autotest")?;
    let t_window = qpc();
    icons_window_ready(hwnd);
    let first = paint_now(hwnd);
    let (frame_ms, list_ms, present_ms) = LAST_PAINT.with(|l| l.get());
    println!(
        "start-up pieces: frame objects {:.1} ms, window {:.1} ms, first paint {first:.1} ms (frame {frame_ms:.1}, list {list_ms:.1}, copy to screen {present_ms:.1})",
        ms_between(t_read, t_installed),
        ms_between(t_installed, t_window),
    );
    let us = |i: usize| {
        reforge_shell::SHELL_US[i].load(std::sync::atomic::Ordering::Relaxed) as f64 / 1000.0
    };
    println!(
        "shell calls during that first paint: icons by extension {:.1} ms, type names {:.1} ms, date and size text {:.1} ms, drawing icons {:.1} ms, generic stand-in icons {:.1} ms; drawing text (both paints) {:.1} ms",
        us(0),
        us(1),
        us(2),
        us(3),
        us(4),
        reforge_ui::TEXT_US.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1000.0
    );
    println!("folder: {dir}  entries: {entries}");
    println!(
        "read + sort (before the window exists): {:.1} ms",
        ms_between(t_start, t_read)
    );
    println!(
        "window + first paint:                   {:.1} ms (first paint {:.2} ms)",
        ms_between(t_read, qpc()),
        first
    );

    let step = |label: &str, f: &dyn Fn()| {
        let t = qpc();
        f();
        let paint = paint_now(hwnd);
        println!(
            "{label:42} {:7.2} ms total, repaint {paint:.2} ms",
            ms_between(t, qpc())
        );
    };
    let settle = |label: &str| {
        let t = qpc();
        while with_app(|a| a.tabs[a.active].view.pending_icons()).unwrap_or(0) > 0
            && ms_between(t, qpc()) < 3000.0
        {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let waited = ms_between(t, qpc());
        let repaint = paint_now(hwnd);
        println!(
            "{label:42} real icons all in after {waited:.1} ms more, final repaint {repaint:.2} ms"
        );
    };
    // The navigation pane's items come from a background thread: report when they are in.
    {
        let t = qpc();
        while !with_app(|a| a.frame.nav_ready()).unwrap_or(true) && ms_between(t, qpc()) < 3000.0 {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let waited = ms_between(t, qpc());
        let repaint = paint_now(hwnd);
        println!(
            "navigation pane items ready {waited:.1} ms after the first frame, repaint {repaint:.2} ms"
        );
    }
    settle("first screen");
    step("select next row (Down x3)", &|| {
        (0..3).for_each(|_| press(hwnd, VK_DOWN.0))
    });
    step("page down", &|| press(hwnd, VK_NEXT.0));
    step("end", &|| press(hwnd, VK_END.0));
    step("home", &|| press(hwnd, VK_HOME.0));
    step("wheel scroll 10 notches", &|| {
        for _ in 0..10 {
            // SAFETY: wheel message to our own window.
            let _ = unsafe {
                SendMessageW(
                    hwnd,
                    WM_MOUSEWHEEL,
                    Some(WPARAM(((-120i16) as u16 as usize) << 16)),
                    Some(LPARAM(0)),
                )
            };
        }
    });
    step("sort by size (click header)", &|| {
        on_click(hwnd, 850 - CONTENT_X, 148, false)
    });
    step("sort by name (click header)", &|| {
        on_click(hwnd, 400 - CONTENT_X, 148, false)
    });
    step("select first row and Enter (open folder)", &|| {
        press(hwnd, VK_HOME.0);
        press(hwnd, VK_RETURN.0);
    });
    settle("after opening a folder");
    step("go up (Alt+Up)", &|| cmd_up(hwnd));
    settle("after going up");
    step("go back (Backspace)", &|| press(hwnd, VK_BACK.0));
    step("go forward (Alt+Right)", &|| cmd_forward(hwnd));
    step("go up to the drive root, then up to This PC", &|| {
        // keep going up until there is no parent
        for _ in 0..40 {
            let done = with_app(|a| {
                let at = a.tabs[a.active].history.current();
                *at == Location::ThisPc || at.parent().is_none()
            });
            if done.unwrap_or(true) {
                break;
            }
            cmd_up(hwnd);
        }
    });
    let pc = with_app(|a| {
        (
            a.tabs[a.active].view.this_pc.as_ref().map(|d| d.len()),
            a.frame.location_name(&Location::ThisPc),
        )
    });
    println!(
        "this PC view: {:?} drives, named {:?}",
        pc.as_ref().and_then(|p| p.0),
        pc.map(|p| p.1)
    );
    paint_now(hwnd);
    with_app(|app| {
        parity::write_png(
            &out_png.replace(".png", "-thispc.png"),
            app.canvas.width as u32,
            app.canvas.height as u32,
            &app.canvas.to_rgba(),
        )
    })
    .transpose()?;
    step("type an address and press Enter", &|| {
        if let Some(loc) = nav::parse_typed(dir, &expand_env) {
            navigate_to(hwnd, loc, None, true);
        }
    });
    step("back to This PC (Alt+Left)", &|| cmd_back(hwnd));
    step("forward again (Alt+Right)", &|| cmd_forward(hwnd));
    let (rows, selected) = with_app(|a| {
        (
            a.tabs[a.active].view.listing.len(),
            a.tabs[a.active].view.selection.focus,
        )
    })
    .unwrap_or((0, None));
    println!("after navigation: {rows} entries, selected {selected:?}");
    with_app(|app| {
        parity::write_png(
            out_png,
            app.canvas.width as u32,
            app.canvas.height as u32,
            &app.canvas.to_rgba(),
        )
    })
    .transpose()?;
    println!("wrote {out_png}");
    // SAFETY: closing our own window ends the test.
    let _ = unsafe { DestroyWindow(hwnd) };
    Ok(())
}

/// Invisible-desktop CLI selftest helpers. Exercise the same window and handlers as normal use.
pub(crate) fn test_window(dir: &str) -> R<HWND> {
    BLOCK_SHELL_OPEN.with(|b| b.set(true));
    install(ListView::open(dir)?)?;
    create_window(700, 300, "Reforge file-work selftest")
}
pub(crate) fn test_window_sized(dir: &str, w: i32, h: i32) -> R<HWND> {
    BLOCK_SHELL_OPEN.with(|b| b.set(true));
    install(ListView::open(dir)?)?;
    create_window(w, h, "Reforge cmdbar selftest")
}
/// `--open-selftest` really starts a script: allow opening again for this thread.
pub(crate) fn test_allow_shell_open() {
    BLOCK_SHELL_OPEN.with(|b| b.set(false));
}

pub(crate) fn test_paint(hwnd: HWND) {
    FORCE_FULL_PAINT.with(|f| f.set(true));
    reforge_win::explorer_prefs::paint_diagnostic_window(hwnd);
}
pub(crate) fn test_click_cmdbar(hwnd: HWND, btn: CmdButton) -> bool {
    let rect = with_app(|app| app.frame.hits.cmdbar_rect(btn)).flatten();
    let Some(r) = rect else {
        return false;
    };
    let cx = (r.0 + r.2) / 2 - CONTENT_X;
    let cy = (r.1 + r.3) / 2;
    // SAFETY: sends a real mouse click through the window procedure on our own test window.
    unsafe {
        SendMessageW(
            hwnd,
            WM_LBUTTONDOWN,
            Some(WPARAM(1)),
            Some(LPARAM(((cy as u16 as isize) << 16) | (cx as u16 as isize))),
        );
    }
    true
}
pub(crate) fn test_cmdbar_state() -> Option<CommandBarState> {
    with_app(|app| app.cmdbar_state())
}
pub(crate) fn test_set_sort(col: crate::view::Column, asc: bool) {
    with_app(|app| app.view_mut().set_sort(col, asc));
}
pub(crate) fn test_listing_names() -> Vec<String> {
    with_app(|app| {
        (0..app.view().listing.len())
            .map(|i| app.view().listing.name(i))
            .collect()
    })
    .unwrap_or_default()
}
pub(crate) fn test_select(name: &str) {
    with_app(|a| a.tabs[a.active].view.select_by_name(name, a.layout));
}
pub(crate) fn test_navigate(dir: &std::path::Path) -> R<()> {
    with_app(|a| a.tabs[a.active].view.navigate(&dir.to_string_lossy())).transpose()?;
    Ok(())
}

pub(crate) fn test_watch_tick(hwnd: HWND) {
    // SAFETY: same notification handler as the real timer, sent only to our test window.
    unsafe {
        SendMessageW(hwnd, WM_TIMER, Some(WPARAM(WATCH_TIMER)), Some(LPARAM(0)));
    }
}
pub(crate) fn test_has_name(name: &str) -> bool {
    with_app(|a| {
        (0..a.tabs[a.active].view.listing.len())
            .any(|i| a.tabs[a.active].view.listing.name(i) == name)
    })
    .unwrap_or(false)
}

/// Sync legacy hover fields from the unified `HoverEngine`.
fn sync_hover_fields(app: &mut App) {
    use crate::hover::HoverTarget;
    app.hovered_cmd = match app.hover.current() {
        Some(HoverTarget::CmdButton(b)) => Some(b),
        _ => None,
    };
    app.frame.tabs.hover = match app.hover.current() {
        Some(HoverTarget::Tab(h)) => Some(h),
        _ => None,
    };
}

/// Immediately clear hover state and stop `HOVER_ANIM_TIMER` (on scroll, resize, navigation, tab switch).
fn clear_hover(hwnd: HWND) {
    with_app(|app| app.tooltip.dismiss(hwnd));
    let stop = with_app(|app| {
        app.hover.clear();
        sync_hover_fields(app);
        let was_active = app.hover_timer_active;
        app.hover_timer_active = false;
        app.hover_last_tick = None;
        was_active
    })
    .unwrap_or(false);
    if stop {
        // SAFETY: stops only our own hover animation timer.
        unsafe {
            let _ = KillTimer(Some(hwnd), HOVER_ANIM_TIMER);
        }
    }
}

/// Apply a hover state change: kick the first transition frame, start/stop timer, and invalidate only the dirty rect.
fn apply_hover_change(
    hwnd: HWND,
    app: &mut App,
    res: crate::hover::SetResult,
) -> (Option<crate::hover::DirtyRect>, Option<bool>) {
    if !res.changed {
        return (None, None);
    }
    sync_hover_fields(app);
    let mut dirty = res.dirty;
    let keep = if res.needs_timer {
        let kick = app.hover.tick(10.0);
        if let Some(kd) = kick.dirty {
            dirty = crate::hover::union_rect(dirty, kd);
        }
        kick.keep_running
    } else {
        false
    };
    let timer_cmd = if keep && !app.hover_timer_active {
        app.hover_timer_active = true;
        app.hover_last_tick = Some(std::time::Instant::now());
        Some(true)
    } else if !keep && app.hover_timer_active {
        app.hover_timer_active = false;
        app.hover_last_tick = None;
        Some(false)
    } else {
        if keep {
            app.hover_last_tick = Some(std::time::Instant::now());
        }
        None
    };
    let _ = hwnd;
    (dirty, timer_cmd)
}

fn finish_hover_update(
    hwnd: HWND,
    dirty: Option<crate::hover::DirtyRect>,
    timer_cmd: Option<bool>,
) {
    match timer_cmd {
        Some(true) => {
            // SAFETY: starts the 16 ms hover fade timer on our live window.
            unsafe {
                let _ = SetTimer(Some(hwnd), HOVER_ANIM_TIMER, HOVER_TIMER_MS, None);
            }
        }
        Some(false) => {
            // SAFETY: immediately kills our hover fade timer when all slots settle.
            unsafe {
                let _ = KillTimer(Some(hwnd), HOVER_ANIM_TIMER);
            }
        }
        None => {}
    }
    if let Some(rc) = dirty {
        invalidate_ref_rect(hwnd, rc);
    }
}

/// Unified O(1) mouse-move hover handler for both client and non-client areas.
fn update_hover(hwnd: HWND, rx: i32, ry: i32, nonclient: bool) {
    let (need_track, dirty, timer_cmd, sc_dirty) = with_app(|app| {
        let need_track = if nonclient {
            let need = !app.nc_mouse_tracked;
            app.nc_mouse_tracked = true;
            need
        } else {
            let need = !app.mouse_tracked;
            app.mouse_tracked = true;
            need
        };
        let sc_dirty = if !nonclient {
            let sc_hover = app.frame.hits.in_search_clear(rx, ry);
            if sc_hover != app.frame.search_clear_hover {
                app.frame.search_clear_hover = sc_hover;
                app.frame.hits.search_clear
            } else {
                None
            }
        } else {
            None
        };
        let next = app.resolve_hover(rx, ry, nonclient);
        let res = app.hover.set_target(next);
        let (dirty, timer_cmd) = apply_hover_change(hwnd, app, res);
        (need_track, dirty, timer_cmd, sc_dirty)
    })
    .unwrap_or((false, None, None, None));
    if let Some(rc) = sc_dirty {
        invalidate_ref_rect(hwnd, rc);
    }
    if need_track {
        reforge_win::frame::track_leave(hwnd, nonclient);
    }
    finish_hover_update(hwnd, dirty, timer_cmd);
}

/// Unified mouse-leave handler: starts smooth fade-out for client or non-client hover targets.
fn leave_hover(hwnd: HWND, nonclient: bool) {
    let (dirty, timer_cmd, sc_dirty) = with_app(|app| {
        let sc_dirty = if !nonclient && app.frame.search_clear_hover {
            app.frame.search_clear_hover = false;
            app.frame.hits.search_clear
        } else {
            None
        };
        if nonclient {
            app.nc_mouse_tracked = false;
        } else {
            app.mouse_tracked = false;
        }
        let res = app.hover.leave_if(|t| t.is_nonclient() == nonclient);
        let (dirty, timer_cmd) = apply_hover_change(hwnd, app, res);
        (dirty, timer_cmd, sc_dirty)
    })
    .unwrap_or((None, None, None));
    if let Some(rc) = sc_dirty {
        invalidate_ref_rect(hwnd, rc);
    }
    finish_hover_update(hwnd, dirty, timer_cmd);
}

/// 60 Hz hover animation tick: advances active slots, invalidates only dirty rects, and kills timer when idle.
fn on_hover_timer(hwnd: HWND) {
    let (dirty, stop_timer) = with_app(|app| {
        let now = std::time::Instant::now();
        let elapsed_ms = app
            .hover_last_tick
            .map_or(16.0, |prev| prev.elapsed().as_secs_f32() * 1000.0);
        app.hover_last_tick = Some(now);
        // Real OS 16 ms ticks run ~15.6 ms apart; synthetic WM_TIMER calls in tests advance 16 ms.
        let dt_ms = if elapsed_ms < 8.0 {
            16.0
        } else {
            elapsed_ms.min(50.0)
        };
        let tick = app.hover.tick(dt_ms);
        let stop = !tick.keep_running;
        if stop {
            app.hover_timer_active = false;
            app.hover_last_tick = None;
        }
        (tick.dirty, stop)
    })
    .unwrap_or((None, true));
    if stop_timer {
        // SAFETY: kills only our own hover animation timer once all slots settle.
        unsafe {
            let _ = KillTimer(Some(hwnd), HOVER_ANIM_TIMER);
        }
    }
    if let Some(rc) = dirty {
        invalidate_ref_rect(hwnd, rc);
    }
}

/// Selftest hooks for `hover_test.rs`.
pub(crate) fn test_update_window(hwnd: HWND) {
    // SAFETY: paints only the currently invalidated dirty rect of our test window.
    let _ = unsafe { UpdateWindow(hwnd) };
}

pub(crate) fn test_full_paint_ms(hwnd: HWND) -> f64 {
    paint_now(hwnd)
}

pub(crate) fn test_hover_stats() -> Option<(u64, f64, bool, bool, bool)> {
    with_app(|app| {
        (
            app.paint_count,
            app.last_paint_total_ms,
            app.last_paint_was_partial,
            app.hover_timer_active,
            app.hover.is_active(),
        )
    })
}

pub(crate) fn test_set_view_mode(hwnd: HWND, mode: crate::settings::ViewMode) {
    with_app(|app| set_view_mode_and_save(hwnd, app, mode));
    invalidate(hwnd);
}

pub(crate) fn test_wait_nav_ready(hwnd: HWND) {
    let t = qpc();
    while !with_app(|a| a.frame.nav_ready()).unwrap_or(true) && ms_between(t, qpc()) < 3000.0 {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    paint_now(hwnd);
}

pub(crate) fn test_back(hwnd: HWND) {
    cmd_back(hwnd);
}

pub(crate) fn test_switch_tab(hwnd: HWND, index: usize) {
    tab_action(hwnd, TabHit::Tab(index));
}

pub(crate) fn test_close_active_tab(hwnd: HWND) {
    if let Some(i) = with_app(|app| app.active) {
        tab_action(hwnd, TabHit::CloseTab(i));
    }
    paint_now(hwnd);
}

/// Add a tab that shows the folder of the current one (a new tab normally opens Start, which
/// loads asynchronously; the tests want a second tab they can drive at once).
pub(crate) fn test_add_tab(hwnd: HWND) {
    let loc = with_app(|app| app.tabs[app.active].history.current().clone());
    tab_action(hwnd, TabHit::Add);
    if let Some(loc) = loc {
        // Start the new tab's history at that folder, so Back stays disabled like in a fresh tab.
        with_app(|app| {
            let active = app.active;
            app.tabs[active].history = History::new(loc);
        });
        places::show_current(hwnd);
    }
    paint_now(hwnd);
}

/// Reference-coordinate sample points `(client_x, client_y, sample_ref_rect)` for every hover region.
#[allow(clippy::type_complexity)]
pub(crate) fn test_hover_targets() -> Option<Vec<(&'static str, i32, i32, Rect, bool)>> {
    with_app(|app| {
        let mut out = Vec::new();
        let (right, bottom) = app.extent();
        let layout = app.layout;
        // Details row 0 (unselected)
        let row0_y = crate::view::ROWS_TOP + crate::density::row_h() / 2;
        let row0_rx = layout.left + 120;
        out.push((
            "details_row",
            row0_rx - CONTENT_X,
            row0_y,
            (
                layout.left + 14,
                crate::view::ROWS_TOP + 1,
                layout.left + 300,
                crate::view::ROWS_TOP + 25,
            ),
            false,
        ));
        // Column header 0 (Name)
        let hdr_y = crate::view::HEADER_LINE_Y + 12;
        let hdr_rx = layout.left + 80;
        out.push((
            "column_header",
            hdr_rx - CONTENT_X,
            hdr_y,
            (
                layout.left,
                crate::view::HEADER_LINE_Y + 1,
                layout.left + 200,
                crate::view::HEADER_LINE_Y + 26,
            ),
            false,
        ));
        // Nav pane row 0
        if app.frame.nav_row_count() > 0 {
            let nav_y = crate::density::nav_rows_top() + crate::density::nav_row_h() / 2;
            let nav_rx = CONTENT_X + 80;
            out.push((
                "nav_row",
                nav_rx - CONTENT_X,
                nav_y,
                (
                    10,
                    crate::density::nav_rows_top(),
                    app.frame.nav_right - 4,
                    crate::density::nav_rows_top() + crate::density::nav_row_h(),
                ),
                false,
            ));
        }
        // Nav button (Refresh is always enabled)
        if let Some((r, _)) = app
            .frame
            .hits
            .buttons
            .iter()
            .find(|(_, b)| *b == Button::Refresh)
        {
            let cx = (r.0 + r.2) / 2;
            let cy = (r.1 + r.3) / 2;
            out.push(("nav_button_refresh", cx - CONTENT_X, cy, *r, false));
        }
        // Breadcrumb 0
        if let Some((r, _)) = app.frame.hits.crumbs.first() {
            let cx = (r.0 + r.2) / 2;
            let cy = (r.1 + r.3) / 2;
            out.push(("breadcrumb", cx - CONTENT_X, cy, *r, false));
        }
        // Address field empty area (right side of address field)
        let addr = app.frame.hits.address;
        if addr.2 - addr.0 > 40 {
            let cx = addr.2 - 20;
            let cy = (addr.1 + addr.3) / 2;
            out.push(("address_field", cx - CONTENT_X, cy, addr, false));
        }
        // Search field
        let search = app.frame.hits.search;
        if search.2 - search.0 > 40 {
            let cx = (search.0 + search.2) / 2;
            let cy = (search.1 + search.3) / 2;
            out.push(("search_field", cx - CONTENT_X, cy, search, false));
        }
        // Command bar button (New is enabled)
        if let Some(r) = app.frame.hits.cmdbar_rect(CmdButton::New) {
            let cx = (r.0 + r.2) / 2;
            let cy = (r.1 + r.3) / 2;
            out.push(("cmdbar_new", cx - CONTENT_X, cy, r, false));
        }
        // Inactive tab (if >= 2 tabs)
        if app.frame.tabs.geometry.tabs.len() >= 2 {
            let inactive = if app.active == 0 { 1 } else { 0 };
            let r = app.frame.tabs.geometry.tabs[inactive];
            out.push((
                "inactive_tab",
                r.0 + 40 - CONTENT_X,
                (r.1 + r.3) / 2,
                r,
                false,
            ));
        }
        // Tab close 'x' on active tab
        if let Some(r) = app
            .frame
            .tabs
            .geometry
            .hit_rect(TabHit::CloseTab(app.active))
        {
            out.push((
                "tab_close",
                (r.0 + r.2) / 2 - CONTENT_X,
                (r.1 + r.3) / 2,
                r,
                false,
            ));
        }
        // '+' Add tab button
        let add = app.frame.tabs.geometry.add;
        if add.2 > add.0 + 6 {
            out.push((
                "tab_add",
                (add.0 + add.2) / 2 - CONTENT_X,
                (add.1 + add.3) / 2,
                add,
                false,
            ));
        }
        // Close window caption button (non-client)
        let close_cap = app.frame.tabs.geometry.captions[2];
        out.push((
            "caption_close",
            (close_cap.0 + close_cap.2) / 2 - CONTENT_X,
            (close_cap.1 + close_cap.3) / 2,
            close_cap,
            true,
        ));
        // Status bar Large Icons view button (index 1)
        if let Some((_, r)) = Frame::status_view_hit(right, bottom, right - 16, bottom - 12) {
            out.push((
                "status_view_btn",
                (r.0 + r.2) / 2 - CONTENT_X,
                (r.1 + r.3) / 2,
                r,
                false,
            ));
        }
        out
    })
}

/// Move the window's only asynchronous icon service along with the active view.
pub(crate) fn activate(app: &mut App, index: usize) {
    if index == app.active || index >= app.tabs.len() {
        return;
    }
    crate::col_filter_ui::close();
    let current_nav_scroll = app.frame.nav_scroll_px();
    let incoming_nav_scroll = app.tabs[index].nav_scroll_px;
    let max_nav_scroll = if app.frame.nav_ready() {
        crate::nav_tree::nav_max_scroll(app.frame.nav_row_count(), app.layout.bottom)
    } else {
        incoming_nav_scroll.max(0)
    };
    let next_nav_scroll = crate::tabs::transfer_nav_scroll(
        &mut app.tabs[app.active].nav_scroll_px,
        incoming_nav_scroll,
        current_nav_scroll,
        max_nav_scroll,
    );
    app.frame.clear_nav_reveal();
    app.frame
        .restore_nav_scroll(next_nav_scroll, app.layout.bottom);
    let (a, b) = if index < app.active {
        let (left, right) = app.tabs.split_at_mut(app.active);
        (&mut left[index].view, &mut right[0].view)
    } else {
        let (left, right) = app.tabs.split_at_mut(index);
        (&mut left[app.active].view, &mut right[0].view)
    };
    a.swap_shell(b);
    if let Some(thumbs) = &app.thumbnails {
        thumbs.cancel_pending();
    }
    app.active = index;
    app.frame.nav_mark = app.tabs[index].nav_mark.clone();
    if app.hosted_kind().is_some() {
        hosted_view::note_navigated();
    }
    app.watch = None;
    app.watch_missing_dir = None;
    app.hover.clear();
    sync_hover_fields(app);
    app.type_ahead.reset();
    app.rubber_band.cancel();
    app.tabs[index].view.clamp_scroll(app.layout);
    sync_folder_preferences(app);
}

fn tab_drag_motion(hwnd: HWND, x: i32, y: i32) -> bool {
    with_app(|app| {
        if !app.tab_drag.is_active() {
            return false;
        }
        if let Some((from, to)) = app.tab_drag.motion(&app.frame.tabs.geometry, x, y) {
            // The complete Tab moves, so the active view keeps its shell service without swap_shell.
            let tab = app.tabs.remove(from);
            app.tabs.insert(to, tab);
            app.active = crate::tabs::moved_index(app.active, from, to);
            if from < app.applied_locations.len() && to < app.applied_locations.len() {
                let location = app.applied_locations.remove(from);
                app.applied_locations.insert(to, location);
            }
            for (index, _) in &mut app.restore_locations {
                *index = crate::tabs::moved_index(*index, from, to);
            }
            app.hover.clear();
            sync_hover_fields(app);
            invalidate(hwnd);
        }
        true
    })
    .unwrap_or(false)
}

fn tear_out_tab(hwnd: HWND, index: usize) {
    if filework::is_diagnostic() {
        return;
    }
    let Some(arg) = with_app(|app| {
        if app.tabs.len() <= 1 {
            return None;
        }
        let tab = app.tabs.get(index)?;
        Some(crate::tabs::tear_out_args(tab.history.current()))
    })
    .flatten() else {
        return;
    };
    match std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(arg).spawn())
    {
        Ok(_) => tab_action(hwnd, TabHit::CloseTab(index)),
        Err(error) => eprintln!("Tear out tab: {error}"),
    }
}

/// Where a new tab opens: Start, like stock.
const NEW_TAB_LOCATION: &str = "shell:Home";

pub(crate) fn tab_action(hwnd: HWND, hit: TabHit) {
    dnd::cancel_rename(hwnd);
    filework::finish_rename(true);
    close_edit(hwnd);
    search::close_edit(hwnd);
    let mut new_tab_needs_show = false;
    let close_window = with_app(|app| {
        match hit {
            TabHit::Tab(i) => activate(app, i),
            // One tab's width per click (stock's own step is not measured).
            TabHit::ScrollLeft | TabHit::ScrollRight => {
                let step = crate::tabs::MIN_TAB_W;
                let now = app.frame.tabs.geometry.scroll;
                app.frame.tabs.scroll = if hit == TabHit::ScrollLeft {
                    (now - step).max(0)
                } else {
                    now + step
                };
            }
            TabHit::Add => {
                // Stock opens a new tab on Start (measured 2026-12-19), not on the current folder.
                let loc = Location::Shell(NEW_TAB_LOCATION.into());
                let Ok(mut view) = ListView::open(".") else {
                    return false;
                };
                new_tab_needs_show = true;
                view.saved_columns = app.settings_state.columns_for(&loc);
                let (mode, sort) = app.settings_state.prefs_for(&loc);
                let group_by = app.settings_state.group_by_for(&loc);
                ensure_thumbnails(app, mode);
                view.set_sort(settings_column_to_view(sort.column), sort.ascending);
                view.set_group_by(group_by);
                view.set_view_mode(mode, app.layout);
                view.thumbs.clone_from(&app.thumbnails);
                polish::apply_visibility(
                    &mut view,
                    polish::visibility(&app.settings_state, app.explorer_preferences),
                    app.layout,
                );
                let title = app.frame.location_name(&loc);
                app.tabs.push(Tab {
                    view,
                    nav_mark: nav::drive_mark(&loc),
                    nav_reveal: true,
                    nav_scroll_px: 0,
                    history: History::new(loc),
                    title,
                    icon: None,
                    search: None,
                });
                activate(app, app.tabs.len() - 1);
            }
            TabHit::CloseTab(i) if i < app.tabs.len() => {
                if app.tabs.len() == 1 {
                    return true;
                }
                if i == app.active {
                    activate(app, if i == 0 { 1 } else { i - 1 });
                }
                let closed = app.tabs.remove(i);
                if i < app.applied_locations.len() {
                    app.applied_locations.remove(i);
                }
                app.closed_tabs.push(closed.history.current().clone());
                if i < app.active {
                    app.active -= 1;
                }
            }
            TabHit::Minimize | TabHit::Maximize | TabHit::CloseWindow => return false,
            _ => {}
        }
        false
    })
    .unwrap_or(false);
    if new_tab_needs_show {
        places::show_current(hwnd);
    }
    if let Some(title) = with_app(|app| app.tabs[app.active].title.clone()) {
        set_title(hwnd, &title);
    }
    if close_window {
        // SAFETY: posts a close only to this application window.
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    let native = match hit {
        TabHit::Minimize => Some(HTMINBUTTON),
        TabHit::Maximize => Some(HTMAXBUTTON),
        TabHit::CloseWindow => Some(HTCLOSE),
        _ => None,
    };
    if let Some(hit) = native {
        reforge_win::frame::caption_action(hwnd, hit);
    }
    invalidate(hwnd);
}

pub(crate) fn close_other_tabs(hwnd: HWND, keep_idx: usize) {
    filework::finish_rename(true);
    close_edit(hwnd);
    search::close_edit(hwnd);
    with_app(|app| {
        if keep_idx >= app.tabs.len() || app.tabs.len() <= 1 {
            return;
        }
        if app.active != keep_idx {
            activate(app, keep_idx);
        }
        let mut kept = None;
        for (i, tab) in app.tabs.drain(..).enumerate() {
            if i == keep_idx {
                kept = Some(tab);
            } else {
                app.closed_tabs.push(tab.history.current().clone());
            }
        }
        if let Some(tab) = kept {
            app.tabs.push(tab);
        }
        app.active = 0;
    });
    if let Some(title) = with_app(|app| app.tabs[app.active].title.clone()) {
        set_title(hwnd, &title);
    }
    invalidate(hwnd);
}

pub(crate) fn close_tabs_right(hwnd: HWND, keep_idx: usize) {
    filework::finish_rename(true);
    close_edit(hwnd);
    search::close_edit(hwnd);
    with_app(|app| {
        if keep_idx + 1 >= app.tabs.len() {
            return;
        }
        if app.active > keep_idx {
            activate(app, keep_idx);
        }
        for tab in app.tabs.drain((keep_idx + 1)..) {
            app.closed_tabs.push(tab.history.current().clone());
        }
    });
    if let Some(title) = with_app(|app| app.tabs[app.active].title.clone()) {
        set_title(hwnd, &title);
    }
    invalidate(hwnd);
}

fn tab_key(hwnd: HWND, vk: u16, ctrl: bool, shift: bool) -> bool {
    if !ctrl {
        return false;
    }
    let hit = match vk {
        x if x == b'T' as u16 => TabHit::Add,
        x if x == b'W' as u16 => TabHit::CloseTab(with_app(|a| a.active).unwrap_or(0)),
        9 => TabHit::Tab(
            with_app(|a| {
                if shift {
                    (a.active + a.tabs.len() - 1) % a.tabs.len()
                } else {
                    (a.active + 1) % a.tabs.len()
                }
            })
            .unwrap_or(0),
        ),
        x if !shift && (b'1' as u16..=b'9' as u16).contains(&x) => TabHit::Tab(
            with_app(|a| {
                if x == b'9' as u16 {
                    a.tabs.len() - 1
                } else {
                    (x - b'1' as u16) as usize
                }
            })
            .unwrap_or(0),
        ),
        _ => return false,
    };
    tab_action(hwnd, hit);
    true
}

/// Exercise real custom-frame messages and tab ownership on the invisible desktop.
pub fn frame_selftest(dir: &str, out: &str) -> R<()> {
    install(ListView::open(dir)?)?;
    with_app(|a| a.tabs[0].view.enable_async_icons(icon_notifier()));
    let hwnd = create_window(1100, 650, "Reforge frame selftest")?;
    icons_window_ready(hwnd);
    paint_now(hwnd);
    let original = with_app(|a| {
        let v = &mut a.tabs[0].view;
        v.select(0, a.layout);
        v.scroll_by(28, a.layout);
        (
            a.tabs[0].history.current().clone(),
            a.tabs[0].view.selection.rows.clone(),
            a.tabs[0].view.scroll_px,
        )
    })
    .ok_or("app missing")?;
    let click = |x: i32, y: i32| {
        // SAFETY: sends a client click only to our test window.
        unsafe {
            SendMessageW(
                hwnd,
                WM_LBUTTONDOWN,
                Some(WPARAM(0)),
                Some(LPARAM(((y as u32) << 16 | x as u32) as isize)),
            );
        }
        paint_now(hwnd);
    };
    let timed = |label: &str, f: &dyn Fn()| {
        let t = qpc();
        f();
        paint_now(hwnd);
        println!("frame selftest {label}: {:.3} ms", ms_between(t, qpc()));
    };
    timed("add via + click", &|| click(279 - CONTENT_X, 24));
    // A new tab opens Start, as stock's does; go to the first tab's folder for the steps below.
    assert!(
        with_app(|a| a.tabs.len() == 2
            && a.active == 1
            && a.tabs[1].history.current() == &Location::Shell("shell:Home".into()))
        .unwrap_or(false)
    );
    assert!(navigate_to(hwnd, original.0.clone(), None, true));
    paint_now(hwnd);
    assert!(
        with_app(|a| a.tabs[1].history.current() == &original.0).unwrap_or(false),
        "second tab should show the first tab's folder"
    );
    timed("navigate second via Up click", &|| {
        click(131 - CONTENT_X, 64)
    });
    let second = with_app(|a| a.tabs[1].history.current().clone()).ok_or("app missing")?;
    assert_ne!(second, original.0);
    timed("switch first tab via click", &|| click(48 - CONTENT_X, 24));
    assert!(
        with_app(|a| a.active == 0
            && a.tabs[0].history.current() == &original.0
            && a.tabs[0].view.selection.rows == original.1
            && a.tabs[0].view.scroll_px == original.2
            && !a.tabs[0].history.can_back())
        .unwrap_or(false)
    );
    timed("switch second tab", &|| {
        reforge_win::frame::test_key(hwnd, 9, true, false).unwrap();
    });
    assert!(
        with_app(|a| a.active == 1
            && a.tabs[1].history.current() == &second
            && a.tabs[1].history.can_back())
        .unwrap_or(false)
    );
    timed("close second via x click", &|| {
        let r = with_app(|a| a.frame.tabs.geometry.tabs[1]).unwrap();
        click(r.2 - 20 - CONTENT_X, 24);
    });
    assert!(
        with_app(|a| a.tabs.len() == 1
            && a.active == 0
            && a.tabs[0].history.current() == &original.0
            && a.tabs[0].view.selection.rows == original.1
            && a.tabs[0].view.scroll_px == original.2)
        .unwrap_or(false)
    );
    // Modifier handler is shared with WM_KEYDOWN. Physical key state is not changed on the PC.
    timed("Ctrl+T handler", &|| {
        reforge_win::frame::test_key(hwnd, b'T' as u16, true, false).unwrap();
    });
    timed("Ctrl+Shift+Tab handler", &|| {
        reforge_win::frame::test_key(hwnd, 9, true, true).unwrap();
    });
    assert_eq!(with_app(|a| a.active), Some(0));
    timed("Ctrl+9 handler", &|| {
        reforge_win::frame::test_key(hwnd, b'9' as u16, true, false).unwrap();
    });
    assert_eq!(with_app(|a| a.active), Some(1));
    timed("Ctrl+1 handler", &|| {
        reforge_win::frame::test_key(hwnd, b'1' as u16, true, false).unwrap();
    });
    assert_eq!(with_app(|a| a.active), Some(0));
    timed("close inactive tab", &|| {
        tab_action(hwnd, TabHit::CloseTab(1))
    });
    assert_eq!(with_app(|a| a.tabs.len()), Some(1));
    timed("add two tabs via Ctrl+T", &|| {
        reforge_win::frame::test_key(hwnd, b'T' as u16, true, false).unwrap();
        reforge_win::frame::test_key(hwnd, b'T' as u16, true, false).unwrap();
    });
    click(131 - CONTENT_X, 64);
    let last_location = with_app(|a| a.tabs[2].history.current().clone()).unwrap();
    timed("close inactive tab before active", &|| {
        let r = with_app(|a| a.frame.tabs.geometry.tabs[1]).unwrap();
        click(r.2 - 20 - CONTENT_X, 24);
    });
    assert!(
        with_app(|a| a.tabs.len() == 2
            && a.active == 1
            && a.tabs[1].history.current() == &last_location)
        .unwrap_or(false)
    );
    timed("close active tab via Ctrl+W", &|| {
        reforge_win::frame::test_key(hwnd, b'W' as u16, true, false).unwrap()
    });
    assert!(
        with_app(|a| a.tabs.len() == 1
            && a.active == 0
            && a.tabs[0].view.selection.rows == original.1
            && a.tabs[0].view.scroll_px == original.2
            && a.tabs[0].history.current() == &original.0)
        .unwrap_or(false)
    );
    timed("create address editor", &|| start_edit(hwnd));
    assert!(with_app(|a| a.edit.is_some()).unwrap_or(false));
    close_edit(hwnd);
    let size = with_app(|a| a.client).unwrap();
    for (x, y, hit) in [
        (48 - CONTENT_X, 24, HTCLIENT),
        (279 - CONTENT_X, 24, HTCLIENT),
        (500, 24, HTCAPTION),
        (size.0 - 69, 15, HTMAXBUTTON),
        (500, 1, HTTOP),
    ] {
        assert_eq!(reforge_win::frame::test_hit(hwnd, x, y).0, hit as isize);
    }
    let t = qpc();
    while !with_app(|a| a.frame.nav_ready()).unwrap_or(true) && ms_between(t, qpc()) < 3000.0 {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    paint_now(hwnd);
    with_app(|a| {
        parity::write_png(
            &out.replace(".png", "-canvas.png"),
            size.0 as u32,
            size.1 as u32,
            &a.canvas.to_rgba(),
        )
    })
    .transpose()?;
    let capture = Canvas::new(size.0, size.1)?;
    let printed = reforge_win::frame::capture_client(hwnd, capture.hdc());
    if !printed {
        return Err("PrintWindow failed".into());
    }
    assert!(capture.pixels().iter().any(|p| p & 0x00ffffff == 0x1f1f1f));
    parity::write_png(out, size.0 as u32, size.1 as u32, &capture.to_rgba())?;
    let differences = with_app(|a| {
        capture
            .pixels()
            .iter()
            .zip(a.canvas.pixels())
            .filter(|(p, q)| (*p & 0xffffff) != (*q & 0xffffff))
            .count()
    })
    .unwrap();
    println!("frame selftest capture: {differences} client pixels differ from the painted bitmap");
    let outer = reforge_win::frame::window_size(hwnd)?;
    let full = Canvas::new(outer.0, outer.1)?;
    assert!(reforge_win::frame::capture_window(hwnd, full.hdc()));
    parity::write_png(
        &out.replace(".png", "-outer.png"),
        outer.0 as u32,
        outer.1 as u32,
        &full.to_rgba(),
    )?;
    // Force glass once on the same invisible desktop to record why fallback is used there.
    with_app(|a| a.frame.tabs.glass = true);
    paint_now(hwnd);
    let glass = Canvas::new(size.0, size.1)?;
    assert!(reforge_win::frame::capture_client(hwnd, glass.hdc()));
    parity::write_png(
        &out.replace(".png", "-glass.png"),
        size.0 as u32,
        size.1 as u32,
        &glass.to_rgba(),
    )?;
    with_app(|a| a.frame.tabs.glass = false);
    paint_now(hwnd);
    println!("frame selftest: state intact; PrintWindow {size:?} saved to {out}");
    assert!(reforge_win::frame::test_caption_cancel(hwnd));
    timed("maximize caption message", &|| {
        reforge_win::frame::test_caption(hwnd, HTMAXBUTTON)
    });
    assert!(reforge_win::frame::maximized(hwnd));
    timed("restore caption message", &|| {
        reforge_win::frame::test_caption(hwnd, HTMAXBUTTON)
    });
    assert!(!reforge_win::frame::maximized(hwnd));
    reforge_win::frame::test_key(hwnd, b'W' as u16, true, false)?;
    assert!(reforge_win::frame::test_last_close(hwnd));
    println!("frame selftest: native maximize/restore and last-tab Ctrl+W passed");
    Ok(())
}

/// For the single-instance selftest: tab count, active tab, its folder, and the focused item's name.
pub(crate) fn test_tabs() -> Option<(usize, usize, String, Option<String>)> {
    with_app(|app| {
        let v = app.view();
        let focus = v.selection.focus.map(|i| v.listing.name(i));
        (app.tabs.len(), app.active, v.dir.clone(), focus)
    })
}

/// For selftests: destroy the test window.
pub(crate) fn test_close(hwnd: HWND) {
    // SAFETY: destroys our own test window.
    let _ = unsafe { DestroyWindow(hwnd) };
}

pub(crate) fn test_icons_ready(hwnd: HWND) {
    icons_window_ready(hwnd);
}

pub(crate) fn test_canvas_pixels() -> Option<(i32, i32, Vec<u32>)> {
    with_app(|app| {
        (
            app.canvas.width,
            app.canvas.height,
            app.canvas.pixels().to_vec(),
        )
    })
}
