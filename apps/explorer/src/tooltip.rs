//! Explorer tooltip content and dwell handling wired onto `reforge_kit::tooltip`.

#[cfg(test)]
use reforge_kit::tooltip::layout_lines;
#[cfg_attr(not(windows), allow(unused_imports))]
pub use reforge_kit::tooltip::{
    CAPTION_DWELL_MS, DWELL_MS, Dwell, HELP_DWELL_MS, ITEM_DWELL_MS, TIMER,
};

use crate::hover::{CmdButton, HoverTarget, NavButton};

/// Tooltip keys of the window's own controls start here; list items use their row index.
pub const CHROME_KEY_BASE: usize = 1 << 40;

/// How long stock waits before the tooltip with this key: a row index, or `CHROME_KEY_BASE` plus
/// the control's number from `chrome_id`.
pub fn dwell_ms(key: usize) -> u32 {
    match key.checked_sub(CHROME_KEY_BASE) {
        None => ITEM_DWELL_MS,
        Some(31 | 32) => CAPTION_DWELL_MS,
        Some(40..50) => HELP_DWELL_MS,
        Some(_) => DWELL_MS,
    }
}

/// Small stable number for a control that has a tooltip (`None` for the others).
pub fn chrome_id(target: HoverTarget) -> Option<usize> {
    Some(match target {
        HoverTarget::NavButton(NavButton::Up) => 1,
        HoverTarget::NavButton(NavButton::Refresh) => 2,
        HoverTarget::CmdButton(button) => match button {
            CmdButton::New => 10,
            CmdButton::Cut => 11,
            CmdButton::Copy => 12,
            CmdButton::Paste => 13,
            CmdButton::Rename => 14,
            CmdButton::Share => 15,
            CmdButton::Delete => 16,
            CmdButton::Sort => 17,
            CmdButton::View => 18,
            CmdButton::More => 19,
            CmdButton::Preview => 20,
            _ => return None,
        },
        HoverTarget::Tab(crate::tabs::Hit::Add) => 30,
        HoverTarget::Tab(crate::tabs::Hit::Minimize) => 31,
        HoverTarget::Tab(crate::tabs::Hit::CloseWindow) => 32,
        HoverTarget::Tab(crate::tabs::Hit::Tab(tab)) => 100 + tab,
        HoverTarget::Tab(crate::tabs::Hit::CloseTab(tab)) => 100_000 + tab,
        HoverTarget::StatusViewBtn(button) => 40 + button,
        _ => return None,
    })
}

/// The text of the tooltip stock shows for a control of its window. Measured on stock on
/// 2026-12-21 by giving each control keyboard focus (WinUI shows the same tooltip then) and reading
/// it through UI Automation. `current` is the name of the folder being shown and `parent` the name
/// of the folder one level up. Back, Forward and the controls that showed no tooltip are not listed.
pub fn chrome_text(target: HoverTarget, current: &str, parent: &str) -> Option<String> {
    let text = match target {
        HoverTarget::NavButton(NavButton::Up) => {
            format!("Hoch nach \"{parent}\" (Alt + Pfeil nach oben)")
        }
        HoverTarget::NavButton(NavButton::Refresh) => format!("\"{current}\" aktualisieren (F5)"),
        HoverTarget::CmdButton(button) => match button {
            CmdButton::New => "Ein neues Element am aktuellen Speicherort erstellen.",
            CmdButton::Cut => "Ausschneiden",
            CmdButton::Copy => "Kopieren",
            CmdButton::Paste => "Einfügen",
            CmdButton::Rename => "Umbenennen",
            CmdButton::Share => "Freigabe",
            CmdButton::Delete => "Löschen",
            CmdButton::Sort => "Optionen zum Sortieren und Gruppieren.",
            CmdButton::View => "Layout- und Ansichtsoptionen.",
            CmdButton::More => "Weitere Infos",
            CmdButton::Preview => "Das Vorschaufenster ein- oder ausblenden.",
            _ => return None,
        }
        .to_owned(),
        HoverTarget::Tab(crate::tabs::Hit::Add) => "Neuer Tab (STRG+T)".to_owned(),
        HoverTarget::Tab(crate::tabs::Hit::CloseTab(_)) => "Tab schließen (STRG+W)".to_owned(),
        // A tab shows its folder's name.
        HoverTarget::Tab(crate::tabs::Hit::Tab(_)) => current.to_owned(),
        _ => return None,
    };
    Some(text)
}

