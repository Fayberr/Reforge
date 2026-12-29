//! Expandable navigation pane tree with asynchronous background child enumeration.
//!
//! Tree structure, flattening, chevron hit-testing, and scroll math are portable so they can
//! be unit-tested on any host. Shell/filesystem child enumeration runs on a background thread
//! on Windows and never blocks paint.

use crate::nav::Location;

/// Top y of the first navigation row in reference coordinates.
pub const NAV_ROWS_TOP: i32 = 142;
/// Height of one navigation row in pixels.
pub const NAV_ROW_H: i32 = 32;
/// Horizontal indent per tree depth level (matches reference drives under This PC = 8 px).
pub const INDENT_STEP: i32 = 8;
/// Maximum visual indent so deeply nested trees stay readable.
pub const MAX_INDENT: i32 = 160;
/// Left edge of the chevron hit zone at depth 0 (visual chevron is at x = 20..30).
pub const CHEVRON_HIT_LEFT: i32 = 12;
/// Right edge (exclusive) of the chevron hit zone at depth 0 (icon starts at x = 42).
pub const CHEVRON_HIT_RIGHT: i32 = 39;

#[cfg(windows)]
pub type NavIcon = reforge_shell::Icon;
#[cfg(not(windows))]
pub type NavIcon = ();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chevron {
    None,
    Collapsed,
    Expanded,
}

#[derive(Clone)]
pub struct NavNode {
    pub id: u64,
    pub label: String,
    pub target: Option<Location>,
    pub icon: Option<NavIcon>,
    pub expandable: bool,
    pub expanded: bool,
    pub loaded: bool,
    pub loading: bool,
    pub pinned: bool,
    pub children: Vec<NavNode>,
}

impl NavNode {
    pub fn chevron(&self) -> Chevron {
        if !self.expandable {
            Chevron::None
        } else if self.expanded {
            Chevron::Expanded
        } else {
            Chevron::Collapsed
        }
    }
}

#[derive(Clone)]
pub enum NavEntry {
    Separator,
    Node(NavNode),
}

