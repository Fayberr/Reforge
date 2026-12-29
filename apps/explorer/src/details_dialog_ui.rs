//! Windows modal "Details auswählen" ("Choose Details") dialog window.
//!
//! Dark-themed custom-painted Fluent dialog matching Windows 11 stock dimensions (`355 x 457`),
//! with a native dark-themed numeric edit box for the selected column's pixel width.

use std::cell::RefCell;

use reforge_kit::{
    checkbox::{self, BoxKind},
    draw,
    scrollbar::{self, Orientation, TrackRect},
    uitext::UiText,
};
use reforge_ui::Canvas;
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{
            BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, EndPaint, FONT_CHARSET,
            FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY, HBRUSH, HFONT,
            InvalidateRect, PAINTSTRUCT, SetBkColor, SetTextColor, UpdateWindow,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{EM_SETSEL, WM_MOUSELEAVE},
            Input::KeyboardAndMouse::{
                EnableWindow, GetFocus, ReleaseCapture, SetActiveWindow, SetCapture, SetFocus,
                TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
                VK_NEXT, VK_PRIOR, VK_RETURN, VK_SPACE, VK_TAB, VK_UP,
            },
            WindowsAndMessaging::{
                CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CallWindowProcW, CreateWindowExW,
                DefWindowProcW, DestroyWindow, DispatchMessageW, ES_AUTOHSCROLL, ES_LEFT,
                ES_NUMBER, GWLP_WNDPROC, GetClientRect, GetMessageW, GetWindowRect, GetWindowTextW,
                IDC_ARROW, IsWindow, LoadCursorW, MSG, RegisterClassW, SW_SHOW, SendMessageW,
                SetWindowLongPtrW, SetWindowTextW, ShowWindow, TranslateMessage, WM_CLOSE,
                WM_CTLCOLOREDIT, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK,
                WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETFONT,
                WNDCLASSW, WNDPROC, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_POPUP, WS_SYSMENU,
                WS_TABSTOP, WS_VISIBLE,
            },
        },
    },
    core::w,
};

use crate::{
    details_dialog::{
        self as logic, BTN_CANCEL, BTN_HIDE, BTN_MOVE_DOWN, BTN_MOVE_UP, BTN_OK, BTN_SHOW,
        DETAILS_LABEL, DIALOG_H, DIALOG_W, DetailsDialogState, DialogButton, DialogHit,
        DialogLayout, INSTRUCTION, ROW_H, SCROLLBAR_W, TITLE, WIDTH_LABEL,
    },
    settings::{ColumnId, SavedColumn},
};

const EM_SETLIMITTEXT: u32 = 0x00C5;

// Dark Fluent palette matching Explorer's dark theme.
const BG_COLOR: u32 = 0x20_2020;
const LIST_BG: u32 = 0x1c_1c1c;
const LIST_BORDER: u32 = 0x3a_3a3a;
const ROW_SELECTED: u32 = 0x2d_2d2d;
const ROW_HOVER: u32 = 0x28_2828;
const ACCENT: u32 = 0x00_5fb8;
const ACCENT_HOVER: u32 = 0x11_6ec4;
const ACCENT_PRESSED: u32 = 0x00_4e98;
const ACCENT_BAR: u32 = 0x60_cdff;
const BTN_BG: u32 = 0x2d_2d2d;
const BTN_BORDER: u32 = 0x3f_3f3f;
const BTN_HOVER: u32 = 0x38_3838;
const BTN_PRESSED: u32 = 0x24_2424;
const BTN_DISABLED_BG: u32 = 0x25_2525;
const BTN_DISABLED_BORDER: u32 = 0x30_3030;
const EDIT_BG_RGB: u32 = 0x2d_2d2d;
const EDIT_BG_COLORREF: COLORREF = COLORREF(0x002d_2d2d);
const EDIT_BORDER: u32 = 0x45_4545;
const EDIT_BORDER_FOCUS: u32 = 0x60_cdff;
const TEXT_PRIMARY: u32 = 0xff_ffff;
const TEXT_SECONDARY: u32 = 0xd0_d0d0;
const TEXT_DISABLED: u32 = 0x6e_6e6e;
const SCROLL_TRACK_BG: u32 = 0x17_1717;
const SCROLL_THUMB: u32 = 0x95_9595;

