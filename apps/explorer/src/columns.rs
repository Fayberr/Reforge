//! Details-view column layout, resizing, reordering, auto-fit, and header context menu.
//!
//! Default widths and offsets match `references/explorer/dark-de-1919x1079.png` pixel for pixel.

use crate::settings::{ColumnId, MIN_COLUMN_WIDTH, SavedColumn};

/// Outer width including the 4 px hanging border to the left of the text.
pub fn rename_width(text: i32, available: i32) -> i32 {
    (text + 37).min(available + 4)
}

pub const HEADER_HIT_TOP: i32 = 135;
pub const HEADER_HIT_BOTTOM: i32 = 161;
pub const DIVIDER_HIT_HALF: i32 = 4;
pub const REORDER_DRAG_THRESHOLD: i32 = 6;
const FIRST_CELL_LEFT: i32 = 300;
const SELECT_LEFT: i32 = 291;
const PANE_HIT_LEFT: i32 = 277;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisibleColumn {
    pub id: ColumnId,
    pub cell_left: i32,
    pub divider_x: i32,
    pub header_x: i32,
    pub text_x: i32,
    pub icon_x: Option<i32>,
    pub width: i32,
}

/// Compute screen geometry in reference coordinates for all visible columns at the default pane left.
pub fn compute_visible_columns(specs: &[SavedColumn]) -> Vec<VisibleColumn> {
    compute_visible_columns_at(specs, PANE_HIT_LEFT, 0)
}

/// Compute screen geometry in reference coordinates for all visible columns given `pane_left` and `scroll_x`.
pub fn compute_visible_columns_at(
    specs: &[SavedColumn],
    pane_left: i32,
    scroll_x: i32,
) -> Vec<VisibleColumn> {
    let first_cell_left = pane_left + (FIRST_CELL_LEFT - PANE_HIT_LEFT) - scroll_x;
    let mut out = Vec::new();
    let mut prev_divider: Option<i32> = None;
    for spec in specs {
        if !spec.visible {
            continue;
        }
        let width = spec.width.max(MIN_COLUMN_WIDTH);
        let (cell_left, divider_x, header_x, text_x, icon_x) = match prev_divider {
            None => {
                let divider_x = first_cell_left + width;
                let cb = crate::density::name_content_dx();
                let (text_x, icon_x) = if spec.id == ColumnId::Name {
                    (first_cell_left + 15 + cb, Some(first_cell_left - 5 + cb))
                } else {
                    (first_cell_left + 7, None)
                };
                let header_x = if spec.id == ColumnId::Name && cb > 0 {
                    first_cell_left + crate::checkbox::HEADER_TEXT_SHIFT + 7
                } else {
                    first_cell_left + 7
                };
                (first_cell_left, divider_x, header_x, text_x, icon_x)
            }
            Some(prev) => {
                let cell_left = prev + 1;
                let divider_x = prev + width;
                let header_x = prev + 7;
                let (text_x, icon_x) = if spec.id == ColumnId::Name {
                    (prev + 27, Some(prev + 7))
                } else {
                    (prev + 7, None)
                };
                (cell_left, divider_x, header_x, text_x, icon_x)
            }
        };
        out.push(VisibleColumn {
            id: spec.id,
            cell_left,
            divider_x,
            header_x,
            text_x,
            icon_x,
            width,
        });
        prev_divider = Some(divider_x);
    }
    out
}

/// Total horizontal extent (relative to pane left) of all visible columns.
pub fn content_width(specs: &[SavedColumn]) -> i32 {
    let sum: i32 = specs
        .iter()
        .filter(|c| c.visible)
        .map(|c| c.width.max(MIN_COLUMN_WIDTH))
        .sum();
    (FIRST_CELL_LEFT - PANE_HIT_LEFT) + sum
}

/// Selection pill `(x, width)` spanning across the visible columns at the default pane left.
#[cfg(test)]
pub fn selection_bounds(visible: &[VisibleColumn]) -> (i32, i32) {
    selection_bounds_at(visible, PANE_HIT_LEFT, 0)
}

/// Selection pill `(x, width)` spanning across the visible columns for `pane_left` and `scroll_x`.
pub fn selection_bounds_at(visible: &[VisibleColumn], pane_left: i32, scroll_x: i32) -> (i32, i32) {
    let select_left = pane_left + (SELECT_LEFT - PANE_HIT_LEFT)
        - scroll_x
        - if crate::density::checkboxes() {
            crate::checkbox::PILL_EXTRA
        } else {
            0
        };
    let right = visible
        .last()
        .map_or(select_left + 598, |c| c.divider_x - 3)
        .max(select_left + 40);
    (select_left, right - select_left)
}