/// The name stock shows for a folder path: its last component (a drive root keeps its letter).
pub fn folder_display_name(path: &str) -> String {
    let trimmed = path.trim_end_matches('\\');
    match trimmed.rsplit_once('\\') {
        Some((_, name)) if !name.is_empty() => name.to_owned(),
        _ if trimmed.is_empty() => String::new(),
        _ => format!("{trimmed}\\"),
    }
}

pub fn item_lines(name: &str, kind: &str, size: Option<&str>, modified: &str) -> Vec<String> {
    let mut lines = vec![name.replace(['\r', '\n', '\t'], " ")];
    if !kind.is_empty() {
        lines.push(format!("Typ: {kind}"));
    }
    if let Some(size) = size {
        lines.push(format!("Größe: {size}"));
    }
    if !modified.is_empty() {
        lines.push(format!("Änderungsdatum: {modified}"));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chrome_tooltips_use_the_measured_texts() {
        use crate::hover::{CmdButton, HoverTarget, NavButton};
        let text = |t| chrome_text(t, "Run", "Fixtures");
        assert_eq!(
            text(HoverTarget::CmdButton(CmdButton::Cut)).as_deref(),
            Some("Ausschneiden")
        );
        assert_eq!(
            text(HoverTarget::CmdButton(CmdButton::More)).as_deref(),
            Some("Weitere Infos")
        );
        assert_eq!(
            text(HoverTarget::NavButton(NavButton::Up)).as_deref(),
            Some("Hoch nach \"Fixtures\" (Alt + Pfeil nach oben)")
        );
        assert_eq!(
            text(HoverTarget::NavButton(NavButton::Refresh)).as_deref(),
            Some("\"Run\" aktualisieren (F5)")
        );
        assert_eq!(
            text(HoverTarget::Tab(crate::tabs::Hit::Add)).as_deref(),
            Some("Neuer Tab (STRG+T)")
        );
        assert_eq!(text(HoverTarget::NavButton(NavButton::Back)), None);
        assert_eq!(text(HoverTarget::CmdButton(CmdButton::ExtractAll)), None);
        assert_eq!(text(HoverTarget::ListItem(3)), None);
    }

    #[test]
    fn every_tooltip_has_an_id_and_the_ids_differ() {
        use crate::hover::{CmdButton, HoverTarget};
        let buttons = [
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
        ];
        let mut ids: Vec<usize> = buttons
            .iter()
            .map(|b| chrome_id(HoverTarget::CmdButton(*b)).expect("id"))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), buttons.len());
        assert!(chrome_id(HoverTarget::ListItem(0)).is_none());
    }

    #[test]
    fn folder_names_for_the_up_tooltip() {
        assert_eq!(folder_display_name("C:\\Users\\derfa\\"), "derfa");
        assert_eq!(folder_display_name("C:\\Users"), "Users");
        assert_eq!(folder_display_name("C:\\"), "C:\\");
        assert_eq!(folder_display_name(""), "");
    }

    #[test]
    fn folders_omit_size_and_names_are_safe() {
        assert_eq!(
            item_lines("Full\nname", "Ordner", None, "01.01.2026"),
            ["Full name", "Typ: Ordner", "Änderungsdatum: 01.01.2026"]
        );
        assert_eq!(
            item_lines("image.png", "PNG", Some("12 KB"), "")[2],
            "Größe: 12 KB"
        );
    }
    #[test]
    fn layout_wraps_unicode_and_bounds_work() {
        let lines = layout_lines(&["Ä文".repeat(100)], 20, |s| s.chars().count() as i32 * 5);
        assert_eq!(lines.len(), 10);
        assert!(lines.last().unwrap().ends_with('…'));
        assert!(lines.iter().all(|l| l.chars().count() <= 5));
        assert!(layout_lines(&["name".into()], 0, |s| s.len() as i32).is_empty());
    }
    #[test]
    fn each_kind_of_tooltip_has_stocks_delay() {
        use crate::hover::{CmdButton, HoverTarget};
        assert_eq!(dwell_ms(3), ITEM_DWELL_MS);
        let control = |t| dwell_ms(CHROME_KEY_BASE + chrome_id(t).unwrap());
        assert_eq!(control(HoverTarget::CmdButton(CmdButton::View)), DWELL_MS);
        assert_eq!(control(HoverTarget::StatusViewBtn(1)), HELP_DWELL_MS);
        assert_eq!(
            control(HoverTarget::Tab(crate::tabs::Hit::CloseWindow)),
            CAPTION_DWELL_MS
        );
        assert_eq!(
            control(HoverTarget::Tab(crate::tabs::Hit::Tab(2))),
            DWELL_MS
        );
    }

    #[test]
    fn dwell_arms_once_and_dismissal_requires_new_dwell() {
        let mut d = Dwell::default();
        assert!(d.hover(Some(2)));
        assert!(!d.hover(Some(2)));
        assert_eq!(d.fire(), Some(2));
        assert_eq!(d.fire(), None);
        assert!(!d.hover(None));
        assert!(d.hover(Some(2)));
        assert_eq!(d.fire(), Some(2));
    }
}

