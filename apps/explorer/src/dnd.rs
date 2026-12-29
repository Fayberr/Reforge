//! OLE wiring for the existing window. Hit tests use only cached views and nav rows.
//! Drop outlines are an explicit visual guess: there is no reference capture of a drag state.
use super::*;
use reforge_shell::{
    drag_policy as policy,
    ops::{
        self,
        dragdrop::{self, Registration, Site},
    },
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::POINTL, System::Com::IDataObject, UI::Input::KeyboardAndMouse::GetDoubleClickTime,
};

struct Pending {
    start: (i32, i32),
    deferred: Option<(usize, bool, bool)>,
    rename_eligible: bool,
}

pub(super) const RENAME_TIMER: usize = 0xF01A;

struct SlowRename {
    target: crate::view::RenameTarget,
    location: Location,
    active: usize,
    deadline: Instant,
}
#[derive(Clone, PartialEq)]
struct Mark {
    rect: Rect,
    destination: PathBuf,
}
#[derive(Default)]
struct DragState {
    registration: Option<Registration>,
    painted: bool,
    registration_attempted: bool,
    pending: Option<Pending>,
    candidate: Option<Mark>,
    highlight: bool,
    last_scroll: Option<Instant>,
    slow_rename: Option<SlowRename>,
}
thread_local! { static DRAG: RefCell<DragState> = RefCell::new(DragState::default()); }

struct WindowSite(HWND);
impl Site for WindowSite {
    fn destination(&self, screen: POINTL, scrolling: bool) -> Option<PathBuf> {
        let p = reforge_win::drag::client_point(
            self.0,
            POINT {
                x: screen.x,
                y: screen.y,
            },
        );
        let now = Instant::now();
        let may_scroll = scrolling
            && DRAG.with(|s| {
                s.borrow()
                    .last_scroll
                    .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(80))
            });
        let mut scrolled = false;
        let mark = with_app(|app| {
            if app.view().namespace.is_some() {
                return None;
            }
            let (x, y) = (p.x + CONTENT_X, p.y + app.fullscreen.top_shift());
            let layout = app.layout;
            let in_list = x >= layout.left
                && x < layout.right
                && y >= crate::view::ROWS_TOP
                && y < layout.bottom;
            if in_list && may_scroll {
                let delta = policy::scroll(y, crate::view::ROWS_TOP, layout.bottom);
                if delta != 0 {
                    let old = app.view().scroll_px;
                    app.view_mut().scroll_by(delta, layout);
                    scrolled = old != app.view().scroll_px;
                }
            }
            // Dropping onto the empty part of a search result list is not allowed (like Explorer).
            let current = if app.view().this_pc.is_none() && app.view().search.is_none() {
                Some(Mark {
                    rect: (
                        layout.left,
                        crate::view::ROWS_TOP,
                        layout.right,
                        layout.bottom,
                    ),
                    destination: PathBuf::from(&app.view().dir),
                })
            } else {
                None
            };
            let folder = if in_list {
                app.view().item_at(x, y, layout).and_then(|i| {
                    let v = app.view();
                    if let Some(drives) = &v.this_pc {
                        Some(PathBuf::from(&drives[i].root))
                    } else if v.listing.entry(i).is_dir() {
                        Some(PathBuf::from(v.full_path(i)))
                    } else {
                        None
                    }
                    .map(|destination| {
                        let top = crate::view::ROWS_TOP + i as i32 * crate::density::row_h()
                            - v.scroll_px;
                        Mark {
                            destination,
                            rect: (
                                layout.left + 16,
                                top.max(crate::view::ROWS_TOP),
                                (layout.left + 540).min(layout.right),
                                (top + crate::density::row_h()).min(layout.bottom),
                            ),
                        }
                    })
                })
            } else if y < crate::tabs::HEIGHT {
                app.frame
                    .tabs
                    .geometry
                    .tabs
                    .iter()
                    .position(|r| x >= r.0 && x < r.2 && y >= r.1 && y < r.3)
                    .and_then(|i| match app.tabs[i].history.current() {
                        Location::Folder(dir) => Some(Mark {
                            rect: app.frame.tabs.geometry.tabs[i],
                            destination: PathBuf::from(dir),
                        }),
                        // no drop target on This PC or on a search result list
                        Location::Shell(_) | Location::ThisPc | Location::Search { .. } => None,
                    })
            } else if x < app.frame.nav_right && y >= crate::chrome::NAV_TOP_Y && y < layout.bottom
            {
                match app.frame.nav_target_bounded(x, y, layout.bottom) {
                    Some(Location::Folder(dir))
                        if !dir.starts_with("::") && !dir.starts_with("shell:") =>
                    {
                        let scroll = app.frame.nav_scroll_px();
                        let doc_y = (y - crate::density::nav_rows_top() + scroll).max(0);
                        let row_idx = doc_y / crate::density::nav_row_h();
                        let top = crate::density::nav_rows_top()
                            + row_idx * crate::density::nav_row_h()
                            - scroll;
                        let rtop = top.max(crate::chrome::NAV_TOP_Y + 1);
                        let rbot = (top + crate::density::nav_row_h()).min(layout.bottom);
                        let right = app.frame.nav_right - 4;
                        Some(Mark {
                            rect: (CONTENT_X, rtop, right, rbot),
                            destination: PathBuf::from(dir),
                        })
                    }
                    _ => None,
                }
            } else {
                None
            };
            policy::target(folder, current, in_list)
        })
        .flatten();
        let destination = mark.as_ref().map(|m| m.destination.clone());
        let changed = DRAG.with(|s| {
            let mut s = s.borrow_mut();
            let changed = s.candidate != mark;
            s.candidate = mark;
            if scrolled {
                s.last_scroll = Some(now);
            }
            changed
        });
        if changed || scrolled {
            invalidate(self.0);
        }
        destination
    }
    fn highlight(&self, enabled: bool) {
        let changed = DRAG.with(|s| {
            let mut s = s.borrow_mut();
            let changed = s.highlight != enabled;
            s.highlight = enabled;
            if !enabled {
                s.candidate = None;
                s.last_scroll = None;
            }
            changed
        });
        if changed {
            invalidate(self.0);
        }
    }
    fn completed(&self, destination: &Path, paths: &[PathBuf]) {
        with_app(|app| {
            let layout = app.layout;
            // Include inactive tabs so dropping on a tab selects the newly created items there.
            for tab in &mut app.tabs {
                if tab.view.this_pc.is_none()
                    && tab.view.search.is_none()
                    && Path::new(&tab.view.dir) == destination
                {
                    if let Err(e) = tab.view.refresh(layout) {
                        eprintln!("drop refresh: {e}");
                    }
                    if !paths.is_empty() {
                        tab.view.select_paths(paths, layout);
                    }
                }
            }
        });
        invalidate(self.0);
    }
}

