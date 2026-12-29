//! Fast modern Windows 11 compact dark Fluent context menus.
//!
//! Right-clicking a file, folder, background, tab, or navigation pane row builds the menu purely
//! in memory (zero synchronous COM / shell-extension loading). Choosing "Weitere Optionen anzeigen"
//! (or holding Shift while right-clicking) opens the full classic shell
//! `IContextMenu` with all third-party extensions.

use std::path::{Path, PathBuf};

use crate::{
    flyout_menu::{MenuEntry, MenuSpec, QuickAction},
    menu_icons::{CtxIcon, MenuIcon},
    settings::{ColumnId, ViewMode},
};

// Command IDs shared across item, background, tab, nav, and "Neu" menus.
pub const ID_OPEN: usize = 1;
pub const ID_OPEN_NEW_TAB: usize = 2;
pub const ID_OPEN_NEW_WINDOW: usize = 3;
pub const ID_OPEN_WITH: usize = 4;
pub const ID_EXTRACT_ALL: usize = 5;
pub const ID_COPY_PATH: usize = 6;
pub const ID_PROPERTIES: usize = 7;
pub const ID_SHOW_MORE: usize = 8;
pub const ID_OPEN_FILE_LOCATION: usize = 9;

pub const ID_CUT: usize = 10;
pub const ID_COPY: usize = 11;
pub const ID_PASTE: usize = 12;
pub const ID_RENAME: usize = 13;
pub const ID_DELETE: usize = 14;
pub const ID_SET_WALLPAPER: usize = 15;

pub const ID_REFRESH: usize = 20;
pub const ID_OPEN_TERMINAL: usize = 21;
pub const ID_EMPTY_RECYCLE_BIN: usize = 22;

/// First command id of the rows of the New menu, which the shell lists (`NewRow`).
pub const ID_NEW_ITEM_BASE: usize = 1000;
/// First command id of dynamic "Öffnen mit" handler rows (`OpenWithRow`).
pub const ID_OPEN_WITH_APP_BASE: usize = 2000;

pub const ID_SORT_SUB: usize = 40;
pub const ID_SORT_NAME: usize = 41;
pub const ID_SORT_MODIFIED: usize = 42;
pub const ID_SORT_TYPE: usize = 43;
pub const ID_SORT_SIZE: usize = 44;
pub const ID_SORT_ASC: usize = 45;
pub const ID_SORT_DESC: usize = 46;
pub const ID_GROUP_SUB: usize = 47;

pub const ID_VIEW_SUB: usize = 50;
pub const ID_VIEW_BASE: usize = 60;
pub const ID_NEW_SUB: usize = 70;

pub const ID_TAB_DUPLICATE: usize = 80;
pub const ID_TAB_CLOSE: usize = 82;
pub const ID_TAB_CLOSE_OTHERS: usize = 83;
pub const ID_TAB_CLOSE_RIGHT: usize = 84;
pub const ID_GROUP_BASE: usize = 90;

// Rows of stock's context menus.
pub const ID_SHARE: usize = 100;
pub const ID_UNDO: usize = 101;
pub const ID_CUSTOMIZE: usize = 102;
pub const ID_APP_EXTENSIONS: usize = 103;
pub const ID_COMPRESS_SUB: usize = 104;
pub const ID_PIN_HOME: usize = 105;
pub const ID_UNPIN_HOME: usize = 200;
/// "Microsoft Store durchsuchen" in the "Öffnen mit" submenu.
pub const ID_OPEN_WITH_STORE: usize = 201;
pub const ID_PIN_START: usize = 106;
pub const ID_COMPRESS_ZIP: usize = 107;
pub const ID_COMPRESS_7Z: usize = 108;
pub const ID_COMPRESS_TAR: usize = 109;
pub const ID_OPEN_WITH_OTHER: usize = 110;
/// The first row of a drive's own commands (Formatieren, BitLocker ...), see `DriveRow`.
pub const ID_DRIVE_ROW_BASE: usize = 3000;
/// "Netzwerkadresse hinzufügen" in the background menu of "Dieser PC".
pub const ID_ADD_NETWORK: usize = 111;
/// "Weitere Optionen" under "Komprimieren in": Windows' own archive dialog.
pub const ID_COMPRESS_MORE: usize = 112;
/// Group header context menu commands (expand/collapse single or all groups).
pub const ID_GROUP_TOGGLE: usize = 113;
pub const ID_GROUP_EXPAND_ALL: usize = 114;
pub const ID_GROUP_COLLAPSE_ALL: usize = 115;
/// The sort and group commands of "Dieser PC" (`this_pc_sort`) are offset by this much.
pub const ID_PC_SORT_BASE: usize = 5000;

const VIEW_MENU_ITEMS: [(ViewMode, &str, char); 8] = [
    (ViewMode::ExtraLargeIcons, "Extra große Symbole", '\u{E7F4}'),
    (ViewMode::LargeIcons, "Große Symbole", '\u{E91B}'),
    (ViewMode::MediumIcons, "Mittelgroße Symbole", '\u{E8B9}'),
    (ViewMode::SmallIcons, "Kleine Symbole", '\u{E80A}'),
    (ViewMode::List, "Liste", '\u{E8FD}'),
    (ViewMode::Details, "Details", '\u{EA37}'),
    (ViewMode::Tiles, "Kacheln", '\u{ECA5}'),
    (ViewMode::Content, "Inhalt", '\u{E90B}'),
];

/// Context for a menu opened by right-clicking a group header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupHeaderContext {
    pub gidx: usize,
    pub collapsed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ItemMenuContext {
    pub count: usize,
    pub single_is_dir: bool,
    pub single_is_reparse: bool,
    pub single_is_zip: bool,
    pub single_is_lnk: bool,
    /// The shortcut points at a folder, so its menu offers the folder rows.
    pub lnk_opens_folder: bool,
    pub single_is_exe: bool,
    pub single_is_image: bool,
    /// With several items selected: the one that was clicked is a picture.
    pub focus_is_image: bool,
    /// A folder is among the selected items (stock then offers no "Freigabe").
    pub selection_has_dir: bool,
    /// Icon of the program that opens the file (an `HICON` owned by the caller), for "Öffnen".
    pub open_icon: Option<isize>,
    /// Live registered handlers for the dynamic "Öffnen mit" submenu.
    pub open_with_apps: Vec<OpenWithRow>,
    /// The Store's icon for its "Öffnen mit" row (an `HICON` owned by the caller).
    pub store_icon: Option<isize>,
    pub read_only: bool,
    pub can_copy: bool,
    pub can_cut: bool,
    pub can_rename: bool,
    pub can_delete: bool,
    pub has_paths: bool,
    pub has_properties: bool,
    /// The item is a drive of "Dieser PC": stock's drive menu (no cut, share, delete, compress).
    pub single_is_drive: bool,
    /// Files are on the clipboard, so the drive menu's "Einfügen" is enabled.
    pub can_paste: bool,
    /// The commands only a drive has, from the shell's own menu of the drive.
    pub drive_rows: Vec<DriveRow>,
    /// Present when right-clicking a group header: prepends group expand/collapse entries.
    pub group_header: Option<GroupHeaderContext>,
}

/// A command only a drive has ("Formatieren...", "BitLocker verwalten"), with the shell's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriveRow {
    pub verb: String,
    pub label: String,
    pub icon: CtxIcon,
    pub enabled: bool,
}

/// The drive commands of the classic menu that stock also lists in its own drive menu, in the
/// order stock lists them (measured 2026-12-25: Formatieren, then BitLocker).
pub fn drive_rows_from_verbs(rows: &[(String, String, bool)]) -> Vec<DriveRow> {
    const KNOWN: [(&str, CtxIcon); 4] = [
        ("format", CtxIcon::Format),
        ("manage-bde", CtxIcon::BitLocker),
        ("encrypt-bde", CtxIcon::BitLocker),
        ("unlock-bde", CtxIcon::BitLocker),
    ];
    let mut out = Vec::new();
    for (verb, icon) in KNOWN {
        if let Some((v, label, enabled)) =
            rows.iter().find(|(v, _, _)| v.eq_ignore_ascii_case(verb))
        {
            out.push(DriveRow {
                verb: v.clone(),
                label: strip_mnemonic(label),
                icon,
                enabled: *enabled,
            });
        }
    }
    out
}

#[derive(Clone, Debug)]
pub struct BackgroundMenuContext {
    pub has_clipboard_files: bool,
    pub can_create: bool,
    pub can_paste: bool,
    pub has_fs_dir: bool,
    pub has_properties: bool,
    pub view_mode: ViewMode,
    pub sort: (ColumnId, bool),
    pub group_by: crate::grouping::GroupBy,
    /// What the newest undoable operation was, in the words of the row ("Umbenennen").
    pub undo_what: Option<&'static str>,
    /// The rows of the "Neu" submenu, from the shell.
    pub new_rows: Vec<NewRow>,
    /// The folder is "Dieser PC": its own sort and group commands and no "Neu"; holds the sort.
    pub this_pc: Option<crate::this_pc_sort::PcSort>,
}

#[derive(Clone, Debug)]
pub struct NavMenuContext {
    pub is_recycle_bin: bool,
    pub has_path: bool,
    pub has_properties: bool,
    /// The folder is pinned to quick access: the menu offers to remove it.
    pub pinned: bool,
    /// Files are on the clipboard, so "Einfügen" is enabled.
    pub can_paste: bool,
    /// What can be created inside the folder, from the shell.
    pub new_rows: Vec<NewRow>,
}

/// One row of the New menu, as the shell lists it (see `reforge_win::new_menu`). The label is the
/// shell's own, translated text; the icon is an `HICON` that the menu's owner destroys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewRow {
    pub label: String,
    /// Command offset to hand back to the shell to create this item.
    pub offset: u32,
    pub icon: Option<isize>,
    /// The first row: a new folder, which Reforge creates itself so that undo and renaming work.
    pub is_folder: bool,
}

/// Menu labels carry a `&` before the letter that is the keyboard shortcut. The flyout does not
/// draw those, so drop them (`&&` is a literal ampersand).
pub fn strip_mnemonic(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                out.push('&');
                chars.next();
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// One row of the dynamic "Öffnen mit" submenu, loaded from Windows `SHAssocEnumHandlers`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenWithRow {
    pub handler_name: String,
    pub label: String,
    pub icon: Option<isize>,
}

/// Build the submenu entries for "Öffnen mit": live registered apps, optional separator, then
/// "Andere App auswählen".
pub fn build_open_with_entries(apps: &[OpenWithRow], store_icon: Option<isize>) -> Vec<MenuEntry> {
    let mut entries = Vec::with_capacity(apps.len() + 2);
    for (i, row) in apps.iter().enumerate() {
        let entry = MenuEntry::item(ID_OPEN_WITH_APP_BASE + i, row.label.as_str());
        entries.push(match row.icon {
            Some(handle) => entry.app_icon(handle),
            None => entry,
        });
    }
    // Stock has no line before these two.
    let store = MenuEntry::item(ID_OPEN_WITH_STORE, "Microsoft Store durchsuchen");
    entries.push(match store_icon {
        Some(handle) => store.app_icon(handle),
        None => store.icon('\u{E719}'),
    });
    entries.push(MenuEntry::item(ID_OPEN_WITH_OTHER, "Andere App auswählen"));
    entries
}

/// The row a command id from `build_open_with_entries` stands for.
pub fn open_with_row_index(cmd: usize, apps: &[OpenWithRow]) -> Option<usize> {
    cmd.checked_sub(ID_OPEN_WITH_APP_BASE)
        .filter(|&i| i < apps.len())
}

/// Build the submenu entries for creating new items (shared by command bar and background menu).
pub fn build_new_entries(rows: &[NewRow]) -> Vec<MenuEntry> {
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            let entry = MenuEntry::item(ID_NEW_ITEM_BASE + i, row.label.as_str());
            match row.icon {
                Some(handle) => entry.app_icon(handle),
                None => entry,
            }
        })
        .collect()
}

/// Build the command bar `Neu` dropdown menu.
pub fn build_new_menu(rows: &[NewRow]) -> MenuSpec {
    MenuSpec::new(build_new_entries(rows)).min_width(220)
}

/// The row a command id from `build_new_entries` stands for.
pub fn new_row_index(cmd: usize, rows: &[NewRow]) -> Option<usize> {
    cmd.checked_sub(ID_NEW_ITEM_BASE)
        .filter(|&i| i < rows.len())
}

fn ctx_row(id: usize, label: &str, icon: CtxIcon) -> MenuEntry {
    MenuEntry::item(id, label).vector_icon(MenuIcon::Ctx(icon))
}

/// The word an undo row names, as stock writes it ("Umbenennen rückgängig machen").
pub fn undo_word(label: &str) -> &'static str {
    match label {
        "rename" => "Umbenennen",
        "move" => "Verschieben",
        "copy" => "Kopieren",
        "new folder" => "Neu",
        _ => "Löschen",
    }
}