#[cfg(windows)]
pub use native::ItemTooltip;

/// Posted to the window when a background info tip query has finished.
#[cfg(windows)]
pub const WM_APP_INFOTIP: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 11;
#[cfg(windows)]
pub use reforge_kit::tooltip::{force_for_test, suppress};

#[cfg(windows)]
mod native {
    use reforge_kit::tooltip::{TooltipPopup, TooltipStyle, is_suppressed};
    use std::sync::mpsc::Receiver;
    use windows::Win32::Foundation::{HWND, POINT};

    use super::*;
    use crate::{
        details_pane::RightPaneMode,
        frame::CONTENT_X,
        window::{self, App},
    };

    /// The name of the folder the Up button goes to.
    fn parent_folder_name(app: &App) -> String {
        if let Some(shell) = &app.view().namespace {
            return shell
                .data
                .parent
                .as_ref()
                .map(|t| t.name.clone())
                .unwrap_or_default();
        }
        // This PC and the Desktop are named by Windows.
        let named = |parsing_name: &str| {
            reforge_shell::shell_item_info(parsing_name)
                .map(|(name, _)| name)
                .unwrap_or_default()
        };
        match app.tabs[app.active].history.current().parent() {
            Some(crate::nav::Location::Folder(path)) => folder_display_name(&path),
            Some(crate::nav::Location::ThisPc) => named("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"),
            // The Desktop namespace has no name under its own ID; its folder's name is the one.
            Some(crate::nav::Location::Shell(id)) if crate::nav::is_desktop_root(&id) => {
                named("shell:Desktop")
            }
            _ => String::new(),
        }
    }

    #[derive(Default)]
    pub struct ItemTooltip {
        dwell: Dwell,
        point: (i32, i32),
        popup: TooltipPopup,
        shell: Option<reforge_shell::ShellInfo>,
        /// The item tooltip being fetched: its row, where it goes and the channel its lines
        /// arrive on.
        pending: Option<(usize, POINT, Receiver<Vec<String>>)>,
    }

    impl ItemTooltip {
        /// The text and size of the tooltip on screen, if there is one.
        pub fn showing(&self) -> Option<(&str, (i32, i32))> {
            self.popup.showing()
        }

        pub fn dismiss(&mut self, hwnd: HWND) {
            reforge_win::popup::stop_timer(hwnd, TIMER);
            self.popup.dismiss();
            self.dwell = Dwell::default();
            self.pending = None;
        }

