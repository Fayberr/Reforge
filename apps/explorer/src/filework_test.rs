//! Real EDIT/window-message smoke tests, restricted to a new child of the CLI scratch directory.
use crate::{filework, window};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::PCWSTR,
};

type R<T> = Result<T, Box<dyn std::error::Error>>;
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn modifiers<T>(ctrl: bool, shift: bool, f: impl FnOnce() -> T) -> R<T> {
    struct Restore([u8; 256]);
    impl Drop for Restore {
        fn drop(&mut self) {
            // SAFETY: restore only this test UI thread's keyboard state, never hardware input.
            unsafe {
                let _ = SetKeyboardState(&self.0);
            }
        }
    }
    let mut keys = [0; 256];
    // SAFETY: valid 256-byte array for the calling thread's keyboard state.
    unsafe {
        GetKeyboardState(&mut keys)?;
    }
    let _restore = Restore(keys);
    keys[VK_CONTROL.0 as usize] = if ctrl { 0x80 } else { 0 };
    keys[VK_SHIFT.0 as usize] = if shift { 0x80 } else { 0 };
    // SAFETY: changes only this test thread's state used by GetKeyState, not real input events.
    unsafe {
        SetKeyboardState(&keys)?;
    }
    Ok(f())
}
fn press(hwnd: HWND, vk: VIRTUAL_KEY) {
    // SAFETY: synchronous input message to our own test window/control.
    unsafe {
        SendMessageW(
            hwnd,
            WM_KEYDOWN,
            Some(WPARAM(vk.0 as usize)),
            Some(LPARAM(0)),
        );
    }
}
fn edit(hwnd: HWND, name: &str, commit: bool) -> R<()> {
    // SAFETY: querying the child control created by this same test window.
    let edit = unsafe { GetDlgItem(Some(hwnd), 1001)? };
    let mut class = [0u16; 32];
    // SAFETY: valid class-name output buffer and live child window.
    let len = unsafe { GetClassNameW(edit, &mut class) };
    if String::from_utf16_lossy(&class[..len as usize]) != "Edit" {
        return Err("rename child is not a native EDIT".into());
    }
    let name = wide(name);
    // SAFETY: live EDIT and NUL-terminated text. This runs the actual native control procedure.
    unsafe {
        SetWindowTextW(edit, PCWSTR(name.as_ptr()))?;
    }
    press(edit, if commit { VK_RETURN } else { VK_ESCAPE });
    // SAFETY: control should have been destroyed by the real subclass handler.
    if unsafe { IsWindow(Some(edit)) }.as_bool() {
        return Err("rename EDIT did not close".into());
    }
    Ok(())
}
fn selected_is(path: &Path) -> bool {
    window::selection_snapshot().is_some_and(|(paths, _)| paths == [path])
}

