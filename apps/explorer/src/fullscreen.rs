//! Borderless F11 full-screen mode matching Windows 11 26H2 stock File Explorer.
//!
//! Measured stock behavior:
//! - F11 toggles borderless full-screen covering the entire monitor (`rcMonitor`, including taskbar).
//! - Top chrome (tab strip, address row, command bar: 135 px = `crate::view::HEADER_LINE_Y`) is
//!   completely hidden.
//! - The navigation pane and Details column header start at client y = 0.
//! - The status bar stays pinned at the bottom (`client_h - status_h .. client_h`).
//! - Moving the pointer to the top edge does not reveal top chrome.
//! - Esc does not exit full-screen.
//! - Ctrl+L / Alt+D / F4 still open the address edit and dropdown near the top (`y = 8`).
//! - Saved window geometry in `settings.json` is never overwritten with full-screen dimensions.

use crate::settings::WindowRect;

/// Height of the hidden top chrome (tab strip + address row + command bar).
/// Matches `crate::view::HEADER_LINE_Y` and `crate::chrome::NAV_TOP_Y`.
pub const TOP_CHROME_H: i32 = 135;

/// Client-space top/bottom of the floating address/search field overlay in full-screen mode.
/// The edit control sits 6 px inside this rect, placing text at client y = 8.
pub const OVERLAY_FIELD_TOP: i32 = 2;
pub const OVERLAY_FIELD_H: i32 = 32;

/// Minimum window dimensions enforced when building a saved `WindowRect`.
const MIN_SAVE_W: i32 = 320;
const MIN_SAVE_H: i32 = 240;

#[cfg(windows)]
const _: () = {
    assert!(TOP_CHROME_H == crate::view::HEADER_LINE_Y);
    assert!(TOP_CHROME_H == crate::chrome::NAV_TOP_Y);
};

/// Saved pre-fullscreen window state so exiting F11 restores exact style, bounds, and zoom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FullscreenState {
    pub active: bool,
    pub saved_style: u32,
    pub saved_ex_style: u32,
    pub saved_maximized: bool,
    /// Outer window rect `(left, top, right, bottom)` captured via `GetWindowRect` before F11.
    pub saved_rect: (i32, i32, i32, i32),
    /// Normal (unmaximized) placement rect `(left, top, right, bottom)` for settings persistence
    /// and restoring a maximized window cleanly.
    saved_normal_rect: Option<(i32, i32, i32, i32)>,
}

impl Default for FullscreenState {
    fn default() -> Self {
        Self::new()
    }
}

/// Snapshot captured before switching a window to borderless full-screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedWindow {
    pub style: u32,
    pub ex_style: u32,
    pub maximized: bool,
    pub rect: (i32, i32, i32, i32),
    pub normal_rect: Option<(i32, i32, i32, i32)>,
}

impl FullscreenState {
    pub const fn new() -> Self {
        Self {
            active: false,
            saved_style: 0,
            saved_ex_style: 0,
            saved_maximized: false,
            saved_rect: (0, 0, 0, 0),
            saved_normal_rect: None,
        }
    }

    #[inline]
    pub const fn is_active(&self) -> bool {
        self.active
    }

    /// Vertical shift between reference coordinates and client coordinates.
    /// Returns `HEADER_LINE_Y` (135) while in full-screen, `0` otherwise.
    #[inline]
    pub const fn top_shift(&self) -> i32 {
        if self.active { TOP_CHROME_H } else { 0 }
    }

    /// Convert a client-space y coordinate into reference coordinates.
    #[inline]
    #[allow(dead_code)]
    pub const fn to_ref_y(self, client_y: i32) -> i32 {
        client_y + self.top_shift()
    }

    /// Convert a reference y coordinate into client-space coordinates.
    #[inline]
    #[allow(dead_code)]
    pub const fn to_client_y(self, ref_y: i32) -> i32 {
        ref_y - self.top_shift()
    }

