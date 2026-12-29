//! Explorer UI Automation tree wired onto `reforge_kit::uia`.
//!
//! Describes the Explorer window's controls (tab strip, navigation buttons, command bar, address
//! and search boxes, list headers and visible items, status bar) and routes selection/invoke
//! through the normal mouse handlers. All COM provider boilerplate lives in `reforge_kit::uia`.

use windows::{
    Win32::Foundation::{E_FAIL, E_INVALIDARG, HWND, LPARAM, LRESULT, WPARAM},
    core::{Error, Result},
};

use reforge_kit::uia::{self as kit_uia, NodeInfo as Info, control};

use crate::{
    commandbar::{self, CmdButton},
    frame::CONTENT_X,
    window::with_app,
};

/// Most list items one query describes: the visible ones, and never more than this.
const MAX_ITEMS: usize = 2000;

/// One element of the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Id {
    Root,
    TabStrip,
    Tab(usize),
    AddTab,
    Toolbar,
    Button(CmdButton),
    Address,
    Search,
    List,
    Item(usize),
    Status,
    /// Back, Forward, Up and Refresh next to the address box.
    Nav(crate::frame::Button),
    /// The column header row of a Details list and one header in it.
    Headers,
    Header(usize),
    /// The item counts in the status bar and its two view buttons.
    StatusText,
    ViewButton(usize),
    /// The close button of a tab, a crumb of the address bar and the navigation pane (they are
    /// there for the keyboard focus).
    TabClose(usize),
    Crumb(usize),
    NavPane,
}

const ALL_CMD_BUTTONS: [CmdButton; 21] = [
    CmdButton::New,
    CmdButton::Cut,
    CmdButton::Copy,
    CmdButton::Paste,
    CmdButton::Rename,
    CmdButton::Share,
    CmdButton::Delete,
    CmdButton::Sort,
    CmdButton::View,
    CmdButton::More,
    CmdButton::Preview,
    CmdButton::SearchOptions,
    CmdButton::CloseSearch,
    CmdButton::ExtractAll,
    CmdButton::Wallpaper,
    CmdButton::RotateLeft,
    CmdButton::Filter,
    CmdButton::EmptyBin,
    CmdButton::RestoreBin,
    CmdButton::Collection,
    CmdButton::PhonePhotos,
];

const ALL_NAV_BUTTONS: [crate::frame::Button; 4] = [
    crate::frame::Button::Back,
    crate::frame::Button::Forward,
    crate::frame::Button::Up,
    crate::frame::Button::Refresh,
];

impl Id {
    /// A number that is unique for the element among its siblings and stays the same for the same
    /// thing (the runtime id of a fragment).
    fn code(self) -> i32 {
        match self {
            Id::Root => kit_uia::ROOT_ID,
            Id::TabStrip => 2,
            Id::AddTab => 3,
            Id::Toolbar => 4,
            Id::Address => 5,
            Id::Search => 6,
            Id::List => 7,
            Id::Status => 8,
            Id::StatusText => 9,
            Id::ViewButton(i) => 10 + i as i32,
            Id::Tab(i) => 100 + i as i32,
            Id::Button(button) => 200 + button as i32,
            Id::Nav(button) => 300 + button as i32,
            Id::Headers => 400,
            Id::Header(i) => 410 + i as i32,
            Id::TabClose(i) => 500 + i as i32,
            Id::NavPane => 600,
            Id::Crumb(i) => 700 + i as i32,
            Id::Item(i) => 1000 + i as i32,
        }
    }

    fn from_code(code: i32) -> Option<Self> {
        Some(match code {
            1 => Id::Root,
            2 => Id::TabStrip,
            3 => Id::AddTab,
            4 => Id::Toolbar,
            5 => Id::Address,
            6 => Id::Search,
            7 => Id::List,
            8 => Id::Status,
            9 => Id::StatusText,
            10..=99 => Id::ViewButton((code - 10) as usize),
            100..=199 => Id::Tab((code - 100) as usize),
            200..=299 => Id::Button(
                ALL_CMD_BUTTONS
                    .iter()
                    .copied()
                    .find(|&b| b as i32 == code - 200)?,
            ),
            300..=399 => Id::Nav(
                ALL_NAV_BUTTONS
                    .iter()
                    .copied()
                    .find(|&b| b as i32 == code - 300)?,
            ),
            400 => Id::Headers,
            410..=499 => Id::Header((code - 410) as usize),
            500..=599 => Id::TabClose((code - 500) as usize),
            600 => Id::NavPane,
            700..=999 => Id::Crumb((code - 700) as usize),
            1000.. => Id::Item((code - 1000) as usize),
            _ => return None,
        })
    }
}

