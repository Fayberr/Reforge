//! Read-only Windows live enumeration for the taskbar spike.
//!
//! Never modifies the registry, never sends messages that mutate app state, never touches
//! `Shell_TrayWnd`, and never launches or closes external programs.

use crate::layout::{
    IconRgba, RunState, TaskbarConfig, TaskbarEntry, format_german_clock, lang_id_to_code,
    resize_rgba_box, spec,
};
use crate::render::TrayRenderData;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetObjectW, ReleaseDC, SelectObject,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IPersistFile, STGM_READ,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RegGetValueW,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
use windows::Win32::UI::Shell::{
    ABM_GETSTATE, ABM_GETTASKBARPOS, ABS_AUTOHIDE, APPBARDATA, IShellLinkW, SHAppBarMessage,
    SHDefExtractIconW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SYSICONINDEX,
    SHGetFileInfoW, SHGetImageList, SHIL_LARGE, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DI_NORMAL, DestroyIcon, DrawIconEx, EnumWindows, FindWindowW, GCLP_HICON, GCLP_HICONSM,
    GW_OWNER, GWL_EXSTYLE, GetClassLongPtrW, GetClassNameW, GetForegroundWindow, GetIconInfo,
    GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, HICON, ICON_BIG, ICON_SMALL, ICON_SMALL2, ICONINFO, IsIconic,
    IsWindowVisible, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_GETICON, WS_EX_APPWINDOW,
    WS_EX_TOOLWINDOW,
};
use windows_core::{BOOL, Interface, PCWSTR, w};

/// RAII scope guard for apartment-threaded COM (balanced `CoUninitialize`).
struct ComGuard(bool);

impl ComGuard {
    fn init() -> Self {
        // SAFETY: Apartment-threaded COM init is safe on the calling thread; S_OK/S_FALSE both
        // require a matching `CoUninitialize`.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self(hr.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: Balances the successful `CoInitializeEx` call on this thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Read-only snapshot of Windows' own `Shell_TrayWnd` state and taskbar registry preferences.
#[derive(Clone, Debug, Default)]
pub struct ShellTrayInfo {
    pub hwnd_found: bool,
    pub rect: Option<(i32, i32, i32, i32)>,
    pub appbar_rect: Option<(i32, i32, i32, i32)>,
    pub auto_hide: bool,
    pub centered: bool,
    pub show_search_icon: bool,
    pub show_task_view: bool,
    pub show_widgets: bool,
    pub pinned_dir: String,
}

/// Query read-only taskbar configuration from `HKCU` and `SHAppBarMessage`.
pub fn query_shell_tray_info() -> ShellTrayInfo {
    let mut info = ShellTrayInfo {
        centered: true,
        show_search_icon: true,
        show_task_view: false,
        show_widgets: false,
        pinned_dir: pinned_taskbar_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        ..Default::default()
    };

    if let Some(v) = read_hkcu_dword(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"),
        w!("TaskbarAl"),
    ) {
        info.centered = v != 0;
    }
    if let Some(v) = read_hkcu_dword(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Search"),
        w!("SearchboxTaskbarMode"),
    ) {
        info.show_search_icon = v >= 1;
    }
    if let Some(v) = read_hkcu_dword(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"),
        w!("ShowTaskViewButton"),
    ) {
        info.show_task_view = v != 0;
    }
    if let Some(v) = read_hkcu_dword(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"),
        w!("TaskbarDa"),
    ) {
        info.show_widgets = v != 0;
    }
    if let Some(bytes) = read_hkcu_binary(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StuckRects3"),
        w!("Settings"),
    ) && bytes.len() > 8
    {
        info.auto_hide = (bytes[8] & 0x01) != 0;
    }

    // SAFETY: `FindWindowW` takes static null-terminated class name and returns HWND or error.
    if let Ok(hwnd) = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }
        && !hwnd.0.is_null()
    {
        info.hwnd_found = true;
        let mut r = RECT::default();
        // SAFETY: `hwnd` was returned by `FindWindowW`; `r` is an initialized local.
        if unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() {
            info.rect = Some((r.left, r.top, r.right, r.bottom));
        }
    }

    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: Read-only query with properly sized `APPBARDATA` struct.
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) };
    if (state as u32 & ABS_AUTOHIDE) != 0 {
        info.auto_hide = true;
    }
    // SAFETY: Read-only taskbar position query with initialized `APPBARDATA`.
    if unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut abd) } != 0 {
        info.appbar_rect = Some((abd.rc.left, abd.rc.top, abd.rc.right, abd.rc.bottom));
    }

    info
}

