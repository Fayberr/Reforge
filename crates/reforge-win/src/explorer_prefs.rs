//! Native Explorer preferences and the shell services used by the Explorer window.

use std::{mem::size_of, path::Path};
use windows::{
    Win32::{
        Foundation::{
            E_INVALIDARG, ERROR_SUCCESS, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, POINT,
        },
        Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW},
        System::{
            Com::{CoTaskMemFree, IDataObject},
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
            Ole::CF_UNICODETEXT,
            Registry::{
                HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
            },
            StationsAndDesktops::*,
        },
        UI::{
            Shell::{
                SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST, SHACF_AUTOAPPEND_FORCE_ON,
                SHACF_AUTOSUGGEST_FORCE_ON, SHACF_FILESYS_DIRS, SHACF_FILESYS_ONLY, SHAutoComplete,
                SHELLEXECUTEINFOW, SHGetIDListFromObject, SHMultiFileProperties, ShellExecuteExW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuStringW, HMENU,
                MF_BYPOSITION, MF_CHECKED, MF_SEPARATOR, MF_STRING, SW_SHOWNORMAL, SendMessageW,
                TPM_RETURNCMD, TrackPopupMenuEx, WINSTA_ACCESSCLIPBOARD, WINSTA_ACCESSGLOBALATOMS,
                WINSTA_CREATEDESKTOP, WINSTA_ENUMDESKTOPS, WINSTA_READATTRIBUTES,
                WINSTA_WRITEATTRIBUTES, WM_MBUTTONUP, WM_PAINT,
            },
        },
    },
    core::{Error, PCWSTR, Result, w},
};

const ADVANCED: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced");
const SIZER: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Modules\GlobalSettings\Sizer");

#[derive(Clone, Copy, Debug, Default)]
pub struct ExplorerPreferences {
    pub show_hidden: Option<bool>,
    pub show_extensions: Option<bool>,
    pub show_super_hidden: Option<bool>,
    /// `UseCompactMode`: Explorer's "Compact view" option.
    pub compact_view: Option<bool>,
    /// `AutoCheckSelect`: Explorer's "Item check boxes" option.
    pub item_checkboxes: Option<bool>,
    /// The width in pixels Explorer saved for its Vorschaufenster and Detailbereich
    /// (`DetailsContainerSizer`). Read only: Reforge never writes Explorer's settings.
    pub pane_width: Option<i32>,
}

fn read_dword(name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut bytes = size_of::<u32>() as u32;
    // SAFETY: static, NUL-terminated key and value names and a live four-byte result buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            ADVANCED,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut bytes),
        )
    };
    (status == ERROR_SUCCESS && bytes as usize == size_of::<u32>()).then_some(value)
}

/// `DetailsContainerSizer` is four little-endian DWORDs; the first is the pane width.
fn read_pane_width() -> Option<i32> {
    let mut buffer = [0u8; 16];
    let mut bytes = buffer.len() as u32;
    // SAFETY: static, NUL-terminated key and value names and a live 16-byte result buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            SIZER,
            w!("DetailsContainerSizer"),
            RRF_RT_REG_BINARY,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status != ERROR_SUCCESS || bytes < 4 {
        return None;
    }
    let width = i32::from_le_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]);
    (120..=4000).contains(&width).then_some(width)
}

/// The sections Explorer has collapsed on `Start`: bit 2 is quick access, bit 8 the recent list
/// (both measured by toggling stock and reading the value back). Read only.
pub fn home_collapsed_groups() -> u32 {
    let mut value = 0u32;
    let mut bytes = size_of::<u32>() as u32;
    // SAFETY: static, NUL-terminated key and value names and a live four-byte result buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Home"),
            w!("CollapsedGroups"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut bytes),
        )
    };
    if status == ERROR_SUCCESS { value } else { 0 }
}

pub fn read() -> ExplorerPreferences {
    ExplorerPreferences {
        show_hidden: match read_dword(w!("Hidden")) {
            Some(1) => Some(true),
            Some(2) => Some(false),
            _ => None,
        },
        show_extensions: match read_dword(w!("HideFileExt")) {
            Some(0) => Some(true),
            Some(1) => Some(false),
            _ => None,
        },
        show_super_hidden: match read_dword(w!("ShowSuperHidden")) {
            Some(1) => Some(true),
            _ => Some(false),
        },
        compact_view: read_dword(w!("UseCompactMode")).map(|v| v == 1),
        item_checkboxes: read_dword(w!("AutoCheckSelect")).map(|v| v == 1),
        pane_width: read_pane_width(),
    }
}

