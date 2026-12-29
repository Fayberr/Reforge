//! Safe DWM helpers for the Explorer custom frame. No registry or global settings.
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::{
        Dwm::*,
        Gdi::{HDC, ScreenToClient},
    },
    Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow},
    System::{
        StationsAndDesktops::{GetThreadDesktop, GetUserObjectInformationW, UOI_NAME},
        Threading::GetCurrentThreadId,
    },
    UI::{Controls::MARGINS, WindowsAndMessaging::*},
};

#[derive(Debug)]
pub struct Support {
    pub dark: bool,
    pub mica: bool,
    pub corners: bool,
    pub glass: bool,
}

/// Ask DWM for the real material, dark caption and rounded outer frame. Invisible desktops
/// have no composed wallpaper surface, so they use the measured opaque fallback.
pub fn configure(hwnd: HWND) -> Support {
    // SAFETY: all attribute values have the documented four-byte size and outlive each call.
    unsafe {
        let attr = |key, value: u32| {
            DwmSetWindowAttribute(hwnd, key, (&value as *const u32).cast(), 4).is_ok()
        };
        let dark = attr(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
        let mica = attr(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TABBEDWINDOW.0 as u32);
        let corners = attr(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0 as u32);
        let _ = attr(DWMWA_BORDER_COLOR, 0x002f2f2f);
        let mut name = [0u16; 128];
        let mut needed = 0;
        let desktop = GetThreadDesktop(GetCurrentThreadId());
        let default_desktop = desktop.is_ok_and(|d| {
            GetUserObjectInformationW(
                windows::Win32::Foundation::HANDLE(d.0),
                UOI_NAME,
                Some(name.as_mut_ptr().cast()),
                std::mem::size_of_val(&name) as u32,
                Some(&mut needed),
            )
            .is_ok()
                && String::from_utf16_lossy(&name[..name.iter().position(|&x| x == 0).unwrap_or(0)])
                    == "Default"
        });
        let glass = mica && default_desktop && DwmIsCompositionEnabled().is_ok_and(|b| b.as_bool());
        let _ = DwmExtendFrameIntoClientArea(
            hwnd,
            &MARGINS {
                cyTopHeight: 40,
                ..Default::default()
            },
        );
        Support {
            dark,
            mica,
            corners,
            glass,
        }
    }
}

/// Configure a dark opaque top-level window frame without extending DWM glass into the client
/// area (`cyTopHeight = 0`). Prevents the translucent `#404040` title-bar stripe on real desktops
/// for apps that paint their own solid `#202020` title bar.
pub fn configure_opaque_dark(hwnd: HWND) -> Support {
    // SAFETY: all attribute values have the documented four-byte size and outlive each call.
    unsafe {
        let attr = |key, value: u32| {
            DwmSetWindowAttribute(hwnd, key, (&value as *const u32).cast(), 4).is_ok()
        };
        let dark = attr(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
        let _ = attr(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE.0 as u32);
        let corners = attr(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0 as u32);
        let _ = attr(DWMWA_BORDER_COLOR, 0x002f2f2f);
        Support {
            dark,
            mica: false,
            corners,
            glass: false,
        }
    }
}

/// Keep the native side and bottom resize margins; remove only the standard caption inset.
pub fn client_rect(hwnd: HWND, rect: &mut RECT) {
    // SAFETY: queries on this live window and system metrics, no borrowed pointers retained.
    unsafe {
        let border = GetSystemMetrics(SM_CXSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER);
        rect.left += border;
        rect.right -= border;
        rect.bottom -= border;
        // Maximized, stock keeps the layout of a normal window: the tab strip starts at the top of
        // the window rectangle, whose first `border` rows lie above the screen (measured
        // 2026-12-25: the tab icon sits at screen row 9, not 17). So the top is not moved down.
        let _ = hwnd;
    }
}

pub fn client_point(hwnd: HWND, mut p: POINT) -> POINT {
    // SAFETY: local point and live window.
    unsafe {
        let _ = ScreenToClient(hwnd, &mut p);
    }
    p
}

/// DWM must see hit testing and leave events even when the application paints the glyphs.
pub fn dwm_mouse(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if !matches!(msg, WM_NCHITTEST | WM_NCMOUSEMOVE | WM_NCMOUSELEAVE) {
        return None;
    }
    let mut result = LRESULT(0);
    // SAFETY: these mouse messages contain only coordinates, not application pointers.
    unsafe {
        DwmDefWindowProc(hwnd, msg, wp, lp, &mut result)
            .as_bool()
            .then_some(result)
    }
}

/// Native resize hits, including the upper corners after removing the caption inset.
pub fn resize_hit(hwnd: HWND, p: POINT) -> Option<LRESULT> {
    // SAFETY: only window geometry is queried, into a live local rectangle.
    unsafe {
        if IsZoomed(hwnd).as_bool() {
            return None;
        }
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).ok()?;
        let border = GetSystemMetrics(SM_CXSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER);
        let left = p.x < r.left + border;
        let right = p.x >= r.right - border;
        let top = p.y < r.top + border;
        let bottom = p.y >= r.bottom - border;
        let hit = match (left, right, top, bottom) {
            (true, _, true, _) => HTTOPLEFT,
            (_, true, true, _) => HTTOPRIGHT,
            (true, _, _, true) => HTBOTTOMLEFT,
            (_, true, _, true) => HTBOTTOMRIGHT,
            (true, _, _, _) => HTLEFT,
            (_, true, _, _) => HTRIGHT,
            (_, _, true, _) => HTTOP,
            (_, _, _, true) => HTBOTTOM,
            _ => return None,
        };
        Some(LRESULT(hit as isize))
    }
}

pub fn maximized(hwnd: HWND) -> bool {
    // SAFETY: plain query of this window.
    unsafe { IsZoomed(hwnd).as_bool() }
}

pub fn caption_action(hwnd: HWND, hit: u32) {
    // SAFETY: only this application's window receives the standard command.
    unsafe {
        let command = match hit {
            HTMINBUTTON => SC_MINIMIZE,
            HTMAXBUTTON if IsZoomed(hwnd).as_bool() => SC_RESTORE,
            HTMAXBUTTON => SC_MAXIMIZE,
            HTCLOSE => SC_CLOSE,
            _ => return,
        };
        let _ = PostMessageW(
            Some(hwnd),
            WM_SYSCOMMAND,
            WPARAM(command as usize),
            LPARAM(0),
        );
    }
}

/// PrintWindow capture on the window's own desktop; never captures the user's screen.
pub fn capture_client(hwnd: HWND, hdc: HDC) -> bool {
    // SAFETY: the target window and memory DC are live throughout this synchronous call.
    unsafe { PrintWindow(hwnd, hdc, PRINT_WINDOW_FLAGS(3)).as_bool() }
}

/// Flush GDI's thread-local batch before inspecting or modifying bitmap pixels on the CPU.
pub fn flush() {
    // SAFETY: flushes only this calling thread's drawing batch.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::GdiFlush();
    }
}

