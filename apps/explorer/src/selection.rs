//! Portable selection state. Focus and range anchor survive Ctrl toggles independently.
use std::collections::BTreeSet;

#[derive(Default, Debug)]
pub struct Selection {
    pub rows: BTreeSet<usize>,
    pub focus: Option<usize>,
    anchor: Option<usize>,
}

impl Selection {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Unselect everything but keep the focus, as a click on empty space does in stock.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn deselect(&mut self) {
        self.rows.clear();
    }

    pub fn click(&mut self, row: usize, ctrl: bool, shift: bool) {
        if shift {
            let anchor = *self.anchor.get_or_insert(self.focus.unwrap_or(row));
            if !ctrl {
                self.rows.clear();
            }
            self.rows.extend(anchor.min(row)..=anchor.max(row));
        } else {
            if ctrl {
                if !self.rows.remove(&row) {
                    self.rows.insert(row);
                }
            } else {
                self.rows.clear();
                self.rows.insert(row);
            }
            self.anchor = Some(row);
        }
        self.focus = Some(row);
    }

    /// A shift click (or shift arrow) on a list that shows its items in another order than their
    /// row numbers (a grouped list): the range is what lies between anchor and `row` as shown
    /// in `order`, never the rows that merely have numbers in between.
    pub fn click_shown(&mut self, row: usize, ctrl: bool, order: &[usize]) {
        let anchor = *self.anchor.get_or_insert(self.focus.unwrap_or(row));
        if !ctrl {
            self.rows.clear();
        }
        let at = |r: usize| order.iter().position(|&i| i == r);
        match (at(anchor), at(row)) {
            (Some(a), Some(b)) => self.rows.extend(order[a.min(b)..=a.max(b)].iter().copied()),
            _ => {
                self.rows.insert(row);
            }
        }
        self.focus = Some(row);
    }

    pub fn reset_anchor(&mut self) {
        self.anchor = self.focus;
    }

    /// Reconcile selection with a live folder listing. A removed selection clears the
    /// selection fill. A removed focus moves to the next surviving item, or the previous one.
    pub fn remap_live(&mut self, old_rows: &[Option<usize>], new_len: usize) {
        let row = |i: usize| old_rows.get(i).copied().flatten();
        let selected: Option<BTreeSet<_>> = self.rows.iter().map(|&i| row(i)).collect();
        self.rows = selected.unwrap_or_default();
        self.focus = self.focus.and_then(|i| {
            row(i)
                .or_else(|| old_rows.iter().skip(i + 1).find_map(|&r| r))
                .or_else(|| old_rows.iter().take(i).rev().find_map(|&r| r))
                .or((new_len > 0).then_some(0))
        });
        self.anchor = self.anchor.and_then(row).or(self.focus);
    }

    pub fn all(&mut self, len: usize) {
        self.rows = (0..len).collect();
        self.focus = self.focus.filter(|&i| i < len).or((len > 0).then_some(0));
        self.anchor = self.focus;
    }

    pub fn step(&mut self, delta: i64, len: usize, ctrl: bool, shift: bool) {
        if len == 0 {
            self.clear();
            return;
        }
        // A list that nothing has focused yet has its hidden focus on the first item, so the first
        // arrow key already moves from it (measured on stock in Details and in the icon views: Down
        // from a fresh list selects the second row, not the first). Home and End are absolute.
        let cur = self.focus.map_or(0, |i| i as i64);
        let row = cur.saturating_add(delta).clamp(0, len as i64 - 1) as usize;
        if ctrl && !shift {
            self.focus = Some(row);
        } else {
            self.click(row, ctrl, shift);
        }
    }
}

