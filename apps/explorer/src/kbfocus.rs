//! Keyboard focus outside the list: which control Tab, F6 and the arrow keys lead to.
//!
//! The order is stock's, recorded with UI Automation on the PC (de-DE, build 26300, 2026-12-25,
//! `tools/compare/cycle.sh`, notes in `docs/experiments/keys-2026-12-25.md`). Tab from the list:
//!
//! list, column header (one stop for the row), view buttons of the status bar (the checked one),
//! the tab (active one), the "+" button, each enabled navigation button (Back, Forward, Up,
//! Refresh), the address box, the first crumb (one stop for the crumbs), the search box, the first
//! command bar button, the last command bar button ("Details"), the navigation pane, the list.
//! Shift+Tab walks the same stops backwards, except that the command bar is entered at its last
//! button before the "Details" button ("Weitere Optionen"). F6 visits only list, header, status
//! buttons, tab and navigation pane. Arrow keys move inside a group (header cells and tabs wrap).
//! Nothing here touches Windows, so it is tested on the host.

use crate::nav_tree::{Chevron, VisibleNavRow};

/// A place the keyboard focus can be outside the list's own items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    List,
    /// A column header cell (index among the visible columns).
    Header(usize),
    /// One of the two view buttons at the right of the status bar (0 Details, 1 large icons).
    StatusView(usize),
    Tab(usize),
    TabClose(usize),
    TabAdd,
    /// An enabled navigation button (index among the enabled ones, left to right).
    NavButton(usize),
    Address,
    /// A crumb of the address bar (0 is the first one, "Dieser PC").
    Crumb(usize),
    Search,
    /// A command bar button (index among the enabled ones, left to right; the last is "Details").
    Cmd(usize),
    NavPane,
}

/// What exists right now: the numbers the order depends on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    pub header_cols: usize,
    /// The two view buttons are shown (the window is wide enough).
    pub status_views: bool,
    /// Which view button is checked.
    pub checked_view: usize,
    pub tabs: usize,
    pub active_tab: usize,
    pub nav_buttons: usize,
    pub address: bool,
    pub crumbs: usize,
    pub search: bool,
    pub cmds: usize,
    pub nav_pane: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrow {
    Left,
    Right,
    Up,
    Down,
}

/// The place in the Tab order a stop belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    List,
    Header,
    Status,
    Tabs,
    TabAdd,
    Nav(usize),
    Address,
    Crumbs,
    Search,
    CmdGroup,
    CmdLast,
    NavPane,
}

impl Shape {
    fn slots(&self, f6: bool) -> Vec<Slot> {
        let mut v = vec![Slot::List];
        if self.header_cols > 0 {
            v.push(Slot::Header);
        }
        if self.status_views {
            v.push(Slot::Status);
        }
        if self.tabs > 0 {
            v.push(Slot::Tabs);
        }
        if f6 {
            if self.nav_pane {
                v.push(Slot::NavPane);
            }
            return v;
        }
        v.push(Slot::TabAdd);
        v.extend((0..self.nav_buttons).map(Slot::Nav));
        if self.address {
            v.push(Slot::Address);
        }
        if self.crumbs > 0 {
            v.push(Slot::Crumbs);
        }
        if self.search {
            v.push(Slot::Search);
        }
        if self.cmds >= 2 {
            v.push(Slot::CmdGroup);
        }
        if self.cmds >= 1 {
            v.push(Slot::CmdLast);
        }
        if self.nav_pane {
            v.push(Slot::NavPane);
        }
        v
    }

    fn slot_of(&self, stop: Stop) -> Option<Slot> {
        Some(match stop {
            Stop::List => Slot::List,
            Stop::Header(_) => Slot::Header,
            Stop::StatusView(_) => Slot::Status,
            Stop::Tab(_) | Stop::TabClose(_) => Slot::Tabs,
            Stop::TabAdd => Slot::TabAdd,
            Stop::NavButton(i) => Slot::Nav(i),
            Stop::Address => Slot::Address,
            Stop::Crumb(_) => Slot::Crumbs,
            Stop::Search => Slot::Search,
            Stop::Cmd(i) if i + 1 == self.cmds => Slot::CmdLast,
            Stop::Cmd(_) => Slot::CmdGroup,
            Stop::NavPane => Slot::NavPane,
        })
    }

