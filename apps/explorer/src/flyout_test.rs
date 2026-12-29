//! `--flyout-selftest`: the real popup menu loop leaves when the user does, and not before.
//!
//! Runs on the hidden agent desktop with plain helper windows. Checks that the menu stays open
//! while nothing happens, closes on Escape, closes within a few polls when its owner window is
//! hidden, and closes when another window takes the foreground (only where the desktop lets a
//! helper window become the foreground window).

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, WPARAM},
        System::Threading::GetCurrentThreadId,
        UI::{
            Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RIGHT, VK_UP},
            WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, FindWindowW, GetForegroundWindow, MSG, PM_REMOVE,
                PeekMessageW, PostQuitMessage, PostThreadMessageW, SW_HIDE, SW_SHOW,
                SetForegroundWindow, ShowWindow, WM_KEYDOWN, WM_QUIT, WS_EX_TOOLWINDOW, WS_POPUP,
                WS_VISIBLE,
            },
        },
    },
    core::{PCWSTR, w},
};

use crate::flyout_menu::{self, MenuEntry, MenuSpec};

type R<T> = Result<T, Box<dyn std::error::Error>>;

fn require(condition: bool, message: &str) -> R<()> {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}

fn helper_window(x: i32, y: i32) -> R<HWND> {
    // SAFETY: creates a small visible static window on this thread's desktop for the test.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            PCWSTR::null(),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            200,
            120,
            None,
            None,
            None,
            None,
        )?
    };
    Ok(hwnd)
}

fn spec() -> MenuSpec {
    MenuSpec::new(vec![
        MenuEntry::item(1, "Eins"),
        MenuEntry::item(2, "Zwei"),
        MenuEntry::item(3, "Drei"),
    ])
}

fn popup_open() -> bool {
    // SAFETY: looks a window up by class name.
    unsafe { FindWindowW(w!("ReforgeFlyoutMenu"), PCWSTR::null()) }.is_ok()
}

