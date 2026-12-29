//! Pure logic of the Explorer watcher: turning a stock window into a launcher request, and the
//! loop guard. No Windows calls, so it is tested on any host.

use std::{
    ffi::OsString,
    time::{SystemTime, UNIX_EPOCH},
};

/// How long after the launcher started the stock program the watcher leaves stock windows alone.
pub const STOCK_QUIET_MS: u64 = 15_000;

pub fn unix_millis_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Did the launcher start the stock program recently (so a new stock window is its fallback)?
/// `stamp` is the file content (Unix milliseconds), `now` the current time.
pub fn fallback_is_recent(stamp: &str, now: u64) -> bool {
    stamp
        .trim()
        .parse::<u64>()
        .is_ok_and(|then| now.saturating_sub(then) < STOCK_QUIET_MS)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The file system path of a `file:` URL as Explorer reports it (`file:///C:/Users/x`,
/// `file://server/share/dir`), or `None` for anything else (virtual folders, other schemes).
pub fn file_url_to_path(url: &str) -> Option<String> {
    let rest = url.trim().strip_prefix("file:")?;
    if let Some(local) = rest.strip_prefix("///") {
        let path = percent_decode(local).replace('/', "\\");
        // `::{CLSID}` and other shell namespace locations are not file system paths.
        let b = path.as_bytes();
        let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
        return drive.then_some(path);
    }
    let unc = rest.strip_prefix("//")?;
    let path = percent_decode(unc).replace('/', "\\");
    (!path.is_empty() && !path.starts_with(':')).then(|| format!("\\\\{path}"))
}

/// Shell locations Reforge Explorer shows itself, by namespace GUID (upper case, with braces).
const SHELL_LOCATIONS: [&str; 5] = [
    "{20D04FE0-3AEA-1069-A2D8-08002B30309D}", // This PC
    "{F874310E-B6B7-47DC-BC84-B9E6B38F5903}", // Home (Win11 22H2+)
    "{679F85CB-0220-4080-B29B-5540CC05AAB6}", // Quick Access / Home
    "{E88865EA-0E1C-4E20-9AA6-EDCD0212C87C}", // Gallery
    "{645FF040-5081-101B-9F08-00AA002F954E}", // Recycle Bin
];

/// What to open in Reforge for the address of a stock window: a file system path, or
/// `shell:::{GUID}` for one of the shell locations Reforge shows itself. `None` leaves the window
/// to stock Explorer (Control Panel, network, libraries and the like).
pub fn location_from_url(url: &str) -> Option<String> {
    if let Some(path) = file_url_to_path(url) {
        return Some(path);
    }
    let trimmed = url.trim();
    // `Folder2::Self_.Path` returns plain local or UNC paths when `LocationURL` is empty.
    let tb = trimmed.as_bytes();
    if (tb.len() >= 2 && tb[0].is_ascii_alphabetic() && tb[1] == b':')
        || (trimmed.starts_with("\\\\") && trimmed.len() > 2 && !trimmed[2..].starts_with(':'))
    {
        return Some(trimmed.to_string());
    }
    let decoded = percent_decode(trimmed);
    let rest = decoded
        .strip_prefix("file:///")
        .or_else(|| decoded.strip_prefix("shell:"))
        .unwrap_or(&decoded);
    let guid = rest.trim_start_matches(':').to_ascii_uppercase();
    let guid = guid.trim_end_matches('/');
    SHELL_LOCATIONS
        .contains(&guid)
        .then(|| format!("shell:::{guid}"))
}

/// The arguments to give `reforge-launcher explorer ...` for a stock window showing `folder`
/// with `selected` (a full path) focused, if any.
pub fn launcher_args(folder: &str, selected: Option<&str>) -> Vec<OsString> {
    let mut args = vec![OsString::from("explorer")];
    match selected {
        Some(item) if !item.is_empty() => args.push(format!("/select,{item}").into()),
        _ => args.push(folder.into()),
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_urls_become_paths() {
        assert_eq!(
            file_url_to_path("file:///X:/.Development"),
            Some(r"X:\.Development".into())
        );
        assert_eq!(
            file_url_to_path("file:///C:/Users/user/My%20Docs/%C3%A4"),
            Some("C:\\Users\\user\\My Docs\\\u{e4}".into())
        );
        assert_eq!(
            file_url_to_path("file://server/share/dir"),
            Some(r"\\server\share\dir".into())
        );
    }

    #[test]
    fn virtual_folders_and_other_schemes_are_left_to_stock() {
        assert_eq!(
            file_url_to_path("file:///::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"),
            None
        );
        assert_eq!(file_url_to_path("shell:::{26EE0668}"), None);
        assert_eq!(file_url_to_path("https://example.com"), None);
        assert_eq!(file_url_to_path(""), None);
    }

    #[test]
    fn home_this_pc_and_gallery_are_shown_by_reforge_other_locations_are_not() {
        for (url, want) in [
            (
                "file:///::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
                "shell:::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
            ),
            (
                "shell:::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}",
                "shell:::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}",
            ),
            (
                "::{E88865EA-0E1C-4E20-9AA6-EDCD0212C87C}",
                "shell:::{E88865EA-0E1C-4E20-9AA6-EDCD0212C87C}",
            ),
        ] {
            assert_eq!(location_from_url(url).as_deref(), Some(want), "{url}");
        }
        // A plain path (file URL or raw Folder2 path) still works; Control Panel, Network and nonsense do not.
        assert_eq!(location_from_url("file:///X:/a").as_deref(), Some(r"X:\a"));
        assert_eq!(
            location_from_url(r"C:\Users\user").as_deref(),
            Some(r"C:\Users\user")
        );
        assert_eq!(
            location_from_url(r"\\srv\share").as_deref(),
            Some(r"\\srv\share")
        );
        assert_eq!(
            location_from_url("::{679F85CB-0220-4080-B29B-5540CC05AAB6}").as_deref(),
            Some("shell:::{679F85CB-0220-4080-B29B-5540CC05AAB6}")
        );
        assert_eq!(
            location_from_url("file:///::{26EE0668-A00A-44D7-9371-BEB064C98683}"),
            None
        );
        assert_eq!(
            location_from_url("file:///::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}"),
            None
        );
        assert_eq!(location_from_url(""), None);
    }

    #[test]
    fn selection_wins_over_the_folder() {
        assert_eq!(
            launcher_args(r"C:\a", None),
            vec![OsString::from("explorer"), OsString::from(r"C:\a")]
        );
        assert_eq!(
            launcher_args(r"C:\a", Some(r"C:\a\b.txt")),
            vec![
                OsString::from("explorer"),
                OsString::from(r"/select,C:\a\b.txt")
            ]
        );
        assert_eq!(launcher_args(r"C:\a", Some("")).len(), 2);
    }

    #[test]
    fn the_fallback_guard_expires() {
        assert!(fallback_is_recent("1000", 1000 + 14_999));
        assert!(!fallback_is_recent("1000", 1000 + 15_000));
        assert!(!fallback_is_recent("garbage", 5));
        assert!(!fallback_is_recent("", 5));
        // A clock that went backwards counts as recent, never as a panic.
        assert!(fallback_is_recent("9000", 100));
    }
}
