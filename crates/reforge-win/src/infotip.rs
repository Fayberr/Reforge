//! The classic tooltip boxes Explorer still uses beside the rounded XAML ones: a file or folder's
//! info tip, the help of the status bar's view buttons, and the light ones of the window buttons.
//!
//! Layout measured on stock (2026-12-24): a 1 px `#767676` border around `#2b2b2b`, the status
//! font, lines 15 px apart starting 2 px under the top edge and 6 px from the left, `text + 13`
//! wide and `15 * lines + 5` high, with the classic drop shadow of the window class.

use std::ffi::c_void;

use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::{
            Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute},
            Gdi::{
                BeginPaint, CreateFontIndirectW, CreateSolidBrush, DT_CALCRECT, DT_NOPREFIX,
                DT_SINGLELINE, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect, GetDC,
                GetTextMetricsW, HDC, HFONT, PAINTSTRUCT, ReleaseDC, SelectObject, SetBkMode,
                SetTextColor, TEXTMETRICW, TRANSPARENT,
            },
        },
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
            LibraryLoader::GetModuleHandleW,
        },
        UI::{
            Shell::{
                Common::ITEMIDLIST, IQueryInfo, IShellFolder, QITIPF_USESLOWTIP, SHBindToParent,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, Result, w},
};

const TEXT_Y: i32 = 2;

/// Which of stock's classic boxes to draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// The dark box of a file or folder.
    Item,
    /// The same box, wrapping a sentence.
    Help,
    /// The light box of the minimize and close buttons.
    Caption,
}

/// Colours as `0x00BBGGRR`, the text's offset, what the width adds to the text's and the height to
/// the lines', and the width to wrap at (all measured on stock).
struct Metrics {
    background: u32,
    border: u32,
    text: u32,
    text_x: i32,
    pad_w: i32,
    pad_h: i32,
    wrap: Option<i32>,
}

impl Look {
    fn metrics(self) -> Metrics {
        let item = Metrics {
            background: 0x002b_2b2b,
            border: 0x0076_7676,
            text: 0x00ff_ffff,
            text_x: 6,
            pad_w: 13,
            pad_h: 5,
            wrap: None,
        };
        match self {
            Look::Item => item,
            // Stock breaks its German view button help between 157 and about 200 px.
            Look::Help => Metrics {
                wrap: Some(180),
                ..item
            },
            Look::Caption => Metrics {
                background: 0x00e1_ffff,
                border: 0x0064_6464,
                text: 0,
                text_x: 3,
                pad_w: 6,
                pad_h: 4,
                wrap: None,
            },
        }
    }
}

/// The shell's info tip for the item with this parsing name (a path, or `::{...}`), one entry per
/// line. Asks the item's own handler, which may read the file or walk a folder, so call it away
/// from the UI thread. The calling thread must have COM initialized.
pub fn text(parsing_name: &str) -> Option<String> {
    // Items of the shell namespace are named by their encoded item ID ("pidl:..."), which must
    // not be parsed as text: that makes a web address of it.
    let id = crate::namespace::resolve(parsing_name).ok()?;
    let pidl = id.as_ptr();
    let tip = (|| {
        let mut child: *mut ITEMIDLIST = std::ptr::null_mut();
        // SAFETY: `id` owns the absolute list; `child` points into it.
        let folder: IShellFolder = unsafe { SHBindToParent(pidl, Some(&mut child)) }.ok()?;
        // SAFETY: `child` belongs to `folder` and outlives the call.
        let info: IQueryInfo =
            unsafe { folder.GetUIObjectOf(HWND::default(), &[child.cast_const()], None) }.ok()?;
        // SAFETY: the returned string is allocated for the caller and freed here.
        unsafe {
            // The slow tip is what adds "Leerer Ordner" or a folder's size, as Explorer shows.
            let tip = info.GetInfoTip(QITIPF_USESLOWTIP).ok()?;
            if tip.is_null() {
                return None;
            }
            let text = tip.to_string().ok();
            CoTaskMemFree(Some(tip.0.cast::<c_void>()));
            text
        }
    })();
    tip.filter(|tip| !tip.trim().is_empty())
}