/// Index into `visible` of the column whose right divider is within `DIVIDER_HIT_HALF` of `rx`.
pub fn divider_at(visible: &[VisibleColumn], rx: i32, ry: i32) -> Option<usize> {
    if !(HEADER_HIT_TOP..HEADER_HIT_BOTTOM).contains(&ry) {
        return None;
    }
    let mut best: Option<(usize, i32)> = None;
    for (i, col) in visible.iter().enumerate() {
        let d = (rx - col.divider_x).abs();
        if d <= DIVIDER_HIT_HALF && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((i, d));
        }
    }
    best.map(|(i, _)| i)
}

/// Column header containing `(rx, ry)` (excluding divider hit margins).
pub fn column_at(visible: &[VisibleColumn], rx: i32, ry: i32) -> Option<ColumnId> {
    column_at_pane(visible, PANE_HIT_LEFT, rx, ry)
}

pub fn column_at_pane(
    visible: &[VisibleColumn],
    pane_left: i32,
    rx: i32,
    ry: i32,
) -> Option<ColumnId> {
    if !(HEADER_HIT_TOP..HEADER_HIT_BOTTOM).contains(&ry) || rx < pane_left {
        return None;
    }
    for (i, col) in visible.iter().enumerate() {
        let left = if i == 0 {
            pane_left
        } else {
            visible[i - 1].divider_x + 1
        };
        if rx >= left && rx <= col.divider_x {
            return Some(col.id);
        }
    }
    None
}

/// Header cell rectangle `(left, HEADER_HIT_TOP, divider_x, HEADER_HIT_BOTTOM)` for `id`.
pub fn header_rect_for(
    visible: &[VisibleColumn],
    pane_left: i32,
    id: ColumnId,
) -> Option<(i32, i32, i32, i32)> {
    for (i, col) in visible.iter().enumerate() {
        if col.id == id {
            let left = if i == 0 {
                pane_left
            } else {
                visible[i - 1].divider_x + 1
            };
            return Some((left, HEADER_HIT_TOP, col.divider_x, HEADER_HIT_BOTTOM));
        }
    }
    None
}

/// Column header whose right-side 16 px filter chevron zone contains `(rx, ry)`.
pub fn filter_arrow_at(
    visible: &[VisibleColumn],
    pane_left: i32,
    rx: i32,
    ry: i32,
) -> Option<ColumnId> {
    if !(HEADER_HIT_TOP..HEADER_HIT_BOTTOM).contains(&ry) || rx < pane_left {
        return None;
    }
    for (i, col) in visible.iter().enumerate() {
        let left = if i == 0 {
            pane_left
        } else {
            visible[i - 1].divider_x + 1
        };
        let zone_left = (col.divider_x - crate::col_filter::CHEVRON_ZONE_W).max(left);
        if rx >= zone_left && rx < col.divider_x {
            return Some(col.id);
        }
    }
    None
}

pub fn set_column_width(specs: &mut [SavedColumn], id: ColumnId, width: i32) {
    if let Some(s) = specs.iter_mut().find(|c| c.id == id) {
        s.width = width.max(MIN_COLUMN_WIDTH);
    }
}

pub fn toggle_column_visibility(specs: &mut [SavedColumn], id: ColumnId) {
    if id == ColumnId::Name {
        return;
    }
    if let Some(s) = specs.iter_mut().find(|c| c.id == id) {
        s.visible = !s.visible;
    }
}

/// Move visible column `id` to `target_visible_slot` (`0..=visible_count`).
pub fn reorder_column(specs: &mut Vec<SavedColumn>, id: ColumnId, target_visible_slot: usize) {
    let Some(old_pos) = specs.iter().position(|c| c.id == id && c.visible) else {
        return;
    };
    let old_vis_idx = specs[..old_pos].iter().filter(|c| c.visible).count();
    let vis_count = specs.iter().filter(|c| c.visible).count();
    let slot = target_visible_slot.min(vis_count);
    if slot == old_vis_idx || slot == old_vis_idx + 1 {
        return;
    }
    let item = specs.remove(old_pos);
    let adjusted_vis = if slot > old_vis_idx { slot - 1 } else { slot };
    // Find insertion index in `specs` before the `adjusted_vis`-th remaining visible column.
    let mut seen_vis = 0usize;
    let mut insert_at = specs.len();
    for (idx, c) in specs.iter().enumerate() {
        if c.visible {
            if seen_vis == adjusted_vis {
                insert_at = idx;
                break;
            }
            seen_vis += 1;
        }
    }
    specs.insert(insert_at, item);
}

