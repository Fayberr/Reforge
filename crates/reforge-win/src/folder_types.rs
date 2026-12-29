//! The view a folder type opens in, from the `FolderTypes` registry key Windows keeps.
//!
//! A folder of pictures opens as large icons, one of documents as a list with details: each type
//! has a `TopViews` entry with `LogicalViewMode` (1 details, 2 tiles, 3 icons, 4 list, 5 content)
//! and `IconSize`. Read only; the type ids are the shell's own constants.

use windows::{
    Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW},
        UI::Shell::{
            FOLDERTYPEID_Documents, FOLDERTYPEID_Downloads, FOLDERTYPEID_Generic,
            FOLDERTYPEID_Music, FOLDERTYPEID_Pictures, FOLDERTYPEID_Videos,
        },
    },
    core::{GUID, PCWSTR},
};

/// What a folder type opens as: `LogicalViewMode` and `IconSize` (0 when the type has none).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TopView {
    pub logical_view_mode: i32,
    pub icon_size: i32,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn dword(key: &str, name: &str) -> Option<i32> {
    let mut value = 0u32;
    let mut bytes = 4u32;
    let (key, name) = (wide(key), wide(name));
    // SAFETY: NUL terminated names and a live 4 byte buffer for a DWORD value.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(std::ptr::addr_of_mut!(value).cast()),
            Some(&mut bytes),
        )
    };
    (status == ERROR_SUCCESS).then_some(value as i32)
}

/// The shell's id of a folder type by the name `desktop.ini` uses (`FolderType=Pictures`).
pub fn type_id(name: &str) -> Option<GUID> {
    Some(match name.to_ascii_lowercase().as_str() {
        "pictures" => FOLDERTYPEID_Pictures,
        "music" => FOLDERTYPEID_Music,
        "videos" => FOLDERTYPEID_Videos,
        "documents" => FOLDERTYPEID_Documents,
        "downloads" => FOLDERTYPEID_Downloads,
        "generic" => FOLDERTYPEID_Generic,
        _ => return None,
    })
}

/// The top view of the folder type called `name` ("Pictures", "Videos", ...).
pub fn top_view(name: &str) -> Option<TopView> {
    let id = type_id(name)?;
    let key = format!(
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\FolderTypes\{{{id:?}}}\TopViews\{{00000000-0000-0000-0000-000000000000}}"
    );
    Some(TopView {
        logical_view_mode: dword(&key, "LogicalViewMode")?,
        icon_size: dword(&key, "IconSize").unwrap_or(0),
    })
}
