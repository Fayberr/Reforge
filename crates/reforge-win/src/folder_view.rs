//! What Windows shows a folder as, asked of Windows: the view mode and icon size it opens with
//! and the columns it shows, read from a real (hidden) Explorer view of the folder.
//!
//! The defaults of a namespace folder are not in one table: Network, Printers and the Applications
//! folder ask for Tiles in code, a ZIP archive has columns of its own, libraries come from a folder
//! type. `IExplorerBrowser` runs the same logic stock Explorer does, so its answers are stock's.
//! Nothing is saved (`EBO_NOPERSISTVIEWSTATE`) and the view is destroyed right after it is read.

use crate::namespace::{Apartment, resolve};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, PROPERTYKEY, RECT},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::{
            Shell::{
                CM_COLUMNINFO, CM_ENUM_ALL, CM_ENUM_VISIBLE, CM_MASK_DEFAULTWIDTH, CM_MASK_NAME,
                CM_MASK_STATE, CM_MASK_WIDTH, Common::ITEMIDLIST, EBO_NAVIGATEONCE, EBO_NOBORDER,
                EBO_NOPERSISTVIEWSTATE, ExplorerBrowser, FOLDERSETTINGS, FVM_AUTO, IColumnManager,
                IExplorerBrowser, IExplorerBrowserEvents, IExplorerBrowserEvents_Impl,
                IFolderView2, IShellFolder2, IShellView,
                PropertiesSystem::PSGetNameFromPropertyKey,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{Interface, PCWSTR, Ref, Result, implement},
};

/// One column of a folder's view.
#[derive(Clone, Debug)]
pub struct ViewColumn {
    /// The canonical property name ("System.ItemNameDisplay"), empty when the column has none.
    pub property: String,
    pub title: String,
    pub visible: bool,
    /// Width in pixels at 100 % scale.
    pub width: i32,
    pub default_width: i32,
}

/// The view Windows opens a folder in.
#[derive(Clone, Debug)]
pub struct FolderViewInfo {
    /// `FOLDERVIEWMODE`: 1 icons, 2 small icons, 3 list, 4 details, 6 tiles, 8 content, ...
    pub mode: i32,
    /// Icon size in pixels (48 for tiles, 96 for large icons).
    pub icon_size: i32,
    pub columns: Vec<ViewColumn>,
    /// What the folder's own "Neu" menu offers; empty when it has none ("Neu" stays dimmed).
    pub new_entries: Vec<String>,
    pub millis: f64,
}

#[implement(IExplorerBrowserEvents, Agile = false)]
struct Events {
    state: Arc<AtomicU8>,
}

#[allow(non_snake_case)]
impl IExplorerBrowserEvents_Impl for Events_Impl {
    fn OnNavigationPending(&self, _: *const ITEMIDLIST) -> Result<()> {
        Ok(())
    }
    fn OnViewCreated(&self, _: Ref<IShellView>) -> Result<()> {
        Ok(())
    }
    fn OnNavigationComplete(&self, _: *const ITEMIDLIST) -> Result<()> {
        self.state.store(1, Ordering::Release);
        Ok(())
    }
    fn OnNavigationFailed(&self, _: *const ITEMIDLIST) -> Result<()> {
        self.state.store(2, Ordering::Release);
        Ok(())
    }
}

fn text(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn property_name(key: &PROPERTYKEY) -> String {
    // SAFETY: valid key; the returned string is task allocated and freed after copying.
    unsafe {
        match PSGetNameFromPropertyKey(key) {
            Ok(p) if !p.is_null() => {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0.cast()));
                s
            }
            _ => String::new(),
        }
    }
}

/// Open `location` in a hidden Explorer view and read its mode, icon size and columns.
/// Waits at most `limit`. Call it from a worker thread: it pumps messages for its own window.
pub fn read(location: &str, limit: Duration) -> Result<FolderViewInfo> {
    let start = Instant::now();
    let _com = Apartment::enter()?;
    let id = resolve(location)?;
    // SAFETY: a plain hidden window of the predefined STATIC class owned by this thread; it is
    // destroyed below on every path.
    let host = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            windows::core::w!("STATIC"),
            PCWSTR::null(),
            WS_POPUP,
            -32000,
            -32000,
            1280,
            800,
            None,
            None,
            None,
            None,
        )?
    };
    let result = read_in(host, &id, limit, start);
    // SAFETY: the window was created on this thread above.
    let _ = unsafe { DestroyWindow(host) };
    result
}