/// The name a command bar button has (the words it shows).
pub fn button_name(button: CmdButton) -> &'static str {
    match button {
        CmdButton::New => "Neu",
        CmdButton::Cut => "Ausschneiden",
        CmdButton::Copy => "Kopieren",
        CmdButton::Paste => "Einfügen",
        CmdButton::Rename => "Umbenennen",
        CmdButton::Share => "Freigabe",
        CmdButton::Delete => "Löschen",
        CmdButton::Sort => "Sortieren",
        CmdButton::View => "Anzeigen",
        CmdButton::More => "Weitere Optionen",
        CmdButton::Preview => "Vorschau",
        CmdButton::SearchOptions => "Suchoptionen",
        CmdButton::CloseSearch => "Suche schließen",
        CmdButton::ExtractAll => "Alle extrahieren",
        CmdButton::Wallpaper => "Als Hintergrund festlegen",
        CmdButton::RotateLeft => "Nach links drehen",
        CmdButton::Filter => "Filter",
        CmdButton::EmptyBin => "Papierkorb leeren",
        CmdButton::RestoreBin => "Wiederherstellen",
        CmdButton::Collection => "Sammlung",
        CmdButton::PhonePhotos => "Telefonfotos hinzufügen",
    }
}

/// Describe `id`, or `None` when it is not on screen any more.
pub fn describe(hwnd: HWND, id: Id) -> Option<Info> {
    if id == Id::Root {
        return kit_uia::root_info(hwnd);
    }
    with_app(|app| {
        let (right, bottom) = app.extent();
        let info = |name: String, control_type: i32, automation_id, rect| {
            Info::new(name, control_type, automation_id, rect)
        };
        Some(match id {
            Id::Root => unreachable!("handled above"),
            Id::TabStrip => {
                let g = &app.frame.tabs.geometry;
                info(
                    "Registerkarten".into(),
                    control::TAB,
                    "TabView",
                    kit_uia::union_rects(g.tabs.iter().copied().chain([g.add])),
                )
            }
            Id::Tab(i) => {
                let rect = *app.frame.tabs.geometry.tabs.get(i)?;
                Info {
                    selected: Some(i == app.active),
                    invokable: true,
                    ..info(app.tabs.get(i)?.title.clone(), control::TAB_ITEM, "", rect)
                }
            }
            Id::AddTab => Info {
                invokable: true,
                ..info(
                    "Neue Registerkarte hinzufügen".into(),
                    control::BUTTON,
                    "AddButton",
                    app.frame.tabs.geometry.add,
                )
            },
            Id::Toolbar => info(
                "Befehlsleiste".into(),
                control::TOOLBAR,
                "CommandBar",
                (
                    CONTENT_X,
                    commandbar::BAR_TOP,
                    right,
                    commandbar::BAR_BOTTOM,
                ),
            ),
            Id::Button(button) => {
                let rect = app.frame.hits.cmdbar_rect(button)?;
                Info {
                    enabled: app.cmdbar_state().is_enabled(button),
                    invokable: true,
                    ..info(button_name(button).into(), control::BUTTON, "", rect)
                }
            }
            Id::Address => Info {
                value: Some(app.view().dir.clone()),
                ..info(
                    "Adressleiste".into(),
                    control::EDIT,
                    "TextBox",
                    app.frame.hits.address,
                )
            },
            Id::Search => info(
                "Suche".into(),
                control::EDIT,
                "SearchBox",
                app.frame.hits.search,
            ),
            Id::List => info(
                "Elementansicht".into(),
                control::LIST,
                "listview",
                (
                    app.layout.left,
                    crate::chrome::NAV_TOP_Y,
                    app.layout.right,
                    app.layout.bottom,
                ),
            ),
            Id::Item(i) => {
                let view = app.view();
                if i >= view.listing.len() {
                    return None;
                }
                let layout = app.layout;
                let rect = view.item_window_rect(i, layout)?;
                let name = view
                    .display_label(&view.listing.name(i), view.listing.entry(i).is_dir())
                    .to_owned();
                Info {
                    selected: Some(view.selection.rows.contains(&i)),
                    invokable: true,
                    ..info(name, control::LIST_ITEM, "", rect)
                }
            }
            Id::Nav(button) => {
                let rect = app
                    .frame
                    .hits
                    .buttons
                    .iter()
                    .find(|(_, b)| *b == button)
                    .map(|(r, _)| *r)?;
                let history = &app.tabs.get(app.active)?.history;
                let (name, enabled, auto_id) = match button {
                    crate::frame::Button::Back => ("Zurück", history.can_back(), "backButton"),
                    crate::frame::Button::Forward => {
                        ("Vorwärts", history.can_forward(), "forwardButton")
                    }
                    crate::frame::Button::Up => ("Hoch (Alt + Pfeil nach oben)", true, "upButton"),
                    crate::frame::Button::Refresh => ("Aktualisieren (F5)", true, "refreshButton"),
                };
                Info {
                    enabled,
                    invokable: true,
                    ..info(name.into(), control::BUTTON, auto_id, rect)
                }
            }
            Id::Headers => {
                let columns = app.view().visible_columns_for(app.layout);
                let (l, r) = (columns.first()?.cell_left, columns.last()?.divider_x);
                info(
                    String::new(),
                    control::HEADER,
                    "",
                    (l, crate::chrome::NAV_TOP_Y + 1, r, crate::view::ROWS_TOP),
                )
            }
            Id::Header(i) => {
                let columns = app.view().visible_columns_for(app.layout);
                let col = columns.get(i)?;
                Info {
                    invokable: true,
                    ..info(
                        col.id.label().into(),
                        control::HEADER_ITEM,
                        "",
                        (
                            col.cell_left,
                            crate::chrome::NAV_TOP_Y + 1,
                            col.divider_x,
                            crate::view::ROWS_TOP,
                        ),
                    )
                }
            }
            Id::TabClose(i) => {
                let rect = app
                    .frame
                    .tabs
                    .geometry
                    .hit_rect(crate::tabs::Hit::CloseTab(i))?;
                Info {
                    invokable: true,
                    focusable: true,
                    ..info("Tab schließen".into(), control::BUTTON, "CloseButton", rect)
                }
            }
            Id::Crumb(i) => {
                let members = crate::window::kbui::crumb_members(app);
                let m = members.get(i)?;
                Info {
                    invokable: true,
                    focusable: true,
                    ..info(m.name.clone(), control::BUTTON, "", m.ring)
                }
            }
            Id::NavPane => {
                let (_, bottom) = app.extent();
                info(
                    "Navigationsbereich".into(),
                    control::PANE,
                    "100",
                    (
                        CONTENT_X,
                        crate::chrome::NAV_TOP_Y + 1,
                        app.frame.nav_right,
                        bottom - crate::frame::STATUS_H,
                    ),
                )
            }
            Id::StatusText => {
                let view = app.view();
                let count = view.listing.len();
                let selected = view.selection.rows.len();
                let mut text = if count == 1 {
                    "1 Element".to_string()
                } else {
                    format!("{count} Elemente")
                };
                match selected {
                    0 => {}
                    1 => text.push_str(", 1 Element ausgewählt"),
                    n => text.push_str(&format!(", {n} Elemente ausgewählt")),
                }
                info(
                    text,
                    control::TEXT,
                    "StatusText",
                    (
                        CONTENT_X + 14,
                        bottom - crate::frame::STATUS_H,
                        CONTENT_X + 420,
                        bottom,
                    ),
                )
            }
            Id::ViewButton(i) => {
                let top = bottom - crate::frame::STATUS_H;
                let x = right - 52 + 24 * i as i32;
                let (name, mode, auto_id) = if i == 0 {
                    (
                        "Details",
                        crate::settings::ViewMode::Details,
                        "ViewMode_Details",
                    )
                } else {
                    (
                        "Große Symbole",
                        crate::settings::ViewMode::LargeIcons,
                        "ViewMode_LargeIcons",
                    )
                };
                Info {
                    selected: Some(app.view().view_mode == mode),
                    invokable: true,
                    ..info(
                        name.into(),
                        control::RADIO_BUTTON,
                        auto_id,
                        (x, top, x + 24, bottom),
                    )
                }
            }
            Id::Status => info(
                "Statusleiste".into(),
                control::STATUS_BAR,
                "StatusBar",
                (CONTENT_X, bottom - crate::frame::STATUS_H, right, bottom),
            ),
        })
    })
    .flatten()
}

