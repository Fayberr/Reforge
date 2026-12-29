//! Whether the folder shown has something to browse into, which decides if stock draws a chevron
//! behind the last crumb of the address bar.
//!
//! Measured on stock (Windows 11 build 26300, 2026-12-25): the chevron is there when the folder
//! holds a sub folder or an archive that Explorer opens like a folder. `IsFolder` of the shell
//! (`SFGAO_FOLDER`) is true for these extensions and false for the rest of a probe of 40 others
//! (jar, apk, docx, iso, vhdx, msix, lzma, lz4 ...): 7z bz2 cab cpio gz nupkg rar tar tbz2 tgz txz
//! xz zip zst. A folder with only plain files has no chevron.

use reforge_shell::Listing;

/// Extensions (lower case) of the archives that open like a folder.
const ARCHIVE_EXTS: [&str; 14] = [
    "7z", "bz2", "cab", "cpio", "gz", "nupkg", "rar", "tar", "tbz2", "tgz", "txz", "xz", "zip",
    "zst",
];

/// Whether a file name (UTF-16) ends in an archive extension that opens like a folder.
pub fn is_browsable_archive(name: &[u16]) -> bool {
    let Some(dot) = name.iter().rposition(|&c| c == u16::from(b'.')) else {
        return false;
    };
    let ext = &name[dot + 1..];
    if ext.is_empty() || ext.len() > 5 {
        return false;
    }
    ARCHIVE_EXTS.iter().any(|a| {
        a.len() == ext.len()
            && a.bytes()
                .zip(ext)
                .all(|(x, &y)| y < 128 && (y as u8).to_ascii_lowercase() == x)
    })
}

/// A sub folder or an archive among the entries of the listing.
pub fn listing_has_browsable(listing: &Listing) -> bool {
    (0..listing.len())
        .any(|i| listing.entry(i).is_dir() || is_browsable_archive(listing.name_utf16(i)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn archives_open_like_folders_and_other_files_do_not() {
        for n in ["datei.7z", "A.ZIP", "x.tar", "x.tbz2", "a.b.nupkg"] {
            assert!(is_browsable_archive(&w(n)), "{n}");
        }
        for n in [
            "datei.jar",
            "datei.iso",
            "zip",
            "datei.",
            "datei.docx",
            "a.zipx",
        ] {
            assert!(!is_browsable_archive(&w(n)), "{n}");
        }
    }
}
