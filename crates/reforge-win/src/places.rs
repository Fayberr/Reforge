//! Known folders (`shell:<name>`): the list Windows keeps, and a report of how each one resolves.
//!
//! The names come from `IKnownFolderManager`, which reads `FOLDERDESCRIPTIONS` in the registry, so
//! nothing here is retyped. Everything is read only.

use crate::namespace;
use std::sync::atomic::AtomicBool;
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::Shell::{IKnownFolderManager, KNOWNFOLDER_DEFINITION, KnownFolderManager},
    },
    core::{GUID, PWSTR, Result},
};

/// One known folder as Windows describes it.
#[derive(Clone, Debug)]
pub struct KnownFolder {
    pub id: GUID,
    /// The canonical name, the part after `shell:`.
    pub name: String,
}

fn text(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: filled in by the known folder manager as a NUL terminated string.
    unsafe { p.to_string().unwrap_or_default() }
}

/// Every known folder with a canonical name, in the manager's order.
pub fn known_folders() -> Result<Vec<KnownFolder>> {
    let _com = namespace::Apartment::enter()?;
    // SAFETY: the documented manager object, used on this thread only.
    let manager: IKnownFolderManager =
        unsafe { CoCreateInstance(&KnownFolderManager, None, CLSCTX_INPROC_SERVER)? };
    let mut ids = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: out parameters; the array is task allocated and freed below.
    unsafe { manager.GetFolderIds(&mut ids, &mut count)? };
    let mut out = Vec::new();
    for i in 0..count as usize {
        // SAFETY: `ids` holds `count` GUIDs.
        let id = unsafe { *ids.add(i) };
        // SAFETY: valid id; the definition's strings are freed after copying.
        unsafe {
            let Ok(folder) = manager.GetFolder(&id) else {
                continue;
            };
            let mut def = KNOWNFOLDER_DEFINITION::default();
            if folder.GetFolderDefinition(&mut def).is_ok() {
                out.push(KnownFolder {
                    id,
                    name: text(def.pszName),
                });
                for field in [
                    def.pszName,
                    def.pszDescription,
                    def.pszRelativePath,
                    def.pszParsingName,
                    def.pszTooltip,
                    def.pszLocalizedName,
                    def.pszIcon,
                    def.pszSecurity,
                ] {
                    CoTaskMemFree(Some(field.0.cast()));
                }
            }
        }
    }
    // SAFETY: allocated by GetFolderIds with the task allocator.
    unsafe { CoTaskMemFree(Some(ids.cast())) };
    Ok(out)
}

/// One line per known folder: whether `shell:<name>` resolves, binds and lists, and what it is.
/// This is the check that no name Windows knows is left unresolved.
pub fn resolve_report() -> Vec<String> {
    let folders = match known_folders() {
        Ok(f) => f,
        Err(e) => return vec![format!("known folders: {e}")],
    };
    let cancel = AtomicBool::new(false);
    folders
        .iter()
        .map(|f| {
            let name = format!("shell:{}", f.name);
            match namespace::enumerate(&name, &cancel) {
                Ok(l) => format!(
                    "OK   {name}: {} items, {:?}, path {:?}",
                    l.items.len(),
                    l.target.name,
                    l.target.filesystem
                ),
                Err(e) => format!("FAIL {name}: 0x{:08x}", e.code().0 as u32),
            }
        })
        .collect()
}

/// The folder's own background menu, flattened to text lines (submenus indented): what the
/// folder offers on its own, for the diagnostic switch. The menu is never shown or invoked.
pub fn menu_report(location: &str) -> Vec<String> {
    use windows::Win32::UI::{
        Shell::{CMF_NORMAL, IContextMenu},
        WindowsAndMessaging::{
            CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemInfoW, HMENU, MENUITEMINFOW,
            MIIM_ID, MIIM_STRING, MIIM_SUBMENU,
        },
    };
    fn walk(menu: HMENU, depth: usize, out: &mut Vec<String>) {
        // SAFETY: a live menu owned by the caller; the buffer matches the length passed.
        unsafe {
            for pos in 0..GetMenuItemCount(Some(menu)).max(0) as u32 {
                let mut buf = [0u16; 256];
                let mut info = MENUITEMINFOW {
                    cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                    fMask: MIIM_STRING | MIIM_ID | MIIM_SUBMENU,
                    dwTypeData: windows::core::PWSTR(buf.as_mut_ptr()),
                    cch: 255,
                    ..Default::default()
                };
                if GetMenuItemInfoW(menu, pos, true, &mut info).is_err() {
                    continue;
                }
                let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
                out.push(format!(
                    "{}{} (id {})",
                    "    ".repeat(depth + 1),
                    String::from_utf16_lossy(&buf[..end]),
                    info.wID
                ));
                if !info.hSubMenu.is_invalid() {
                    walk(info.hSubMenu, depth + 1, out);
                }
            }
        }
    }
    let mut out = vec![format!("{location}:")];
    let Ok(_com) = namespace::Apartment::enter() else {
        return out;
    };
    let menu: Result<IContextMenu> = namespace::context_menu(HWND::default(), location, &[]);
    match menu {
        Err(e) => out.push(format!(
            "    no background menu: 0x{:08x}",
            e.code().0 as u32
        )),
        Ok(menu) => {
            // SAFETY: a temporary popup menu we own, destroyed below; the menu object is live.
            unsafe {
                let Ok(popup) = CreatePopupMenu() else {
                    return out;
                };
                let hr = menu.QueryContextMenu(popup, 0, 1, 0x7fff, CMF_NORMAL);
                if hr.is_ok() {
                    walk(popup, 0, &mut out);
                } else {
                    out.push(format!("    query failed 0x{:08x}", hr.0 as u32));
                }
                let _ = DestroyMenu(popup);
            }
        }
    }
    out
}