/// The children of `id` in reading order.
pub fn children(hwnd: HWND, id: Id) -> Vec<Id> {
    let _ = hwnd;
    with_app(|app| match id {
        Id::Root => {
            let mut all = vec![Id::TabStrip];
            all.extend(app.frame.hits.buttons.iter().map(|&(_, b)| Id::Nav(b)));
            all.extend((0..crate::window::kbui::crumb_members(app).len()).map(Id::Crumb));
            all.extend([
                Id::Toolbar,
                Id::Address,
                Id::Search,
                Id::NavPane,
                Id::List,
                Id::Status,
            ]);
            all
        }
        Id::Headers => (0..app.view().visible_columns_for(app.layout).len())
            .map(Id::Header)
            .collect(),
        Id::Status => vec![Id::StatusText, Id::ViewButton(0), Id::ViewButton(1)],
        Id::TabStrip => (0..app.tabs.len())
            .map(Id::Tab)
            .chain((0..app.tabs.len()).map(Id::TabClose))
            .chain([Id::AddTab])
            .collect(),
        Id::Toolbar => app
            .frame
            .hits
            .cmdbar_buttons
            .iter()
            .map(|&(_, button)| Id::Button(button))
            .collect(),
        Id::List => {
            let layout = app.layout;
            let view = app.view();
            let details = view.view_mode == crate::settings::ViewMode::Details
                && view.this_pc.is_none()
                && !view.is_home();
            details
                .then_some(Id::Headers)
                .into_iter()
                .chain(
                    (0..view.listing.len().min(MAX_ITEMS))
                        .filter(|&i| view.item_window_rect(i, layout).is_some())
                        .map(Id::Item),
                )
                .collect()
        }
        _ => Vec::new(),
    })
    .unwrap_or_default()
}