/// Compute `(visible_slot_index, indicator_x)` where a dragged header would drop at `rx`.
pub fn target_insertion_slot(visible: &[VisibleColumn], rx: i32) -> (usize, i32) {
    for (i, col) in visible.iter().enumerate() {
        let mid = (col.cell_left + col.divider_x) / 2;
        if rx < mid {
            let line_x = if i == 0 {
                col.cell_left
            } else {
                visible[i - 1].divider_x
            };
            return (i, line_x);
        }
    }
    let line_x = visible.last().map_or(FIRST_CELL_LEFT, |c| c.divider_x);
    (visible.len(), line_x)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HeaderDrag {
    #[default]
    None,
    Resizing {
        id: ColumnId,
        start_rx: i32,
        start_width: i32,
    },
    Reordering {
        id: ColumnId,
        start_rx: i32,
        current_rx: i32,
        active: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderRelease {
    None,
    Sorted(ColumnId),
    Resized,
    Reordered,
}

impl HeaderDrag {
    pub fn is_active(&self) -> bool {
        !matches!(self, HeaderDrag::None)
    }

    pub fn is_resizing(&self) -> bool {
        matches!(self, HeaderDrag::Resizing { .. })
    }

    pub fn reorder_visual(&self, visible: &[VisibleColumn]) -> Option<(ColumnId, i32)> {
        match *self {
            HeaderDrag::Reordering {
                id,
                current_rx,
                active: true,
                ..
            } => {
                let (_, line_x) = target_insertion_slot(visible, current_rx);
                Some((id, line_x))
            }
            _ => None,
        }
    }

    /// Handle a left-button press in the header area. Returns true if the header consumed it.
    pub fn press(&mut self, visible: &[VisibleColumn], rx: i32, ry: i32) -> bool {
        if let Some(idx) = divider_at(visible, rx, ry) {
            let col = visible[idx];
            *self = HeaderDrag::Resizing {
                id: col.id,
                start_rx: rx,
                start_width: col.width,
            };
            return true;
        }
        if let Some(id) = column_at(visible, rx, ry) {
            *self = HeaderDrag::Reordering {
                id,
                start_rx: rx,
                current_rx: rx,
                active: false,
            };
            return true;
        }
        false
    }

    /// Update an active header drag. Returns true if the view should repaint.
    pub fn move_to(&mut self, specs: &mut [SavedColumn], rx: i32) -> bool {
        match self {
            HeaderDrag::None => false,
            HeaderDrag::Resizing {
                id,
                start_rx,
                start_width,
            } => {
                let new_w = (*start_width + (rx - *start_rx)).max(MIN_COLUMN_WIDTH);
                set_column_width(specs, *id, new_w);
                true
            }
            HeaderDrag::Reordering {
                start_rx,
                current_rx,
                active,
                ..
            } => {
                *current_rx = rx;
                if !*active && (rx - *start_rx).abs() >= REORDER_DRAG_THRESHOLD {
                    *active = true;
                }
                *active
            }
        }
    }

    /// Finish a header drag on button release.
    pub fn release(&mut self, specs: &mut Vec<SavedColumn>, rx: i32) -> HeaderRelease {
        let state = std::mem::take(self);
        match state {
            HeaderDrag::None => HeaderRelease::None,
            HeaderDrag::Resizing { .. } => HeaderRelease::Resized,
            HeaderDrag::Reordering { id, active, .. } => {
                if active {
                    let visible = compute_visible_columns(specs);
                    let (slot, _) = target_insertion_slot(&visible, rx);
                    reorder_column(specs, id, slot);
                    HeaderRelease::Reordered
                } else {
                    HeaderRelease::Sorted(id)
                }
            }
        }
    }

    pub fn cancel(&mut self) {
        *self = HeaderDrag::None;
    }
}

/// Format Win32 attributes (`R`, `H`, `S`, `D`, `A`) for the Attributes column.
pub fn format_attributes(attrs: u32) -> String {
    const READONLY: u32 = 0x1;
    const HIDDEN: u32 = 0x2;
    const SYSTEM: u32 = 0x4;
    const DIRECTORY: u32 = 0x10;
    const ARCHIVE: u32 = 0x20;
    let mut s = String::with_capacity(5);
    if attrs & READONLY != 0 {
        s.push('R');
    }
    if attrs & HIDDEN != 0 {
        s.push('H');
    }
    if attrs & SYSTEM != 0 {
        s.push('S');
    }
    if attrs & DIRECTORY != 0 {
        s.push('D');
    }
    if attrs & ARCHIVE != 0 {
        s.push('A');
    }
    s
}

/// File extension (including leading dot) for the Extension column, empty for folders or dotless files.
pub fn format_extension(name: &str, is_dir: bool) -> String {
    if is_dir {
        return String::new();
    }
    match name.rfind('.') {
        Some(i) if i > 0 => name[i..].to_string(),
        _ => String::new(),
    }
}

/// Fixed column list shown in the general folder header right-click menu, matching Windows 11
/// stock Explorer (`header-menu-stock.png`).
pub const HEADER_MENU_COLUMNS: [ColumnId; 8] = [
    ColumnId::Name,
    ColumnId::Modified,
    ColumnId::Type,
    ColumnId::Size,
    ColumnId::Created,
    ColumnId::Authors,
    ColumnId::Tags,
    ColumnId::Title,
];

#[cfg(windows)]
pub mod menu {
    use super::*;
    use crate::flyout_menu::{self, MenuEntry, MenuSpec};
    use windows::Win32::Foundation::{HWND, POINT};

    pub type PopupMenu = MenuSpec;

    /// What the header menu asked for.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum HeaderChoice {
        /// Show or hide this column.
        Toggle(ColumnId),
        /// "Größe der Spalte anpassen": fit the column under the pointer to its content.
        FitColumn,
        /// "Größe aller Spalten anpassen".
        FitAll,
        /// "Weitere...": open the "Details auswählen" dialog.
        More,
    }

    const ID_FIT_COLUMN: usize = 100;
    const ID_FIT_ALL: usize = 101;
    const ID_MORE_COLUMNS: usize = 102;

    fn menu_columns(specs: &[SavedColumn]) -> Vec<ColumnId> {
        if specs.iter().any(|s| !ColumnId::ALL.contains(&s.id)) {
            specs.iter().map(|s| s.id).take(8).collect()
        } else {
            HEADER_MENU_COLUMNS.to_vec()
        }
    }

    /// Build the column-header context menu without showing it. `can_fit_column` is false when the
    /// pointer is not over a column.
    pub fn build_header_menu(
        specs: &[SavedColumn],
        can_fit_column: bool,
    ) -> windows::core::Result<PopupMenu> {
        let columns = menu_columns(specs);
        let column_entry = |(idx, col): (usize, &ColumnId)| {
            let visible = specs.iter().any(|s| s.id == *col && s.visible);
            MenuEntry::item(idx + 1, col.label())
                .check(visible)
                .enabled(*col != ColumnId::Name)
        };
        let mut entries = vec![
            MenuEntry::item(ID_FIT_COLUMN, "Größe der Spalte anpassen").enabled(can_fit_column),
            MenuEntry::item(ID_FIT_ALL, "Größe aller Spalten anpassen"),
            MenuEntry::Separator,
        ];
        entries.extend(columns.iter().enumerate().map(column_entry));
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::item(ID_MORE_COLUMNS, "Weitere..."));
        Ok(MenuSpec::new(entries).min_width(180))
    }

    pub fn show_header_menu(
        owner: HWND,
        screen_pos: POINT,
        specs: &[SavedColumn],
        can_fit_column: bool,
    ) -> windows::core::Result<Option<HeaderChoice>> {
        let menu = build_header_menu(specs, can_fit_column)?;
        let Some(cmd) = flyout_menu::show(owner, screen_pos, false, menu)? else {
            return Ok(None);
        };
        Ok(match cmd {
            ID_FIT_COLUMN => Some(HeaderChoice::FitColumn),
            ID_FIT_ALL => Some(HeaderChoice::FitAll),
            ID_MORE_COLUMNS => Some(HeaderChoice::More),
            _ => cmd
                .checked_sub(1)
                .and_then(|i| menu_columns(specs).get(i).copied())
                .map(HeaderChoice::Toggle),
        })
    }

    pub fn menu_item_checked(menu: &PopupMenu, pos: u32) -> bool {
        menu.is_checked(pos as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::default_columns;

    #[test]
    fn rename_box_follows_text_up_to_the_divider() {
        assert_eq!(rename_width(15, 233), 52);
        assert_eq!(rename_width(145, 233), 182);
        assert_eq!(rename_width(310, 233), 237);
        assert_eq!(rename_width(20, 70), 57);
        assert_eq!(rename_width(60, 70), 74);
    }

    #[test]
    fn default_visible_columns_match_reference_coordinates() {
        let specs = default_columns();
        let vis = compute_visible_columns(&specs);
        assert_eq!(vis.len(), 4);
        assert_eq!(vis[0].divider_x, 548);
        assert_eq!(vis[1].divider_x, 692);
        assert_eq!(vis[2].divider_x, 812);
        assert_eq!(vis[3].divider_x, 892);
        assert_eq!(vis[0].icon_x, Some(295));
        assert_eq!(vis[0].text_x, 315);
        assert_eq!(vis[1].text_x, 555);
        assert_eq!(vis[2].text_x, 699);
        assert_eq!(selection_bounds(&vis), (291, 598));
    }

    #[test]
    fn resize_and_reorder_and_toggle_work() {
        let mut specs = default_columns();
        let vis = compute_visible_columns(&specs);
        assert_eq!(divider_at(&vis, 548, 145), Some(0));
        assert_eq!(divider_at(&vis, 552, 145), Some(0));
        assert_eq!(divider_at(&vis, 553, 145), None);
        assert_eq!(column_at(&vis, 400, 145), Some(ColumnId::Name));
        assert_eq!(column_at(&vis, 850, 145), Some(ColumnId::Size));

        let mut drag = HeaderDrag::None;
        assert!(drag.press(&vis, 548, 145));
        assert!(drag.is_resizing());
        assert!(drag.move_to(&mut specs, 600));
        assert_eq!(drag.release(&mut specs, 600), HeaderRelease::Resized);
        assert_eq!(specs[0].width, 300);

        // Reorder Modified (col 1) to end (slot 4)
        let vis2 = compute_visible_columns(&specs);
        assert!(drag.press(&vis2, 620, 145));
        assert!(!drag.is_resizing());
        assert!(drag.move_to(&mut specs, 930));
        assert_eq!(drag.release(&mut specs, 930), HeaderRelease::Reordered);
        let vis_ids: Vec<_> = compute_visible_columns(&specs)
            .into_iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(
            vis_ids,
            vec![
                ColumnId::Name,
                ColumnId::Type,
                ColumnId::Size,
                ColumnId::Modified
            ]
        );

        // Toggle Name stays visible; toggle Created adds it
        toggle_column_visibility(&mut specs, ColumnId::Name);
        assert!(
            specs
                .iter()
                .find(|c| c.id == ColumnId::Name)
                .unwrap()
                .visible
        );
        toggle_column_visibility(&mut specs, ColumnId::Created);
        assert!(
            specs
                .iter()
                .find(|c| c.id == ColumnId::Created)
                .unwrap()
                .visible
        );
    }

    #[test]
    fn attributes_and_extension_formatting() {
        assert_eq!(format_attributes(0x27), "RHSA");
        assert_eq!(format_attributes(0x10), "D");
        assert_eq!(format_extension("hello.txt", false), ".txt");
        assert_eq!(format_extension(".gitignore", false), "");
        assert_eq!(format_extension("folder.d", true), "");
    }

    #[test]
    fn header_menu_columns_match_stock_order() {
        let labels: Vec<&str> = HEADER_MENU_COLUMNS.iter().map(|c| c.label()).collect();
        assert_eq!(
            labels,
            vec![
                "Name",
                "Änderungsdatum",
                "Typ",
                "Größe",
                "Erstelldatum",
                "Autoren",
                "Markierungen",
                "Titel",
            ]
        );
    }

    #[test]
    fn filter_arrow_and_header_rect_hit_test() {
        let specs = default_columns();
        let vis = compute_visible_columns(&specs);
        // Name column: divider_x = 548, chevron zone = 532..548
        assert_eq!(
            header_rect_for(&vis, PANE_HIT_LEFT, ColumnId::Name),
            Some((277, 135, 548, 161))
        );
        assert_eq!(
            header_rect_for(&vis, PANE_HIT_LEFT, ColumnId::Modified),
            Some((549, 135, 692, 161))
        );
        assert_eq!(filter_arrow_at(&vis, PANE_HIT_LEFT, 531, 145), None);
        assert_eq!(
            filter_arrow_at(&vis, PANE_HIT_LEFT, 532, 145),
            Some(ColumnId::Name)
        );
        assert_eq!(
            filter_arrow_at(&vis, PANE_HIT_LEFT, 547, 145),
            Some(ColumnId::Name)
        );
        assert_eq!(filter_arrow_at(&vis, PANE_HIT_LEFT, 548, 145), None);
        assert_eq!(filter_arrow_at(&vis, PANE_HIT_LEFT, 540, 134), None);
        assert_eq!(filter_arrow_at(&vis, PANE_HIT_LEFT, 540, 161), None);
    }
}
