//! Which properties a Tiles or Content row shows, and where.
//!
//! Measured on Windows 11 build 26300.10251 (de-DE, dark, 96 DPI), 2026-12-19, by capturing stock
//! Explorer's Content view and search results for one file of each kind. The property lists for
//! Tiles come from Windows' own `TileInfo` association string (see `reforge_win::item_props`);
//! the Content view's per-kind slots are not stored in the registry, so they are recorded here.
//!
//! Everything in this module is portable so the table is unit tested on the Linux host.

/// The pseudo property name of the folder label; the property service computes it.
pub const FOLDER_LABEL: &str = "Reforge.FolderLabel";

/// A property a row can show.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Prop {
    /// `System.ItemTypeText`, the shell's name for the kind of item ("Textdokument").
    TypeText,
    /// `System.DateModified`.
    Modified,
    /// `System.Size`.
    Size,
    /// The folder an item is in, written as stock writes it in search results: "Rich (User
    /// Name\...\Rich)" (see `reforge_win::item_props::folder_path_label`).
    FolderPath,
    /// Any other property, by canonical name.
    Named(String),
}

impl Prop {
    pub const DURATION: &'static str = "System.Media.Duration";
    pub const DIMENSIONS: &'static str = "System.Image.Dimensions";
    pub const FRAME_HEIGHT: &'static str = "System.Video.FrameHeight";
    pub const FRAME_WIDTH: &'static str = "System.Video.FrameWidth";

    pub fn named(canonical: &str) -> Prop {
        Prop::Named(canonical.to_string())
    }

    /// Canonical name of the property.
    pub fn canonical(&self) -> &str {
        match self {
            Prop::TypeText => "System.ItemTypeText",
            Prop::Modified => "System.DateModified",
            Prop::Size => "System.Size",
            Prop::FolderPath => FOLDER_LABEL,
            Prop::Named(name) => name,
        }
    }

    fn from_canonical(name: &str) -> Prop {
        match name {
            "System.ItemTypeText" => Prop::TypeText,
            "System.DateModified" => Prop::Modified,
            "System.Size" => Prop::Size,
            FOLDER_LABEL => Prop::FolderPath,
            other => Prop::Named(other.to_string()),
        }
    }
}

/// Parse a property list string such as `prop:~System.ItemNameDisplay;*System.Image.Dimensions`.
/// The `~`, `*` and `-` prefixes only change how Windows labels a property and are dropped.
pub fn parse_prop_list(list: &str) -> Vec<Prop> {
    let list = list.trim();
    let list = list.strip_prefix("prop:").unwrap_or(list);
    list.split(';')
        .map(|item| item.trim().trim_start_matches(['~', '*', '-']))
        .filter(|name| !name.is_empty())
        .map(Prop::from_canonical)
        .collect()
}

/// The lines a Tiles row shows under the file name, from the file type's `TileInfo` list: the
/// properties in list order, empty ones skipped, at most `max` lines. A list of just
/// `System.Title` (folders, archives) is what stock uses to show the name alone.
pub fn tile_props(tile_info: &str) -> Vec<Prop> {
    parse_prop_list(tile_info)
}

/// How a row's content layout is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ContentKind {
    /// Folders and archives (zip, 7z and the like behave as folders in the shell).
    Folder,
    Document,
    Picture,
    Video,
    Music,
    /// Programs, shortcuts, and anything without a kind.
    Other,
}

impl ContentKind {
    /// From a `KindMap` entry (`document`, `picture;...`), whether the item is a folder or an
    /// archive.
    pub fn classify(kind_map: Option<&str>, is_folder_like: bool) -> ContentKind {
        if is_folder_like {
            return ContentKind::Folder;
        }
        match kind_map.and_then(|k| k.split(';').next()) {
            Some("document") => ContentKind::Document,
            Some("picture") => ContentKind::Picture,
            Some("video") => ContentKind::Video,
            Some("music") => ContentKind::Music,
            _ => ContentKind::Other,
        }
    }
}

/// The slots of one Content row. A property that has no value leaves its slot empty and the other
/// slots keep their lines (a picture's size sits on the second line of its right column).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContentSpec {
    /// Line under the file name, shown with its label ("Länge: 00:00:01"), or without one for the
    /// folder path in search results.
    pub subtitle: Option<Prop>,
    /// Two lines in the middle column.
    pub middle: [Option<Prop>; 2],
    /// Two lines in the right column.
    pub right: [Option<Prop>; 2],
}

impl ContentSpec {
    /// Slots for browsing a folder.
    pub fn browse(kind: ContentKind) -> ContentSpec {
        use Prop::*;
        let named = Prop::named;
        match kind {
            ContentKind::Folder => ContentSpec {
                right: [Some(Modified), None],
                ..ContentSpec::default()
            },
            ContentKind::Document => ContentSpec {
                right: [Some(Modified), Some(Size)],
                ..ContentSpec::default()
            },
            ContentKind::Picture => ContentSpec {
                middle: [Some(TypeText), Some(named(Prop::DIMENSIONS))],
                right: [None, Some(Size)],
                ..ContentSpec::default()
            },
            ContentKind::Video => ContentSpec {
                subtitle: Some(named(Prop::DURATION)),
                middle: [
                    Some(named(Prop::FRAME_HEIGHT)),
                    Some(named(Prop::FRAME_WIDTH)),
                ],
                right: [Some(Modified), Some(Size)],
            },
            ContentKind::Music => ContentSpec {
                right: [Some(named(Prop::DURATION)), Some(Size)],
                ..ContentSpec::default()
            },
            ContentKind::Other => ContentSpec {
                subtitle: Some(TypeText),
                right: [Some(Modified), Some(Size)],
                ..ContentSpec::default()
            },
        }
    }