/// Call once for a newly created EDIT on its OLE-initialized owner thread.
/// The paths typed into the address bar, as Explorer keeps them in
/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\TypedPaths`: `(value name, text)`
/// for `url1`, `url2`, ... (newest first). Read only.
pub fn typed_paths() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for n in 1..=50 {
        let name: Vec<u16> = format!("url{n}\0").encode_utf16().collect();
        let mut buffer = [0u16; 1024];
        let mut bytes = (buffer.len() * 2) as u32;
        // SAFETY: a static key name, a NUL terminated value name that lives across the call and a
        // live buffer of the size passed.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\TypedPaths"),
                PCWSTR(name.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        let chars = (bytes as usize / 2).saturating_sub(1).min(buffer.len());
        out.push((
            format!("url{n}"),
            String::from_utf16_lossy(&buffer[..chars]),
        ));
    }
    out
}

pub fn autocomplete(edit: HWND) -> Result<()> {
    // SAFETY: the live child EDIT belongs to the calling thread and OLE outlives the control.
    unsafe {
        SHAutoComplete(
            edit,
            SHACF_FILESYS_ONLY
                | SHACF_FILESYS_DIRS
                | SHACF_AUTOAPPEND_FORCE_ON
                | SHACF_AUTOSUGGEST_FORCE_ON,
        )
    }
}

pub fn file_properties(owner: HWND, path: &str) -> Result<()> {
    let path: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    execute_properties(owner, PCWSTR(path.as_ptr()), std::ptr::null_mut())
}

pub fn shell_item_properties(owner: HWND, id: &str) -> Result<()> {
    let item = crate::namespace::shell_item(id)?;
    // SAFETY: the live STA item supplies an owned PIDL, freed after the shell invocation.
    unsafe {
        let pidl = SHGetIDListFromObject(&item)?;
        let result = execute_properties(owner, PCWSTR::null(), pidl.cast());
        CoTaskMemFree(Some(pidl.cast()));
        result
    }
}

fn execute_properties(owner: HWND, path: PCWSTR, pidl: *mut std::ffi::c_void) -> Result<()> {
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI,
        hwnd: owner,
        lpVerb: w!("properties"),
        lpFile: path,
        lpIDList: pidl,
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: all input pointers are live and NUL terminated. The caller owns the window and STA.
    unsafe { ShellExecuteExW(&mut info) }
}

pub fn multi_file_properties(items: &IDataObject) -> Result<()> {
    // SAFETY: the caller's initialized STA owns a live shell data object with Shell IDList Array.
    unsafe { SHMultiFileProperties(items, 0) }
}

struct Clipboard;

impl Clipboard {
    fn open(owner: HWND) -> Result<Self> {
        // SAFETY: the call uses a live owner window. The guard balances a successful open.
        unsafe { OpenClipboard(Some(owner))? };
        Ok(Self)
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: this guard represents an open clipboard on this thread.
        let _ = unsafe { CloseClipboard() };
    }
}

struct GlobalText(HGLOBAL);

impl Drop for GlobalText {
    fn drop(&mut self) {
        // SAFETY: we still own this movable allocation and no longer hold a lock on it.
        let _ = unsafe { GlobalFree(Some(self.0)) };
    }
}

pub fn copy_unicode_text(owner: HWND, text: &str) -> Result<()> {
    let text: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    // SAFETY: allocate the exact size of the NUL-terminated UTF-16 input.
    let buffer = GlobalText(unsafe { GlobalAlloc(GMEM_MOVEABLE, text.len() * size_of::<u16>())? });
    // SAFETY: write only to our allocation while locked. The clipboard takes ownership on success.
    unsafe {
        let ptr = GlobalLock(buffer.0).cast::<u16>();
        if ptr.is_null() {
            return Err(Error::from_thread());
        }
        ptr.copy_from_nonoverlapping(text.as_ptr(), text.len());
        let _ = GlobalUnlock(buffer.0);
        let _clipboard = Clipboard::open(owner)?;
        EmptyClipboard()?;
        SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(buffer.0.0)))?;
        std::mem::forget(buffer);
    }
    Ok(())
}

pub fn read_unicode_text(owner: HWND) -> Result<String> {
    let _clipboard = Clipboard::open(owner)?;
    // SAFETY: clipboard owns the buffer. Its size bounds the read, and we unlock before closing.
    unsafe {
        let buffer = HGLOBAL(GetClipboardData(CF_UNICODETEXT.0 as u32)?.0);
        let len = GlobalSize(buffer) / size_of::<u16>();
        let ptr = GlobalLock(buffer).cast::<u16>();
        if ptr.is_null() {
            return Err(Error::from_thread());
        }
        let units = std::slice::from_raw_parts(ptr, len);
        let text = units
            .iter()
            .position(|&unit| unit == 0)
            .map(|end| String::from_utf16_lossy(&units[..end]));
        let _ = GlobalUnlock(buffer);
        text.ok_or_else(|| E_INVALIDARG.into())
    }
}

/// Enter a private window station with a separate clipboard for a standalone diagnostic process.
/// Call at process entry before initializing OLE, creating windows, or starting other threads.
pub fn isolate_diagnostic_clipboard() -> Result<()> {
    // SAFETY: this is a fresh diagnostic process. The private handles stay valid until it exits.
    // The station cannot become the interactive user's window station.
    unsafe {
        let name: Vec<u16> = format!("ReforgeDiagnostic-{}", std::process::id())
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let station = CreateWindowStationW(
            PCWSTR(name.as_ptr()),
            0,
            (WINSTA_ACCESSCLIPBOARD
                | WINSTA_ACCESSGLOBALATOMS
                | WINSTA_CREATEDESKTOP
                | WINSTA_ENUMDESKTOPS
                | WINSTA_READATTRIBUTES
                | WINSTA_WRITEATTRIBUTES) as u32,
            None,
        )?;
        SetProcessWindowStation(station)?;
        let desktop = CreateDesktopW(
            w!("Default"),
            PCWSTR::null(),
            None,
            DESKTOP_CONTROL_FLAGS(0),
            DESKTOP_CREATEWINDOW.0
                | DESKTOP_CREATEMENU.0
                | DESKTOP_READOBJECTS.0
                | DESKTOP_WRITEOBJECTS.0
                | DESKTOP_HOOKCONTROL.0
                | DESKTOP_ENUMERATE.0,
            None,
        )?;
        SetThreadDesktop(desktop)
    }
}

/// Mark an existing, ordinary diagnostic fixture as hidden using filesystem attributes.
pub fn hide_fixture(path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: the fixture path is live and NUL terminated.
    unsafe { SetFileAttributesW(PCWSTR(path.as_ptr()), FILE_ATTRIBUTE_HIDDEN) }
}

pub fn append_menu_item(menu: HMENU, id: usize, label: Option<&str>, checked: bool) -> Result<()> {
    let Some(label) = label else {
        // SAFETY: the caller owns this popup. Separators take no text.
        return unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) };
    };
    let label: Vec<u16> = label.encode_utf16().chain(Some(0)).collect();
    let flags = if checked {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    };
    // SAFETY: the caller owns this popup and the label outlives the call.
    unsafe { AppendMenuW(menu, flags, id, PCWSTR(label.as_ptr())) }
}

pub struct NativePopup(HMENU);

impl NativePopup {
    pub fn new() -> Result<Self> {
        // SAFETY: creates a standalone menu owned by the returned guard.
        unsafe { CreatePopupMenu().map(Self) }
    }

    pub fn append(&self, id: usize, label: Option<&str>) -> Result<()> {
        append_menu_item(self.0, id, label, false)
    }

    pub fn labels(&self) -> Vec<String> {
        // SAFETY: the guard owns this menu, and the stack buffer is live and writable.
        unsafe {
            (0..GetMenuItemCount(Some(self.0)))
                .map(|i| {
                    let mut buf = [0u16; 128];
                    let len = GetMenuStringW(self.0, i as u32, Some(&mut buf), MF_BYPOSITION);
                    String::from_utf16_lossy(&buf[..len as usize])
                })
                .collect()
        }
    }

    pub fn show(&self, owner: HWND, point: POINT) -> usize {
        // SAFETY: the menu remains live during the synchronous popup call on the owner's UI thread.
        unsafe {
            TrackPopupMenuEx(self.0, TPM_RETURNCMD.0, point.x, point.y, owner, None).0 as usize
        }
    }
}

impl Drop for NativePopup {
    fn drop(&mut self) {
        // SAFETY: the guard owns this menu.
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

/// The private diagnostic station has no display surface to invalidate. Exercise the normal
/// paint handler explicitly so menus and hit regions are still laid out on the memory canvas.
pub fn paint_diagnostic_window(hwnd: HWND) {
    // SAFETY: synchronous paint on our own diagnostic window.
    unsafe {
        SendMessageW(hwnd, WM_PAINT, None, None);
    }
}

pub fn middle_click_diagnostic_window(hwnd: HWND, point: POINT) {
    let coords = ((point.y as u16 as isize) << 16) | (point.x as u16 as isize);
    // SAFETY: the caller owns this diagnostic window.
    unsafe {
        SendMessageW(hwnd, WM_MBUTTONUP, None, Some(LPARAM(coords)));
    }
}
