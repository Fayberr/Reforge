//! Shell namespace lookups for the navigation pane: special folder names, icons and Quick Access.

use windows::{
    Win32::{
        Foundation::{HWND, PROPERTYKEY},
        Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree},
            Variant::VariantToBoolean,
        },
        UI::{
            Controls::HIMAGELIST,
            Shell::{
                Common::{ITEMIDLIST, STRRET},
                ILCombine, ILGetSize, IShellFolder, IShellFolder2,
                PropertiesSystem::PSGetPropertyKeyFromName,
                SHBindToObject, SHCONTF_FOLDERS, SHFILEINFOW, SHGDN_FORPARSING, SHGFI_DISPLAYNAME,
                SHGFI_ICON, SHGFI_OVERLAYINDEX, SHGFI_PIDL, SHGFI_SMALLICON, SHGFI_SYSICONINDEX,
                SHGetFileInfoW, SHParseDisplayName, StrRetToBufW,
            },
            WindowsAndMessaging::DestroyIcon,
        },
    },
    core::{GUID, PCWSTR, w},
};

use crate::Icon;

/// One folder entry returned from Quick Access / Home.
#[derive(Clone)]
pub struct ShellNavFolder {
    pub name: String,
    pub path: String,
    pub icon: Option<Icon>,
    pub pinned: bool,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn utf16_to_string(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// Ensure COM apartment is initialized on the calling thread.
fn ensure_com() {
    // SAFETY: plain thread COM init; S_FALSE if already initialized.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

/// Query display name and small system icon for an absolute PIDL.
///
/// # Safety
/// `pidl` must be a valid non-null absolute ITEMIDLIST pointer.
unsafe fn info_for_pidl(pidl: *const ITEMIDLIST) -> (String, Option<Icon>) {
    let mut info = SHFILEINFOW::default();
    let flags = SHGFI_PIDL
        | SHGFI_DISPLAYNAME
        | SHGFI_ICON
        | SHGFI_SYSICONINDEX
        | SHGFI_SMALLICON
        | SHGFI_OVERLAYINDEX;
    // SAFETY: `pidl` is valid per caller contract and `info` has exact struct size.
    let list = unsafe {
        SHGetFileInfoW(
            PCWSTR(pidl as *const u16),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            flags,
        )
    };
    let name = utf16_to_string(&info.szDisplayName);
    let icon = if list != 0 {
        // SAFETY: `hIcon` was created by SHGetFileInfoW and is destroyed once.
        let _ = unsafe { DestroyIcon(info.hIcon) };
        Some(Icon {
            list: HIMAGELIST(list as isize),
            index: info.iIcon & 0x00ff_ffff,
            overlay: (info.iIcon >> 24) & 0xff,
        })
    } else {
        None
    };
    (name, icon)
}

/// Look up the localized display name and small system icon for a shell parsing name
/// (for example `"shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}"`, `"shell:MyComputerFolder"`,
/// or a regular filesystem path).
pub fn shell_item_info(parsing_name: &str) -> Option<(String, Option<Icon>)> {
    ensure_com();
    let w = wide(parsing_name);
    let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    // SAFETY: `w` is NUL-terminated and outlives the call; `pidl` is freed below.
    let hr = unsafe { SHParseDisplayName(PCWSTR(w.as_ptr()), None, &mut pidl, 0, None) };
    if hr.is_err() || pidl.is_null() {
        return None;
    }
    // SAFETY: `pidl` is a valid non-null PIDL returned by SHParseDisplayName.
    let res = unsafe { info_for_pidl(pidl) };
    // SAFETY: `pidl` was allocated by the shell task allocator.
    unsafe { CoTaskMemFree(Some(pidl as *const _)) };
    Some(res)
}

/// Copy an item id list into plain bytes so another thread can use it.
///
/// # Safety
/// `pidl` must be a valid non-null ITEMIDLIST.
unsafe fn pidl_bytes(pidl: *const ITEMIDLIST) -> Vec<u8> {
    // SAFETY: a valid list is `ILGetSize` bytes long, including its terminator.
    let n = unsafe { ILGetSize(Some(pidl)) } as usize;
    // SAFETY: reads exactly the `n` bytes the list occupies.
    unsafe { std::slice::from_raw_parts(pidl as *const u8, n) }.to_vec()
}

/// Name, icon, parsing path and pinned state of one child of `folder`.
///
/// # Safety
/// `parent` and `child` must be valid ITEMIDLISTs and `child` must belong to `folder`.
unsafe fn describe_child(
    folder: &IShellFolder,
    folder2: Option<&IShellFolder2>,
    parent: *const ITEMIDLIST,
    child: *const ITEMIDLIST,
    pkey_pinned: &PROPERTYKEY,
) -> ShellNavFolder {
    // SAFETY: both lists are valid per the caller; the combined list is freed right after use.
    let (name, icon) = unsafe {
        let abs = ILCombine(Some(parent), Some(child));
        if abs.is_null() {
            (String::new(), None)
        } else {
            let res = info_for_pidl(abs);
            CoTaskMemFree(Some(abs as *const _));
            res
        }
    };
    let pinned = folder2
        // SAFETY: `child` is valid and belongs to the folder.
        .and_then(|f2| unsafe { f2.GetDetailsEx(child, pkey_pinned) }.ok())
        // SAFETY: `v` is the variant the shell just returned.
        .and_then(|v| unsafe { VariantToBoolean(&v) }.ok())
        .is_some_and(|b| b.as_bool());
    let mut path = String::new();
    let mut strret = STRRET::default();
    // SAFETY: `child` is valid and belongs to the folder; `strret` and `buf` are local.
    unsafe {
        if folder
            .GetDisplayNameOf(child, SHGDN_FORPARSING, &mut strret)
            .is_ok()
        {
            let mut buf = [0u16; 1024];
            if StrRetToBufW(&mut strret, Some(child), &mut buf).is_ok() {
                path = utf16_to_string(&buf);
            }
        }
    }
    ShellNavFolder {
        name,
        path,
        icon,
        pinned,
    }
}

/// Enumerate folders inside a shell folder (such as Home / Quick Access) along with their
/// `System.Home.IsPinned` state.
///
/// Listing the folder is one sequential walk, but looking up each entry's name, icon and
/// properties is independent work that costs several milliseconds per entry on a cold start, so
/// that part runs on a few threads (each binds the folder itself, the objects are apartment bound).
pub fn enum_shell_folders(parsing_name: &str) -> Vec<ShellNavFolder> {
    ensure_com();
    let w = wide(parsing_name);
    let mut parent_pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    // SAFETY: `w` is NUL-terminated; `parent_pidl` is freed before return.
    let hr = unsafe { SHParseDisplayName(PCWSTR(w.as_ptr()), None, &mut parent_pidl, 0, None) };
    if hr.is_err() || parent_pidl.is_null() {
        return Vec::new();
    }
    let mut pkey_pinned = PROPERTYKEY {
        fmtid: GUID::from_u128(0x446d16b1_8dad_4870_a748_402ea43d788c),
        pid: 2,
    };
    // SAFETY: plain property name lookup.
    let _ = unsafe { PSGetPropertyKeyFromName(w!("System.Home.IsPinned"), &mut pkey_pinned) };
    let mut children: Vec<Vec<u8>> = Vec::new();
    // SAFETY: `parent_pidl` is valid; all COM objects and child PIDLs are released cleanly.
    let parent_bytes = unsafe {
        let parent_bytes = pidl_bytes(parent_pidl);
        let folder: Result<IShellFolder, _> = SHBindToObject(None, parent_pidl, None);
        if let Ok(folder) = folder {
            let mut enum_id = None;
            if folder
                .EnumObjects(HWND::default(), SHCONTF_FOLDERS.0 as u32, &mut enum_id)
                .is_ok()
                && let Some(enum_id) = enum_id
            {
                let mut child_pidl: [*mut ITEMIDLIST; 1] = [std::ptr::null_mut()];
                let mut fetched = 0u32;
                while enum_id.Next(&mut child_pidl, Some(&mut fetched)).is_ok() && fetched == 1 {
                    let cpidl = child_pidl[0];
                    if !cpidl.is_null() {
                        children.push(pidl_bytes(cpidl));
                        CoTaskMemFree(Some(cpidl as *const _));
                    }
                    child_pidl[0] = std::ptr::null_mut();
                    fetched = 0;
                }
            }
        }
        CoTaskMemFree(Some(parent_pidl as *const _));
        parent_bytes
    };
    if children.is_empty() {
        return Vec::new();
    }
    let threads = children.len().clamp(1, 4);
    let per_thread = children.len().div_ceil(threads);
    let parent_bytes = &parent_bytes;
    let pkey_pinned = &pkey_pinned;
    std::thread::scope(|scope| {
        let handles: Vec<_> = children
            .chunks(per_thread)
            .map(|chunk| {
                scope.spawn(move || {
                    ensure_com();
                    let parent = parent_bytes.as_ptr() as *const ITEMIDLIST;
                    // SAFETY: `parent` points at a complete list copied from the shell; the child
                    // lists are complete copies too and belong to this folder.
                    unsafe {
                        let folder: Result<IShellFolder, _> = SHBindToObject(None, parent, None);
                        let Ok(folder) = folder else {
                            return Vec::new();
                        };
                        let folder2: Option<IShellFolder2> =
                            windows::core::Interface::cast(&folder).ok();
                        chunk
                            .iter()
                            .map(|c| {
                                describe_child(
                                    &folder,
                                    folder2.as_ref(),
                                    parent,
                                    c.as_ptr() as *const ITEMIDLIST,
                                    pkey_pinned,
                                )
                            })
                            .collect::<Vec<_>>()
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    })
}