/// The first frame only posts a wake-up. OLE registration runs from the later message handler.
pub(super) fn after_paint(hwnd: HWND) {
    let first = DRAG.with(|s| {
        let mut s = s.borrow_mut();
        let first = !s.painted;
        s.painted = true;
        first
    });
    if first {
        icons_window_ready(hwnd);
    }
}

pub(super) fn register_if_ready(hwnd: HWND) {
    let ready = DRAG.with(|s| {
        let mut s = s.borrow_mut();
        if !s.painted || s.registration_attempted {
            return false;
        }
        s.registration_attempted = true;
        true
    });
    if ready && let Err(e) = register(hwnd) {
        eprintln!("OLE drop registration: {e}");
    }
}

pub(super) fn register(hwnd: HWND) -> R<()> {
    let registration = Registration::new(hwnd, Box::new(WindowSite(hwnd)))?;
    DRAG.with(|s| s.borrow_mut().registration = Some(registration));
    Ok(())
}
pub(super) fn unregister() {
    let registration = DRAG.with(|s| s.borrow_mut().registration.take());
    drop(registration);
    DRAG.with(|s| *s.borrow_mut() = DragState::default());
}

/// Returns true if selection on an already selected row must wait until button release.
pub(super) fn press(hwnd: HWND, x: i32, y: i32, double: bool) -> bool {
    cancel_rename(hwnd);
    cancel();
    if double {
        return false;
    }
    let deferred = with_app(|app| {
        let ry = y + app.fullscreen.top_shift();
        if x + CONTENT_X < app.layout.left
            || x + CONTENT_X >= app.layout.right
            || ry >= app.layout.bottom
        {
            return None;
        }
        let i = app.view().item_at(x + CONTENT_X, ry, app.layout)?;
        if app
            .view()
            .name_blank_at(x + CONTENT_X, ry, app.layout)
            .is_some()
        {
            return None;
        }
        let on_box = app
            .view()
            .checkbox_at(x + CONTENT_X, ry, app.layout)
            .is_some();
        app.view().selection.rows.contains(&i).then_some((
            i,
            key_down(VK_CONTROL.0) || on_box,
            key_down(VK_SHIFT.0),
        ))
    })
    .flatten();
    let valid = with_app(|app| {
        let ry = y + app.fullscreen.top_shift();
        x + CONTENT_X >= app.layout.left
            && x + CONTENT_X < app.layout.right
            && ry < app.layout.bottom
            && app.view().item_at(x + CONTENT_X, ry, app.layout).is_some()
            && app
                .view()
                .name_blank_at(x + CONTENT_X, ry, app.layout)
                .is_none()
    })
    .unwrap_or(false);
    if valid {
        let was_editing = filework::editing();
        filework::finish_rename(true);
        let rename_eligible = deferred.is_some_and(|(_, ctrl, shift)| !ctrl && !shift)
            && with_app(|app| app.view().selection.rows.len() == 1).unwrap_or(false)
            && !was_editing
            && !filework::editing();
        DRAG.with(|s| {
            s.borrow_mut().pending = Some(Pending {
                start: (x, y),
                deferred,
                rename_eligible,
            })
        });
        reforge_win::frame::capture_mouse(hwnd);
    }
    deferred.is_some()
}
pub(super) fn release(hwnd: HWND) {
    let pending = DRAG.with(|s| s.borrow_mut().pending.take());
    if let Some(Pending {
        deferred: Some((i, ctrl, shift)),
        rename_eligible,
        ..
    }) = pending
    {
        with_app(|app| {
            let layout = app.layout;
            app.view_mut().click_selection(i, layout, ctrl, shift);
        });
        invalidate(hwnd);
        if rename_eligible {
            // SAFETY: reads the user's double-click interval and arms only our own UI timer.
            let delay = unsafe { GetDoubleClickTime() }.max(1);
            let candidate = with_app(|app| {
                Some(SlowRename {
                    target: app.view().rename_target()?,
                    location: app.tabs[app.active].history.current().clone(),
                    active: app.active,
                    deadline: Instant::now() + Duration::from_millis(delay as u64),
                })
            })
            .flatten();
            if candidate.is_some() {
                DRAG.with(|s| s.borrow_mut().slow_rename = candidate);
                // SAFETY: hwnd belongs to this UI thread; this timer has a unique identifier.
                if unsafe { SetTimer(Some(hwnd), RENAME_TIMER, delay, None) } == 0 {
                    cancel_rename(hwnd);
                }
            }
        }
    }
}
pub(super) fn cancel() {
    DRAG.with(|s| s.borrow_mut().pending = None);
}

