//! Exercises the normal input and rendering paths with an isolated clipboard and local fixtures.

use crate::{
    frame::CONTENT_X,
    nav::Location,
    polish::{self, More, ViewChoice},
    window::{self, with_app},
};
use reforge_win::explorer_prefs;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{HWND, POINT},
    UI::Input::KeyboardAndMouse::VK_RETURN,
};

type R<T> = Result<T, Box<dyn std::error::Error>>;

pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn create(path: PathBuf) -> R<Self> {
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        println!("Removing scratch fixture {}", self.0.display());
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            eprintln!("Scratch cleanup: {e}");
        }
    }
}

fn require(condition: bool, message: &str) -> R<()> {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}

fn key(hwnd: HWND, vk: u16, alt: bool, ctrl: bool, shift: bool) -> R<()> {
    require(
        window::on_key_with_modifiers(hwnd, vk, alt, ctrl, shift),
        "key was not handled",
    )
}

fn ctrl(hwnd: HWND, key_code: u8, shift: bool) -> R<()> {
    Ok(reforge_win::frame::test_key(
        hwnd,
        key_code.into(),
        true,
        shift,
    )?)
}

fn middle(hwnd: HWND, x: i32, y: i32) {
    explorer_prefs::middle_click_diagnostic_window(
        hwnd,
        POINT {
            x: x - CONTENT_X,
            y,
        },
    );
}

fn location() -> Option<Location> {
    with_app(|app| app.tabs[app.active].history.current().clone())
}

fn row(name: &str) -> R<usize> {
    window::test_listing_names()
        .iter()
        .position(|n| n == name)
        .ok_or_else(|| format!("missing fixture row {name}").into())
}

fn select(names: &[&str]) -> R<()> {
    let indices = names.iter().map(|name| row(name)).collect::<R<Vec<_>>>()?;
    with_app(|app| {
        let s = &mut app.view_mut().selection;
        s.clear();
        for i in indices {
            s.click(i, true, false);
        }
    })
    .ok_or("missing app")?;
    Ok(())
}

fn wait_for_folder(hwnd: HWND) -> R<()> {
    let until = Instant::now() + Duration::from_secs(3);
    while with_app(|app| app.view().pending_folder.is_some()) == Some(true) {
        require(Instant::now() < until, "new tab listing timed out")?;
        std::thread::sleep(Duration::from_millis(5));
        polish::poll_folders(hwnd);
    }
    Ok(())
}

fn test_clipboard_and_properties(hwnd: HWND, path: &Path) -> R<()> {
    let folder = path.to_string_lossy();
    select(&[])?;
    ctrl(hwnd, b'C', true)?;
    require(
        explorer_prefs::read_unicode_text(hwnd)? == format!("\"{folder}\""),
        "copy current folder",
    )?;
    key(hwnd, VK_RETURN.0, true, false, false)?;
    require(
        polish::take_properties_targets() == [folder.to_string()],
        "properties folder target",
    )?;

    select(&["alpha.txt"])?;
    key(hwnd, VK_RETURN.0, true, false, false)?;
    require(
        polish::take_properties_targets() == [format!("{folder}\\alpha.txt")],
        "properties single file target",
    )?;

    select(&["alpha.txt", "beta.tar.gz"])?;
    ctrl(hwnd, b'C', true)?;
    require(
        explorer_prefs::read_unicode_text(hwnd)?
            == format!("\"{folder}\\alpha.txt\"\r\n\"{folder}\\beta.tar.gz\""),
        "copy selection",
    )?;
    key(hwnd, VK_RETURN.0, true, false, false)?;
    require(
        polish::take_properties_targets()
            == [
                format!("{folder}\\alpha.txt"),
                format!("{folder}\\beta.tar.gz"),
            ],
        "properties multi-selection targets",
    )?;
    println!("PASS Ctrl+Shift+C exact Unicode clipboard text and Alt+Enter targets");
    Ok(())
}

