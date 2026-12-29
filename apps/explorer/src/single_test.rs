//! `--single-selftest <scratch_dir>`: proves that a second start of the program hands its folder to
//! the running window and exits. The "running window" is created in this process; the second
//! starts are real child processes of this same executable.

use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};

use crate::window;

type R<T> = Result<T, Box<dyn std::error::Error>>;

/// Run the message loop until the child exits (the child's request is delivered by a message to
/// our window, so this process must keep pumping). Returns its exit code and how long it took.
fn run_child(args: &[&str]) -> R<(Option<i32>, Duration)> {
    let exe = std::env::current_exe()?;
    let mut child = Command::new(exe)
        .arg("--single-test-parent")
        .arg(std::process::id().to_string())
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    loop {
        // SAFETY: the standard message pump on this thread.
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if let Some(status) = child.try_wait()? {
            return Ok((status.code(), start.elapsed()));
        }
        if start.elapsed() > Duration::from_secs(15) {
            let _ = child.kill();
            return Err("the second process did not exit within 15 seconds".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub fn run(scratch: &Path) -> R<()> {
    let root = scratch.join(format!("single-{}", std::process::id()));
    let (a, b, c) = (root.join("a"), root.join("b"), root.join("c"));
    for d in [&a, &b, &c] {
        fs::create_dir_all(d)?;
    }
    fs::write(b.join("file.txt"), b"x")?;
    fs::write(c.join("other.txt"), b"y")?;
    let mut ok = true;
    let mut check = |pass: bool, what: String| {
        println!("{} {what}", if pass { "PASS" } else { "FAIL" });
        ok &= pass;
    };

    let hwnd = window::test_window(&a.to_string_lossy())?;
    window::test_paint(hwnd);
    let (tabs, _, dir, _) = window::test_tabs().ok_or("no window state")?;
    check(
        tabs == 1 && dir.trim_end_matches('\\') == a.to_string_lossy(),
        format!("start: one tab on {}", a.display()),
    );

    // 1. a second start with a folder
    let (code, took) = run_child(&[&b.to_string_lossy()])?;
    let (tabs, active, dir, _) = window::test_tabs().ok_or("no window state")?;
    check(
        code == Some(0)
            && tabs == 2
            && active == 1
            && dir.trim_end_matches('\\') == b.to_string_lossy(),
        format!(
            "second start with a folder: exit {code:?} in {took:?}, now {tabs} tabs, active {active} on {dir}"
        ),
    );

    // 2. a second start with /select,<file>: opens the folder, selects the file
    let sel = format!("/select,{}", c.join("other.txt").display());
    let (code, took) = run_child(&[&sel])?;
    let (tabs, _, dir, selected) = window::test_tabs().ok_or("no window state")?;
    check(
        code == Some(0)
            && tabs == 3
            && dir.trim_end_matches('\\') == c.to_string_lossy()
            && selected.as_deref() == Some("other.txt"),
        format!(
            "second start with /select: exit {code:?} in {took:?}, {tabs} tabs, folder {dir}, selected {selected:?}"
        ),
    );

    // 3. a file path opens its folder and selects it
    let (code, _) = run_child(&[&b.join("file.txt").to_string_lossy()])?;
    let (tabs, _, dir, selected) = window::test_tabs().ok_or("no window state")?;
    check(
        code == Some(0)
            && tabs == 4
            && dir.trim_end_matches('\\') == b.to_string_lossy()
            && selected.as_deref() == Some("file.txt"),
        format!("second start with a file path: exit {code:?}, {tabs} tabs, selected {selected:?}"),
    );

    // 4. a start with nothing usable only brings the window forward, no new tab
    let (code, _) = run_child(&["/separate"])?;
    let (tabs, ..) = window::test_tabs().ok_or("no window state")?;
    check(
        code == Some(0) && tabs == 4,
        format!("second start without a folder: exit {code:?}, still {tabs} tabs"),
    );

    // 5. a folder that does not exist: the window stays as it is, the process still ends
    let missing = root.join("does-not-exist");
    let (code, _) = run_child(&[&missing.to_string_lossy()])?;
    let (tabs, ..) = window::test_tabs().ok_or("no window state")?;
    check(
        code == Some(0) && tabs == 4,
        format!("second start with a missing folder: exit {code:?}, still {tabs} tabs"),
    );

    let archive = a.join("direct.zip");
    window::places::test_zip(&archive, &["entry.txt".into()])?;
    window::with_app(|app| app.view_mut().enable_async_icons(window::icon_notifier()));
    let (code, _) = run_child(&[&archive.to_string_lossy()])?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(8) && !window::test_has_name("entry.txt") {
        reforge_win::namespace_test::pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    check(
        code == Some(0)
            && window::test_has_name("entry.txt")
            && window::with_app(|a| a.tabs.len() == 5 && !a.tabs[a.active].history.can_back())
                == Some(true),
        "direct ZIP handoff opens a tab with Back disabled".into(),
    );

    window::test_close(hwnd);
    let _ = fs::remove_dir_all(&root);
    if ok {
        Ok(())
    } else {
        Err("some single-instance checks failed".into())
    }
}
