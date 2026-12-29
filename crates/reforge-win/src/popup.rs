//! A popup menu that is just a list of names, such as the address bar's dropdowns.

use windows::{
    Win32::{
        Foundation::{HWND, POINT},
        UI::WindowsAndMessaging::{
            AppendMenuW, CreatePopupMenu, DestroyMenu, HMENU, MF_STRING, TPM_CENTERALIGN,
            TPM_LEFTALIGN, TPM_RETURNCMD, TPM_TOPALIGN, TrackPopupMenuEx,
        },
    },
    core::{PCWSTR, Result},
};

struct Menu(HMENU);

impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: the handle was created by CreatePopupMenu and is destroyed once.
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

/// Show `labels` as a popup menu at the screen position `at` and return the chosen index.
/// With `centered` the menu is centered on `at.0`, otherwise its left edge is there.
pub fn pick(
    owner: HWND,
    at: (i32, i32),
    centered: bool,
    labels: &[String],
) -> Result<Option<usize>> {
    // SAFETY: creates a fresh popup menu owned by `Menu`.
    let menu = Menu(unsafe { CreatePopupMenu()? });
    for (i, label) in labels.iter().enumerate() {
        // A single `&` marks a keyboard shortcut in menus, so names keep theirs doubled.
        let wide: Vec<u16> = label
            .replace('&', "&&")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // SAFETY: the menu is live and `wide` is NUL terminated for this synchronous call.
        unsafe { AppendMenuW(menu.0, MF_STRING, i + 1, PCWSTR(wide.as_ptr()))? };
    }
    let align = if centered {
        TPM_CENTERALIGN
    } else {
        TPM_LEFTALIGN
    };
    let point = POINT { x: at.0, y: at.1 };
    // SAFETY: `owner` is the caller's live window and the menu outlives the modal loop.
    let chosen = unsafe {
        TrackPopupMenuEx(
            menu.0,
            (TPM_RETURNCMD | TPM_TOPALIGN | align).0,
            point.x,
            point.y,
            owner,
            None,
        )
    }
    .0 as usize;
    Ok(chosen.checked_sub(1))
}

/// A passive popup: a click-through window that shows one picture until it is dropped.
pub struct PassivePopup {
    hwnd: HWND,
}

impl PassivePopup {
    /// Show premultiplied `0xAARRGGBB` `pixels` (top row first) with their top left corner at the
    /// screen position `at`, blended over whatever is behind.
    pub fn layered(owner: HWND, at: (i32, i32), size: (i32, i32), pixels: &[u32]) -> Result<Self> {
        use windows::{
            Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*},
            core::w,
        };
        static REGISTER: std::sync::Once = std::sync::Once::new();
        REGISTER.call_once(|| {
            // SAFETY: the process-local class and static callback remain valid until process exit.
            unsafe {
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(passive_proc),
                    hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
                    lpszClassName: w!("ReforgePassiveTooltip"),
                    ..Default::default()
                };
                let _ = RegisterClassW(&wc);
            }
        });
        // SAFETY: a popup owned by the caller's window on the same UI thread, destroyed on drop.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED,
                w!("ReforgePassiveTooltip"),
                PCWSTR::null(),
                WS_POPUP,
                at.0,
                at.1,
                size.0,
                size.1,
                Some(owner),
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?
        };
        let popup = Self { hwnd };
        if !present_layered(hwnd, at, size, pixels) {
            return Err(windows::core::Error::from_thread());
        }
        // SAFETY: shows our live popup without activating it.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(popup)
    }
}