fn read_in(
    host: HWND,
    id: &crate::item_id::ItemId,
    limit: Duration,
    start: Instant,
) -> Result<FolderViewInfo> {
    // SAFETY: standard in-process COM object, used on this thread only.
    let browser: IExplorerBrowser =
        unsafe { CoCreateInstance(&ExplorerBrowser, None, CLSCTX_INPROC_SERVER)? };
    let state = Arc::new(AtomicU8::new(0));
    let events: IExplorerBrowserEvents = Events {
        state: state.clone(),
    }
    .into();
    let rect = RECT {
        left: 0,
        top: 0,
        right: 1280,
        bottom: 800,
    };
    let settings = FOLDERSETTINGS {
        ViewMode: FVM_AUTO.0 as u32,
        fFlags: 0,
    };
    // SAFETY: the browser, host window and events stay alive until Destroy below.
    unsafe {
        browser.Initialize(host, &rect, Some(&settings))?;
        browser.SetOptions(EBO_NAVIGATEONCE | EBO_NOBORDER | EBO_NOPERSISTVIEWSTATE)?;
        let cookie = browser.Advise(&events)?;
        let outcome = (|| {
            browser.BrowseToIDList(id.as_ptr(), 0)?;
            let mut msg = MSG::default();
            while state.load(Ordering::Acquire) == 0 {
                if start.elapsed() > limit {
                    return Err(windows::Win32::Foundation::E_ABORT.into());
                }
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            if state.load(Ordering::Acquire) == 2 {
                return Err(windows::Win32::Foundation::E_FAIL.into());
            }
            let view: IFolderView2 = browser.GetCurrentView()?;
            describe(&view, start)
        })();
        let _ = browser.Unadvise(cookie);
        let _ = browser.Destroy();
        outcome
    }
}

/// SAFETY contract: `view` is the live view of the browser on this thread.
unsafe fn describe(view: &IFolderView2, start: Instant) -> Result<FolderViewInfo> {
    let (mut mode, mut size) = (Default::default(), 0);
    // SAFETY: valid out parameters.
    unsafe { view.GetViewModeAndIconSize(&mut mode, &mut size)? };
    let mut columns = Vec::new();
    if let Ok(manager) = view.cast::<IColumnManager>() {
        // SAFETY: the keys array has exactly the count the manager reported.
        unsafe {
            let count = manager.GetColumnCount(CM_ENUM_ALL)? as usize;
            let mut keys = vec![PROPERTYKEY::default(); count];
            manager.GetColumns(CM_ENUM_ALL, &mut keys)?;
            let visible = manager.GetColumnCount(CM_ENUM_VISIBLE)? as usize;
            let mut shown = vec![PROPERTYKEY::default(); visible];
            manager.GetColumns(CM_ENUM_VISIBLE, &mut shown)?;
            // The visible ones come first and in their order.
            let order = shown.iter().chain(
                keys.iter()
                    .filter(|k| !shown.iter().any(|s| s.fmtid == k.fmtid && s.pid == k.pid)),
            );
            for (n, key) in order.enumerate() {
                let mut info = CM_COLUMNINFO {
                    cbSize: std::mem::size_of::<CM_COLUMNINFO>() as u32,
                    dwMask: (CM_MASK_WIDTH | CM_MASK_DEFAULTWIDTH | CM_MASK_NAME | CM_MASK_STATE).0
                        as u32,
                    ..Default::default()
                };
                if manager.GetColumnInfo(key, &mut info).is_err() {
                    continue;
                }
                columns.push(ViewColumn {
                    property: property_name(key),
                    title: text(&info.wszName),
                    visible: n < visible,
                    width: info.uWidth as i32,
                    default_width: info.uDefaultWidth as i32,
                });
            }
        }
    }
    Ok(FolderViewInfo {
        mode: mode.0,
        icon_size: size,
        columns,
        new_entries: Vec::new(),
        millis: start.elapsed().as_secs_f64() * 1000.0,
    })
}

/// `read`, remembered for the rest of the process: a folder's default view does not change
/// between two visits.
pub fn read_cached(location: &str) -> Result<FolderViewInfo> {
    static CACHE: std::sync::Mutex<Vec<(String, FolderViewInfo)>> =
        std::sync::Mutex::new(Vec::new());
    let key = location.trim().to_ascii_lowercase();
    if let Some((_, info)) = CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(k, _)| *k == key)
    {
        return Ok(info.clone());
    }
    let mut info = read(location, Duration::from_secs(8))?;
    info.new_entries = crate::places::new_entries(location);
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((key, info.clone()));
    Ok(info)
}

