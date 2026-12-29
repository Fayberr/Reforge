//! Verify that the shell itself asks before permanent deletion, then cancel its dialog.
use reforge_shell::ops::FileOps;
use std::{cell::RefCell, path::Path};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Threading::GetCurrentProcessId,
        UI::WindowsAndMessaging::*,
    },
    core::BOOL,
};
struct State {
    owner: HWND,
    seen: bool,
}
thread_local! { static STATE: RefCell<Option<State>> = const { RefCell::new(None) }; }
unsafe extern "system" fn cancel_window(hwnd: HWND, _: LPARAM) -> BOOL {
    let mut pid = 0;
    // SAFETY: local output pointer; window comes from EnumWindows and may belong to another worker.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    // SAFETY: process identity read has no preconditions.
    if pid != unsafe { GetCurrentProcessId() } {
        return BOOL(1);
    }
    let owner = STATE.with(|s| s.borrow().as_ref().map(|s| s.owner));
    // SAFETY: query this process's live window and find only a dialog owned by the test window.
    if owner != Some(unsafe { GetAncestor(hwnd, GA_ROOTOWNER) }) || Some(hwnd) == owner {
        return BOOL(1);
    }
    let mut class = [0u16; 64];
    // SAFETY: live window and correctly sized UTF-16 output buffer.
    let n = unsafe { GetClassNameW(hwnd, &mut class) };
    if String::from_utf16_lossy(&class[..n as usize]) != "#32770" {
        return BOOL(1);
    }
    // SAFETY: checks for the native confirmation dialog's Yes and No buttons; only our own modal
    // dialog is targeted. Post cancellation so enumeration unwinds before the shell handles it.
    unsafe {
        // The reference build's No button uses IDCANCEL (2), alongside IDYES (6).
        // A progress or error dialog without Yes cannot satisfy this confirmation check.
        let no = if GetDlgItem(Some(hwnd), IDNO.0).is_ok() {
            IDNO
        } else {
            IDCANCEL
        };
        let yes_no =
            GetDlgItem(Some(hwnd), IDYES.0).is_ok() && GetDlgItem(Some(hwnd), no.0).is_ok();
        if yes_no {
            STATE.with(|s| {
                if let Some(s) = s.borrow_mut().as_mut() {
                    s.seen = true;
                }
            });
            let _ = PostMessageW(Some(hwnd), WM_COMMAND, WPARAM(no.0 as usize), LPARAM(0));
        }
    }
    BOOL(1)
}
unsafe extern "system" fn cancel_tick(_: HWND, _: u32, _: usize, _: u32) {
    // SAFETY: synchronous enumeration; callback ignores every other process and unowned window.
    unsafe {
        let _ = EnumWindows(Some(cancel_window), LPARAM(0));
    }
}

pub fn verify(owner: HWND, dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let path = dir.join("confirm-permanent-own-fixture.txt");
    std::fs::write(&path, b"cancel must keep this file")?;
    STATE.with(|s| *s.borrow_mut() = Some(State { owner, seen: false }));
    // SAFETY: timer belongs to the test's own UI thread and only exists around this operation.
    let timer = unsafe { SetTimer(Some(owner), 0xF017, 40, Some(cancel_tick)) };
    let result = FileOps::new(owner).delete_items(std::slice::from_ref(&path), true);
    // SAFETY: stop precisely the test timer installed above.
    unsafe {
        let _ = KillTimer(Some(owner), timer);
    }
    let seen = STATE.with(|s| s.borrow_mut().take().is_some_and(|s| s.seen));
    let cancelled = result
        .as_ref()
        .is_err_and(|e| e.code() == windows::Win32::Foundation::E_ABORT);
    if seen
        && cancelled
        && std::fs::read(&path).is_ok_and(|bytes| bytes == b"cancel must keep this file")
    {
        println!(
            "PASS permanent-delete confirmation: native shell dialog observed and cancelled; own file retained"
        );
        Ok(())
    } else {
        println!(
            "FAIL permanent-delete confirmation: dialog={seen}, operation={result:?}, retained={}",
            path.exists()
        );
        Err("shell permanent-delete confirmation was not verified".into())
    }
}