#[derive(Clone)]
pub enum VisibleNavRow {
    Separator,
    Item {
        id: u64,
        label: String,
        target: Option<Location>,
        icon: Option<NavIcon>,
        chevron: Chevron,
        indent: i32,
        pinned: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavClick {
    ToggleChevron(u64),
    Navigate(Location),
}

#[derive(Clone)]
pub struct ChildDirSpec {
    pub label: String,
    pub target: Option<Location>,
    pub icon: Option<NavIcon>,
    pub expandable: bool,
}

pub struct NavTree {
    entries: Vec<NavEntry>,
    next_id: u64,
}

impl Default for NavTree {
    fn default() -> Self {
        Self::new()
    }
}

impl NavTree {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            next_id: 1,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn push_separator(&mut self) {
        self.entries.push(NavEntry::Separator);
    }

    pub fn push_node(&mut self, mut node: NavNode) -> u64 {
        if node.id == 0 {
            node.id = self.alloc_id();
        }
        let id = node.id;
        self.entries.push(NavEntry::Node(node));
        id
    }

    pub fn make_node(
        &mut self,
        label: String,
        target: Option<Location>,
        icon: Option<NavIcon>,
        expandable: bool,
        expanded: bool,
        pinned: bool,
    ) -> NavNode {
        let id = self.alloc_id();
        NavNode {
            id,
            label,
            target,
            icon,
            expandable,
            expanded,
            loaded: false,
            loading: false,
            pinned,
            children: Vec::new(),
        }
    }

    /// Flatten currently visible rows in display order.
    pub fn flatten(&self) -> Vec<VisibleNavRow> {
        let mut out = Vec::with_capacity(self.entries.len() + 8);
        for entry in &self.entries {
            match entry {
                NavEntry::Separator => out.push(VisibleNavRow::Separator),
                NavEntry::Node(n) => push_visible_node(n, 0, &mut out),
            }
        }
        out
    }

    /// Toggle expand/collapse for `node_id`.
    /// Returns `Some(Location)` when async child enumeration should be started.
    pub fn toggle_node(&mut self, node_id: u64) -> Option<Location> {
        let node = find_node_mut(&mut self.entries, node_id)?;
        if !node.expandable {
            return None;
        }
        if node.expanded {
            node.expanded = false;
            return None;
        }
        node.expanded = true;
        if !node.loaded && !node.loading {
            node.loading = true;
            return node.target.clone();
        }
        None
    }

    /// Apply asynchronously enumerated children to `node_id`.
    pub fn apply_children(&mut self, node_id: u64, specs: Vec<ChildDirSpec>) -> bool {
        let mut children = Vec::with_capacity(specs.len());
        for spec in specs {
            let id = self.alloc_id();
            children.push(NavNode {
                id,
                label: spec.label,
                target: spec.target,
                icon: spec.icon,
                expandable: spec.expandable,
                expanded: false,
                loaded: false,
                loading: false,
                pinned: false,
                children: Vec::new(),
            });
        }
        let Some(node) = find_node_mut(&mut self.entries, node_id) else {
            return false;
        };
        node.loading = false;
        node.loaded = true;
        if children.is_empty() {
            node.expandable = false;
            node.expanded = false;
        }
        node.children = children;
        true
    }

    /// Returns true if any node is currently loading children on a background thread.
    pub fn is_loading(&self) -> bool {
        any_loading(&self.entries)
    }

    /// Hit-test a click at reference `(x, y)` inside the navigation pane.
    /// `content_right` is the exclusive x where the nav pane body ends (before divider / scrollbar).
    pub fn hit_test(
        &self,
        x: i32,
        y: i32,
        content_left: i32,
        content_right: i32,
        scroll_px: i32,
    ) -> Option<NavClick> {
        if x < content_left || x >= content_right || y < crate::density::nav_rows_top() {
            return None;
        }
        let doc_y = y - crate::density::nav_rows_top() + scroll_px.max(0);
        if doc_y < 0 {
            return None;
        }
        let idx = (doc_y / crate::density::nav_row_h()) as usize;
        let rows = self.flatten();
        match rows.get(idx)? {
            VisibleNavRow::Separator => None,
            VisibleNavRow::Item {
                id,
                target,
                chevron,
                indent,
                ..
            } => {
                if *chevron != Chevron::None
                    && x >= CHEVRON_HIT_LEFT + *indent + crate::density::nav_content_dx()
                    && x < CHEVRON_HIT_RIGHT + *indent + crate::density::nav_content_dx()
                {
                    return Some(NavClick::ToggleChevron(*id));
                }
                target.clone().map(NavClick::Navigate)
            }
        }
    }
}

/// The first pixel row inside the pane, under its top line.
const PANE_EDGE_Y: i32 = 136;

/// Compute maximum vertical scroll in pixels for `row_count` visible nav rows.
///
/// Stock scrolls this pane in whole rows: it rests at the top, or with a row on the top edge, and
/// the last position leaves one empty row below the tree (measured 2026-12-24).
pub fn nav_max_scroll(row_count: usize, status_top: i32) -> i32 {
    let row_h = crate::density::nav_row_h();
    let rows_top = crate::density::nav_rows_top();
    let rows = row_count as i32;
    // The bar only exists when the rows themselves overflow (stock shows none when they fit).
    if rows * row_h <= (status_top - rows_top).max(0) {
        return 0;
    }
    let fit = (status_top - PANE_EDGE_Y).max(0) / row_h;
    rows_top - PANE_EDGE_Y + (rows - fit + 1).clamp(1, rows) * row_h
}

/// The resting position nearest to `scroll`.
pub fn nav_snap_scroll(scroll: i32, max_scroll: i32) -> i32 {
    let row_h = crate::density::nav_row_h();
    let start = crate::density::nav_rows_top() - PANE_EDGE_Y;
    let first = (scroll - start + row_h / 2).div_euclid(row_h);
    if first <= 0 {
        0
    } else {
        (start + first * row_h).min(max_scroll)
    }
}

/// The last row under the open node at `idx`: its children are indented further.
pub fn nav_last_child(rows: &[VisibleNavRow], idx: usize) -> Option<usize> {
    let indent_of = |row: &VisibleNavRow| match row {
        VisibleNavRow::Item { indent, .. } => Some(*indent),
        VisibleNavRow::Separator => None,
    };
    let own = indent_of(rows.get(idx)?)?;
    let children = rows[idx + 1..]
        .iter()
        .take_while(|row| indent_of(row).is_some_and(|indent| indent > own))
        .count();
    (children > 0).then_some(idx + children)
}

/// Where to scroll so that row `idx` of `row_count` shows. Stock leaves the pane alone if it
/// already does; else it goes just far enough that the last row of the tree comes into view.
/// For This PC itself it goes only as far as its last drive, `through`.
pub fn nav_reveal_scroll(
    scroll: i32,
    idx: usize,
    through: Option<usize>,
    row_count: usize,
    max_scroll: i32,
    status_top: i32,
) -> i32 {
    let row_h = crate::density::nav_row_h();
    let top = crate::density::nav_rows_top() + idx as i32 * row_h;
    let visible = |scroll: i32| top - scroll >= PANE_EDGE_Y && top - scroll + row_h <= status_top;
    let below =
        |row: usize| crate::density::nav_rows_top() + row as i32 * row_h - scroll >= status_top;
    if visible(scroll) && !through.is_some_and(below) {
        return scroll;
    }
    let fit = (status_top - PANE_EDGE_Y + row_h - 1) / row_h;
    if let Some(through) = through {
        let first = (through as i32 + 1 - fit).max(0);
        let start = crate::density::nav_rows_top() - PANE_EDGE_Y;
        return if first == 0 {
            0
        } else {
            nav_snap_scroll(start + first * row_h, max_scroll)
        };
    }
    let first = row_count as i32 - fit;
    let end = nav_snap_scroll(
        crate::density::nav_rows_top() - PANE_EDGE_Y + first * row_h,
        max_scroll,
    );
    if visible(end) {
        end
    } else {
        nav_snap_scroll(top + row_h - status_top + row_h / 2, max_scroll)
    }
}

fn push_visible_node(node: &NavNode, depth: i32, out: &mut Vec<VisibleNavRow>) {
    let indent = (depth * INDENT_STEP).min(MAX_INDENT);
    out.push(VisibleNavRow::Item {
        id: node.id,
        label: node.label.clone(),
        target: node.target.clone(),
        icon: node.icon,
        chevron: node.chevron(),
        indent,
        pinned: node.pinned,
    });
    if node.expanded {
        for child in &node.children {
            push_visible_node(child, depth + 1, out);
        }
    }
}

fn find_node_mut(entries: &mut [NavEntry], id: u64) -> Option<&mut NavNode> {
    for entry in entries {
        if let NavEntry::Node(node) = entry
            && let Some(found) = find_node_in(node, id)
        {
            return Some(found);
        }
    }
    None
}

fn find_node_in(node: &mut NavNode, id: u64) -> Option<&mut NavNode> {
    if node.id == id {
        return Some(node);
    }
    for child in &mut node.children {
        if let Some(found) = find_node_in(child, id) {
            return Some(found);
        }
    }
    None
}

fn any_loading(entries: &[NavEntry]) -> bool {
    for entry in entries {
        if let NavEntry::Node(node) = entry
            && node_any_loading(node)
        {
            return true;
        }
    }
    false
}

fn node_any_loading(node: &NavNode) -> bool {
    if node.loading {
        return true;
    }
    node.children.iter().any(node_any_loading)
}

#[cfg(windows)]
pub mod win {
    use super::*;
    use reforge_shell::{ShellInfo, SortKey, enum_shell_folders, shell_item_info};
    use std::sync::{Arc, Mutex};

    const MAX_EXPAND_CHILDREN: usize = 512;
    const FILE_ATTR_HIDDEN_SYSTEM: u32 = 0x2 | 0x4;

    /// Spawn a background worker to enumerate immediate child directories of `loc` and
    /// update `tree`, then invoke `notify`. Never called on the paint path.
    pub fn spawn_expand(
        tree: Arc<Mutex<NavTree>>,
        node_id: u64,
        loc: Location,
        notify: Arc<dyn Fn() + Send + Sync>,
    ) {
        let _ = std::thread::Builder::new()
            .name("reforge-nav-expand".into())
            .spawn(move || {
                // SAFETY: COM apartment initialization for shell icon / folder queries on this thread.
                let _ = unsafe {
                    windows::Win32::System::Com::CoInitializeEx(
                        None,
                        windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
                    )
                };
                let specs = enumerate_children(&loc);
                if let Ok(mut t) = tree.lock() {
                    t.apply_children(node_id, specs);
                }
                notify();
            });
    }

    pub fn enumerate_children(loc: &Location) -> Vec<ChildDirSpec> {
        match loc {
            Location::Folder(path) => enumerate_folder_children(path),
            Location::ThisPc => reforge_shell::drives()
                .into_iter()
                .map(|d| {
                    let icon = shell_item_info(&d.root).and_then(|(_, ic)| ic);
                    ChildDirSpec {
                        label: d.name,
                        target: Some(Location::folder(&d.root)),
                        icon,
                        expandable: true,
                    }
                })
                .collect(),
            Location::Shell(parsing) => enum_shell_folders(parsing)
                .into_iter()
                .take(MAX_EXPAND_CHILDREN)
                .map(|f| {
                    let target = if f.path.is_empty() {
                        None
                    } else {
                        crate::nav::parse_typed(&f.path, &str::to_string)
                    };
                    ChildDirSpec {
                        label: f.name,
                        target,
                        icon: f.icon,
                        expandable: true,
                    }
                })
                .collect(),
            Location::Search { .. } => Vec::new(),
        }
    }

    fn enumerate_folder_children(path: &str) -> Vec<ChildDirSpec> {
        let Ok(mut listing) = reforge_shell::read_dir(path) else {
            return Vec::new();
        };
        listing.sort(SortKey::Name, true);
        let mut shell = ShellInfo::new();
        let base = path.trim_end_matches('\\');
        let mut out = Vec::new();
        for i in 0..listing.len() {
            if out.len() >= MAX_EXPAND_CHILDREN {
                break;
            }
            let e = *listing.entry(i);
            if !e.is_dir() {
                continue;
            }
            // Skip protected OS folders that are both hidden and system ($RECYCLE.BIN, SVI).
            if (e.attrs & FILE_ATTR_HIDDEN_SYSTEM) == FILE_ATTR_HIDDEN_SYSTEM {
                continue;
            }
            let name = listing.name(i);
            let child_path = format!("{base}\\{name}\\");
            let icon = shell.icon(&child_path, &name, true);
            let expandable = folder_has_subdirs(&child_path);
            out.push(ChildDirSpec {
                label: name,
                target: Some(Location::Folder(child_path)),
                icon,
                expandable,
            });
        }
        out
    }

    fn folder_has_subdirs(path: &str) -> bool {
        let Ok(rd) = std::fs::read_dir(path) else {
            return false;
        };
        for entry in rd.take(128).flatten() {
            if let Ok(ft) = entry.file_type()
                && ft.is_dir()
            {
                return true;
            }
        }
        false
    }
}

/// The visible row that stands for a folder the tree does not show: the deepest visible tree node
/// that contains it, or "Dieser PC" when only that is visible (stock highlights that row).
///
/// `folder` is the folder's path in lower case with a trailing backslash. Only rows of the real
/// tree take part, not the Quick Access shortcuts (they have no chevron and sit at indent 0): a
/// shortcut is highlighted when it is the folder itself, never as an ancestor.
pub fn nearest_ancestor_row(rows: &[VisibleNavRow], folder: &str) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None; // (rank, row index)
    for (idx, row) in rows.iter().enumerate() {
        let VisibleNavRow::Item {
            target: Some(target),
            chevron,
            indent,
            ..
        } = row
        else {
            continue;
        };
        let rank = match target {
            Location::ThisPc if !folder.starts_with("\\\\") => Some(0),
            Location::Folder(path) if *chevron != Chevron::None || *indent >= 1 => {
                let prefix = format!("{}\\", path.trim_end_matches('\\').to_lowercase());
                (folder.starts_with(&prefix) && folder.len() > prefix.len())
                    .then(|| prefix.len() + 1)
            }
            _ => None,
        };
        if let Some(rank) = rank
            && best.is_none_or(|(r, _)| rank > r)
        {
            best = Some((rank, idx));
        }
    }
    best.map(|(_, idx)| idx)
}

/// Re-match a tab's navigation pane mark after navigating to `loc`.
/// Returns `Some(loc.clone())` when `loc` matches a visible nav-pane item directly, or `None`
/// otherwise so stale marks (for example after navigating Back from a pinned folder) are cleared.
pub fn match_nav_mark(rows: &[VisibleNavRow], loc: &Location) -> Option<Location> {
    let matched = rows.iter().any(|row| {
        let VisibleNavRow::Item {
            target: Some(t), ..
        } = row
        else {
            return false;
        };
        match (t, loc) {
            (Location::ThisPc, Location::ThisPc) => true,
            (Location::Folder(a), Location::Folder(b)) => crate::nav::with_trailing_slash(a)
                .eq_ignore_ascii_case(&crate::nav::with_trailing_slash(b)),
            (Location::Shell(a), Location::Shell(b)) => a.eq_ignore_ascii_case(b),
            _ => false,
        }
    });
    matched.then(|| loc.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tree() -> (NavTree, u64, u64) {
        let mut tree = NavTree::new();
        let mut pc = tree.make_node(
            "Dieser PC".into(),
            Some(Location::ThisPc),
            None,
            true,
            true,
            false,
        );
        pc.loaded = true;
        let drive_c = tree.make_node(
            "Lokaler Datenträger (C:)".into(),
            Some(Location::folder("C:\\")),
            None,
            true,
            false,
            false,
        );
        let c_id = drive_c.id;
        pc.children.push(drive_c);
        let pc_id = tree.push_node(pc);
        (tree, pc_id, c_id)
    }

    #[test]
    fn flatten_and_toggle_preserve_hierarchy_and_indent() {
        let (mut tree, pc_id, c_id) = sample_tree();
        let rows = tree.flatten();
        assert_eq!(rows.len(), 2);
        match &rows[1] {
            VisibleNavRow::Item {
                indent, chevron, ..
            } => {
                assert_eq!(*indent, 8);
                assert_eq!(*chevron, Chevron::Collapsed);
            }
            _ => panic!("expected item"),
        }

        // Expanding C:\ requests async load and marks loading.
        let req = tree.toggle_node(c_id);
        assert_eq!(req, Some(Location::folder("C:\\")));
        assert!(tree.is_loading());

        // Apply children -> indented to 16 px.
        tree.apply_children(
            c_id,
            vec![
                ChildDirSpec {
                    label: "Users".into(),
                    target: Some(Location::folder("C:\\Users")),
                    icon: None,
                    expandable: true,
                },
                ChildDirSpec {
                    label: "Windows".into(),
                    target: Some(Location::folder("C:\\Windows")),
                    icon: None,
                    expandable: false,
                },
            ],
        );
        assert!(!tree.is_loading());
        let rows = tree.flatten();
        assert_eq!(rows.len(), 4);
        match &rows[2] {
            VisibleNavRow::Item {
                label,
                indent,
                chevron,
                ..
            } => {
                assert_eq!(label, "Users");
                assert_eq!(*indent, 16);
                assert_eq!(*chevron, Chevron::Collapsed);
            }
            _ => panic!("expected child item"),
        }

        // Collapsing Dieser PC hides drives and grandchildren.
        assert_eq!(tree.toggle_node(pc_id), None);
        assert_eq!(tree.flatten().len(), 1);

        // Re-expanding Dieser PC restores them without reloading.
        assert_eq!(tree.toggle_node(pc_id), None);
        assert_eq!(tree.flatten().len(), 4);
    }

    #[test]
    fn chevron_hit_test_does_not_navigate() {
        let (tree, pc_id, c_id) = sample_tree();
        // Row 0 is Dieser PC (indent 0): chevron hit zone is 12..39.
        assert_eq!(
            tree.hit_test(24, NAV_ROWS_TOP + 10, 8, 273, 0),
            Some(NavClick::ToggleChevron(pc_id))
        );
        // Clicking the label navigates.
        assert_eq!(
            tree.hit_test(80, NAV_ROWS_TOP + 10, 8, 273, 0),
            Some(NavClick::Navigate(Location::ThisPc))
        );
        // Row 1 is C:\ (indent 8): chevron hit zone is 20..47.
        assert_eq!(
            tree.hit_test(30, NAV_ROWS_TOP + NAV_ROW_H + 10, 8, 273, 0),
            Some(NavClick::ToggleChevron(c_id))
        );
        assert_eq!(
            tree.hit_test(90, NAV_ROWS_TOP + NAV_ROW_H + 10, 8, 273, 0),
            Some(NavClick::Navigate(Location::folder("C:\\")))
        );
    }

    #[test]
    fn nav_scroll_math_zero_when_fitting() {
        assert_eq!(nav_max_scroll(20, 1046), 0);
        // Whole rows, with one empty row at the end.
        assert_eq!(nav_max_scroll(30, 1046), 6 + 3 * NAV_ROW_H);
    }

    #[test]
    fn the_pane_scrolls_and_reveals_rows_like_stocks() {
        // Stock at a 1260x800 window: 25 rows, the status bar at 768.
        let max = nav_max_scroll(25, 768);
        assert_eq!(max, 230);
        // A wheel notch is three rows; back up it returns to the very top.
        assert_eq!(nav_snap_scroll(3 * NAV_ROW_H, max), 102);
        assert_eq!(nav_snap_scroll(102 - 3 * NAV_ROW_H, max), 0);
        // Opening at a path on C: or X: (rows 21 and 22) puts row 5 on the top edge.
        assert_eq!(nav_reveal_scroll(0, 21, None, 25, max, 768), 166);
        assert_eq!(nav_reveal_scroll(0, 22, None, 25, max, 768), 166);
        // A row in view does not move the pane.
        assert_eq!(nav_reveal_scroll(0, 4, None, 25, max, 768), 0);
        // This PC with its two drives: three rows, so the second drive just shows (stock,
        // 2026-12-24).
        assert_eq!(nav_reveal_scroll(0, 20, Some(22), 25, max, 768), 102);
    }

    #[test]
    fn empty_children_clears_chevron() {
        let (mut tree, _, c_id) = sample_tree();
        let _ = tree.toggle_node(c_id);
        tree.apply_children(c_id, Vec::new());
        let rows = tree.flatten();
        match &rows[1] {
            VisibleNavRow::Item { chevron, .. } => assert_eq!(*chevron, Chevron::None),
            _ => panic!("expected item"),
        }
    }

    #[test]
    fn no_em_dash_in_source() {
        assert!(!include_str!("nav_tree.rs").contains('\u{2014}'));
    }

    fn item(label: &str, target: Option<Location>, chevron: Chevron, indent: i32) -> VisibleNavRow {
        VisibleNavRow::Item {
            id: 0,
            label: label.into(),
            target,
            icon: None,
            chevron,
            indent,
            pinned: false,
        }
    }

    fn sample_rows() -> Vec<VisibleNavRow> {
        vec![
            item(
                "Start",
                Some(Location::Shell("shell:Home".into())),
                Chevron::None,
                0,
            ),
            item(
                "Downloads",
                Some(Location::folder(r"C:\Users\me\Downloads")),
                Chevron::None,
                0,
            ),
            item("Dieser PC", Some(Location::ThisPc), Chevron::Expanded, 0),
            item("C:", Some(Location::folder(r"C:\")), Chevron::Collapsed, 1),
            item("X:", Some(Location::folder(r"X:\")), Chevron::Collapsed, 1),
        ]
    }

    #[test]
    fn a_hidden_folder_selects_its_drive_row() {
        let rows = sample_rows();
        assert_eq!(nearest_ancestor_row(&rows, r"c:\users\me\temp\"), Some(3));
        assert_eq!(nearest_ancestor_row(&rows, r"x:\dev\"), Some(4));
    }

    #[test]
    fn quick_access_shortcuts_are_not_ancestors() {
        let rows = sample_rows();
        // Inside Downloads: the drive row wins, not the Downloads shortcut.
        assert_eq!(
            nearest_ancestor_row(&rows, r"c:\users\me\downloads\sub\"),
            Some(3)
        );
    }

    #[test]
    fn this_pc_is_the_fallback_when_the_drive_is_collapsed_away() {
        let rows: Vec<VisibleNavRow> = sample_rows().into_iter().take(3).collect();
        assert_eq!(nearest_ancestor_row(&rows, r"c:\users\"), Some(2));
        // Network paths are not below Dieser PC.
        assert_eq!(nearest_ancestor_row(&rows, r"\\\\server\\share\\"), None);
    }

    #[test]
    fn the_folder_itself_is_not_its_own_ancestor() {
        let rows = sample_rows();
        assert_eq!(nearest_ancestor_row(&rows, r"c:\"), Some(2));
    }

    #[test]
    fn navigating_from_pinned_folder_back_to_unpinned_clears_nav_mark() {
        let mut rows = sample_rows();
        let pictures = Location::folder(r"C:\Users\me\Pictures");
        rows.insert(2, item("Bilder", Some(pictures.clone()), Chevron::None, 0));
        // Clicking Pictures matches the pinned nav item.
        let mut nav_mark = match_nav_mark(&rows, &pictures);
        assert_eq!(nav_mark, Some(pictures));

        // Navigating Back to an unpinned folder clears the stale Pictures selection.
        let demo = Location::folder(r"C:\Users\me\demo");
        nav_mark = match_nav_mark(&rows, &demo);
        assert_eq!(nav_mark, None);

        // Case-insensitive and trailing-slash tolerant matching for pinned folders.
        assert_eq!(
            match_nav_mark(&rows, &Location::Folder(r"c:\users\me\pictures".into())),
            Some(Location::Folder(r"c:\users\me\pictures".into()))
        );
        // Search results do not match any nav-pane item.
        assert_eq!(
            match_nav_mark(&rows, &Location::search(r"C:\Users\me\Pictures", "img")),
            None
        );
        // Direct nav items (This PC, Start) match.
        assert_eq!(
            match_nav_mark(&rows, &Location::ThisPc),
            Some(Location::ThisPc)
        );
        assert_eq!(
            match_nav_mark(&rows, &Location::Shell("shell:home".into())),
            Some(Location::Shell("shell:home".into()))
        );
    }
}