fn test_tabs(hwnd: HWND, path: &Path) -> R<()> {
    let child = Location::folder(&path.join("child.folder").to_string_lossy());
    let root = Location::folder(&path.to_string_lossy());
    window::test_paint(hwnd);
    let list_row = row("child.folder")?;
    let y = crate::view::ROWS_TOP + (list_row as i32 * crate::view::ROW_H) + 10;
    middle(hwnd, crate::view::PANE_X + 40, y);
    require(
        location() == Some(child.clone()),
        "middle-click did not open folder tab",
    )?;
    wait_for_folder(hwnd)?;
    require(
        row("inside.txt").is_ok(),
        "new tab did not load the child listing",
    )?;
    window::test_paint(hwnd);
    let (x, y) = with_app(|app| {
        let rect = app.frame.tabs.geometry.tabs.get(1)?;
        Some((rect.0 + 25, rect.1 + 8))
    })
    .flatten()
    .ok_or("no second tab geometry")?;
    middle(hwnd, x, y);
    require(
        location() == Some(root.clone()) && with_app(|app| app.tabs.len()) == Some(1),
        "middle-click did not close the tab",
    )?;
    ctrl(hwnd, b'T', true)?;
    require(
        location() == Some(child.clone()),
        "Ctrl+Shift+T did not reopen the folder",
    )?;
    wait_for_folder(hwnd)?;
    for _ in 2..9 {
        ctrl(hwnd, b'T', false)?;
    }
    for (index, number) in (b'1'..=b'9').enumerate() {
        ctrl(hwnd, number, false)?;
        require(
            with_app(|app| app.active) == Some(index),
            "Ctrl+number did not switch tab",
        )?;
    }
    ctrl(hwnd, b'W', false)?;
    ctrl(hwnd, b'9', false)?;
    require(
        with_app(|app| app.active) == Some(7),
        "Ctrl+9 did not switch to the new last tab",
    )?;
    ctrl(hwnd, 9, false)?;
    require(
        location() == Some(root.clone()),
        "Ctrl+Tab did not wrap to the first tab",
    )?;
    ctrl(hwnd, 9, true)?;
    // New tabs open on Start, like stock.
    require(
        location() == Some(Location::Shell("shell:Home".into())),
        "Ctrl+Shift+Tab did not wrap to the last tab",
    )?;
    ctrl(hwnd, b'1', false)?;
    window::test_paint(hwnd);
    let (x, y) = with_app(|app| {
        let (rect, _) = app.frame.hits.crumbs.iter().find(|(_, loc)| loc == &root)?;
        Some(((rect.0 + rect.2) / 2, (rect.1 + rect.3) / 2))
    })
    .flatten()
    .ok_or("no current-folder breadcrumb")?;
    middle(hwnd, x, y);
    require(
        with_app(|app| (app.active, app.tabs.len())) == Some((8, 9))
            && location() == Some(root.clone()),
        "middle-click did not open breadcrumb in a new tab",
    )?;
    ctrl(hwnd, b'W', false)?;
    ctrl(hwnd, b'1', false)?;
    ctrl(hwnd, b'N', false)?;
    let Location::Folder(path) = root else {
        unreachable!()
    };
    require(
        polish::take_new_window_location() == Some(path),
        "Ctrl+N used the wrong folder",
    )?;
    println!(
        "PASS middle-click folder, tab and breadcrumb, reopen, numeric tabs, Ctrl+Tab, Ctrl+W and Ctrl+N target"
    );

    Ok(())
}

