//! Pure state, layout geometry, hit-testing, and keyboard/command logic for the
//! "Details auswählen" ("Choose Details") modal dialog.
//!
//! Matches Windows 11 stock dimensions (`355 x 457`) and German UI strings.

use crate::settings::{ColumnId, MIN_COLUMN_WIDTH, SavedColumn};

/// Target outer window dimensions matching stock Windows 11 "Details auswählen".
pub const DIALOG_W: i32 = 355;
pub const DIALOG_H: i32 = 457;
/// Maximum pixel width accepted in the column width edit box.
pub const MAX_COLUMN_WIDTH: i32 = 2000;
/// Row height in the checked details list.
pub const ROW_H: i32 = 24;
/// Vertical scrollbar width when the list overflows.
pub const SCROLLBAR_W: i32 = 17;
/// Checkbox square size (matches `reforge_kit::checkbox::SIZE`).
pub const CHECKBOX_SIZE: i32 = 13;
/// Left inset of the checkbox inside the list box.
pub const CHECKBOX_INSET_X: i32 = 8;

pub const TITLE: &str = "Details auswählen";
pub const INSTRUCTION: &str =
    "Wählen Sie die Details aus, die für die Dateien in diesem Ordner angezeigt werden sollen.";
pub const DETAILS_LABEL: &str = "Details:";
pub const BTN_MOVE_UP: &str = "Nach oben";
pub const BTN_MOVE_DOWN: &str = "Nach unten";
pub const BTN_SHOW: &str = "Einblenden";
pub const BTN_HIDE: &str = "Ausblenden";
pub const WIDTH_LABEL: &str = "Breite der ausgewählten Spalte (in Pixel):";
pub const BTN_OK: &str = "OK";
pub const BTN_CANCEL: &str = "Abbrechen";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn contains(self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    pub fn right(self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(self) -> i32 {
        self.y + self.h
    }

    pub fn as_tuple(self) -> (i32, i32, i32, i32) {
        (self.x, self.y, self.right(), self.bottom())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogButton {
    MoveUp,
    MoveDown,
    Show,
    Hide,
    Ok,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DialogHit {
    Row(usize),
    Checkbox(usize),
    Button(DialogButton),
    WidthEdit,
    Scrollbar,
    #[default]
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DialogLayout {
    pub width: i32,
    pub height: i32,
    pub instruction: Rect,
    pub details_label: Rect,
    pub list: Rect,
    pub btn_up: Rect,
    pub btn_down: Rect,
    pub btn_show: Rect,
    pub btn_hide: Rect,
    pub width_label: Rect,
    pub width_edit: Rect,
    pub btn_ok: Rect,
    pub btn_cancel: Rect,
}

impl DialogLayout {
    /// Compute control rectangles for the given client area dimensions.
    pub fn compute(client_w: i32, client_h: i32) -> Self {
        let pad = 16;
        let inner_w = (client_w - pad * 2).max(160);
        let side_btn_w = 88;
        let side_btn_h = 26;
        let side_gap = 8;
        let side_x = client_w - pad - side_btn_w;

        let instruction = Rect {
            x: pad,
            y: 12,
            w: inner_w,
            h: 36,
        };
        let details_label = Rect {
            x: pad,
            y: 54,
            w: inner_w,
            h: 18,
        };

        let bottom_btn_w = 80;
        let bottom_btn_h = 26;
        let bottom_y = client_h - 12 - bottom_btn_h;
        let btn_cancel = Rect {
            x: client_w - pad - bottom_btn_w,
            y: bottom_y,
            w: bottom_btn_w,
            h: bottom_btn_h,
        };
        let btn_ok = Rect {
            x: btn_cancel.x - 8 - bottom_btn_w,
            y: bottom_y,
            w: bottom_btn_w,
            h: bottom_btn_h,
        };

        let edit_w = 56;
        let edit_h = 24;
        let width_row_y = bottom_y - 14 - edit_h;
        let width_edit = Rect {
            x: client_w - pad - edit_w,
            y: width_row_y,
            w: edit_w,
            h: edit_h,
        };
        let width_label = Rect {
            x: pad,
            y: width_row_y + 3,
            w: (width_edit.x - pad - 8).max(40),
            h: 20,
        };

        let list_top = details_label.bottom() + 4;
        let list_bottom = width_row_y - 12;
        let list = Rect {
            x: pad,
            y: list_top,
            w: (side_x - pad - 10).max(80),
            h: (list_bottom - list_top).max(ROW_H),
        };

        let btn_up = Rect {
            x: side_x,
            y: list_top,
            w: side_btn_w,
            h: side_btn_h,
        };
        let btn_down = Rect {
            x: side_x,
            y: btn_up.bottom() + side_gap,
            w: side_btn_w,
            h: side_btn_h,
        };
        let btn_show = Rect {
            x: side_x,
            y: btn_down.bottom() + side_gap,
            w: side_btn_w,
            h: side_btn_h,
        };
        let btn_hide = Rect {
            x: side_x,
            y: btn_show.bottom() + side_gap,
            w: side_btn_w,
            h: side_btn_h,
        };

        Self {
            width: client_w,
            height: client_h,
            instruction,
            details_label,
            list,
            btn_up,
            btn_down,
            btn_show,
            btn_hide,
            width_label,
            width_edit,
            btn_ok,
            btn_cancel,
        }
    }

    pub fn button_rect(&self, btn: DialogButton) -> Rect {
        match btn {
            DialogButton::MoveUp => self.btn_up,
            DialogButton::MoveDown => self.btn_down,
            DialogButton::Show => self.btn_show,
            DialogButton::Hide => self.btn_hide,
            DialogButton::Ok => self.btn_ok,
            DialogButton::Cancel => self.btn_cancel,
        }
    }

    /// Checkbox rectangle for row `idx` in dialog client coordinates.
    pub fn checkbox_rect(&self, idx: usize, scroll_px: i32) -> Rect {
        let row_y = self.list.y + (idx as i32) * ROW_H - scroll_px;
        Rect {
            x: self.list.x + CHECKBOX_INSET_X,
            y: row_y + (ROW_H - CHECKBOX_SIZE) / 2,
            w: CHECKBOX_SIZE,
            h: CHECKBOX_SIZE,
        }
    }

    pub fn hit_test(&self, x: i32, y: i32, state: &DetailsDialogState) -> DialogHit {
        for btn in [
            DialogButton::MoveUp,
            DialogButton::MoveDown,
            DialogButton::Show,
            DialogButton::Hide,
            DialogButton::Ok,
            DialogButton::Cancel,
        ] {
            if self.button_rect(btn).contains(x, y) {
                return DialogHit::Button(btn);
            }
        }
        if self.width_edit.contains(x, y) {
            return DialogHit::WidthEdit;
        }
        if self.list.contains(x, y) {
            let has_vscroll = state.max_scroll(self.list.h) > 0;
            if has_vscroll && x >= self.list.right() - SCROLLBAR_W {
                return DialogHit::Scrollbar;
            }
            let rel_y = y - self.list.y + state.scroll_px;
            if rel_y >= 0 {
                let row = (rel_y / ROW_H) as usize;
                if row < state.columns.len() {
                    let cb_right = self.list.x + CHECKBOX_INSET_X + CHECKBOX_SIZE + 5;
                    if x >= self.list.x && x < cb_right {
                        return DialogHit::Checkbox(row);
                    }
                    return DialogHit::Row(row);
                }
            }
        }
        DialogHit::None
    }
}

/// Pure state for the "Details auswählen" modal dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailsDialogState {
    pub columns: Vec<SavedColumn>,
    pub selected: usize,
    pub scroll_px: i32,
    pub width_text: String,
    pub hovered: DialogHit,
    pub pressed: DialogHit,
}

impl DetailsDialogState {
    pub fn new(mut columns: Vec<SavedColumn>) -> Self {
        for col in &mut columns {
            col.width = clamp_width(col.width);
            if col.id == ColumnId::Name {
                col.visible = true;
            }
        }
        let width_text = columns
            .first()
            .map_or_else(String::new, |c| c.width.to_string());
        Self {
            columns,
            selected: 0,
            scroll_px: 0,
            width_text,
            hovered: DialogHit::None,
            pressed: DialogHit::None,
        }
    }

    pub fn selected_column(&self) -> Option<&SavedColumn> {
        self.columns.get(self.selected)
    }

    pub fn select(&mut self, index: usize) -> bool {
        if self.columns.is_empty() {
            return false;
        }
        let clamped = index.min(self.columns.len() - 1);
        let changed = clamped != self.selected;
        self.selected = clamped;
        self.sync_width_text();
        changed
    }

    pub fn move_selected_by(&mut self, delta: isize) -> bool {
        if self.columns.is_empty() {
            return false;
        }
        let max = self.columns.len() - 1;
        let next = (self.selected as isize + delta).clamp(0, max as isize) as usize;
        self.select(next)
    }

    pub fn can_move_up(&self) -> bool {
        !self.columns.is_empty() && self.selected > 0
    }

    pub fn can_move_down(&self) -> bool {
        !self.columns.is_empty() && self.selected + 1 < self.columns.len()
    }

    pub fn can_show(&self) -> bool {
        self.selected_column()
            .is_some_and(|c| c.id != ColumnId::Name && !c.visible)
    }

    pub fn can_hide(&self) -> bool {
        self.selected_column()
            .is_some_and(|c| c.id != ColumnId::Name && c.visible)
    }

    pub fn is_button_enabled(&self, btn: DialogButton) -> bool {
        match btn {
            DialogButton::MoveUp => self.can_move_up(),
            DialogButton::MoveDown => self.can_move_down(),
            DialogButton::Show => self.can_show(),
            DialogButton::Hide => self.can_hide(),
            DialogButton::Ok | DialogButton::Cancel => true,
        }
    }

    pub fn move_up(&mut self) -> bool {
        if !self.can_move_up() {
            return false;
        }
        self.columns.swap(self.selected, self.selected - 1);
        self.selected -= 1;
        self.sync_width_text();
        true
    }

    pub fn move_down(&mut self) -> bool {
        if !self.can_move_down() {
            return false;
        }
        self.columns.swap(self.selected, self.selected + 1);
        self.selected += 1;
        self.sync_width_text();
        true
    }

    pub fn show_selected(&mut self) -> bool {
        if !self.can_show() {
            return false;
        }
        if let Some(col) = self.columns.get_mut(self.selected) {
            col.visible = true;
            return true;
        }
        false
    }

    pub fn hide_selected(&mut self) -> bool {
        if !self.can_hide() {
            return false;
        }
        if let Some(col) = self.columns.get_mut(self.selected) {
            col.visible = false;
            return true;
        }
        false
    }

    pub fn toggle_selected(&mut self) -> bool {
        self.toggle_at(self.selected)
    }

    pub fn toggle_at(&mut self, index: usize) -> bool {
        let Some(col) = self.columns.get_mut(index) else {
            return false;
        };
        if col.id == ColumnId::Name {
            return false;
        }
        col.visible = !col.visible;
        true
    }

    pub fn set_selected_width(&mut self, width: i32) -> bool {
        let Some(col) = self.columns.get_mut(self.selected) else {
            return false;
        };
        let clamped = clamp_width(width);
        let changed = col.width != clamped;
        col.width = clamped;
        self.width_text = clamped.to_string();
        changed
    }

    /// Parse numeric text and apply it to the selected column, clamped to
    /// `MIN_COLUMN_WIDTH..=MAX_COLUMN_WIDTH`. Returns false if `text` is not an integer.
    pub fn parse_and_apply_width(&mut self, text: &str) -> bool {
        let trimmed = text.trim();
        let Ok(value) = trimmed.parse::<i32>() else {
            return false;
        };
        self.set_selected_width(value);
        true
    }

    pub fn sync_width_text(&mut self) {
        self.width_text = self
            .selected_column()
            .map_or_else(String::new, |c| c.width.to_string());
    }

    pub fn content_height(&self) -> i32 {
        (self.columns.len() as i32) * ROW_H
    }

    pub fn max_scroll(&self, list_height: i32) -> i32 {
        (self.content_height() - list_height).max(0)
    }

    pub fn clamp_scroll(&mut self, list_height: i32) {
        self.scroll_px = self.scroll_px.clamp(0, self.max_scroll(list_height));
    }

    pub fn scroll_by(&mut self, delta_px: i32, list_height: i32) {
        self.scroll_px = (self.scroll_px + delta_px).clamp(0, self.max_scroll(list_height));
    }

    pub fn ensure_selected_visible(&mut self, list_height: i32) {
        let row_top = (self.selected as i32) * ROW_H;
        let row_bottom = row_top + ROW_H;
        if row_top < self.scroll_px {
            self.scroll_px = row_top;
        } else if row_bottom > self.scroll_px + list_height {
            self.scroll_px = row_bottom - list_height;
        }
        self.clamp_scroll(list_height);
    }

    pub fn into_columns(mut self) -> Vec<SavedColumn> {
        for col in &mut self.columns {
            col.width = clamp_width(col.width);
            if col.id == ColumnId::Name {
                col.visible = true;
            }
        }
        self.columns
    }
}

pub fn clamp_width(width: i32) -> i32 {
    width.clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH)
}

/// Simple word-wrapper for the instruction label using a caller-provided text measurement closure.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn wrap_lines(text: &str, max_width: i32, mut measure: impl FnMut(&str) -> i32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_string()
        } else {
            format!("{current} {word}")
        };
        if current.is_empty() || measure(&candidate) <= max_width {
            current = candidate;
        } else {
            lines.push(current);
            current = word.to_string();
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::default_columns;

    #[test]
    fn name_column_is_locked_visible() {
        let mut cols = default_columns();
        cols[0].visible = false;
        let mut state = DetailsDialogState::new(cols);
        assert!(state.columns[0].visible);
        assert!(!state.can_hide());
        assert!(!state.can_show());
        assert!(!state.hide_selected());
        assert!(!state.toggle_selected());
        assert!(!state.toggle_at(0));
        assert!(state.columns[0].visible);

        // Even if Name is moved elsewhere, it stays locked.
        assert!(state.move_down());
        assert_eq!(state.columns[1].id, ColumnId::Name);
        assert!(!state.can_hide());
        assert!(!state.toggle_selected());
        let out = state.into_columns();
        assert!(out[1].visible);
    }

    #[test]
    fn move_up_and_down_respect_bounds_and_keep_selection() {
        let mut state = DetailsDialogState::new(default_columns());
        assert!(!state.can_move_up());
        assert!(state.can_move_down());
        assert!(!state.move_up());

        let first = state.columns[0].id;
        let second = state.columns[1].id;
        assert!(state.move_down());
        assert_eq!(state.selected, 1);
        assert_eq!(state.columns[0].id, second);
        assert_eq!(state.columns[1].id, first);
        assert!(state.can_move_up());

        assert!(state.move_up());
        assert_eq!(state.selected, 0);
        assert_eq!(state.columns[0].id, first);

        let last_idx = state.columns.len() - 1;
        state.select(last_idx);
        assert!(!state.can_move_down());
        assert!(state.can_move_up());
        assert!(!state.move_down());
    }

    #[test]
    fn show_hide_and_toggle_update_visibility_and_button_states() {
        let mut state = DetailsDialogState::new(default_columns());
        // Select Modified (visible by default)
        state.select(1);
        assert_eq!(state.selected_column().unwrap().id, ColumnId::Modified);
        assert!(state.can_hide());
        assert!(!state.can_show());
        assert!(!state.show_selected());

        assert!(state.hide_selected());
        assert!(!state.columns[1].visible);
        assert!(!state.can_hide());
        assert!(state.can_show());

        assert!(state.show_selected());
        assert!(state.columns[1].visible);

        // Select Authors (hidden by default)
        let authors_idx = state
            .columns
            .iter()
            .position(|c| c.id == ColumnId::Authors)
            .unwrap();
        state.select(authors_idx);
        assert!(!state.columns[authors_idx].visible);
        assert!(state.can_show());
        assert!(!state.can_hide());
        assert!(state.toggle_selected());
        assert!(state.columns[authors_idx].visible);
        assert!(state.toggle_at(authors_idx));
        assert!(!state.columns[authors_idx].visible);
    }

    #[test]
    fn width_clamping_and_parsing_work() {
        let mut state = DetailsDialogState::new(default_columns());
        assert_eq!(state.width_text, ColumnId::Name.default_width().to_string());

        assert!(state.parse_and_apply_width("5"));
        assert_eq!(state.selected_column().unwrap().width, MIN_COLUMN_WIDTH);
        assert_eq!(state.width_text, MIN_COLUMN_WIDTH.to_string());

        assert!(state.parse_and_apply_width("9999"));
        assert_eq!(state.selected_column().unwrap().width, MAX_COLUMN_WIDTH);
        assert_eq!(state.width_text, MAX_COLUMN_WIDTH.to_string());

        assert!(state.parse_and_apply_width(" 320 "));
        assert_eq!(state.selected_column().unwrap().width, 320);
        assert_eq!(state.width_text, "320");

        assert!(!state.parse_and_apply_width("abc"));
        assert_eq!(state.selected_column().unwrap().width, 320);

        state.set_selected_width(10);
        assert_eq!(state.selected_column().unwrap().width, MIN_COLUMN_WIDTH);
        state.set_selected_width(5000);
        assert_eq!(state.selected_column().unwrap().width, MAX_COLUMN_WIDTH);
    }

    #[test]
    fn roundtrip_with_saved_columns_preserves_order_visibility_and_widths() {
        let original = default_columns();
        let mut state = DetailsDialogState::new(original);

        let tags_idx = state
            .columns
            .iter()
            .position(|c| c.id == ColumnId::Tags)
            .unwrap();
        state.select(tags_idx);
        state.show_selected();
        state.set_selected_width(210);
        state.move_up();

        let edited = state.into_columns();
        let reopened = DetailsDialogState::new(edited.clone());
        assert_eq!(reopened.into_columns(), edited);
        let tags = edited.iter().find(|c| c.id == ColumnId::Tags).unwrap();
        assert!(tags.visible);
        assert_eq!(tags.width, 210);
    }

    #[test]
    fn layout_hit_testing_and_scrolling_behave_cleanly() {
        let layout = DialogLayout::compute(339, 418);
        let mut state = DetailsDialogState::new(default_columns());

        assert_eq!(
            layout.hit_test(layout.btn_ok.x + 5, layout.btn_ok.y + 5, &state),
            DialogHit::Button(DialogButton::Ok)
        );
        assert_eq!(
            layout.hit_test(layout.btn_cancel.x + 5, layout.btn_cancel.y + 5, &state),
            DialogHit::Button(DialogButton::Cancel)
        );
        assert_eq!(
            layout.hit_test(layout.btn_up.x + 5, layout.btn_up.y + 5, &state),
            DialogHit::Button(DialogButton::MoveUp)
        );
        assert_eq!(
            layout.hit_test(layout.width_edit.x + 5, layout.width_edit.y + 5, &state),
            DialogHit::WidthEdit
        );

        let cb0 = layout.checkbox_rect(0, 0);
        assert_eq!(
            layout.hit_test(cb0.x + 2, cb0.y + 2, &state),
            DialogHit::Checkbox(0)
        );
        assert_eq!(
            layout.hit_test(cb0.right() + 20, cb0.y + 2, &state),
            DialogHit::Row(0)
        );

        // Scrolling ensures the last row is inside the list viewport.
        let last = state.columns.len() - 1;
        state.select(last);
        state.ensure_selected_visible(layout.list.h);
        let row_bottom = ((last + 1) as i32) * ROW_H - state.scroll_px;
        assert!(row_bottom <= layout.list.h);
    }

    #[test]
    fn wrap_lines_splits_on_word_boundaries() {
        let lines = wrap_lines(INSTRUCTION, 280, |s| (s.chars().count() as i32) * 6);
        assert!(lines.len() >= 2);
        assert_eq!(lines.join(" "), INSTRUCTION);
    }
}
