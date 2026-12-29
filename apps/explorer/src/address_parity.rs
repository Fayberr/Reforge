//! Offscreen chrome uses the same Frame as the interactive window, including address/search.
use crate::{frame::Frame, nav, parity, tabs, view::ListView};

pub fn paint(canvas: &mut reforge_ui::Canvas, view: &ListView, dir: &str) {
    let mut frame = Frame::new(None);
    let mut shell = reforge_shell::ShellInfo::new();
    frame.tabs.labels.push(tabs::Label {
        loading: false,
        title: reforge_shell::display_name(dir),
        icon: shell.icon(dir, "", true),
        search: false,
    });
    frame.status = (
        view.listing.len(),
        view.selection.rows.len(),
        view.selected_bytes(),
    );
    frame.cmdbar_state = crate::commandbar::CommandBarState {
        shell_capabilities: None,
        is_this_pc: view.this_pc.is_some(),
        is_home: view.is_home(),
        is_bin: false,
        bin_has_items: false,
        is_gallery: false,
        selection_count: view.selection.rows.len(),
        files_only: false,
        wallpaper: false,
        rotatable: false,
        has_clipboard_files: false,
        is_search: false,
        searching: false,
        in_archive: false,
        zip_selected: false,
        sort: view.sort,
        view_mode: view.view_mode,
        hovered: None,
        active_menu: None,
        preview_open: false,
        preview_used: true,
    };
    frame.has_subfolders =
        view.this_pc.is_some() || crate::subfolders::listing_has_browsable(&view.listing);
    frame.paint(
        canvas,
        &nav::Location::folder(dir),
        [true, false, true],
        parity::PANE_RIGHT as i32,
        parity::PANE_BOTTOM as i32 + crate::frame::STATUS_H,
        false,
        false,
    );
}

/// The supplied regions partition the requested fields, including their gap and rounded corners.
pub fn compare(reference: &parity::Reference, canvas: &reforge_ui::Canvas) {
    for (name, left, right) in [("address bar", 209, 1398), ("search box", 1398, 1899)] {
        let mut totals = [0; 5];
        let mut diffs = [0; 5];
        for y in 48..80 {
            for x in left..right {
                let in_rect = |l, r, t, b| (l..r).contains(&x) && (t..b).contains(&y);
                let region = if in_rect(220, 242, 54, 76)
                    || [(252, 272), (350, 378), (460, 490), (584, 614)]
                        .iter()
                        .any(|&(l, r)| in_rect(l, r, 54, 76))
                {
                    1
                } else if in_rect(280, 344, 54, 76)
                    || in_rect(381, 457, 54, 76)
                    || in_rect(493, 584, 54, 76)
                {
                    2
                } else if in_rect(1860, 1888, 54, 76) {
                    3
                } else if in_rect(1415, 1810, 54, 76) {
                    4
                } else {
                    0
                };
                totals[region] += 1;
                diffs[region] += reference.count(canvas, x, y, x + 1, y + 1);
            }
        }
        println!(
            "{name}: {} of {} pixels differ",
            diffs.iter().sum::<usize>(),
            totals.iter().sum::<usize>()
        );
        for (i, label) in [
            "field bg & corners",
            "monitor & chevrons",
            "breadcrumb text",
            "search glyph",
            "placeholder text",
        ]
        .iter()
        .enumerate()
        {
            println!("  {label:24} {:6} of {:6}", diffs[i], totals[i]);
        }
    }
}
