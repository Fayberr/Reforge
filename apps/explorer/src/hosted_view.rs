//! Windows' own view for the folders Reforge cannot list as files: Control Panel, Fonts, Network
//! Connections, Printers, Network (`reforge_win::hosted_kind` decides which).
//!
//! Included as `window::hosted_view` to share the window's private state. A folder that needs its
//! own view is read as an empty listing (names, breadcrumbs and parent only); the tab then shows
//! an `IExplorerBrowser` child window over the list pane, with Reforge's tabs, address bar and
//! command bar around it.
//!
//! The active tab owns at most one browser. Reforge routes the browser's navigation requests
//! through its own history. Shell verbs which launch outside the browser stay with Windows.
//! Reconciliation runs in a posted window message, outside paint and all App borrows: shell
//! calls can pump messages even while creating or destroying the view.
use super::*;
use reforge_win::{
    hosted_kind::HostKind,
    hosted_view::{Event, HostedBrowser},
};
use std::{cell::Cell, rc::Rc};
use windows::Win32::{
    Graphics::Gdi::ExcludeClipRect,
    UI::{
        Input::KeyboardAndMouse::{GetFocus, VK_F3, VK_F11},
        WindowsAndMessaging::{GetClassNameW, MSG},
    },
};

#[path = "hosted_test.rs"]
mod hosted_test;
pub(crate) use hosted_test::selftest;

/// Posted by the browser when it has an event for the window.
pub(crate) const WM_APP_HOSTED: u32 = WM_APP + 12;

struct Slot {
    browser: Rc<HostedBrowser>,
    /// The encoded item ID the browser shows.
    target: String,
    tab: usize,
    kind: HostKind,
    rect: RECT,
}

thread_local! {
    static SLOT: RefCell<Option<Slot>> = const { RefCell::new(None) };
    /// Where the browser covers the window, so the canvas is not drawn over it.
    static COVER: Cell<Option<RECT>> = const { Cell::new(None) };
    /// The item count of the view, for the status bar of the pages that have one.
    static COUNT: Cell<Option<usize>> = const { Cell::new(None) };
    /// A navigation result arrived for the active tab: browse again even to the same folder
    /// (Refresh, or the same page reached again).
    static STALE: Cell<bool> = const { Cell::new(false) };
    /// The browser reported the navigation we asked for as complete.
    static LOADED: Cell<bool> = const { Cell::new(false) };
    static BUSY: Cell<bool> = const { Cell::new(false) };
    static QUEUED: Cell<bool> = const { Cell::new(false) };
    static DEFERRED: Cell<bool> = const { Cell::new(false) };
    static DEFER_CLOSE: Cell<bool> = const { Cell::new(false) };
    /// How many more 250 ms ticks may refresh the item count (the view fills in after it opens).
    static COUNT_DUE: Cell<bool> = const { Cell::new(false) };
    static COUNT_TICKS: Cell<u32> = const { Cell::new(0) };
    /// Time the last `browse` call kept the window's thread, in milliseconds (selftest).
    static LAST_BROWSE_MS: Cell<f64> = const { Cell::new(0.0) };
}

/// What the active tab wants on screen.
struct Plan {
    kind: HostKind,
    target: String,
    tab: usize,
    rect: RECT,
}

impl App {
    /// Whether the navigation pane is shown: the setting, unless the page is one stock draws
    /// without it.
    pub(crate) fn nav_wanted(&self) -> bool {
        crate::polish::visibility(&self.settings_state, self.explorer_preferences).nav_pane
            && !self
                .hosted_kind()
                .is_some_and(|(kind, _)| kind.hides_nav_pane())
    }

    /// Height of our status bar: none on a hosted page, which has its own bottom area.
    pub(crate) fn status_h(&self) -> i32 {
        if self
            .hosted_kind()
            .is_some_and(|(kind, _)| !kind.keeps_status_bar())
        {
            0
        } else {
            STATUS_H
        }
    }

    /// The kind of Windows view the active tab shows, and the folder's encoded ID.
    pub(crate) fn hosted_kind(&self) -> Option<(HostKind, &str)> {
        let data = &self.view().namespace.as_ref()?.data;
        Some((data.hosted?, data.target.id.as_str()))
    }