/// A readable report of `location`'s view, for the diagnostic switch.
pub fn report(location: &str) -> String {
    match read(location, Duration::from_secs(10)) {
        Err(e) => format!("{location}: FAIL 0x{:08x}", e.code().0 as u32),
        Ok(info) => {
            let mut out = format!(
                "{location}: mode {} icon {} ({:.0} ms) tile info {:?}\n",
                info.mode,
                info.icon_size,
                info.millis,
                tile_info(location)
            );
            for c in &info.columns {
                out += &format!(
                    "    {} {:<28} {:<24} width {:>4} (default {})\n",
                    if c.visible { "*" } else { " " },
                    c.property,
                    c.title,
                    c.width,
                    c.default_width
                );
            }
            out
        }
    }
}

/// One column of a shell folder, as the folder itself describes it.
#[derive(Clone, Debug)]
pub struct FolderColumn {
    /// The folder's column number (`IShellFolder2::GetDetailsOf`).
    pub index: u32,
    /// The canonical property name ("System.ZipFolder.Ratio"), empty when it has none.
    pub property: String,
    pub title: String,
    /// The header asks for right aligned text (`LVCFMT_RIGHT`).
    pub right: bool,
    /// The folder shows the column unless told otherwise (`SHCOLSTATE_ONBYDEFAULT`).
    pub on_by_default: bool,
}

/// The columns a folder offers, in its own order. At most 24, so an odd folder stays cheap.
pub fn folder_columns(folder: &IShellFolder2) -> Vec<FolderColumn> {
    use windows::Win32::UI::Shell::{Common::SHELLDETAILS, StrRetToBufW};
    let mut out = Vec::new();
    for index in 0..24u32 {
        let mut details = SHELLDETAILS::default();
        // SAFETY: a null item asks for the header; `details` is a valid out structure.
        if unsafe { folder.GetDetailsOf(std::ptr::null(), index, &mut details) }.is_err() {
            break;
        }
        let mut buffer = [0u16; 260];
        // The structure is packed: work on an aligned copy of the STRRET.
        // SAFETY: the STRRET came from GetDetailsOf and is converted (and freed) once.
        let title = unsafe {
            let mut string = std::ptr::addr_of!(details.str).read_unaligned();
            if StrRetToBufW(&mut string, None, &mut buffer).is_err() {
                continue;
            }
            text(&buffer)
        };
        let mut key = PROPERTYKEY::default();
        // SAFETY: valid out parameters.
        let (property, state) = unsafe {
            let property = match folder.MapColumnToSCID(index, &mut key) {
                Ok(()) => property_name(&key),
                Err(_) => String::new(),
            };
            (
                property,
                folder.GetDefaultColumnState(index).map_or(0, |s| s.0),
            )
        };
        // SAFETY: reads a field of the packed structure without assuming alignment.
        let fmt = unsafe { std::ptr::addr_of!(details.fmt).read_unaligned() };
        out.push(FolderColumn {
            index,
            property,
            title,
            right: fmt == 1,
            on_by_default: state & 0x10 != 0,
        });
    }
    out
}

/// The tile lines the folder asks for (`System.PropList.TileInfo`) for its first item, e.g.
/// "prop:System.ItemNameDisplay;System.ItemTypeText". `None` when the folder does not say.
pub fn tile_info(location: &str) -> Option<String> {
    use windows::Win32::{
        Foundation::HWND,
        Storage::EnhancedStorage::PKEY_PropList_TileInfo,
        UI::Shell::{
            IShellFolder, IShellItem2, SHBindToObject, SHCONTF_FOLDERS, SHCONTF_NONFOLDERS,
            SHCreateItemFromIDList,
        },
    };
    let _com = Apartment::enter().ok()?;
    let id = resolve(location).ok()?;
    // SAFETY: a validated absolute ID; all COM objects stay on this thread; the PIDLs are freed.
    unsafe {
        let folder: IShellFolder = SHBindToObject(None, id.as_ptr(), None).ok()?;
        let mut enumerator = None;
        folder
            .EnumObjects(
                HWND::default(),
                (SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0) as u32,
                &mut enumerator,
            )
            .ok()
            .ok()?;
        let enumerator = enumerator?;
        let mut raw = [std::ptr::null_mut()];
        let mut fetched = 0;
        let _ = enumerator.Next(&mut raw, Some(&mut fetched));
        if fetched == 0 {
            return None;
        }
        let child = raw[0];
        let combined = windows::Win32::UI::Shell::ILCombine(Some(id.as_ptr()), Some(child));
        CoTaskMemFree(Some(child.cast()));
        if combined.is_null() {
            return None;
        }
        let item: Result<IShellItem2> = SHCreateItemFromIDList(combined);
        CoTaskMemFree(Some(combined.cast()));
        let p = item.ok()?.GetString(&PKEY_PropList_TileInfo).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s
    }
}