pub(super) fn cancel_rename(hwnd: HWND) {
    if DRAG.with(|s| s.borrow_mut().slow_rename.take().is_some()) {
        // SAFETY: removes only the timer owned by this window's slow-click rename state.
        let _ = unsafe { KillTimer(Some(hwnd), RENAME_TIMER) };
    }
}

pub(super) fn rename_timer(hwnd: HWND) {
    if DRAG.with(|s| {
        s.borrow()
            .slow_rename
            .as_ref()
            .is_some_and(|p| Instant::now() < p.deadline)
    }) {
        return;
    }
    let candidate = DRAG.with(|s| s.borrow_mut().slow_rename.take());
    // SAFETY: consumes only our one-shot rename timer, including any late queued notification.
    let _ = unsafe { KillTimer(Some(hwnd), RENAME_TIMER) };
    let Some(candidate) = candidate else {
        return;
    };
    let unchanged = with_app(|app| {
        app.active == candidate.active
            && app.edit.is_none()
            && app.search_ui.edit.is_none()
            && app.tabs[app.active].history.current() == &candidate.location
            && app.view().rename_target().as_ref() == Some(&candidate.target)
    })
    .unwrap_or(false);
    if unchanged && !filework::editing() && !key_down(VK_CONTROL.0) && !key_down(VK_SHIFT.0) {
        filework::start_rename(hwnd);
    }
}

