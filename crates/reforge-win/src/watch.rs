//! Watching for new File Explorer windows, and what they show.
//!
//! A WinEvent hook (out of context: Windows calls back on our own thread, nothing is injected into
//! other programs) reports every top level window that appears. For one of Explorer's folder
//! windows (`CabinetWClass`) the caller gets its handle and can ask which folder it shows and
//! which item is focused, hide it, close it, or show it again.

use std::cell::RefCell;

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::{
            Com::{
                CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            Variant::VARIANT,
        },
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
            Shell::{Folder2, IShellFolderViewDual, IShellWindows, IWebBrowser2, ShellWindows},
            WindowsAndMessaging::{
                DispatchMessageW, EVENT_OBJECT_SHOW, GA_ROOT, GetAncestor, GetClassNameW,
                GetMessageW, IsWindow, MSG, OBJID_WINDOW, PostMessageW, SW_HIDE, SW_SHOWNA,
                ShowWindow, TranslateMessage, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
                WM_CLOSE,
            },
        },
    },
    core::Interface,
};

/// Class name of Explorer's folder windows.
pub const EXPLORER_CLASS: &str = "CabinetWClass";

/// What an Explorer window shows right now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Location {
    /// The `file:` URL of the folder (`LocationURL`).
    pub url: String,
    /// Full path of the focused item, if one is focused.
    pub focused: Option<String>,
}

type Handler = Box<dyn FnMut(isize)>;

thread_local! {
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    // SAFETY: `buf` is a writable buffer of the length passed.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW.0 || hwnd.is_invalid() || class_name(hwnd) != EXPLORER_CLASS {
        return;
    }
    // SAFETY: plain window query on a handle the event just reported.
    if unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd {
        return;
    }
    HANDLER.with(|cell| {
        // A window shown from inside the handler (re-entrancy) is not reported again.
        if let Ok(mut slot) = cell.try_borrow_mut()
            && let Some(handler) = slot.as_mut()
        {
            handler(hwnd.0 as isize);
        }
    });
}

/// Call `handler(hwnd)` for every Explorer folder window that appears, until the thread's message
/// loop ends. Blocks. Windows created by this process are not reported.
pub fn run(handler: impl FnMut(isize) + 'static) -> windows::core::Result<()> {
    // SAFETY: COM is initialized for this thread and balanced below; the hook is removed again
    // before the function returns, and the callback only touches thread local state.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        HANDLER.with(|cell| *cell.borrow_mut() = Some(Box::new(handler)));
        let hook = SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_SHOW,
            None,
            Some(on_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        if hook.is_invalid() {
            CoUninitialize();
            return Err(windows::core::Error::from_thread());
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnhookWinEvent(hook);
        HANDLER.with(|cell| *cell.borrow_mut() = None);
        CoUninitialize();
    }
    Ok(())
}

/// Extract the folder URL or virtual-namespace parsing path (`::{GUID}`) from an Explorer
/// browser instance. Virtual folders such as Home (`Start`), This PC, Gallery, and Recycle Bin
/// leave `LocationURL` empty, so fall back to `Document.Folder.Self.Path`.
unsafe fn browser_location(browser: &IWebBrowser2) -> (String, Option<IShellFolderViewDual>) {
    // SAFETY: caller holds a COM-initialized thread and valid `IWebBrowser2`.
    let view = unsafe {
        browser
            .Document()
            .ok()
            .and_then(|doc| doc.cast::<IShellFolderViewDual>().ok())
    };
    // SAFETY: caller holds a COM-initialized thread and valid `IWebBrowser2`.
    let mut url = unsafe {
        browser
            .LocationURL()
            .ok()
            .map(|u| String::from_utf16_lossy(&u))
            .unwrap_or_default()
    };
    if url.is_empty()
        && let Some(ref view) = view
    {
        // SAFETY: COM apartment thread; `Folder2::Self_` returns the folder's `FolderItem`.
        if let Some(path) = unsafe {
            view.Folder()
                .ok()
                .and_then(|folder| folder.cast::<Folder2>().ok())
                .and_then(|f2| f2.Self_().ok())
                .and_then(|item| item.Path().ok())
                .map(|p| String::from_utf16_lossy(&p))
                .filter(|p| !p.is_empty())
        } {
            url = path;
        }
    }
    (url, view)
}

/// The folder and focused item the Explorer window `hwnd` shows, or `None` while it is not in the
/// shell's window list yet (a new window registers a moment after it appears).
pub fn locate(hwnd: isize) -> Option<Location> {
    // SAFETY: COM is initialized on the calling thread by `run`; every interface is used on it.
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
        let count = windows.Count().ok()?;
        for i in 0..count {
            let Ok(dispatch) = windows.Item(&VARIANT::from(i)) else {
                continue;
            };
            let Ok(browser) = dispatch.cast::<IWebBrowser2>() else {
                continue;
            };
            if browser.HWND().ok()?.0 != hwnd {
                continue;
            }
            let (url, view) = browser_location(&browser);
            let focused = view
                .and_then(|v| v.FocusedItem().ok())
                .and_then(|item| item.Path().ok())
                .map(|p| String::from_utf16_lossy(&p))
                .filter(|p| !p.is_empty());
            return Some(Location { url, focused });
        }
    }
    None
}

/// Every Explorer window in the shell's list as `(hwnd, location url)`, for diagnostics.
pub fn list() -> Vec<(isize, String)> {
    let mut out = Vec::new();
    // SAFETY: COM is initialized on the calling thread by the caller; interfaces stay on it.
    unsafe {
        let Ok(windows) = CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL)
        else {
            return out;
        };
        let count = windows.Count().unwrap_or(0);
        for i in 0..count {
            let Ok(dispatch) = windows.Item(&VARIANT::from(i)) else {
                continue;
            };
            let Ok(browser) = dispatch.cast::<IWebBrowser2>() else {
                continue;
            };
            let (url, _) = browser_location(&browser);
            out.push((browser.HWND().map_or(0, |h| h.0), url));
        }
    }
    out
}

/// Initialize COM for the calling thread (for `list` and `locate` outside `run`).
pub fn init_com() {
    // SAFETY: balanced by process exit, which tears COM down.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

fn as_hwnd(hwnd: isize) -> HWND {
    HWND(hwnd as *mut _)
}

/// Does the window still exist?
pub fn exists(hwnd: isize) -> bool {
    // SAFETY: plain query.
    unsafe { IsWindow(Some(as_hwnd(hwnd))).as_bool() }
}

/// Hide a window without closing it.
pub fn hide(hwnd: isize) {
    // SAFETY: plain window call on a handle that may be gone, which Windows tolerates.
    unsafe {
        let _ = ShowWindow(as_hwnd(hwnd), SW_HIDE);
    }
}

/// Show a hidden window again without taking the focus.
pub fn show(hwnd: isize) {
    // SAFETY: as in `hide`.
    unsafe {
        let _ = ShowWindow(as_hwnd(hwnd), SW_SHOWNA);
    }
}

/// Ask a window to close.
pub fn close(hwnd: isize) {
    // SAFETY: posts WM_CLOSE to a window that may be gone.
    unsafe {
        let _ = PostMessageW(Some(as_hwnd(hwnd)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}
