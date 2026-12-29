//! Real keyboard input with SendInput, the same for both programs, with guards.
//!
//! SendInput goes to whatever has the keyboard on the real desktop, so every batch is sent only
//! when (1) this process runs on the input desktop, (2) nobody else used the keyboard or mouse
//! since our last batch, and (3) the foreground window is the window of the program under test.

use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::{HANDLE, HWND},
    System::{
        StationsAndDesktops::{
            CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, GetThreadDesktop,
            GetUserObjectInformationW, OpenInputDesktop, UOI_NAME,
        },
        SystemInformation::GetTickCount,
        Threading::{AttachThreadInput, GetCurrentThreadId},
    },
    UI::{
        Input::KeyboardAndMouse::{
            GetLastInputInfo, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS,
            KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, LASTINPUTINFO,
            MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
            MOUSEINPUT, SendInput, VIRTUAL_KEY,
        },
        WindowsAndMessaging::{
            BringWindowToTop, GetForegroundWindow, GetSystemMetrics, GetWindowThreadProcessId,
            SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
            SetCursorPos, SetForegroundWindow,
        },
    },
};

type R<T> = Result<T, Box<dyn std::error::Error>>;

/// Start of the error text when a person is using the PC. The runner stops on it.
pub const USER_ACTIVE: &str = "somebody used the keyboard or mouse";

pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_ALT: u16 = 0x12;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_LEFT: u16 = 0x25;
pub const VK_RIGHT: u16 = 0x27;
/// An unassigned virtual key: pressing it does nothing but makes this process the last one that
/// sent input, which Windows requires before it may move another window to the front.
const VK_UNASSIGNED: u16 = 0xE8;

pub struct Injector {
    /// Tick of our own last batch.
    sent: Option<u32>,
    /// How long the PC must have been idle before the first batch.
    min_idle_ms: u32,
}

fn last_input_tick() -> R<u32> {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: local struct with its size set.
    if !unsafe { GetLastInputInfo(&mut info) }.as_bool() {
        return Err("GetLastInputInfo failed".into());
    }
    Ok(info.dwTime)
}

fn desktop_name(handle: HANDLE) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: a live desktop handle and a buffer with its size in bytes.
    let ok = unsafe {
        GetUserObjectInformationW(
            handle,
            UOI_NAME,
            Some(buf.as_mut_ptr().cast()),
            (buf.len() * 2) as u32,
            None,
        )
    };
    if ok.is_err() {
        return String::new();
    }
    let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// Is this thread on the desktop that receives keyboard and mouse input (the one the person sees)?
pub fn on_input_desktop() -> bool {
    // SAFETY: the thread desktop handle is borrowed (never closed); the input desktop handle is
    // opened read-only and closed before returning.
    unsafe {
        let Ok(mine) = GetThreadDesktop(GetCurrentThreadId()) else {
            return false;
        };
        let Ok(input) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS)
        else {
            return false;
        };
        let a = desktop_name(HANDLE(mine.0));
        let b = desktop_name(HANDLE(input.0));
        let _ = CloseDesktop(input);
        !a.is_empty() && a == b
    }
}

