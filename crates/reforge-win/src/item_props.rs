//! Property text for the Content and Tiles views, straight from the Windows property system.
//!
//! Explorer decides which properties a Tiles or Content row shows from data Windows keeps: the
//! `TileInfo` association string and the `KindMap` registry list. The text of each property, and
//! its label ("Länge", "Abmessungen"), come from the property system, so they are right in every
//! language and for every file type without Reforge carrying a copy.

use windows::{
    Win32::{
        Foundation::{ERROR_SUCCESS, PROPERTYKEY},
        System::{
            Com::{
                CoTaskMemFree,
                StructuredStorage::{PROPVARIANT, PropVariantClear},
            },
            Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
        },
        UI::Shell::{
            ASSOCF_NONE, ASSOCSTR_TILEINFO, AssocQueryStringW, IShellItem2,
            PropertiesSystem::{
                GPS_DEFAULT, IPropertyDescription, IPropertyStore, PDFF_ALWAYSKB, PDFF_DEFAULT,
                PSFormatForDisplayAlloc, PSGetPropertyDescriptionByName, PSGetPropertyKeyFromName,
            },
            SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY,
        },
    },
    core::{Interface, PCWSTR, PWSTR},
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// Take a task-allocated string the shell returned and free it.
fn take_shell_string(value: PWSTR) -> Option<String> {
    if value.is_null() {
        return None;
    }
    // SAFETY: the shell returned a NUL-terminated string allocated with the COM task allocator;
    // it is copied before it is freed, and never touched afterwards.
    unsafe {
        let text = value.to_string().ok();
        CoTaskMemFree(Some(value.0.cast()));
        text
    }
}

/// One property of a live item as a folder's own details view writes it (`PDFF_ALWAYSKB`: a size
/// is whole kilobytes, "18 KB", as an archive's columns show it). `None` when the item has no value or Windows has no text for
/// it.
pub(crate) fn format_item_property(item: &IShellItem2, key: &PROPERTYKEY) -> Option<String> {
    // SAFETY: the item and key are live; the value is cleared after formatting.
    unsafe {
        let mut value: PROPVARIANT = item.GetProperty(key).ok()?;
        let text = PSFormatForDisplayAlloc(key, &value, PDFF_ALWAYSKB)
            .ok()
            .and_then(take_shell_string);
        let _ = PropVariantClear(&mut value);
        text.filter(|t| !t.trim().is_empty())
    }
}

/// The `TileInfo` property list Windows associates with a file type, for example
/// `prop:System.ItemTypeText;System.Size;System.DateModified`. `extension` includes the dot
/// (".mp4"); `Folder` and other class names work too.
pub fn tile_info(extension: &str) -> Option<String> {
    let assoc = wide(extension);
    let mut buffer = [0u16; 1024];
    let mut chars = buffer.len() as u32;
    // SAFETY: the association string is NUL-terminated and `buffer` holds `chars` UTF-16 units.
    let result = unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_TILEINFO,
            PCWSTR(assoc.as_ptr()),
            PCWSTR::null(),
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut chars,
        )
    };
    if result.is_err() {
        return None;
    }
    // `chars` counts the terminating NUL.
    let end = buffer
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(buffer.len().min(chars as usize));
    let text = String::from_utf16_lossy(&buffer[..end]);
    (!text.is_empty()).then_some(text)
}

/// The small icon of a shell item given by its parsing name (an app in `shell:AppsFolder`, say),
/// as an `HICON` the caller destroys with `destroy_icon`.
pub fn shell_small_icon(parsing_name: &str) -> Option<isize> {
    use windows::Win32::UI::{
        Shell::{
            Common::ITEMIDLIST, SHFILEINFOW, SHGFI_ICON, SHGFI_PIDL, SHGFI_SMALLICON,
            SHGetFileInfoW, SHParseDisplayName,
        },
        WindowsAndMessaging::HICON,
    };
    let name = wide(parsing_name);
    let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    // SAFETY: the name is NUL-terminated; the list is freed below.
    unsafe { SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut pidl, 0, None) }.ok()?;
    if pidl.is_null() {
        return None;
    }
    let mut info = SHFILEINFOW::default();
    // SAFETY: with SHGFI_PIDL the path argument is the item list; `info` has the size passed.
    let result = unsafe {
        let result = SHGetFileInfoW(
            PCWSTR(pidl.cast()),
            Default::default(),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_PIDL | SHGFI_ICON | SHGFI_SMALLICON,
        );
        CoTaskMemFree(Some(pidl.cast_const().cast()));
        result
    };
    (result != 0 && info.hIcon != HICON::default()).then_some(info.hIcon.0 as isize)
}

