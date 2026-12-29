//! Window-message helpers for the invisible-desktop namespace selftest. No hardware input.
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, Result},
};

pub fn text(hwnd: HWND, value: &str) -> Result<()> {
    let value: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    // SAFETY: NUL terminated buffer and caller's live EDIT control.
    unsafe { SetWindowTextW(hwnd, PCWSTR(value.as_ptr())) }
}

pub fn key(hwnd: HWND, vk: u16, alt: bool, ctrl: bool) -> Result<()> {
    let mut keys = [0; 256];
    // SAFETY: only this thread's synthetic keyboard state, never real hardware input.
    unsafe { GetKeyboardState(&mut keys)? };
    let old = keys;
    keys[VK_MENU.0 as usize] = if alt { 0x80 } else { 0 };
    keys[VK_CONTROL.0 as usize] = if ctrl { 0x80 } else { 0 };
    keys[VK_SHIFT.0 as usize] = 0;
    // SAFETY: local keyboard state is restored after synchronous delivery to our own HWND.
    unsafe {
        SetKeyboardState(&keys)?;
        SendMessageW(hwnd, WM_KEYDOWN, Some(WPARAM(vk as usize)), Some(LPARAM(0)));
        SetKeyboardState(&old)
    }
}

pub fn pump() {
    let mut msg = MSG::default();
    // SAFETY: dispatch queued messages on this UI thread, bounded so timers cannot starve tests.
    unsafe {
        for _ in 0..100 {
            if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                break;
            }
            if msg.message != WM_QUIT {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

pub fn close(hwnd: HWND) {
    // SAFETY: closes only the test's own window on this thread.
    let _ = unsafe { DestroyWindow(hwnd) };
}

pub fn double_click(hwnd: HWND, x: i32, y: i32) {
    // SAFETY: synthetic client message delivered exclusively to our own test HWND.
    unsafe {
        SendMessageW(
            hwnd,
            WM_LBUTTONDBLCLK,
            Some(WPARAM(0)),
            Some(LPARAM(((y as u32) << 16 | x as u32) as isize)),
        );
    }
}

pub fn rename_edit(owner: HWND) -> Result<HWND> {
    // SAFETY: reads only the known rename control ID of our own test window.
    unsafe { GetDlgItem(Some(owner), 1001) }
}