fn key(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn vk_event(vk: u16, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if vk == VK_LEFT || vk == VK_RIGHT {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    key(vk, 0, flags)
}

impl Injector {
    pub fn new(min_idle_ms: u32) -> Injector {
        Injector {
            sent: None,
            min_idle_ms,
        }
    }

    /// Fail when a person is using the PC.
    pub fn check(&self) -> R<()> {
        let last = last_input_tick()?;
        match self.sent {
            Some(sent) => {
                if (last.wrapping_sub(sent) as i32) > 500 {
                    return Err(format!("{USER_ACTIVE} while the benchmark was running").into());
                }
            }
            None => {
                // SAFETY: reads the tick counter.
                let idle = unsafe { GetTickCount() }.wrapping_sub(last);
                if idle < self.min_idle_ms {
                    return Err(format!(
                        "{USER_ACTIVE} {idle} ms ago, need {} ms of idle time",
                        self.min_idle_ms
                    )
                    .into());
                }
            }
        }
        Ok(())
    }

    fn send_raw(&mut self, events: &[INPUT]) -> R<()> {
        // SAFETY: a slice of fully initialised keyboard events and the size of one of them.
        let n = unsafe { SendInput(events, std::mem::size_of::<INPUT>() as i32) };
        // SAFETY: reads the tick counter.
        self.sent = Some(unsafe { GetTickCount() });
        if n as usize != events.len() {
            return Err(format!("SendInput took {n} of {} events", events.len()).into());
        }
        Ok(())
    }

    fn send(&mut self, hwnd: HWND, events: &[INPUT]) -> R<()> {
        self.check()?;
        // SAFETY: reads the foreground window.
        if unsafe { GetForegroundWindow() } != hwnd {
            return Err("the window under test is not in the foreground, nothing typed".into());
        }
        self.send_raw(events)
    }

    /// Move the mouse pointer out of the way so no window shows a hover effect under it.
    pub fn park_mouse(&self, x: i32, y: i32) {
        // SAFETY: moves the pointer.
        let _ = unsafe { SetCursorPos(x, y) };
    }

    /// Move the pointer to the screen position `(x, y)` with real input (`SendInput`), so that
    /// controls which only react to pointer messages (WinUI) see it too.
    pub fn move_to(&mut self, hwnd: HWND, x: i32, y: i32) -> R<()> {
        // SAFETY: plain metric reads.
        let (vx, vy, vw, vh) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        let norm = |v: i32, origin: i32, size: i32| {
            (((i64::from(v - origin)) * 65535) / i64::from((size - 1).max(1))) as i32
        };
        let event = |dx: i32, dy: i32| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: 0,
                    dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        // Two moves, a pixel apart, so the target sees a real movement and not only an arrival.
        let (nx, ny) = (norm(x, vx, vw), norm(y, vy, vh));
        self.send(hwnd, &[event(nx - 40, ny), event(nx, ny)])
    }

    /// Turn the mouse wheel `notches` times (negative scrolls down) with the pointer at the screen
    /// position `(x, y)`. The pointer is moved there first.
    pub fn wheel(&mut self, hwnd: HWND, x: i32, y: i32, notches: i32) -> R<()> {
        // SAFETY: moves the pointer.
        let _ = unsafe { SetCursorPos(x, y) };
        let event = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: (notches * 120) as u32,
                    dwFlags: MOUSEEVENTF_WHEEL,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        self.send(hwnd, &[event])
    }

    /// Bring the window under test to the front and make sure it has the keyboard.
    pub fn focus(&mut self, hwnd: HWND) -> R<()> {
        if !on_input_desktop() {
            return Err("typing needs the real desktop: run with a visible desktop session".into());
        }
        self.check()?;
        let start = Instant::now();
        loop {
            // SAFETY: reads the foreground window.
            if unsafe { GetForegroundWindow() } == hwnd {
                return Ok(());
            }
            if start.elapsed() > Duration::from_secs(5) {
                return Err("could not bring the window to the foreground".into());
            }
            self.send_raw(&[
                vk_event(VK_UNASSIGNED, false),
                vk_event(VK_UNASSIGNED, true),
            ])?;
            // SAFETY: asks to activate a window of the program under test.
            let _ = unsafe { SetForegroundWindow(hwnd) };
            if start.elapsed() > Duration::from_millis(800) {
                // Something else (a notification toast, a dialog) keeps the foreground: join its
                // input queue for the moment of the switch, the documented way around the
                // foreground lock.
                // SAFETY: attaches this thread's input to the foreground thread for the call only.
                unsafe {
                    let fg = GetForegroundWindow();
                    let fg_thread = GetWindowThreadProcessId(fg, None);
                    let me = GetCurrentThreadId();
                    if fg_thread != 0 && fg_thread != me {
                        let _ = AttachThreadInput(me, fg_thread, true);
                        let _ = BringWindowToTop(hwnd);
                        let _ = SetForegroundWindow(hwnd);
                        let _ = AttachThreadInput(me, fg_thread, false);
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Press `key_code` with the modifiers held, all in one batch.
    pub fn chord(&mut self, hwnd: HWND, modifiers: &[u16], key_code: u16) -> R<()> {
        let mut ev: Vec<INPUT> = modifiers.iter().map(|m| vk_event(*m, false)).collect();
        ev.push(vk_event(key_code, false));
        ev.push(vk_event(key_code, true));
        ev.extend(modifiers.iter().rev().map(|m| vk_event(*m, true)));
        self.send(hwnd, &ev)
    }

    /// Type text as unicode characters, independent of the keyboard layout.
    pub fn text(&mut self, hwnd: HWND, text: &str) -> R<()> {
        let ev: Vec<INPUT> = text
            .encode_utf16()
            .flat_map(|u| {
                [
                    key(0, u, KEYEVENTF_UNICODE),
                    key(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
                ]
            })
            .collect();
        self.send(hwnd, &ev)
    }
}
