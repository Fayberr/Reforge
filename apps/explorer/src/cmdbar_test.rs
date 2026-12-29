//! Invisible-desktop smoke test for the command bar: real WM_LBUTTONDOWN clicks and popup menu construction.

use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::PCWSTR,
};

use crate::{
    commandbar::{self, CmdButton},
    filework,
    view::Column,
    window,
};

type R<T> = Result<T, Box<dyn std::error::Error>>;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn press(hwnd: HWND, vk: VIRTUAL_KEY) {
    // SAFETY: synchronous input message to our own test window/control.
    unsafe {
        SendMessageW(
            hwnd,
            WM_KEYDOWN,
            Some(WPARAM(vk.0 as usize)),
            Some(LPARAM(0)),
        );
    }
}

fn finish_edit(hwnd: HWND, new_name: Option<&str>) -> R<()> {
    // SAFETY: querying the child EDIT control owned by our test window.
    let edit = unsafe { GetDlgItem(Some(hwnd), 1001)? };
    if let Some(name) = new_name {
        let w = wide(name);
        // SAFETY: live EDIT and NUL-terminated text.
        unsafe {
            SetWindowTextW(edit, PCWSTR(w.as_ptr()))?;
        }
    }
    press(edit, VK_RETURN);
    // SAFETY: control should have been destroyed by the real subclass handler.
    if unsafe { IsWindow(Some(edit)) }.as_bool() {
        return Err("rename EDIT did not close".into());
    }
    Ok(())
}

fn require(cond: bool, msg: &str) -> R<()> {
    if cond { Ok(()) } else { Err(msg.into()) }
}