struct DialogContext {
    hwnd: HWND,
    edit: HWND,
    edit_brush: HBRUSH,
    edit_font: HFONT,
    orig_edit_proc: WNDPROC,
    state: DetailsDialogState,
    text: UiText,
    tracking_mouse: bool,
    scroll_drag: Option<(i32, i32)>,
    scroll_hovered: bool,
    done: bool,
    accepted: bool,
}

thread_local! {
    static CTX: RefCell<Option<DialogContext>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn register_class() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: registers our process-local dialog window class once with a valid wndproc.
        unsafe {
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
                lpfnWndProc: Some(dialog_proc),
                hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: w!("ReforgeDetailsDialog"),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
        }
    });
}

/// Show the modal "Details auswählen" dialog over `owner` and return the edited column list
/// when the user confirms with OK, or `None` when cancelled.
pub fn show(owner: HWND, columns: &[SavedColumn]) -> Option<Vec<SavedColumn>> {
    register_class();

    let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
    let win_w = DIALOG_W;
    let win_h = DIALOG_H;

    let mut owner_rect = RECT::default();
    // SAFETY: reads the owner window's screen bounds into a local RECT.
    let (pos_x, pos_y) = if unsafe { GetWindowRect(owner, &mut owner_rect) }.is_ok() {
        let ox = owner_rect.left + ((owner_rect.right - owner_rect.left) - win_w) / 2;
        let oy = owner_rect.top + ((owner_rect.bottom - owner_rect.top) - win_h) / 2;
        let work = reforge_win::dark_mode::monitor_work_area(windows::Win32::Foundation::POINT {
            x: owner_rect.left + (owner_rect.right - owner_rect.left) / 2,
            y: owner_rect.top + (owner_rect.bottom - owner_rect.top) / 2,
        });
        (
            ox.clamp(work.left, (work.right - win_w).max(work.left)),
            oy.clamp(work.top, (work.bottom - win_h).max(work.top)),
        )
    } else {
        (100, 100)
    };

    let title_w = wide(TITLE);
    // SAFETY: registers class above; creates a modal popup owned by `owner`.
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("ReforgeDetailsDialog"),
            windows::core::PCWSTR(title_w.as_ptr()),
            style,
            pos_x,
            pos_y,
            win_w,
            win_h,
            Some(owner),
            None,
            Some(GetModuleHandleW(None).unwrap_or_default().into()),
            None,
        )
    }
    .ok()?;

    reforge_win::dark_mode::configure_dialog(hwnd);

    let mut client = RECT::default();
    // SAFETY: reads our newly created dialog's client rect.
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
    }
    let layout = DialogLayout::compute(client.right - client.left, client.bottom - client.top);

    let state = DetailsDialogState::new(columns.to_vec());
    let init_text = wide(&state.width_text);
    // SAFETY: creates a child numeric EDIT box inside the dialog client area.
    let edit = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("EDIT"),
            windows::core::PCWSTR(init_text.as_ptr()),
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                    (ES_NUMBER | ES_LEFT | ES_AUTOHSCROLL) as u32,
                ),
            layout.width_edit.x + 6,
            layout.width_edit.y + 4,
            (layout.width_edit.w - 12).max(20),
            (layout.width_edit.h - 8).max(12),
            Some(hwnd),
            None,
            Some(GetModuleHandleW(None).unwrap_or_default().into()),
            None,
        )
    }
    .ok();

    // SAFETY: creates a dark background brush and a Segoe UI Variable font for the child EDIT box.
    let (edit_brush, edit_font, orig_edit_proc) = unsafe {
        let brush = CreateSolidBrush(EDIT_BG_COLORREF);
        let font = CreateFontW(
            -12,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            FONT_CHARSET(1),
            FONT_OUTPUT_PRECISION(0),
            FONT_CLIP_PRECISION(0),
            FONT_QUALITY(5),
            0,
            w!("Segoe UI Variable Text"),
        );
        let mut orig: WNDPROC = None;
        if let Some(edit_hwnd) = edit {
            reforge_win::dark_mode::allow_dark_window(edit_hwnd);
            if !font.is_invalid() {
                let _ = SendMessageW(
                    edit_hwnd,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
            let _ = SendMessageW(edit_hwnd, EM_SETLIMITTEXT, Some(WPARAM(4)), Some(LPARAM(0)));
            let prev = SetWindowLongPtrW(edit_hwnd, GWLP_WNDPROC, edit_proc as *const () as isize);
            orig = std::mem::transmute::<isize, WNDPROC>(prev);
        }
        (brush, font, orig)
    };

    CTX.with(|c| {
        *c.borrow_mut() = Some(DialogContext {
            hwnd,
            edit: edit.unwrap_or_default(),
            edit_brush,
            edit_font,
            orig_edit_proc,
            state,
            text: UiText::new(12, 400),
            tracking_mouse: false,
            scroll_drag: None,
            scroll_hovered: false,
            done: false,
            accepted: false,
        });
    });

    // SAFETY: disable owner for modal interaction, show dialog, run message loop until dismissed.
    unsafe {
        let _ = EnableWindow(owner, false);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);
        let _ = SetFocus(Some(hwnd));

        let mut msg = MSG::default();
        loop {
            let done = CTX.with(|c| c.borrow().as_ref().is_none_or(|ctx| ctx.done));
            if done || !IsWindow(Some(hwnd)).as_bool() {
                break;
            }
            let r = GetMessageW(&mut msg, None, 0, 0).0;
            if r <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if IsWindow(Some(owner)).as_bool() {
            let _ = EnableWindow(owner, true);
            let _ = SetActiveWindow(owner);
            let _ = SetFocus(Some(owner));
        }
        if IsWindow(Some(hwnd)).as_bool() {
            let _ = DestroyWindow(hwnd);
        }
    }

    CTX.with(|c| {
        let ctx = c.borrow_mut().take()?;
        // SAFETY: free the GDI objects owned by this dialog context.
        unsafe {
            if !ctx.edit_brush.is_invalid() {
                let _ = DeleteObject(ctx.edit_brush.into());
            }
            if !ctx.edit_font.is_invalid() {
                let _ = DeleteObject(ctx.edit_font.into());
            }
        }
        ctx.accepted.then(|| ctx.state.into_columns())
    })
}

fn read_edit_text(edit: HWND) -> String {
    if edit.0.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 32];
    // SAFETY: valid writable buffer for our own child EDIT control.
    let len = unsafe { GetWindowTextW(edit, &mut buf) };
    String::from_utf16_lossy(&buf[..(len.max(0) as usize).min(buf.len())])
}