/// [`text`] for a thread that has not initialized COM yet.
pub fn text_for_thread(parsing_name: &str) -> Option<String> {
    // SAFETY: balanced below, on this thread.
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let tip = text(parsing_name);
    if initialized {
        // SAFETY: balances the successful CoInitializeEx above; all COM objects are released.
        unsafe { CoUninitialize() };
    }
    tip
}

struct Content {
    look: Look,
    font: HFONT,
    lines: Vec<Vec<u16>>,
    line_h: i32,
    size: (i32, i32),
}

impl Drop for Content {
    fn drop(&mut self) {
        // SAFETY: the font was created for this content and is deleted once.
        unsafe {
            let _ = DeleteObject(self.font.into());
        }
    }
}

/// An open info tip. Dropping it closes it.
pub struct Popup {
    hwnd: HWND,
    content: Box<Content>,
}

impl Drop for Popup {
    fn drop(&mut self) {
        // SAFETY: we own the window; its content outlives this call.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

impl Popup {
    pub fn size(&self) -> (i32, i32) {
        self.content.size
    }
}

/// The font the system sets for tooltips and status bars.
fn status_font() -> Option<HFONT> {
    let mut metrics = NONCLIENTMETRICSW {
        cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure and its size match.
    unsafe {
        SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            metrics.cbSize,
            Some((&mut metrics as *mut NONCLIENTMETRICSW).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .ok()?;
    // SAFETY: a font from the system's own description.
    let font = unsafe { CreateFontIndirectW(&metrics.lfStatusFont) };
    (!font.is_invalid()).then_some(font)
}

/// Width of one line as `DrawTextW` draws it with the font selected into `dc`.
fn line_width(dc: HDC, line: &[u16]) -> i32 {
    let mut at = RECT::default();
    let mut text = line.to_vec();
    // SAFETY: measures into a local rectangle; nothing is drawn.
    unsafe {
        DrawTextW(
            dc,
            &mut text,
            &mut at,
            DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT,
        );
    }
    at.right - at.left
}

/// Break `text` at spaces so that no line is wider than `limit`, where a single word allows it.
fn wrap(dc: HDC, text: &str, limit: Option<i32>) -> Vec<Vec<u16>> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let Some(limit) = limit else {
            lines.push(paragraph.encode_utf16().collect());
            continue;
        };
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let longer = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            let wide: Vec<u16> = longer.encode_utf16().collect();
            if !line.is_empty() && line_width(dc, &wide) > limit {
                lines.push(line.encode_utf16().collect());
                line = word.to_owned();
            } else {
                line = longer;
            }
        }
        lines.push(line.encode_utf16().collect());
    }
    lines
}

fn measure(text: &str, look: Look) -> Option<Content> {
    let font = status_font()?;
    let mut content = Content {
        look,
        font,
        lines: Vec::new(),
        line_h: 15,
        size: (0, 0),
    };
    // SAFETY: a screen device context used only for measuring, with our font selected for it.
    unsafe {
        let dc = GetDC(None);
        let previous = SelectObject(dc, font.into());
        let mut font_metrics = TEXTMETRICW::default();
        if GetTextMetricsW(dc, &mut font_metrics).as_bool() {
            content.line_h = font_metrics.tmHeight;
        }
        let metrics = look.metrics();
        content.lines = wrap(dc, text, metrics.wrap);
        let widest = content
            .lines
            .iter()
            .map(|line| line_width(dc, line))
            .max()
            .unwrap_or(0);
        SelectObject(dc, previous);
        ReleaseDC(None, dc);
        content.size = (
            widest + metrics.pad_w,
            content.lines.len() as i32 * content.line_h + metrics.pad_h,
        );
    }
    Some(content)
}

/// Show `text` with the box's top left corner at the screen position `at`, or, when it would leave
/// the monitor's work area, moved left and above `at`.
pub fn show(owner: HWND, at: (i32, i32), text: &str, look: Look) -> Option<Popup> {
    let content = Box::new(measure(text, look)?);
    let (width, height) = content.size;
    let work =
        crate::dark_mode::monitor_work_area(windows::Win32::Foundation::POINT { x: at.0, y: at.1 });
    let x = at.0.clamp(work.left, (work.right - width).max(work.left));
    let y = if at.1 + height > work.bottom {
        (at.1 - 18 - height - 2).max(work.top)
    } else {
        at.1
    };
    let hwnd = create(owner, (x, y), &content).ok()?;
    Some(Popup { hwnd, content })
}

fn create(owner: HWND, at: (i32, i32), content: &Content) -> Result<HWND> {
    static REGISTER: std::sync::Once = std::sync::Once::new();
    // Stock's window button tooltips cast no shadow, the others the classic one.
    let (shadowed, plain) = (w!("ReforgeInfoTip"), w!("ReforgeCaptionTip"));
    REGISTER.call_once(|| {
        for (name, style) in [(shadowed, CS_DROPSHADOW), (plain, Default::default())] {
            // SAFETY: a process local class with a static window procedure.
            unsafe {
                let class = WNDCLASSW {
                    style,
                    lpfnWndProc: Some(window_proc),
                    hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
                    lpszClassName: name,
                    ..Default::default()
                };
                let _ = RegisterClassW(&class);
            }
        }
    });
    let class = if content.look == Look::Caption {
        plain
    } else {
        shadowed
    };
    // SAFETY: the content is boxed by the caller and outlives the window.
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            class,
            PCWSTR::null(),
            WS_POPUP,
            at.0,
            at.1,
            content.size.0,
            content.size.1,
            Some(owner),
            None,
            Some(GetModuleHandleW(None)?.into()),
            Some((content as *const Content).cast()),
        )?;
        let square = DWMWCP_DONOTROUND.0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&square as *const i32).cast(),
            4,
        );
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        Ok(hwnd)
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            // SAFETY: lpCreateParams is the content passed to CreateWindowExW above.
            unsafe {
                let create = &*(lp.0 as *const CREATESTRUCTW);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            }
            // SAFETY: the default handling completes creation.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT | WM_PRINTCLIENT => {
            // SAFETY: the content pointer stays valid until the window is destroyed. Every GDI
            // object made here is released before returning.
            unsafe {
                let mut ps = PAINTSTRUCT::default();
                let dc = if msg == WM_PAINT {
                    BeginPaint(hwnd, &mut ps)
                } else {
                    HDC(wp.0 as *mut c_void)
                };
                let content = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Content;
                if let Some(content) = content.as_ref() {
                    let rect = RECT {
                        left: 0,
                        top: 0,
                        right: content.size.0,
                        bottom: content.size.1,
                    };
                    let metrics = content.look.metrics();
                    let background = CreateSolidBrush(COLORREF(metrics.background));
                    let border = CreateSolidBrush(COLORREF(metrics.border));
                    FillRect(dc, &rect, background);
                    FrameRect(dc, &rect, border);
                    let _ = DeleteObject(background.into());
                    let _ = DeleteObject(border.into());
                    let previous = SelectObject(dc, content.font.into());
                    SetBkMode(dc, TRANSPARENT);
                    SetTextColor(dc, COLORREF(metrics.text));
                    // `DrawTextW`, as the tooltip control uses: it kerns, `ExtTextOutW` not.
                    for (i, line) in content.lines.iter().enumerate() {
                        let top = TEXT_Y + i as i32 * content.line_h;
                        let mut at = RECT {
                            left: metrics.text_x,
                            top,
                            right: content.size.0,
                            bottom: top + content.line_h,
                        };
                        let mut text = line.clone();
                        DrawTextW(dc, &mut text, &mut at, DT_SINGLELINE | DT_NOPREFIX);
                    }
                    SelectObject(dc, previous);
                }
                if msg == WM_PAINT {
                    let _ = EndPaint(hwnd, &ps);
                }
            }
            LRESULT(0)
        }
        // SAFETY: forwards untouched messages for this live window.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}