        pub fn hover(hwnd: HWND, app: &mut App, x: i32, y: i32) {
            if is_suppressed()
                || crate::flyout_menu::is_open()
                || crate::filework::editing()
                || app.tab_drag.is_active()
                || app.view().pending_folder.is_some()
            {
                app.tooltip.dismiss(hwnd);
                return;
            }
            let row = app.view().item_at(x, y, app.layout).or_else(|| {
                Self::control_at(app, x, y)
                    .and_then(chrome_id)
                    .map(|id| CHROME_KEY_BASE + id)
            });
            let old = app.tooltip.dwell.current();
            if old != row {
                app.tooltip.pending = None;
                app.tooltip.popup.dismiss();
                reforge_win::popup::stop_timer(hwnd, TIMER);
            }
            app.tooltip.point = (x - CONTENT_X, y - app.fullscreen.top_shift());
            if app.tooltip.dwell.hover(row)
                && let Some(key) = row
            {
                // `Start`'s and `Galerie`'s item tooltips are the XAML ones, with their delay.
                let wait =
                    if key < CHROME_KEY_BASE && (app.view().is_home() || app.view().is_gallery()) {
                        DWELL_MS
                    } else {
                        dwell_ms(key)
                    };
                reforge_win::popup::arm_timer(hwnd, TIMER, wait);
            }
        }

        /// The control of the window under the pointer, for its tooltip. Unlike the hover
        /// highlight this includes the active tab.
        fn control_at(app: &App, x: i32, y: i32) -> Option<HoverTarget> {
            if !app.fullscreen.is_active()
                && (0..crate::tabs::HEIGHT).contains(&y)
                && let Some(hit) = app.frame.tabs.geometry.hit(x, y)
            {
                return Some(HoverTarget::Tab(hit));
            }
            app.resolve_hover(x, y, false).map(|(target, _)| target)
        }

        pub fn tick(hwnd: HWND) {
            reforge_win::popup::stop_timer(hwnd, TIMER);
            let Some((lines, at, style, over)) = window::with_app(|app| {
                if is_suppressed() || crate::flyout_menu::is_open() || crate::filework::editing() {
                    app.tooltip.dismiss(hwnd);
                    return None;
                }
                let row = app.tooltip.dwell.fire()?;
                let (x, y) = app.tooltip.point;
                let dy = app.fullscreen.top_shift();
                let (rx, ry) = (x + CONTENT_X, y + dy);
                if row >= CHROME_KEY_BASE {
                    let target = Self::control_at(app, rx, ry)?;
                    if chrome_id(target).map(|id| CHROME_KEY_BASE + id) != Some(row) {
                        return None;
                    }
                    // The classic boxes start 18 px below the pointer.
                    let below = |style, text: String| {
                        let at = reforge_win::namespace::screen_point(hwnd, POINT { x, y: y + 18 });
                        Some((vec![text], at, style, None))
                    };
                    match target {
                        HoverTarget::StatusViewBtn(button) => {
                            let id = if button == 0 { 36001 } else { 36000 };
                            return below(TooltipStyle::Help, reforge_win::search::shell_text(id)?);
                        }
                        HoverTarget::Tab(crate::tabs::Hit::Minimize) => {
                            return below(
                                TooltipStyle::Caption,
                                reforge_win::search::user_text(900)?,
                            );
                        }
                        HoverTarget::Tab(crate::tabs::Hit::CloseWindow) => {
                            return below(
                                TooltipStyle::Caption,
                                reforge_win::search::user_text(905)?,
                            );
                        }
                        _ => {}
                    }
                    let shown_tab = match target {
                        HoverTarget::Tab(crate::tabs::Hit::Tab(tab)) => tab,
                        _ => app.active,
                    };
                    let current = app.tabs.get(shown_tab)?.title.clone();
                    let parent = parent_folder_name(app);
                    let pane = if app.right_pane == RightPaneMode::None && app.preview_open {
                        RightPaneMode::Preview
                    } else {
                        app.right_pane
                    };
                    let details = target == HoverTarget::CmdButton(CmdButton::Preview)
                        && crate::commandbar::reads_details(&app.cmdbar_state(), pane);
                    let text = if details {
                        "Das Detailfenster ein- oder ausblenden.".to_owned()
                    } else {
                        chrome_text(target, &current, &parent)?
                    };
                    // The pointer itself: stock places these relative to it.
                    let at = reforge_win::namespace::screen_point(hwnd, POINT { x, y });
                    return Some((vec![text], at, TooltipStyle::Chrome, None));
                }
                let view = app.view();
                if view.item_at(rx, ry, app.layout) != Some(row) {
                    return None;
                }
                // `Start` and `Galerie` use a control's tooltip for their items.
                if let Some(tip) = view.page_tip(row, app.layout) {
                    let (lines, rect, gap) = (tip.lines, tip.item, tip.gap);
                    let corner = |px, py| {
                        reforge_win::namespace::screen_point(
                            hwnd,
                            POINT {
                                x: px - CONTENT_X,
                                y: py - dy,
                            },
                        )
                    };
                    let (from, to) = (corner(rect.0, rect.1), corner(rect.2, rect.3));
                    // Stock centres an item's first tooltip on the item; later ones follow the
                    // pointer (seen on stock, 2026-12-24).
                    if tip.first {
                        let over = Some(((from.x, from.y, to.x, to.y), gap));
                        return Some((lines, from, TooltipStyle::Chrome, over));
                    }
                    let at = reforge_win::namespace::screen_point(hwnd, POINT { x, y });
                    return Some((lines, at, TooltipStyle::Chrome, None));
                }
                let e = view.listing.entry(row);
                let name = view.listing.name(row);
                let is_dir = e.is_dir();
                let kind = view
                    .namespace
                    .as_ref()
                    .map(|n| n.row(row).type_name.clone())
                    .or_else(|| {
                        view.this_pc
                            .as_ref()
                            .and_then(|drives| drives.get(row).map(|d| d.kind.clone()))
                    });
                let size = (!e.is_dir()).then(|| reforge_shell::size(e.size));
                let modified = if e.modified == 0 {
                    String::new()
                } else {
                    reforge_shell::date_time(e.modified)
                };
                let path = view.full_path(row);
                let kind = kind.unwrap_or_else(|| {
                    app.tooltip
                        .shell
                        .get_or_insert_with(reforge_shell::ShellInfo::new)
                        .type_name(&name, is_dir)
                });
                // Shown when the shell has no info tip for the item.
                let fallback = item_lines(&name, &kind, size.as_deref(), &modified);
                // Stock's item tooltip starts 18 px below the pointer, at its column.
                let at = reforge_win::namespace::screen_point(hwnd, POINT { x, y: y + 18 });
                app.tooltip.pending = Some((row, at, Self::fetch(hwnd, path, fallback)));
                None
            })
            .flatten() else {
                return;
            };
            let mut popup = TooltipPopup::default();
            let shown = if let Some((item, gap)) = over {
                popup.show_over(hwnd, item, gap, &lines, style)
            } else if style == TooltipStyle::Chrome {
                popup.show_at_pointer(hwnd, at, &lines, style)
            } else {
                popup.show(hwnd, at, &lines, style)
            };
            if shown {
                window::with_app(|app| {
                    app.tooltip.popup = popup;
                });
            }
        }