/// "Komprimieren in" and its formats: Windows' own `tar.exe` writes all three.
fn compress_submenu() -> Vec<MenuEntry> {
    vec![
        MenuEntry::item(ID_COMPRESS_ZIP, "ZIP-Datei"),
        MenuEntry::item(ID_COMPRESS_7Z, "7z-Datei"),
        MenuEntry::item(ID_COMPRESS_TAR, "TAR-Datei"),
        MenuEntry::item(ID_COMPRESS_MORE, "Weitere Optionen"),
    ]
}

/// "App-Erweiterungen": the way to the full classic menu with every program's own entries.
fn extensions_submenu(with_terminal: Option<bool>) -> Vec<MenuEntry> {
    let mut entries = Vec::new();
    if let Some(enabled) = with_terminal {
        entries.push(
            MenuEntry::item(ID_OPEN_TERMINAL, "Im Terminal öffnen")
                .icon('\u{E756}')
                .enabled(enabled),
        );
    }
    entries.push(
        MenuEntry::item(ID_SHOW_MORE, "Weitere Optionen anzeigen")
            .icon('\u{E712}')
            .shortcut("Umschalt+F10"),
    );
    entries
}

/// Rows both stock menus end with: the app extensions, then "Menü anpassen".
fn push_menu_tail(entries: &mut Vec<MenuEntry>, with_terminal: Option<bool>) {
    entries.push(MenuEntry::Separator);
    entries.push(
        ctx_row(ID_APP_EXTENSIONS, "App-Erweiterungen", CtxIcon::Extensions)
            .submenu(extensions_submenu(with_terminal)),
    );
    entries.push(MenuEntry::Separator);
    entries.push(ctx_row(ID_CUSTOMIZE, "Menü anpassen", CtxIcon::Customize));
}

/// The vector icon stock draws next to each view mode.
pub fn view_mode_icon(mode: ViewMode) -> crate::menu_icons::MenuIcon {
    use crate::menu_icons::MenuIcon;
    match mode {
        ViewMode::ExtraLargeIcons => MenuIcon::ExtraLarge,
        ViewMode::LargeIcons => MenuIcon::Large,
        ViewMode::MediumIcons => MenuIcon::Medium,
        ViewMode::SmallIcons => MenuIcon::Small,
        ViewMode::List => MenuIcon::List,
        ViewMode::Details => MenuIcon::Details,
        ViewMode::Tiles => MenuIcon::Tiles,
        ViewMode::Content => MenuIcon::Content,
    }
}

/// Build the context menu for one or more selected items, with the rows stock lists for the
/// kind of item (measured on build 26300.10251, de-DE): the rows in a panel, and the clipboard and
/// rename buttons with their labels in a strip of their own above it.
pub fn build_item_menu(ctx: &ItemMenuContext) -> MenuSpec {
    if ctx.single_is_drive && ctx.count == 1 {
        return build_drive_menu(ctx);
    }
    let single = ctx.count == 1;
    let share_wanted = !(ctx.selection_has_dir || (single && ctx.single_is_dir));
    let mut quick = vec![
        QuickAction::new(ID_CUT, '\u{E8C6}', "Ausschneiden")
            .sprite(CtxIcon::Cut)
            .enabled(ctx.can_cut && !ctx.read_only),
        QuickAction::new(ID_COPY, '\u{E8C8}', "Kopieren")
            .sprite(CtxIcon::Copy)
            .enabled(ctx.can_copy),
    ];
    if single && ctx.single_is_dir {
        quick.push(
            QuickAction::new(ID_PASTE, '\u{E77F}', "Einfügen")
                .sprite(CtxIcon::Paste)
                .enabled(ctx.can_paste && !ctx.read_only),
        );
    }
    quick.push(
        QuickAction::new(ID_RENAME, '\u{E8AC}', "Umbenennen")
            .sprite(CtxIcon::Rename)
            .enabled(ctx.can_rename && !ctx.read_only),
    );
    if share_wanted {
        quick.push(
            QuickAction::new(ID_SHARE, '\u{E72D}', "Freigabe")
                .sprite(CtxIcon::Share)
                .wide_gap_after()
                .enabled(ctx.has_paths),
        );
    }
    quick.push(
        QuickAction::new(ID_DELETE, '\u{E74D}', "Löschen")
            .sprite(CtxIcon::Delete)
            .enabled(ctx.can_delete && !ctx.read_only),
    );

    // A shortcut to a folder is listed like a folder; a zip is both a file and a folder.
    let folder_like = single && (ctx.single_is_dir || (ctx.single_is_lnk && ctx.lnk_opens_folder));
    let mut entries = Vec::with_capacity(18);
    if let Some(gh) = ctx.group_header {
        let toggle = if gh.collapsed {
            ctx_row(ID_GROUP_TOGGLE, "Gruppe erweitern", CtxIcon::GroupExpand).shortcut("Rechts")
        } else {
            ctx_row(ID_GROUP_TOGGLE, "Gruppe reduzieren", CtxIcon::GroupCollapse).shortcut("Links")
        };
        entries.push(toggle);
        entries.push(ctx_row(
            ID_GROUP_EXPAND_ALL,
            "Alle Gruppen expandieren",
            CtxIcon::GroupExpandAll,
        ));
        entries.push(ctx_row(
            ID_GROUP_COLLAPSE_ALL,
            "Alle Gruppen reduzieren",
            CtxIcon::GroupCollapseAll,
        ));
        entries.push(MenuEntry::Separator);
    }

    let open_icon = if ctx.single_is_zip {
        CtxIcon::OpenZip
    } else if folder_like {
        CtxIcon::OpenFolder
    } else if ctx.single_is_lnk {
        CtxIcon::OpenLink
    } else if ctx.single_is_image || ctx.focus_is_image {
        CtxIcon::OpenImage
    } else {
        CtxIcon::OpenDoc
    };
    let open = ctx_row(ID_OPEN, "Öffnen", open_icon).shortcut("Eingabetaste");
    entries.push(match ctx.open_icon {
        Some(handle) if single && !folder_like && !ctx.single_is_zip => open.app_icon(handle),
        _ => open,
    });
    if single && !folder_like && !ctx.single_is_lnk {
        entries.push(
            ctx_row(ID_OPEN_WITH, "Öffnen mit", CtxIcon::OpenWith)
                .submenu(build_open_with_entries(&ctx.open_with_apps, ctx.store_icon)),
        );
    }
    if folder_like || (single && ctx.single_is_zip) {
        entries.push(ctx_row(
            ID_OPEN_NEW_TAB,
            "In neuer Registerkarte öffnen",
            CtxIcon::NewTab,
        ));
        entries.push(ctx_row(
            ID_OPEN_NEW_WINDOW,
            "In neuem Fenster öffnen",
            CtxIcon::NewWindow,
        ));
    }
    if single && ctx.single_is_lnk {
        let label = if ctx.lnk_opens_folder {
            "Ordnerpfad öffnen"
        } else {
            "Dateipfad öffnen"
        };
        entries.push(ctx_row(ID_OPEN_FILE_LOCATION, label, CtxIcon::OpenLocation));
    }
    if single && ctx.single_is_zip {
        entries.push(ctx_row(
            ID_EXTRACT_ALL,
            "Alle extrahieren...",
            CtxIcon::Extract,
        ));
    }
    entries.push(
        ctx_row(ID_COPY_PATH, "Als Pfad kopieren", CtxIcon::CopyPath)
            .shortcut("Strg+Umschalttaste+C")
            .enabled(ctx.has_paths),
    );
    if !(single && ctx.single_is_dir && ctx.single_is_reparse) {
        entries.push(
            ctx_row(ID_COMPRESS_SUB, "Komprimieren in", CtxIcon::Compress)
                .submenu(compress_submenu())
                .enabled(ctx.has_paths && !ctx.read_only),
        );
    }
    if (single && ctx.single_is_image) || (!single && ctx.focus_is_image) {
        entries.push(ctx_row(
            ID_SET_WALLPAPER,
            "Als Desktophintergrund festlegen",
            CtxIcon::Wallpaper,
        ));
    }
    let pin_start = single
        && (ctx.single_is_dir || ctx.single_is_zip || ctx.single_is_lnk || ctx.single_is_exe)
        && ctx.has_paths;
    if folder_like {
        entries.push(
            ctx_row(ID_PIN_HOME, "An Schnellzugriff anheften", CtxIcon::Pin).enabled(ctx.has_paths),
        );
        if pin_start {
            entries.push(ctx_row(
                ID_PIN_START,
                "An \"Start\" anheften",
                CtxIcon::PinStart,
            ));
        }
    } else {
        if pin_start {
            entries.push(ctx_row(
                ID_PIN_START,
                "An \"Start\" anheften",
                CtxIcon::PinStart,
            ));
        }
        entries.push(
            ctx_row(ID_PIN_HOME, "Zu Favoriten hinzufügen", CtxIcon::Favorite)
                .enabled(ctx.has_paths),
        );
    }
    entries.push(
        ctx_row(ID_PROPERTIES, "Eigenschaften", CtxIcon::Properties)
            .shortcut("Alt+Eingabetaste")
            .enabled(ctx.has_properties),
    );
    push_menu_tail(&mut entries, None);

    let sep_heights = if ctx.group_header.is_some() {
        vec![9, 9, 9]
    } else {
        vec![9, 9]
    };
    MenuSpec::new(entries)
        .min_width(0)
        .quick_actions(quick)
        .labeled_strip(sep_heights)
}

/// The menu of a drive in "Dieser PC" (measured 2026-12-25 on C: and X:, build 26300): a strip of
/// Kopieren, Einfügen and Umbenennen, the folder's open rows, the drive's own commands, the two
/// pins and Eigenschaften, and only "Menü anpassen" below the rule (no app extensions row).
fn build_drive_menu(ctx: &ItemMenuContext) -> MenuSpec {
    let quick = vec![
        QuickAction::new(ID_COPY, '\u{E8C8}', "Kopieren")
            .sprite(CtxIcon::Copy)
            .enabled(ctx.can_copy),
        QuickAction::new(ID_PASTE, '\u{E77F}', "Einfügen")
            .sprite(CtxIcon::Paste)
            .enabled(ctx.can_paste),
        QuickAction::new(ID_RENAME, '\u{E8AC}', "Umbenennen")
            .sprite(CtxIcon::Rename)
            .enabled(ctx.can_rename),
    ];
    let mut entries = vec![
        ctx_row(ID_OPEN, "Öffnen", CtxIcon::OpenFolder).shortcut("Eingabetaste"),
        ctx_row(
            ID_OPEN_NEW_TAB,
            "In neuer Registerkarte öffnen",
            CtxIcon::NewTab,
        ),
        ctx_row(
            ID_OPEN_NEW_WINDOW,
            "In neuem Fenster öffnen",
            CtxIcon::NewWindow,
        ),
    ];
    for (i, row) in ctx.drive_rows.iter().enumerate() {
        entries.push(ctx_row(ID_DRIVE_ROW_BASE + i, &row.label, row.icon).enabled(row.enabled));
    }
    entries.push(
        ctx_row(ID_PIN_HOME, "An Schnellzugriff anheften", CtxIcon::Pin).enabled(ctx.has_paths),
    );
    entries.push(
        ctx_row(ID_PIN_START, "An \"Start\" anheften", CtxIcon::PinStart).enabled(ctx.has_paths),
    );
    entries.push(
        ctx_row(ID_PROPERTIES, "Eigenschaften", CtxIcon::Properties)
            .shortcut("Alt+Eingabetaste")
            .enabled(ctx.has_properties),
    );
    entries.push(MenuEntry::Separator);
    entries.push(ctx_row(ID_CUSTOMIZE, "Menü anpassen", CtxIcon::Customize));
    MenuSpec::new(entries)
        .min_width(0)
        .quick_actions(quick)
        .labeled_strip(vec![9])
}