    /// Where Tab (or Shift+Tab) puts the focus when it enters `slot`.
    fn enter(&self, slot: Slot, reverse: bool) -> Stop {
        match slot {
            Slot::List => Stop::List,
            Slot::Header => Stop::Header(0),
            Slot::Status => Stop::StatusView(self.checked_view.min(1)),
            Slot::Tabs => Stop::Tab(self.active_tab.min(self.tabs.saturating_sub(1))),
            Slot::TabAdd => Stop::TabAdd,
            Slot::Nav(i) => Stop::NavButton(i),
            Slot::Address => Stop::Address,
            Slot::Crumbs => Stop::Crumb(0),
            Slot::Search => Stop::Search,
            // Entered from behind, the group gives its last button before "Details".
            Slot::CmdGroup if reverse => Stop::Cmd(self.cmds.saturating_sub(2)),
            Slot::CmdGroup => Stop::Cmd(0),
            Slot::CmdLast => Stop::Cmd(self.cmds - 1),
            Slot::NavPane => Stop::NavPane,
        }
    }

    fn step(&self, from: Stop, reverse: bool, f6: bool) -> Stop {
        let slots = self.slots(f6);
        let n = slots.len() as isize;
        let at = self
            .slot_of(from)
            .and_then(|s| slots.iter().position(|&x| x == s));
        let Some(at) = at else {
            // A stop that F6 does not visit: carry on with the next one that exists.
            let all = self.slots(false);
            let pos = self
                .slot_of(from)
                .and_then(|s| all.iter().position(|&x| x == s))
                .unwrap_or(0);
            let mut i = pos as isize;
            for _ in 0..all.len() {
                i = (i + if reverse { -1 } else { 1 }).rem_euclid(all.len() as isize);
                if slots.contains(&all[i as usize]) {
                    return self.enter(all[i as usize], reverse);
                }
            }
            return Stop::List;
        };
        let next = (at as isize + if reverse { -1 } else { 1 }).rem_euclid(n);
        self.enter(slots[next as usize], reverse)
    }

    /// Tab (`reverse`: Shift+Tab).
    pub fn tab(&self, from: Stop, reverse: bool) -> Stop {
        self.step(from, reverse, false)
    }

    /// F6 (`reverse`: Shift+F6).
    pub fn f6(&self, from: Stop, reverse: bool) -> Stop {
        self.step(from, reverse, true)
    }

    /// Alt or F10: the first command bar button.
    pub fn menu_bar(&self) -> Option<Stop> {
        (self.cmds > 0).then_some(Stop::Cmd(0))
    }

    /// The members of the tab strip's arrow group in order: each tab with its close button, then "+".
    fn tab_members(&self) -> Vec<Stop> {
        let mut v = Vec::with_capacity(self.tabs * 2 + 1);
        for i in 0..self.tabs {
            v.push(Stop::Tab(i));
            v.push(Stop::TabClose(i));
        }
        v.push(Stop::TabAdd);
        v
    }