fn write_edit_text(edit: HWND, text: &str) {
    if edit.0.is_null() {
        return;
    }
    let wide_text = wide(text);
    // SAFETY: NUL-terminated string written to our own child EDIT control.
    unsafe {
        let _ = SetWindowTextW(edit, windows::core::PCWSTR(wide_text.as_ptr()));
    }
}

fn dialog_layout(hwnd: HWND) -> DialogLayout {
    let mut client = RECT::default();
    // SAFETY: reads the dialog's client rect.
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
    }
    DialogLayout::compute(client.right - client.left, client.bottom - client.top)
}

fn invalidate(hwnd: HWND) {
    // SAFETY: requests a repaint of our dialog window.
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn commit_edit(ctx: &mut DialogContext) {
    let text = read_edit_text(ctx.edit);
    let _ = ctx.state.parse_and_apply_width(&text);
}

fn finish(ctx: &mut DialogContext, accept: bool) {
    if accept {
        commit_edit(ctx);
        ctx.accepted = true;
    }
    ctx.done = true;
}

fn apply_button(ctx: &mut DialogContext, btn: DialogButton, list_h: i32) {
    match btn {
        DialogButton::MoveUp => {
            commit_edit(ctx);
            if ctx.state.move_up() {
                ctx.state.ensure_selected_visible(list_h);
                write_edit_text(ctx.edit, &ctx.state.width_text);
            }
        }
        DialogButton::MoveDown => {
            commit_edit(ctx);
            if ctx.state.move_down() {
                ctx.state.ensure_selected_visible(list_h);
                write_edit_text(ctx.edit, &ctx.state.width_text);
            }
        }
        DialogButton::Show => {
            ctx.state.show_selected();
        }
        DialogButton::Hide => {
            ctx.state.hide_selected();
        }
        DialogButton::Ok => finish(ctx, true),
        DialogButton::Cancel => finish(ctx, false),
    }
}

fn scroll_thumb_geom(
    layout: &DialogLayout,
    state: &DetailsDialogState,
    expanded: bool,
) -> Option<scrollbar::ThumbGeometry> {
    let max_scroll = state.max_scroll(layout.list.h);
    if max_scroll <= 0 {
        return None;
    }
    let track = TrackRect {
        x: layout.list.right() - SCROLLBAR_W - 1,
        y: layout.list.y + 1,
        w: SCROLLBAR_W,
        h: (layout.list.h - 2).max(1),
    };
    scrollbar::compute_thumb_with(
        track,
        Orientation::Vertical,
        state.scroll_px,
        max_scroll,
        layout.list.h,
        expanded,
        None,
    )
}

#[derive(Clone, Copy)]
struct ButtonVisual {
    enabled: bool,
    primary: bool,
    hovered: bool,
    pressed: bool,
}

fn paint_button(
    canvas: &mut Canvas,
    text: &UiText,
    rect: logic::Rect,
    label: &str,
    visual: ButtonVisual,
) {
    let (fill, border, fg) = if !visual.enabled {
        (BTN_DISABLED_BG, BTN_DISABLED_BORDER, TEXT_DISABLED)
    } else if visual.primary {
        let f = if visual.pressed {
            ACCENT_PRESSED
        } else if visual.hovered {
            ACCENT_HOVER
        } else {
            ACCENT
        };
        (f, f, TEXT_PRIMARY)
    } else if visual.pressed {
        (BTN_PRESSED, BTN_BORDER, TEXT_SECONDARY)
    } else if visual.hovered {
        (BTN_HOVER, BTN_BORDER, TEXT_PRIMARY)
    } else {
        (BTN_BG, BTN_BORDER, TEXT_PRIMARY)
    };
    draw::rounded_field_bordered(canvas, rect.as_tuple(), fill, border, BG_COLOR);
    let tw = text.width(label);
    let tx = rect.x + (rect.w - tw) / 2;
    let ty = rect.y + (rect.h - 14) / 2 - 1;
    text.draw_clipped(canvas, tx, ty, label, fg, rect.as_tuple());
}

fn paint_dialog(ctx: &DialogContext, hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: paired BeginPaint/EndPaint for our own window.
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
    let layout = dialog_layout(hwnd);
    if layout.width > 0
        && layout.height > 0
        && let Ok(mut canvas) = Canvas::new(layout.width, layout.height)
    {
        canvas.fill_rect(0, 0, layout.width, layout.height, BG_COLOR);

        // Instruction text (wrapped inside dialog width).
        let lines = logic::wrap_lines(INSTRUCTION, layout.instruction.w, |s| ctx.text.width(s));
        for (i, line) in lines.iter().take(3).enumerate() {
            ctx.text.draw(
                &mut canvas,
                layout.instruction.x,
                layout.instruction.y + (i as i32) * 16,
                line,
                TEXT_PRIMARY,
            );
        }

        // "Details:" label.
        ctx.text.draw(
            &mut canvas,
            layout.details_label.x,
            layout.details_label.y,
            DETAILS_LABEL,
            TEXT_PRIMARY,
        );

        // List container.
        let list = layout.list;
        draw::rounded_field_bordered(&mut canvas, list.as_tuple(), LIST_BG, LIST_BORDER, BG_COLOR);

        let vscroll = scroll_thumb_geom(
            &layout,
            &ctx.state,
            ctx.scroll_hovered || ctx.scroll_drag.is_some(),
        );
        let content_right = if vscroll.is_some() {
            list.right() - SCROLLBAR_W - 1
        } else {
            list.right() - 1
        };

        let first = (ctx.state.scroll_px / ROW_H).max(0) as usize;
        for (idx, col) in ctx.state.columns.iter().enumerate().skip(first) {
            let row_y = list.y + (idx as i32) * ROW_H - ctx.state.scroll_px;
            if row_y >= list.bottom() - 1 {
                break;
            }
            if row_y + ROW_H <= list.y + 1 {
                continue;
            }
            let selected = idx == ctx.state.selected;
            let hovered =
                matches!(ctx.state.hovered, DialogHit::Row(h) | DialogHit::Checkbox(h) if h == idx);
            let pill_x = list.x + 3;
            let pill_w = (content_right - list.x - 6).max(1);
            let pill_top = (row_y + 1).max(list.y + 1);
            let pill_bot = (row_y + ROW_H - 1).min(list.bottom() - 1);
            if selected {
                draw::rounded_hover_pill(
                    &mut canvas,
                    pill_x,
                    pill_top,
                    pill_w,
                    (pill_bot - pill_top).max(0),
                    list.x + 1,
                    content_right,
                    LIST_BG,
                    ROW_SELECTED,
                    0,
                );
                canvas.fill_rect(
                    pill_x + 1,
                    pill_top + 4,
                    3,
                    (pill_bot - pill_top - 8).max(4),
                    ACCENT_BAR,
                );
            } else if hovered {
                draw::rounded_hover_pill(
                    &mut canvas,
                    pill_x,
                    pill_top,
                    pill_w,
                    (pill_bot - pill_top).max(0),
                    list.x + 1,
                    content_right,
                    LIST_BG,
                    ROW_HOVER,
                    0,
                );
            }

            let cb = layout.checkbox_rect(idx, ctx.state.scroll_px);
            if cb.y > list.y && cb.bottom() < list.bottom() {
                let kind = if col.visible {
                    BoxKind::Checked
                } else {
                    BoxKind::Hover
                };
                checkbox::draw(&mut canvas, cb.x, cb.y, kind);
            }

            let text_x = cb.right() + 8;
            let text_y = row_y + (ROW_H - 14) / 2 - 1;
            let color = if col.id == ColumnId::Name {
                TEXT_SECONDARY
            } else {
                TEXT_PRIMARY
            };
            ctx.text.draw_clipped(
                &mut canvas,
                text_x,
                text_y,
                col.id.label(),
                color,
                (text_x, list.y + 1, content_right - 4, list.bottom() - 1),
            );
        }

        // Scrollbar inside list box when overflowing.
        if let Some(geom) = vscroll {
            canvas.fill_rect(
                geom.track.x,
                geom.track.y,
                geom.track.w,
                geom.track.h,
                SCROLL_TRACK_BG,
            );
            let expanded = ctx.scroll_hovered || ctx.scroll_drag.is_some();
            let thick = if expanded {
                scrollbar::THUMB_HOVER_THICKNESS
            } else {
                scrollbar::THUMB_REST_THICKNESS
            };
            let tx = geom.track.x + (geom.track.w - thick) / 2;
            canvas.fill_rect(tx, geom.thumb.y, thick, geom.thumb.h, SCROLL_THUMB);
        }

        // Side action buttons.
        for (btn, label) in [
            (DialogButton::MoveUp, BTN_MOVE_UP),
            (DialogButton::MoveDown, BTN_MOVE_DOWN),
            (DialogButton::Show, BTN_SHOW),
            (DialogButton::Hide, BTN_HIDE),
        ] {
            let enabled = ctx.state.is_button_enabled(btn);
            let hovered = ctx.state.hovered == DialogHit::Button(btn);
            let pressed = ctx.state.pressed == DialogHit::Button(btn);
            paint_button(
                &mut canvas,
                &ctx.text,
                layout.button_rect(btn),
                label,
                ButtonVisual {
                    enabled,
                    primary: false,
                    hovered,
                    pressed,
                },
            );
        }

        // Width label + dark frame around the native numeric EDIT control.
        ctx.text.draw_clipped(
            &mut canvas,
            layout.width_label.x,
            layout.width_label.y,
            WIDTH_LABEL,
            TEXT_PRIMARY,
            layout.width_label.as_tuple(),
        );
        // SAFETY: compares HWND with the child EDIT handle to highlight focus border.
        let edit_focused = unsafe { GetFocus() } == ctx.edit;
        let edit_border = if edit_focused {
            EDIT_BORDER_FOCUS
        } else {
            EDIT_BORDER
        };
        draw::rounded_field_bordered(
            &mut canvas,
            layout.width_edit.as_tuple(),
            EDIT_BG_RGB,
            edit_border,
            BG_COLOR,
        );

        // Bottom OK and Abbrechen buttons.
        for (btn, label, primary) in [
            (DialogButton::Ok, BTN_OK, true),
            (DialogButton::Cancel, BTN_CANCEL, false),
        ] {
            let hovered = ctx.state.hovered == DialogHit::Button(btn);
            let pressed = ctx.state.pressed == DialogHit::Button(btn);
            paint_button(
                &mut canvas,
                &ctx.text,
                layout.button_rect(btn),
                label,
                ButtonVisual {
                    enabled: true,
                    primary,
                    hovered,
                    pressed,
                },
            );
        }

        canvas.present(hdc);
    }
    // SAFETY: matches BeginPaint above.
    unsafe {
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_KEYDOWN {
        let vk = wp.0 as u16;
        if vk == VK_RETURN.0 {
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    finish(ctx, true);
                }
            });
            return LRESULT(0);
        }
        if vk == VK_ESCAPE.0 {
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    finish(ctx, false);
                }
            });
            return LRESULT(0);
        }
        if vk == VK_TAB.0 {
            let parent = CTX.with(|c| {
                let mut g = c.borrow_mut();
                let ctx = g.as_mut()?;
                commit_edit(ctx);
                Some(ctx.hwnd)
            });
            if let Some(parent) = parent {
                // SAFETY: returns keyboard focus to the dialog list.
                unsafe {
                    let _ = SetFocus(Some(parent));
                }
                invalidate(parent);
            }
            return LRESULT(0);
        }
    }
    let orig = CTX.with(|c| c.borrow().as_ref().and_then(|ctx| ctx.orig_edit_proc));
    if let Some(proc) = orig {
        // SAFETY: delegates unhandled messages to the original EDIT window procedure.
        unsafe { CallWindowProcW(Some(proc), hwnd, msg, wp, lp) }
    } else {
        // SAFETY: fallback default window proc.
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }
}

