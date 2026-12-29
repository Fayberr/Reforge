//! `--open-selftest <scratch>`: Enter on a file starts it through the shell, like a double click in
//! Explorer, with the file's folder as the working directory. A tiny `.cmd` script writes the
//! directory it ran in next to itself, so no visible program is ever started.

use std::{
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use windows::Win32::{
    Foundation::{LPARAM, WPARAM},
    UI::{Input::KeyboardAndMouse::VK_RETURN, WindowsAndMessaging::*},
};

use crate::window;

type R<T> = Result<T, Box<dyn std::error::Error>>;

fn wait_for(path: &Path, ms: u64) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(ms) {
        if path.exists()
            && std::fs::metadata(path)
                .map(|m| m.len() > 0)
                .unwrap_or(false)
        {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

pub fn run(scratch: &Path) -> R<()> {
    let root = std::path::absolute(scratch)?.join(format!(
        "open-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    let _scratch = crate::polish_test::Scratch::create(root.clone())?;
    std::fs::write(
        root.join("run script.cmd"),
        "@echo %CD%> \"%~dp0ran.txt\"\r\n",
    )?;
    let hwnd = window::test_window_sized(&root.to_string_lossy(), 1000, 600)?;
    window::test_allow_shell_open();
    let result: R<()> = (|| {
        window::test_paint(hwnd);
        window::test_select("run script.cmd");
        // SAFETY: a synchronous key message to our own test window.
        unsafe {
            SendMessageW(
                hwnd,
                WM_KEYDOWN,
                Some(WPARAM(VK_RETURN.0 as usize)),
                Some(LPARAM(0)),
            );
        }
        let ran = root.join("ran.txt");
        if !wait_for(&ran, 8000) {
            return Err("Enter on run script.cmd did not start it within 8 s".into());
        }
        println!("PASS Enter starts a script through the shell (name with a space)");
        let cwd = std::fs::read_to_string(&ran)?;
        let cwd = cwd.trim().trim_end_matches('\\').to_lowercase();
        let want = root
            .display()
            .to_string()
            .trim_end_matches('\\')
            .to_lowercase();
        let want = want.trim_start_matches(r"\\?\").to_string();
        if cwd != want {
            return Err(
                format!("the script ran in {cwd:?}, expected its own folder {want:?}").into(),
            );
        }
        println!("PASS the script's working directory is its own folder");
        Ok(())
    })();
    window::test_close(hwnd);
    result
}