fn test_menu_and_size(hwnd: HWND) -> R<()> {
    require(
        window::test_click_cmdbar(hwnd, crate::commandbar::CmdButton::More),
        "More button hit",
    )?;
    require(
        polish::build_more_menu()?.labels()
            == [
                "Rückgängig",
                "",
                "In ZIP-Datei komprimieren",
                "Zu Favoriten hinzufügen",
                "Pfad kopieren",
                "",
                "Alles auswählen",
                "Nichts auswählen",
                "Auswahl umkehren",
                "",
                "Eigenschaften",
                "Optionen",
            ],
        &format!(
            "More menu labels: {:?}",
            polish::build_more_menu()?.labels()
        ),
    )?;
    select(&["child.folder", ".hidden"])?;
    polish::more_action(hwnd, &More::Invert);
    require(
        with_app(|app| {
            app.view()
                .selection
                .rows
                .iter()
                .map(|&i| app.view().listing.name(i))
                .collect::<Vec<_>>()
        }) == Some(vec!["alpha.txt".into(), "beta.tar.gz".into()]),
        "invert did not select the other two items",
    )?;
    window::test_paint(hwnd);
    require(
        with_app(|app| app.frame.status.2) == Some(Some(8510)),
        "combined status bytes",
    )?;
    polish::more_action(hwnd, &More::Clear);
    window::test_paint(hwnd);
    require(
        with_app(|app| (app.frame.status.1, app.frame.status.2)) == Some((0, None)),
        "clear selection",
    )?;
    select(&["child.folder"])?;
    window::test_paint(hwnd);
    require(
        with_app(|app| (app.frame.status.1, app.frame.status.2)) == Some((1, None)),
        "folder-only status",
    )?;
    println!(
        "PASS More menu, invert and clear, combined 8510 bytes ({}) and folder-only omission",
        reforge_shell::size(8510)
    );
    Ok(())
}

fn test_preferences(hwnd: HWND, path: &Path) -> R<()> {
    let native = explorer_prefs::read();
    require(
        native.show_hidden.is_some() && native.show_extensions.is_some(),
        "Explorer Advanced values unavailable",
    )?;
    require(
        polish::visibility(&Default::default(), native).hidden == native.show_hidden.unwrap()
            && polish::visibility(&Default::default(), native).extensions
                == native.show_extensions.unwrap(),
        "unset overrides must follow Windows",
    )?;
    let toggle = |choice| with_app(|app| polish::view_choice(hwnd, app, choice));
    require(row(".hidden").is_ok(), "initial hidden file missing")?;
    toggle(ViewChoice::Hidden);
    require(row(".hidden").is_err(), "hidden file was not removed")?;
    window::test_navigate(&path.join("child.folder"))?;
    window::test_navigate(path)?;
    require(
        row(".hidden").is_err(),
        "hidden file returned after reloading folder",
    )?;
    toggle(ViewChoice::Hidden);
    require(
        row(".hidden").is_ok(),
        "hidden file did not return after toggle",
    )?;
    toggle(ViewChoice::Extensions);
    require(
        with_app(|app| {
            let view = app.view();
            view.show_name("beta.tar.gz", false) == "beta.tar"
                && view.show_name("child.folder", true) == "child.folder"
                && view.show_name(".hidden", false) == ".hidden"
        }) == Some(true)
            && row("beta.tar.gz").is_ok(),
        "display name changed the actual filename",
    )?;
    toggle(ViewChoice::Extensions);
    require(
        with_app(|app| app.view().show_name("beta.tar.gz", false) == "beta.tar.gz") == Some(true),
        "extension did not return after toggle",
    )?;
    println!("PASS hidden and extension toggles, read-only Explorer Advanced {native:?}");
    Ok(())
}

pub(crate) fn run(parent: &Path) -> R<()> {
    crate::filework::diagnostic_mode();
    let path = std::path::absolute(parent)?.join(format!(
        "polish-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    let scratch = Scratch::create(path.clone())?;
    std::fs::create_dir(path.join("child.folder"))?;
    std::fs::write(path.join("child.folder").join("inside.txt"), [])?;
    std::fs::write(path.join("alpha.txt"), [0; 200])?;
    std::fs::write(path.join("beta.tar.gz"), [0; 8310])?;
    let hidden = path.join(".hidden");
    std::fs::write(&hidden, [])?;
    explorer_prefs::hide_fixture(&hidden)?;
    let hwnd = window::test_window_sized(&path.to_string_lossy(), 1902, 400)?;
    let result = (|| {
        test_clipboard_and_properties(hwnd, &path)?;
        test_tabs(hwnd, &path)?;
        test_menu_and_size(hwnd)?;
        test_preferences(hwnd, &path)?;
        require(
            polish::test_autocomplete(hwnd),
            "address EDIT did not initialize SHAUTOCOMPLETE",
        )?;
        println!("PASS address EDIT initialized SHAutoComplete");
        Ok(())
    })();
    window::test_close(hwnd);
    drop(scratch);
    require(!path.exists(), "scratch fixture remains")?;
    result
}