unsafe extern "system" fn dialog_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_CTLCOLOREDIT => {
            let brush = CTX.with(|c| {
                let g = c.borrow();
                let ctx = g.as_ref()?;
                // SAFETY: sets dark text and background colors on the EDIT DC.
                unsafe {
                    let hdc = windows::Win32::Graphics::Gdi::HDC(wp.0 as *mut _);
                    SetTextColor(hdc, COLORREF(0x00ff_ffff));
                    SetBkColor(hdc, EDIT_BG_COLORREF);
                }
                Some(ctx.edit_brush)
            });
            if let Some(b) = brush {
                LRESULT(b.0 as isize)
            } else {
                // SAFETY: fallback default handling.
                unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
            }
        }
        WM_PAINT => {
            CTX.with(|c| {
                if let Some(ctx) = c.borrow().as_ref() {
                    paint_dialog(ctx, hwnd);
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lp.0 & 0xffff) as i16 as i32;
            let y = ((lp.0 >> 16) & 0xffff) as i16 as i32;
            let layout = dialog_layout(hwnd);
            let need_repaint = CTX.with(|c| {
                let mut g = c.borrow_mut();
                let Some(ctx) = g.as_mut() else {
                    return false;
                };
                if !ctx.tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: local TRACKMOUSEEVENT for our live dialog window.
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    ctx.tracking_mouse = true;
                }
                if let Some((grab_y, start_scroll)) = ctx.scroll_drag {
                    if let Some(geom) = scroll_thumb_geom(
                        &layout,
                        &ctx.state,
                        ctx.scroll_hovered || ctx.scroll_drag.is_some(),
                    ) {
                        let travel = (geom.track_len - geom.thumb_len).max(1);
                        let delta = ((y - grab_y) * geom.max_scroll) / travel;
                        ctx.state.scroll_px = (start_scroll + delta).clamp(0, geom.max_scroll);
                    }
                    return true;
                }
                let hit = layout.hit_test(x, y, &ctx.state);
                let scroll_hover = hit == DialogHit::Scrollbar;
                let changed = hit != ctx.state.hovered || scroll_hover != ctx.scroll_hovered;
                ctx.state.hovered = hit;
                ctx.scroll_hovered = scroll_hover;
                changed
            });
            if need_repaint {
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    ctx.tracking_mouse = false;
                    ctx.state.hovered = DialogHit::None;
                    ctx.scroll_hovered = false;
                }
            });
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lp.0 & 0xffff) as i16 as i32;
            let y = ((lp.0 >> 16) & 0xffff) as i16 as i32;
            let layout = dialog_layout(hwnd);
            let mut focus_edit = None;
            CTX.with(|c| {
                let mut g = c.borrow_mut();
                let Some(ctx) = g.as_mut() else {
                    return;
                };
                let hit = layout.hit_test(x, y, &ctx.state);
                ctx.state.pressed = hit;
                match hit {
                    DialogHit::Scrollbar => {
                        if let Some(geom) = scroll_thumb_geom(
                            &layout,
                            &ctx.state,
                            ctx.scroll_hovered || ctx.scroll_drag.is_some(),
                        ) {
                            if y >= geom.thumb.y && y < geom.thumb.y + geom.thumb.h {
                                ctx.scroll_drag = Some((y, ctx.state.scroll_px));
                                // SAFETY: capture mouse during thumb drag.
                                unsafe {
                                    let _ = SetCapture(hwnd);
                                }
                            } else {
                                let page = layout.list.h.max(ROW_H);
                                let dir = if y < geom.thumb.y { -page } else { page };
                                ctx.state.scroll_by(dir, layout.list.h);
                            }
                        }
                    }
                    DialogHit::Checkbox(idx) => {
                        commit_edit(ctx);
                        ctx.state.select(idx);
                        ctx.state.toggle_at(idx);
                        write_edit_text(ctx.edit, &ctx.state.width_text);
                    }
                    DialogHit::Row(idx) => {
                        commit_edit(ctx);
                        ctx.state.select(idx);
                        write_edit_text(ctx.edit, &ctx.state.width_text);
                    }
                    DialogHit::WidthEdit => {
                        focus_edit = Some(ctx.edit);
                    }
                    _ => {}
                }
            });
            if let Some(edit) = focus_edit {
                // SAFETY: focus child edit box and select all digits for fast typing.
                unsafe {
                    let _ = SetFocus(Some(edit));
                    let _ = SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                }
            } else {
                // SAFETY: keep keyboard focus on the dialog for Up/Down/Space/Enter/Esc.
                unsafe {
                    let _ = SetFocus(Some(hwnd));
                }
            }
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let x = (lp.0 & 0xffff) as i16 as i32;
            let y = ((lp.0 >> 16) & 0xffff) as i16 as i32;
            let layout = dialog_layout(hwnd);
            CTX.with(|c| {
                let mut g = c.borrow_mut();
                let Some(ctx) = g.as_mut() else {
                    return;
                };
                if let DialogHit::Row(idx) | DialogHit::Checkbox(idx) =
                    layout.hit_test(x, y, &ctx.state)
                {
                    ctx.state.select(idx);
                    ctx.state.toggle_at(idx);
                    write_edit_text(ctx.edit, &ctx.state.width_text);
                }
            });
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lp.0 & 0xffff) as i16 as i32;
            let y = ((lp.0 >> 16) & 0xffff) as i16 as i32;
            let layout = dialog_layout(hwnd);
            CTX.with(|c| {
                let mut g = c.borrow_mut();
                let Some(ctx) = g.as_mut() else {
                    return;
                };
                if ctx.scroll_drag.take().is_some() {
                    // SAFETY: ends mouse capture started on scrollbar thumb press.
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    return;
                }
                let pressed = std::mem::take(&mut ctx.state.pressed);
                let hit = layout.hit_test(x, y, &ctx.state);
                if let DialogHit::Button(btn) = pressed
                    && hit == DialogHit::Button(btn)
                    && ctx.state.is_button_enabled(btn)
                {
                    apply_button(ctx, btn, layout.list.h);
                }
            });
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xffff) as i16 as i32;
            let layout = dialog_layout(hwnd);
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    let steps = -(delta * 3) / 120;
                    ctx.state.scroll_by(steps * ROW_H, layout.list.h);
                }
            });
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wp.0 as u16;
            let layout = dialog_layout(hwnd);
            let mut focus_edit = None;
            CTX.with(|c| {
                let mut g = c.borrow_mut();
                let Some(ctx) = g.as_mut() else {
                    return;
                };
                let page_rows = (layout.list.h / ROW_H).max(1) as isize;
                match vk {
                    k if k == VK_UP.0 => {
                        commit_edit(ctx);
                        if ctx.state.move_selected_by(-1) {
                            ctx.state.ensure_selected_visible(layout.list.h);
                            write_edit_text(ctx.edit, &ctx.state.width_text);
                        }
                    }
                    k if k == VK_DOWN.0 => {
                        commit_edit(ctx);
                        if ctx.state.move_selected_by(1) {
                            ctx.state.ensure_selected_visible(layout.list.h);
                            write_edit_text(ctx.edit, &ctx.state.width_text);
                        }
                    }
                    k if k == VK_HOME.0 => {
                        commit_edit(ctx);
                        if ctx.state.select(0) {
                            ctx.state.ensure_selected_visible(layout.list.h);
                            write_edit_text(ctx.edit, &ctx.state.width_text);
                        }
                    }
                    k if k == VK_END.0 => {
                        commit_edit(ctx);
                        let last = ctx.state.columns.len().saturating_sub(1);
                        if ctx.state.select(last) {
                            ctx.state.ensure_selected_visible(layout.list.h);
                            write_edit_text(ctx.edit, &ctx.state.width_text);
                        }
                    }
                    k if k == VK_PRIOR.0 => {
                        commit_edit(ctx);
                        if ctx.state.move_selected_by(-page_rows) {
                            ctx.state.ensure_selected_visible(layout.list.h);
                            write_edit_text(ctx.edit, &ctx.state.width_text);
                        }
                    }
                    k if k == VK_NEXT.0 => {
                        commit_edit(ctx);
                        if ctx.state.move_selected_by(page_rows) {
                            ctx.state.ensure_selected_visible(layout.list.h);
                            write_edit_text(ctx.edit, &ctx.state.width_text);
                        }
                    }
                    k if k == VK_SPACE.0 => {
                        ctx.state.toggle_selected();
                    }
                    k if k == VK_RETURN.0 => {
                        finish(ctx, true);
                    }
                    k if k == VK_ESCAPE.0 => {
                        finish(ctx, false);
                    }
                    k if k == VK_TAB.0 => {
                        focus_edit = Some(ctx.edit);
                    }
                    _ => {}
                }
            });
            if let Some(edit) = focus_edit {
                // SAFETY: focus child edit box and select all digits.
                unsafe {
                    let _ = SetFocus(Some(edit));
                    let _ = SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                }
            }
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    finish(ctx, false);
                }
            });
            LRESULT(0)
        }
        WM_DESTROY => {
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    ctx.done = true;
                }
            });
            LRESULT(0)
        }
        _ => {
            // SAFETY: default processing for unhandled messages.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
    }
}