/// The same range/toggle logic used by mouse and keyboard input, exercised on Windows too.
#[cfg(windows)]
pub fn selftest() -> Result<(), Box<dyn std::error::Error>> {
    let mut s = Selection::default();
    s.click(2, false, false);
    s.click(5, true, false);
    s.click(5, true, false);
    let toggled = s.rows == [2].into() && s.focus == Some(5);
    s.click(3, false, true);
    let range = s.rows == [3, 4, 5].into();
    s.step(-1, 10, false, true);
    let extended = s.rows == [2, 3, 4, 5].into();
    s.all(10);
    if toggled && range && extended && s.rows.len() == 10 {
        println!("PASS multi-selection logic: Ctrl toggle, Shift range, Shift+arrow and Ctrl+A");
        Ok(())
    } else {
        println!("FAIL multi-selection logic");
        Err("selection selftest failed".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ctrl_toggle_retains_focus_and_range_anchor() {
        let mut s = Selection::default();
        s.click(2, false, false);
        s.click(5, true, false);
        s.click(5, true, false);
        assert_eq!(s.rows, [2].into());
        assert_eq!(s.focus, Some(5));
        s.click(3, false, true);
        assert_eq!(s.rows, [3, 4, 5].into());
    }
    #[test]
    fn live_changes_keep_selection_focus_and_range_anchor_on_their_items() {
        let mut s = Selection::default();
        s.click(2, false, false);
        s.step(1, 4, true, false);
        s.remap_live(&[None, Some(0), Some(1), Some(2)], 4);
        assert_eq!(s.rows, [1].into());
        assert_eq!(s.focus, Some(2));
        s.click(3, false, true);
        assert_eq!(s.rows, [1, 2, 3].into());
    }

    #[test]
    fn a_range_in_a_grouped_list_follows_the_shown_order() {
        let mut s = Selection::default();
        // Rows 0 and 3 are in the first group, 1 and 2 in the second.
        let order = [0, 3, 1, 2];
        s.click(3, false, false);
        s.click_shown(1, false, &order);
        assert_eq!(s.rows, [3, 1].into());
        assert_eq!(s.focus, Some(1));
        s.click_shown(2, false, &order);
        assert_eq!(s.rows, [1, 2, 3].into());
    }

    #[test]
    fn deleting_the_selection_leaves_only_focus_on_the_next_or_previous_item() {
        let mut s = Selection::default();
        s.click(1, false, false);
        s.click(2, false, true);
        s.remap_live(&[Some(0), None, Some(1), Some(2)], 3);
        assert!(s.rows.is_empty());
        assert_eq!(s.focus, Some(1));
        s.click(2, false, false);
        s.remap_live(&[Some(0), Some(1), None], 2);
        assert!(s.rows.is_empty());
        assert_eq!(s.focus, Some(1));
    }

    #[test]
    fn range_grows_and_shrinks_both_directions() {
        let mut s = Selection::default();
        s.click(4, false, false);
        s.step(2, 10, false, true);
        assert_eq!(s.rows, [4, 5, 6].into());
        s.step(-1, 10, false, true);
        assert_eq!(s.rows, [4, 5].into());
        s.step(-3, 10, false, true);
        assert_eq!(s.rows, [2, 3, 4].into());
        s.step(-50, 10, false, false);
        assert_eq!(s.rows, [0].into());
    }
    #[test]
    fn empty_all_and_ctrl_focus_movement() {
        let mut s = Selection::default();
        s.step(1, 0, false, true);
        assert!(s.rows.is_empty());
        // The hidden focus of a fresh list is on the first item, so the first Down selects the
        // second one (measured on stock).
        s.step(1, 3, false, false);
        assert_eq!(s.focus, Some(1));
        s.all(3);
        s.step(1, 3, true, false);
        assert_eq!(s.rows.len(), 3);
        assert_eq!(s.focus, Some(2));
        s.clear();
        // Up from the first item stays on it.
        s.step(-1, 3, false, false);
        assert_eq!(s.rows, [0].into());
    }

    #[test]
    fn a_fresh_list_moves_from_its_first_item() {
        let mut s = Selection::default();
        s.step(3, 10, false, false);
        assert_eq!(s.rows, [3].into());
        let mut s = Selection::default();
        s.step(i64::MAX, 10, false, false);
        assert_eq!(s.rows, [9].into());
        let mut s = Selection::default();
        s.step(i64::MIN + 1, 10, false, false);
        assert_eq!(s.rows, [0].into());
    }
}