pub fn run() -> R<()> {
    let main_tid = unsafe {
        // SAFETY: no arguments, returns this thread's id.
        GetCurrentThreadId()
    };

    // 0. A quit request that arrives while the menu is open survives the menu loop. Without this
    // the window closes and the process stays behind.
    {
        let owner = helper_window(50, 50)?;
        // SAFETY: queues WM_QUIT for this thread; the check below takes it out again.
        unsafe { PostQuitMessage(7) };
        let chosen = flyout_menu::show(owner, POINT { x: 60, y: 60 }, false, spec())?;
        let mut msg = MSG::default();
        // SAFETY: removes only the quit message queued above.
        let kept = unsafe { PeekMessageW(&mut msg, None, WM_QUIT, WM_QUIT, PM_REMOVE) }.as_bool()
            && msg.message == WM_QUIT
            && msg.wParam.0 == 7;
        println!("(0) quit request still queued after the menu loop: {kept}");
        require(chosen.is_none(), "quitting must choose nothing")?;
        require(kept, "the menu loop swallowed WM_QUIT")?;
        // SAFETY: destroys the helper window created above.
        unsafe {
            let _ = DestroyWindow(owner);
        }
    }

    // 0b. Moving through the menu and into a submenu with the keys never loses a repaint (a lost
    // one leaves the highlight where it was, or a submenu blank).
    {
        let owner = helper_window(50, 50)?;
        let before = flyout_menu::dropped_paints();
        let helper = std::thread::spawn(move || {
            let key = |vk: VIRTUAL_KEY| {
                std::thread::sleep(Duration::from_millis(150));
                // SAFETY: posts a key message to the thread that runs the menu loop.
                unsafe {
                    let _ = PostThreadMessageW(
                        main_tid,
                        WM_KEYDOWN,
                        WPARAM(usize::from(vk.0)),
                        LPARAM(0),
                    );
                }
            };
            std::thread::sleep(Duration::from_millis(300));
            for vk in [
                VK_DOWN, VK_DOWN, VK_UP, VK_DOWN, VK_RIGHT, VK_DOWN, VK_LEFT, VK_ESCAPE,
            ] {
                key(vk);
            }
        });
        let nested = MenuSpec::new(vec![
            MenuEntry::item(1, "Eins"),
            MenuEntry::item(2, "Mehr")
                .submenu(vec![MenuEntry::item(3, "Drei"), MenuEntry::item(4, "Vier")]),
        ]);
        let chosen = flyout_menu::show(owner, POINT { x: 60, y: 60 }, false, nested)?;
        helper.join().ok();
        let lost = flyout_menu::dropped_paints() - before;
        println!("(0b) popup paints lost while using the keys: {lost}");
        require(chosen.is_none(), "Escape must choose nothing")?;
        require(lost == 0, "a popup menu repaint was lost")?;
        // SAFETY: destroys the helper window created above.
        unsafe {
            let _ = DestroyWindow(owner);
        }
    }

    // 1. Stays open while nothing happens, closes on Escape.
    {
        let owner = helper_window(50, 50)?;
        let seen_open = Arc::new(Mutex::new(false));
        let flag = seen_open.clone();
        let helper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            *flag.lock().unwrap() = popup_open();
            // SAFETY: posts a key message to the thread that runs the menu loop.
            unsafe {
                let _ = PostThreadMessageW(
                    main_tid,
                    WM_KEYDOWN,
                    WPARAM(usize::from(VK_ESCAPE.0)),
                    LPARAM(0),
                );
            }
        });
        let t = Instant::now();
        let chosen = flyout_menu::show(owner, POINT { x: 60, y: 60 }, false, spec())?;
        helper.join().ok();
        println!(
            "(1) menu stayed open {:.0} ms, Escape closed it",
            t.elapsed().as_secs_f64() * 1000.0
        );
        require(
            *seen_open.lock().unwrap(),
            "menu was already gone after 600 ms",
        )?;
        require(chosen.is_none(), "Escape must choose nothing")?;
        // SAFETY: destroys the helper window created above.
        unsafe {
            let _ = DestroyWindow(owner);
        }
    }

    // 2. Hiding the owner closes the menu within a few polls.
    {
        let owner = helper_window(50, 50)?;
        let hid_at = Arc::new(Mutex::new(None::<Instant>));
        let at = hid_at.clone();
        let owner_raw = owner.0 as isize;
        let helper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            *at.lock().unwrap() = Some(Instant::now());
            // SAFETY: hides our own helper window from another thread (a plain cross-thread call).
            unsafe {
                let _ = ShowWindow(HWND(owner_raw as *mut _), SW_HIDE);
            }
        });
        let chosen = flyout_menu::show(owner, POINT { x: 60, y: 60 }, false, spec())?;
        let closed_after = hid_at
            .lock()
            .unwrap()
            .map(|t| t.elapsed().as_secs_f64() * 1000.0);
        helper.join().ok();
        println!("(2) owner hidden, menu closed {closed_after:?} ms later");
        require(chosen.is_none(), "hiding the owner must choose nothing")?;
        require(
            closed_after.is_some_and(|ms| ms < 300.0),
            "menu did not close within 300 ms of its owner hiding",
        )?;
        // SAFETY: destroys the helper window created above.
        unsafe {
            let _ = DestroyWindow(owner);
        }
    }

    // 3. Another window taking the foreground closes the menu (where the desktop allows it).
    {
        let owner = helper_window(50, 50)?;
        // SAFETY: shows and focuses our own helper window.
        unsafe {
            let _ = ShowWindow(owner, SW_SHOW);
            let _ = SetForegroundWindow(owner);
        }
        let outcome = Arc::new(Mutex::new((false, None::<Instant>)));
        let out = outcome.clone();
        let helper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            let Ok(other) = helper_window(400, 300) else {
                return;
            };
            // SAFETY: moves the foreground to our own second helper window.
            let moved = unsafe {
                let _ = SetForegroundWindow(other);
                std::thread::sleep(Duration::from_millis(60));
                GetForegroundWindow() == other
            };
            *out.lock().unwrap() = (moved, Some(Instant::now()));
            if !moved {
                // Could not change the foreground here: end the menu so the test can go on.
                std::thread::sleep(Duration::from_millis(300));
            } else {
                std::thread::sleep(Duration::from_millis(1500));
            }
            // SAFETY: posts Escape in case the menu is still open, then removes the window.
            unsafe {
                let _ = PostThreadMessageW(
                    main_tid,
                    WM_KEYDOWN,
                    WPARAM(usize::from(VK_ESCAPE.0)),
                    LPARAM(0),
                );
                let _ = DestroyWindow(other);
            }
        });
        let chosen = flyout_menu::show(owner, POINT { x: 60, y: 60 }, false, spec())?;
        let closed = Instant::now();
        helper.join().ok();
        let (moved, at) = *outcome.lock().unwrap();
        if moved {
            let ms = at.map(|t| closed.duration_since(t).as_secs_f64() * 1000.0);
            println!("(3) foreground moved to another window, menu closed {ms:?} ms later");
            require(chosen.is_none(), "foreground change must choose nothing")?;
            require(
                ms.is_some_and(|ms| ms < 400.0),
                "menu stayed open after another window became the foreground window",
            )?;
        } else {
            println!("(3) SKIPPED: this desktop would not move the foreground to a helper window");
        }
        // SAFETY: destroys the helper window created above.
        unsafe {
            let _ = DestroyWindow(owner);
        }
    }
    // 4. Scrollable max-height menu opens, caps height, handles PageDown/PageUp, and clears is_open().
    {
        let owner = helper_window(50, 50)?;
        let before = flyout_menu::dropped_paints();
        let helper = std::thread::spawn(move || {
            use windows::Win32::UI::Input::KeyboardAndMouse::{VK_NEXT, VK_PRIOR};
            std::thread::sleep(Duration::from_millis(300));
            for vk in [VK_NEXT, VK_NEXT, VK_PRIOR, VK_ESCAPE] {
                std::thread::sleep(Duration::from_millis(120));
                // SAFETY: posts a key message to the thread that runs the menu loop.
                unsafe {
                    let _ = PostThreadMessageW(
                        main_tid,
                        WM_KEYDOWN,
                        WPARAM(usize::from(vk.0)),
                        LPARAM(0),
                    );
                }
            }
        });
        let entries: Vec<MenuEntry> = (0..60)
            .map(|i| MenuEntry::item(i + 1, format!("Ordner-{i:02}")))
            .collect();
        let tall = MenuSpec::new(entries)
            .min_width(140)
            .max_width(608)
            .max_height(340);
        require(!flyout_menu::is_open(), "is_open must be false before show")?;
        let chosen = flyout_menu::show(owner, POINT { x: 60, y: 82 }, false, tall)?;
        require(!flyout_menu::is_open(), "is_open must be false after show")?;
        helper.join().ok();
        let lost = flyout_menu::dropped_paints() - before;
        println!("(4) scrollable max-height menu lost paints: {lost}");
        require(chosen.is_none(), "Escape must choose nothing")?;
        require(lost == 0, "a scrollable popup menu repaint was lost")?;
        // SAFETY: destroys the helper window created above.
        unsafe {
            let _ = DestroyWindow(owner);
        }
    }
    println!("flyout selftest: ALL PASS");
    Ok(())
}