    fn hosted_rect(&self) -> RECT {
        let dy = self.fullscreen.top_shift();
        let top = crate::view::HEADER_LINE_Y - dy;
        let left = self.layout.left - CONTENT_X - 1;
        RECT {
            // The saved Fonts capture aligns the view one pixel left of the list pane.
            left,
            top,
            right: (self.layout.right - CONTENT_X).max(left),
            bottom: (self.layout.bottom - dy).max(top),
        }
    }

    fn hosted_plan(&self) -> Option<Plan> {
        let (kind, target) = self.hosted_kind()?;
        Some(Plan {
            kind,
            target: target.into(),
            tab: self.active,
            rect: self.hosted_rect(),
        })
    }
}

fn queue(hwnd: HWND) {
    if !QUEUED.replace(true) {
        // SAFETY: posts an application message with no pointer arguments to our live window.
        if unsafe { PostMessageW(Some(hwnd), WM_APP_HOSTED, WPARAM(0), LPARAM(0)) }.is_err() {
            QUEUED.set(false);
        }
    }
}

/// Adjust chrome geometry before painting and schedule child-window work only when needed.
pub(super) fn prepare(hwnd: HWND, app: &mut App) {
    if app.frame.nav_visible != app.nav_wanted() || app.frame.status_hidden != (app.status_h() == 0)
    {
        app.recompute_layout();
        app.canvas_valid = false;
    }
    let desired = app.hosted_kind();
    let changed = SLOT.with(|slot| {
        let slot = slot.borrow();
        match (slot.as_ref(), desired) {
            (None, None) => false,
            (Some(current), Some((kind, target))) => {
                STALE.get()
                    || current.tab != app.active
                    || current.kind != kind
                    || current.target != target
                    || current.rect != app.hosted_rect()
            }
            _ => true,
        }
    });
    if changed {
        queue(hwnd);
    }
}

fn slot_browser() -> Option<Rc<HostedBrowser>> {
    SLOT.with(|s| s.borrow().as_ref().map(|s| s.browser.clone()))
}

fn drop_slot() {
    // Take it out first: destroying the browser pumps messages.
    let old = SLOT.with(|s| s.borrow_mut().take());
    COVER.set(None);
    COUNT.set(None);
    COUNT_TICKS.set(0);
    COUNT_DUE.set(false);
    LOADED.set(false);
    drop(old);
}

fn sync(hwnd: HWND) {
    let Some(plan) = with_app(|app| app.hosted_plan()) else {
        return;
    };
    let stale = STALE.replace(false);
    let Some(plan) = plan else {
        if SLOT.with(|s| s.borrow().is_some()) {
            drop_slot();
            invalidate(hwnd);
        }
        return;
    };
    let reuse = SLOT.with(|s| {
        let mut slot = s.borrow_mut();
        let slot = slot.as_mut()?;
        if stale || slot.tab != plan.tab || slot.target != plan.target || slot.kind != plan.kind {
            return None;
        }
        let resize = slot.rect != plan.rect;
        slot.rect = plan.rect;
        Some((slot.browser.clone(), resize))
    });
    if let Some((browser, resize)) = reuse {
        if resize {
            COVER.set(Some(plan.rect));
            browser.set_rect(plan.rect);
        }
        return;
    }

    // Recreate when the tab, page or navigation changes. The view and pane settings then
    // belong to this session alone, as do the events queued by the previous shell page.
    drop_slot();
    let browser = match HostedBrowser::new(
        hwnd,
        plan.rect,
        WM_APP_HOSTED,
        plan.kind.has_details_pane(),
        plan.kind.has_nav_pane(),
    ) {
        Ok(browser) => Rc::new(browser),
        Err(error) => {
            failed(hwnd, &plan.target, error);
            return;
        }
    };
    COVER.set(Some(plan.rect));
    SLOT.with(|s| {
        *s.borrow_mut() = Some(Slot {
            browser: browser.clone(),
            target: plan.target.clone(),
            tab: plan.tab,
            kind: plan.kind,
            rect: plan.rect,
        });
    });

    let t = qpc();
    let result = browser.browse(&plan.target);
    LAST_BROWSE_MS.set(ms_between(t, qpc()));
    if let Err(error) = result
        && matches_active(plan.tab, &plan.target)
    {
        drop(browser);
        drop_slot();
        failed(hwnd, &plan.target, error);
    }
    invalidate(hwnd);
}

