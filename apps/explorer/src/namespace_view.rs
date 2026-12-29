//! How a shell folder is shown, as Windows reports it: the view mode and the columns.
//!
//! `reforge_win::folder_view` asks a real (hidden) Explorer view of the folder. This turns its
//! answer into our column list and view mode. Pure, so it is tested on any host.

// The folder code that uses this is Windows only; the logic is tested on every host.
#![cfg_attr(not(windows), allow(dead_code))]

use crate::settings::{ColumnId, SavedColumn, ViewMode};

/// A column of the folder's view, in the view's order.
pub struct ViewColumnSpec<'a> {
    pub property: &'a str,
    pub visible: bool,
    /// List view width in pixels at 100 % scale.
    pub width: i32,
}

/// A column the folder brought itself (its header text and alignment).
pub struct FolderColumnSpec<'a> {
    pub property: &'a str,
    pub title: &'a str,
    pub right: bool,
}

/// The pixels between the left edge of the Name column and its text: the icon and its gap. The
/// view reports the width of the column as a list view sees it, we size the text part.
const NAME_INSET: i32 = 24;

/// The standard column a property stands for, `None` for any other.
fn standard(property: &str) -> Option<ColumnId> {
    Some(match property {
        "System.ItemNameDisplay" => ColumnId::Name,
        "System.DateModified" => ColumnId::Modified,
        "System.ItemTypeText" => ColumnId::Type,
        "System.Size" => ColumnId::Size,
        "System.DateCreated" => ColumnId::Created,
        "System.DateAccessed" => ColumnId::Accessed,
        other => ColumnId::MEDIA
            .into_iter()
            .find(|id| id.property() == Some(other))?,
    })
}

/// The folder's columns in the view's order and widths. A column of a standard kind keeps its
/// own drawing and sorting, the others are the folder's (`ColumnId::Shell`). Columns we cannot
/// show (no text for them) are left out. The result starts with Name.
pub fn columns(view: &[ViewColumnSpec], folder: &[FolderColumnSpec]) -> Vec<SavedColumn> {
    let mut out: Vec<SavedColumn> = Vec::new();
    for column in view {
        // What the folder brought itself wins: its Size is in whole kilobytes, say.
        let id = folder
            .iter()
            .find(|f| !f.property.is_empty() && f.property == column.property)
            .map(|f| ColumnId::shell(f.title, f.property, f.right))
            .or_else(|| standard(column.property));
        let Some(id) = id else { continue };
        if out.iter().any(|c| c.id == id) {
            continue;
        }
        let width = if id == ColumnId::Name {
            column.width - NAME_INSET
        } else {
            column.width
        };
        out.push(SavedColumn {
            id,
            width: width.max(crate::settings::MIN_COLUMN_WIDTH),
            visible: column.visible || id == ColumnId::Name,
        });
    }
    if let Some(i) = out.iter().position(|c| c.id == ColumnId::Name)
        && i != 0
    {
        let name = out.remove(i);
        out.insert(0, name);
    }
    out
}

/// The view mode for a `FOLDERVIEWMODE` and icon size.
pub fn mode(folder_view_mode: i32, icon_size: i32) -> ViewMode {
    let icons = |size: i32| match size {
        192.. => ViewMode::ExtraLargeIcons,
        96.. => ViewMode::LargeIcons,
        48.. => ViewMode::MediumIcons,
        _ => ViewMode::SmallIcons,
    };
    match folder_view_mode {
        1 | 5 | 7 => icons(icon_size),
        2 => ViewMode::SmallIcons,
        3 => ViewMode::List,
        6 => ViewMode::Tiles,
        8 => ViewMode::Content,
        _ => ViewMode::Details,
    }
}

/// The view mode for a folder type's `LogicalViewMode` (1 details, 2 tiles, 3 icons, 4 list,
/// 5 content) and `IconSize`, as the `FolderTypes` registry key gives them.
pub fn logical_mode(logical_view_mode: i32, icon_size: i32) -> ViewMode {
    // The logical modes map onto the folder view modes of the same meaning.
    match logical_view_mode {
        2 => mode(6, icon_size),
        3 => mode(1, icon_size),
        4 => mode(3, icon_size),
        5 => mode(8, icon_size),
        _ => mode(4, icon_size),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_types_open_as_the_registry_says() {
        // Pictures and Videos: icons of 96 px. Documents and Music: details.
        assert_eq!(logical_mode(3, 96), ViewMode::LargeIcons);
        assert_eq!(logical_mode(1, 0), ViewMode::Details);
        assert_eq!(logical_mode(2, 48), ViewMode::Tiles);
        assert_eq!(logical_mode(4, 0), ViewMode::List);
    }

    #[test]
    fn modes_follow_the_view_mode_and_icon_size() {
        assert_eq!(mode(4, 16), ViewMode::Details);
        assert_eq!(mode(6, 48), ViewMode::Tiles);
        assert_eq!(mode(1, 96), ViewMode::LargeIcons);
        assert_eq!(mode(1, 256), ViewMode::ExtraLargeIcons);
        assert_eq!(mode(1, 48), ViewMode::MediumIcons);
        assert_eq!(mode(1, 32), ViewMode::SmallIcons);
        assert_eq!(mode(3, 16), ViewMode::List);
        assert_eq!(mode(8, 32), ViewMode::Content);
    }

    #[test]
    fn archive_columns_come_from_the_folder() {
        let view = [
            ("System.ItemNameDisplay", true, 240),
            ("System.ItemTypeText", true, 160),
            ("System.ZipFolder.CompressedSize", true, 128),
            ("System.Size", true, 128),
            ("System.ZipFolder.Method", false, 80),
        ]
        .map(|(property, visible, width)| ViewColumnSpec {
            property,
            visible,
            width,
        });
        let folder = [
            FolderColumnSpec {
                property: "System.ZipFolder.CompressedSize",
                title: "Komprimierte Größe",
                right: true,
            },
            FolderColumnSpec {
                property: "System.ZipFolder.Method",
                title: "Methode",
                right: false,
            },
        ];
        let cols = columns(&view, &folder);
        assert_eq!(cols[0].id, ColumnId::Name);
        assert_eq!(cols[0].width, 216);
        assert_eq!(cols[1].id, ColumnId::Type);
        let compressed = cols[2].id.shell_info().unwrap();
        assert_eq!(compressed.title, "Komprimierte Größe");
        assert!(compressed.right);
        assert_eq!(cols[3].id, ColumnId::Size);
        assert!(!cols[4].visible);
        assert_eq!(cols.len(), 5);
    }

    #[test]
    fn name_comes_first_and_unknown_columns_are_left_out() {
        let view = [
            ("System.Printer.Status", true, 96),
            ("System.ItemNameDisplay", true, 160),
        ]
        .map(|(property, visible, width)| ViewColumnSpec {
            property,
            visible,
            width,
        });
        let cols = columns(&view, &[]);
        assert_eq!(cols.len(), 1);
        assert_eq!(cols[0].id, ColumnId::Name);
    }
}
