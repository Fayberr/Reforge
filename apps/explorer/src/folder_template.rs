//! Folder templates: stock Explorer picks the columns of a folder from what is in it.
//!
//! Measured on build 26300.10251 (de-DE, 2026-12-20): a folder of pictures shows Name, Datum, Typ,
//! Größe and Markierungen, a folder of music Name, Nr., Titel, Mitwirkende Interpreten and Album,
//! a folder of videos Name, Datum, Typ, Größe and Länge. Folders of documents and mixed folders
//! keep the usual four columns. Windows decides from the folder's `desktop.ini` (`FolderType=`) and
//! otherwise from its files (at least 80 percent of one kind). The 80 percent rule is the commonly
//! documented behaviour; the fixtures used for the measurements (all files of one kind, and a
//! mixed folder with 4 pictures among 20 files) agree with it but do not test the threshold.

// The folder code that uses this is Windows only; the logic is tested on every host.
#![cfg_attr(not(windows), allow(dead_code))]

use reforge_shell::content_spec::ContentKind;

use crate::settings::{ColumnId, SavedColumn};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderTemplate {
    General,
    Pictures,
    Music,
    Videos,
}

impl FolderTemplate {
    /// The folder type's name in the `FolderTypes` registry, `None` for the general one (which
    /// keeps the user's own view).
    pub fn type_name(self) -> Option<&'static str> {
        match self {
            FolderTemplate::General => None,
            FolderTemplate::Pictures => Some("pictures"),
            FolderTemplate::Music => Some("music"),
            FolderTemplate::Videos => Some("videos"),
        }
    }
}

/// Empty and mixed media folders cannot be identified from their file mix alone.
pub fn from_name(dir: &str) -> Option<FolderTemplate> {
    let leaf = dir
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()?;
    match leaf.to_ascii_lowercase().as_str() {
        "pictures" | "bilder" | "screenshots" | "bildschirmfotos" => Some(FolderTemplate::Pictures),
        "music" | "musik" => Some(FolderTemplate::Music),
        "videos" => Some(FolderTemplate::Videos),
        _ => None,
    }
}

/// Share of the files that have to be of one kind.
const THRESHOLD_PERCENT: usize = 80;

/// Look at no more files than this (stock samples a folder too).
pub const SAMPLE: usize = 400;

/// The template named by a `desktop.ini` (`[ViewState]` or `[.ShellClassInfo]`, `FolderType=`).
pub fn from_desktop_ini(text: &str) -> Option<FolderTemplate> {
    for line in text.lines() {
        let line = line.trim();
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("FolderType") {
            continue;
        }
        return match value.trim().to_ascii_lowercase().as_str() {
            "pictures" => Some(FolderTemplate::Pictures),
            "music" => Some(FolderTemplate::Music),
            "videos" => Some(FolderTemplate::Videos),
            "generic" | "documents" | "downloads" => Some(FolderTemplate::General),
            _ => None,
        };
    }
    None
}

/// Decode a `desktop.ini` (they are often UTF-16 with a byte order mark).
pub fn decode_ini(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xff, 0xfe]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes)).into_owned()
}

/// The template that fits files of these kinds (folders are not counted).
pub fn from_kinds(kinds: impl Iterator<Item = ContentKind>) -> FolderTemplate {
    let (mut files, mut pictures, mut music, mut videos) = (0usize, 0usize, 0usize, 0usize);
    for kind in kinds.take(SAMPLE) {
        files += 1;
        match kind {
            ContentKind::Picture => pictures += 1,
            ContentKind::Music => music += 1,
            ContentKind::Video => videos += 1,
            _ => {}
        }
    }
    if files == 0 {
        return FolderTemplate::General;
    }
    let mostly = |n: usize| n * 100 >= files * THRESHOLD_PERCENT;
    if mostly(pictures) {
        FolderTemplate::Pictures
    } else if mostly(music) {
        FolderTemplate::Music
    } else if mostly(videos) {
        FolderTemplate::Videos
    } else {
        FolderTemplate::General
    }
}