pub fn run(scratch: &Path) -> R<()> {
    filework::diagnostic_mode();
    let _clipboard = reforge_shell::ops::ClipboardGuard::preserve()?;
    let root = scratch.join(format!(
        "window-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    std::fs::create_dir(&root)?;
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(root.join(name), name)?;
    }
    let hwnd = window::test_window(&root.to_string_lossy())?;
    let result: R<()> = (|| {
        window::test_select("a.txt");
        press(hwnd, VK_F2);
        // SAFETY: query this fixture's own live child EDIT.
        let control = unsafe { GetDlgItem(Some(hwnd), 1001)? };
        let width = || reforge_win::frame::window_size(control).map(|(w, _)| w + 2);
        let short = width()?;
        let long = wide(&"W".repeat(240));
        // SAFETY: control is live and the buffer is NUL terminated.
        unsafe {
            SetWindowTextW(control, PCWSTR(long.as_ptr()))?;
        }
        let grown = width()?;
        let (_, name, (_, _, available, _)) =
            window::rename_target().ok_or("rename target lost")?;
        let expected = crate::columns::rename_width(
            reforge_ui::TextRenderer::segoe_ui_12().width(&name),
            available,
        );
        let limit = available + 4;
        if short != expected || grown != limit || grown <= short {
            return Err(
                format!("rename width {short} -> {grown}, expected {expected} -> {limit}").into(),
            );
        }
        println!("PASS native rename width {short} -> {grown} px up to the pane edge");
        edit(hwnd, "renamed.txt", true)?;
        if root.join("a.txt").exists()
            || std::fs::read(root.join("renamed.txt"))? != b"a.txt"
            || !selected_is(&root.join("renamed.txt"))
        {
            return Err("native rename commit or selected result failed".into());
        }
        println!(
            "PASS native rename EDIT: Enter commits through shell and selects actual destination"
        );
        press(hwnd, VK_F2);
        edit(hwnd, "cancelled.txt", false)?;
        if root.join("cancelled.txt").exists() || !root.join("renamed.txt").exists() {
            return Err("Esc changed file name".into());
        }
        println!("PASS native rename EDIT: Esc cancels without changing files");
        modifiers(true, true, || press(hwnd, VIRTUAL_KEY(b'N' as u16)))?;
        edit(hwnd, "folder-renamed", true)?;
        if !root.join("folder-renamed").is_dir() || !selected_is(&root.join("folder-renamed")) {
            return Err("Ctrl+Shift+N rename or selection failed".into());
        }
        println!("PASS Ctrl+Shift+N: shell folder creation followed by native EDIT rename");
        window::test_select("renamed.txt");
        std::fs::write(root.join("aa-before.txt"), b"new external file")?;
        press(hwnd, VK_F5);
        if !selected_is(&root.join("renamed.txt")) {
            return Err("F5 lost selection after indices changed".into());
        }
        println!("PASS F5: selected path retained after listing indices changed");
        std::fs::write(root.join("watch-added.txt"), b"notification fixture")?;
        for _ in 0..50 {
            window::test_watch_tick(hwnd);
            if window::test_has_name("watch-added.txt") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if !window::test_has_name("watch-added.txt") || !selected_is(&root.join("renamed.txt")) {
            return Err("directory notification did not refresh or retain selection".into());
        }
        println!(
            "PASS automatic refresh: native directory notification updates listing and keeps selection"
        );
        modifiers(true, false, || press(hwnd, VIRTUAL_KEY(b'A' as u16)))?;
        if window::selection_snapshot().is_none_or(|(p, _)| p.len() != 6) {
            return Err("Ctrl+A window input failed".into());
        }
        println!("PASS Ctrl+A window message: six items selected");
        let copy = root.join("copy-target");
        let moved = root.join("move-target");
        std::fs::create_dir(&copy)?;
        std::fs::create_dir(&moved)?;
        window::test_select("renamed.txt");
        modifiers(true, false, || press(hwnd, VIRTUAL_KEY(b'C' as u16)))?;
        window::test_navigate(&copy)?;
        modifiers(true, false, || press(hwnd, VIRTUAL_KEY(b'V' as u16)))?;
        if std::fs::read(copy.join("renamed.txt"))? != b"a.txt"
            || !selected_is(&copy.join("renamed.txt"))
        {
            return Err("window clipboard copy/paste failed".into());
        }
        modifiers(true, false, || press(hwnd, VIRTUAL_KEY(b'X' as u16)))?;
        window::test_navigate(&moved)?;
        modifiers(true, false, || press(hwnd, VIRTUAL_KEY(b'V' as u16)))?;
        if copy.join("renamed.txt").exists()
            || std::fs::read(moved.join("renamed.txt"))? != b"a.txt"
            || !selected_is(&moved.join("renamed.txt"))
        {
            return Err("window clipboard cut/paste failed".into());
        }
        println!(
            "PASS window clipboard keys: Ctrl+C/V and Ctrl+X/V move real bytes and select destinations"
        );
        crate::confirm_test::verify(hwnd, &root)?;
        // No menu is displayed or invoked by this smoke test.
        Ok(())
    })();
    filework::finish_rename(false);
    // SAFETY: destroys only the test's own window and its remaining child controls.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    if let Err(e) = result {
        println!("FAIL window file-work smoke: {e}");
        return Err(e);
    }
    println!("window fixture retained: {}", root.display());
    Ok(())
}