    /// An arrow key on `from`: the stop it moves to, `None` when it does nothing there.
    pub fn arrow(&self, from: Stop, key: Arrow) -> Option<Stop> {
        let dir: isize = match key {
            Arrow::Right => 1,
            Arrow::Left => -1,
            _ => return None,
        };
        let linear = |i: usize, n: usize, make: fn(usize) -> Stop| -> Option<Stop> {
            let j = i as isize + dir;
            (0..n as isize).contains(&j).then(|| make(j as usize))
        };
        let wrap = |i: usize, n: usize, make: fn(usize) -> Stop| -> Option<Stop> {
            (n > 0).then(|| make((i as isize + dir).rem_euclid(n as isize) as usize))
        };
        match from {
            Stop::Header(i) => wrap(i, self.header_cols, Stop::Header),
            Stop::StatusView(i) if self.status_views => wrap(i, 2, Stop::StatusView),
            Stop::Tab(_) | Stop::TabClose(_) | Stop::TabAdd => {
                let members = self.tab_members();
                let at = members.iter().position(|&m| m == from)?;
                let j = (at as isize + dir).rem_euclid(members.len() as isize);
                Some(members[j as usize])
            }
            Stop::NavButton(i) => linear(i, self.nav_buttons, Stop::NavButton),
            Stop::Crumb(i) => linear(i, self.crumbs, Stop::Crumb),
            Stop::Cmd(i) => linear(i, self.cmds, Stop::Cmd),
            _ => None,
        }
    }
}

/// A key in the navigation pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavKey {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Enter,
}

/// What a navigation pane key does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavOutcome {
    /// Move the focus to this row.
    Focus(usize),
    /// Expand or collapse this node.
    Toggle(u64),
    /// Open the row's place (or toggle it when it has none).
    Open(usize),
    Nothing,
}

fn is_item(row: &VisibleNavRow) -> bool {
    matches!(row, VisibleNavRow::Item { .. })
}

fn indent_of(row: &VisibleNavRow) -> i32 {
    match row {
        VisibleNavRow::Item { indent, .. } => *indent,
        VisibleNavRow::Separator => 0,
    }
}

/// The first item row to take when the focus enters the pane with nothing chosen.
pub fn nav_first(rows: &[VisibleNavRow]) -> Option<usize> {
    rows.iter().position(is_item)
}

/// An arrow, Home, End or Enter in the tree. Left on an open node closes it, on a closed one goes
/// to its parent; Right on a closed node opens it, on an open one goes to its first child.
pub fn nav_key(rows: &[VisibleNavRow], focus: usize, key: NavKey) -> NavOutcome {
    let Some(VisibleNavRow::Item {
        id,
        chevron,
        indent,
        target,
        ..
    }) = rows.get(focus)
    else {
        return nav_first(rows).map_or(NavOutcome::Nothing, NavOutcome::Focus);
    };
    match key {
        NavKey::Down => rows
            .iter()
            .enumerate()
            .skip(focus + 1)
            .find(|(_, r)| is_item(r))
            .map_or(NavOutcome::Nothing, |(i, _)| NavOutcome::Focus(i)),
        NavKey::Up => rows[..focus]
            .iter()
            .rposition(is_item)
            .map_or(NavOutcome::Nothing, NavOutcome::Focus),
        NavKey::Home => nav_first(rows).map_or(NavOutcome::Nothing, NavOutcome::Focus),
        NavKey::End => rows
            .iter()
            .rposition(is_item)
            .map_or(NavOutcome::Nothing, NavOutcome::Focus),
        NavKey::Left => {
            if *chevron == Chevron::Expanded {
                return NavOutcome::Toggle(*id);
            }
            rows[..focus]
                .iter()
                .rposition(|r| is_item(r) && indent_of(r) < *indent)
                .map_or(NavOutcome::Nothing, NavOutcome::Focus)
        }
        NavKey::Right => match chevron {
            Chevron::Collapsed => NavOutcome::Toggle(*id),
            Chevron::Expanded => match rows.get(focus + 1) {
                Some(r) if is_item(r) && indent_of(r) > *indent => NavOutcome::Focus(focus + 1),
                _ => NavOutcome::Nothing,
            },
            Chevron::None => NavOutcome::Nothing,
        },
        NavKey::Enter => {
            if target.is_some() {
                NavOutcome::Open(focus)
            } else if *chevron != Chevron::None {
                NavOutcome::Toggle(*id)
            } else {
                NavOutcome::Nothing
            }
        }
    }
}