    /// Enter full-screen state, saving the pre-fullscreen window attributes.
    /// Returns `false` if already in full-screen (leaving the original saved state intact).
    #[allow(dead_code)]
    pub fn begin(
        &mut self,
        style: u32,
        ex_style: u32,
        maximized: bool,
        rect: (i32, i32, i32, i32),
    ) -> bool {
        self.begin_with_normal(style, ex_style, maximized, rect, None)
    }

    /// Enter full-screen state with an explicit `rcNormalPosition` rect for maximized windows.
    pub fn begin_with_normal(
        &mut self,
        style: u32,
        ex_style: u32,
        maximized: bool,
        rect: (i32, i32, i32, i32),
        normal_rect: Option<(i32, i32, i32, i32)>,
    ) -> bool {
        if self.active {
            return false;
        }
        self.active = true;
        self.saved_style = style;
        self.saved_ex_style = ex_style;
        self.saved_maximized = maximized;
        self.saved_rect = rect;
        self.saved_normal_rect = normal_rect;
        true
    }

    /// Exit full-screen state and return the saved window snapshot to restore.
    /// Returns `None` if not currently in full-screen.
    pub fn end(&mut self) -> Option<SavedWindow> {
        if !self.active {
            return None;
        }
        let saved = SavedWindow {
            style: self.saved_style,
            ex_style: self.saved_ex_style,
            maximized: self.saved_maximized,
            rect: self.saved_rect,
            normal_rect: self.saved_normal_rect,
        };
        self.active = false;
        self.saved_normal_rect = None;
        Some(saved)
    }

    /// Return the `WindowRect` that should be persisted to `settings.json`.
    /// While in full-screen, always returns the pre-fullscreen geometry and maximized flag so
    /// monitor dimensions never overwrite the user's saved window bounds.
    pub fn normal_rect_for_save(&self, live: Option<WindowRect>) -> Option<WindowRect> {
        if !self.active {
            return live;
        }
        let r = self.saved_normal_rect.unwrap_or(self.saved_rect);
        Some(WindowRect {
            x: r.0,
            y: r.1,
            width: (r.2 - r.0).max(MIN_SAVE_W),
            height: (r.3 - r.1).max(MIN_SAVE_H),
            maximized: self.saved_maximized,
        })
    }
}

/// Compute the client-space rectangle for the address or search field overlay.
/// In normal mode returns `normal` unchanged; in full-screen anchors it near the top (`y = 2..34`)
/// so the edit control text sits at client `y = 8`.
#[inline]
pub const fn overlay_field_rect(
    fullscreen_active: bool,
    normal: (i32, i32, i32, i32),
) -> (i32, i32, i32, i32) {
    if fullscreen_active {
        (
            normal.0,
            OVERLAY_FIELD_TOP,
            normal.2,
            OVERLAY_FIELD_TOP + OVERLAY_FIELD_H,
        )
    } else {
        normal
    }
}

#[cfg(windows)]
pub(crate) use win::*;