/// Put a per pixel alpha picture into a `WS_EX_LAYERED` window, moving and sizing it to fit.
/// `pixels` are premultiplied `0xAARRGGBB`, top row first.
pub fn present_layered(
    hwnd: HWND,
    at: (i32, i32),
    (width, height): (i32, i32),
    pixels: &[u32],
) -> bool {
    use windows::Win32::{
        Foundation::{COLORREF, SIZE},
        Graphics::Gdi::*,
        UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow},
    };
    if width <= 0 || height <= 0 || pixels.len() != (width * height) as usize {
        return false;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: every GDI object made here is released below. The bitmap holds exactly
    // `width * height` 32 bit pixels, which is the length of `pixels`.
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let mut bits = std::ptr::null_mut();
        let made = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let shown = match made {
            Ok(bitmap) if !bits.is_null() => {
                std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u32>(), pixels.len());
                let previous = SelectObject(memory, bitmap.into());
                let position = POINT { x: at.0, y: at.1 };
                let size = SIZE {
                    cx: width,
                    cy: height,
                };
                let source = POINT::default();
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let shown = UpdateLayeredWindow(
                    hwnd,
                    Some(screen),
                    Some(&position),
                    Some(&size),
                    Some(memory),
                    Some(&source),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )
                .is_ok();
                SelectObject(memory, previous);
                let _ = DeleteObject(bitmap.into());
                shown
            }
            _ => false,
        };
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        shown
    }
}
impl Drop for PassivePopup {
    fn drop(&mut self) {
        // SAFETY: this object owns the HWND, and its callback still exists during destruction.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(self.hwnd);
        }
    }
}
unsafe extern "system" fn passive_proc(
    hwnd: HWND,
    msg: u32,
    wp: windows::Win32::Foundation::WPARAM,
    lp: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::{Foundation::LRESULT, UI::WindowsAndMessaging::*};
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        // SAFETY: forwards untouched messages for this live process-owned HWND.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Post a parameterless message to a window from another thread. The handle is passed as a
/// number because window handles are not `Send`; posting to a closed window just fails.
pub fn post(window: isize, message: u32) {
    // SAFETY: scalar arguments only, the system validates the handle.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
            Some(HWND(window as *mut _)),
            message,
            Default::default(),
            Default::default(),
        );
    }
}

/// Arm or replace one owner-window timer. False reports timer allocation failure.
pub fn arm_timer(owner: HWND, id: usize, milliseconds: u32) -> bool {
    // SAFETY: a scalar timer on the supplied UI owner, dispatched through its window procedure.
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(owner), id, milliseconds, None) != 0
    }
}
pub fn stop_timer(owner: HWND, id: usize) {
    // SAFETY: cancels only the caller's timer id, harmless if already stopped.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(owner), id);
    }
}

/// Apply a user-selected image as wallpaper through the Windows settings API.
pub fn set_wallpaper(path: &std::path::Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::WindowsAndMessaging::*;
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    if wide[..wide.len() - 1].contains(&0) {
        return Err(windows::core::Error::from_hresult(
            windows::Win32::Foundation::E_INVALIDARG,
        ));
    }
    // SAFETY: SPI_SETDESKWALLPAPER reads the NUL-terminated filename synchronously and retains
    // no pointer. This runs only after the user explicitly clicks the contextual command.
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            Some(wide.as_mut_ptr().cast()),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    }
}

/// Resolve a `.lnk` shortcut file's target filesystem path via `IShellLinkW`.
/// Returns `None` if the shortcut cannot be loaded or has no filesystem target path.
pub fn resolve_shortcut_target(lnk: &str) -> Option<String> {
    use windows::{
        Win32::{
            System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ},
            UI::Shell::{IShellLinkW, ShellLink},
        },
        core::Interface,
    };
    if lnk.is_empty() || lnk.contains('\0') {
        return None;
    }
    let wide: Vec<u16> = lnk.encode_utf16().chain(Some(0)).collect();
    let mut path = vec![0u16; 32768];
    // SAFETY: opens the shortcut read-only with bounded UTF-16 buffers and reads its target path
    // without launching the target or showing UI.
    let hr = unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistFile = link.cast().ok()?;
        persist.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
        link.GetPath(&mut path, std::ptr::null_mut(), 0)
    };
    if hr.is_err() {
        return None;
    }
    let end = path.iter().position(|&c| c == 0).unwrap_or(path.len());
    let target = String::from_utf16_lossy(&path[..end]);
    (!target.is_empty()).then_some(target)
}