/// The display name of the program that opens `extension` (".png") by default.
pub fn default_app_name(extension: &str) -> Option<String> {
    let assoc = wide(extension);
    let mut buffer = [0u16; 512];
    let mut chars = buffer.len() as u32;
    // SAFETY: NUL-terminated association and a writable buffer of `chars` units.
    let result = unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            windows::Win32::UI::Shell::ASSOCSTR_FRIENDLYAPPNAME,
            PCWSTR(assoc.as_ptr()),
            PCWSTR::null(),
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut chars,
        )
    };
    result.ok().ok()?;
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..end])).filter(|name| !name.is_empty())
}

/// The kind Windows files an extension under (`document`, `picture`, `video`, `music`, `program`,
/// `link`, ...), from the machine's `KindMap`. `extension` includes the dot.
pub fn kind_of_extension(extension: &str) -> Option<String> {
    let name = wide(extension);
    let mut buffer = [0u16; 128];
    let mut bytes = (buffer.len() * 2) as u32;
    // SAFETY: static key path, NUL-terminated value name and a live buffer of `bytes` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\KindMap").as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..end]);
    (!text.is_empty()).then_some(text)
}

fn property_key(canonical: &str) -> Option<PROPERTYKEY> {
    let name = wide(canonical);
    let mut key = PROPERTYKEY::default();
    // SAFETY: NUL-terminated name and a live out parameter.
    unsafe { PSGetPropertyKeyFromName(PCWSTR(name.as_ptr()), &mut key) }
        .ok()
        .map(|()| key)
}

/// The label the property system gives a property, such as "Länge" for `System.Media.Duration`.
pub fn property_label(canonical: &str) -> Option<String> {
    let name = wide(canonical);
    let mut raw = std::ptr::null_mut();
    // SAFETY: NUL-terminated name, valid IID and output pointer. On success `raw` carries one
    // owned reference that `from_raw` takes over.
    let description = unsafe {
        PSGetPropertyDescriptionByName(PCWSTR(name.as_ptr()), &IPropertyDescription::IID, &mut raw)
            .ok()?;
        if raw.is_null() {
            return None;
        }
        IPropertyDescription::from_raw(raw)
    };
    // SAFETY: the description is live; the display name is shell allocated.
    let label = unsafe { description.GetDisplayName() }.ok()?;
    take_shell_string(label).filter(|l| !l.is_empty())
}

/// Display text of several properties of one item, in the order asked. Properties the item does
/// not have come back as `None`. This can load the file's property handler, so call it from a
/// worker thread with COM initialised.
pub fn property_texts(path: &str, canonical: &[&str]) -> Vec<Option<String>> {
    let none = || vec![None; canonical.len()];
    let path = wide(path);
    // SAFETY: NUL-terminated path; the result is an owned COM reference.
    let item: IShellItem2 =
        match unsafe { SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None) } {
            Ok(item) => item,
            Err(_) => return none(),
        };
    // SAFETY: the item is live.
    let store: IPropertyStore = match unsafe { item.GetPropertyStore(GPS_DEFAULT) } {
        Ok(store) => store,
        Err(_) => return none(),
    };
    canonical
        .iter()
        .map(|name| {
            let key = property_key(name)?;
            // SAFETY: the store and key are live; the value is cleared after formatting.
            unsafe {
                let mut value: PROPVARIANT = store.GetValue(&key).ok()?;
                let text = PSFormatForDisplayAlloc(&key, &value, PDFF_DEFAULT)
                    .ok()
                    .and_then(take_shell_string);
                let _ = PropVariantClear(&mut value);
                text.filter(|t| !t.trim().is_empty())
            }
        })
        .collect()
}