    /// Slots for a search result: the folder path under the name, and type and date on the right.
    pub fn search(kind: ContentKind) -> ContentSpec {
        let middle = match kind {
            ContentKind::Picture => [Some(Prop::named(Prop::DIMENSIONS)), None],
            ContentKind::Video => [Some(Prop::named(Prop::DURATION)), None],
            _ => [None, None],
        };
        ContentSpec {
            subtitle: Some(Prop::FolderPath),
            middle,
            right: [Some(Prop::TypeText), Some(Prop::Modified)],
        }
    }
}

/// Horizontal placement of the Content columns, in pixels from the left edge of the list, for a
/// list `width` pixels wide (scroll bar excluded). Measured from stock at client widths 884 to
/// 1984 with the 268 px navigation pane: the right column sits at
/// `max(0.6 * width + 44, width - 297)` and stops moving at 704, and the middle column is at 404
/// when it fits; it is dropped when there is less than about 100 px for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentColumns {
    pub middle_x: i32,
    pub right_x: i32,
    /// Width available to the middle column, or 0 when it is hidden.
    pub middle_w: i32,
}

pub const CONTENT_MIDDLE_X: i32 = 404;
const MIN_MIDDLE_W: i32 = 100;

pub fn content_columns(width: i32) -> ContentColumns {
    // 0.6 * width + 43.8, floored like the measurements.
    let proportional = width * 3 / 5 + 44;
    let right_x = proportional.max(width - 297).min(704);
    let middle_w = right_x - CONTENT_MIDDLE_X - 4;
    ContentColumns {
        middle_x: CONTENT_MIDDLE_X,
        right_x,
        middle_w: if middle_w >= MIN_MIDDLE_W {
            middle_w
        } else {
            0
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_lists_parse_without_label_prefixes() {
        assert_eq!(
            parse_prop_list("prop:~System.ItemNameDisplay;*System.Image.Dimensions;System.Size"),
            vec![
                Prop::named("System.ItemNameDisplay"),
                Prop::named(Prop::DIMENSIONS),
                Prop::Size
            ]
        );
        assert_eq!(
            tile_props("prop:System.Media.Duration;System.Size"),
            vec![Prop::named(Prop::DURATION), Prop::Size]
        );
        assert_eq!(
            tile_props("prop:System.Title"),
            vec![Prop::named("System.Title")]
        );
    }

    #[test]
    fn kinds_come_from_the_kind_map() {
        assert_eq!(
            ContentKind::classify(Some("document"), false),
            ContentKind::Document
        );
        assert_eq!(
            ContentKind::classify(Some("picture"), false),
            ContentKind::Picture
        );
        assert_eq!(
            ContentKind::classify(Some("music;playlist"), false),
            ContentKind::Music
        );
        assert_eq!(
            ContentKind::classify(Some("program"), false),
            ContentKind::Other
        );
        assert_eq!(
            ContentKind::classify(Some("link"), false),
            ContentKind::Other
        );
        assert_eq!(ContentKind::classify(None, false), ContentKind::Other);
        assert_eq!(
            ContentKind::classify(Some("document"), true),
            ContentKind::Folder
        );
    }

    #[test]
    fn browse_slots_match_the_stock_captures() {
        // Pictures: type and dimensions in the middle, only the size on the second right line.
        let picture = ContentSpec::browse(ContentKind::Picture);
        assert_eq!(picture.middle[0], Some(Prop::TypeText));
        assert_eq!(picture.right, [None, Some(Prop::Size)]);
        // Videos: the length sits under the name.
        let video = ContentSpec::browse(ContentKind::Video);
        assert_eq!(video.subtitle, Some(Prop::named(Prop::DURATION)));
        // Documents and folders never show the type; programs and shortcuts do.
        assert_eq!(ContentSpec::browse(ContentKind::Document).subtitle, None);
        assert_eq!(
            ContentSpec::browse(ContentKind::Folder).right,
            [Some(Prop::Modified), None]
        );
        assert_eq!(
            ContentSpec::browse(ContentKind::Other).subtitle,
            Some(Prop::TypeText)
        );
    }

    #[test]
    fn search_rows_show_path_then_type_and_date() {
        let spec = ContentSpec::search(ContentKind::Document);
        assert_eq!(spec.subtitle, Some(Prop::FolderPath));
        assert_eq!(spec.right, [Some(Prop::TypeText), Some(Prop::Modified)]);
        assert_eq!(
            ContentSpec::search(ContentKind::Picture).middle[0],
            Some(Prop::named(Prop::DIMENSIONS))
        );
        assert_eq!(ContentSpec::search(ContentKind::Music).middle, [None, None]);
    }

    #[test]
    fn column_positions_follow_the_stock_measurements() {
        // Client widths 884..1984 minus the 268 px navigation pane (stock, 100 percent).
        let right_for = |client: i32| content_columns(client - 268).right_x + 268;
        assert_eq!(right_for(884), 681);
        assert_eq!(right_for(984), 741);
        assert_eq!(right_for(1084), 801);
        assert_eq!(right_for(1164), 867);
        assert_eq!(right_for(1244), 947);
        assert_eq!(right_for(1284), 972);
        assert_eq!(right_for(1984), 972);
        // The middle column is dropped when the right one comes too close.
        assert_eq!(content_columns(984 - 268).middle_w, 0);
        assert!(content_columns(1244 - 268).middle_w > 200);
    }
}