/// Build `TaskbarConfig` from live read-only Windows preferences.
pub fn config_from_shell_info(info: &ShellTrayInfo, width: i32, height: i32) -> TaskbarConfig {
    TaskbarConfig {
        centered: info.centered,
        show_search_icon: info.show_search_icon,
        show_task_view: info.show_task_view,
        show_input_lang: true,
        auto_hide: info.auto_hide,
        width,
        height,
    }
}

/// Enumerate real taskbar-eligible visible top-level windows (read-only).
pub fn enumerate_windows(extract_icons: bool) -> Vec<TaskbarEntry> {
    let mut ctx = EnumCtx {
        // SAFETY: `GetForegroundWindow` has no preconditions.
        foreground: unsafe { GetForegroundWindow() },
        extract_icons,
        out: Vec::new(),
    };
    // SAFETY: `EnumWindows` invokes `enum_window_proc` synchronously on this thread with `&mut ctx`.
    let _ = unsafe {
        EnumWindows(
            Some(enum_window_proc),
            LPARAM((&mut ctx as *mut EnumCtx) as isize),
        )
    };
    ctx.out
}

struct EnumCtx {
    foreground: HWND,
    extract_icons: bool,
    out: Vec<TaskbarEntry>,
}

unsafe extern "system" fn enum_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` points to the live `EnumCtx` stack local owned by `enumerate_windows`.
    let ctx = unsafe { &mut *(lparam.0 as *mut EnumCtx) };
    if let Some(entry) = inspect_window(hwnd, ctx.foreground, ctx.extract_icons) {
        ctx.out.push(entry);
    }
    BOOL(1)
}

fn inspect_window(hwnd: HWND, foreground: HWND, extract_icons: bool) -> Option<TaskbarEntry> {
    // SAFETY: Standard read-only window visibility check on an HWND supplied by `EnumWindows`.
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return None;
    }

    // SAFETY: Read-only extended style query.
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    let is_tool = (ex_style & WS_EX_TOOLWINDOW.0) != 0;
    let is_app = (ex_style & WS_EX_APPWINDOW.0) != 0;
    if is_tool && !is_app {
        return None;
    }

    // SAFETY: Read-only owner query.
    let has_owner = unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok_and(|h| !h.0.is_null());
    if has_owner && !is_app {
        return None;
    }

    // Exclude cloaked UWP/virtual-desktop background windows.
    let mut cloaked: u32 = 0;
    // SAFETY: `cloaked` is a 4-byte initialized local matching `DWMWA_CLOAKED`.
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    if hr.is_ok() && cloaked != 0 {
        return None;
    }

    let title = window_text(hwnd);
    if title.is_empty() {
        return None;
    }

    let class = window_class(hwnd);
    if matches!(
        class.as_str(),
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Progman" | "WorkerW"
    ) {
        return None;
    }

    // SAFETY: Read-only minimized check.
    let is_minimized = unsafe { IsIconic(hwnd) }.as_bool();
    let state = if hwnd == foreground && !is_minimized {
        RunState::RunningActive
    } else if is_minimized {
        RunState::RunningMinimized
    } else {
        RunState::RunningInactive
    };

    let pid = window_pid(hwnd);
    let exe_path = pid.and_then(process_image_path);
    let exe_stem = exe_path
        .as_deref()
        .and_then(|p| Path::new(p).file_stem())
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| class.clone());

    let icon = if extract_icons {
        extract_window_icon(hwnd, exe_path.as_deref())
    } else {
        None
    };

    Some(TaskbarEntry {
        id: format!("hwnd-{:x}", hwnd.0 as usize),
        label: title,
        exe_stem,
        kind: Some(crate::layout::ButtonKind::App),
        pinned: false,
        window_count: 1,
        state,
        icon,
    })
}

/// Enumerate real pinned taskbar shortcuts (read-only) from `%APPDATA%\...\User Pinned\TaskBar`.
pub fn enumerate_pinned_shortcuts(extract_icons: bool) -> Vec<TaskbarEntry> {
    let Some(dir) = pinned_taskbar_dir() else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        })
        .collect();
    paths.sort_by_key(|p| {
        p.file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
    });

    let _com = ComGuard::init();
    let mut out = Vec::with_capacity(paths.len());
    for (idx, path) in paths.into_iter().enumerate() {
        let label = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let (target, icon_loc) = resolve_lnk_info(&path);
        let exe_stem = target
            .as_deref()
            .and_then(|p| Path::new(p).file_stem())
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| label.clone());

        let icon = if extract_icons {
            extract_lnk_clean_icon(&path, target.as_deref(), icon_loc.as_ref())
        } else {
            None
        };

        out.push(TaskbarEntry {
            id: format!("pin-{idx}"),
            label,
            exe_stem,
            kind: Some(crate::layout::ButtonKind::App),
            pinned: true,
            window_count: 0,
            state: RunState::PinnedIdle,
            icon,
        });
    }
    out
}

/// Query live system clock, keyboard layout, network state, and audio volume (read-only).
pub fn query_tray_data() -> TrayRenderData {
    // SAFETY: `GetLocalTime` returns the current local time with no preconditions.
    let st = unsafe { GetLocalTime() };
    let (time_text, date_text) =
        format_german_clock(st.wHour, st.wMinute, st.wDay, st.wMonth, st.wYear);

    // SAFETY: Passing thread id 0 queries the calling thread's keyboard layout.
    let hkl = unsafe { GetKeyboardLayout(0) };
    let lang_id = (hkl.0 as usize & 0xffff) as u16;
    let input_lang_code = lang_id_to_code(lang_id).to_string();

    let snap = reforge_win::quick_settings::query_snapshot();
    TrayRenderData {
        time_text,
        date_text,
        input_lang_code,
        net_connected: snap.network.connected,
        net_kind: snap.network.primary_kind,
        volume_pct: snap.audio.volume_pct,
        volume_muted: snap.audio.muted,
    }
}

fn pinned_taskbar_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(appdata)
            .join("Microsoft")
            .join("Internet Explorer")
            .join("Quick Launch")
            .join("User Pinned")
            .join("TaskBar"),
    )
}

fn resolve_lnk_info(path: &Path) -> (Option<String>, Option<(String, i32)>) {
    // SAFETY: Standard read-only COM `IShellLinkW` + `IPersistFile::Load(STGM_READ)`.
    unsafe {
        let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER)
        else {
            return (None, None);
        };
        let Ok(persist) = link.cast::<IPersistFile>() else {
            return (None, None);
        };
        let wide = to_wide(path.to_string_lossy().as_ref());
        if persist.Load(PCWSTR(wide.as_ptr()), STGM_READ).is_err() {
            return (None, None);
        }

        let mut target_buf = [0u16; 520];
        let target = if link
            .GetPath(&mut target_buf, std::ptr::null_mut(), 0)
            .is_ok()
        {
            let len = target_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(target_buf.len());
            (len > 0).then(|| {
                OsString::from_wide(&target_buf[..len])
                    .to_string_lossy()
                    .to_string()
            })
        } else {
            None
        };

        let mut icon_buf = [0u16; 520];
        let mut icon_idx = 0i32;
        let icon_loc = if link.GetIconLocation(&mut icon_buf, &mut icon_idx).is_ok() {
            let len = icon_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(icon_buf.len());
            if len > 0 {
                let raw = OsString::from_wide(&icon_buf[..len])
                    .to_string_lossy()
                    .to_string();
                Some((expand_env_vars(&raw), icon_idx))
            } else {
                None
            }
        } else {
            None
        };

        (target, icon_loc)
    }
}

/// Expand `%VAR%` placeholders using the process environment without extra Win32 calls.
fn expand_env_vars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let key = &after[..end];
            if !key.is_empty()
                && let Some(val) = std::env::var_os(key)
            {
                out.push_str(&val.to_string_lossy());
            } else {
                out.push('%');
                out.push_str(key);
                out.push('%');
            }
            rest = &after[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// Extract a clean 24x24 icon for a pinned `.lnk` without the shortcut arrow overlay.
fn extract_lnk_clean_icon(
    lnk_path: &Path,
    target: Option<&str>,
    icon_loc: Option<&(String, i32)>,
) -> Option<IconRgba> {
    // 1. Prefer explicit custom icon resource from the shortcut (`icon_path, icon_index`).
    if let Some((icon_path, icon_idx)) = icon_loc
        && !icon_path.is_empty()
        && let Some(img) = extract_indexed_icon(Path::new(icon_path), *icon_idx, 48)
    {
        return Some(img);
    }
    // 2. Otherwise pull the target executable's own icon directly (no .lnk overlay).
    if let Some(t) = target
        && let Some(img) =
            extract_sys_imagelist_icon(Path::new(t)).or_else(|| extract_shell_icon(Path::new(t)))
    {
        return Some(img);
    }
    // 3. Fallback: shell system image list index for the `.lnk` omits `SHGFI_LINKOVERLAY`.
    extract_sys_imagelist_icon(lnk_path).or_else(|| extract_shell_icon(lnk_path))
}

fn extract_indexed_icon(path: &Path, icon_idx: i32, extract_px: u32) -> Option<IconRgba> {
    let wide = to_wide(path.to_string_lossy().as_ref());
    let mut large = HICON::default();
    let sizes = extract_px.clamp(16, 128) | (16u32 << 16);
    // SAFETY: `wide` is null-terminated; `large` is an initialized local.
    let hr = unsafe {
        SHDefExtractIconW(
            PCWSTR(wide.as_ptr()),
            icon_idx,
            0,
            Some(&mut large),
            None,
            sizes,
        )
    };
    if hr.is_err() || large.0.is_null() {
        return None;
    }
    let img = hicon_to_rgba(large, spec::ICON_SIZE as u32);
    // SAFETY: `SHDefExtractIconW` transfers ownership of `large` to the caller.
    let _ = unsafe { DestroyIcon(large) };
    img
}

fn extract_sys_imagelist_icon(path: &Path) -> Option<IconRgba> {
    let wide = to_wide(path.to_string_lossy().as_ref());
    let mut info = SHFILEINFOW::default();
    // SAFETY: Queries only the system image list index (no shortcut link overlay applied).
    let res = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX | SHGFI_LARGEICON,
        )
    };
    if res == 0 {
        return None;
    }
    // SAFETY: `SHGetImageList(SHIL_LARGE)` returns a COM interface owned by our smart pointer.
    let il: IImageList = unsafe { SHGetImageList(SHIL_LARGE as i32) }.ok()?;
    // SAFETY: `info.iIcon` is the valid index returned by `SHGetFileInfoW`.
    let hicon = unsafe { il.GetIcon(info.iIcon, ILD_TRANSPARENT.0) }.ok()?;
    if hicon.0.is_null() {
        return None;
    }
    let img = hicon_to_rgba(hicon, spec::ICON_SIZE as u32);
    // SAFETY: `IImageList::GetIcon` returns a newly created icon handle owned by caller.
    let _ = unsafe { DestroyIcon(hicon) };
    img
}

fn extract_window_icon(hwnd: HWND, exe_path: Option<&str>) -> Option<IconRgba> {
    for kind in [ICON_BIG, ICON_SMALL2, ICON_SMALL] {
        let mut raw: usize = 0;
        // SAFETY: `SendMessageTimeoutW` with `SMTO_ABORTIFHUNG` safely reads `WM_GETICON` without
        // blocking forever on hung windows.
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(kind as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                40,
                Some(&mut raw),
            )
        };
        if ok.0 != 0 && raw != 0 {
            let hicon = HICON(raw as *mut core::ffi::c_void);
            if let Some(img) = hicon_to_rgba(hicon, spec::ICON_SIZE as u32) {
                return Some(img);
            }
        }
    }

    for idx in [GCLP_HICON, GCLP_HICONSM] {
        // SAFETY: Read-only class icon pointer query.
        let ptr = unsafe { GetClassLongPtrW(hwnd, idx) };
        if ptr != 0 {
            let hicon = HICON(ptr as *mut core::ffi::c_void);
            if let Some(img) = hicon_to_rgba(hicon, spec::ICON_SIZE as u32) {
                return Some(img);
            }
        }
    }

    exe_path.and_then(|p| extract_shell_icon(Path::new(p)))
}

fn extract_shell_icon(path: &Path) -> Option<IconRgba> {
    let wide = to_wide(path.to_string_lossy().as_ref());
    let mut info = SHFILEINFOW::default();
    // SAFETY: `wide` is null-terminated; `info` is an initialized local matching `cbSize`.
    let res = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    if res == 0 || info.hIcon.0.is_null() {
        return None;
    }
    let img = hicon_to_rgba(info.hIcon, spec::ICON_SIZE as u32);
    // SAFETY: `SHGetFileInfoW` transfers ownership of `info.hIcon` to the caller.
    let _ = unsafe { DestroyIcon(info.hIcon) };
    img
}

fn hicon_to_rgba(hicon: HICON, target_size: u32) -> Option<IconRgba> {
    let (src_w, src_h) = icon_dimensions(hicon).unwrap_or((32, 32));
    let w = src_w.clamp(16, 128);
    let h = src_h.clamp(16, 128);

    // SAFETY: GDI DIB section and DC created here are released before returning.
    unsafe {
        let screen = GetDC(None);
        let hdc = CreateCompatibleDC(Some(screen));
        ReleaseDC(None, screen);
        if hdc.0.is_null() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let dib = match CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) => b,
            Err(_) => {
                let _ = DeleteDC(hdc);
                return None;
            }
        };
        let prev = SelectObject(hdc, dib.into());
        let len = (w * h) as usize;
        let slice = std::slice::from_raw_parts_mut(bits.cast::<u32>(), len);
        slice.fill(0);

        let drawn = DrawIconEx(hdc, 0, 0, hicon, w as i32, h as i32, 0, None, DI_NORMAL).is_ok();
        let mut rgba = Vec::with_capacity(len * 4);
        if drawn {
            let has_alpha = slice.iter().any(|&p| (p >> 24) != 0);
            for &p in slice.iter() {
                let r = ((p >> 16) & 0xff) as u8;
                let g = ((p >> 8) & 0xff) as u8;
                let b = (p & 0xff) as u8;
                let a = if has_alpha {
                    ((p >> 24) & 0xff) as u8
                } else if r != 0 || g != 0 || b != 0 {
                    255
                } else {
                    0
                };
                rgba.extend_from_slice(&[r, g, b, a]);
            }
        }

        SelectObject(hdc, prev);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(hdc);

        if !drawn {
            return None;
        }
        let img = IconRgba {
            width: w,
            height: h,
            pixels: rgba,
        };
        Some(resize_rgba_box(&img, target_size, target_size))
    }
}

fn icon_dimensions(hicon: HICON) -> Option<(u32, u32)> {
    let mut ii = ICONINFO::default();
    // SAFETY: `ii` is an initialized local; any returned bitmaps are deleted below.
    if unsafe { GetIconInfo(hicon, &mut ii) }.is_err() {
        return None;
    }
    let mut size = None;
    let bmp_handle = if !ii.hbmColor.0.is_null() {
        ii.hbmColor
    } else {
        ii.hbmMask
    };
    if !bmp_handle.0.is_null() {
        let mut bm = BITMAP::default();
        // SAFETY: `bmp_handle` is a live HBITMAP returned by `GetIconInfo`.
        if unsafe {
            GetObjectW(
                bmp_handle.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some((&mut bm as *mut BITMAP).cast()),
            )
        } > 0
        {
            let h = if ii.hbmColor.0.is_null() {
                (bm.bmHeight / 2).max(1)
            } else {
                bm.bmHeight.max(1)
            };
            size = Some((bm.bmWidth.max(1) as u32, h as u32));
        }
    }
    // SAFETY: `GetIconInfo` requires the caller to delete both returned bitmap handles.
    unsafe {
        if !ii.hbmColor.0.is_null() {
            let _ = DeleteObject(ii.hbmColor.into());
        }
        if !ii.hbmMask.0.is_null() {
            let _ = DeleteObject(ii.hbmMask.into());
        }
    }
    size
}

fn window_text(hwnd: HWND) -> String {
    // SAFETY: Read-only title length query.
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    // SAFETY: `buf` holds `len + 1` elements matching `GetWindowTextW`.
    let read = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if read <= 0 {
        return String::new();
    }
    OsString::from_wide(&buf[..read as usize])
        .to_string_lossy()
        .to_string()
}

fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: `buf` is a live stack array.
    let read = unsafe { GetClassNameW(hwnd, &mut buf) };
    if read <= 0 {
        return String::new();
    }
    OsString::from_wide(&buf[..read as usize])
        .to_string_lossy()
        .to_string()
}

fn window_pid(hwnd: HWND) -> Option<u32> {
    let mut pid = 0u32;
    // SAFETY: `pid` is an initialized local.
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    (pid != 0).then_some(pid)
}

fn process_image_path(pid: u32) -> Option<String> {
    // SAFETY: Opens the target process strictly with limited read-only query permission.
    let proc = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 520];
    let mut len = buf.len() as u32;
    // SAFETY: `proc` is a valid process handle; `buf`/`len` match API contract.
    let ok = unsafe {
        QueryFullProcessImageNameW(
            proc,
            PROCESS_NAME_WIN32,
            windows_core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .is_ok();
    // SAFETY: Closes the handle returned by `OpenProcess`.
    let _ = unsafe { CloseHandle(proc) };
    if !ok || len == 0 {
        return None;
    }
    Some(
        OsString::from_wide(&buf[..len as usize])
            .to_string_lossy()
            .to_string(),
    )
}

fn read_hkcu_dword(subkey: PCWSTR, value: PCWSTR) -> Option<u32> {
    let mut data = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: Read-only registry DWORD query into initialized local.
    let status = unsafe {
        RegGetValueW(
            HKEY(HKEY_CURRENT_USER.0),
            subkey,
            value,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut data as *mut u32).cast()),
            Some(&mut size),
        )
    };
    (status.0 == 0).then_some(data)
}

fn read_hkcu_binary(subkey: PCWSTR, value: PCWSTR) -> Option<Vec<u8>> {
    let mut size = 0u32;
    // SAFETY: First call queries required buffer size only (null data pointer).
    let st = unsafe {
        RegGetValueW(
            HKEY(HKEY_CURRENT_USER.0),
            subkey,
            value,
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut size),
        )
    };
    if st.0 != 0 || size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    // SAFETY: `buf` has length `size` matching `RegGetValueW`.
    let st = unsafe {
        RegGetValueW(
            HKEY(HKEY_CURRENT_USER.0),
            subkey,
            value,
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if st.0 != 0 {
        return None;
    }
    buf.truncate(size as usize);
    Some(buf)
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