/// What the folder's own "Neu" menu offers (Libraries: "Bibliothek"): the labels, in order.
/// Empty when the folder has no such menu, which is when stock keeps "Neu" dimmed.
pub fn new_entries(location: &str) -> Vec<String> {
    new_menu_walk(location, None).0
}

/// Run the entry called `label` of the folder's own "Neu" menu.
pub fn invoke_new(owner: HWND, location: &str, label: &str) -> Result<()> {
    new_menu_walk(location, Some((owner, label))).1
}

fn plain(label: &str) -> String {
    label.replace('&', "")
}

fn new_menu_walk(location: &str, invoke: Option<(HWND, &str)>) -> (Vec<String>, Result<()>) {
    use windows::Win32::UI::{
        Shell::{CMF_NORMAL, CMINVOKECOMMANDINFO, IContextMenu, IContextMenu2},
        WindowsAndMessaging::{
            CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemInfoW, MENUITEMINFOW,
            MIIM_ID, MIIM_STRING, MIIM_SUBMENU, SW_SHOWNORMAL, WM_INITMENUPOPUP,
        },
    };
    let fail = |e: windows::core::Error| (Vec::new(), Err(e));
    let Ok(_com) = namespace::Apartment::enter() else {
        return (Vec::new(), Err(windows::Win32::Foundation::E_FAIL.into()));
    };
    let owner = invoke.map_or(HWND::default(), |(o, _)| o);
    let menu: IContextMenu = match namespace::context_menu(owner, location, &[]) {
        Ok(m) => m,
        Err(e) => return fail(e),
    };
    // SAFETY: a temporary popup we own and destroy; every buffer matches the length passed; the
    // menu object is live on this thread and only asked for its own submenu.
    unsafe {
        let popup = match CreatePopupMenu() {
            Ok(p) => p,
            Err(e) => return fail(e),
        };
        let result = (|| {
            let hr = menu.QueryContextMenu(popup, 0, 1, 0x7fff, CMF_NORMAL);
            hr.ok()?;
            let mut labels = Vec::new();
            let mut ids = Vec::new();
            for pos in 0..GetMenuItemCount(Some(popup)).max(0) as u32 {
                let mut buf = [0u16; 256];
                let mut info = MENUITEMINFOW {
                    cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                    fMask: MIIM_STRING | MIIM_ID | MIIM_SUBMENU,
                    dwTypeData: windows::core::PWSTR(buf.as_mut_ptr()),
                    cch: 255,
                    ..Default::default()
                };
                if GetMenuItemInfoW(popup, pos, true, &mut info).is_err()
                    || info.hSubMenu.is_invalid()
                {
                    continue;
                }
                // The folder's own New menu is the one submenu whose items are New entries; the
                // shell fills it when it is about to open.
                if let Ok(menu2) = windows::core::Interface::cast::<IContextMenu2>(&menu) {
                    let _ = menu2.HandleMenuMsg(
                        WM_INITMENUPOPUP,
                        windows::Win32::Foundation::WPARAM(info.hSubMenu.0 as usize),
                        windows::Win32::Foundation::LPARAM(pos as isize),
                    );
                }
                // The folder's own New menu is the submenu whose command's verb is "New".
                let mut verb = [0u8; 64];
                let is_new = menu
                    .GetCommandString(
                        info.wID.saturating_sub(1) as usize,
                        windows::Win32::UI::Shell::GCS_VERBA,
                        None,
                        windows::core::PSTR(verb.as_mut_ptr()),
                        verb.len() as u32,
                    )
                    .is_ok()
                    && verb.starts_with(b"New\0");
                if !is_new {
                    continue;
                }
                for sub in 0..GetMenuItemCount(Some(info.hSubMenu)).max(0) as u32 {
                    let mut text = [0u16; 256];
                    let mut item = MENUITEMINFOW {
                        cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                        fMask: MIIM_STRING | MIIM_ID,
                        dwTypeData: windows::core::PWSTR(text.as_mut_ptr()),
                        cch: 255,
                        ..Default::default()
                    };
                    if GetMenuItemInfoW(info.hSubMenu, sub, true, &mut item).is_err() {
                        continue;
                    }
                    let end = text.iter().position(|&c| c == 0).unwrap_or(0);
                    let label = plain(&String::from_utf16_lossy(&text[..end]));
                    if !label.is_empty() {
                        labels.push(label);
                        ids.push(item.wID);
                    }
                }
                break;
            }
            let outcome = match invoke {
                Some((_, wanted)) => {
                    let id = labels
                        .iter()
                        .position(|l| l == wanted)
                        .map(|i| ids[i])
                        .ok_or_else(|| {
                            windows::core::Error::from(windows::Win32::Foundation::E_FAIL)
                        })?;
                    menu.InvokeCommand(&CMINVOKECOMMANDINFO {
                        cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                        hwnd: owner,
                        // The command offset as the verb, the documented MAKEINTRESOURCE form.
                        lpVerb: windows::core::PCSTR((id - 1) as usize as *const u8),
                        nShow: SW_SHOWNORMAL.0,
                        ..Default::default()
                    })
                }
                None => Ok(()),
            };
            Ok::<_, windows::core::Error>((labels, outcome))
        })();
        let _ = DestroyMenu(popup);
        match result {
            Ok((labels, outcome)) => (labels, outcome),
            Err(e) => fail(e),
        }
    }
}
