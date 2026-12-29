//! File-work input and native rename control. Shell modal calls happen outside APP borrows.

/// Validate the Win32 filename rules before invoking a shell operation.
pub fn validate_filename(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() {
        return Err("Geben Sie einen Dateinamen ein.");
    }
    if name
        .chars()
        .any(|c| c < ' ' || matches!(c, '\\' | '/' | ':' | '*' | '?' | '\"' | '<' | '>' | '|'))
    {
        return Err("Der Dateiname enthält ein ungültiges Zeichen.");
    }
    if name.ends_with(['.', ' ']) {
        return Err("Der Dateiname darf nicht mit einem Punkt oder Leerzeichen enden.");
    }
    let base = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            base.strip_prefix(prefix).is_some_and(|n| {
                matches!(
                    n,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
    if device {
        return Err("Dieser Name ist für Windows reserviert.");
    }
    Ok(())
}

/// Native EDIT selection uses UTF-16 offsets, and dotfiles keep their complete name selected.
fn rename_selection_end(name: &str, is_file: bool) -> usize {
    let end = if is_file && !name.starts_with('.') {
        name.rfind('.').unwrap_or(name.len())
    } else {
        name.len()
    };
    name[..end].encode_utf16().count()
}

/// The edit uses the same visible leaf as the file list. Preserve a hidden suffix on commit,
/// including shortcuts whose extensions are always hidden in the list.
fn rename_parts(name: &str, is_file: bool, show_extensions: bool) -> (&str, &str) {
    let visible = crate::polish::display_name(name, !is_file, show_extensions);
    (visible, &name[visible.len()..])
}

/// Whether committing a rename should explicitly re-select and focus the renamed item.
/// Tab-rename keeps the original multi-selection instead.
fn should_reselect_renamed(from_tab: bool, selection_len: usize) -> bool {
    !from_tab && selection_len <= 1
}

#[cfg(test)]
mod filename_tests {
    use super::validate_filename;

    #[test]
    fn rejects_empty_invalid_and_reserved_names_without_changing_text() {
        for name in [
            "",
            " ",
            "\t",
            ".",
            "..",
            "name.",
            "name ",
            "a/b",
            "a\\b",
            "a:b",
            "a*b",
            "a?b",
            "a\"b",
            "a<b",
            "a>b",
            "a|b",
            "a\n",
            "a\0",
            "CON",
            "con.txt",
            "PrN",
            "aux.json",
            "NUL",
            "com1.txt",
            "COM9",
            "Lpt1",
            "LPT9.dat",
            "CON .txt",
            "COM¹.txt",
        ] {
            assert!(validate_filename(name).is_err(), "accepted {name:?}");
        }
        for n in 1..=9 {
            for name in [format!("cOm{n}"), format!("lPt{n}.txt")] {
                assert!(validate_filename(&name).is_err());
            }
        }
    }

    #[test]
    fn hidden_suffix_is_kept_separately_from_the_editable_name() {
        for (name, is_file, visible_extensions, parts) in [
            ("file.txt", true, false, ("file", ".txt")),
            ("archive.tar.gz", true, true, ("archive.tar.gz", "")),
            ("archive.tar.gz", true, false, ("archive.tar", ".gz")),
            ("folder.name", false, false, ("folder.name", "")),
            (".gitignore", true, false, (".gitignore", "")),
            ("shortcut.lnk", true, true, ("shortcut", ".lnk")),
        ] {
            assert_eq!(
                super::rename_parts(name, is_file, visible_extensions),
                parts
            );
        }
    }

    #[test]
    fn selection_uses_stem_for_files_and_full_name_for_folders_and_dotfiles() {
        for (name, is_file, expected) in [
            ("file.txt", true, 4),
            ("archive.tar.gz", true, 11),
            ("folder.name", false, 11),
            (".config.json", true, 12),
            ("file", true, 4),
            ("🦀.txt", true, 2),
        ] {
            assert_eq!(super::rename_selection_end(name, is_file), expected);
        }
        for name in [
            "file.txt",
            ".gitignore",
            ".config.json",
            "hello world",
            "Überblick 🦀.txt",
            "CONSOLE",
            "COM0",
            "COM10.txt",
            "LPT10",
            "a..b",
        ] {
            assert_eq!(validate_filename(name), Ok(()), "rejected {name:?}");
        }
    }

    #[test]
    fn reselects_renamed_item_only_for_single_non_tab_commits() {
        assert!(super::should_reselect_renamed(false, 0));
        assert!(super::should_reselect_renamed(false, 1));
        assert!(!super::should_reselect_renamed(false, 2));
        assert!(!super::should_reselect_renamed(true, 0));
        assert!(!super::should_reselect_renamed(true, 1));
    }
}

#[cfg(windows)]
pub(crate) use native::*;

#[cfg(windows)]
mod native {
    use super::{rename_parts, rename_selection_end, validate_filename};
    use crate::window;
    use reforge_shell::{
        context_menu::{self, MenuAction},
        ops::{self, FileOps},
    };
    use std::{
        cell::{Cell, RefCell},
        path::{Path, PathBuf},
    };
    use windows::{
        Win32::{
            Foundation::{E_ABORT, HWND, LPARAM, LRESULT, WPARAM},
            Graphics::Gdi::{
                ANTIALIASED_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, DEFAULT_CHARSET,
                DEFAULT_PITCH, DeleteObject, FW_NORMAL, HFONT, OUT_DEFAULT_PRECIS,
            },
            UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
        },
        core::{PCWSTR, w},
    };

    struct Rename {
        edit: HWND,
        row: usize,
        original: WNDPROC,
        path: PathBuf,
        namespace_id: Option<String>,
        hidden_suffix: String,
        owner: HWND,
        font: HFONT,
        /// The outer box including its border (client pixels).
        rect: (i32, i32, i32, i32),
        /// A one line name in a list row: drawn as stock's bordered box that follows the text.
        boxed: bool,
        /// The middle of a box under an icon: it grows to both sides.
        center: Option<i32>,
        available: i32,
    }
    impl Drop for Rename {
        fn drop(&mut self) {
            // SAFETY: this font belongs only to the rename control, which is already destroyed.
            unsafe {
                let _ = DeleteObject(self.font.into());
            }
        }
    }
    thread_local! {
        static RENAME: RefCell<Option<Rename>> = const { RefCell::new(None) };
        static FINISHING: Cell<bool> = const { Cell::new(false) };
    }
    pub(crate) fn editing() -> bool {
        edited_row().is_some()
    }

    pub(crate) fn edited_row() -> Option<usize> {
        RENAME.with(|r| r.borrow().as_ref().map(|edit| edit.row))
    }

    pub(crate) fn is_diagnostic() -> bool {
        reforge_kit::diagnostic::is_diagnostic()
    }

    pub(crate) fn diagnostic_mode() {
        reforge_kit::diagnostic::diagnostic_mode();
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }
    fn report(owner: HWND, result: windows::core::Result<()>) {
        if let Err(e) = result {
            if e.code() == E_ABORT || e.code().0 as u32 == 0x800704c7 {
                return;
            }
            eprintln!("shell operation: {e}");
            if is_diagnostic() {
                return;
            }
            let text = wide(&e.to_string());
            // SAFETY: owner belongs to the UI thread, text is live and NUL terminated.
            unsafe {
                MessageBoxW(
                    Some(owner),
                    PCWSTR(text.as_ptr()),
                    w!("Reforge Explorer"),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
    }

    fn reload(owner: HWND, result: windows::core::Result<Vec<PathBuf>>) {
        let (paths, error) = match result {
            Ok(paths) => (paths, Ok(())),
            Err(e) => (Vec::new(), Err(e)),
        };
        // Also reload after partial or cancelled operations; the original selection is kept if no
        // new path was returned. Windows decides collision names, the progress sink records them.
        window::refresh_after(owner, &paths);
        report(owner, error);
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Action {
        NewFolder,
        Cut,
        Copy,
        Paste,
        Rename,
        Delete,
    }

    pub fn perform(owner: HWND, action: Action, permanent_delete: bool) -> bool {
        if window::places::perform(owner, action, permanent_delete) {
            return true;
        }
        if action == Action::Rename {
            start_rename(owner);
            return true;
        }
        let Some((paths, dir)) = window::selection_snapshot() else {
            return false;
        };
        if dir.as_os_str().is_empty() {
            return false;
        }
        let ops = FileOps::new(owner);
        match action {
            Action::Cut | Action::Copy => {
                if !paths.is_empty() {
                    report(owner, ops::clipboard_set(&paths, action == Action::Cut));
                    if crate::cut_state::refresh() {
                        window::invalidate(owner);
                    }
                }
            }
            Action::Paste => reload(owner, ops.clipboard_paste_into(&dir)),
            Action::Delete => {
                if !paths.is_empty() {
                    let ops = if permanent_delete && is_diagnostic() {
                        FileOps::for_diagnostics(owner)
                    } else {
                        ops
                    };
                    reload(
                        owner,
                        ops.delete_items(&paths, permanent_delete)
                            .map(|_| Vec::new()),
                    );
                }
            }
            Action::NewFolder => new_folder(owner, &dir),
            Action::Rename => {}
        }
        true
    }

    pub fn key(owner: HWND, vk: u16, alt: bool, ctrl: bool, shift: bool) -> bool {
        if vk == VK_F2.0 {
            return perform(owner, Action::Rename, false);
        }
        if vk == VK_APPS.0 || vk == VK_F10.0 && shift {
            // The same new-style menu as a right click, with the access key badges.
            crate::context_menu_ui::show_list_menu(owner, None);
            return true;
        }
        if ctrl && !alt && !shift && vk == b'Z' as u16 {
            undo(owner);
            return true;
        }
        if ctrl && !alt && !shift && vk == b'Y' as u16 {
            redo(owner);
            return true;
        }
        let action = match vk {
            x if ctrl && x == b'C' as u16 => Action::Copy,
            x if ctrl && x == b'X' as u16 => Action::Cut,
            x if ctrl && x == b'V' as u16 => Action::Paste,
            x if x == VK_DELETE.0 => Action::Delete,
            x if ctrl && shift && x == b'N' as u16 => Action::NewFolder,
            _ => return false,
        };
        perform(owner, action, shift)
    }

    /// Ctrl+Z: reverse the newest rename, move, copy, new folder or delete made in this window.
    pub fn undo(owner: HWND) {
        finish_rename(false);
        match reforge_shell::undo::undo_last(owner) {
            Ok(Some(done)) => window::refresh_after(owner, &done.paths),
            Ok(None) => {}
            Err(e) => {
                // The files may have changed anyway: show what is there now.
                window::refresh_after(owner, &[]);
                report(owner, Err(e));
            }
        }
    }

    /// Ctrl+Y: re-apply the most recently undone rename, move, copy or new folder.
    pub fn redo(owner: HWND) {
        finish_rename(false);
        match reforge_shell::undo::redo_last(owner) {
            Ok(Some(done)) => window::refresh_after(owner, &done.paths),
            Ok(None) => {}
            Err(e) => {
                // The files may have changed anyway: show what is there now.
                window::refresh_after(owner, &[]);
                report(owner, Err(e));
            }
        }
    }

    fn new_folder(owner: HWND, dir: &Path) {
        let result = FileOps::new(owner).new_folder(dir);
        let succeeded = result.is_ok();
        reload(owner, result.map(|path| vec![path]));
        if succeeded {
            start_rename(owner);
        }
    }

    /// Pointer invocation selects an unselected row first. Keyboard invocation uses the focused row.
    pub fn show_menu(owner: HWND, client: Option<(i32, i32)>) {
        finish_rename(false);
        if window::places::menu(owner, client) {
            return;
        }
        let Some((paths, dir, mut point)) = window::menu_snapshot(client) else {
            return;
        };
        // SAFETY: transforms a local point using our live owner window.
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::ClientToScreen(owner, &mut point);
        }
        let result = context_menu::show_context_menu(owner, &paths, &dir, point);
        match result {
            Ok(MenuAction::Rename) => start_rename(owner),
            Ok(MenuAction::NewFolder) => new_folder(owner, &dir),
            Ok(MenuAction::Paste) => reload(owner, FileOps::new(owner).clipboard_paste_into(&dir)),
            Ok(MenuAction::Invoked) => window::refresh_after(owner, &[]),
            Ok(MenuAction::Refresh) => window::cmd_refresh(owner),
            Ok(MenuAction::Cancelled) => {}
            Err(e) => report(owner, Err(e)),
        }
    }

    pub fn start_rename(owner: HWND) {
        start_rename_row(owner, None);
    }

    /// Rename the selected item, or the item in `row` (Tab in the rename box).
    fn start_rename_row(owner: HWND, row: Option<usize>) {
        if FINISHING.with(Cell::get) {
            return;
        }
        finish_rename(false);
        window::with_app(|app| app.tooltip.dismiss(owner));
        let target = match row {
            None => window::rename_target(),
            Some(row) => window::rename_target_row(row),
        };
        let Some((path, name, (x, y, width, mut height))) = target else {
            return;
        };
        let namespace = window::places::rename_identity(row);
        let Some((index, is_file, show_extensions)) = window::with_app(|app| {
            let view = app.view();
            let index = row.or_else(|| view.selection.rows.first().copied())?;
            Some((
                index,
                !view.listing.entry(index).is_dir(),
                view.visibility.extensions,
            ))
        })
        .flatten() else {
            return;
        };
        let (name, hidden_suffix) = if namespace.is_some() {
            (name.as_str(), "")
        } else {
            rename_parts(&name, is_file, show_extensions)
        };
        // Stock's icon views rename in a one line framed box under the icon, as the lists do.
        let icon_mode = window::with_app(|app| {
            matches!(
                app.view().view_mode,
                crate::settings::ViewMode::ExtraLargeIcons
                    | crate::settings::ViewMode::LargeIcons
                    | crate::settings::ViewMode::MediumIcons
            )
        })
        .unwrap_or(false);
        let multiline = !icon_mode
            && window::with_app(|app| {
                matches!(
                    app.view().view_mode,
                    crate::settings::ViewMode::Tiles | crate::settings::ViewMode::Content
                )
            })
            .unwrap_or(false);
        if multiline {
            height = height.max(36);
        }
        let style = if multiline {
            ES_MULTILINE | ES_CENTER | ES_AUTOVSCROLL
        } else {
            ES_AUTOHSCROLL
        };
        // The 19 px tall box has a 1 px border and follows the width of the edit text.
        let boxed = !multiline
            && (icon_mode || window::with_app(|app| app.view().is_row_list()).unwrap_or(false));
        let available = width;
        let center = icon_mode.then_some(x + width / 2);
        let (x, y, width, height) = if boxed {
            let (bx, by, bw, bh) = match center {
                Some(c) => rename_box_centered(name, c, y + ICON_BOX_DY, available),
                None => rename_box_for(name, x, y, available),
            };
            (bx + 1, by + 1, bw - 2, bh - 2)
        } else {
            (x, y, width, height)
        };
        let text = wide(name);
        // SAFETY: creates a native child EDIT owned by this UI thread. All strings outlive creation.
        let edit = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                PCWSTR(text.as_ptr()),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(style as u32),
                x,
                y,
                width,
                height,
                Some(owner),
                Some(HMENU(1001usize as *mut _)),
                None,
                None,
            )
        };
        let Ok(edit) = edit else {
            return;
        };
        // SAFETY: creates an owned font with the same pixel height as the list text.
        let font = unsafe {
            CreateFontW(
                -12,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                DEFAULT_PITCH.0 as u32,
                w!("Segoe UI Variable Text"),
            )
        };
        // SAFETY: this live EDIT retains the font until we destroy it, before deleting the font.
        unsafe {
            SendMessageW(
                edit,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
        // SAFETY: same-process EDIT subclass. Saved previous window procedure has WNDPROC ABI, and
        // is restored before the control is destroyed. Pointer size equals LONG_PTR on Windows.
        let original = unsafe {
            let old = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize);
            std::mem::transmute::<isize, WNDPROC>(old)
        };
        RENAME.with(|r| {
            *r.borrow_mut() = Some(Rename {
                edit,
                row: index,
                original,
                path,
                font,
                rect: if boxed {
                    (x - 1, y - 1, width + 2, height + 2)
                } else {
                    (x, y, width, height)
                },
                boxed,
                center,
                available,
                namespace_id: namespace.as_ref().map(|(id, _)| id.clone()),
                hidden_suffix: hidden_suffix.to_owned(),
                owner,
            })
        });
        let end = rename_selection_end(
            name,
            hidden_suffix.is_empty() && namespace.as_ref().map_or(is_file, |(_, file)| *file),
        );
        window::invalidate(owner);
        // SAFETY: target is the live EDIT; selection indices are UTF-16 offsets. Focus is confined
        // to our own child window, on the agent desktop for tests.
        unsafe {
            SendMessageW(
                edit,
                windows::Win32::UI::Controls::EM_SETSEL,
                Some(WPARAM(0)),
                Some(LPARAM(end as isize)),
            );
            let _ = SetFocus(Some(edit));
        }
    }

    /// The frame is drawn in the owner canvas, outside the borderless child EDIT.
    pub(crate) fn paint_rename_frame(canvas: &mut reforge_ui::Canvas) {
        RENAME.with(|state| {
            if let Some(rename) = state.borrow().as_ref() {
                let (x, y, w, h) = rename.rect;
                let (ox, oy) = canvas.origin();
                let (x, y) = (x - ox, y - oy);
                if rename.boxed {
                    canvas.stroke_rect(x, y, w, h, 0xffffff);
                } else {
                    canvas.stroke_rect(x - 1, y - 1, w + 2, h + 4, 0x3b3b3b);
                    canvas.fill_rect(x, y + h, w, 2, 0x60cdff);
                }
            }
        });
    }

    /// The outer box (with border) of a one line rename for `name` whose text cell starts at
    /// `(text_x, row_y)`: `(x, y, width, height)`.
    fn rename_box_for(name: &str, text_x: i32, row_y: i32, available: i32) -> (i32, i32, i32, i32) {
        thread_local! {
            static MEASURE: reforge_ui::TextRenderer = reforge_ui::TextRenderer::segoe_ui_12();
        }
        let text_w = MEASURE.with(|m| m.width(name));
        (
            text_x - 4,
            row_y + 3,
            crate::columns::rename_width(text_w, available),
            19,
        )
    }

    /// Top of stock's icon view rename box below the top of the label's rectangle.
    const ICON_BOX_DY: i32 = 0;

    /// The box of a one line rename under an icon: as wide as the text needs, around `center`.
    fn rename_box_centered(
        name: &str,
        center: i32,
        top: i32,
        available: i32,
    ) -> (i32, i32, i32, i32) {
        thread_local! {
            static MEASURE: reforge_ui::TextRenderer = reforge_ui::TextRenderer::segoe_ui_12();
        }
        let text_w = MEASURE.with(|m| m.width(name));
        let w = crate::columns::rename_width(text_w, available);
        (center - w / 2, top, w, 19)
    }

    /// Make the box follow the text after an edit (stock's grows and shrinks while typing).
    fn resize_rename_box(edit: HWND) {
        let (boxed, rect, owner, available, center) = RENAME.with(|r| {
            r.borrow()
                .as_ref()
                .map(|r| (r.boxed, r.rect, r.owner, r.available, r.center))
                .unwrap_or((false, (0, 0, 0, 0), HWND::default(), 0, None))
        });
        if !boxed {
            return;
        }
        // SAFETY: the live EDIT answers the length and text queries.
        let name = unsafe {
            let mut buffer = vec![0; GetWindowTextLengthW(edit) as usize + 1];
            let len = GetWindowTextW(edit, &mut buffer);
            String::from_utf16_lossy(&buffer[..len as usize])
        };
        // The text starts 4 px inside the box's left edge.
        let (bx, by, bw, bh) = match center {
            Some(c) => rename_box_centered(&name, c, rect.1, available),
            None => rename_box_for(&name, rect.0 + 4, rect.1 - 3, available),
        };
        if (bx, by, bw, bh) == rect {
            return;
        }
        // SAFETY: moves our own live EDIT inside its border.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::MoveWindow(
                edit,
                bx + 1,
                by + 1,
                bw - 2,
                bh - 2,
                true,
            );
        }
        RENAME.with(|r| {
            if let Some(r) = r.borrow_mut().as_mut() {
                r.rect = (bx, by, bw, bh);
            }
        });
        window::invalidate(owner);
    }

    /// The fill of the rename box, `#212121` (stock's, measured on the hidden desktop).
    pub(crate) fn rename_brush() -> windows::Win32::Graphics::Gdi::HBRUSH {
        thread_local! {
            static BRUSH: windows::Win32::Graphics::Gdi::HBRUSH = {
                // SAFETY: creates one solid brush kept for the life of the UI thread.
                unsafe { windows::Win32::Graphics::Gdi::CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x0021_2121)) }
            };
        }
        BRUSH.with(|b| *b)
    }

    pub(crate) fn is_rename_control(hwnd: HWND) -> bool {
        RENAME.with(|r| r.borrow().as_ref().is_some_and(|r| r.edit == hwnd))
    }

    pub fn finish_rename(commit: bool) {
        finish_rename_impl(commit, true, false);
    }

    fn finish_rename_impl(commit: bool, restore_focus: bool, from_tab: bool) -> bool {
        if FINISHING.with(|f| f.replace(true)) {
            return false;
        }
        struct Guard;
        impl Drop for Guard {
            fn drop(&mut self) {
                FINISHING.with(|f| f.set(false));
            }
        }
        let _guard = Guard;
        let edit = RENAME.with(|r| r.borrow().as_ref().map(|r| r.edit));
        let Some(edit) = edit else {
            return false;
        };
        let mut name = if commit {
            // SAFETY: the live native EDIT handles text requests through its original procedure.
            let name = unsafe {
                let mut buffer = vec![0; GetWindowTextLengthW(edit) as usize + 1];
                let len = GetWindowTextW(edit, &mut buffer);
                String::from_utf16_lossy(&buffer[..len as usize])
            };
            let valid = RENAME.with(|state| {
                let state = state.borrow();
                let suffix = &state.as_ref().unwrap().hidden_suffix;
                validate_filename(&name).is_ok()
                    && (suffix.is_empty() || validate_filename(&format!("{name}{suffix}")).is_ok())
            });
            if !valid {
                return false;
            }
            name
        } else {
            String::new()
        };
        let Some(rename) = RENAME.with(|r| r.borrow_mut().take()) else {
            return false;
        };
        // SAFETY: restore the saved procedure before destruction. State was removed first, so
        // nested focus/destroy messages cannot commit twice. Never regain focus during Alt+Tab.
        unsafe {
            SetWindowLongPtrW(
                rename.edit,
                GWLP_WNDPROC,
                rename.original.map_or(0, |p| p as *const () as isize),
            );
            let _ = DestroyWindow(rename.edit);
            if restore_focus {
                let _ = SetFocus(Some(rename.owner));
            }
        }
        window::invalidate(rename.owner);
        if !commit {
            return true;
        }
        name.push_str(&rename.hidden_suffix);
        if let Some(id) = &rename.namespace_id {
            let result = FileOps::new(rename.owner).rename_namespace_item(id, &name);
            let ok = result.is_ok();
            reload(rename.owner, result);
            return ok;
        }
        if rename.path.file_name().is_some_and(|n| n == name.as_str()) {
            return true;
        }
        let selection_len = window::with_app(|app| app.view().selection.rows.len()).unwrap_or(0);
        let result = FileOps::new(rename.owner).rename_item(&rename.path, &name);
        if let (Ok(done), Some(old)) = (&result, rename.path.file_name())
            && let Some(new) = done.file_name()
        {
            window::with_app(|app| {
                app.view_mut()
                    .note_rename(&old.to_string_lossy(), &new.to_string_lossy());
            });
        }
        // Explicitly re-select and focus the renamed item for normal single-item commits (such as
        // `Neu -> Ordner`) while preserving original multi-selections and Tab-rename semantics.
        if let Ok(done) = &result
            && super::should_reselect_renamed(from_tab, selection_len)
        {
            window::refresh_after(rename.owner, std::slice::from_ref(done));
        } else {
            window::refresh_after(rename.owner, &[]);
        }
        if restore_focus {
            // SAFETY: re-confirms keyboard focus on our live owner window in case shell
            // `IFileOperation::RenameItem` transiently shifted focus while committing.
            unsafe {
                let _ = SetFocus(Some(rename.owner));
            }
        }
        let ok = result.is_ok();
        report(rename.owner, result.map(|_| ()));
        ok
    }

    fn tab_rename(backwards: bool) {
        let Some((owner, path)) =
            RENAME.with(|r| r.borrow().as_ref().map(|r| (r.owner, r.path.clone())))
        else {
            return;
        };
        let next = window::with_app(|app| app.view().rename_neighbor(&path, backwards)).flatten();
        if !finish_rename_impl(true, true, true) {
            return;
        }
        if let Some(next) = next {
            let row = window::with_app(|app| {
                let row = app.view().row_for_path(&next)?;
                let layout = app.layout;
                app.view_mut().focus_row(row, layout);
                Some(row)
            })
            .flatten();
            if let Some(row) = row {
                start_rename_row(owner, Some(row));
            }
        }
    }

    unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let original = RENAME.with(|r| r.borrow().as_ref().and_then(|r| r.original));
        if msg == WM_KEYDOWN && (wp.0 == VK_RETURN.0 as usize || wp.0 == VK_ESCAPE.0 as usize) {
            finish_rename(wp.0 == VK_RETURN.0 as usize);
            return LRESULT(0);
        }
        if msg == WM_KEYDOWN && wp.0 == VK_TAB.0 as usize {
            // Tab commits and renames the next item, Shift+Tab the previous one (they wrap).
            // SAFETY: reads the key state of this thread's input.
            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            tab_rename(shift);
            return LRESULT(0);
        }
        if msg == WM_KEYDOWN
            && matches!(wp.0, x if x == VK_UP.0 as usize || x == VK_DOWN.0 as usize)
        {
            // One line box: Up goes to the start of the name, Down to its end (measured on stock).
            let end = if wp.0 == VK_DOWN.0 as usize {
                -1isize
            } else {
                0
            };
            // SAFETY: target is this live EDIT.
            unsafe {
                SendMessageW(
                    hwnd,
                    windows::Win32::UI::Controls::EM_SETSEL,
                    Some(WPARAM(end as usize)),
                    Some(LPARAM(end)),
                );
            }
            return LRESULT(0);
        }
        if msg == WM_KEYDOWN && wp.0 == VK_F2.0 as usize {
            // Repeated F2 left the initial stem selection in place in all saved captures.
            return LRESULT(0);
        }
        if msg == WM_CHAR && wp.0 == 1 {
            // SAFETY: this live EDIT accepts UTF-16 selection offsets; -1 selects to the end.
            unsafe {
                SendMessageW(
                    hwnd,
                    windows::Win32::UI::Controls::EM_SETSEL,
                    Some(WPARAM(0)),
                    Some(LPARAM(-1)),
                );
            }
            return LRESULT(0);
        }
        if msg == WM_CHAR && matches!(wp.0, 9 | 13 | 27) {
            return LRESULT(0);
        }
        if msg == WM_KILLFOCUS {
            // Finish the native focus transition before destroying the control it refers to.
            // SAFETY: forwards unchanged parameters to this control's original native procedure.
            let result = unsafe { CallWindowProcW(original, hwnd, msg, wp, lp) };
            finish_rename_impl(true, false, false);
            return result;
        }
        // The EDIT can be destroyed by closing its owner; never commit during that teardown.
        if msg == WM_NCDESTROY {
            // SAFETY: let the native EDIT release its font selection before dropping our font.
            let result = unsafe { CallWindowProcW(original, hwnd, msg, wp, lp) };
            RENAME.with(|r| {
                r.borrow_mut().take();
            });
            return result;
        }
        // SAFETY: forwards unchanged messages to the procedure saved from this exact EDIT control.
        let result = unsafe { CallWindowProcW(original, hwnd, msg, wp, lp) };
        if matches!(
            msg,
            WM_CHAR | WM_PASTE | WM_CUT | WM_CLEAR | WM_UNDO | WM_KEYUP | WM_SETTEXT
        ) {
            resize_rename_box(hwnd);
        }
        result
    }
}
