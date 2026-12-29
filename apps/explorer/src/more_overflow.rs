//! The commands the command bar had no room for, which stock lists at the top of its "..." menu
//! (measured 2026-12-25, docs/experiments/chrome-2026-12-25.md): the icon buttons that were
//! dropped as `Umbenennen`, `Freigabe`, `Löschen`, then `Sortieren >` and `Anzeigen >` with
//! their own menus as submenus.

use crate::{
    commandbar::{self, BarLayout, CmdButton},
    menu_icons::CtxIcon,
    window::{self, App},
};
use windows::Win32::Foundation::HWND;

/// Ids of the plain commands start here, one per `CmdButton` in `ORDER`.
const ID_BASE: usize = 100;
/// The Sortieren and Anzeigen menus take these id ranges, their own ids moved up.
const ID_SORT: usize = 1000;
const ID_VIEW: usize = 2000;

/// "Nach rechts drehen" has no button, only this entry.
const ID_ROTATE_RIGHT: usize = ID_BASE + 20;

const ORDER: [CmdButton; 11] = [
    CmdButton::Cut,
    CmdButton::Copy,
    CmdButton::Paste,
    CmdButton::Rename,
    CmdButton::Share,
    CmdButton::Delete,
    CmdButton::Sort,
    CmdButton::View,
    CmdButton::Wallpaper,
    CmdButton::RotateLeft,
    CmdButton::ExtractAll,
];

/// One dropped command as a row of the menu.
pub(crate) struct Row {
    pub id: usize,
    pub label: &'static str,
    pub icon: CtxIcon,
    pub enabled: bool,
    /// Submenu entries (Sortieren, Anzeigen).
    pub sub: Option<Vec<crate::flyout_menu::MenuEntry>>,
}

fn label_and_icon(btn: CmdButton) -> (&'static str, CtxIcon) {
    // TODO: read localized command names from Windows shell/MUI resources.
    match btn {
        CmdButton::Cut => ("Ausschneiden", CtxIcon::Cut),
        CmdButton::Copy => ("Kopieren", CtxIcon::Copy),
        CmdButton::Paste => ("Einfügen", CtxIcon::Copy),
        CmdButton::Rename => ("Umbenennen", CtxIcon::Rename),
        CmdButton::Share => ("Freigabe", CtxIcon::Share),
        CmdButton::Delete => ("Löschen", CtxIcon::Delete),
        CmdButton::Sort => ("Sortieren", CtxIcon::Sort),
        CmdButton::Wallpaper => ("Als Hintergrund festlegen", CtxIcon::Wallpaper),
        CmdButton::RotateLeft => ("Nach links drehen", CtxIcon::RotateLeft),
        CmdButton::ExtractAll => ("Alle extrahieren", CtxIcon::Extract),
        _ => ("Anzeigen", CtxIcon::View),
    }
}

/// The rows for what the command bar dropped at the window's current width.
pub(crate) fn rows(app: &App) -> Vec<Row> {
    let state = app.cmdbar_state();
    let (right, _) = app.extent();
    let layout = BarLayout::compute(&state, right);
    let view = app.view();
    let group_by = view.group_by;
    let prefs = crate::polish::visibility(&app.settings_state, app.explorer_preferences);
    let mut contextual = Vec::new();
    if state.wallpaper && !layout.wallpaper {
        contextual.push(CmdButton::Wallpaper);
    }
    if state.rotatable && !layout.rotate {
        contextual.push(CmdButton::RotateLeft);
    }
    if state.zip_selected && !layout.extract {
        contextual.push(CmdButton::ExtractAll);
    }
    let mut rows: Vec<Row> = layout
        .dropped(&state)
        .into_iter()
        .chain(contextual)
        .filter_map(|btn| {
            let at = ORDER.iter().position(|&b| b == btn)?;
            let (label, icon) = label_and_icon(btn);
            let sub = match btn {
                CmdButton::Sort => Some(commandbar::sort_entries(state.sort, group_by, ID_SORT)),
                CmdButton::View => Some(commandbar::view_entries(
                    state.view_mode,
                    prefs,
                    app.right_pane,
                    ID_VIEW,
                )),
                _ => None,
            };
            Some(Row {
                id: ID_BASE + at,
                label,
                icon,
                enabled: state.is_enabled(btn),
                sub,
            })
        })
        .collect();
    // Rotating to the right is only ever in the menu.
    if state.rotatable {
        rows.push(Row {
            id: ID_ROTATE_RIGHT,
            label: "Nach rechts drehen",
            icon: CtxIcon::RotateRight,
            enabled: true,
            sub: None,
        });
    }
    rows
}

/// Carry out a choice of a dropped command. Returns whether `cmd` was one.
pub(crate) fn run(hwnd: HWND, cmd: usize) -> bool {
    if let Some(choice) = commandbar::sort_choice_from_id(cmd, ID_SORT).filter(|_| cmd >= ID_SORT) {
        if cmd < ID_VIEW {
            if matches!(choice, commandbar::SortChoice::ChooseDetails) {
                window::open_details_dialog(hwnd);
            } else {
                window::with_app(|app| {
                    let sort = app.view().sort;
                    window::sort_choice(hwnd, app, sort, choice);
                });
                window::invalidate(hwnd);
            }
        }
        return cmd < ID_VIEW;
    }
    if cmd >= ID_VIEW {
        if let Some(choice) = commandbar::view_choice_from_id(cmd, ID_VIEW) {
            window::with_app(|app| crate::polish::view_choice(hwnd, app, choice));
            window::invalidate(hwnd);
        }
        return true;
    }
    if cmd == ID_ROTATE_RIGHT {
        crate::context_menu_ui::rotate_selection(hwnd, "rotate90");
        return true;
    }
    if let Some(&btn) = cmd.checked_sub(ID_BASE).and_then(|i| ORDER.get(i)) {
        window::click_plain_command(hwnd, btn);
        return true;
    }
    false
}