        /// Ask the shell for an item's info tip on a thread of its own (a folder or a slow file can
        /// take a while) and post [`WM_APP_INFOTIP`] when the lines are there.
        fn fetch(hwnd: HWND, path: String, fallback: Vec<String>) -> Receiver<Vec<String>> {
            let (send, receive) = std::sync::mpsc::channel();
            let target = hwnd.0 as isize;
            std::thread::spawn(move || {
                let lines = reforge_win::infotip::text_for_thread(&path)
                    .map(|tip| tip.lines().map(str::to_owned).collect())
                    .unwrap_or(fallback);
                // A dropped receiver means the pointer has moved on.
                if send.send(lines).is_ok() {
                    reforge_win::popup::post(target, WM_APP_INFOTIP);
                }
            });
            receive
        }

        /// Show the item tooltip whose lines have arrived, if the pointer is still on the item.
        pub fn info_tip_ready(hwnd: HWND) {
            let Some((lines, at)) = window::with_app(|app| {
                let (row, at, receive) = app.tooltip.pending.as_ref()?;
                let (row, at) = (*row, *at);
                let lines = receive.try_recv().ok()?;
                app.tooltip.pending = None;
                (app.tooltip.dwell.current() == Some(row)
                    && !is_suppressed()
                    && !crate::flyout_menu::is_open()
                    && !crate::filework::editing())
                .then_some((lines, at))
            })
            .flatten() else {
                return;
            };
            let mut popup = TooltipPopup::default();
            if popup.show(hwnd, at, &lines, TooltipStyle::InfoTip) {
                window::with_app(|app| {
                    app.tooltip.popup = popup;
                });
            }
        }
    }
}