pub fn run(scratch: &Path) -> R<()> {
    filework::diagnostic_mode();
    let _clipboard = reforge_shell::ops::ClipboardGuard::preserve()?;
    let initial_clip_files = reforge_shell::ops::clipboard_has_files();

    let root = std::path::absolute(scratch)?.join(format!(
        "cmdbar-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    let _scratch = crate::polish_test::Scratch::create(root.clone())?;
    std::fs::write(root.join("alpha.txt"), b"alpha")?;
    std::fs::write(root.join("beta.txt"), b"beta-content")?;

    let hwnd = window::test_window_sized(&root.to_string_lossy(), 1902, 400)?;
    let result: R<()> = (|| {
        window::test_paint(hwnd);
        let st = window::test_cmdbar_state().ok_or("missing app state")?;
        require(st.is_enabled(CmdButton::New), "New should be enabled")?;
        require(
            !st.is_enabled(CmdButton::Cut),
            "Cut should be disabled with empty selection",
        )?;
        require(
            !st.is_enabled(CmdButton::Copy),
            "Copy should be disabled with empty selection",
        )?;
        require(
            st.is_enabled(CmdButton::Paste) == initial_clip_files,
            "Paste enabled state should match clipboard_has_files",
        )?;
        require(
            !st.is_enabled(CmdButton::Rename),
            "Rename should be disabled with empty selection",
        )?;
        require(!st.is_enabled(CmdButton::Share), "Share should be disabled")?;
        require(
            !st.is_enabled(CmdButton::Delete),
            "Delete should be disabled with empty selection",
        )?;
        require(st.is_enabled(CmdButton::Sort), "Sort should be enabled")?;
        require(st.is_enabled(CmdButton::View), "View should be enabled")?;
        println!("PASS initial enabled/disabled state");

        // 1. Click Neu
        require(
            window::test_click_cmdbar(hwnd, CmdButton::New),
            "New button hit missing",
        )?;
        require(
            filework::editing(),
            "clicking Neu should start inline rename",
        )?;
        finish_edit(hwnd, None)?;
        let new_dir_name = reforge_shell::ops::new_folder_name()?;
        let new_dir = root.join(&new_dir_name);
        require(
            new_dir.is_dir(),
            "clicking Neu should create localized new folder",
        )?;
        println!("PASS click Neu: created {new_dir_name}");

        // 2. Select alpha.txt and click Copy
        window::test_select("alpha.txt");
        window::test_paint(hwnd);
        let st = window::test_cmdbar_state().ok_or("missing app state")?;
        require(
            st.is_enabled(CmdButton::Cut),
            "Cut should be enabled on single selection",
        )?;
        require(
            st.is_enabled(CmdButton::Copy),
            "Copy should be enabled on single selection",
        )?;
        require(
            st.is_enabled(CmdButton::Rename),
            "Rename should be enabled on single selection",
        )?;
        require(
            st.is_enabled(CmdButton::Delete),
            "Delete should be enabled on single selection",
        )?;

        require(
            window::test_click_cmdbar(hwnd, CmdButton::Copy),
            "Copy button hit missing",
        )?;
        require(
            reforge_shell::ops::clipboard_has_files(),
            "Copy should put file on clipboard",
        )?;
        window::test_paint(hwnd);
        let st = window::test_cmdbar_state().ok_or("missing app state")?;
        require(
            st.is_enabled(CmdButton::Paste),
            "Paste should be enabled after Copy",
        )?;

        // 3. Navigate into new folder and click Paste
        window::test_navigate(&new_dir)?;
        window::test_paint(hwnd);
        require(
            window::test_click_cmdbar(hwnd, CmdButton::Paste),
            "Paste button hit missing",
        )?;
        require(
            std::fs::read(new_dir.join("alpha.txt"))? == b"alpha",
            "Paste should copy alpha.txt bytes",
        )?;
        println!("PASS click Copy -> Paste: copied alpha.txt into {new_dir_name}");

        // 4. Navigate back, select beta.txt, click Cut, navigate into new folder, click Paste
        window::test_navigate(&root)?;
        window::test_select("beta.txt");
        window::test_paint(hwnd);
        require(
            window::test_click_cmdbar(hwnd, CmdButton::Cut),
            "Cut button hit missing",
        )?;
        window::test_navigate(&new_dir)?;
        window::test_paint(hwnd);
        require(
            window::test_click_cmdbar(hwnd, CmdButton::Paste),
            "Paste button hit missing",
        )?;
        require(
            !root.join("beta.txt").exists()
                && std::fs::read(new_dir.join("beta.txt"))? == b"beta-content",
            "Cut -> Paste should move beta.txt",
        )?;
        println!("PASS click Cut -> Paste: moved beta.txt into {new_dir_name}");

        // 5. Select alpha.txt and click Rename
        window::test_select("alpha.txt");
        window::test_paint(hwnd);
        require(
            window::test_click_cmdbar(hwnd, CmdButton::Rename),
            "Rename button hit missing",
        )?;
        require(
            filework::editing(),
            "clicking Rename should start inline rename",
        )?;
        finish_edit(hwnd, Some("alpha-renamed.txt"))?;
        require(
            !new_dir.join("alpha.txt").exists()
                && std::fs::read(new_dir.join("alpha-renamed.txt"))? == b"alpha",
            "Rename should rename alpha.txt to alpha-renamed.txt",
        )?;
        println!("PASS click Rename: renamed alpha.txt -> alpha-renamed.txt");

        // 6. Multi-select keeps Rename enabled alongside Cut/Copy/Delete (stock Win11 26300)
        // SAFETY: synchronous Ctrl+A shortcut in our own test window.
        unsafe {
            let mut keys = [0u8; 256];
            GetKeyboardState(&mut keys)?;
            let saved = keys;
            keys[VK_CONTROL.0 as usize] = 0x80;
            SetKeyboardState(&keys)?;
            press(hwnd, VIRTUAL_KEY(b'A' as u16));
            let _ = SetKeyboardState(&saved);
        }
        window::test_paint(hwnd);
        let st = window::test_cmdbar_state().ok_or("missing app state")?;
        require(st.selection_count == 2, "expected 2 selected items")?;
        require(
            st.is_enabled(CmdButton::Rename),
            "Rename must be enabled on multi-selection (stock Win11 26300)",
        )?;
        require(
            st.is_enabled(CmdButton::Delete),
            "Delete must be enabled on multi-selection",
        )?;
        println!("PASS multi-selection state: Rename enabled, Delete enabled");

        // Diagnostic Delete removes only the fixture, without using the Recycle Bin.
        window::test_select("alpha-renamed.txt");
        window::test_paint(hwnd);
        require(
            window::test_click_cmdbar(hwnd, CmdButton::Delete),
            "Delete button hit missing",
        )?;
        require(
            !new_dir.join("alpha-renamed.txt").exists(),
            "Delete should remove alpha-renamed.txt",
        )?;
        println!("PASS click Delete: removed alpha-renamed.txt");

        // 8. Build Sortieren and Anzeigen menus without displaying them
        let sort_menu =
            commandbar::build_sort_menu((Column::Name, true), crate::grouping::GroupBy::None)?;
        require(
            commandbar::menu_item_count(&sort_menu) == 9,
            "Sortieren menu should have 9 items (4 keys + sep + 2 directions + sep + Gruppieren nach)",
        )?;
        require(
            commandbar::menu_item_checked(&sort_menu, 0)
                && commandbar::menu_item_checked(&sort_menu, 5),
            "Sortieren menu should check Name and Aufsteigend",
        )?;
        if let Some(crate::flyout_menu::MenuEntry::Item {
            submenu: Some(sub), ..
        }) = sort_menu.entries.get(8)
        {
            require(
                sub.len() == 8 && sub.iter().all(|e| !e.is_checked()),
                "Ungrouped Gruppieren nach submenu should have 8 unchecked items and no (Keine)",
            )?;
        } else {
            return Err("Sortieren menu missing Gruppieren nach submenu".into());
        }
        window::test_navigate(&root)?;
        window::test_set_sort(Column::Size, false);
        let names = window::test_listing_names();
        // Descending size sorts files largest first and puts folders last.
        std::fs::write(root.join("big.txt"), b"01234567890123456789")?;
        window::test_navigate(&root)?;
        window::test_set_sort(Column::Size, false);
        let names_desc = window::test_listing_names();
        require(
            names_desc == ["big.txt", "alpha.txt", "Neuer Ordner"],
            &format!(
                "expected big.txt before alpha.txt on Size desc, got {names_desc:?} (prev {names:?})"
            ),
        )?;
        let sort_menu_desc =
            commandbar::build_sort_menu((Column::Size, false), crate::grouping::GroupBy::Modified)?;
        require(
            commandbar::submenu_item_checked(&sort_menu_desc, 3, 0)
                && commandbar::menu_item_checked(&sort_menu_desc, 6),
            "Sortieren menu should check Größe (under Mehr) and Absteigend",
        )?;
        if let Some(crate::flyout_menu::MenuEntry::Item {
            submenu: Some(sub), ..
        }) = sort_menu_desc.entries.get(8)
        {
            require(
                sub.len() == 9 && sub[1].is_checked() && !sub[8].is_checked(),
                "Grouped Gruppieren nach submenu should have 9 items with active dot and unchecked (Keine)",
            )?;
        } else {
            return Err("Grouped Sortieren menu missing Gruppieren nach submenu".into());
        }

        let view_menu = commandbar::build_view_menu(
            crate::settings::ViewMode::Details,
            crate::polish::Visibility {
                hidden: false,
                extensions: true,
                super_hidden: false,
                ..Default::default()
            },
            crate::details_pane::RightPaneMode::Preview,
        )?;
        require(
            commandbar::menu_item_count(&view_menu) == 13
                && commandbar::menu_item_checked(&view_menu, 5)
                && commandbar::menu_item_checked(&view_menu, 10)
                && commandbar::submenu_item_checked(&view_menu, 12, 0)
                && commandbar::submenu_item_checked(&view_menu, 12, 5)
                && !commandbar::submenu_item_checked(&view_menu, 12, 6),
            "Anzeigen menu should check Details, Vorschaufenster and Einblenden/extensions, with hidden items unchecked",
        )?;
        println!(
            "PASS Sortieren (7 items) & Anzeigen (13 items + Einblenden submenu, Details/preview/extensions checked) menus built without display"
        );

        let details_menu = commandbar::build_view_menu(
            crate::settings::ViewMode::Details,
            Default::default(),
            crate::details_pane::RightPaneMode::Details,
        )?;
        require(
            commandbar::menu_item_checked(&details_menu, 9)
                && !commandbar::menu_item_checked(&details_menu, 10)
                && details_menu.labels()[9] == "Detailbereich",
            "Details must precede and exclude Preview",
        )?;
        window::with_app(|app| {
            app.right_pane = crate::details_pane::RightPaneMode::None;
            app.preview_open = false;
            app.recompute_layout();
        });
        let closed_right = window::with_app(|app| app.layout.right).unwrap();
        require(
            window::on_key_with_modifiers(hwnd, b'P' as u16, true, false, true),
            "Alt+Shift+P should be handled",
        )?;
        require(
            window::with_app(|app| {
                app.right_pane == crate::details_pane::RightPaneMode::Details
                    && !app.preview_open
                    && app.layout.right < closed_right
            })
            .unwrap_or(false),
            "Alt+Shift+P should open Details",
        )?;
        window::test_paint(hwnd);
        window::on_key_with_modifiers(hwnd, b'P' as u16, true, false, false);
        require(
            window::with_app(|app| {
                app.right_pane == crate::details_pane::RightPaneMode::Preview && app.preview_open
            })
            .unwrap_or(false),
            "Alt+P should replace Details with Preview",
        )?;
        window::with_app(|app| {
            crate::polish::view_choice(hwnd, app, crate::polish::ViewChoice::DetailsPane)
        });
        require(
            window::with_app(|app| {
                app.right_pane == crate::details_pane::RightPaneMode::Details && !app.preview_open
            })
            .unwrap_or(false),
            "Anzeigen Details should replace Preview",
        )?;
        window::on_key_with_modifiers(hwnd, b'P' as u16, true, false, true);
        require(
            window::with_app(|app| {
                app.right_pane == crate::details_pane::RightPaneMode::None
                    && app.layout.right == closed_right
            })
            .unwrap_or(false),
            "Details should toggle closed",
        )?;
        println!("PASS Details menu and shortcut: exclusive panes, shared width, toggle closed");

        // The rows come from the shell's own New menu, so they follow the system and its language.
        let shell_rows = crate::context_menu_ui::NewMenuRows::load(&std::env::temp_dir());
        let new_menu = commandbar::build_new_menu(&shell_rows.rows);
        let new_labels = new_menu.labels();
        require(
            new_labels.len() >= 3
                && new_labels[0] == "Ordner"
                && new_labels[1] == "Verknüpfung"
                && new_labels.iter().any(|l| l == "Textdokument"),
            &format!("unexpected Neu menu labels: {new_labels:?}"),
        )?;
        require(
            shell_rows.rows.iter().skip(1).all(|r| r.icon.is_some()),
            "every shell New item should bring an icon",
        )?;
        println!(
            "PASS Neu submenu from the shell ({} items): {new_labels:?}",
            new_labels.len()
        );

        let rendered = crate::flyout_menu::render_offscreen(&view_menu, Some(1))
            .ok_or("flyout_menu offscreen render failed")?;
        let bg = rendered.pixels()[(2 * rendered.width + 2) as usize] & 0x00ff_ffff;
        require(
            rendered.width >= 216 && rendered.height == 362 && bg == crate::flyout_menu::BG,
            &format!(
                "unexpected dark flyout render: {}x{}, bg=#{bg:06x}",
                rendered.width, rendered.height
            ),
        )?;
        println!(
            "PASS dark Win11 flyout menu rendered offscreen ({}x{}, bg=#{bg:06x})",
            rendered.width, rendered.height
        );

        Ok(())
    })();

    filework::finish_rename(false);
    // SAFETY: destroys only the test's own window.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    if let Err(e) = result {
        println!("FAIL cmdbar selftest: {e}");
        return Err(e);
    }
    Ok(())
}
