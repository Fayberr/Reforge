//! Windows 11 dark-mode helpers for native Win32 menus and rounded Fluent popup windows.

use windows::{
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::{
            Dwm::{
                DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
                DWMWCP_ROUND, DwmSetWindowAttribute,
            },
            Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
        },
        System::LibraryLoader::{GetProcAddress, LoadLibraryW},
    },
    core::{BOOL, PCSTR, w},
};

/// Opt the process into Windows 11 dark-mode native menus (shell context menus, etc.) via
/// uxtheme ordinals 135 (`SetPreferredAppMode`) and 136 (`FlushMenuThemes`).
/// Harmless no-op on systems where those ordinals are unavailable.
pub fn enable_dark_menus() {
    // SAFETY: dynamically loads the system uxtheme.dll and invokes its documented Windows 10/11
    // dark-mode ordinals if present. Both functions take scalar values and retain no pointers.
    unsafe {
        let Ok(uxtheme) = LoadLibraryW(w!("uxtheme.dll")) else {
            return;
        };
        if let Some(proc) = GetProcAddress(uxtheme, PCSTR(135usize as *const u8)) {
            let set_preferred_app_mode: unsafe extern "system" fn(i32) -> i32 =
                std::mem::transmute(proc);
            // 2 = ForceDark, matching Reforge's dark theme so native HMENUs are never bright white.
            let _ = set_preferred_app_mode(2);
        }
        if let Some(proc) = GetProcAddress(uxtheme, PCSTR(136usize as *const u8)) {
            let flush_menu_themes: unsafe extern "system" fn() = std::mem::transmute(proc);
            flush_menu_themes();
        }
    }
}

/// Enable dark-mode theme support on a specific window handle (uxtheme ordinal 133).
pub fn allow_dark_window(hwnd: HWND) {
    type AllowDarkModeForWindow = unsafe extern "system" fn(HWND, BOOL) -> BOOL;
    static ALLOW: std::sync::OnceLock<Option<AllowDarkModeForWindow>> = std::sync::OnceLock::new();
    let allow = ALLOW.get_or_init(|| {
        // SAFETY: retains one reference to the system DLL for the cached function's lifetime.
        unsafe {
            let library = LoadLibraryW(w!("uxtheme.dll")).ok()?;
            GetProcAddress(library, PCSTR(133usize as *const u8)).map(|proc| {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, AllowDarkModeForWindow>(
                    proc,
                )
            })
        }
    });
    if let Some(allow) = allow {
        // SAFETY: hwnd is a live window; this ordinal takes scalar arguments only.
        let _ = unsafe { allow(hwnd, BOOL(1)) };
    }
}

/// Apply Windows 11 dark-mode title bar and control theming to a titled dialog window.
pub fn configure_dialog(hwnd: HWND) {
    allow_dark_window(hwnd);
    let value: u32 = 1;
    // SAFETY: passes a live four-byte scalar to DWM on our live dialog window.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&value as *const u32).cast(),
            4,
        );
    }
}

/// Apply Windows 11 rounded corners, dark border and drop shadow to a popup flyout window.
pub fn configure_popup(hwnd: HWND) {
    // Measured 1px dark outer rim matching stock Win11 MenuFlyout (#121212).
    configure_flyout(hwnd, 0x0012_1212);
}

/// Apply Windows 11 rounded corners and an explicit dark outer border (`COLORREF` `0x00BBGGRR`)
/// to a borderless popup flyout window.
pub fn configure_flyout(hwnd: HWND, border_colorref: u32) {
    allow_dark_window(hwnd);
    // SAFETY: each attribute passes a live four-byte scalar to DWM on our live popup window.
    unsafe {
        let attr = |key, value: u32| {
            let _ = DwmSetWindowAttribute(hwnd, key, (&value as *const u32).cast(), 4);
        };
        attr(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
        attr(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0 as u32);
        attr(DWMWA_BORDER_COLOR, border_colorref);
    }
}

/// Return the monitor work area containing `pt` (or the nearest monitor) for clamping popups.
pub fn monitor_work_area(pt: POINT) -> RECT {
    // SAFETY: MonitorFromPoint and GetMonitorInfoW write only into the local MONITORINFO struct.
    unsafe {
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            info.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        }
    }
}