/// Compare HICON drawing with image-list drawing without keeping a borrowed shell icon alive.
pub fn draw_hicon(
    list: windows::Win32::UI::Controls::HIMAGELIST,
    index: i32,
    hdc: HDC,
    x: i32,
    y: i32,
) {
    // SAFETY: the live system image list is borrowed; the copied icon is destroyed exactly once.
    unsafe {
        let icon = windows::Win32::UI::Controls::ImageList_GetIcon(
            list,
            index,
            windows::Win32::UI::Controls::ILD_TRANSPARENT,
        );
        if !icon.is_invalid() {
            let _ = DrawIconEx(hdc, x, y, icon, 16, 16, 0, None, DI_NORMAL);
            let _ = DestroyIcon(icon);
        }
    }
}

pub fn track_leave(hwnd: HWND, nonclient: bool) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let mut track = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE
            | if nonclient {
                TME_NONCLIENT
            } else {
                TRACKMOUSEEVENT_FLAGS(0)
            },
        hwndTrack: hwnd,
        ..Default::default()
    };
    // SAFETY: asks Windows to send a leave message to our live window.
    unsafe {
        let _ = TrackMouseEvent(&mut track);
    }
}

/// Exercise real modifier handlers without SendInput or changes to any other thread's keys.
pub fn test_key(hwnd: HWND, vk: u16, ctrl: bool, shift: bool) -> windows::core::Result<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    // SAFETY: Get/SetKeyboardState affect only the calling thread, which owns this test window.
    // Both 256-byte buffers are live; the original table is restored after synchronous dispatch.
    unsafe {
        let mut original = [0u8; 256];
        GetKeyboardState(&mut original)?;
        let mut keys = original;
        keys[VK_CONTROL.0 as usize] = if ctrl { 0x80 } else { 0 };
        keys[VK_SHIFT.0 as usize] = if shift { 0x80 } else { 0 };
        keys[VK_MENU.0 as usize] = 0;
        SetKeyboardState(&keys)?;
        SendMessageW(hwnd, WM_KEYDOWN, Some(WPARAM(vk as usize)), Some(LPARAM(0)));
        SetKeyboardState(&original)
    }
}