/// Build the context menu for a folder background (no strip; "Einfügen" only with files on the
/// clipboard, "Rückgängig" only when there is something to undo).
pub fn build_background_menu(ctx: &BackgroundMenuContext) -> MenuSpec {
    let view_sub: Vec<MenuEntry> = VIEW_MENU_ITEMS
        .iter()
        .enumerate()
        .map(|(i, (mode, label, _))| {
            MenuEntry::item(ID_VIEW_BASE + i, *label)
                .vector_icon(view_mode_icon(*mode))
                .shortcut(format!("Strg+Umschalttaste+{}", i + 1))
                .radio(*mode == ctx.view_mode)
        })
        .collect();

    let sort_sub = vec![
        MenuEntry::item(ID_SORT_NAME, "Name").radio(ctx.sort.0 == ColumnId::Name),
        MenuEntry::item(ID_SORT_MODIFIED, "Änderungsdatum").radio(ctx.sort.0 == ColumnId::Modified),
        MenuEntry::item(ID_SORT_TYPE, "Typ").radio(ctx.sort.0 == ColumnId::Type),
        MenuEntry::item(ID_SORT_SIZE, "Größe").radio(ctx.sort.0 == ColumnId::Size),
        MenuEntry::Separator,
        MenuEntry::item(ID_SORT_ASC, "Aufsteigend").radio(ctx.sort.1),
        MenuEntry::item(ID_SORT_DESC, "Absteigend").radio(!ctx.sort.1),
    ];

    let group_sub = crate::grouping::group_submenu_entries(ctx.group_by, ID_GROUP_BASE);

    if let Some(pc_sort) = ctx.this_pc {
        return build_this_pc_background_menu(ctx, view_sub, pc_sort);
    }
    let mut entries = Vec::with_capacity(13);
    entries.push(ctx_row(ID_VIEW_SUB, "Ansicht", CtxIcon::View).submenu(view_sub));
    entries.push(ctx_row(ID_SORT_SUB, "Sortieren nach", CtxIcon::Sort).submenu(sort_sub));
    entries.push(ctx_row(ID_GROUP_SUB, "Gruppieren nach", CtxIcon::Group).submenu(group_sub));
    entries.push(ctx_row(ID_REFRESH, "Aktualisieren", CtxIcon::Refresh));
    entries.push(MenuEntry::Separator);
    if let Some(what) = ctx.undo_what {
        entries.push(
            ctx_row(ID_UNDO, &format!("{what} rückgängig machen"), CtxIcon::Undo)
                .shortcut("Strg+Z"),
        );
    }
    entries.push(
        ctx_row(ID_NEW_SUB, "Neu", CtxIcon::New)
            .enabled(ctx.can_create)
            .submenu(build_new_entries(&ctx.new_rows)),
    );
    entries.push(
        ctx_row(ID_PROPERTIES, "Eigenschaften", CtxIcon::Properties)
            .shortcut("Alt+Eingabetaste")
            .enabled(ctx.has_properties),
    );
    push_menu_tail(&mut entries, Some(ctx.has_fs_dir));

    let spec = MenuSpec::new(entries)
        .min_width(0)
        .labeled_strip(vec![9, 9, 9]);
    if ctx.has_clipboard_files && ctx.can_paste {
        // Files on the clipboard: stock puts "Einfügen" in a strip at the top of the panel
        // (measured 2026-12-25 on the root of C:), not as a row.
        return spec
            .quick_actions(vec![
                QuickAction::new(ID_PASTE, '\u{E77F}', "Einfügen").sprite(CtxIcon::Paste),
            ])
            .inline_strip();
    }
    spec
}

/// The background menu of "Dieser PC" (measured 2026-12-25): the same four top rows with the
/// sort and group commands of the drive list, then "Netzwerkadresse hinzufügen", the undo row
/// when there is one, and "Eigenschaften". No "Einfügen" and no "Neu".
fn build_this_pc_background_menu(
    ctx: &BackgroundMenuContext,
    view_sub: Vec<MenuEntry>,
    sort: crate::this_pc_sort::PcSort,
) -> MenuSpec {
    use crate::this_pc_sort as pc;
    let mut entries = vec![
        ctx_row(ID_VIEW_SUB, "Ansicht", CtxIcon::View).submenu(view_sub),
        ctx_row(ID_SORT_SUB, "Sortieren nach", CtxIcon::Sort)
            .submenu(pc::background_sort_entries(sort, ID_PC_SORT_BASE)),
        ctx_row(ID_GROUP_SUB, "Gruppieren nach", CtxIcon::Group)
            .submenu(pc::background_group_entries(sort, ID_PC_SORT_BASE)),
        ctx_row(ID_REFRESH, "Aktualisieren", CtxIcon::Refresh),
        MenuEntry::Separator,
        ctx_row(
            ID_ADD_NETWORK,
            "Netzwerkadresse hinzufügen",
            CtxIcon::NetworkAddress,
        ),
    ];
    if let Some(what) = ctx.undo_what {
        entries.push(
            ctx_row(ID_UNDO, &format!("{what} rückgängig machen"), CtxIcon::Undo)
                .shortcut("Strg+Z"),
        );
    }
    entries.push(
        ctx_row(ID_PROPERTIES, "Eigenschaften", CtxIcon::Properties)
            .shortcut("Alt+Eingabetaste")
            .enabled(ctx.has_properties),
    );
    push_menu_tail(&mut entries, None);
    MenuSpec::new(entries)
        .min_width(0)
        .labeled_strip(vec![9, 9, 9])
}

/// Build the tab strip right-click menu (measured on build 26300, de-DE: 4 rows, no separator).
pub fn build_tab_menu(tab_idx: usize, tab_count: usize) -> MenuSpec {
    MenuSpec::new(vec![
        MenuEntry::item(ID_TAB_CLOSE, "Tab schließen")
            .shortcut("Strg+W")
            .icon('\u{E711}'),
        MenuEntry::item(ID_TAB_CLOSE_OTHERS, "Andere Tabs schließen").enabled(tab_count > 1),
        MenuEntry::item(ID_TAB_CLOSE_RIGHT, "Tabs rechts schließen")
            .enabled(tab_idx + 1 < tab_count),
        MenuEntry::item(ID_TAB_DUPLICATE, "Registerkarte duplizieren").icon('\u{E8C8}'),
    ])
    .min_width(220)
}

/// Build the navigation pane right-click menu.
pub fn build_nav_menu(ctx: &NavMenuContext) -> MenuSpec {
    // A real folder gets stock's folder menu (measured on build 26300, de-DE): "Kopieren" and
    // "Einfügen" in the strip, then the folder rows. Places without a path keep the short menu.
    if ctx.has_path {
        let mut entries = vec![
            ctx_row(
                ID_OPEN_NEW_TAB,
                "In neuer Registerkarte öffnen",
                CtxIcon::NewTab,
            ),
            ctx_row(
                ID_OPEN_NEW_WINDOW,
                "In neuem Fenster öffnen",
                CtxIcon::NewWindow,
            ),
            ctx_row(ID_COPY_PATH, "Als Pfad kopieren", CtxIcon::CopyPath)
                .shortcut("Strg+Umschalttaste+C"),
            ctx_row(ID_COMPRESS_SUB, "Komprimieren in", CtxIcon::Compress)
                .submenu(compress_submenu()),
        ];
        entries.push(if ctx.pinned {
            ctx_row(ID_UNPIN_HOME, "Von Schnellzugriff lösen", CtxIcon::Unpin)
        } else {
            ctx_row(ID_PIN_HOME, "An Schnellzugriff anheften", CtxIcon::Pin)
        });
        entries.push(ctx_row(
            ID_PIN_START,
            "An \"Start\" anheften",
            CtxIcon::PinStart,
        ));
        if !ctx.new_rows.is_empty() {
            entries.push(
                ctx_row(ID_NEW_SUB, "Neu", CtxIcon::New).submenu(build_new_entries(&ctx.new_rows)),
            );
        }
        entries.push(
            ctx_row(ID_PROPERTIES, "Eigenschaften", CtxIcon::Properties)
                .shortcut("Alt+Eingabetaste")
                .enabled(ctx.has_properties),
        );
        push_menu_tail(&mut entries, None);
        return MenuSpec::new(entries)
            .min_width(0)
            .quick_actions(vec![
                QuickAction::new(ID_COPY, '\u{E8C8}', "Kopieren").sprite(CtxIcon::Copy),
                QuickAction::new(ID_PASTE, '\u{E77F}', "Einfügen")
                    .sprite(CtxIcon::Paste)
                    .enabled(ctx.can_paste),
            ])
            .labeled_strip(vec![9, 9]);
    }
    let mut entries = Vec::with_capacity(6);
    entries.push(MenuEntry::item(ID_OPEN, "Öffnen").icon('\u{E8E5}'));
    entries.push(MenuEntry::item(ID_OPEN_NEW_TAB, "In neuem Tab öffnen").icon('\u{E710}'));
    entries.push(MenuEntry::item(ID_OPEN_NEW_WINDOW, "In neuem Fenster öffnen").icon('\u{E8A7}'));
    if ctx.is_recycle_bin {
        entries.push(MenuEntry::item(ID_EMPTY_RECYCLE_BIN, "Papierkorb leeren").icon('\u{E74D}'));
    }
    entries.push(MenuEntry::Separator);
    entries.push(
        MenuEntry::item(ID_PROPERTIES, "Eigenschaften")
            .icon('\u{E946}')
            .enabled(ctx.has_properties),
    );
    MenuSpec::new(entries).min_width(210)
}

/// Compute a collision-free filename using Windows `(2)`, `(3)`, ... numbering.
pub fn unique_new_file_name(dir: &Path, stem: &str, ext: &str) -> String {
    unique_new_file_name_with(stem, ext, |name| dir.join(name).exists())
}

pub fn unique_new_file_name_with(
    stem: &str,
    ext: &str,
    mut exists: impl FnMut(&str) -> bool,
) -> String {
    let first = if ext.is_empty() {
        stem.to_string()
    } else {
        format!("{stem}.{ext}")
    };
    if !exists(&first) {
        return first;
    }
    for n in 2..=9999 {
        let candidate = if ext.is_empty() {
            format!("{stem} ({n})")
        } else {
            format!("{stem} ({n}).{ext}")
        };
        if !exists(&candidate) {
            return candidate;
        }
    }
    first
}

/// Return true if `loc` refers to the Windows Recycle Bin shell folder.
pub fn is_recycle_bin_location(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    lower.contains("recyclebinfolder")
        || lower.contains("645ff040-5081-101b-9f08-00aa002f954e")
        // The same GUID as it appears inside an encoded ID list (little-endian).
        || lower.contains("40f05f6481501b109f0800aa002f954e")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    SevenZip,
    Tar,
}

impl ArchiveFormat {
    pub fn extension(self) -> &'static str {
        match self {
            ArchiveFormat::Zip => "zip",
            ArchiveFormat::SevenZip => "7z",
            ArchiveFormat::Tar => "tar",
        }
    }
}

