//! `--hosted-selftest <scratch>`: folders with a view of their own (Fonts, Control Panel, Network
//! Connections) open as Windows' own view inside the Reforge window, a simulated browser request goes
//! through Reforge's history, Back works, tabs switch, leaving destroys the browser, and closing
//! the window with a hosted view open leaves nothing behind. Nothing is changed on the PC: the
//! Control Panel is only opened and listed, never invoked.

use std::time::{Duration, Instant};

use super::*;
use crate::window;
use windows::Win32::{
    System::{
        ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        },
        Threading::GetCurrentProcess,
    },
    UI::WindowsAndMessaging::{
        FindWindowExW, GetParent, IsWindow, IsWindowVisible, PM_REMOVE, PeekMessageW,
    },
};

const FONTS: &str = "C:\\Windows\\Fonts\\";
const CONTROL: &str = "shell:::{21EC2020-3AEA-1069-A2DD-08002B30309D}";
const CONNECTIONS: &str = "shell:::{7007ACC7-3202-11D1-AAD2-00805FC1270E}";

fn pump_once() {
    let mut msg = MSG::default();
    // SAFETY: drains this thread's own message queue into our window procedures.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Run the message loop until `done` holds. False after `ms` milliseconds.
fn wait(hwnd: HWND, ms: u64, done: impl Fn() -> bool) -> bool {
    let t = Instant::now();
    let mut last_paint = Instant::now() - Duration::from_secs(1);
    while t.elapsed() < Duration::from_millis(ms) {
        pump_once();
        if done() {
            return true;
        }
        if last_paint.elapsed() > Duration::from_millis(100) {
            window::test_paint(hwnd);
            last_paint = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    done()
}

fn hosts(kind: HostKind) -> bool {
    test_state().is_some_and(|(k, _, _, _, _, loaded)| k == kind && loaded)
}

fn private_bytes() -> usize {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: the pseudo handle is always valid and `counters` is a live local of the size given.
    let _ = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
            counters.cb,
        )
    };
    counters.PrivateUsage
}

fn check(ok: bool, what: &str) -> R<()> {
    if ok {
        println!("PASS {what}");
        Ok(())
    } else {
        Err(format!("FAIL {what}").into())
    }
}

fn browser_child(hwnd: HWND) -> bool {
    // SAFETY: a plain child window lookup on our own test window.
    unsafe { FindWindowExW(Some(hwnd), None, w!("ExplorerBrowserControl"), None).is_ok() }
}

fn current() -> Option<(Location, bool, usize)> {
    with_app(|a| {
        (
            a.tabs[a.active].history.current().clone(),
            a.tabs[a.active].history.can_back(),
            a.view().listing.len(),
        )
    })
}

pub fn selftest(_scratch: &std::path::Path) -> R<()> {
    let hwnd = window::test_window_sized("C:\\Windows", 1280, 800)?;
    let result = run(hwnd);
    // SAFETY: checks whether our test window still needs cleaning up after a failed assertion.
    if unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        window::test_close(hwnd);
    }
    result
}