pub fn parent(id: Id) -> Option<Id> {
    match id {
        Id::Root => None,
        Id::Tab(_) | Id::TabClose(_) | Id::AddTab => Some(Id::TabStrip),
        Id::Button(_) => Some(Id::Toolbar),
        Id::Item(_) | Id::Headers => Some(Id::List),
        Id::Header(_) => Some(Id::Headers),
        Id::StatusText | Id::ViewButton(_) => Some(Id::Status),
        _ => Some(Id::Root),
    }
}

/// A click at the centre of an element, through the window's own mouse handling.
fn click_centre(hwnd: HWND, id: Id, double: bool) -> Result<()> {
    let info = describe(hwnd, id).ok_or_else(|| Error::from(E_FAIL))?;
    let (x, y) = (
        (info.rect.0 + info.rect.2) / 2,
        (info.rect.1 + info.rect.3) / 2,
    );
    crate::window::uia_click(hwnd, x - CONTENT_X, y, double);
    Ok(())
}

/// The element that has the keyboard focus: where Tab and F6 last put it, else the list.
fn focus_element(app: &crate::window::App) -> Id {
    use crate::kbfocus::Stop;
    match app.kb.stop {
        Stop::List => Id::List,
        Stop::Header(i) => Id::Header(i),
        Stop::StatusView(i) => Id::ViewButton(i),
        Stop::Tab(i) => Id::Tab(i),
        Stop::TabClose(i) => Id::TabClose(i),
        Stop::TabAdd => Id::AddTab,
        Stop::NavButton(i) => crate::window::kbui::nav_button_at(app, i).map_or(Id::List, Id::Nav),
        Stop::Address => Id::Address,
        Stop::Crumb(i) => Id::Crumb(i),
        Stop::Search => Id::Search,
        Stop::Cmd(i) => crate::window::kbui::cmd_button_at(app, i).map_or(Id::List, Id::Button),
        Stop::NavPane => Id::NavPane,
    }
}

struct ExplorerProvider;

impl kit_uia::Provider for ExplorerProvider {
    fn describe(&self, hwnd: HWND, id: i32) -> Option<Info> {
        describe(hwnd, Id::from_code(id)?)
    }

    fn children(&self, hwnd: HWND, id: i32) -> Vec<i32> {
        Id::from_code(id)
            .map(|node| children(hwnd, node).into_iter().map(Id::code).collect())
            .unwrap_or_default()
    }

    fn parent(&self, id: i32) -> Option<i32> {
        parent(Id::from_code(id)?).map(Id::code)
    }

    fn client_x_offset(&self) -> i32 {
        CONTENT_X
    }

    fn focus_id(&self, _hwnd: HWND) -> i32 {
        with_app(|app| focus_element(app).code()).unwrap_or(Id::List.code())
    }

    fn invoke(&self, hwnd: HWND, id: i32) -> Result<()> {
        let node = Id::from_code(id).ok_or_else(|| Error::from(E_FAIL))?;
        match node {
            Id::Item(_) => click_centre(hwnd, node, true),
            _ => click_centre(hwnd, node, false),
        }
    }

