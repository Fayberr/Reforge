//! The drives shown in "This PC": names, kinds and sizes as Windows reports them.

use windows::{
    Win32::{
        Storage::FileSystem::{
            FILE_ATTRIBUTE_NORMAL, GetDiskFreeSpaceExW, GetLogicalDrives, GetVolumeInformationW,
        },
        UI::Shell::{SHFILEINFOW, SHGFI_DISPLAYNAME, SHGFI_TYPENAME, SHGetFileInfoW},
    },
    core::PCWSTR,
};

/// One drive.
#[derive(Clone, Debug)]
pub struct Drive {
    /// "C:\".
    pub root: String,
    /// What Explorer calls it, for example "Lokaler Datenträger (C:)".
    pub name: String,
    /// The shell's kind of item, for example "Lokaler Datenträger".
    pub kind: String,
    pub total: Option<u64>,
    pub free: Option<u64>,
    /// "NTFS", "FAT32", "exFAT", ... empty when Windows does not say (no medium).
    pub file_system: String,
}

fn utf16_to_string(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// All drives that currently exist, in letter order.
pub fn drives() -> Vec<Drive> {
    // SAFETY: GetLogicalDrives has no arguments and no preconditions.
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
        let mut info = SHFILEINFOW::default();
        // SAFETY: `wide` is NUL terminated, `info` is a valid out structure of the size passed.
        unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                FILE_ATTRIBUTE_NORMAL,
                Some(&mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_DISPLAYNAME | SHGFI_TYPENAME,
            );
        }
        let (mut total, mut free) = (0u64, 0u64);
        // SAFETY: both out pointers are valid for the duration of the call.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(wide.as_ptr()),
                None,
                Some(&mut total),
                Some(&mut free),
            )
            .is_ok()
        };
        let mut fs = [0u16; 32];
        // SAFETY: `wide` is NUL terminated and `fs` is a writable buffer of the length given.
        let fs_ok = unsafe {
            GetVolumeInformationW(PCWSTR(wide.as_ptr()), None, None, None, None, Some(&mut fs))
                .is_ok()
        };
        out.push(Drive {
            file_system: if fs_ok {
                utf16_to_string(&fs)
            } else {
                String::new()
            },
            name: utf16_to_string(&info.szDisplayName),
            kind: utf16_to_string(&info.szTypeName),
            total: ok.then_some(total),
            free: ok.then_some(free),
            root,
        });
    }
    out
}

/// The name Explorer shows for a path: a drive's label, a known folder's localized name, or the
/// plain file name.
pub fn display_name(path: &str) -> String {
    let path_arg = if path.encode_utf16().count() >= 248 {
        crate::namespace_path::extended_path(path)
    } else {
        path.to_string()
    };
    let wide: Vec<u16> = path_arg.encode_utf16().chain(std::iter::once(0)).collect();
    let mut info = SHFILEINFOW::default();
    // SAFETY: `wide` is NUL terminated, `info` is a valid out structure of the size passed.
    unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_DISPLAYNAME,
        );
    }
    let n = utf16_to_string(&info.szDisplayName);
    if n.is_empty() {
        path.trim_end_matches('\\')
            .rsplit('\\')
            .next()
            .unwrap_or(path)
            .to_string()
    } else {
        n
    }
}

/// The localized name of the "This PC" folder, for example "Dieser PC".
pub fn this_pc_name() -> String {
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_ComputerFolder, SHGFI_PIDL, SHGetKnownFolderIDList},
    };
    // SAFETY: the item id list returned by the shell is read once and freed with CoTaskMemFree;
    // `info` is a valid out structure of the size passed.
    unsafe {
        let Ok(pidl) = SHGetKnownFolderIDList(&FOLDERID_ComputerFolder, 0, None) else {
            return "This PC".to_string();
        };
        let mut info = SHFILEINFOW::default();
        SHGetFileInfoW(
            PCWSTR(pidl as *const u16),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_DISPLAYNAME | SHGFI_PIDL,
        );
        CoTaskMemFree(Some(pidl as *const _));
        let n = utf16_to_string(&info.szDisplayName);
        if n.is_empty() {
            "This PC".to_string()
        } else {
            n
        }
    }
}