pub(super) fn mouse_move(hwnd: HWND, wp: WPARAM, lp: LPARAM) {
    if wp.0 as u32 & policy::LEFT == 0 {
        cancel();
        return;
    }
    let now = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
    let start = DRAG.with(|s| s.borrow().pending.as_ref().map(|p| p.start));
    let Some(start) = start else {
        return;
    };
    if !policy::crossed(start, now, reforge_win::drag::threshold()) {
        return;
    }
    cancel_rename(hwnd);
    cancel();
    reforge_win::frame::release_mouse();
    let Some((paths, _)) = selection_snapshot() else {
        return;
    };
    let data = match ops::data_object(&paths) {
        Ok(data) => data,
        Err(e) => {
            eprintln!("drag data: {e}");
            return;
        }
    };
    attach_image(&data, start);
    if let Err(e) = dragdrop::drag(hwnd, &data) {
        eprintln!("drag: {e}");
    }
    refresh_after(hwnd, &[]);
}

fn attach_image(data: &IDataObject, pointer: (i32, i32)) {
    // Copy up to five visible selected name cells from the existing canvas. These are live
    // Windows icons and Windows-rendered names, never reference-image text or disk lookups.
    let image = with_app(|app| {
        let v = app.view();
        let rows: Vec<_> = v
            .selection
            .rows
            .iter()
            .filter_map(|i| {
                let y = crate::view::ROWS_TOP + *i as i32 * crate::density::row_h() - v.scroll_px;
                (y >= crate::view::ROWS_TOP && y + crate::density::row_h() <= app.layout.bottom)
                    .then_some(y)
            })
            .take(5)
            .collect();
        if rows.is_empty() {
            return None;
        }
        let left = 293 - CONTENT_X;
        let width = 250.min(app.canvas.width - left);
        if width <= 0 {
            return None;
        }
        let dy = app.fullscreen.top_shift();
        let height = rows.len() as i32 * crate::density::row_h();
        let mut pixels = Vec::with_capacity((width * height) as usize);
        for y in &rows {
            for line in *y..*y + crate::density::row_h() {
                let cy = line - dy;
                if cy < 0 || cy >= app.canvas.height {
                    pixels.extend(std::iter::repeat_n(0, width as usize));
                    continue;
                }
                let offset = (cy * app.canvas.width + left) as usize;
                pixels.extend(
                    app.canvas.pixels()[offset..offset + width as usize]
                        .iter()
                        .map(|p| p | 0xe0000000),
                );
            }
        }
        let hotspot = POINT {
            x: (pointer.0 - left).clamp(0, width - 1),
            y: (pointer.1 - (rows[0] - dy)).clamp(0, crate::density::row_h() - 1),
        };
        Some((width, height, pixels, hotspot))
    })
    .flatten();
    if let Some((w, h, pixels, hotspot)) = image {
        match reforge_win::drag::Image::new(w, h, &pixels, hotspot).and_then(|i| i.attach(data)) {
            Ok(()) => {}
            Err(e) => eprintln!("custom drag image unavailable, shell fallback: {e}"),
        }
    }
}

pub(super) fn paint(canvas: &mut Canvas) {
    DRAG.with(|s| {
        let s = s.borrow();
        if s.highlight
            && let Some(mark) = &s.candidate
        {
            let (x, y, right, bottom) = mark.rect;
            canvas.stroke_rect(x, y, right - x, bottom - y, 0x808080);
        }
    });
}

#[path = "dnd_test.rs"]
mod selftest;
pub(crate) use selftest::run as selftest;

/// Releases apartment-bound objects and the software renderer before process detach. Windows
/// WARP teardown during TLS destruction raised STATUS_INVALID_PARAMETER on the reference PC.
/// Declare this after the OLE apartment guard, before constructing any views or text renderers.
pub(crate) struct UiLifetime;
impl Drop for UiLifetime {
    fn drop(&mut self) {
        unregister();
        ICON_HWND.store(0, std::sync::atomic::Ordering::SeqCst);
        let app = APP.with(|app| app.borrow_mut().take());
        drop(app);
        crate::view_modes::render::release_content_font();
        reforge_ui::modern_text::lifetime::release();
    }
}