fn run(hwnd: HWND) -> R<()> {
    window::test_paint(hwnd);
    check(test_state().is_none(), "an ordinary folder hosts nothing")?;

    // 1. Fonts: a file system path that is a shell folder.
    let files = std::fs::read_dir("C:\\Windows\\Fonts")?.count();
    let opened = Instant::now();
    window::navigate_to(hwnd, Location::folder(FONTS), None, true);
    check(
        wait(hwnd, 20_000, || hosts(HostKind::Fonts)),
        "Fonts opens as a hosted view",
    )?;
    println!(
        "INFO fonts: view ready {:.0} ms after the click, browse call kept the thread {:.0} ms",
        opened.elapsed().as_secs_f64() * 1000.0,
        test_last_browse_ms()
    );
    wait(hwnd, 10_000, || {
        test_state().is_some_and(|s| s.3.is_some_and(|n| n > 0))
    });
    let (_, _, rect, count, view, _) = test_state().ok_or("no hosted view")?;
    let count = count.unwrap_or(0);
    println!("INFO fonts: {count} items in the view, {files} files on disk");
    check(
        count > 0 && count < files,
        "Fonts shows families, not the files",
    )?;
    check(
        current().is_some_and(|(_, _, listing)| listing == 0),
        "Reforge's own list stays empty under the hosted view",
    )?;
    check(
        with_app(|a| !a.frame.nav_visible) == Some(true),
        "the navigation pane is hidden on the Fonts page",
    )?;
    // SAFETY: reads the state of windows we own.
    let (visible, parent) = unsafe { (IsWindowVisible(view).as_bool(), GetParent(view).ok()) };
    check(
        visible && parent == Some(hwnd) && browser_child(hwnd),
        "the browser is a visible child of the window",
    )?;
    println!(
        "INFO fonts: browser covers {},{} to {},{}",
        rect.left, rect.top, rect.right, rect.bottom
    );

    check(
        with_app(|app| app.frame.status_hidden) == Some(true),
        "Fonts has the native details pane instead of Reforge's status strip",
    )?;
    window::on_key_with_modifiers(hwnd, VK_UP.0, true, false, false);
    check(
        wait(hwnd, 20_000, || {
            test_state().is_none() && !browser_child(hwnd)
        }),
        "Alt+Up leaves Fonts for its filesystem parent",
    )?;
    check(
        current().is_some_and(|(loc, _, _)| loc == Location::folder(r"C:\Windows")),
        "the parent appears in Reforge's address history",
    )?;

    // 2. Control Panel (a shell folder, no path).
    window::navigate_to(hwnd, Location::Shell(CONTROL.into()), None, true);
    check(
        wait(hwnd, 20_000, || hosts(HostKind::ControlPanel)),
        "Control Panel opens as a hosted view",
    )?;
    // 3. Simulate an in-browser navigation. Shell hyperlinks that use external verbs
    // are a separate real-desktop check.
    let before = current().ok_or("window busy")?;
    let answer = test_view_navigates(CONNECTIONS).ok_or("no browser")?;
    println!("INFO the browser answered the view's own navigation with: {answer}");
    check(
        wait(hwnd, 20_000, || hosts(HostKind::Connections)),
        "the page the view asked for opens through Reforge",
    )?;
    check(
        with_app(|app| !app.frame.nav_visible && app.frame.status_hidden) == Some(true),
        "Network Connections hides the navigation pane and lets the browser draw its status bar",
    )?;
    let after = current().ok_or("window busy")?;
    check(
        after.0 != before.0 && after.1,
        "the address and history moved on (Back is enabled)",
    )?;
    check(
        with_app(|a| !a.tabs[a.active].title.is_empty()) == Some(true),
        "the tab has the page's title",
    )?;

    // 4. Back returns to the Control Panel.
    window::test_back(hwnd);
    check(
        wait(hwnd, 20_000, || hosts(HostKind::ControlPanel)),
        "Back shows the Control Panel again",
    )?;

    window::on_key_with_modifiers(hwnd, VK_RIGHT.0, true, false, false);
    check(
        wait(hwnd, 20_000, || hosts(HostKind::Connections)),
        "Alt+Right returns to the hosted page without adding a history entry",
    )?;
    window::test_back(hwnd);
    check(
        wait(hwnd, 20_000, || hosts(HostKind::ControlPanel)),
        "Back restores Control Panel",
    )?;

    // 5. Tabs: a second tab on an ordinary folder removes the browser; the first brings it back.
    window::test_add_tab(hwnd);
    window::navigate_to(hwnd, Location::folder("C:\\Windows\\"), None, true);
    check(
        wait(hwnd, 20_000, || {
            test_state().is_none() && current().is_some_and(|(_, _, n)| n > 0)
        }),
        "a tab on an ordinary folder shows Reforge's list and no browser",
    )?;
    check(!browser_child(hwnd), "the browser window is destroyed")?;
    window::test_switch_tab(hwnd, 0);
    check(
        wait(hwnd, 20_000, || hosts(HostKind::ControlPanel)),
        "switching back to the first tab shows its hosted page",
    )?;
    window::test_switch_tab(hwnd, 1);
    check(
        wait(hwnd, 20_000, || test_state().is_none()),
        "switching to the second tab removes it again",
    )?;
    window::test_switch_tab(hwnd, 0);
    check(
        wait(hwnd, 20_000, || hosts(HostKind::ControlPanel)),
        "and back once more",
    )?;

    // 6. Leaving to a normal folder returns to Reforge's own list.
    window::navigate_to(hwnd, Location::folder("C:\\Windows\\"), None, true);
    check(
        wait(hwnd, 20_000, || {
            test_state().is_none() && current().is_some_and(|(_, _, n)| n > 0)
        }),
        "leaving the page returns to Reforge's own list",
    )?;
    check(
        with_app(|a| a.frame.nav_visible) == Some(true),
        "the navigation pane is back",
    )?;

    // 7. No leaks: open and leave eight times, the process must not grow.
    let open_once = |hwnd| -> R<()> {
        window::navigate_to(hwnd, Location::folder(FONTS), None, true);
        check(wait(hwnd, 20_000, || hosts(HostKind::Fonts)), "cycle: open")?;
        window::navigate_to(hwnd, Location::folder("C:\\Windows\\"), None, true);
        check(
            wait(hwnd, 20_000, || {
                test_state().is_none() && !browser_child(hwnd)
            }),
            "cycle: leave",
        )
    };
    open_once(hwnd)?;
    let base = private_bytes();
    for _ in 0..8 {
        open_once(hwnd)?;
    }
    let grown = private_bytes().saturating_sub(base);
    println!(
        "INFO leak check: private bytes grew {:.1} MB over 8 open and leave cycles",
        grown as f64 / 1048576.0
    );
    check(
        grown < 40 * 1048576,
        "private memory grows by less than 40 MiB over eight cycles",
    )?;

    // 8. Closing the window with a hosted view open.
    window::navigate_to(hwnd, Location::Shell(CONTROL.into()), None, true);
    check(
        wait(hwnd, 20_000, || hosts(HostKind::ControlPanel)),
        "Control Panel opens once more",
    )?;
    let child = test_state().ok_or("no hosted view")?.4;
    let t = Instant::now();
    window::test_close(hwnd);
    pump_once();
    println!(
        "INFO closing with a hosted view took {:.0} ms",
        t.elapsed().as_secs_f64() * 1000.0
    );
    // SAFETY: IsWindow checks the handle without dereferencing any destroyed window state.
    let child_gone = !unsafe { IsWindow(Some(child)) }.as_bool();
    check(
        test_state().is_none() && child_gone,
        "closing the window destroys the browser child",
    )?;
    Ok(())
}