pub fn test_hit(hwnd: HWND, x: i32, y: i32) -> LRESULT {
    let mut p = POINT { x, y };
    // SAFETY: client-to-screen conversion and synchronous hit test on this test window only.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut p);
        SendMessageW(
            hwnd,
            WM_NCHITTEST,
            Some(WPARAM(0)),
            Some(LPARAM(
                ((p.y as u16 as u32) << 16 | p.x as u16 as u32) as isize,
            )),
        )
    }
}

pub fn capture_window(hwnd: HWND, hdc: HDC) -> bool {
    // SAFETY: the target window and memory DC are live throughout this synchronous call.
    unsafe { PrintWindow(hwnd, hdc, PRINT_WINDOW_FLAGS(2)).as_bool() }
}

pub fn window_size(hwnd: HWND) -> windows::core::Result<(i32, i32)> {
    let mut r = RECT::default();
    // SAFETY: writes only the live local output rectangle.
    unsafe {
        GetWindowRect(hwnd, &mut r)?;
    }
    Ok((r.right - r.left, r.bottom - r.top))
}

pub fn test_caption(hwnd: HWND, hit: u32) {
    // SAFETY: send only native caption messages to this test window, then dispatch its own
    // resulting system command. No physical input or other application's queue is used.
    unsafe {
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        let x = client.right
            - match hit {
                HTMINBUTTON => 115,
                HTMAXBUTTON => 69,
                _ => 23,
            };
        SendMessageW(
            hwnd,
            WM_NCLBUTTONDOWN,
            Some(WPARAM(hit as usize)),
            Some(LPARAM(0)),
        );
        SendMessageW(
            hwnd,
            WM_LBUTTONUP,
            Some(WPARAM(0)),
            Some(LPARAM((15 << 16) | x as isize)),
        );
        let mut message = MSG::default();
        if PeekMessageW(
            &mut message,
            Some(hwnd),
            WM_SYSCOMMAND,
            WM_SYSCOMMAND,
            PM_REMOVE,
        )
        .as_bool()
        {
            DispatchMessageW(&message);
        }
    }
}

pub fn test_last_close(hwnd: HWND) -> bool {
    // SAFETY: dispatch only this test window's queued WM_CLOSE, which ends its own lifetime.
    unsafe {
        let mut message = MSG::default();
        if PeekMessageW(&mut message, Some(hwnd), WM_CLOSE, WM_CLOSE, PM_REMOVE).as_bool() {
            DispatchMessageW(&message);
        }
        !IsWindow(Some(hwnd)).as_bool()
    }
}