fn failed(hwnd: HWND, target: &str, error: impl std::fmt::Display) {
    eprintln!("hosted view: {error}");
    places::fallback_hosted(hwnd, target);
}

fn matches_active(tab: usize, target: &str) -> bool {
    with_app(|app| {
        !STALE.get() && app.active == tab && app.hosted_kind().is_some_and(|(_, id)| id == target)
    }) == Some(true)
}

/// A navigation result for the active tab has been applied: show it in the browser again.
pub(crate) fn note_navigated() {
    STALE.set(true);
}

/// Keep the browser's window out of the canvas bitmap's way: nothing is drawn over it.
pub(crate) fn exclude_cover(hdc: HDC) {
    if let Some(r) = COVER.get() {
        // SAFETY: `hdc` is the live paint device context of our window.
        let _ = unsafe { ExcludeClipRect(hdc, r.left, r.top, r.right, r.bottom) };
    }
}

/// Reconcile the current tab and then consume the active browser's queued events.
pub(super) fn on_event(hwnd: HWND) {
    QUEUED.set(false);
    if BUSY.replace(true) {
        DEFERRED.set(true);
        return;
    }
    sync(hwnd);
    drain_events(hwnd);
    read_count(hwnd);
    end_browser_call(hwnd);
}

fn end_browser_call(hwnd: HWND) {
    BUSY.set(false);
    let more = DEFERRED.replace(false);
    if DEFER_CLOSE.replace(false) {
        // SAFETY: reissues the close deferred while a COM call was pumping messages.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    } else if more {
        queue(hwnd);
    }
}

fn drain_events(hwnd: HWND) {
    let Some((browser, tab, target, kind)) = SLOT.with(|s| {
        s.borrow()
            .as_ref()
            .map(|s| (s.browser.clone(), s.tab, s.target.clone(), s.kind))
    }) else {
        return;
    };
    for event in browser.take_events() {
        if !matches_active(tab, &target) {
            break;
        }
        match event {
            Event::Requested { id, filesystem } => {
                let ready = with_app(|app| app.view().shell_pending.is_none()) == Some(true);
                if ready {
                    let loc = filesystem
                        .as_deref()
                        .and_then(|path| nav::parse_typed(path, &str::to_string))
                        .unwrap_or(Location::Shell(id));
                    navigate_to(hwnd, loc, None, true);
                    break;
                }
            }
            Event::Complete => {
                LOADED.set(true);
                if kind.needs_dark_nudge() {
                    browser.apply_dark();
                }
                browser.redraw();
                COUNT.set(browser.item_count());
                COUNT_TICKS.set(12);
                invalidate(hwnd);
                // SAFETY: reads the focus window handle only.
                let focus = unsafe { GetFocus() };
                let ours = with_app(|a| a.edit.is_none() && a.search_ui.edit.is_none());
                if ours == Some(true)
                    && matches_active(tab, &target)
                    && (focus.0.is_null() || focus == hwnd)
                    && reforge_win::frame::in_foreground(hwnd)
                {
                    // The view takes the keys now: a frame left on one of our buttons would say
                    // otherwise, and Enter would go to the view, not the button.
                    with_app(|app| {
                        app.kb.stop = crate::kbfocus::Stop::List;
                        app.kb.shown = false;
                    });
                    browser.focus();
                }
            }
            Event::Failed => {
                drop(browser);
                drop_slot();
                failed(hwnd, &target, "Windows could not open the native view");
                break;
            }
        }
    }
}

pub(super) fn status_count() -> Option<usize> {
    COUNT.get()
}

/// Every 250 ms: the view fills in after it opens, so the count is read a few times.
pub(crate) fn tick(hwnd: HWND) {
    if COUNT_TICKS.get() > 0 {
        COUNT_DUE.set(true);
        queue(hwnd);
    }
}

