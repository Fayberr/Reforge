//! Selection, tab history, display preferences and native Explorer commands.

use crate::{nav::Location, selection::Selection};
use std::collections::VecDeque;

const CLOSED_TAB_LIMIT: usize = 20;

#[derive(Default)]
pub(crate) struct ClosedTabs(VecDeque<Location>);

impl ClosedTabs {
    pub(crate) fn push(&mut self, location: Location) {
        if self.0.len() == CLOSED_TAB_LIMIT {
            self.0.pop_front();
        }
        self.0.push_back(location);
    }

    pub(crate) fn pop(&mut self) -> Option<Location> {
        self.0.pop_back()
    }
}

fn format_paths(paths: &[String]) -> String {
    paths
        .iter()
        .map(|path| format!("\"{path}\""))
        .collect::<Vec<_>>()
        .join("\r\n")
}

pub(crate) fn display_name(name: &str, directory: bool, show_extensions: bool) -> &str {
    if !directory
        && let Some((stem, ext)) = name.rsplit_once('.')
        && !stem.is_empty()
        && !ext.is_empty()
        && (!show_extensions || ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("url"))
    {
        return stem;
    }
    name
}

pub(crate) fn entry_visible(
    entry: &reforge_shell::Entry,
    show_hidden: bool,
    show_super_hidden: bool,
) -> bool {
    if entry.is_super_hidden() {
        show_super_hidden
    } else if entry.is_hidden() {
        show_hidden
    } else {
        true
    }
}

fn invert(selection: &mut Selection, len: usize) {
    selection.rows = (0..len).filter(|i| !selection.rows.contains(i)).collect();
    selection.focus = selection
        .focus
        .filter(|&i| i < len)
        .or_else(|| selection.rows.first().copied());
    selection.reset_anchor();
}

pub(crate) fn selected_bytes(
    indices: impl IntoIterator<Item = usize>,
    listing: &reforge_shell::Listing,
) -> Option<u64> {
    let mut total: Option<u64> = None;
    for i in indices {
        let entry = listing.entry(i);
        if entry.is_dir() {
            return None;
        }
        total = Some(total.unwrap_or(0).saturating_add(entry.size));
    }
    total
}

#[cfg(windows)]
pub(crate) use native::*;

