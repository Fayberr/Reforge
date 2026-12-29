//! The dark drop-down under the address field (Windows part): a layered popup that never takes
//! the focus from the edit control, drawn from `address_list::List`. A child of `window` for its
//! private state. The look of the panel is measured (see `address_list`); the colour of the hovered
//! and chosen row is an UNMEASURED GUESS until the cases `addr-*` have been run on stock.

use std::cell::RefCell;

use reforge_ui::{Canvas, TextSurface};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, IDC_ARROW,
            LoadCursorW, MA_NOACTIVATE, PostMessageW, RegisterClassW, SW_SHOWNOACTIVATE,
            SetWindowTextW, ShowWindow, WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
            WM_MOUSEWHEEL, WNDCLASSW, WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        },
    },
    core::{PCWSTR, w},
};

use super::{CONTENT_X, Frame, WM_APP_ADDR_FOLDERS, WM_APP_ADDR_PICK, wide, with_app};
use crate::address_list::{self as logic, List};
use crate::uitext::UiText;

const PANEL: u32 = 0x2c_2c2c;
const BORDER: u32 = 0x12_1212;
/// UNMEASURED GUESS: the row under the pointer and the row chosen with the keys.
const ROW_HOVER: u32 = 0x38_3838;
const TEXT_COLOR: u32 = 0xff_ffff;

struct Popup {
    hwnd: HWND,
    owner: HWND,
    list: List,
    at: (i32, i32),
    width: i32,
}

thread_local! {
    static STATE: RefCell<Option<Popup>> = const { RefCell::new(None) };
    static RECENT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The folder being read in the background, empty when none is.
    static PENDING: RefCell<String> = const { RefCell::new(String::new()) };
    static TEXT: UiText = UiText::new(14, 400);
    /// A text set by a key in the list must not start a new search for completions.
    static SUPPRESS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Is the list open?
pub(crate) fn is_open() -> bool {
    STATE.with(|s| s.borrow().is_some())
}

/// Close the list. Returns true when it was open.
pub(crate) fn close() -> bool {
    let popup = STATE.with(|s| s.borrow_mut().take());
    match popup {
        Some(p) => {
            // SAFETY: destroys the popup window this module created.
            let _ = unsafe { DestroyWindow(p.hwnd) };
            true
        }
        None => false,
    }
}

fn edit_text(app: &super::App) -> String {
    let Some(edit) = app.edit else {
        return String::new();
    };
    let mut buf = [0u16; 2048];
    // SAFETY: `buf` is a valid writable buffer of the length passed; the control is ours.
    let n = unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(edit, &mut buf) };
    String::from_utf16_lossy(&buf[..(n.max(0) as usize).min(buf.len())])
}

/// What the background reader found last: the folder as typed and the folders inside it.
static FOLDERS: std::sync::Mutex<Option<(String, Vec<String>)>> = std::sync::Mutex::new(None);

/// The folders inside `dir` (as typed: it may hold `%VAR%`), without hidden and system ones.
fn read_folders(dir: &str, show_hidden: bool) -> Vec<String> {
    use std::os::windows::fs::MetadataExt;
    let Ok(read) = std::fs::read_dir(super::expand_env(dir)) else {
        return Vec::new();
    };
    read.flatten()
        .take(5000)
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            let hidden = meta.file_attributes() & 0x6 != 0;
            (meta.is_dir() && (show_hidden || !hidden))
                .then(|| e.file_name().to_string_lossy().into_owned())
        })
        .collect()
}

/// The folders inside `dir` if they are already read. Otherwise a background thread reads them
/// (a network path can take seconds) and `WM_APP_ADDR_FOLDERS` comes when they are there.
fn folders_of(hwnd: HWND, dir: &str) -> Vec<String> {
    if let Ok(known) = FOLDERS.lock()
        && let Some((at, names)) = known.as_ref()
        && at == dir
    {
        return names.clone();
    }
    if PENDING.with(|p| p.replace(dir.to_owned())) == dir {
        return Vec::new();
    }
    let show_hidden =
        with_app(|app| app.explorer_preferences.show_hidden == Some(true)).unwrap_or(false);
    let (dir, target) = (dir.to_owned(), hwnd.0 as isize);
    std::thread::spawn(move || {
        let names = read_folders(&dir, show_hidden);
        if let Ok(mut known) = FOLDERS.lock() {
            *known = Some((dir, names));
        }
        let hwnd = HWND(target as *mut _);
        // SAFETY: posting to a window that is gone only fails.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_ADDR_FOLDERS, WPARAM(0), LPARAM(0)) };
    });
    Vec::new()
}