fn read_count(hwnd: HWND) {
    if !COUNT_DUE.replace(false) || COUNT_TICKS.get() == 0 {
        return;
    }
    COUNT_TICKS.set(COUNT_TICKS.get() - 1);
    if let Some(browser) = slot_browser() {
        let n = browser.item_count();
        if n != COUNT.get() {
            COUNT.set(n);
            invalidate(hwnd);
        }
    }
}

/// Defer WM_CLOSE if a shell call is currently processing nested window messages.
pub(super) fn defer_close() -> bool {
    if BUSY.get() {
        DEFER_CLOSE.set(true);
        true
    } else {
        false
    }
}

/// The window is closing: destroy the browser while the window still exists.
pub(crate) fn close() {
    BUSY.set(true);
    drop_slot();
    BUSY.set(false);
    QUEUED.set(false);
    DEFERRED.set(false);
    DEFER_CLOSE.set(false);
    STALE.set(false);
}

/// Keys of the message loop. A key typed in the hosted view goes to the view (arrow keys,
/// type-ahead, its own accelerators), except the ones that belong to the Reforge frame: Refresh,
/// the address bar, search, Back, Forward and Up. True when handled.
pub(crate) fn pre_translate(hwnd: HWND, msg: &MSG) -> bool {
    if !matches!(
        msg.message,
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP | WM_CHAR
    ) {
        return false;
    }
    let Some(browser) = slot_browser() else {
        return false;
    };
    if !browser.has_focus() {
        return false;
    }
    if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
        let vk = msg.wParam.0 as u16;
        let (alt, ctrl, shift) = (
            key_down(VK_MENU.0),
            key_down(VK_CONTROL.0),
            key_down(VK_SHIFT.0),
        );
        let frame_key = match vk {
            x if x == VK_F5.0 || x == VK_F4.0 || x == VK_F3.0 => !alt,
            x if x == VK_F11.0 => !alt && !ctrl && !shift,
            x if x == VK_LEFT.0 || x == VK_RIGHT.0 || x == VK_UP.0 => alt,
            x if x == b'D' as u16 => alt,
            x if x == b'L' as u16 || x == b'E' as u16 || x == b'F' as u16 => ctrl && !alt,
            // Backspace is Back, unless a name is being edited in the view.
            x if x == VK_BACK.0 => !focus_in_edit(),
            _ => false,
        };
        if frame_key && on_key_with_modifiers(hwnd, vk, alt, ctrl, shift) {
            return true;
        }
    }
    // Native accelerators can also pump messages (for example during an item invocation).
    if BUSY.replace(true) {
        return false;
    }
    let handled = browser.translate_accelerator(msg);
    drop(browser);
    end_browser_call(hwnd);
    handled
}

fn focus_in_edit() -> bool {
    // SAFETY: reads the focus window's class name into a local buffer.
    unsafe {
        let focus = GetFocus();
        let mut name = [0u16; 16];
        let n = GetClassNameW(focus, &mut name);
        n > 0 && String::from_utf16_lossy(&name[..n as usize]).eq_ignore_ascii_case("Edit")
    }
}

/// For the selftest: what the window hosts right now. The count is the one read when the view
/// finished loading (and a few times after), never a live query of a view still being replaced.
pub(crate) fn test_state() -> Option<(HostKind, String, RECT, Option<usize>, HWND, bool)> {
    SLOT.with(|s| {
        s.borrow().as_ref().map(|s| {
            (
                s.kind,
                s.target.clone(),
                s.rect,
                COUNT.get(),
                s.browser.hwnd(),
                LOADED.get(),
            )
        })
    })
}

/// For the selftest: ask for a navigation the way the view does, bypassing our own `browse`.
/// The browser's answer, as text.
pub(crate) fn test_view_navigates(location: &str) -> Option<String> {
    let browser = slot_browser()?;
    Some(match browser.browse_as_view(location) {
        Ok(()) => "S_OK".to_string(),
        Err(e) => format!("{e}"),
    })
}

pub(crate) fn test_last_browse_ms() -> f64 {
    LAST_BROWSE_MS.get()
}