/// The label of a row for type-ahead (separators have none).
pub fn nav_label(rows: &[VisibleNavRow], i: usize) -> String {
    match rows.get(i) {
        Some(VisibleNavRow::Item { label, .. }) => label.clone(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::Location;

    /// The window the cycle was recorded in: Back and Forward disabled, one tab, the Details
    /// view checked, 4 columns, the address with a first crumb and "Mehr", 9 command bar buttons
    /// (Neu, Ausschneiden, Kopieren, Umbenennen, Freigabe, Löschen, Sortieren, Anzeigen, "...")
    /// and the "Details" button.
    fn recorded() -> Shape {
        Shape {
            header_cols: 4,
            status_views: true,
            checked_view: 0,
            tabs: 1,
            active_tab: 0,
            nav_buttons: 2,
            address: true,
            crumbs: 3,
            search: true,
            cmds: 10,
            nav_pane: true,
        }
    }

    fn walk(shape: &Shape, mut at: Stop, n: usize, reverse: bool, f6: bool) -> Vec<Stop> {
        let mut out = Vec::new();
        for _ in 0..n {
            at = if f6 {
                shape.f6(at, reverse)
            } else {
                shape.tab(at, reverse)
            };
            out.push(at);
        }
        out
    }

    #[test]
    fn tab_follows_the_recorded_order_and_comes_round() {
        let got = walk(&recorded(), Stop::List, 13, false, false);
        assert_eq!(
            got,
            [
                Stop::Header(0),
                Stop::StatusView(0),
                Stop::Tab(0),
                Stop::TabAdd,
                Stop::NavButton(0),
                Stop::NavButton(1),
                Stop::Address,
                Stop::Crumb(0),
                Stop::Search,
                Stop::Cmd(0),
                Stop::Cmd(9),
                Stop::NavPane,
                Stop::List,
            ]
        );
    }

    #[test]
    fn shift_tab_enters_the_command_bar_at_its_last_button_before_details() {
        let got = walk(&recorded(), Stop::List, 9, true, false);
        assert_eq!(
            got,
            [
                Stop::NavPane,
                Stop::Cmd(9),
                Stop::Cmd(8),
                Stop::Search,
                Stop::Crumb(0),
                Stop::Address,
                Stop::NavButton(1),
                Stop::NavButton(0),
                Stop::TabAdd,
            ]
        );
    }

    #[test]
    fn f6_visits_only_the_big_regions() {
        let got = walk(&recorded(), Stop::List, 5, false, true);
        assert_eq!(
            got,
            [
                Stop::Header(0),
                Stop::StatusView(0),
                Stop::Tab(0),
                Stop::NavPane,
                Stop::List
            ]
        );
    }

    #[test]
    fn f6_from_a_stop_it_does_not_visit_moves_on_to_the_next_region() {
        let s = recorded();
        assert_eq!(s.f6(Stop::Search, false), Stop::NavPane);
        assert_eq!(s.f6(Stop::Search, true), Stop::Tab(0));
    }

    #[test]
    fn the_checked_view_button_and_active_tab_are_where_tab_lands() {
        let mut s = recorded();
        s.checked_view = 1;
        s.tabs = 3;
        s.active_tab = 2;
        assert_eq!(s.tab(Stop::Header(2), false), Stop::StatusView(1));
        assert_eq!(s.tab(Stop::StatusView(1), false), Stop::Tab(2));
    }

    #[test]
    fn missing_parts_are_skipped() {
        let s = Shape {
            nav_pane: false,
            status_views: false,
            search: false,
            header_cols: 0,
            cmds: 1,
            ..recorded()
        };
        assert_eq!(s.tab(Stop::List, false), Stop::Tab(0));
        assert_eq!(s.tab(Stop::Crumb(0), false), Stop::Cmd(0));
        assert_eq!(s.tab(Stop::Cmd(0), false), Stop::List);
    }

    #[test]
    fn header_and_tab_arrows_wrap() {
        let s = recorded();
        assert_eq!(
            s.arrow(Stop::Header(3), Arrow::Right),
            Some(Stop::Header(0))
        );
        assert_eq!(s.arrow(Stop::Header(0), Arrow::Left), Some(Stop::Header(3)));
        // One tab: tab, its close button, "+", and round again (recorded).
        assert_eq!(s.arrow(Stop::Tab(0), Arrow::Right), Some(Stop::TabClose(0)));
        assert_eq!(s.arrow(Stop::TabAdd, Arrow::Right), Some(Stop::Tab(0)));
        assert_eq!(s.arrow(Stop::Tab(0), Arrow::Left), Some(Stop::TabAdd));
    }

    #[test]
    fn command_bar_arrows_stop_at_the_ends() {
        let s = recorded();
        assert_eq!(s.arrow(Stop::Cmd(8), Arrow::Right), Some(Stop::Cmd(9)));
        assert_eq!(s.arrow(Stop::Cmd(9), Arrow::Left), Some(Stop::Cmd(8)));
        assert_eq!(s.arrow(Stop::Cmd(9), Arrow::Right), None);
        assert_eq!(s.arrow(Stop::Cmd(0), Arrow::Left), None);
    }

    #[test]
    fn alt_and_f10_go_to_the_first_command() {
        assert_eq!(recorded().menu_bar(), Some(Stop::Cmd(0)));
        assert_eq!(Shape::default().menu_bar(), None);
    }

    fn item(id: u64, label: &str, chevron: Chevron, indent: i32, target: bool) -> VisibleNavRow {
        VisibleNavRow::Item {
            id,
            label: label.into(),
            target: target.then(|| Location::folder("C:\\")),
            icon: None,
            chevron,
            indent,
            pinned: false,
        }
    }

    fn tree() -> Vec<VisibleNavRow> {
        vec![
            item(1, "Downloads", Chevron::None, 0, true),
            VisibleNavRow::Separator,
            item(2, "Dieser PC", Chevron::Expanded, 0, true),
            item(3, "Lokaler Datenträger (C:)", Chevron::Collapsed, 1, true),
            item(4, "Volume (X:)", Chevron::Collapsed, 1, true),
            item(5, "Netzwerk", Chevron::Collapsed, 0, true),
        ]
    }

    #[test]
    fn tree_up_and_down_skip_separators_and_stop_at_the_ends() {
        let t = tree();
        assert_eq!(nav_key(&t, 0, NavKey::Down), NavOutcome::Focus(2));
        assert_eq!(nav_key(&t, 2, NavKey::Up), NavOutcome::Focus(0));
        assert_eq!(nav_key(&t, 0, NavKey::Up), NavOutcome::Nothing);
        assert_eq!(nav_key(&t, 5, NavKey::Down), NavOutcome::Nothing);
        assert_eq!(nav_key(&t, 3, NavKey::Home), NavOutcome::Focus(0));
        assert_eq!(nav_key(&t, 0, NavKey::End), NavOutcome::Focus(5));
    }

    #[test]
    fn tree_left_and_right_collapse_expand_and_walk_to_parent_and_child() {
        let t = tree();
        assert_eq!(nav_key(&t, 3, NavKey::Right), NavOutcome::Toggle(3));
        assert_eq!(nav_key(&t, 2, NavKey::Right), NavOutcome::Focus(3));
        assert_eq!(nav_key(&t, 2, NavKey::Left), NavOutcome::Toggle(2));
        assert_eq!(nav_key(&t, 3, NavKey::Left), NavOutcome::Focus(2));
        assert_eq!(nav_key(&t, 0, NavKey::Left), NavOutcome::Nothing);
        assert_eq!(nav_key(&t, 0, NavKey::Right), NavOutcome::Nothing);
    }

    #[test]
    fn tree_enter_opens_the_place() {
        let t = tree();
        assert_eq!(nav_key(&t, 4, NavKey::Enter), NavOutcome::Open(4));
    }

    #[test]
    fn tree_labels_for_type_ahead() {
        let t = tree();
        assert_eq!(nav_label(&t, 5), "Netzwerk");
        assert_eq!(nav_label(&t, 1), "");
        assert_eq!(nav_first(&t), Some(0));
    }
}