/// The background reader is done: list the matches if they are still for what is typed.
pub(crate) fn on_folders(hwnd: HWND) {
    let editing = with_app(|app| app.edit.is_some()).unwrap_or(false);
    let wanted = PENDING.with(|p| p.replace(String::new()));
    let arrived = FOLDERS
        .lock()
        .is_ok_and(|k| k.as_ref().is_some_and(|(at, _)| *at == wanted));
    if editing && arrived {
        on_change(hwnd);
    } else if !arrived {
        // An older folder's result: the wanted one is still being read.
        PENDING.with(|p| p.replace(wanted));
    }
}

/// Open the list with the recently typed paths (Ctrl+L, Alt+D, F4, a click on the field).
pub(crate) fn open_recent(hwnd: HWND) {
    // Read folders again for each use of the field, they may have changed meanwhile.
    if let Ok(mut known) = FOLDERS.lock() {
        *known = None;
    }
    let recent = logic::typed_paths_in_order(reforge_win::explorer_prefs::typed_paths());
    RECENT.with(|r| *r.borrow_mut() = recent.clone());
    let original = with_app(|app| edit_text(app)).unwrap_or_default();
    show(hwnd, List::new(recent, original));
}

/// The text in the field changed by typing: list the folders that start with it.
pub(crate) fn on_change(hwnd: HWND) {
    if SUPPRESS.with(std::cell::Cell::get) {
        return;
    }
    let text = with_app(|app| edit_text(app)).unwrap_or_default();
    let recent = RECENT.with(|r| r.borrow().clone());
    let items = if text.is_empty() {
        recent.clone()
    } else {
        logic::completions(&text, &recent, &|dir| folders_of(hwnd, dir))
    };
    show(hwnd, List::new(items, text));
}

/// Up or Down in the field. Returns true when the list used the key.
pub(crate) fn key(hwnd: HWND, vk: u16, down: bool) -> bool {
    let _ = vk;
    if !is_open() {
        if down {
            open_recent(hwnd);
            return true;
        }
        return false;
    }
    let next = STATE.with(|s| {
        s.borrow_mut()
            .as_mut()
            .and_then(|p| p.list.step(if down { 1 } else { -1 }))
    });
    if let Some(text) = next {
        set_edit_text(&text);
        redraw();
    }
    true
}

fn set_edit_text(text: &str) {
    let Some(edit) = with_app(|app| app.edit).flatten() else {
        return;
    };
    SUPPRESS.with(|s| s.set(true));
    let t = wide(text);
    // SAFETY: sets the text of our own edit control from a NUL terminated buffer; the selection
    // message puts the caret at the end.
    unsafe {
        let _ = SetWindowTextW(edit, PCWSTR(t.as_ptr()));
        windows::Win32::UI::WindowsAndMessaging::SendMessageW(
            edit,
            0x00B1,
            Some(WPARAM(usize::MAX >> 1)),
            Some(LPARAM(-1)),
        );
    }
    SUPPRESS.with(|s| s.set(false));
}

/// A row was clicked: its text goes into the field and the list closes. Returns true when there
/// was such a row (the owner then commits the address).
pub(crate) fn apply_pick(i: usize) -> bool {
    let text = STATE.with(|s| {
        s.borrow()
            .as_ref()
            .and_then(|p| p.list.items.get(i).cloned())
    });
    let Some(text) = text else { return false };
    set_edit_text(&text);
    close();
    true
}

fn show(owner: HWND, list: List) {
    if list.items.is_empty() {
        close();
        return;
    }
    let Some(field) = with_app(|app| {
        crate::fullscreen::overlay_field_rect(
            app.fullscreen.is_active(),
            Frame::address_rect(app.extent().0),
        )
    }) else {
        return;
    };
    let width = field.2 - field.0 + 2;
    let at = reforge_win::namespace::screen_point(
        owner,
        POINT {
            x: field.0 - CONTENT_X - 1,
            y: field.3,
        },
    );
    let height = list.height();
    let exists = STATE.with(|s| s.borrow().is_some());
    if !exists {
        register_class();
        // SAFETY: a non-activating, topmost, layered tool popup owned by our window; the edit
        // control keeps the keyboard focus.
        let created = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                w!("ReforgeAddressList"),
                PCWSTR::null(),
                WS_POPUP | WS_CLIPSIBLINGS,
                at.x,
                at.y,
                width,
                height,
                Some(owner),
                None,
                GetModuleHandleW(None).ok().map(Into::into),
                None,
            )
        };
        let Ok(hwnd) = created else { return };
        STATE.with(|s| {
            *s.borrow_mut() = Some(Popup {
                hwnd,
                owner,
                list: list.clone(),
                at: (at.x, at.y),
                width,
            });
        });
        draw();
        // SAFETY: shows our own popup without activating it.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    } else {
        STATE.with(|s| {
            if let Some(p) = s.borrow_mut().as_mut() {
                p.list = list;
                p.at = (at.x, at.y);
                p.width = width;
            }
        });
        draw();
    }
}

