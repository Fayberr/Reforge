//! Classic shell context menus, including installed extension handlers and owner-drawn submenus.
//! All objects remain on the UI's OLE STA. No application state borrow crosses a shell call.
use crate::ops::{Pidl, item};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{Interface, PCSTR, Result},
};

thread_local! { static ACTIVE: RefCell<Vec<IContextMenu>> = const { RefCell::new(Vec::new()) }; }
struct ActiveMenu;
impl ActiveMenu {
    fn push(menu: &IContextMenu) -> Self {
        ACTIVE.with(|a| a.borrow_mut().push(menu.clone()));
        Self
    }
}
impl Drop for ActiveMenu {
    fn drop(&mut self) {
        ACTIVE.with(|a| {
            a.borrow_mut().pop();
        });
    }
}
struct Popup(HMENU);
impl Drop for Popup {
    fn drop(&mut self) {
        // SAFETY: owns the root HMENU; Windows destroys attached submenus recursively.
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

/// Commands requiring this window's editor or refresh, rather than a shell view site.
#[derive(Debug, PartialEq, Eq)]
pub enum MenuAction {
    Cancelled,
    Invoked,
    Rename,
    NewFolder,
    Paste,
    Refresh,
}

fn build(owner: HWND, paths: &[PathBuf], current_dir: &Path) -> Result<IContextMenu> {
    let folder_item = item(current_dir)?;
    // SAFETY: folder is a live shell item; returned folder owns its COM reference.
    let folder: IShellFolder = unsafe { folder_item.BindToHandler(None, &BHID_SFObject)? };
    if paths.is_empty() {
        // SAFETY: creates the real folder background menu, not the folder item's own menu.
        return unsafe { folder.CreateViewObject(owner) };
    }
    let ids = paths
        .iter()
        .map(|p| Pidl::parse(p))
        .collect::<Result<Vec<_>>>()?;
    // Only children of this folder may be passed to GetUIObjectOf.
    for path in paths {
        if path.parent().map(|p| p.as_os_str()) != Some(current_dir.as_os_str()) {
            // Compare canonical paths too, tolerating the UI's trailing slash and case aliases.
            if path.parent().and_then(|p| p.canonicalize().ok()) != current_dir.canonicalize().ok()
            {
                return Err(windows::Win32::Foundation::E_INVALIDARG.into());
            }
        }
    }
    // SAFETY: ids contain absolute PIDLs. Last child IDs stay inside their live allocations;
    // every item was validated as a direct child of folder above.
    unsafe {
        let children: Vec<_> = ids.iter().map(|p| ILFindLastID(p.0).cast_const()).collect();
        folder.GetUIObjectOf(owner, &children, None)
    }
}

fn popup(menu: &IContextMenu, extended: bool) -> Result<(Popup, usize)> {
    // SAFETY: create and populate an owned HMENU. ID range is reserved for shell commands.
    unsafe {
        let popup = Popup(CreatePopupMenu()?);
        let flags = CMF_NORMAL | CMF_CANRENAME | if extended { CMF_EXTENDEDVERBS } else { 0 };
        menu.QueryContextMenu(popup.0, 0, 1, 0x7fff, flags).ok()?;
        let count = GetMenuItemCount(Some(popup.0));
        if count < 0 {
            return Err(windows::core::Error::from_thread());
        }
        Ok((popup, count as usize))
    }
}

/// Build and count the real menu without displaying it or invoking a command.
pub fn context_menu_item_count(
    owner: HWND,
    paths: &[PathBuf],
    current_dir: &Path,
) -> Result<usize> {
    let menu = build(owner, paths, current_dir)?;
    let _active = ActiveMenu::push(&menu);
    Ok(popup(&menu, false)?.1)
}

pub fn show_context_menu(
    owner: HWND,
    paths: &[PathBuf],
    current_dir: &Path,
    screen_pos: POINT,
) -> Result<MenuAction> {
    let menu = build(owner, paths, current_dir)?;
    show_menu(owner, menu, screen_pos, false)
}

/// Build and count a namespace menu without displaying or invoking it.
pub fn namespace_menu_item_count(owner: HWND, folder: &str, ids: &[String]) -> Result<usize> {
    let menu = reforge_win::namespace::context_menu(owner, folder, ids)?;
    Ok(popup(&menu, false)?.1)
}

/// Namespace children keep their item IDs, including virtual ZIP entries and Recycle Bin verbs.
pub fn show_namespace_menu(
    owner: HWND,
    folder: &str,
    ids: &[String],
    point: POINT,
) -> Result<MenuAction> {
    show_menu(
        owner,
        reforge_win::namespace::context_menu(owner, folder, ids)?,
        point,
        true,
    )
}

/// Invoke the canonical `verb` (`pintohome`, `pintostartscreen`, ...) on items of `current_dir`
/// without showing a menu. The verb has to exist in the items' own menu.
pub fn invoke_verb(owner: HWND, paths: &[PathBuf], current_dir: &Path, verb: &str) -> Result<()> {
    let menu = build(owner, paths, current_dir)?;
    let _active = ActiveMenu::push(&menu);
    // The menu has to be populated before a verb can be invoked by name.
    let (_popup, _) = popup(&menu, false)?;
    let verb =
        std::ffi::CString::new(verb).map_err(|_| windows::Win32::Foundation::E_INVALIDARG)?;
    let invoke = CMINVOKECOMMANDINFO {
        cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
        hwnd: owner,
        lpVerb: PCSTR(verb.as_ptr().cast()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the verb string outlives the synchronous call; the menu object is the one the
    // verb was queried from.
    unsafe { menu.InvokeCommand(&invoke) }
}

/// One row of the classic menu of an item: its canonical verb, the shell's own text (language
/// and BitLocker state included) and whether it is enabled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerbRow {
    pub verb: String,
    pub label: String,
    pub enabled: bool,
}

/// The classic menu of one item by absolute path (a drive root has no parent folder in the file
/// system, so `build` cannot be used): the shell folder that holds the item makes the menu.
fn build_absolute(owner: HWND, path: &Path) -> Result<IContextMenu> {
    let id = Pidl::parse(path)?;
    let mut child: *mut windows::Win32::UI::Shell::Common::ITEMIDLIST = std::ptr::null_mut();
    // SAFETY: `id` owns the absolute list for the whole function; `child` points into it and is
    // only used while `id` lives.
    unsafe {
        let folder: IShellFolder = SHBindToParent(id.0, Some(&mut child))?;
        folder.GetUIObjectOf(owner, &[child.cast_const()], None)
    }
}

/// The rows of the classic menu of an item with their verbs, without showing or invoking anything.
pub fn item_verb_rows(owner: HWND, path: &Path) -> Result<Vec<VerbRow>> {
    let menu = build_absolute(owner, path)?;
    let _active = ActiveMenu::push(&menu);
    let (popup, count) = popup(&menu, false)?;
    let mut rows = Vec::new();
    for index in 0..count {
        let mut text = [0u16; 256];
        let mut info = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_ID | MIIM_STRING | MIIM_STATE | MIIM_FTYPE,
            dwTypeData: windows::core::PWSTR(text.as_mut_ptr()),
            cch: text.len() as u32 - 1,
            ..Default::default()
        };
        // SAFETY: `info` and `text` are live and the buffer length matches `cch`.
        if unsafe { GetMenuItemInfoW(popup.0, index as u32, true, &mut info) }.is_err()
            || info.fType.0 & MFT_SEPARATOR.0 != 0
            || info.wID == 0
        {
            continue;
        }
        let mut verb = [0u8; 128];
        // SAFETY: writable buffer length matches cchMax. GCS_VERBA requests a canonical verb.
        let got = unsafe {
            menu.GetCommandString(
                (info.wID - 1) as usize,
                GCS_VERBA,
                None,
                windows::core::PSTR(verb.as_mut_ptr()),
                verb.len() as u32,
            )
        }
        .is_ok();
        let end = verb.iter().position(|&b| b == 0).unwrap_or(verb.len());
        if !got || end == 0 {
            continue;
        }
        let len = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        rows.push(VerbRow {
            verb: String::from_utf8_lossy(&verb[..end]).into_owned(),
            label: String::from_utf16_lossy(&text[..len]),
            enabled: info.fState.0 & (MFS_DISABLED.0 | MFS_GRAYED.0) == 0,
        });
    }
    Ok(rows)
}

/// Invoke the canonical `verb` of an item given by absolute path (a drive root, say).
pub fn invoke_item_verb(owner: HWND, path: &Path, verb: &str) -> Result<()> {
    let menu = build_absolute(owner, path)?;
    let _active = ActiveMenu::push(&menu);
    let (_popup, _) = popup(&menu, false)?;
    let verb =
        std::ffi::CString::new(verb).map_err(|_| windows::Win32::Foundation::E_INVALIDARG)?;
    let invoke = CMINVOKECOMMANDINFO {
        cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
        hwnd: owner,
        lpVerb: PCSTR(verb.as_ptr().cast()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the verb string outlives the synchronous call; the menu object is the one the
    // verb was queried from.
    unsafe { menu.InvokeCommand(&invoke) }
}

/// Invoke the canonical `verb` ("extract" for "Alle extrahieren") on namespace items without
/// showing a menu. The verb has to exist in the items' own menu.
pub fn invoke_namespace_verb(owner: HWND, folder: &str, ids: &[String], verb: &str) -> Result<()> {
    let menu = reforge_win::namespace::context_menu(owner, folder, ids)?;
    let _active = ActiveMenu::push(&menu);
    // The menu has to be populated before a verb can be invoked by name.
    let (_popup, _) = popup(&menu, false)?;
    let verb =
        std::ffi::CString::new(verb).map_err(|_| windows::Win32::Foundation::E_INVALIDARG)?;
    let invoke = CMINVOKECOMMANDINFO {
        cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
        hwnd: owner,
        lpVerb: PCSTR(verb.as_ptr().cast()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the verb string outlives the synchronous call; the menu object is the one the
    // verb was queried from.
    unsafe { menu.InvokeCommand(&invoke) }
}

fn show_menu(
    owner: HWND,
    menu: IContextMenu,
    screen_pos: POINT,
    namespace: bool,
) -> Result<MenuAction> {
    let _active = ActiveMenu::push(&menu);
    // SAFETY: GetKeyState has no preconditions and is read on the UI thread.
    let extended = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0 };
    let (popup, _) = popup(&menu, extended)?;
    // SAFETY: owner is the caller's window; HMENU and COM objects outlive the modal menu loop.
    let command = unsafe {
        TrackPopupMenuEx(
            popup.0,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
            screen_pos.x,
            screen_pos.y,
            owner,
            None,
        )
    }
    .0 as u32;
    if command == 0 {
        return Ok(MenuAction::Cancelled);
    }
    let offset = command - 1;
    let mut verb = [0u8; 128];
    // SAFETY: writable buffer length matches cchMax. GCS_VERBA requests a canonical ASCII verb.
    let got_verb = unsafe {
        menu.GetCommandString(
            offset as usize,
            GCS_VERBA,
            None,
            windows::core::PSTR(verb.as_mut_ptr()),
            verb.len() as u32,
        )
    }
    .is_ok();
    if got_verb {
        let end = verb.iter().position(|&b| b == 0).unwrap_or(verb.len());
        match &verb[..end] {
            b"rename" => return Ok(MenuAction::Rename),
            _ if namespace => {}
            b"NewFolder" | b"newfolder" => return Ok(MenuAction::NewFolder),
            b"paste" => return Ok(MenuAction::Paste),
            b"refresh" => return Ok(MenuAction::Refresh),
            _ => {}
        }
    }
    let invoke = CMINVOKECOMMANDINFO {
        cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
        hwnd: owner,
        lpVerb: PCSTR(offset as usize as *const u8),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: numeric command offset is MAKEINTRESOURCE-style, not a dereferenced pointer;
    // Windows resolves it in this same menu object. invoke lives through the synchronous call.
    unsafe {
        menu.InvokeCommand(&invoke)?;
    }
    Ok(MenuAction::Invoked)
}

/// Call before the window procedure's normal dispatch while a shell menu is active.
pub fn forward_menu_message(msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    if !matches!(
        msg,
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
    ) {
        return None;
    }
    if matches!(msg, WM_DRAWITEM | WM_MEASUREITEM) && wparam.0 != 0 {
        return None;
    }
    let menu = ACTIVE.with(|a| a.borrow().last().cloned())?;
    // SAFETY: messages and their pointer parameters are forwarded unchanged, synchronously, to
    // the active COM menu. Clone above releases the RefCell borrow before shell reentrancy.
    unsafe {
        if let Ok(menu3) = menu.cast::<IContextMenu3>() {
            let mut result = LRESULT(0);
            if menu3
                .HandleMenuMsg2(msg, wparam, lparam, Some(&mut result))
                .is_ok()
            {
                return Some(result);
            }
        } else if msg != WM_MENUCHAR
            && let Ok(menu2) = menu.cast::<IContextMenu2>()
            && menu2.HandleMenuMsg(msg, wparam, lparam).is_ok()
        {
            return Some(LRESULT(0));
        }
    }
    None
}