#[cfg(windows)]
mod native {
    use super::*;
    use crate::{
        filework,
        flyout_menu::{self, MenuEntry, MenuSpec},
        launch,
        menu_icons::CtxIcon,
        more_overflow, nav,
        settings::{Settings, ViewMode},
        tabs::Hit,
        window::{self, App, with_app},
    };
    use reforge_win::explorer_prefs::{self, ExplorerPreferences};
    use std::{
        cell::{Cell, RefCell},
        path::PathBuf,
        sync::mpsc,
    };
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) struct Visibility {
        pub(crate) hidden: bool,
        pub(crate) extensions: bool,
        pub(crate) super_hidden: bool,
        pub(crate) nav_pane: bool,
        pub(crate) compact: bool,
        pub(crate) checkboxes: bool,
    }

    impl Default for Visibility {
        fn default() -> Self {
            Self {
                hidden: true,
                extensions: true,
                super_hidden: false,
                nav_pane: true,
                compact: false,
                checkboxes: false,
            }
        }
    }

    pub(crate) fn visibility(settings: &Settings, system: ExplorerPreferences) -> Visibility {
        Visibility {
            hidden: settings.show_hidden.or(system.show_hidden).unwrap_or(true),
            extensions: settings
                .show_extensions
                .or(system.show_extensions)
                .unwrap_or(true),
            super_hidden: system.show_super_hidden.unwrap_or(false),
            nav_pane: settings.show_nav_pane.unwrap_or(true),
            compact: settings
                .compact_view
                .or(system.compact_view)
                .unwrap_or(false),
            checkboxes: settings
                .item_checkboxes
                .or(system.item_checkboxes)
                .unwrap_or(false),
        }
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) enum ViewChoice {
        Mode(ViewMode),
        Preview,
        DetailsPane,
        Extensions,
        Hidden,
        NavPane,
        Compact,
        CheckBoxes,
    }

    pub(crate) enum More {
        ExtractArchive,
        Undo,
        PinHome,
        Compress,
        Options,
        All,
        Clear,
        Invert,
        CopyPath,
        Properties,
        NewWindow,
    }

    const ID_MORE_ALL: usize = 1;
    const ID_MORE_CLEAR: usize = 2;
    const ID_MORE_INVERT: usize = 3;
    const ID_MORE_COPY_PATH: usize = 4;
    const ID_MORE_PROPERTIES: usize = 5;
    const ID_MORE_NEW_WINDOW: usize = 6;
    const ID_MORE_EXTRACT: usize = 7;
    const ID_MORE_UNDO: usize = 8;
    const ID_MORE_PIN: usize = 9;
    const ID_MORE_OPTIONS: usize = 10;
    const ID_MORE_COMPRESS: usize = 11;

    /// What the "Weitere Optionen" menu depends on.
    #[derive(Clone, Copy, Default)]
    struct MoreState {
        /// Files or folders are selected (the menu then offers actions on them).
        has_selection: bool,
        /// Exactly one folder is selected (it can be pinned to Quick access).
        single_dir: bool,
        has_paths: bool,
        has_properties: bool,
        is_zip: bool,
        can_undo: bool,
    }

    pub(crate) fn build_more_menu() -> windows::core::Result<MenuSpec> {
        Ok(build_more_menu_for(
            MoreState {
                has_selection: true,
                has_paths: true,
                has_properties: true,
                can_undo: true,
                ..MoreState::default()
            },
            Vec::new(),
        ))
    }

    /// Build (and cache) a desaturated, dimmed 16x16 `HICON` from a `CtxIcon` sprite so disabled
    /// menu entries such as `Rückgängig` do not paint bright accent pixels.
    fn dimmed_ctx_hicon(icon: CtxIcon) -> Option<isize> {
        use std::collections::HashMap;
        use windows::Win32::Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
            DeleteObject, GetDC, ReleaseDC,
        };
        use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};

        thread_local! {
            static CACHE: RefCell<HashMap<CtxIcon, isize>> = RefCell::new(HashMap::new());
        }
        if let Some(h) = CACHE.with(|c| c.borrow().get(&icon).copied()) {
            return (h != 0).then_some(h);
        }

        let pixels = icon.pixels();
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = 16;
        // Top-down 32-bit BGRA DIB so row 0 matches pixel index 0..16.
        bi.bmiHeader.biHeight = -16;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB.0;

        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        // SAFETY: creating a 16x16 top-down DIB section and monochrome mask for an owned HICON
        // cached for the lifetime of this UI thread. All GDI temporary bitmaps are deleted after
        // CreateIconIndirect copies their bits.
        let handle = unsafe {
            let hdc = GetDC(None);
            let hbm_color = CreateDIBSection(Some(hdc), &bi, DIB_RGB_COLORS, &mut bits, None, 0);
            let _ = ReleaseDC(None, hdc);
            let Ok(hbm_color) = hbm_color else {
                return None;
            };
            if bits.is_null() {
                let _ = DeleteObject(hbm_color.into());
                return None;
            }
            let out = std::slice::from_raw_parts_mut(bits as *mut u32, 256);
            let mut and_mask = [0xffu8; 16 * 2];
            for (n, &rgb) in pixels.iter().enumerate() {
                if rgb == 0 {
                    out[n] = 0;
                } else {
                    let r = (rgb >> 16) & 0xff;
                    let g = (rgb >> 8) & 0xff;
                    let b = rgb & 0xff;
                    let lum = (r * 299 + g * 587 + b * 114) / 1000;
                    // Blend desaturated luminance ~42% over dark menu surface (#2b2b2b) with full
                    // alpha so DrawIconEx produces crisp muted greyscale without bright blue ink.
                    let bg = 0x2bu32;
                    let v = (bg * 58 + lum * 42 + 50) / 100;
                    out[n] = 0xff00_0000 | (v << 16) | (v << 8) | v;
                    let row = n / 16;
                    let col = n % 16;
                    let byte_idx = row * 2 + col / 8;
                    and_mask[byte_idx] &= !(0x80u8 >> (col % 8));
                }
            }
            let hbm_mask = CreateBitmap(16, 16, 1, 1, Some(and_mask.as_ptr() as *const _));
            let info = ICONINFO {
                fIcon: true.into(),
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: hbm_mask,
                hbmColor: hbm_color,
            };
            let hicon = CreateIconIndirect(&info).ok();
            let _ = DeleteObject(hbm_mask.into());
            let _ = DeleteObject(hbm_color.into());
            hicon.map_or(0isize, |h| h.0 as isize)
        };
        CACHE.with(|c| c.borrow_mut().insert(icon, handle));
        (handle != 0).then_some(handle)
    }

    /// The "Weitere Optionen" menu as stock lists it: undo, then what can be done with the
    /// selection (or the pin of the folder itself), the three selection commands, and finally
    /// properties and the folder options. Stock shows no shortcut hints in this menu.
    fn build_more_menu_for(state: MoreState, dropped: Vec<more_overflow::Row>) -> MenuSpec {
        let row = |id, label: &str, icon: CtxIcon, enabled: bool| {
            let entry = MenuEntry::item(id, label).enabled(enabled);
            if !enabled && let Some(hicon) = dimmed_ctx_hicon(icon) {
                entry.app_icon(hicon)
            } else {
                entry.vector_icon(crate::menu_icons::MenuIcon::Ctx(icon))
            }
        };
        let mut entries = Vec::with_capacity(20);
        // What the command bar has no room for comes first, in the bar's order.
        let had_dropped = !dropped.is_empty();
        for d in dropped {
            let entry = row(d.id, d.label, d.icon, d.enabled);
            entries.push(match d.sub {
                Some(sub) => entry.submenu(sub),
                None => entry,
            });
        }
        if had_dropped {
            entries.push(MenuEntry::Separator);
        }
        if state.is_zip {
            entries.push(MenuEntry::item(ID_MORE_EXTRACT, "Alle extrahieren...").icon('\u{E7B8}'));
            entries.push(MenuEntry::Separator);
        }
        entries.push(row(
            ID_MORE_UNDO,
            "Rückgängig",
            CtxIcon::Undo,
            state.can_undo,
        ));
        entries.push(MenuEntry::Separator);
        if state.has_selection {
            entries.push(row(
                ID_MORE_COMPRESS,
                "In ZIP-Datei komprimieren",
                CtxIcon::Compress,
                state.has_paths,
            ));
            entries.push(if state.single_dir {
                row(
                    ID_MORE_PIN,
                    "An Schnellzugriff anheften",
                    CtxIcon::Pin,
                    state.has_paths,
                )
            } else {
                row(
                    ID_MORE_PIN,
                    "Zu Favoriten hinzufügen",
                    CtxIcon::Favorite,
                    state.has_paths,
                )
            });
            entries.push(row(
                ID_MORE_COPY_PATH,
                "Pfad kopieren",
                CtxIcon::CopyPath,
                state.has_paths,
            ));
        } else {
            entries.push(row(
                ID_MORE_PIN,
                "An Schnellzugriff anheften",
                CtxIcon::Pin,
                state.has_paths,
            ));
        }
        entries.push(MenuEntry::Separator);
        entries.push(row(
            ID_MORE_ALL,
            "Alles auswählen",
            CtxIcon::SelectAll,
            true,
        ));
        entries.push(row(
            ID_MORE_CLEAR,
            "Nichts auswählen",
            CtxIcon::SelectNone,
            true,
        ));
        entries.push(row(
            ID_MORE_INVERT,
            "Auswahl umkehren",
            CtxIcon::InvertSelection,
            true,
        ));
        entries.push(MenuEntry::Separator);
        entries.push(row(
            ID_MORE_PROPERTIES,
            "Eigenschaften",
            CtxIcon::Properties,
            state.has_properties,
        ));
        entries.push(row(ID_MORE_OPTIONS, "Optionen", CtxIcon::Options, true));
        let sep_count = entries
            .iter()
            .filter(|e| matches!(e, MenuEntry::Separator))
            .count();
        MenuSpec::new(entries)
            .labeled_strip(vec![9; sep_count])
            .min_width(220)
    }

    pub(crate) fn show_more(hwnd: HWND, point: POINT) {
        let mut dropped = Vec::new();
        let mut state = with_app(|app| {
            dropped = more_overflow::rows(app);
            let paths = target_paths(app);
            let view = app.view();
            let has_selection = !view.selection.rows.is_empty();
            let has_props = if let Some(shell) = &view.namespace {
                has_selection || shell.data.target.filesystem.is_some()
            } else {
                !paths.is_empty() || matches!(location(app), Location::ThisPc)
            };
            let is_zip = view.namespace.as_ref().is_some_and(|shell| {
                shell
                    .data
                    .target
                    .filesystem
                    .as_deref()
                    .is_some_and(|p| p.to_ascii_lowercase().ends_with(".zip"))
            });
            let single_dir = view.selection.rows.len() == 1
                && view.selection.rows.first().is_some_and(|&i| {
                    view.namespace.as_ref().map_or_else(
                        || view.listing.entry(i).is_dir(),
                        |ns| ns.row(i).attrs & 0x10 != 0,
                    )
                });
            MoreState {
                has_selection,
                single_dir,
                has_paths: !paths.is_empty(),
                has_properties: has_props,
                is_zip,
                can_undo: false,
            }
        })
        .unwrap_or_default();
        state.can_undo = reforge_shell::undo::depth() > 0;
        let menu = build_more_menu_for(state, dropped);
        match flyout_menu::show(hwnd, point, false, menu.anchor_right()) {
            Ok(Some(cmd)) => {
                let action = match cmd {
                    ID_MORE_EXTRACT => More::ExtractArchive,
                    ID_MORE_UNDO => More::Undo,
                    ID_MORE_PIN => More::PinHome,
                    ID_MORE_COMPRESS => More::Compress,
                    ID_MORE_OPTIONS => More::Options,
                    ID_MORE_ALL => More::All,
                    ID_MORE_CLEAR => More::Clear,
                    ID_MORE_INVERT => More::Invert,
                    ID_MORE_COPY_PATH => More::CopyPath,
                    ID_MORE_PROPERTIES => More::Properties,
                    ID_MORE_NEW_WINDOW => More::NewWindow,
                    other => {
                        more_overflow::run(hwnd, other);
                        return;
                    }
                };
                more_action(hwnd, &action);
            }
            Ok(None) => {}
            Err(e) => eprintln!("More menu: {e}"),
        }
    }

    pub(crate) fn more_action(hwnd: HWND, action: &More) {
        match action {
            More::ExtractArchive => {
                window::open_archive_menu(hwnd);
                return;
            }
            More::Undo => filework::undo(hwnd),
            More::PinHome => pin_to_quick_access(hwnd),
            More::Compress => crate::context_menu_ui::compress_selection_to_zip(),
            More::Options => open_folder_options(),
            More::CopyPath => {
                let paths = with_app(target_paths).unwrap_or_default();
                if !paths.is_empty()
                    && let Err(e) = explorer_prefs::copy_unicode_text(hwnd, &format_paths(&paths))
                {
                    eprintln!("Copy path: {e}");
                }
                window::refresh_clipboard();
            }
            More::Properties => properties(hwnd),
            More::NewWindow => new_window(),
            choice => {
                with_app(|app| {
                    let view = app.view_mut();
                    let len = view.listing.len();
                    match choice {
                        More::All => view.selection.all(len),
                        More::Clear => view.selection.clear(),
                        More::Invert => invert(&mut view.selection, len),
                        _ => unreachable!(),
                    }
                });
            }
        }
        window::invalidate(hwnd);
    }

    fn location(app: &App) -> &Location {
        app.tabs[app.active].history.current()
    }

    fn filesystem_path(location: &Location) -> Option<&str> {
        match location {
            Location::Folder(path) | Location::Search { root: path, .. } if !path.is_empty() => {
                // Keep the root separator for drive roots, omit it from ordinary folder paths.
                let trimmed = path.trim_end_matches('\\');
                Some(if trimmed.ends_with(':') {
                    path
                } else {
                    trimmed
                })
            }
            _ => None,
        }
    }

    fn target_paths(app: &mut App) -> Vec<String> {
        let view = app.view();
        if view.selection.rows.is_empty() {
            let path = if let Some(shell) = &view.namespace {
                shell.data.target.filesystem.clone()
            } else {
                filesystem_path(location(app)).map(str::to_owned)
            };
            return path.into_iter().collect();
        }
        view.selection
            .rows
            .iter()
            .filter_map(|&i| {
                if let Some(shell) = &view.namespace {
                    shell.row(i).filesystem.clone()
                } else {
                    Some(view.full_path(i))
                }
            })
            .collect()
    }

    thread_local! {
        static PROPERTIES_TARGETS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static AUTOCOMPLETE_OK: Cell<bool> = const { Cell::new(false) };
        static NEW_WINDOW_LOCATION: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    pub(crate) fn take_properties_targets() -> Vec<String> {
        PROPERTIES_TARGETS.with(|paths| std::mem::take(&mut *paths.borrow_mut()))
    }

    pub(crate) fn properties(hwnd: HWND) {
        let targets = with_app(|app| {
            let view = app.view();
            let shell = view.namespace.as_ref().map(|shell| {
                let folder = shell.data.target.id.clone();
                let ids = view
                    .selection
                    .rows
                    .iter()
                    .map(|&i| shell.row(i).id.clone())
                    .collect::<Vec<_>>();
                (folder, ids)
            });
            let paths = target_paths(app);
            (paths, shell, matches!(location(app), Location::ThisPc))
        });
        let Some((paths, shell, is_this_pc)) = targets else {
            return;
        };
        if filework::is_diagnostic() {
            PROPERTIES_TARGETS.with(|targets| *targets.borrow_mut() = paths);
            return;
        }
        let result = if let Some((folder, ids)) = shell {
            match ids.as_slice() {
                [] => explorer_prefs::shell_item_properties(hwnd, &folder),
                [id] => explorer_prefs::shell_item_properties(hwnd, id),
                _ => reforge_win::namespace::data_object(hwnd, &folder, &ids)
                    .and_then(|items| explorer_prefs::multi_file_properties(&items)),
            }
        } else {
            match paths.as_slice() {
                [] if is_this_pc => explorer_prefs::file_properties(hwnd, "shell:MyComputerFolder"),
                [] => return,
                [path] => explorer_prefs::file_properties(hwnd, path),
                _ => {
                    let paths = paths.into_iter().map(PathBuf::from).collect::<Vec<_>>();
                    reforge_shell::ops::data_object(&paths)
                        .and_then(|items| explorer_prefs::multi_file_properties(&items))
                }
            }
        };
        if let Err(e) = result {
            eprintln!("Properties: {e}");
        }
    }

    /// "An Schnellzugriff anheften": the shell's own `pintohome` verb on the selected folders, or
    /// on the folder being shown when nothing is selected.
    fn pin_to_quick_access(hwnd: HWND) {
        if filework::is_diagnostic() {
            return;
        }
        let Some(paths) = with_app(target_paths) else {
            return;
        };
        let paths = paths.into_iter().map(PathBuf::from).collect::<Vec<_>>();
        let Some(first) = paths.first() else { return };
        let dir = first
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| first.clone());
        if let Err(e) = reforge_shell::context_menu::invoke_verb(hwnd, &paths, &dir, "pintohome") {
            eprintln!("Pin to Quick access: {e}");
        }
    }

    /// "Optionen": the classic Folder Options dialog, the page stock opens.
    fn open_folder_options() {
        use std::os::windows::process::CommandExt;
        if filework::is_diagnostic() {
            return;
        }
        // CREATE_NO_WINDOW: no console flashes up for rundll32.
        if let Err(e) = std::process::Command::new("rundll32.exe")
            .args(["shell32.dll,Options_RunDLL", "0"])
            .creation_flags(0x0800_0000)
            .spawn()
        {
            eprintln!("Folder options: {e}");
        }
    }

    fn new_window() {
        let Some(arg) = with_app(|app| {
            launch::encode(&launch::Launch {
                location: location(app).search_root_location(),
                select: None,
            })
        }) else {
            return;
        };
        if filework::is_diagnostic() {
            NEW_WINDOW_LOCATION.with(|target| *target.borrow_mut() = Some(arg));
            return;
        }
        if let Err(e) = std::env::current_exe().and_then(|exe| {
            std::process::Command::new(exe)
                .arg("--new-window")
                .arg(arg)
                .spawn()
        }) {
            eprintln!("New window: {e}");
        }
    }

    pub(crate) fn take_new_window_location() -> Option<String> {
        NEW_WINDOW_LOCATION.with(|target| target.borrow_mut().take())
    }

    pub(crate) fn shortcut(hwnd: HWND, vk: u16, alt: bool, ctrl: bool, shift: bool) -> bool {
        let action = match (vk, alt, ctrl, shift) {
            (vk, true, false, false) if vk == VK_RETURN.0 => More::Properties,
            (67, false, true, true) => More::CopyPath,
            (78, false, true, false) => More::NewWindow,
            (84, false, true, true) => {
                if let Some(loc) = with_app(|app| app.closed_tabs.pop()).flatten() {
                    open_tab(hwnd, loc);
                }
                return true;
            }
            _ => return false,
        };
        more_action(hwnd, &action);
        true
    }

    pub(crate) fn middle_click(hwnd: HWND, x: i32, y: i32) {
        let dy = with_app(|app| app.fullscreen.top_shift()).unwrap_or(0);
        let (x, y) = (x + crate::frame::CONTENT_X, y + dy);
        let tab = with_app(|app| app.frame.tabs.geometry.hit(x, y)).flatten();
        if let Some(Hit::Tab(i) | Hit::CloseTab(i)) = tab {
            window::tab_action(hwnd, Hit::CloseTab(i));
            return;
        }
        let loc = with_app(|app| {
            if let Some(loc) = app
                .frame
                .hits
                .crumb_at(x, y)
                .or_else(|| app.frame.nav_target(x, y))
            {
                return Some(loc);
            }
            let view = app.view();
            let i = view.item_at(x, y, app.layout)?;
            if !view.listing.entry(i).is_dir() {
                return None;
            }
            Some(match &view.namespace {
                Some(shell) => {
                    let item = shell.row(i);
                    item.filesystem
                        .as_deref()
                        .map(Location::folder)
                        .unwrap_or_else(|| Location::Shell(item.id.clone()))
                }
                None => Location::folder(&view.full_path(i)),
            })
        })
        .flatten();
        if let Some(loc) = loc {
            open_tab(hwnd, loc);
        }
    }

    pub(crate) type FolderResult = std::io::Result<(reforge_shell::Listing, String)>;

    pub(crate) fn open_tab(hwnd: HWND, loc: Location) {
        filework::finish_rename(true);
        window::close_edit(hwnd);
        crate::search::close_edit(hwnd);
        let pending = if let Location::Folder(path) = &loc {
            let path = path.clone();
            let notify = window::icon_notifier();
            let (tx, rx) = mpsc::channel();
            let start = std::thread::Builder::new()
                .name("reforge-tab-folder".into())
                .spawn(move || {
                    let _apartment = reforge_shell::ops::Apartment::new().ok();
                    let result = reforge_shell::read_dir(&path)
                        .map(|listing| (listing, reforge_shell::display_name(&path)));
                    let _ = tx.send(result);
                    notify();
                });
            if let Err(e) = start {
                eprintln!("Open tab: {e}");
                return;
            }
            Some(rx)
        } else {
            None
        };
        with_app(|app| {
            let mut view = crate::view::ListView::empty(filesystem_path(&loc).unwrap_or(""));
            view.saved_columns = app.settings_state.columns_for(&loc);
            let (mode, sort) = app.settings_state.prefs_for(&loc);
            view.sort = (sort.column, sort.ascending);
            view.set_group_by(app.settings_state.group_by_for(&loc));
            view.visibility = visibility(&app.settings_state, app.explorer_preferences);
            view.set_view_mode(mode, app.layout);
            view.thumbs.clone_from(&app.thumbnails);
            view.pending_folder = pending;
            let title = match &loc {
                Location::Folder(path) => path
                    .trim_end_matches('\\')
                    .rsplit('\\')
                    .next()
                    .unwrap_or(path)
                    .to_owned(),
                _ => app.frame.location_name(&loc),
            };
            app.tabs.push(crate::tabs::Tab {
                view,
                nav_mark: nav::drive_mark(&loc),
                nav_reveal: true,
                nav_scroll_px: 0,
                history: nav::History::new(loc.clone()),
                title,
                icon: None,
                search: None,
            });
            window::activate(app, app.tabs.len() - 1);
        });
        if !matches!(loc, Location::Folder(_)) {
            window::navigate_to(hwnd, loc, None, false);
        }
        if let Some(title) = with_app(|app| app.tabs[app.active].title.clone()) {
            window::set_title(hwnd, &title);
        }
        window::invalidate(hwnd);
    }

    pub(crate) fn poll_folders(hwnd: HWND) {
        let mut errors = Vec::new();
        let title = with_app(|app| {
            let mut active_title = None;
            let mut applied = Vec::new();
            for (i, tab) in app.tabs.iter_mut().enumerate() {
                let Some(pending) = &tab.view.pending_folder else {
                    continue;
                };
                let result = match pending.try_recv() {
                    Ok(result) => result,
                    Err(mpsc::TryRecvError::Empty) => continue,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        Err(std::io::Error::other("folder worker exited"))
                    }
                };
                tab.view.pending_folder = None;
                match result {
                    Ok((listing, title)) => {
                        tab.view.replace_folder_listing(listing);
                        applied.push(i);
                        tab.title = title;
                        if i == app.active {
                            active_title = Some(tab.title.clone());
                        }
                    }
                    Err(e) => errors.push(e),
                }
            }
            for i in applied {
                window::apply_view_default(app, i);
            }
            active_title
        })
        .flatten();
        if let Some(title) = title {
            window::set_title(hwnd, &title);
        }
        for error in errors {
            eprintln!("Open tab: {error}");
        }
    }

    fn filter_visible(
        listing: &reforge_shell::Listing,
        prefs: Visibility,
    ) -> Option<reforge_shell::Listing> {
        if (0..listing.len())
            .all(|i| entry_visible(listing.entry(i), prefs.hidden, prefs.super_hidden))
        {
            return None;
        }
        let mut visible = reforge_shell::Listing::default();
        for i in 0..listing.len() {
            let item = listing.entry(i);
            if entry_visible(item, prefs.hidden, prefs.super_hidden) {
                visible.push_with_times(
                    listing.name_utf16(i),
                    item.attrs,
                    item.size,
                    item.modified,
                    item.created,
                    item.accessed,
                );
            }
        }
        Some(visible)
    }

    pub(crate) fn prepare_folder_listing(
        view: &mut crate::view::ListView,
        listing: reforge_shell::Listing,
    ) -> reforge_shell::Listing {
        view.unfiltered_folder = None;
        if let Some(visible) = filter_visible(&listing, view.visibility) {
            view.unfiltered_folder = Some(listing);
            visible
        } else {
            listing
        }
    }

    pub(crate) fn apply_visibility(
        view: &mut crate::view::ListView,
        prefs: Visibility,
        layout: crate::view::Layout,
    ) {
        let filter_changed = view.visibility.hidden != prefs.hidden
            || view.visibility.super_hidden != prefs.super_hidden;
        view.visibility = prefs;
        if !filter_changed
            || view.this_pc.is_some()
            || view.search.is_some()
            || view.namespace.is_some()
        {
            return;
        }

        let names = view
            .selection
            .rows
            .iter()
            .map(|&i| view.listing.name_utf16(i).to_vec())
            .collect();
        let focus = view
            .selection
            .focus
            .map(|i| view.listing.name_utf16(i).to_vec());
        let scroll = (view.scroll_x, view.scroll_px);

        let full = view.unfiltered_folder.take().or_else(|| {
            let need_filter = (0..view.listing.len())
                .any(|i| !entry_visible(view.listing.entry(i), prefs.hidden, prefs.super_hidden));
            need_filter.then(|| std::mem::take(&mut view.listing))
        });
        if let Some(full) = full {
            view.replace_folder_listing(full);
            (view.scroll_x, view.scroll_px) = scroll;
            view.restore_selection(names, focus);
            view.clamp_scroll(layout);
        }
    }

    pub(crate) fn update_visibility(app: &mut App) {
        let prefs = visibility(&app.settings_state, app.explorer_preferences);
        for tab in &mut app.tabs {
            apply_visibility(&mut tab.view, prefs, app.layout);
        }
    }

    pub(crate) fn view_choice(hwnd: HWND, app: &mut App, choice: ViewChoice) {
        let prefs = visibility(&app.settings_state, app.explorer_preferences);
        match choice {
            ViewChoice::Mode(mode) => {
                window::set_view_mode_and_save(hwnd, app, mode);
                return;
            }
            ViewChoice::Preview | ViewChoice::DetailsPane => {
                let pane = if choice == ViewChoice::DetailsPane {
                    crate::details_pane::RightPaneMode::Details
                } else {
                    crate::details_pane::RightPaneMode::Preview
                };
                app.toggle_right_pane(pane);
                window::save_settings_async(hwnd, app);
                return;
            }
            ViewChoice::Extensions => app.settings_state.show_extensions = Some(!prefs.extensions),
            ViewChoice::Hidden => app.settings_state.show_hidden = Some(!prefs.hidden),
            ViewChoice::NavPane => app.settings_state.show_nav_pane = Some(!prefs.nav_pane),
            ViewChoice::Compact => app.settings_state.compact_view = Some(!prefs.compact),
            ViewChoice::CheckBoxes => app.settings_state.item_checkboxes = Some(!prefs.checkboxes),
        }
        app.recompute_layout();
        update_visibility(app);
        window::save_settings_async(hwnd, app);
    }

    /// The address field no longer uses the system's completion (a white list, and the rest of
    /// the name appended inline, which stock does not do): `window::addrui` draws stock's dark
    /// list. This only tells the self test that the field has been set up.
    pub(crate) fn init_autocomplete(_edit: HWND) {
        if filework::is_diagnostic() {
            AUTOCOMPLETE_OK.with(|ok| ok.set(true));
        }
    }

    pub(crate) fn test_autocomplete(hwnd: HWND) -> bool {
        window::on_key_with_modifiers(hwnd, b'L' as u16, false, true, false);
        let ok =
            with_app(|app| app.edit.is_some()).unwrap_or(false) && AUTOCOMPLETE_OK.with(Cell::get);
        window::close_edit(hwnd);
        ok
    }
}