fn redraw() {
    draw();
}

/// Paint the panel into the layered window.
fn draw() {
    let Some((hwnd, list, at, width)) = STATE.with(|s| {
        s.borrow()
            .as_ref()
            .map(|p| (p.hwnd, p.list.clone(), p.at, p.width))
    }) else {
        return;
    };
    let height = list.height();
    let Ok(mut canvas) = Canvas::new(width, height) else {
        return;
    };
    canvas.fill_rect(0, 0, width, height, BORDER);
    canvas.fill_rect(1, 1, width - 2, height - 2, PANEL);
    TEXT.with(|text| {
        for i in list.scroll..list.items.len() {
            let top = list.row_top(i);
            if top >= height - logic::PAD_BOTTOM {
                break;
            }
            let lit = list.selected == Some(i) || list.hover == Some(i);
            let bg = if lit { ROW_HOVER } else { PANEL };
            if lit {
                reforge_kit::draw::aa_rounded_rect(
                    &mut canvas,
                    (4, top + 2, width - 4, top + logic::ROW_H - 2),
                    ROW_HOVER,
                    PANEL,
                    &reforge_kit::draw::R4,
                );
            }
            let label = text.fit(&list.items[i], width - logic::TEXT_X - 16);
            text.draw_on_surface(
                &mut canvas,
                (logic::TEXT_X, top + 14),
                &label,
                TEXT_COLOR,
                255,
                TextSurface {
                    premultiplied: bg,
                    alpha: 255,
                    backdrop: bg,
                },
            );
        }
    });
    let pixels: Vec<u32> = canvas
        .pixels()
        .iter()
        .enumerate()
        .map(|(n, &rgb)| {
            let (x, y) = ((n as i32) % width, (n as i32) / width);
            let near = x < logic::RADIUS
                || x >= width - logic::RADIUS
                || y < logic::RADIUS
                || y >= height - logic::RADIUS;
            let a = if near {
                u32::from(logic::corner_alpha(x, y, width, height, logic::RADIUS))
            } else {
                255
            };
            let ch = |shift: u32| (((rgb >> shift) & 255) * a / 255) << shift;
            (a << 24) | ch(16) | ch(8) | ch(0)
        })
        .collect();
    reforge_win::popup::present_layered(hwnd, at, (width, height), &pixels);
}

fn register_class() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: registers our process-local window class once with a valid window procedure.
        unsafe {
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(list_proc),
                hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: w!("ReforgeAddressList"),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
        }
    });
}

unsafe extern "system" fn list_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let y = ((lp.0 >> 16) & 0xffff) as i16 as i32;
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let changed = STATE.with(|s| {
                let Ok(mut guard) = s.try_borrow_mut() else {
                    return false;
                };
                let Some(p) = guard.as_mut() else {
                    return false;
                };
                let row = p.list.row_at(y);
                let changed = p.list.hover != row;
                p.list.hover = row;
                changed
            });
            if changed {
                draw();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // UNMEASURED GUESS: three rows a notch.
            let delta = ((wp.0 >> 16) & 0xffff) as i16 as i32;
            STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut()
                    && let Some(p) = guard.as_mut()
                {
                    p.list.scroll_by(-delta / 120 * 3);
                }
            });
            draw();
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let hit = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().and_then(|p| Some((p.owner, p.list.row_at(y)?))))
            });
            if let Some((owner, row)) = hit {
                // SAFETY: posts to our own main window, which handles the pick.
                let _ =
                    unsafe { PostMessageW(Some(owner), WM_APP_ADDR_PICK, WPARAM(row), LPARAM(0)) };
            }
            LRESULT(0)
        }
        // SAFETY: default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}