    fn select(&self, hwnd: HWND, id: i32) -> Result<()> {
        let node = Id::from_code(id).ok_or_else(|| Error::from(E_INVALIDARG))?;
        match node {
            Id::Item(_) | Id::Tab(_) | Id::ViewButton(_) => click_centre(hwnd, node, false),
            _ => Err(Error::from(E_INVALIDARG)),
        }
    }

    fn add_to_selection(&self, hwnd: HWND, id: i32) -> Result<()> {
        let node = Id::from_code(id).ok_or_else(|| Error::from(E_INVALIDARG))?;
        let info = describe(hwnd, node).ok_or_else(|| Error::from(E_FAIL))?;
        match node {
            Id::Item(i) if !info.selected.unwrap_or(false) => {
                crate::window::uia_toggle_item(hwnd, i);
                Ok(())
            }
            Id::Item(_) => Ok(()),
            _ => Err(Error::from(E_INVALIDARG)),
        }
    }

    fn remove_from_selection(&self, hwnd: HWND, id: i32) -> Result<()> {
        let node = Id::from_code(id).ok_or_else(|| Error::from(E_INVALIDARG))?;
        let info = describe(hwnd, node).ok_or_else(|| Error::from(E_FAIL))?;
        match node {
            Id::Item(i) if info.selected.unwrap_or(false) => {
                crate::window::uia_toggle_item(hwnd, i);
                Ok(())
            }
            Id::Item(_) => Ok(()),
            _ => Err(Error::from(E_INVALIDARG)),
        }
    }

    fn selection_container(&self, _hwnd: HWND, id: i32) -> i32 {
        match Id::from_code(id) {
            Some(Id::Tab(_)) => Id::TabStrip.code(),
            Some(Id::ViewButton(_)) => Id::Status.code(),
            _ => Id::List.code(),
        }
    }
}

static PROVIDER: ExplorerProvider = ExplorerProvider;

/// `WM_GETOBJECT`: hand UI Automation the window's provider.
pub fn on_get_object(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    kit_uia::on_get_object(hwnd, wparam, lparam, &PROVIDER)
}

/// Disconnect the window's providers before it goes away.
pub fn on_destroy(hwnd: HWND) {
    kit_uia::on_destroy(hwnd);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn element_codes_differ_and_round_trip() {
        let ids = [
            Id::Root,
            Id::TabStrip,
            Id::Tab(0),
            Id::Tab(1),
            Id::AddTab,
            Id::Toolbar,
            Id::Button(CmdButton::New),
            Id::Button(CmdButton::Cut),
            Id::Button(CmdButton::RotateLeft),
            Id::Address,
            Id::Search,
            Id::List,
            Id::Item(0),
            Id::Item(1),
            Id::Status,
            Id::Nav(crate::frame::Button::Back),
            Id::Nav(crate::frame::Button::Up),
            Id::Headers,
            Id::Header(0),
            Id::Header(1),
            Id::StatusText,
            Id::ViewButton(0),
            Id::ViewButton(1),
        ];
        let mut codes: Vec<i32> = ids.iter().map(|id| id.code()).collect();
        for (&id, &code) in ids.iter().zip(&codes) {
            assert_eq!(Id::from_code(code), Some(id));
        }
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), ids.len());
    }

    #[test]
    fn every_button_has_a_name_without_an_em_dash() {
        for button in ALL_CMD_BUTTONS {
            let name = button_name(button);
            assert!(!name.is_empty() && !name.contains('\u{2014}'), "{button:?}");
        }
    }

    #[test]
    fn parents_lead_up_to_the_window() {
        assert_eq!(parent(Id::Root), None);
        assert_eq!(parent(Id::Tab(3)), Some(Id::TabStrip));
        assert_eq!(parent(Id::Button(CmdButton::Cut)), Some(Id::Toolbar));
        assert_eq!(parent(Id::Item(5)), Some(Id::List));
        assert_eq!(parent(Id::List), Some(Id::Root));
        assert_eq!(parent(Id::Header(2)), Some(Id::Headers));
        assert_eq!(parent(Id::Headers), Some(Id::List));
        assert_eq!(parent(Id::ViewButton(1)), Some(Id::Status));
    }

    #[test]
    fn rectangles_union() {
        assert_eq!(
            kit_uia::union_rects([(1, 2, 5, 6), (0, 3, 4, 9)].into_iter()),
            (0, 2, 5, 9)
        );
    }
}
