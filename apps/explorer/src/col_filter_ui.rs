//! Windows popup window for column header filter dropdowns (`ReforgeColFilterDropDown`).
//!
//! Matches Windows 11 26H2 stock Explorer's compact checkbox `DropDown`: white `#ffffff`
//! background, 1 px `#7a7a7a` border, `CS_DROPSHADOW`, 21 px rows, Segoe UI 12 px black text,
//! 13x13 checkbox, `#cce8ff` hover/focus fill with `#99d1ff` border.

#[cfg(windows)]
mod win {
    use std::cell::RefCell;
    use std::collections::HashSet;

    use reforge_ui::{Canvas, TextRenderer};
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
            Graphics::Gdi::{
                BeginPaint, ClientToScreen, EndPaint, InvalidateRect, PAINTSTRUCT, PtInRect,
                UpdateWindow,
            },
            System::LibraryLoader::GetModuleHandleW,
            UI::{
                Controls::WM_MOUSELEAVE,
                Input::KeyboardAndMouse::{
                    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN, VK_END, VK_ESCAPE,
                    VK_HOME, VK_RETURN, VK_SPACE, VK_UP,
                },
                Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
                WindowsAndMessaging::{
                    CS_DROPSHADOW, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW,
                    DestroyWindow, GetCursorPos, GetWindowRect, IDC_ARROW, LoadCursorW,
                    MA_NOACTIVATE, PostMessageW, RegisterClassW, SW_SHOWNOACTIVATE, ShowWindow,
                    WA_INACTIVE, WM_ACTIVATE, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN,
                    WM_KILLFOCUS, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
                    WM_MOUSEWHEEL, WM_MOVE, WM_NCDESTROY, WM_NCLBUTTONDOWN, WM_NCMBUTTONDOWN,
                    WM_NCRBUTTONDOWN, WM_PAINT, WM_RBUTTONDOWN, WM_SIZE, WNDCLASSW,
                    WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
                },
            },
        },
        core::{PCWSTR, w},
    };

    use crate::col_filter::{
        FilterBucket, POPUP_BG, POPUP_BORDER, POPUP_CHECK_BG, POPUP_CHECK_BORDER, POPUP_CHECK_MARK,
        POPUP_CHECK_SIZE, POPUP_CHECK_X, POPUP_HOVER_BORDER, POPUP_HOVER_FILL, POPUP_ROW_H,
        POPUP_SCROLLBAR_W, POPUP_TEXT, POPUP_TEXT_X, PopupLayout,
    };
    use crate::settings::ColumnId;

    const SCROLL_TRACK_BG: u32 = 0xf0f0f0;
    const SCROLL_THUMB_BG: u32 = 0xcdcdcd;
    const WM_APP_FILTER_TOGGLE: usize = 0;
    const WM_APP_FILTER_CLOSED: usize = 1;
    const OWNER_SUBCLASS_ID: usize = 0x4346_4c54;

    struct PopupState {
        hwnd: HWND,
        owner: HWND,
        notify_msg: u32,
        col: ColumnId,
        chevron_screen: (i32, i32, i32, i32),
        buckets: Vec<FilterBucket>,
        checked: HashSet<String>,
        layout: PopupLayout,
        mouse_tracked: bool,
    }

    thread_local! {
        static STATE: RefCell<Option<PopupState>> = const { RefCell::new(None) };
        static PENDING_TOGGLES: RefCell<Vec<(ColumnId, String)>> = const { RefCell::new(Vec::new()) };
        static FONT: TextRenderer = TextRenderer::segoe_ui_12();
    }

    /// Returns which column currently has an open filter dropdown, if any.
    pub(crate) fn open_column() -> Option<ColumnId> {
        STATE.with(|s| s.borrow().as_ref().map(|p| p.col))
    }

    /// Drain bucket toggles queued by the popup since the main window last handled them.
    pub(crate) fn take_pending_toggles() -> Vec<(ColumnId, String)> {
        PENDING_TOGGLES.with(|q| std::mem::take(&mut *q.borrow_mut()))
    }

    /// Close the popup if it is open.
    pub(crate) fn close() -> bool {
        close_internal(true)
    }

    fn close_internal(notify_owner: bool) -> bool {
        let state = STATE.with(|s| s.borrow_mut().take());
        let Some(p) = state else {
            return false;
        };
        // SAFETY: removes the temporary subclass installed by `open` on our live owner window.
        unsafe {
            let _ = RemoveWindowSubclass(p.owner, Some(owner_subclass_proc), OWNER_SUBCLASS_ID);
        }
        // SAFETY: destroys the popup window created by this module.
        let _ = unsafe { DestroyWindow(p.hwnd) };
        if notify_owner {
            // SAFETY: notifies our owner window so it clears the open chevron state and repaints.
            let _ = unsafe {
                PostMessageW(
                    Some(p.owner),
                    p.notify_msg,
                    WPARAM(WM_APP_FILTER_CLOSED),
                    LPARAM(0),
                )
            };
        }
        true
    }

    /// Open the filter dropdown for `col` anchored at screen coordinate `(anchor_x, anchor_y)`.
    /// Uses `WS_EX_NOACTIVATE` + `SW_SHOWNOACTIVATE` so the main Explorer window stays active, and
    /// temporarily subclasses `owner` to route keyboard navigation and dismiss on click-outside.
    pub(crate) fn open(
        owner: HWND,
        notify_msg: u32,
        col: ColumnId,
        buckets: Vec<FilterBucket>,
        checked: HashSet<String>,
        anchor: (i32, i32),
        work_area: Option<(i32, i32, i32, i32)>,
    ) -> bool {
        if buckets.is_empty() {
            close();
            return false;
        }
        close_internal(false);
        let max_label_w =
            FONT.with(|f| buckets.iter().map(|b| f.width(&b.label)).max().unwrap_or(0));
        let layout = PopupLayout::new(buckets.len(), max_label_w);
        let (x, y) =
            PopupLayout::anchor_pos(anchor.0, anchor.1, layout.width, layout.height, work_area);
        register_class();
        // SAFETY: creates a non-activating process-local popup window owned by `owner`.
        let created = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("ReforgeColFilterDropDown"),
                PCWSTR::null(),
                WS_POPUP | WS_CLIPSIBLINGS,
                x,
                y,
                layout.width,
                layout.height,
                Some(owner),
                None,
                GetModuleHandleW(None).ok().map(Into::into),
                None,
            )
        };
        let Ok(hwnd) = created else {
            return false;
        };
        let chevron_screen = (
            anchor.0,
            anchor.1 - 26,
            anchor.0 + crate::col_filter::CHEVRON_ZONE_W,
            anchor.1,
        );
        STATE.with(|s| {
            *s.borrow_mut() = Some(PopupState {
                hwnd,
                owner,
                notify_msg,
                col,
                chevron_screen,
                buckets,
                checked,
                layout,
                mouse_tracked: false,
            });
        });
        // SAFETY: installs a temporary subclass on our UI-thread owner window, removed in
        // `close_internal`.
        let hooked =
            unsafe { SetWindowSubclass(owner, Some(owner_subclass_proc), OWNER_SUBCLASS_ID, 0) };
        if !hooked.as_bool() {
            close_internal(false);
            return false;
        }
        // SAFETY: shows and paints our newly created popup without activating it so `owner`
        // keeps active chrome and keyboard focus.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(hwnd);
        }
        true
    }

    fn toggle_row(hwnd: HWND, idx: usize) {
        let info = STATE.with(|s| {
            let mut guard = s.borrow_mut();
            let p = guard.as_mut()?;
            let bucket = p.buckets.get(idx)?;
            let key = bucket.key.clone();
            if p.checked.contains(&key) {
                p.checked.remove(&key);
            } else {
                p.checked.insert(key.clone());
            }
            p.layout.focused = Some(idx);
            p.layout.ensure_visible(idx);
            Some((p.owner, p.notify_msg, p.col, key))
        });
        let Some((owner, notify_msg, col, key)) = info else {
            return;
        };
        PENDING_TOGGLES.with(|q| q.borrow_mut().push((col, key)));
        // SAFETY: invalidates our own popup window for repaint while keeping it open.
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        // SAFETY: posts notification to our own main window to re-apply the filter.
        let _ = unsafe {
            PostMessageW(
                Some(owner),
                notify_msg,
                WPARAM(WM_APP_FILTER_TOGGLE),
                LPARAM(0),
            )
        };
    }

    fn paint_popup(hwnd: HWND) {
        let mut ps = PAINTSTRUCT::default();
        // SAFETY: paired BeginPaint/EndPaint for our own window during WM_PAINT.
        let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
        let snapshot = STATE.with(|s| {
            s.borrow()
                .as_ref()
                .map(|p| (p.buckets.clone(), p.checked.clone(), p.layout.clone()))
        });
        if let Some((buckets, checked, layout)) = snapshot
            && let Ok(mut canvas) = Canvas::new(layout.width, layout.height)
        {
            canvas.fill_rect(0, 0, layout.width, layout.height, POPUP_BG);
            canvas.stroke_rect(0, 0, layout.width, layout.height, POPUP_BORDER);

            let content_r = layout.content_right();
            FONT.with(|font| {
                let end = (layout.scroll + layout.visible_rows).min(buckets.len());
                for (idx, bucket) in buckets.iter().enumerate().take(end).skip(layout.scroll) {
                    let (rl, rt, rr, rb) = layout.row_rect(idx);
                    let lit = layout.hover == Some(idx) || layout.focused == Some(idx);
                    if lit {
                        canvas.fill_rect(rl, rt, rr - rl, rb - rt, POPUP_HOVER_FILL);
                        canvas.stroke_rect(rl, rt, rr - rl, rb - rt, POPUP_HOVER_BORDER);
                    }
                    let cb_x = 1 + POPUP_CHECK_X;
                    let cb_y = rt + (POPUP_ROW_H - POPUP_CHECK_SIZE) / 2;
                    canvas.fill_rect(
                        cb_x,
                        cb_y,
                        POPUP_CHECK_SIZE,
                        POPUP_CHECK_SIZE,
                        POPUP_CHECK_BG,
                    );
                    canvas.stroke_rect(
                        cb_x,
                        cb_y,
                        POPUP_CHECK_SIZE,
                        POPUP_CHECK_SIZE,
                        POPUP_CHECK_BORDER,
                    );
                    if checked.contains(&bucket.key) {
                        draw_checkmark(&mut canvas, cb_x, cb_y, POPUP_CHECK_MARK);
                    }
                    let avail = (content_r - POPUP_TEXT_X - 6).max(8);
                    let shown = font.fit_end_ellipsis(&bucket.label, avail);
                    font.draw_clipped(
                        canvas.hdc(),
                        POPUP_TEXT_X,
                        rt + 3,
                        &shown,
                        POPUP_TEXT,
                        (POPUP_TEXT_X, rt, content_r - 2, rb),
                    );
                }
            });

            if layout.has_scrollbar {
                let sb_x = layout.width - 1 - POPUP_SCROLLBAR_W;
                let sb_y = 1;
                let sb_h = (layout.height - 2).max(1);
                canvas.fill_rect(sb_x, sb_y, POPUP_SCROLLBAR_W, sb_h, SCROLL_TRACK_BG);
                let max_scroll = layout.max_scroll().max(1);
                let thumb_h = ((sb_h * layout.visible_rows as i32)
                    / layout.row_count.max(1) as i32)
                    .clamp(18, sb_h);
                let thumb_y = sb_y + ((sb_h - thumb_h) * layout.scroll as i32) / max_scroll as i32;
                canvas.fill_rect(
                    sb_x + 2,
                    thumb_y,
                    POPUP_SCROLLBAR_W - 4,
                    thumb_h,
                    SCROLL_THUMB_BG,
                );
            }

            canvas.present(hdc);
        }
        // SAFETY: pairs with BeginPaint above.
        unsafe {
            let _ = EndPaint(hwnd, &ps);
        }
    }

    fn draw_checkmark(canvas: &mut Canvas, cb_x: i32, cb_y: i32, rgb: u32) {
        // Crisp 7x6 checkmark centered inside the 13x13 checkbox.
        let pts = [
            (3, 6),
            (4, 7),
            (5, 8),
            (6, 7),
            (7, 6),
            (8, 5),
            (9, 4),
            (3, 7),
            (4, 8),
            (5, 9),
            (6, 8),
            (7, 7),
            (8, 6),
            (9, 5),
        ];
        for (dx, dy) in pts {
            canvas.fill_rect(cb_x + dx, cb_y + dy, 1, 1, rgb);
        }
    }

    fn register_class() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            // SAFETY: registers our process-local window class once with a valid window procedure.
            unsafe {
                let wc = WNDCLASSW {
                    style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
                    lpfnWndProc: Some(popup_proc),
                    hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    lpszClassName: w!("ReforgeColFilterDropDown"),
                    ..Default::default()
                };
                let _ = RegisterClassW(&wc);
            }
        });
    }

    fn handle_key(hwnd: HWND, vk: u16) -> bool {
        if vk == VK_ESCAPE.0 {
            close();
            return true;
        }
        if vk == VK_SPACE.0 || vk == VK_RETURN.0 {
            let focused = STATE.with(|s| s.borrow().as_ref().and_then(|p| p.layout.focused));
            if let Some(idx) = focused {
                toggle_row(hwnd, idx);
            }
            return true;
        }
        let step = if vk == VK_UP.0 {
            Some(-1)
        } else if vk == VK_DOWN.0 {
            Some(1)
        } else if vk == VK_HOME.0 {
            Some(i32::MIN / 2)
        } else if vk == VK_END.0 {
            Some(i32::MAX / 2)
        } else {
            None
        };
        if let Some(delta) = step {
            let changed = STATE.with(|s| {
                let Ok(mut guard) = s.try_borrow_mut() else {
                    return false;
                };
                let Some(p) = guard.as_mut() else {
                    return false;
                };
                let before = (p.layout.focused, p.layout.scroll);
                p.layout.step_focus(delta);
                (p.layout.focused, p.layout.scroll) != before
            });
            if changed {
                // SAFETY: invalidates our own popup window.
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            return true;
        }
        false
    }

    fn handle_wheel(hwnd: HWND, wp: WPARAM) {
        let delta = ((wp.0 >> 16) & 0xffff) as i16 as i32;
        let notches = (delta / 120).clamp(-10, 10);
        let step = if notches == 0 {
            if delta > 0 { -1 } else { 1 }
        } else {
            -notches * 3
        };
        let changed = STATE.with(|s| {
            let Ok(mut guard) = s.try_borrow_mut() else {
                return false;
            };
            let Some(p) = guard.as_mut() else {
                return false;
            };
            let before = p.layout.scroll;
            p.layout.scroll_by(step);
            p.layout.scroll != before
        });
        if changed {
            // SAFETY: invalidates our own popup window.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        }
    }

    unsafe extern "system" fn owner_subclass_proc(
        owner: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        match msg {
            WM_KEYDOWN => {
                let popup = STATE.with(|s| s.borrow().as_ref().map(|p| p.hwnd));
                if let Some(hwnd) = popup
                    && handle_key(hwnd, wp.0 as u16)
                {
                    return LRESULT(0);
                }
            }
            WM_MOUSEWHEEL => {
                let popup = STATE.with(|s| s.borrow().as_ref().map(|p| p.hwnd));
                if let Some(hwnd) = popup {
                    let mut pt = POINT::default();
                    let mut rect = RECT::default();
                    // SAFETY: queries cursor position and our own live popup bounds.
                    let over_popup = unsafe {
                        GetCursorPos(&mut pt).is_ok()
                            && GetWindowRect(hwnd, &mut rect).is_ok()
                            && PtInRect(&rect, pt).as_bool()
                    };
                    if over_popup {
                        handle_wheel(hwnd, wp);
                        return LRESULT(0);
                    }
                }
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                let chev = STATE.with(|s| s.borrow().as_ref().map(|p| p.chevron_screen));
                let mut pt = POINT {
                    x: (lp.0 & 0xffff) as i16 as i32,
                    y: ((lp.0 >> 16) & 0xffff) as i16 as i32,
                };
                let on_same_chevron = msg == WM_LBUTTONDOWN
                    && chev.is_some_and(|(l, t, r, b)| {
                        // SAFETY: converts client click coordinates on our live owner window.
                        let mapped = unsafe { ClientToScreen(owner, &mut pt).as_bool() };
                        mapped && pt.x >= l && pt.x < r && pt.y >= t && pt.y < b
                    });
                close();
                if on_same_chevron {
                    return LRESULT(0);
                }
            }
            WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN | WM_NCMBUTTONDOWN | WM_KILLFOCUS | WM_SIZE
            | WM_MOVE | WM_CLOSE | WM_DESTROY | WM_NCDESTROY => {
                close();
            }
            WM_ACTIVATE if (wp.0 & 0xffff) == WA_INACTIVE as usize => {
                close();
            }
            _ => {}
        }
        // SAFETY: forwards message to the next procedure in our owner's subclass chain.
        unsafe { DefSubclassProc(owner, msg, wp, lp) }
    }

    unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let x = (lp.0 & 0xffff) as i16 as i32;
        let y = ((lp.0 >> 16) & 0xffff) as i16 as i32;
        match msg {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                paint_popup(hwnd);
                LRESULT(0)
            }
            WM_ACTIVATE => {
                if (wp.0 & 0xffff) == WA_INACTIVE as usize {
                    close();
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let (changed, need_track) = STATE.with(|s| {
                    let Ok(mut guard) = s.try_borrow_mut() else {
                        return (false, false);
                    };
                    let Some(p) = guard.as_mut() else {
                        return (false, false);
                    };
                    let row = p.layout.row_at(x, y);
                    let changed = p.layout.hover != row;
                    p.layout.hover = row;
                    let need_track = !p.mouse_tracked;
                    p.mouse_tracked = true;
                    (changed, need_track)
                });
                if need_track {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: `tme` is a valid initialized struct targeting our live popup window.
                    let _ = unsafe { TrackMouseEvent(&mut tme) };
                }
                if changed {
                    // SAFETY: invalidates our own popup window.
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                let changed = STATE.with(|s| {
                    let Ok(mut guard) = s.try_borrow_mut() else {
                        return false;
                    };
                    let Some(p) = guard.as_mut() else {
                        return false;
                    };
                    p.mouse_tracked = false;
                    let changed = p.layout.hover.is_some();
                    p.layout.hover = None;
                    changed
                });
                if changed {
                    // SAFETY: invalidates our own popup window.
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                }
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                handle_wheel(hwnd, wp);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let action = STATE.with(|s| {
                    let Ok(mut guard) = s.try_borrow_mut() else {
                        return None;
                    };
                    let p = guard.as_mut()?;
                    if let Some(row) = p.layout.row_at(x, y) {
                        return Some((true, row));
                    }
                    if p.layout.has_scrollbar
                        && x >= p.layout.content_right()
                        && x < p.layout.width - 1
                    {
                        let sb_h = (p.layout.height - 2).max(1);
                        let max_scroll = p.layout.max_scroll().max(1);
                        let thumb_h = ((sb_h * p.layout.visible_rows as i32)
                            / p.layout.row_count.max(1) as i32)
                            .clamp(18, sb_h);
                        let thumb_y =
                            1 + ((sb_h - thumb_h) * p.layout.scroll as i32) / max_scroll as i32;
                        let page = (p.layout.visible_rows as i32 - 1).max(1);
                        if y < thumb_y {
                            p.layout.scroll_by(-page);
                        } else if y >= thumb_y + thumb_h {
                            p.layout.scroll_by(page);
                        }
                        return Some((false, 0));
                    }
                    None
                });
                match action {
                    Some((true, row)) => toggle_row(hwnd, row),
                    Some((false, _)) => {
                        // SAFETY: invalidates our own popup window after scrollbar paging.
                        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                    }
                    None => {}
                }
                LRESULT(0)
            }
            WM_KEYDOWN => {
                if handle_key(hwnd, wp.0 as u16) {
                    return LRESULT(0);
                }
                // SAFETY: default handling for unhandled keys.
                unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
            }
            // SAFETY: default handling for everything else.
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }
}

#[cfg(windows)]
pub(crate) use win::*;