#[cfg(windows)]
mod win {
    use super::{FullscreenState, SavedWindow};
    use windows::Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
        },
        UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, GetWindowLongW, GetWindowPlacement, GetWindowRect, HWND_TOP,
            IsZoomed, SW_SHOWMAXIMIZED, SW_SHOWNORMAL, SWP_FRAMECHANGED, SWP_NOMOVE,
            SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongW, SetWindowPlacement,
            SetWindowPos, ShowWindow, WINDOWPLACEMENT, WS_BORDER, WS_DLGFRAME, WS_EX_CLIENTEDGE,
            WS_EX_DLGMODALFRAME, WS_EX_STATICEDGE, WS_EX_WINDOWEDGE, WS_MAXIMIZE,
            WS_OVERLAPPEDWINDOW, WS_POPUP,
        },
    };

    /// Capture current window attributes and enter borderless full-screen covering the monitor.
    /// Does not modify OS window style when running in diagnostic selftest mode.
    pub(crate) fn enter(hwnd: HWND, state: &mut FullscreenState) -> bool {
        if state.is_active() {
            return false;
        }
        // SAFETY: queries live window style, extended style, zoom state, and bounds on our HWND.
        let (style, ex_style, maximized, rect, normal_rect) = unsafe {
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let maximized = IsZoomed(hwnd).as_bool();
            let mut rc = RECT::default();
            let _ = GetWindowRect(hwnd, &mut rc);
            let mut wp = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            let normal_rect = if GetWindowPlacement(hwnd, &mut wp).is_ok() {
                let n = wp.rcNormalPosition;
                Some((n.left, n.top, n.right, n.bottom))
            } else {
                None
            };
            (
                style,
                ex_style,
                maximized,
                (rc.left, rc.top, rc.right, rc.bottom),
                normal_rect,
            )
        };
        if !state.begin_with_normal(style, ex_style, maximized, rect, normal_rect) {
            return false;
        }
        if !reforge_kit::diagnostic::is_diagnostic() {
            apply_enter(hwnd, style, ex_style);
        }
        true
    }

    /// Exit borderless full-screen and restore prior style, position, size, and maximized state.
    pub(crate) fn exit(hwnd: HWND, state: &mut FullscreenState) -> bool {
        let Some(saved) = state.end() else {
            return false;
        };
        if !reforge_kit::diagnostic::is_diagnostic() {
            apply_exit(hwnd, saved);
        }
        true
    }

    /// Toggle full-screen state on `hwnd`. Returns `true` if full-screen is now active.
    #[allow(dead_code)]
    pub(crate) fn toggle(hwnd: HWND, state: &mut FullscreenState) -> bool {
        if state.is_active() {
            exit(hwnd, state);
        } else {
            enter(hwnd, state);
        }
        state.is_active()
    }

    /// Apply the borderless full-screen style and resize to `rcMonitor`.
    /// Must be called without holding `APP` borrows because `SetWindowPos` dispatches
    /// `WM_NCCALCSIZE` and `WM_SIZE` synchronously.
    pub(crate) fn apply_enter(hwnd: HWND, style: u32, ex_style: u32) {
        let strip_style = WS_OVERLAPPEDWINDOW.0 | WS_MAXIMIZE.0 | WS_BORDER.0 | WS_DLGFRAME.0;
        let strip_ex =
            WS_EX_DLGMODALFRAME.0 | WS_EX_CLIENTEDGE.0 | WS_EX_STATICEDGE.0 | WS_EX_WINDOWEDGE.0;
        let new_style = (style & !strip_style) | WS_POPUP.0;
        let new_ex = ex_style & !strip_ex;
        // SAFETY: queries the monitor containing our window and switches our window to a
        // borderless popup covering `rcMonitor` (including the taskbar).
        unsafe {
            let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(mon, &mut mi).as_bool() {
                let r = mi.rcMonitor;
                SetWindowLongW(hwnd, GWL_STYLE, new_style as i32);
                SetWindowLongW(hwnd, GWL_EXSTYLE, new_ex as i32);
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOP),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                );
            }
        }
    }

    /// Restore saved window style, extended style, position, size, and maximized state.
    /// Must be called without holding `APP` borrows because `SetWindowPos` dispatches
    /// `WM_NCCALCSIZE` and `WM_SIZE` synchronously.
    pub(crate) fn apply_exit(hwnd: HWND, saved: SavedWindow) {
        // SAFETY: restores the previously saved style, extended style, placement/rect, and zoom
        // state on our own live window handle.
        unsafe {
            SetWindowLongW(hwnd, GWL_EXSTYLE, saved.ex_style as i32);
            if saved.maximized {
                let base_style = saved.style & !WS_MAXIMIZE.0;
                SetWindowLongW(hwnd, GWL_STYLE, base_style as i32);
                if let Some(n) = saved.normal_rect {
                    let wp = WINDOWPLACEMENT {
                        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                        showCmd: SW_SHOWMAXIMIZED.0 as u32,
                        rcNormalPosition: RECT {
                            left: n.0,
                            top: n.1,
                            right: n.2,
                            bottom: n.3,
                        },
                        ..Default::default()
                    };
                    let _ = SetWindowPlacement(hwnd, &wp);
                } else {
                    let r = saved.rect;
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.0,
                        r.1,
                        r.2 - r.0,
                        r.3 - r.1,
                        SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                    );
                    let _ = ShowWindow(hwnd, SW_SHOWMAXIMIZED);
                }
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                );
            } else {
                SetWindowLongW(hwnd, GWL_STYLE, saved.style as i32);
                let r = saved.rect;
                let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.0,
                    r.1,
                    r.2 - r.0,
                    r.3 - r.1,
                    SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                );
            }
        }
    }

    /// Capture current style/placement on our HWND before exiting `APP` borrow for `apply_enter`.
    pub(crate) fn snapshot(hwnd: HWND) -> SavedWindow {
        // SAFETY: queries live window style, extended style, zoom state, and bounds on our HWND.
        unsafe {
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let maximized = IsZoomed(hwnd).as_bool();
            let mut rc = RECT::default();
            let _ = GetWindowRect(hwnd, &mut rc);
            let mut wp = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            let normal_rect = if GetWindowPlacement(hwnd, &mut wp).is_ok() {
                let n = wp.rcNormalPosition;
                Some((n.left, n.top, n.right, n.bottom))
            } else {
                None
            };
            SavedWindow {
                style,
                ex_style,
                maximized,
                rect: (rc.left, rc.top, rc.right, rc.bottom),
                normal_rect,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_enter_exit_restores_exact_state() {
        let mut fs = FullscreenState::new();
        assert!(!fs.is_active());
        assert_eq!(fs.top_shift(), 0);
        assert!(fs.end().is_none());

        let style = 0x16CF_0000;
        let ex_style = 0x0000_0100;
        let rect = (100, 120, 1380, 840);
        assert!(fs.begin(style, ex_style, false, rect));
        assert!(fs.is_active());
        assert_eq!(fs.top_shift(), TOP_CHROME_H);
        assert_eq!(fs.saved_style, style);
        assert_eq!(fs.saved_ex_style, ex_style);
        assert!(!fs.saved_maximized);
        assert_eq!(fs.saved_rect, rect);

        // Entering a second time must not overwrite the saved pre-fullscreen state.
        assert!(!fs.begin(0x8000_0000, 0, true, (0, 0, 2560, 1440)));
        assert_eq!(fs.saved_style, style);
        assert_eq!(fs.saved_rect, rect);
        assert!(!fs.saved_maximized);

        let restored = fs.end().expect("must return saved state");
        assert!(!fs.is_active());
        assert_eq!(fs.top_shift(), 0);
        assert_eq!(restored.style, style);
        assert_eq!(restored.ex_style, ex_style);
        assert!(!restored.maximized);
        assert_eq!(restored.rect, rect);
        assert!(fs.end().is_none());
    }

    #[test]
    fn top_shift_and_coordinate_roundtrips() {
        let mut fs = FullscreenState::new();
        for client_y in [0, 1, 25, 31, 500, 1415, 1439] {
            assert_eq!(fs.to_ref_y(client_y), client_y);
            assert_eq!(fs.to_client_y(fs.to_ref_y(client_y)), client_y);
        }

        fs.begin(0x16CF_0000, 0, false, (10, 20, 1000, 800));
        assert_eq!(fs.top_shift(), 135);
        // Client y = 0 maps to HEADER_LINE_Y (135), so Details header and nav pane start at 0.
        assert_eq!(fs.to_ref_y(0), 135);
        assert_eq!(fs.to_client_y(135), 0);
        // Status bar at client 1416..1440 maps to ref 1551..1575.
        assert_eq!(fs.to_ref_y(1416), 1551);
        assert_eq!(fs.to_client_y(1575), 1440);
        for client_y in [-10, 0, 1, 25, 31, 500, 1415, 1439] {
            assert_eq!(fs.to_client_y(fs.to_ref_y(client_y)), client_y);
        }
        for ref_y in [135, 160, 166, 900, 1551, 1575] {
            assert_eq!(fs.to_ref_y(fs.to_client_y(ref_y)), ref_y);
        }
    }

    #[test]
    fn maximized_restore_state_preserved() {
        let mut fs = FullscreenState::new();
        let outer_max = (-8, -8, 2568, 1400);
        let normal = (200, 150, 1400, 900);
        assert!(fs.begin_with_normal(0x17CF_0000, 0, true, outer_max, Some(normal)));
        assert!(fs.saved_maximized);
        assert_eq!(fs.saved_rect, outer_max);

        let saved_for_settings = fs
            .normal_rect_for_save(Some(WindowRect {
                x: 0,
                y: 0,
                width: 2560,
                height: 1440,
                maximized: false,
            }))
            .expect("saved rect");
        assert_eq!(
            saved_for_settings,
            WindowRect {
                x: 200,
                y: 150,
                width: 1200,
                height: 750,
                maximized: true,
            }
        );

        let restored = fs.end().expect("saved window");
        assert!(restored.maximized);
        assert_eq!(restored.rect, outer_max);
        assert_eq!(restored.normal_rect, Some(normal));
    }

    #[test]
    fn settings_save_guard_never_writes_fullscreen_monitor_rect() {
        let mut fs = FullscreenState::new();
        let live_normal = Some(WindowRect {
            x: 120,
            y: 80,
            width: 1100,
            height: 700,
            maximized: false,
        });
        // Outside full-screen, live geometry passes through untouched.
        assert_eq!(fs.normal_rect_for_save(live_normal), live_normal);
        assert_eq!(fs.normal_rect_for_save(None), None);

        // Inside full-screen, monitor dimensions are ignored in favor of saved pre-fullscreen rect.
        fs.begin(0x16CF_0000, 0, false, (120, 80, 1220, 780));
        let monitor_rect = Some(WindowRect {
            x: 0,
            y: 0,
            width: 2560,
            height: 1440,
            maximized: false,
        });
        assert_eq!(fs.normal_rect_for_save(monitor_rect), live_normal);

        // Closing the app while in full-screen still persists the pre-fullscreen rect.
        assert_eq!(fs.normal_rect_for_save(None), live_normal);

        // Tiny rects are clamped to minimum save size (matching window.rs).
        fs.end();
        fs.begin(0x16CF_0000, 0, false, (50, 50, 200, 150));
        assert_eq!(
            fs.normal_rect_for_save(monitor_rect),
            Some(WindowRect {
                x: 50,
                y: 50,
                width: MIN_SAVE_W,
                height: MIN_SAVE_H,
                maximized: false,
            })
        );
    }

    #[test]
    fn multi_monitor_negative_coordinates() {
        let mut fs = FullscreenState::new();
        let left_monitor_window = (-1920 + 100, -200, -1920 + 1300, 700);
        assert!(fs.begin(0x16CF_0000, 0, false, left_monitor_window));

        let saved = fs
            .normal_rect_for_save(Some(WindowRect {
                x: -1920,
                y: -360,
                width: 1920,
                height: 1080,
                maximized: false,
            }))
            .expect("saved rect");
        assert_eq!(
            saved,
            WindowRect {
                x: -1820,
                y: -200,
                width: 1200,
                height: 900,
                maximized: false,
            }
        );

        let restored = fs.end().expect("restored");
        assert_eq!(restored.rect, left_monitor_window);
    }

    #[test]
    fn overlay_field_rect_anchors_near_top_in_fullscreen() {
        let normal = (209, 48, 1500, 80);
        assert_eq!(overlay_field_rect(false, normal), normal);
        let full = overlay_field_rect(true, normal);
        assert_eq!(full, (209, 2, 1500, 34));
        // Edit control sits 6 px inside field rect -> text starts at client y = 8.
        assert_eq!(full.1 + 6, 8);
    }
}