/// The columns of a template in stock's order and widths, `None` for the general one (the user's
/// own columns apply there).
pub fn columns(template: FolderTemplate) -> Option<Vec<SavedColumn>> {
    let list: &[(ColumnId, i32)] = match template {
        FolderTemplate::General => return None,
        FolderTemplate::Pictures => &[
            (ColumnId::Name, 136),
            (ColumnId::Date, 160),
            (ColumnId::Type, 120),
            (ColumnId::Size, 80),
            (ColumnId::Tags, 88),
            (ColumnId::Dimensions, 120),
            (ColumnId::Title, 160),
            (ColumnId::Authors, 160),
        ],
        FolderTemplate::Music => &[
            (ColumnId::Name, 136),
            (ColumnId::TrackNumber, 40),
            (ColumnId::Title, 160),
            (ColumnId::Artists, 120),
            (ColumnId::Album, 136),
            (ColumnId::Duration, 120),
            (ColumnId::Authors, 160),
        ],
        FolderTemplate::Videos => &[
            (ColumnId::Name, 136),
            (ColumnId::Date, 160),
            (ColumnId::Type, 120),
            (ColumnId::Size, 80),
            (ColumnId::Duration, 120),
            (ColumnId::Title, 160),
            (ColumnId::Authors, 160),
        ],
    };
    let mut seen: Vec<ColumnId> = list.iter().map(|&(id, _)| id).collect();
    Some(
        list.iter()
            .map(|&(id, width)| SavedColumn {
                id,
                width,
                visible: true,
            })
            .chain(
                ColumnId::ALL
                    .into_iter()
                    .chain(ColumnId::MEDIA)
                    .filter(|id| {
                        if seen.contains(id) {
                            false
                        } else {
                            seen.push(*id);
                            true
                        }
                    })
                    .map(|id| SavedColumn {
                        id,
                        width: id.default_width(),
                        visible: false,
                    }),
            )
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_folders_match_only_the_last_component() {
        use FolderTemplate::*;
        for (dir, template) in [
            (r"C:\Pictures\", Pictures),
            (r"C:\Bilder", Pictures),
            (r"C:\bilder\SCREENSHOTS", Pictures),
            ("Videos", Videos),
            ("Musik", Music),
            ("Music", Music),
        ] {
            assert_eq!(from_name(dir), Some(template));
        }
        for dir in [r"X:\.Development\", "MusicBox", r"C:\Pictures\Other"] {
            assert_eq!(from_name(dir), None);
        }
    }

    #[test]
    fn metadata_is_visible_and_can_be_toggled_without_editing_general_columns() {
        use FolderTemplate::*;
        for (template, expected) in [
            (Pictures, ColumnId::Dimensions),
            (Music, ColumnId::Duration),
            (Videos, ColumnId::Duration),
        ] {
            let mut specs = columns(template).unwrap();
            for id in [expected, ColumnId::Title, ColumnId::Authors] {
                assert!(specs.iter().any(|c| c.visible && c.id == id));
                crate::columns::toggle_column_visibility(&mut specs, id);
                assert!(!specs.iter().any(|c| c.visible && c.id == id));
            }
        }
        assert_eq!(
            crate::settings::default_columns()
                .iter()
                .filter(|c| c.visible)
                .count(),
            4
        );
    }

    fn kinds(list: &[(ContentKind, usize)]) -> impl Iterator<Item = ContentKind> + '_ {
        list.iter()
            .flat_map(|&(kind, n)| std::iter::repeat_n(kind, n))
    }

    #[test]
    fn folders_of_one_kind_get_their_template() {
        assert_eq!(
            from_kinds(kinds(&[(ContentKind::Picture, 8)])),
            FolderTemplate::Pictures
        );
        assert_eq!(
            from_kinds(kinds(&[(ContentKind::Music, 4)])),
            FolderTemplate::Music
        );
        assert_eq!(
            from_kinds(kinds(&[(ContentKind::Video, 3)])),
            FolderTemplate::Videos
        );
    }

    #[test]
    fn mixed_and_document_folders_stay_general() {
        // The Rich fixture: 4 pictures, 1 video, 1 music file among 20 items.
        assert_eq!(
            from_kinds(kinds(&[
                (ContentKind::Picture, 4),
                (ContentKind::Video, 1),
                (ContentKind::Music, 1),
                (ContentKind::Document, 8),
                (ContentKind::Other, 4)
            ])),
            FolderTemplate::General
        );
        assert_eq!(
            from_kinds(kinds(&[(ContentKind::Document, 8)])),
            FolderTemplate::General
        );
        assert_eq!(from_kinds(std::iter::empty()), FolderTemplate::General);
    }

    #[test]
    fn the_threshold_is_eighty_percent() {
        assert_eq!(
            from_kinds(kinds(&[(ContentKind::Picture, 8), (ContentKind::Other, 2)])),
            FolderTemplate::Pictures
        );
        assert_eq!(
            from_kinds(kinds(&[(ContentKind::Picture, 7), (ContentKind::Other, 3)])),
            FolderTemplate::General
        );
    }

    #[test]
    fn desktop_ini_names_the_template() {
        assert_eq!(
            from_desktop_ini("[ViewState]\nMode=\nFolderType=Pictures\n"),
            Some(FolderTemplate::Pictures)
        );
        assert_eq!(
            from_desktop_ini("[.ShellClassInfo]\r\nFoldertype = music"),
            Some(FolderTemplate::Music)
        );
        assert_eq!(
            from_desktop_ini("FolderType=Generic"),
            Some(FolderTemplate::General)
        );
        assert_eq!(from_desktop_ini("[.ShellClassInfo]\nIconFile=x"), None);
    }

    #[test]
    fn utf16_desktop_ini_is_decoded() {
        let text = "[ViewState]\nFolderType=Videos\n";
        let mut bytes = vec![0xff, 0xfe];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(
            from_desktop_ini(&decode_ini(&bytes)),
            Some(FolderTemplate::Videos)
        );
    }

    #[test]
    fn template_columns_follow_the_measured_header_dividers() {
        // Dividers at 159, 319, 439, 519 and 607 px from the list's left edge; Name starts at 23.
        let pics = columns(FolderTemplate::Pictures).unwrap();
        let mut edge = 23;
        let ends: Vec<i32> = pics
            .iter()
            .filter(|c| c.visible)
            .map(|c| {
                edge += c.width;
                edge
            })
            .collect();
        assert_eq!(ends[..5], [159, 319, 439, 519, 607]);
        let music = columns(FolderTemplate::Music).unwrap();
        assert_eq!(music[1].id, ColumnId::TrackNumber);
        assert_eq!(music.iter().take(5).map(|c| c.width).sum::<i32>(), 592);
        assert!(columns(FolderTemplate::General).is_none());
    }
}