/// Whether `path` points to Windows' Recent Items directory (`...\Microsoft\Windows\Recent`).
pub fn is_recent_path(path: &str) -> bool {
    let trimmed = path.trim_end_matches(['\\', '/']);
    let lower = trimmed.replace('/', "\\").to_ascii_lowercase();
    lower.ends_with("\\microsoft\\windows\\recent")
}

/// Whether shortcut arrow overlays should be drawn on `.lnk` items in the active folder.
/// Stock Explorer omits shortcut overlays in `shell:Recent` (`Zuletzt verwendet`).
pub fn show_shortcut_overlay(is_recent: bool) -> bool {
    !is_recent
}

/// Format a byte count in whole kilobytes matching Windows `StrFormatKBSizeW` in `shell:Recent`
/// (German locale: `.` thousands separator, `0 KB` for 0 bytes, rounded up to whole KB otherwise).
pub fn format_kb_size(bytes: u64) -> String {
    if bytes == 0 {
        return "0 KB".to_string();
    }
    let kb = bytes.div_ceil(1024);
    let digits = kb.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (digits.len() - idx).is_multiple_of(3) {
            grouped.push('.');
        }
        grouped.push(ch);
    }
    format!("{grouped} KB")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_paths_use_quotes_and_crlf() {
        assert_eq!(format_paths(&[]), "");
        assert_eq!(
            format_paths(&[r"C:\A B".into(), r"D:\größe.txt".into()]),
            "\"C:\\A B\"\r\n\"D:\\größe.txt\""
        );
    }

    #[test]
    fn display_name_preserves_dotfiles_and_directories() {
        assert_eq!(display_name("a.txt", false, false), "a");
        assert_eq!(display_name("a.tar.gz", false, false), "a.tar");
        assert_eq!(display_name(".gitignore", false, false), ".gitignore");
        assert_eq!(display_name(".git", true, false), ".git");
        assert_eq!(display_name("my.folder", true, false), "my.folder");
        assert_eq!(display_name("a.", false, false), "a.");
        assert_eq!(display_name("plain", false, false), "plain");
        assert_eq!(display_name("a.txt", false, true), "a.txt");
    }

    #[test]
    fn display_name_always_hides_shortcut_extensions() {
        assert_eq!(
            display_name("Musik - Verknüpfung.lnk", false, true),
            "Musik - Verknüpfung"
        );
        assert_eq!(
            display_name("Musik - Verknüpfung.LNK", false, false),
            "Musik - Verknüpfung"
        );
        assert_eq!(display_name("Homepage.url", false, true), "Homepage");
        assert_eq!(display_name("Homepage.URL", false, false), "Homepage");
        assert_eq!(display_name(".lnk", false, true), ".lnk");
        assert_eq!(display_name("dir.lnk", true, true), "dir.lnk");
        assert_eq!(display_name("dir.url", true, false), "dir.url");
    }

    #[test]
    fn entry_visible_hides_super_hidden_separately_from_hidden() {
        let mut listing = reforge_shell::Listing::default();
        listing.push(&[65], 0, 1, 0);
        listing.push(&[66], reforge_shell::ATTR_HIDDEN, 1, 0);
        listing.push(
            &[67],
            reforge_shell::ATTR_HIDDEN | reforge_shell::ATTR_SYSTEM,
            1,
            0,
        );
        assert!(entry_visible(listing.entry(0), false, false));
        assert!(!entry_visible(listing.entry(1), false, false));
        assert!(entry_visible(listing.entry(1), true, false));
        assert!(!entry_visible(listing.entry(2), true, false));
        assert!(entry_visible(listing.entry(2), true, true));
        assert!(entry_visible(listing.entry(2), false, true));
    }

    #[test]
    fn invert_and_clear_selection() {
        let mut selection = Selection::default();
        selection.click(1, false, false);
        invert(&mut selection, 4);
        assert_eq!(
            selection.rows.iter().copied().collect::<Vec<_>>(),
            [0, 2, 3]
        );
        assert_eq!(selection.focus, Some(1));
        invert(&mut selection, 4);
        assert_eq!(selection.rows.iter().copied().collect::<Vec<_>>(), [1]);
        selection.clear();
        assert!(selection.rows.is_empty());
        assert_eq!(selection.focus, None);
    }

    #[test]
    fn reopens_newest_first_and_drops_oldest_over_limit() {
        let mut tabs = ClosedTabs::default();
        for n in 0..25 {
            tabs.push(Location::Folder(n.to_string()));
        }
        for n in (5..25).rev() {
            assert_eq!(tabs.pop(), Some(Location::Folder(n.to_string())));
        }
        assert_eq!(tabs.pop(), None);
    }

    #[test]
    fn settings_round_trip_and_old_files_follow_windows() {
        let old: crate::settings::Settings = serde_json::from_str("{}").unwrap();
        assert_eq!((old.show_hidden, old.show_extensions), (None, None));
        let settings = crate::settings::Settings {
            show_hidden: Some(false),
            show_extensions: Some(true),
            ..old
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(
            serde_json::from_str::<crate::settings::Settings>(&json).unwrap(),
            settings
        );
    }

    #[test]
    fn selected_bytes_omits_folders_and_keeps_zero_byte_files() {
        let mut listing = reforge_shell::Listing::default();
        listing.push(&[65], reforge_shell::ATTR_DIRECTORY, 4096, 0);
        listing.push(&[66], 0, 0, 0);
        listing.push(&[67], 0, 8192, 0);
        assert_eq!(selected_bytes([], &listing), None);
        assert_eq!(selected_bytes([0], &listing), None);
        assert_eq!(selected_bytes([1], &listing), Some(0));
        assert_eq!(selected_bytes([0, 1, 2], &listing), None);
        assert_eq!(selected_bytes([1, 0, 2], &listing), None);
        assert_eq!(selected_bytes([1, 2], &listing), Some(8192));
    }

    #[test]
    fn recent_path_and_kb_size_match_stock() {
        assert!(is_recent_path(
            r"C:\Users\user\AppData\Roaming\Microsoft\Windows\Recent"
        ));
        assert!(is_recent_path(
            r"c:\users\a\appdata\roaming\microsoft\windows\recent\"
        ));
        assert!(!is_recent_path(
            r"C:\Users\user\AppData\Roaming\Microsoft\Windows\RecentX"
        ));
        assert!(!is_recent_path(r"C:\Temp\demo"));

        assert_eq!(format_kb_size(0), "0 KB");
        assert_eq!(format_kb_size(1), "1 KB");
        assert_eq!(format_kb_size(346), "1 KB");
        assert_eq!(format_kb_size(895), "1 KB");
        assert_eq!(format_kb_size(1021), "1 KB");
        assert_eq!(format_kb_size(1024), "1 KB");
        assert_eq!(format_kb_size(1025), "2 KB");
        assert_eq!(format_kb_size(1390), "2 KB");
        assert_eq!(format_kb_size(1580), "2 KB");
        assert_eq!(format_kb_size(1024 * 1000), "1.000 KB");
        assert_eq!(format_kb_size(1024 * 12_345), "12.345 KB");
        assert!(!show_shortcut_overlay(true));
        assert!(show_shortcut_overlay(false));
    }
}