/// Windows' own `tar.exe` arguments that archive `paths` into `out`: the format follows the
/// extension (`-a`), and every item is stored by its name relative to its folder.
pub fn compress_arguments(out: &Path, paths: &[PathBuf]) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = vec!["-a".into(), "-c".into(), "-f".into()];
    args.push(out.as_os_str().to_owned());
    for path in paths {
        if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
            args.push("-C".into());
            args.push(parent.as_os_str().to_owned());
            args.push(name.to_owned());
        }
    }
    args
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::{
        filework, flyout_menu, launch,
        nav::Location,
        polish,
        view::Column,
        window::{self, with_app},
    };
    use windows::Win32::Foundation::{HWND, POINT};

    /// Where a menu opened with a key starts, in client pixels. Measured on stock in Details view
    /// (case `shiftf10`, 2026-12-25): the menu's top left is 11 px left of the focused name's text
    /// and level with the middle of its row; with nothing selected (`shiftf10-empty`) it is the
    /// top left corner of the list pane. Other views keep the old place under the name box.
    fn screen_pt(owner: HWND, client: Option<(i32, i32)>) -> POINT {
        let local = if let Some((x, y)) = client {
            POINT { x, y }
        } else {
            with_app(|app| {
                let dy = app.fullscreen.top_shift();
                let details = app.view().view_mode == ViewMode::Details;
                let target = app.view().rename_target();
                match target {
                    Some((_, _, r)) if details => POINT {
                        x: r.0 - 11 - crate::frame::CONTENT_X,
                        y: r.1 - crate::density::select_dy() + crate::density::row_h() / 2,
                    },
                    Some((_, _, r)) => POINT {
                        x: r.0 - crate::frame::CONTENT_X,
                        y: (r.1 + r.3).clamp(0, app.layout.bottom - dy),
                    },
                    None if !app.view().selection.rows.is_empty() => {
                        // Several items: level with the middle of the focused row.
                        let row = app.view().selection.focus.unwrap_or(0) as i32;
                        POINT {
                            x: 315 - 11 - crate::frame::CONTENT_X,
                            y: (crate::view::ROWS_TOP + row * crate::density::row_h()
                                - app.view().scroll_px
                                + crate::density::row_h() / 2
                                - dy)
                                .clamp(0, app.layout.bottom - dy),
                        }
                    }
                    None => POINT {
                        x: app.layout.left - crate::frame::CONTENT_X,
                        y: 138 - dy,
                    },
                }
            })
            .unwrap_or(POINT { x: 320, y: 180 })
        };
        reforge_win::namespace::screen_point(owner, local)
    }

    fn shift_held() -> bool {
        // SAFETY: reading keyboard state on the UI thread has no preconditions.
        unsafe {
            windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(
                windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT.0 as i32,
            ) < 0
        }
    }

    /// The rows of the New menu for one folder, read from the shell together with their icons.
    pub struct NewMenuRows {
        pub rows: Vec<NewRow>,
    }

    impl NewMenuRows {
        pub fn empty() -> Self {
            Self { rows: Vec::new() }
        }

        /// What Explorer offers under "Neu" in `dir`: names, order and icons come from Windows.
        pub fn load(dir: &Path) -> Self {
            let mut rows: Vec<NewRow> = Vec::new();
            match reforge_win::new_menu::list(dir) {
                Ok(items) => {
                    for item in items.into_iter().filter(|i| !i.separator && i.enabled) {
                        let icon = item
                            .icon
                            .as_ref()
                            .and_then(|pixels| pixels.to_hicon().ok())
                            .map(|handle| handle.0 as isize);
                        rows.push(NewRow {
                            label: strip_mnemonic(&item.label),
                            offset: item.offset,
                            icon,
                            is_folder: rows.is_empty(),
                        });
                    }
                }
                Err(e) => eprintln!("New menu: {e}"),
            }
            if rows.is_empty() {
                // The shell could not be asked: a folder can still be made.
                rows.push(NewRow {
                    label: "Ordner".to_owned(),
                    offset: 0,
                    icon: None,
                    is_folder: true,
                });
            }
            Self { rows }
        }

        /// Free the icons once the menu is closed; the rows stay usable for the chosen command.
        pub fn release_icons(&mut self) {
            for row in &mut self.rows {
                if let Some(handle) = row.icon.take() {
                    reforge_win::item_props::destroy_icon(handle);
                }
            }
        }
    }

    impl Drop for NewMenuRows {
        fn drop(&mut self) {
            self.release_icons();
        }
    }

    /// The folder new items go into: the one being shown, when it can take files.
    fn new_item_dir() -> Option<PathBuf> {
        with_app(|app| {
            let v = app.view();
            if v.this_pc.is_some() || v.search.is_some() {
                return None;
            }
            if let Some(ns) = &v.namespace {
                return ns.data.writable_path.as_ref().map(PathBuf::from);
            }
            (!v.dir.is_empty()).then(|| PathBuf::from(&v.dir))
        })
        .flatten()
    }

    /// Show the command bar `Neu` dropdown menu left-aligned under the button.
    pub fn show_new_menu(owner: HWND, screen_pos: POINT) {
        let Some(dir) = new_item_dir() else {
            return show_shell_new_menu(owner, screen_pos);
        };
        let mut rows = NewMenuRows::load(&dir);
        let chosen = flyout_menu::show(owner, screen_pos, false, build_new_menu(&rows.rows));
        rows.release_icons();
        if let Ok(Some(cmd)) = chosen
            && let Some(index) = new_row_index(cmd, &rows.rows)
        {
            create_new_item(owner, &dir, &rows.rows[index]);
        }
    }

    /// "Neu" in a shell folder that is no directory on disk: the entries of the folder's own New
    /// menu, and for a folder inside an archive the plain "Ordner".
    fn show_shell_new_menu(owner: HWND, screen_pos: POINT) {
        const BASE: usize = 7000;
        let Some((id, zip_folder, entries)) = with_app(|app| {
            let ns = app.view().namespace.as_ref()?;
            Some((
                ns.data.target.id.clone(),
                window::places::in_archive_folder(&ns.data)
                    .then(|| ns.data.target.filesystem.clone())
                    .flatten(),
                app.view().ns_new.clone().unwrap_or_default(),
            ))
        })
        .flatten() else {
            return;
        };
        let labels: Vec<String> = if entries.is_empty() && zip_folder.is_some() {
            // The shell lists none here; the one item is the New menu's own folder row, in the
            // words Windows gives it.
            let mut rows = NewMenuRows::load(&std::env::temp_dir());
            let label = rows.rows.first().map(|r| r.label.clone());
            rows.release_icons();
            label.into_iter().collect()
        } else {
            entries
        };
        if labels.is_empty() {
            return;
        }
        let spec = MenuSpec::new(
            labels
                .iter()
                .enumerate()
                .map(|(i, l)| MenuEntry::item(BASE + i, l))
                .collect(),
        )
        .min_width(220);
        let Ok(Some(cmd)) = flyout_menu::show(owner, screen_pos, false, spec) else {
            return;
        };
        let Some(label) = cmd.checked_sub(BASE).and_then(|i| labels.get(i)) else {
            return;
        };
        if let Some(zip) = zip_folder {
            let made =
                reforge_shell::ops::FileOps::new(owner).new_folder(std::path::Path::new(&zip));
            if let Err(e) = made {
                reforge_win::namespace::show_error(owner, e.code().0);
            }
        } else if let Err(e) = reforge_win::places::invoke_new(owner, &id, label) {
            reforge_win::namespace::show_error(owner, e.code().0);
        }
        window::places::refresh(owner, false);
    }

    /// Create the chosen New item in `dir`. A folder is made by Reforge so that undo and the
    /// rename box work; everything else is created by the shell's own New menu, then the new
    /// item is selected and put into rename mode, as Explorer does.
    pub fn create_new_item(owner: HWND, dir: &Path, row: &NewRow) {
        if row.is_folder {
            filework::perform(owner, filework::Action::NewFolder, false);
            return;
        }
        if filework::is_diagnostic() {
            return;
        }
        let before = entry_names(dir);
        if let Err(e) = reforge_win::new_menu::invoke(dir, row.offset, owner) {
            eprintln!("new item {:?}: {e}", row.label);
            return;
        }
        let created: Vec<PathBuf> = entry_names(dir)
            .into_iter()
            .filter(|name| !before.contains(name))
            .map(|name| dir.join(name))
            .collect();
        for path in &created {
            reforge_shell::undo::record(reforge_shell::undo::UndoAction::NewFolder {
                path: path.clone(),
            });
        }
        if !created.is_empty() {
            window::refresh_after(owner, &created);
            filework::start_rename(owner);
        }
    }

    fn entry_names(dir: &Path) -> std::collections::HashSet<std::ffi::OsString> {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .map(|e| e.file_name())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The command bar's "Freigabe": the shell's own share verb on the selected files.
    pub fn share_selection(owner: HWND) {
        if filework::is_diagnostic() {
            return;
        }
        if let Some((paths, dir, _)) = window::menu_snapshot(None) {
            invoke_first_verb(owner, &paths, &dir, &["ModernSharing", "Share"]);
        }
    }

    /// The command bar's "Nach links drehen" (`rotate270`) on the selected pictures: the shell
    /// does the rotation, the folder watcher shows the result.
    pub fn rotate_selection(owner: HWND, verb: &str) {
        if filework::is_diagnostic() {
            return;
        }
        if let Some((paths, dir, _)) = window::menu_snapshot(None) {
            invoke_first_verb(owner, &paths, &dir, &[verb]);
        }
    }

    /// Invoke the first of these verbs the shell offers for the items.
    fn invoke_first_verb(owner: HWND, paths: &[PathBuf], dir: &Path, verbs: &[&str]) {
        for verb in verbs {
            match reforge_shell::context_menu::invoke_verb(owner, paths, dir, verb) {
                Ok(()) => return,
                Err(e) => eprintln!("verb {verb}: {e}"),
            }
        }
    }

    /// "In ZIP-Datei komprimieren" of the "Weitere Optionen" menu: the selection into a ZIP.
    pub fn compress_selection_to_zip() {
        if filework::is_diagnostic() {
            return;
        }
        if let Some((paths, dir, _)) = window::menu_snapshot(None) {
            compress(&paths, &dir, ArchiveFormat::Zip);
        }
    }

    /// "Komprimieren in": archive the selection next to the first item, named after it, with
    /// `tar.exe` running in the background (the folder watcher shows the new archive when done).
    fn compress(paths: &[PathBuf], dir: &Path, format: ArchiveFormat) {
        use std::os::windows::process::CommandExt;
        let Some(first) = paths.first() else {
            return;
        };
        let stem = if first.is_dir() {
            first.file_name()
        } else {
            first.file_stem()
        }
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Archiv".to_string());
        let name = unique_new_file_name(dir, &stem, format.extension());
        let out = dir.join(name);
        // CREATE_NO_WINDOW: no console flashes up for the archiver.
        if let Err(e) = std::process::Command::new("tar.exe")
            .args(compress_arguments(&out, paths))
            .creation_flags(0x0800_0000)
            .spawn()
        {
            eprintln!("compress: {e}");
        }
    }

    /// "Menü anpassen": stock opens a page of the Settings app.
    fn open_context_menu_settings() {
        use std::os::windows::process::CommandExt;
        if let Err(e) = std::process::Command::new("cmd.exe")
            .args(["/c", "start", "", "ms-settings:explorer"])
            .creation_flags(0x0800_0000)
            .spawn()
        {
            eprintln!("settings: {e}");
        }
    }

    fn folder_like_flag(single_is_dir: bool, single_is_lnk: bool) -> bool {
        single_is_dir || single_is_lnk
    }

    /// "Microsoft Store durchsuchen": the Store's list of apps for this file type.
    fn search_store_for(path: &Path) {
        use std::os::windows::process::CommandExt;
        if filework::is_diagnostic() {
            return;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            return;
        };
        // The extension goes into a command line: letters and digits only.
        if !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
            return;
        }
        if let Err(e) = std::process::Command::new("cmd.exe")
            .args(["/c", "start", ""])
            .arg(format!("ms-windows-store://assoc/?FileExt={ext}"))
            .creation_flags(0x0800_0000)
            .spawn()
        {
            eprintln!("store: {e}");
        }
    }

    fn open_with(path: &Path) {
        if let Err(e) = std::process::Command::new("rundll32.exe")
            .arg("shell32.dll,OpenAs_RunDLL")
            .arg(path)
            .spawn()
        {
            eprintln!("open with: {e}");
        }
    }

    fn open_in_terminal(dir: &Path) {
        let wt = std::process::Command::new("wt.exe")
            .arg("-d")
            .arg(dir)
            .spawn();
        if wt.is_err()
            && let Err(e) = std::process::Command::new("cmd.exe")
                .args(["/k", "cd", "/d"])
                .arg(dir)
                .spawn()
        {
            eprintln!("open terminal: {e}");
        }
    }

    fn open_location_new_window(loc: &Location) {
        let arg = launch::encode(&launch::Launch {
            location: loc.search_root_location(),
            select: None,
        });
        if filework::is_diagnostic() {
            return;
        }
        if let Err(e) = std::env::current_exe().and_then(|exe| {
            std::process::Command::new(exe)
                .arg("--new-window")
                .arg(arg)
                .spawn()
        }) {
            eprintln!("new window: {e}");
        }
    }

    /// The command bar's "Papierkorb leeren": the same call as the menu entry, with Windows'
    /// own confirmation dialog.
    pub(crate) fn empty_recycle_bin_button(owner: HWND) {
        empty_recycle_bin(owner);
    }

    /// "Telefonfotos hinzufügen": hand over to Windows' phone app.
    pub(crate) fn open_phone_link() {
        use std::os::windows::process::CommandExt;
        if filework::is_diagnostic() {
            return;
        }
        if let Err(e) = std::process::Command::new("cmd.exe")
            .args(["/c", "start", "", "ms-phone:"])
            .creation_flags(0x0800_0000)
            .spawn()
        {
            eprintln!("phone link: {e}");
        }
    }

    fn empty_recycle_bin(owner: HWND) {
        if filework::is_diagnostic() {
            return;
        }
        // SAFETY: calls Windows' standard Recycle Bin emptying API with confirmation dialog.
        let hr = unsafe {
            windows::Win32::UI::Shell::SHEmptyRecycleBinW(
                Some(owner),
                windows::core::PCWSTR::null(),
                0,
            )
        };
        if let Err(e) = hr {
            // S_FALSE / cancelled / already empty are non-fatal user outcomes.
            eprintln!("empty recycle bin: {e}");
        }
        window::refresh_after(owner, &[]);
    }

    fn location_has_properties(loc: &Location) -> bool {
        matches!(
            loc,
            Location::Folder(_) | Location::ThisPc | Location::Shell(_)
        )
    }

    /// Open the modern Windows 11 context menu for the list pane (items or folder background).
    /// Holding Shift (or passing `client = None` via Shift+F10) opens the full classic shell menu.
    /// "Netzwerkadresse hinzufügen": the shell's own wizard for a network location.
    fn add_network_location() {
        if filework::is_diagnostic() {
            return;
        }
        if let Err(e) = std::process::Command::new("rundll32.exe")
            .args(["shwebsvc.dll,AddNetPlaceRunDll"])
            .spawn()
        {
            eprintln!("Netzwerkadresse: {e}");
        }
    }

    /// The drive commands of the shell's menu for `root`, kept for 30 seconds per drive.
    fn drive_rows_for(owner: HWND, root: &Path) -> Vec<DriveRow> {
        use std::{
            sync::Mutex,
            time::{Duration, Instant},
        };
        type Entry = (PathBuf, Instant, Vec<DriveRow>);
        static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
        if let Ok(cache) = CACHE.lock()
            && let Some((_, at, rows)) = cache.iter().find(|(p, _, _)| p == root)
            && at.elapsed() < Duration::from_secs(30)
        {
            return rows.clone();
        }
        let rows = reforge_shell::context_menu::item_verb_rows(owner, root)
            .map(|rows| {
                let rows: Vec<(String, String, bool)> = rows
                    .into_iter()
                    .map(|r| (r.verb, r.label, r.enabled))
                    .collect();
                drive_rows_from_verbs(&rows)
            })
            .unwrap_or_default();
        if let Ok(mut cache) = CACHE.lock() {
            cache.retain(|(p, _, _)| p != root);
            cache.push((root.to_path_buf(), Instant::now(), rows.clone()));
        }
        rows
    }

    /// Paste clipboard files into `target` (a right-clicked folder, drive, or nav pane folder).
    fn paste_into_dir(owner: HWND, target: &Path) {
        if filework::is_diagnostic() {
            return;
        }
        let result = reforge_shell::ops::clipboard_paste_into(owner, target);
        window::refresh_after(owner, &[]);
        window::refresh_clipboard();
        if let Err(e) = result
            && e.code() != windows::Win32::Foundation::E_ABORT
            && e.code().0 as u32 != 0x800704c7
        {
            eprintln!("paste into {}: {e}", target.display());
            reforge_win::namespace::show_error(owner, e.code().0);
        }
    }

    /// The selection a command of the item menu acts on, read after the menu closed. It never
    /// looks at the pointer again: the open menu pumps messages, the live list may have moved
    /// rows meanwhile, and the same screen point can then lie on another item.
    fn chosen_selection() -> Option<(Vec<PathBuf>, PathBuf, POINT)> {
        window::menu_snapshot(None)
    }

    pub fn show_list_menu(owner: HWND, client: Option<(i32, i32)>) {
        filework::finish_rename(false);
        // A pointer click with Shift held keeps the classic shell menu. A key (Shift+F10, the menu
        // key) opens the same new-style menu as a right click, with the access key badges.
        if client.is_some() && shift_held() {
            filework::show_menu(owner, client);
            return;
        }
        let by_key = client.is_none();
        // Update selection on right-click just like classic Explorer.
        let info = with_app(|app| {
            let mut group_header = None;
            if let Some((x, y)) = client {
                // Beside a name counts as empty space: the folder's own menu.
                let rx = x + crate::frame::CONTENT_X;
                let ry = y + app.fullscreen.top_shift();
                if let Some(gidx) = app.view().group_header_at(rx, ry, app.layout) {
                    app.view_mut().select_group(gidx);
                    let collapsed = app.view().is_group_collapsed(gidx);
                    group_header = Some(GroupHeaderContext { gidx, collapsed });
                } else {
                    let blank = app.view().name_blank_at(rx, ry, app.layout).is_some();
                    if let Some(i) = app.view().item_at(rx, ry, app.layout).filter(|_| !blank) {
                        if !app.view().selection.rows.contains(&i) {
                            let layout = app.layout;
                            app.view_mut().select(i, layout);
                        } else {
                            // The clicked item leads the menu: its icon, its picture commands.
                            app.view_mut().selection.focus = Some(i);
                        }
                    } else {
                        app.view_mut().selection.deselect();
                    }
                }
            }
            let view = app.view();
            let count = view.selection.rows.len();
            let is_this_pc = view.this_pc.is_some();
            let is_search = view.search.is_some();
            let has_clipboard_files = reforge_shell::ops::clipboard_has_files();
            let fs_dir = if let Some(ns) = &view.namespace {
                ns.data.writable_path.clone()
            } else if !is_this_pc && !is_search && !view.dir.is_empty() {
                Some(view.dir.clone())
            } else {
                None
            };
            let current_loc = app.tabs[app.active].history.current().clone();
            let view_mode = view.view_mode;
            let sort = view.sort;

            if count > 0 {
                let first = *view.selection.rows.iter().next().unwrap_or(&0);
                let (single_is_dir, single_is_zip, single_path, single_loc) = if count == 1 {
                    if let Some(drives) = &view.this_pc {
                        let root = drives.get(first).map(|d| d.root.clone());
                        (
                            true,
                            false,
                            root.clone().map(PathBuf::from),
                            root.map(|r| Location::folder(&r)),
                        )
                    } else if let Some(ns) = &view.namespace {
                        let item = ns.row(first);
                        let is_dir = item.attrs & 0x10 != 0;
                        let path = item.filesystem.clone().map(PathBuf::from);
                        let is_zip = !is_dir
                            && item
                                .filesystem
                                .as_deref()
                                .is_some_and(|p| p.to_ascii_lowercase().ends_with(".zip"));
                        let loc = item
                            .filesystem
                            .as_deref()
                            .map(Location::folder)
                            .unwrap_or_else(|| Location::Shell(item.id.clone()));
                        (is_dir, is_zip, path, Some(loc))
                    } else {
                        let is_dir = view.listing.entry(first).is_dir();
                        let path = PathBuf::from(view.full_path(first));
                        let is_zip = !is_dir
                            && path
                                .extension()
                                .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
                        let loc = Location::folder(&path.to_string_lossy());
                        (is_dir, is_zip, Some(path), Some(loc))
                    }
                } else {
                    (false, false, None, None)
                };

                let (can_copy, can_cut, can_rename, can_delete, read_only) =
                    if let Some(ns) = &view.namespace {
                        let caps = view
                            .selection
                            .rows
                            .iter()
                            .fold(u32::MAX, |acc, &i| acc & ns.row(i).capabilities);
                        (
                            caps & 1 != 0,
                            caps & 2 != 0,
                            caps & 0x10 != 0,
                            caps & 0x20 != 0,
                            false,
                        )
                    } else if is_this_pc {
                        (false, false, false, false, true)
                    } else {
                        (true, true, true, true, false)
                    };

                let has_paths = single_path.is_some()
                    || view.namespace.as_ref().map_or(!is_this_pc, |ns| {
                        view.selection
                            .rows
                            .iter()
                            .any(|&i| ns.row(i).filesystem.is_some())
                    });

                let single_is_lnk = !single_is_dir
                    && single_path.as_deref().is_some_and(|p| {
                        p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
                    });
                let lnk_opens_folder = single_is_lnk
                    && single_path.as_deref().is_some_and(|p| {
                        reforge_win::popup::resolve_shortcut_target(&p.to_string_lossy())
                            .is_some_and(|t| Path::new(&t).is_dir())
                    });
                let single_is_exe = !single_is_dir
                    && single_path.as_deref().is_some_and(|p| {
                        p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                    });
                // The program that opens the file, for the icon beside "Öffnen".
                let open_icon = (count == 1 && !single_is_dir && !single_is_zip && !single_is_lnk)
                    .then_some(single_path.as_deref())
                    .flatten()
                    .and_then(|p| reforge_win::item_props::open_app_icon(&p.to_string_lossy()));
                let single_is_image = !single_is_dir
                    && single_path
                        .as_deref()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        .is_some_and(crate::commandbar::is_wallpaper_image);

                // Dynamic "Öffnen mit" handlers for a single file with an extension.
                let open_with_apps: Vec<OpenWithRow> = if count == 1
                    && !folder_like_flag(single_is_dir, single_is_lnk)
                {
                    single_path
                        .as_deref()
                        .and_then(reforge_win::open_with::extension_from_path)
                        .map(|ext| {
                            let mut apps = reforge_win::open_with::enumerate_open_with(&ext);
                            // Stock lists the default program first.
                            if let Some(default) = reforge_win::item_props::default_app_name(&ext) {
                                apps.sort_by_key(|app| !app.ui_name.eq_ignore_ascii_case(&default));
                            }
                            apps.into_iter()
                                .map(|app| {
                                    let icon = reforge_win::open_with::load_app_small_icon(&app);
                                    OpenWithRow {
                                        handler_name: app.name,
                                        label: app.ui_name,
                                        icon,
                                    }
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };

                let selection_has_dir = view.selection.rows.iter().any(|&i| {
                    if view.this_pc.is_some() {
                        true
                    } else {
                        view.listing.entry(i).is_dir()
                    }
                });
                let focus_is_image = count > 1
                    && view.selection.focus.is_some_and(|i| {
                        !view.listing.entry(i).is_dir()
                            && crate::commandbar::is_wallpaper_image(&view.listing.name(i))
                    });
                // Stock sets the clicked picture as background, not the first selected item.
                let single_path = single_path.or_else(|| {
                    focus_is_image
                        .then(|| {
                            view.selection
                                .focus
                                .map(|i| PathBuf::from(view.full_path(i)))
                        })
                        .flatten()
                });
                // A drive of "Dieser PC": copy and rename are offered, the rest is not.
                let single_is_drive = is_this_pc && count == 1 && single_path.is_some();
                let (can_copy, can_rename, read_only) = if single_is_drive {
                    (true, true, false)
                } else {
                    (can_copy, can_rename, read_only)
                };
                let ctx = ItemMenuContext {
                    selection_has_dir,
                    focus_is_image,
                    count,
                    single_is_dir,
                    single_is_reparse: count == 1
                        && view.this_pc.is_none()
                        && view.namespace.as_ref().map_or_else(
                            || view.listing.entry(first).attrs & 0x0400 != 0,
                            |ns| ns.row(first).attrs & 0x0400 != 0,
                        ),
                    single_is_zip,
                    single_is_lnk,
                    lnk_opens_folder,
                    single_is_exe,
                    single_is_image,
                    open_icon,
                    store_icon: (!open_with_apps.is_empty())
                        .then(|| {
                            reforge_win::item_props::shell_small_icon(
                                "shell:AppsFolder\\Microsoft.WindowsStore_8wekyb3d8bbwe!App",
                            )
                        })
                        .flatten(),
                    open_with_apps,
                    read_only,
                    can_copy,
                    can_cut,
                    can_rename,
                    can_delete,
                    has_paths,
                    has_properties: true,
                    single_is_drive,
                    can_paste: has_clipboard_files,
                    drive_rows: Vec::new(),
                    group_header,
                };
                (
                    Some(ctx),
                    None,
                    single_path,
                    single_loc,
                    fs_dir,
                    current_loc,
                )
            } else {
                let can_create = fs_dir.is_some() && !is_search && !is_this_pc;
                let can_paste = can_create && has_clipboard_files;
                let ctx = BackgroundMenuContext {
                    has_clipboard_files,
                    can_create,
                    can_paste,
                    has_fs_dir: fs_dir.is_some(),
                    has_properties: location_has_properties(&current_loc),
                    view_mode,
                    sort,
                    group_by: view.group_by,
                    undo_what: reforge_shell::undo::newest_label().map(undo_word),
                    new_rows: Vec::new(),
                    this_pc: is_this_pc.then_some(view.this_pc_sort),
                };
                (None, Some(ctx), None, None, fs_dir, current_loc)
            }
        });

        let Some((mut item_ctx, mut bg_ctx, single_path, single_loc, fs_dir, current_loc)) = info
        else {
            return;
        };
        // The commands only a drive has come from the shell's own menu of the drive (its text,
        // its BitLocker state). That loads the menu handlers, so it is done once and kept.
        if let (Some(ctx), Some(root)) = (item_ctx.as_mut(), single_path.as_deref())
            && ctx.single_is_drive
        {
            ctx.drive_rows = drive_rows_for(owner, root);
        }
        // The "Neu" submenu comes from the shell, so it is read when the menu opens.
        let mut new_rows = NewMenuRows::empty();
        if let (Some(ctx), Some(dir)) = (bg_ctx.as_mut(), fs_dir.as_deref())
            && ctx.can_create
        {
            new_rows = NewMenuRows::load(Path::new(dir));
            ctx.new_rows = new_rows.rows.clone();
        }
        let point = screen_pt(owner, client);
        window::invalidate(owner);

        let spec = if let Some(ctx) = &item_ctx {
            build_item_menu(ctx)
        } else if let Some(ctx) = &bg_ctx {
            build_background_menu(ctx)
        } else {
            return;
        };

        let spec = crate::menu_keys::with_access_keys(spec).by_key(by_key);
        let chosen = flyout_menu::show(owner, point, false, spec);
        new_rows.release_icons();
        if let Some(ctx) = item_ctx.as_ref() {
            for handle in [ctx.open_icon, ctx.store_icon].into_iter().flatten() {
                reforge_win::item_props::destroy_icon(handle);
            }
            for row in &ctx.open_with_apps {
                if let Some(handle) = row.icon {
                    reforge_win::open_with::destroy_icon(handle);
                }
            }
        }
        let Ok(Some(cmd)) = chosen else {
            return;
        };

        match cmd {
            ID_GROUP_TOGGLE => {
                if let Some(gh) = item_ctx.as_ref().and_then(|c| c.group_header) {
                    with_app(|app| {
                        let layout = app.layout;
                        app.view_mut().set_group_collapsed(gh.gidx, !gh.collapsed);
                        app.view_mut().clamp_scroll(layout);
                    });
                    window::invalidate(owner);
                }
            }
            ID_GROUP_EXPAND_ALL => {
                with_app(|app| {
                    let layout = app.layout;
                    app.view_mut().expand_all_groups();
                    app.view_mut().clamp_scroll(layout);
                });
                window::invalidate(owner);
            }
            ID_GROUP_COLLAPSE_ALL => {
                with_app(|app| {
                    let layout = app.layout;
                    app.view_mut().collapse_all_groups();
                    app.view_mut().clamp_scroll(layout);
                });
                window::invalidate(owner);
            }
            ID_OPEN => {
                window::places::open(owner);
            }
            ID_OPEN_NEW_TAB => {
                if let Some(loc) = single_loc {
                    polish::open_tab(owner, loc);
                }
            }
            ID_OPEN_NEW_WINDOW => {
                if let Some(loc) = single_loc {
                    open_location_new_window(&loc);
                }
            }
            ID_OPEN_WITH_STORE => {
                if let Some(path) = single_path {
                    search_store_for(&path);
                }
            }
            ID_OPEN_WITH | ID_OPEN_WITH_OTHER => {
                if let Some(path) = single_path {
                    open_with(&path);
                }
            }
            ID_PIN_HOME | ID_PIN_START | ID_SHARE => {
                let verbs: &[&str] = match cmd {
                    ID_PIN_HOME => &["pintohome"],
                    ID_PIN_START => &["pintostartscreen"],
                    _ => &["ModernSharing", "Share"],
                };
                let drive_root = item_ctx
                    .as_ref()
                    .filter(|c| c.single_is_drive)
                    .and(single_path.as_deref());
                if let Some(root) = drive_root {
                    // A drive has no parent folder in the file system: ask the drive itself.
                    if !filework::is_diagnostic() {
                        for verb in verbs {
                            match reforge_shell::context_menu::invoke_item_verb(owner, root, verb) {
                                Ok(()) => break,
                                Err(e) => eprintln!("verb {verb}: {e}"),
                            }
                        }
                    }
                } else if !filework::is_diagnostic()
                    && let Some((paths, dir, _)) = chosen_selection()
                {
                    invoke_first_verb(owner, &paths, &dir, verbs);
                }
            }
            ID_COMPRESS_ZIP | ID_COMPRESS_7Z | ID_COMPRESS_TAR => {
                if !filework::is_diagnostic()
                    && let Some((paths, dir, _)) = chosen_selection()
                {
                    let format = match cmd {
                        ID_COMPRESS_ZIP => ArchiveFormat::Zip,
                        ID_COMPRESS_7Z => ArchiveFormat::SevenZip,
                        _ => ArchiveFormat::Tar,
                    };
                    compress(&paths, &dir, format);
                }
            }
            ID_COMPRESS_MORE => {
                if !filework::is_diagnostic()
                    && let Some((paths, _, _)) = chosen_selection()
                    && let Err(e) = reforge_shell::compress_more::open_archive_dialog(&paths)
                {
                    eprintln!("archive dialog: {e}");
                }
            }
            ID_UNDO => filework::undo(owner),
            ID_CUSTOMIZE => open_context_menu_settings(),
            ID_OPEN_FILE_LOCATION => {
                if let Some(path) = single_path
                    && let Some(target) =
                        reforge_win::popup::resolve_shortcut_target(&path.to_string_lossy())
                {
                    let target_path = Path::new(&target);
                    if let (Some(parent), Some(name)) = (
                        target_path.parent().filter(|p| !p.as_os_str().is_empty()),
                        target_path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned()),
                    ) {
                        window::navigate_to(
                            owner,
                            Location::folder(&parent.to_string_lossy()),
                            Some(name),
                            true,
                        );
                    } else {
                        window::navigate_to(owner, Location::folder(&target), None, true);
                    }
                }
            }
            ID_SET_WALLPAPER => {
                if !filework::is_diagnostic()
                    && let Some(path) = single_path
                    && let Err(e) = reforge_win::popup::set_wallpaper(&path)
                {
                    eprintln!("Wallpaper: {e}");
                }
            }
            ID_EXTRACT_ALL => {
                // The archive provider's own "Alle extrahieren" (its wizard).
                if !filework::is_diagnostic()
                    && let Some((paths, dir, _)) = chosen_selection()
                {
                    invoke_first_verb(owner, &paths, &dir, &["extract"]);
                }
            }
            ID_CUT => {
                filework::perform(owner, filework::Action::Cut, false);
                window::refresh_clipboard();
                window::invalidate(owner);
            }
            ID_COPY => {
                filework::perform(owner, filework::Action::Copy, false);
                window::refresh_clipboard();
                window::invalidate(owner);
            }
            ID_PASTE => {
                let target = item_ctx
                    .as_ref()
                    .filter(|c| c.count == 1 && (c.single_is_dir || c.single_is_drive))
                    .and(single_path.as_deref());
                if let Some(target) = target {
                    paste_into_dir(owner, target);
                } else {
                    filework::perform(owner, filework::Action::Paste, false);
                    window::refresh_clipboard();
                }
            }
            ID_RENAME => {
                filework::perform(owner, filework::Action::Rename, false);
            }
            ID_DELETE => {
                filework::perform(
                    owner,
                    filework::Action::Delete,
                    shift_held() || filework::is_diagnostic(),
                );
            }
            ID_COPY_PATH => polish::more_action(owner, &polish::More::CopyPath),
            ID_PROPERTIES => polish::more_action(owner, &polish::More::Properties),
            ID_REFRESH => window::cmd_refresh(owner),
            ID_OPEN_TERMINAL => {
                if let Some(dir) = fs_dir {
                    open_in_terminal(Path::new(&dir));
                }
            }
            ID_SHOW_MORE => {
                filework::show_menu(owner, client);
            }
            ID_SORT_NAME | ID_SORT_MODIFIED | ID_SORT_TYPE | ID_SORT_SIZE => {
                let col = match cmd {
                    ID_SORT_NAME => Column::Name,
                    ID_SORT_MODIFIED => Column::Modified,
                    ID_SORT_TYPE => Column::Type,
                    _ => Column::Size,
                };
                with_app(|app| {
                    let cur = app.view().sort;
                    let asc = if cur.0 == col {
                        cur.1
                    } else {
                        crate::view::ListView::default_sort_ascending(col)
                    };
                    window::sync_sort_and_save(owner, app, col, asc);
                });
                window::invalidate(owner);
            }
            ID_SORT_ASC | ID_SORT_DESC => {
                let asc = cmd == ID_SORT_ASC;
                with_app(|app| {
                    let col = app.view().sort.0;
                    window::sync_sort_and_save(owner, app, col, asc);
                });
                window::invalidate(owner);
            }
            cmd if (ID_VIEW_BASE..ID_VIEW_BASE + VIEW_MENU_ITEMS.len()).contains(&cmd) => {
                let mode = VIEW_MENU_ITEMS[cmd - ID_VIEW_BASE].0;
                with_app(|app| polish::view_choice(owner, app, polish::ViewChoice::Mode(mode)));
                window::invalidate(owner);
            }
            ID_ADD_NETWORK => add_network_location(),
            cmd if (ID_PC_SORT_BASE..ID_PC_SORT_BASE + 100).contains(&cmd) => {
                // The sort of the drive list of "Dieser PC".
                with_app(|app| {
                    let current = app.view().this_pc_sort;
                    if let Some(next) = crate::this_pc_sort::choose(cmd - ID_PC_SORT_BASE, current)
                    {
                        app.view_mut().this_pc_sort = next;
                        app.view_mut().show_this_pc();
                    }
                });
                window::invalidate(owner);
            }
            cmd if item_ctx.as_ref().is_some_and(|c| {
                (ID_DRIVE_ROW_BASE..ID_DRIVE_ROW_BASE + c.drive_rows.len()).contains(&cmd)
            }) =>
            {
                if !filework::is_diagnostic()
                    && let Some(root) = single_path.as_deref()
                    && let Some(row) = item_ctx
                        .as_ref()
                        .and_then(|c| c.drive_rows.get(cmd - ID_DRIVE_ROW_BASE))
                    && let Err(e) =
                        reforge_shell::context_menu::invoke_item_verb(owner, root, &row.verb)
                {
                    eprintln!("drive verb {}: {e}", row.verb);
                }
            }
            cmd => {
                if let Some(ow_idx) = item_ctx
                    .as_ref()
                    .and_then(|c| open_with_row_index(cmd, &c.open_with_apps))
                {
                    if !filework::is_diagnostic()
                        && let Some(path) = single_path.as_deref()
                        && let Some(row) =
                            item_ctx.as_ref().and_then(|c| c.open_with_apps.get(ow_idx))
                        && let Err(e) =
                            reforge_win::open_with::invoke_open_with(path, &row.handler_name)
                    {
                        eprintln!("open with {:?}: {e}", row.label);
                    }
                } else if let Some(group) =
                    crate::grouping::group_by_from_submenu_id(ID_GROUP_BASE, cmd)
                {
                    with_app(|app| window::set_group_by_and_save(owner, app, group));
                    window::invalidate(owner);
                } else if let Some(index) = new_row_index(cmd, &new_rows.rows)
                    && let Some(dir) = fs_dir.as_deref()
                {
                    create_new_item(owner, Path::new(dir), &new_rows.rows[index]);
                } else {
                    let _ = current_loc;
                }
            }
        }
    }

    /// Show the tab bar right-click menu WITHOUT touching list selection.
    pub fn show_tab_menu(owner: HWND, tab_idx: usize, screen_pos: POINT) {
        let Some(tab_count) = with_app(|app| app.tabs.len()) else {
            return;
        };
        if tab_idx >= tab_count {
            return;
        }
        let spec = build_tab_menu(tab_idx, tab_count);
        let Ok(Some(cmd)) = flyout_menu::show(owner, screen_pos, false, spec) else {
            return;
        };
        match cmd {
            ID_TAB_DUPLICATE => {
                let loc = with_app(|app| app.tabs[tab_idx].history.current().clone());
                if let Some(loc) = loc {
                    polish::open_tab(owner, loc);
                }
            }
            ID_TAB_CLOSE => window::tab_action(owner, crate::tabs::Hit::CloseTab(tab_idx)),
            ID_TAB_CLOSE_OTHERS => window::close_other_tabs(owner, tab_idx),
            ID_TAB_CLOSE_RIGHT => window::close_tabs_right(owner, tab_idx),
            _ => {}
        }
    }

    /// Show the navigation pane right-click menu WITHOUT touching list selection.
    pub fn show_nav_menu(owner: HWND, loc: Location, screen_pos: POINT) {
        let is_recycle_bin = match &loc {
            Location::Shell(s) => is_recycle_bin_location(s),
            _ => false,
        };
        let fs_path = match &loc {
            Location::Folder(p) => Some(p.clone()),
            _ => None,
        };
        let pinned = with_app(|app| app.frame.nav_is_pinned(&loc)).unwrap_or(false);
        // Drives have a path too, but stock's drive menu differs and was not measured.
        let folder = fs_path
            .as_ref()
            .filter(|p| p.trim_end_matches('\\').len() > 2)
            .map(PathBuf::from);
        let new_rows = folder
            .as_deref()
            .map_or_else(NewMenuRows::empty, NewMenuRows::load);
        let ctx = NavMenuContext {
            is_recycle_bin,
            has_path: folder.is_some(),
            has_properties: location_has_properties(&loc),
            pinned,
            can_paste: reforge_shell::ops::clipboard_has_files(),
            new_rows: new_rows.rows.clone(),
        };
        let spec = build_nav_menu(&ctx);
        let Ok(Some(cmd)) = flyout_menu::show(owner, screen_pos, false, spec) else {
            return;
        };
        if let Some(index) = new_row_index(cmd, &new_rows.rows)
            && let Some(dir) = folder.as_deref()
        {
            create_new_item(owner, dir, &new_rows.rows[index]);
            return;
        }
        match cmd {
            ID_PASTE => {
                if let Some(dir) = folder.as_deref() {
                    paste_into_dir(owner, dir);
                }
            }
            ID_COPY | ID_UNPIN_HOME | ID_PIN_HOME | ID_PIN_START | ID_COMPRESS_ZIP
            | ID_COMPRESS_7Z | ID_COMPRESS_TAR | ID_COMPRESS_MORE | ID_APP_EXTENSIONS
            | ID_CUSTOMIZE | ID_SHOW_MORE => {
                if filework::is_diagnostic() {
                    return;
                }
                let Some(path) = fs_path.map(PathBuf::from) else {
                    return;
                };
                let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
                let paths = vec![path];
                match cmd {
                    ID_COPY => {
                        if let Err(e) = reforge_shell::ops::clipboard_set(&paths, false) {
                            eprintln!("nav copy: {e}");
                        }
                        window::refresh_clipboard();
                    }
                    ID_UNPIN_HOME => invoke_first_verb(owner, &paths, &dir, &["unpinfromhome"]),
                    ID_PIN_HOME => invoke_first_verb(owner, &paths, &dir, &["pintohome"]),
                    ID_PIN_START => invoke_first_verb(owner, &paths, &dir, &["pintostartscreen"]),
                    ID_COMPRESS_ZIP => compress(&paths, &dir, ArchiveFormat::Zip),
                    ID_COMPRESS_7Z => compress(&paths, &dir, ArchiveFormat::SevenZip),
                    ID_COMPRESS_TAR => compress(&paths, &dir, ArchiveFormat::Tar),
                    ID_COMPRESS_MORE => {
                        if let Err(e) = reforge_shell::compress_more::open_archive_dialog(&paths) {
                            eprintln!("archive dialog: {e}");
                        }
                    }
                    ID_CUSTOMIZE => open_context_menu_settings(),
                    _ => {}
                }
            }
            ID_OPEN => {
                window::navigate_to(owner, loc, None, true);
            }
            ID_OPEN_NEW_TAB => {
                polish::open_tab(owner, loc);
            }
            ID_OPEN_NEW_WINDOW => {
                open_location_new_window(&loc);
            }
            ID_COPY_PATH => {
                if let Some(path) = fs_path {
                    let quoted = format!("\"{path}\"");
                    if let Err(e) = reforge_win::explorer_prefs::copy_unicode_text(owner, &quoted) {
                        eprintln!("nav copy path: {e}");
                    }
                    window::refresh_clipboard();
                }
            }
            ID_EMPTY_RECYCLE_BIN => {
                empty_recycle_bin(owner);
            }
            ID_PROPERTIES => {
                if filework::is_diagnostic() {
                    return;
                }
                let res = match &loc {
                    Location::ThisPc => reforge_win::explorer_prefs::file_properties(
                        owner,
                        "shell:MyComputerFolder",
                    ),
                    Location::Folder(p) => reforge_win::explorer_prefs::file_properties(owner, p),
                    Location::Shell(s) => {
                        reforge_win::explorer_prefs::shell_item_properties(owner, s)
                    }
                    Location::Search { .. } => Ok(()),
                };
                if let Err(e) = res {
                    eprintln!("nav properties: {e}");
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_label(spec: &MenuSpec, text: &str) -> bool {
        spec.entries
            .iter()
            .any(|e| matches!(e, MenuEntry::Item { label, .. } if label == text))
    }

    fn item(change: impl FnOnce(&mut ItemMenuContext)) -> MenuSpec {
        let mut ctx = ItemMenuContext {
            count: 1,
            can_copy: true,
            can_cut: true,
            can_rename: true,
            can_delete: true,
            has_paths: true,
            has_properties: true,
            ..Default::default()
        };
        change(&mut ctx);
        build_item_menu(&ctx)
    }

    fn labels(spec: &MenuSpec) -> Vec<String> {
        spec.entries
            .iter()
            .filter_map(|e| match e {
                MenuEntry::Item { label, .. } => Some(label.clone()),
                MenuEntry::Separator => None,
            })
            .collect()
    }

    fn strip_labels(spec: &MenuSpec) -> Vec<&str> {
        spec.quick_actions
            .iter()
            .map(|a| a.label.as_str())
            .collect()
    }

    /// The rows stock lists, measured on build 26300.10251 (de-DE), in order.
    #[test]
    fn item_menu_rows_match_stock_for_a_text_file() {
        let spec = item(|_| {});
        assert_eq!(
            labels(&spec),
            [
                "Öffnen",
                "Öffnen mit",
                "Als Pfad kopieren",
                "Komprimieren in",
                "Zu Favoriten hinzufügen",
                "Eigenschaften",
                "App-Erweiterungen",
                "Menü anpassen"
            ]
        );
        assert_eq!(
            strip_labels(&spec),
            [
                "Ausschneiden",
                "Kopieren",
                "Umbenennen",
                "Freigabe",
                "Löschen"
            ]
        );
        assert!(spec.labeled_strip);
        assert_eq!(spec.separator_heights, [9, 9]);
    }

    #[test]
    fn folder_menu_has_tab_window_and_pin_rows_and_no_share_button() {
        let spec = item(|c| c.single_is_dir = true);
        assert_eq!(
            labels(&spec),
            [
                "Öffnen",
                "In neuer Registerkarte öffnen",
                "In neuem Fenster öffnen",
                "Als Pfad kopieren",
                "Komprimieren in",
                "An Schnellzugriff anheften",
                "An \"Start\" anheften",
                "Eigenschaften",
                "App-Erweiterungen",
                "Menü anpassen"
            ]
        );
        assert_eq!(
            strip_labels(&spec),
            [
                "Ausschneiden",
                "Kopieren",
                "Einfügen",
                "Umbenennen",
                "Löschen"
            ]
        );
        assert!(!spec.quick_actions[2].enabled);
        let with_clip = item(|c| {
            c.single_is_dir = true;
            c.can_paste = true;
        });
        assert!(with_clip.quick_actions[2].enabled);
    }

    #[test]
    fn junction_folder_omits_compress_row() {
        let junction = item(|c| {
            c.single_is_dir = true;
            c.single_is_reparse = true;
        });
        assert_eq!(
            labels(&junction),
            [
                "Öffnen",
                "In neuer Registerkarte öffnen",
                "In neuem Fenster öffnen",
                "Als Pfad kopieren",
                "An Schnellzugriff anheften",
                "An \"Start\" anheften",
                "Eigenschaften",
                "App-Erweiterungen",
                "Menü anpassen"
            ]
        );
        // Normal folder and reparse-point file (e.g. file symlink) keep "Komprimieren in".
        let dir = item(|c| c.single_is_dir = true);
        assert!(labels(&dir).contains(&"Komprimieren in".to_string()));
        let file_symlink = item(|c| c.single_is_reparse = true);
        assert!(labels(&file_symlink).contains(&"Komprimieren in".to_string()));
    }

    #[test]
    fn image_zip_and_shortcut_menus_add_their_rows() {
        let img = item(|c| c.single_is_image = true);
        let at = |spec: &MenuSpec, text: &str| labels(spec).iter().position(|l| l == text);
        // The wallpaper row sits between "Komprimieren in" and the favourites row.
        assert!(at(&img, "Komprimieren in") < at(&img, "Als Desktophintergrund festlegen"));
        assert!(at(&img, "Als Desktophintergrund festlegen") < at(&img, "Zu Favoriten hinzufügen"));

        let zip = item(|c| c.single_is_zip = true);
        assert_eq!(
            labels(&zip),
            [
                "Öffnen",
                "Öffnen mit",
                "In neuer Registerkarte öffnen",
                "In neuem Fenster öffnen",
                "Alle extrahieren...",
                "Als Pfad kopieren",
                "Komprimieren in",
                "An \"Start\" anheften",
                "Zu Favoriten hinzufügen",
                "Eigenschaften",
                "App-Erweiterungen",
                "Menü anpassen"
            ]
        );
        assert!(strip_labels(&zip).contains(&"Freigabe"));

        let lnk = item(|c| {
            c.single_is_lnk = true;
            c.lnk_opens_folder = true;
        });
        assert_eq!(
            labels(&lnk),
            [
                "Öffnen",
                "In neuer Registerkarte öffnen",
                "In neuem Fenster öffnen",
                "Ordnerpfad öffnen",
                "Als Pfad kopieren",
                "Komprimieren in",
                "An Schnellzugriff anheften",
                "An \"Start\" anheften",
                "Eigenschaften",
                "App-Erweiterungen",
                "Menü anpassen"
            ]
        );
        assert!(strip_labels(&lnk).contains(&"Freigabe"));
        let file_lnk = item(|c| c.single_is_lnk = true);
        assert!(labels(&file_lnk).contains(&"Dateipfad öffnen".to_string()));
        assert!(!labels(&file_lnk).contains(&"In neuer Registerkarte öffnen".to_string()));
    }

    /// Stock's menu of a drive in "Dieser PC" (C: and X:, build 26300, de-DE).
    #[test]
    fn drive_menu_rows_match_stock() {
        let rows = drive_rows_from_verbs(&[
            ("open".into(), "Öffnen".into(), true),
            ("manage-bde".into(), "BitLocker verwalten".into(), true),
            ("format".into(), "&Formatieren...".into(), true),
        ]);
        let spec = item(|c| {
            c.single_is_drive = true;
            c.single_is_dir = true;
            c.can_copy = true;
            c.can_rename = true;
            c.has_paths = true;
            c.drive_rows = rows.clone();
        });
        assert_eq!(strip_labels(&spec), ["Kopieren", "Einfügen", "Umbenennen"]);
        assert_eq!(
            labels(&spec),
            [
                "Öffnen",
                "In neuer Registerkarte öffnen",
                "In neuem Fenster öffnen",
                "Formatieren...",
                "BitLocker verwalten",
                "An Schnellzugriff anheften",
                "An \"Start\" anheften",
                "Eigenschaften",
                "Menü anpassen",
            ]
        );
    }

    /// Stock's background menu of "Dieser PC" (build 26300, de-DE).
    #[test]
    fn this_pc_background_menu_rows_match_stock() {
        let spec = build_background_menu(&BackgroundMenuContext {
            has_clipboard_files: true,
            can_create: false,
            can_paste: false,
            has_fs_dir: false,
            has_properties: true,
            view_mode: ViewMode::LargeIcons,
            sort: (ColumnId::Name, true),
            group_by: crate::grouping::GroupBy::None,
            undo_what: Some("Verschieben"),
            new_rows: Vec::new(),
            this_pc: Some(crate::this_pc_sort::PcSort::default()),
        });
        assert_eq!(
            labels(&spec),
            [
                "Ansicht",
                "Sortieren nach",
                "Gruppieren nach",
                "Aktualisieren",
                "Netzwerkadresse hinzufügen",
                "Verschieben rückgängig machen",
                "Eigenschaften",
                "App-Erweiterungen",
                "Menü anpassen",
            ]
        );
    }

    #[test]
    fn multi_select_has_no_single_item_rows_and_can_rename() {
        // Measured on stock with a folder and three files selected (2026-12-23).
        let multi = item(|c| {
            c.count = 3;
            c.single_is_lnk = true;
            c.single_is_image = false;
            c.focus_is_image = true;
            c.selection_has_dir = true;
        });
        let strip: Vec<usize> = multi.quick_actions.iter().map(|a| a.id).collect();
        assert_eq!(strip, [ID_CUT, ID_COPY, ID_RENAME, ID_DELETE]);
        assert!(multi.quick_actions.iter().all(|a| a.enabled));
        let rows = labels(&multi);
        assert!(rows.contains(&"Als Desktophintergrund festlegen".to_string()));
        for single_only in [
            "Öffnen mit",
            "Dateipfad öffnen",
            "In neuer Registerkarte öffnen",
            "An \"Start\" anheften",
        ] {
            assert!(!rows.contains(&single_only.to_string()), "{single_only}");
        }
        let files_only = item(|c| c.count = 3);
        assert!(files_only.quick_actions.iter().any(|a| a.id == ID_SHARE));
    }

    #[test]
    fn item_menu_read_only_disables_mutating_strip_buttons() {
        let spec = item(|c| {
            c.single_is_dir = true;
            c.read_only = true;
            c.can_copy = false;
        });
        for action in &spec.quick_actions {
            assert!(!action.enabled, "{}", action.label);
        }
    }

    #[test]
    fn the_extension_row_leads_to_the_classic_menu() {
        let spec = item(|_| {});
        let Some(MenuEntry::Item {
            submenu: Some(entries),
            ..
        }) = spec
            .entries
            .iter()
            .find(|e| matches!(e, MenuEntry::Item { label, .. } if label == "App-Erweiterungen"))
        else {
            panic!("no App-Erweiterungen submenu");
        };
        assert!(entries.iter().any(|e| matches!(
            e,
            MenuEntry::Item { id, .. } if *id == ID_SHOW_MORE
        )));
    }

    #[test]
    fn compress_names_come_from_tar_arguments() {
        let args = compress_arguments(
            Path::new("/work/Bericht.zip"),
            &[PathBuf::from("/work/Bericht.txt")],
        );
        let args: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            [
                "-a",
                "-c",
                "-f",
                "/work/Bericht.zip",
                "-C",
                "/work",
                "Bericht.txt"
            ]
        );
        assert_eq!(ArchiveFormat::SevenZip.extension(), "7z");
        assert_eq!(ArchiveFormat::Tar.extension(), "tar");
    }

    #[test]
    fn undo_words_follow_the_journal_labels() {
        assert_eq!(undo_word("rename"), "Umbenennen");
        assert_eq!(undo_word("move"), "Verschieben");
        assert_eq!(undo_word("copy"), "Kopieren");
        assert_eq!(undo_word("new folder"), "Neu");
        assert_eq!(undo_word("delete"), "Löschen");
    }

    fn background(undo_what: Option<&'static str>, clipboard: bool) -> MenuSpec {
        build_background_menu(&BackgroundMenuContext {
            has_clipboard_files: clipboard,
            can_create: true,
            can_paste: clipboard,
            has_fs_dir: true,
            has_properties: true,
            view_mode: ViewMode::LargeIcons,
            sort: (ColumnId::Size, false),
            group_by: crate::grouping::GroupBy::Type,
            undo_what,
            new_rows: Vec::new(),
            this_pc: None,
        })
    }

    #[test]
    fn background_menu_rows_match_stock() {
        let spec = background(Some("Umbenennen"), false);
        assert!(spec.quick_actions.is_empty());
        assert_eq!(
            labels(&spec),
            [
                "Ansicht",
                "Sortieren nach",
                "Gruppieren nach",
                "Aktualisieren",
                "Umbenennen rückgängig machen",
                "Neu",
                "Eigenschaften",
                "App-Erweiterungen",
                "Menü anpassen"
            ]
        );
        // Nothing to undo and files on the clipboard: no undo row, "Einfügen" in the strip.
        let other = background(None, true);
        let rows = labels(&other);
        assert!(!rows.iter().any(|r| r.contains("rückgängig")));
        assert!(!rows.contains(&"Einfügen".to_string()));
        assert_eq!(strip_labels(&other), ["Einfügen"]);
        assert!(other.inline_strip);

        // Ansicht checks Große Symbole (index 1)
        if let MenuEntry::Item {
            submenu: Some(view_sub),
            ..
        } = &spec.entries[0]
        {
            assert_eq!(view_sub.len(), 8);
            assert!(view_sub[1].is_checked());
            assert!(!view_sub[5].is_checked());
        } else {
            panic!("missing Ansicht submenu");
        }
        // Sortieren nach checks Größe (index 3) and Absteigend (index 6)
        if let MenuEntry::Item {
            submenu: Some(sort_sub),
            ..
        } = &spec.entries[1]
        {
            assert!(sort_sub[3].is_checked());
            assert!(sort_sub[6].is_checked());
        } else {
            panic!("missing Sortieren nach submenu");
        }
        // Gruppieren nach checks Typ (index 2) and includes (Keine) at index 8 while grouped.
        if let MenuEntry::Item {
            label,
            submenu: Some(group_sub),
            ..
        } = &spec.entries[2]
        {
            assert_eq!(label, "Gruppieren nach");
            assert_eq!(group_sub.len(), 9);
            assert!(group_sub[2].is_checked());
            assert!(!group_sub[0].is_checked());
            assert!(!group_sub[8].is_checked());
        } else {
            panic!("missing Gruppieren nach submenu");
        }
        // Ungrouped background context menu has the 8 properties and NO (Keine).
        let ungrouped = build_background_menu(&BackgroundMenuContext {
            has_clipboard_files: false,
            can_create: true,
            can_paste: false,
            has_fs_dir: true,
            has_properties: true,
            view_mode: ViewMode::Details,
            sort: (ColumnId::Name, true),
            group_by: crate::grouping::GroupBy::None,
            undo_what: None,
            new_rows: Vec::new(),
            this_pc: None,
        });
        if let MenuEntry::Item {
            label,
            submenu: Some(group_sub),
            ..
        } = &ungrouped.entries[2]
        {
            assert_eq!(label, "Gruppieren nach");
            assert_eq!(group_sub.len(), 8);
            assert!(group_sub.iter().all(|e| !e.is_checked()));
        } else {
            panic!("missing ungrouped Gruppieren nach submenu");
        }
    }

    #[test]
    fn tab_and_nav_menus_enable_flags() {
        let single_tab = build_tab_menu(0, 1);
        assert_eq!(
            labels(&single_tab),
            [
                "Tab schließen",
                "Andere Tabs schließen",
                "Tabs rechts schließen",
                "Registerkarte duplizieren",
            ]
        );
        assert_eq!(single_tab.entries.len(), 4);
        assert!(matches!(
            single_tab.entries[0],
            MenuEntry::Item { enabled: true, .. }
        ));
        assert!(matches!(
            single_tab.entries[1],
            MenuEntry::Item { enabled: false, .. }
        ));
        assert!(matches!(
            single_tab.entries[2],
            MenuEntry::Item { enabled: false, .. }
        ));
        assert!(matches!(
            single_tab.entries[3],
            MenuEntry::Item { enabled: true, .. }
        ));

        let mid_tab = build_tab_menu(1, 3);
        assert!(matches!(
            mid_tab.entries[1],
            MenuEntry::Item { enabled: true, .. }
        ));
        assert!(matches!(
            mid_tab.entries[2],
            MenuEntry::Item { enabled: true, .. }
        ));

        let right_tab = build_tab_menu(2, 3);
        assert!(matches!(
            right_tab.entries[1],
            MenuEntry::Item { enabled: true, .. }
        ));
        assert!(matches!(
            right_tab.entries[2],
            MenuEntry::Item { enabled: false, .. }
        ));

        let bin_nav = build_nav_menu(&NavMenuContext {
            pinned: false,
            can_paste: false,
            new_rows: Vec::new(),
            is_recycle_bin: true,
            has_path: false,
            has_properties: true,
        });
        assert!(find_label(&bin_nav, "Papierkorb leeren"));
        assert!(!find_label(&bin_nav, "Als Pfad kopieren"));
        let normal_nav = build_nav_menu(&NavMenuContext {
            pinned: false,
            can_paste: false,
            new_rows: Vec::new(),
            is_recycle_bin: false,
            has_path: true,
            has_properties: true,
        });
        assert!(!find_label(&normal_nav, "Papierkorb leeren"));
        assert!(find_label(&normal_nav, "Als Pfad kopieren"));
        assert_eq!(strip_labels(&normal_nav), ["Kopieren", "Einfügen"]);
        assert!(normal_nav.quick_actions[0].enabled);
        assert!(!normal_nav.quick_actions[1].enabled);

        let nav_with_clip = build_nav_menu(&NavMenuContext {
            pinned: true,
            can_paste: true,
            new_rows: Vec::new(),
            is_recycle_bin: false,
            has_path: true,
            has_properties: true,
        });
        assert_eq!(strip_labels(&nav_with_clip), ["Kopieren", "Einfügen"]);
        assert!(nav_with_clip.quick_actions[1].enabled);
    }

    #[test]
    fn new_menu_and_collision_numbering() {
        let rows = vec![
            NewRow {
                label: "Ordner".into(),
                offset: 1,
                icon: None,
                is_folder: true,
            },
            NewRow {
                label: "Textdokument".into(),
                offset: 6,
                icon: Some(7),
                is_folder: false,
            },
        ];
        let menu = build_new_menu(&rows);
        assert_eq!(menu.entries.len(), 2);
        assert!(find_label(&menu, "Ordner"));
        assert!(find_label(&menu, "Textdokument"));
        assert_eq!(new_row_index(ID_NEW_ITEM_BASE + 1, &rows), Some(1));
        assert_eq!(new_row_index(ID_NEW_ITEM_BASE + 2, &rows), None);
        assert_eq!(new_row_index(ID_NEW_ITEM_BASE - 1, &rows), None);
        assert_eq!(strip_mnemonic("&Ordner"), "Ordner");
        assert_eq!(strip_mnemonic("&Verknüpfung"), "Verknüpfung");
        assert_eq!(strip_mnemonic("Bitmap-Bild"), "Bitmap-Bild");
        assert_eq!(strip_mnemonic("Tom && Jerry"), "Tom & Jerry");

        assert_eq!(
            unique_new_file_name_with("Neues Textdokument", "txt", |_| false),
            "Neues Textdokument.txt"
        );
        assert_eq!(
            unique_new_file_name_with("Neues Textdokument", "txt", |n| {
                n == "Neues Textdokument.txt" || n == "Neues Textdokument (2).txt"
            }),
            "Neues Textdokument (3).txt"
        );
        assert!(is_recycle_bin_location("shell:RecycleBinFolder"));
        assert!(is_recycle_bin_location(
            "::{645FF040-5081-101B-9F08-00AA002F954E}"
        ));
        assert!(is_recycle_bin_location(
            "pidl:14001f7840f05f6481501b109f0800aa002f954e0000"
        ));
        assert!(!is_recycle_bin_location("C:\\Temp"));
    }

    #[test]
    fn open_with_submenu_lists_apps_then_separator_then_other() {
        let apps = vec![
            OpenWithRow {
                handler_name: "notepad.exe".into(),
                label: "Editor".into(),
                icon: Some(11),
            },
            OpenWithRow {
                handler_name: "code.exe".into(),
                label: "Visual Studio Code".into(),
                icon: None,
            },
        ];
        let spec = item(|c| c.open_with_apps = apps.clone());
        let Some(MenuEntry::Item {
            submenu: Some(sub), ..
        }) = spec
            .entries
            .iter()
            .find(|e| matches!(e, MenuEntry::Item { label, .. } if label == "Öffnen mit"))
        else {
            panic!("missing Öffnen mit submenu");
        };
        assert_eq!(sub.len(), 4);
        assert!(
            matches!(&sub[0], MenuEntry::Item { id, label, .. } if *id == ID_OPEN_WITH_APP_BASE && label == "Editor")
        );
        assert!(
            matches!(&sub[1], MenuEntry::Item { id, label, .. } if *id == ID_OPEN_WITH_APP_BASE + 1 && label == "Visual Studio Code")
        );
        assert!(matches!(&sub[2], MenuEntry::Item { id, .. } if *id == ID_OPEN_WITH_STORE));
        assert!(
            matches!(&sub[3], MenuEntry::Item { id, label, .. } if *id == ID_OPEN_WITH_OTHER && label == "Andere App auswählen")
        );
        assert_eq!(open_with_row_index(ID_OPEN_WITH_APP_BASE, &apps), Some(0));
        assert_eq!(
            open_with_row_index(ID_OPEN_WITH_APP_BASE + 1, &apps),
            Some(1)
        );
        assert_eq!(open_with_row_index(ID_OPEN_WITH_APP_BASE + 2, &apps), None);
        assert_eq!(open_with_row_index(ID_OPEN_WITH_OTHER, &apps), None);

        let empty = build_open_with_entries(&[], None);
        assert_eq!(empty.len(), 2);
        assert!(matches!(&empty[1], MenuEntry::Item { id, .. } if *id == ID_OPEN_WITH_OTHER));
    }

    #[test]
    fn group_header_menu_expanded_and_collapsed_match_stock() {
        // Measured on stock build 26300 (de-DE, `grphdr-rclick-stock.png`): 11 files in
        // "Anfang der Woche".
        let expanded = item(|c| {
            c.count = 11;
            c.group_header = Some(GroupHeaderContext {
                gidx: 2,
                collapsed: false,
            });
        });
        assert_eq!(
            strip_labels(&expanded),
            [
                "Ausschneiden",
                "Kopieren",
                "Umbenennen",
                "Freigabe",
                "Löschen",
            ]
        );
        assert_eq!(
            labels(&expanded),
            [
                "Gruppe reduzieren",
                "Alle Gruppen expandieren",
                "Alle Gruppen reduzieren",
                "Öffnen",
                "Als Pfad kopieren",
                "Komprimieren in",
                "Zu Favoriten hinzufügen",
                "Eigenschaften",
                "App-Erweiterungen",
                "Menü anpassen",
            ]
        );
        assert_eq!(expanded.separator_heights, [9, 9, 9]);
        assert!(matches!(expanded.entries[3], MenuEntry::Separator));
        assert!(matches!(expanded.entries[9], MenuEntry::Separator));
        assert!(matches!(expanded.entries[11], MenuEntry::Separator));
        assert!(matches!(
            &expanded.entries[0],
            MenuEntry::Item {
                id,
                shortcut: Some(sc),
                vicon: Some(MenuIcon::Ctx(CtxIcon::GroupCollapse)),
                ..
            } if *id == ID_GROUP_TOGGLE && sc == "Links"
        ));
        assert!(matches!(
            &expanded.entries[1],
            MenuEntry::Item {
                id,
                vicon: Some(MenuIcon::Ctx(CtxIcon::GroupExpandAll)),
                ..
            } if *id == ID_GROUP_EXPAND_ALL
        ));
        assert!(matches!(
            &expanded.entries[2],
            MenuEntry::Item {
                id,
                vicon: Some(MenuIcon::Ctx(CtxIcon::GroupCollapseAll)),
                ..
            } if *id == ID_GROUP_COLLAPSE_ALL
        ));

        // Collapsed group swaps the first entry to "Gruppe erweitern" with shortcut "Rechts".
        let collapsed = item(|c| {
            c.count = 11;
            c.group_header = Some(GroupHeaderContext {
                gidx: 2,
                collapsed: true,
            });
        });
        assert!(matches!(
            &collapsed.entries[0],
            MenuEntry::Item {
                id,
                label,
                shortcut: Some(sc),
                vicon: Some(MenuIcon::Ctx(CtxIcon::GroupExpand)),
                ..
            } if *id == ID_GROUP_TOGGLE && label == "Gruppe erweitern" && sc == "Rechts"
        ));

        // Group containing a directory omits "Freigabe" from the top strip while keeping
        // the three group entries.
        let with_dir = item(|c| {
            c.count = 3;
            c.selection_has_dir = true;
            c.group_header = Some(GroupHeaderContext {
                gidx: 0,
                collapsed: false,
            });
        });
        assert_eq!(
            strip_labels(&with_dir),
            ["Ausschneiden", "Kopieren", "Umbenennen", "Löschen"]
        );
        assert_eq!(
            labels(&with_dir)[..3],
            [
                "Gruppe reduzieren",
                "Alle Gruppen expandieren",
                "Alle Gruppen reduzieren",
            ]
        );
    }

    #[test]
    fn no_em_dash_in_context_menu_ui() {
        assert!(!include_str!("context_menu_ui.rs").contains('\u{2014}'));
    }
}