/// The profile folder as the shell displays it: the localized path (`C:\\Benutzer\\user`) and
/// the name the shell gives it (the account's full name), cached.
fn profile_display() -> &'static Option<(String, String)> {
    static PROFILE: std::sync::OnceLock<Option<(String, String)>> = std::sync::OnceLock::new();
    PROFILE.get_or_init(|| {
        let profile = std::env::var("USERPROFILE").ok()?;
        // The profile's own display path is not localized (`C:\\Users\\user`), its children's are
        // (`C:\\Benutzer\\user\\AppData`), so ask for a child and cut it back.
        let child = property_texts(&format!("{profile}\\AppData"), &["System.ItemPathDisplay"])
            .into_iter()
            .next()??;
        let path = child.strip_suffix("\\AppData")?.to_string();
        let wide_path = wide(&profile);
        // SAFETY: NUL-terminated path; the item is an owned COM reference.
        let item: IShellItem2 =
            unsafe { SHCreateItemFromParsingName(PCWSTR(wide_path.as_ptr()), None) }.ok()?;
        // SAFETY: the item is live; the name is shell allocated.
        let name = take_shell_string(unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }.ok()?)?;
        Some((path, name))
    })
}

/// How a search result names the folder it is in, as stock does: `Rich (User Name\\AppData\\...)`,
/// the folder's name and its path as the shell shows it, with the profile folder written as the
/// account's name.
pub fn folder_path_label(path: &str) -> Option<String> {
    let mut texts = property_texts(
        path,
        &[
            "System.ItemFolderNameDisplay",
            "System.ItemFolderPathDisplay",
        ],
    )
    .into_iter();
    let name = texts.next()??;
    let mut folder = texts.next()??;
    if let Some((prefix, display)) = profile_display()
        && folder.len() >= prefix.len()
        && folder[..prefix.len()].eq_ignore_ascii_case(prefix)
        && (folder.len() == prefix.len() || folder.as_bytes()[prefix.len()] == b'\\')
    {
        folder = format!("{display}{}", &folder[prefix.len()..]);
    }
    Some(format!("{name} ({folder})"))
}

/// A 16 px icon of the program Windows opens files like `path` with (the icon stock shows beside
/// "Öffnen" in its context menu), as an `HICON` the caller must destroy with `DestroyIcon`.
pub fn open_app_icon(path: &str) -> Option<isize> {
    use windows::Win32::UI::{
        Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON, SHGetFileInfoW},
        WindowsAndMessaging::HICON,
    };
    let extension = std::path::Path::new(path).extension()?.to_str()?;
    let assoc = wide(&format!(".{extension}"));
    let mut buffer = [0u16; 1024];
    let mut chars = buffer.len() as u32;
    // SAFETY: NUL-terminated association and a writable buffer of `chars` units.
    let found = unsafe {
        AssocQueryStringW(
            windows::Win32::UI::Shell::ASSOCF_NONE,
            windows::Win32::UI::Shell::ASSOCSTR_EXECUTABLE,
            PCWSTR(assoc.as_ptr()),
            PCWSTR::null(),
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut chars,
        )
    };
    found.ok().ok()?;
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let exe = wide(&String::from_utf16_lossy(&buffer[..end]));
    let mut info = SHFILEINFOW::default();
    // SAFETY: NUL-terminated path and a valid out structure of the size passed.
    let result = unsafe {
        SHGetFileInfoW(
            PCWSTR(exe.as_ptr()),
            Default::default(),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_SMALLICON,
        )
    };
    let icon: HICON = info.hIcon;
    (result != 0 && !icon.is_invalid()).then_some(icon.0 as isize)
}

/// Free an icon returned by `open_app_icon`.
pub fn destroy_icon(handle: isize) {
    // SAFETY: the handle came from `open_app_icon` and is destroyed once.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(
            windows::Win32::UI::WindowsAndMessaging::HICON(handle as *mut _),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_documents_use_the_default_tile_info() {
        let info = tile_info(".txt").expect("tile info for .txt");
        assert!(info.starts_with("prop:"), "{info}");
        assert!(info.contains("System.Size"), "{info}");
    }

    #[test]
    fn extensions_have_kinds() {
        assert_eq!(kind_of_extension(".txt").as_deref(), Some("document"));
        assert_eq!(kind_of_extension(".png").as_deref(), Some("picture"));
        assert_eq!(kind_of_extension(".no_such_ext_zz"), None);
    }

    #[test]
    fn labels_come_from_the_property_system() {
        assert!(property_label("System.Media.Duration").is_some());
        assert_eq!(property_label("System.NoSuchPropertyZz"), None);
    }
}
