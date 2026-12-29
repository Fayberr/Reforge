//! The address bar's dropdowns: "..." lists the hidden parent folders, a `>` lists the folders in
//! the location before it. Stock shows names only, no icons (docs/experiments/breadcrumb-parity.md).

use std::sync::atomic::AtomicBool;

use windows::Win32::{Foundation::HWND, Foundation::POINT, Graphics::Gdi::ClientToScreen};

use crate::{
    frame::{CONTENT_X, CrumbMenu, Rect},
    nav::Location,
    window,
};

/// Menu length limit: a folder with thousands of subfolders would make an unusable menu.
const MAX_ENTRIES: usize = 500;

/// Show "..." (`Overflow`) or a chevron's folder list and go to the chosen place.
pub fn open(hwnd: HWND, which: CrumbMenu) {
    let Some((entries, rect)) = window::with_app(|app| {
        let hits = &app.frame.hits;
        match which {
            // Nearest parent first, "This PC" last.
            CrumbMenu::Overflow => Some((
                hits.hidden.iter().rev().cloned().collect::<Vec<_>>(),
                hits.overflow?,
            )),
            CrumbMenu::Chevron(i) => {
                let (rect, target) = hits.chevrons.get(i)?.clone();
                let hidden = app.view().visibility.hidden;
                Some((folders_in(target.as_ref(), hidden), rect))
            }
        }
    })
    .flatten() else {
        return;
    };
    if entries.is_empty() {
        return;
    }
    set_open(hwnd, Some(which));
    let entries_spec: Vec<_> = entries
        .iter()
        .enumerate()
        .map(|(i, (name, _))| crate::flyout_menu::MenuEntry::item(i + 1, name.clone()))
        .collect();
    let centered = which == CrumbMenu::Overflow;
    let (ax, ay) = anchor(hwnd, rect, centered);
    let chosen = crate::flyout_menu::show(
        hwnd,
        POINT { x: ax, y: ay },
        centered,
        crate::flyout_menu::MenuSpec::new(entries_spec)
            .min_width(140)
            .max_width(608)
            .max_height(340),
    )
    .map(|opt| opt.and_then(|id| id.checked_sub(1)));
    set_open(hwnd, None);
    if let Ok(Some(i)) = chosen
        && let Some((_, location)) = entries.into_iter().nth(i)
    {
        window::navigate_to(hwnd, location, None, true);
    }
}

/// Where the menu goes, in screen pixels: just below the field.
fn anchor(hwnd: HWND, rect: Rect, centered: bool) -> (i32, i32) {
    let x = if centered {
        (rect.0 + rect.2) / 2
    } else {
        rect.0 - 2
    };
    let mut point = POINT {
        x: x - CONTENT_X,
        y: rect.3 + 1,
    };
    // SAFETY: transforms a local point with our live window.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut point);
    }
    (point.x, point.y)
}

fn set_open(hwnd: HWND, menu: Option<CrumbMenu>) {
    window::with_app(|app| app.frame.crumb_menu = menu);
    window::invalidate(hwnd);
    // SAFETY: repaints our live window now, before the modal menu loop starts.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::UpdateWindow(hwnd);
    }
}

/// The folders listed by a chevron, in name order. `None` is the chevron after the monitor.
fn folders_in(location: Option<&Location>, show_hidden: bool) -> Vec<(String, Location)> {
    let mut out = match location {
        Some(Location::Folder(path)) => subfolders(path, show_hidden),
        Some(Location::ThisPc) => shell_folders("shell:MyComputerFolder"),
        Some(Location::Shell(id)) => shell_folders(id),
        Some(Location::Search { .. }) => Vec::new(),
        None => shell_folders("shell:Desktop"),
    };
    out.truncate(MAX_ENTRIES);
    out
}

fn subfolders(path: &str, show_hidden: bool) -> Vec<(String, Location)> {
    let Ok(mut listing) = reforge_shell::read_dir(path) else {
        return Vec::new();
    };
    listing.sort(reforge_shell::SortKey::Name, true);
    let base = path.trim_end_matches('\\');
    (0..listing.len())
        .filter(|&i| {
            let e = listing.entry(i);
            e.is_dir() && (show_hidden || !e.is_hidden())
        })
        .map(|i| {
            let name = listing.name(i);
            let target = Location::folder(&format!("{base}\\{name}"));
            (name, target)
        })
        .collect()
}

fn shell_folders(id: &str) -> Vec<(String, Location)> {
    const SFGAO_FOLDER: u32 = 0x2000_0000;
    let cancel = AtomicBool::new(false);
    let Ok(listing) = reforge_win::namespace::enumerate(id, &cancel) else {
        return Vec::new();
    };
    listing
        .items
        .into_iter()
        .filter(|item| item.attrs & SFGAO_FOLDER != 0)
        .map(|item| {
            let target = match &item.filesystem {
                Some(path) => Location::folder(path),
                None => Location::Shell(item.id),
            };
            (item.name, target)
        })
        .collect()
}