pub fn icon_pixels(
    list: windows::Win32::UI::Controls::HIMAGELIST,
    index: i32,
    overlay: i32,
    hdc: HDC,
) -> Option<Vec<u32>> {
    use windows::Win32::{Graphics::Gdi::*, UI::Controls::*};
    // SAFETY: all handles are live, the icon copy and its two bitmaps are released on every path.
    // The top-down 16x16 output buffer has exactly the size requested from GetDIBits.
    unsafe {
        let flags = IMAGE_LIST_DRAW_STYLE(ILD_TRANSPARENT.0 | ((overlay as u32) << 8));
        let icon = ImageList_GetIcon(list, index, flags);
        if icon.is_invalid() {
            return None;
        }
        let mut info = ICONINFO::default();
        let ok = GetIconInfo(icon, &mut info).is_ok();
        let _ = DestroyIcon(icon);
        if !ok {
            return None;
        }
        let mut bitmap = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 16,
                biHeight: -16,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u32; 256];
        let rows = GetDIBits(
            hdc,
            info.hbmColor,
            0,
            16,
            Some(pixels.as_mut_ptr().cast()),
            &mut bitmap,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
        (rows == 16).then_some(pixels)
    }
}

pub fn capture_mouse(hwnd: HWND) {
    // SAFETY: mouse capture belongs only to our window on its own desktop.
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
    }
}

pub fn release_mouse() {
    // SAFETY: releases capture owned by the calling thread.
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
    }
}

pub fn test_caption_cancel(hwnd: HWND) -> bool {
    // SAFETY: exercise press/release and cancellation only on this thread's test window.
    unsafe {
        SendMessageW(
            hwnd,
            WM_NCLBUTTONDOWN,
            Some(WPARAM(HTMAXBUTTON as usize)),
            Some(LPARAM(0)),
        );
        SendMessageW(
            hwnd,
            WM_LBUTTONUP,
            Some(WPARAM(0)),
            Some(LPARAM((60 << 16) | 20)),
        );
        let cancelled_release = !maximized(hwnd);
        SendMessageW(
            hwnd,
            WM_NCLBUTTONDOWN,
            Some(WPARAM(HTMAXBUTTON as usize)),
            Some(LPARAM(0)),
        );
        SendMessageW(hwnd, WM_CANCELMODE, Some(WPARAM(0)), Some(LPARAM(0)));
        cancelled_release && windows::Win32::UI::Input::KeyboardAndMouse::GetCapture().is_invalid()
    }
}

/// An active window on a background desktop can still lack foreground focus.
pub fn in_foreground(hwnd: HWND) -> bool {
    // SAFETY: compare handles only. No borrowed data or ownership transfer.
    unsafe { GetForegroundWindow() == hwnd }
}

/// Post `message` to this process's window whenever it becomes the foreground window. When another program
/// brings it to the front, the window can already be the active one of its own thread. Then no
/// `WM_ACTIVATE` arrives and it would keep its inactive colours. The hook lives as long as the
/// calling (window) thread, which must run a message loop.
pub fn notify_on_foreground(message: u32) {
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows::Win32::{
        System::Threading::GetCurrentProcessId,
        UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook},
    };
    static MESSAGE: AtomicU32 = AtomicU32::new(0);
    MESSAGE.store(message, Ordering::Relaxed);
    unsafe extern "system" fn notify(
        _: HWINEVENTHOOK,
        _: u32,
        hwnd: HWND,
        _: i32,
        _: i32,
        _: u32,
        _: u32,
    ) {
        let message = MESSAGE.load(Ordering::Relaxed);
        // SAFETY: Windows supplies the handle, and posting to a stale one only fails.
        let _ = unsafe { PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0)) };
    }
    // SAFETY: a static callback, called on this thread's message loop, only for this process.
    unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(notify),
            GetCurrentProcessId(),
            0,
            WINEVENT_OUTOFCONTEXT,
        );
    }
}
