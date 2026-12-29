//! The drop-down under the address field: what it lists and how it moves. Windows-free so it is
//! tested on the host; `window::addrui` shows it.
//!
//! Measured on stock (de-DE, build 26300, 2026-12-25, cases `ctrl-l`, `f4`, `address-type`): the
//! list opens under the field on Ctrl+L, Alt+D, F4 and a click, with the recently typed paths
//! (registry `TypedPaths`, newest first) and, while typing, the folders that start with the text
//! ("c:\win" gives "c:\Windows" and "c:\Windows.old": the typed part keeps the case it was typed
//! in, the rest has the folder's own). Stock appends nothing inline. On Windows 11 26H2
//! (`e4-addr-dropdown`), rows are 39 px and the panel caps at 395 px (10 full rows plus 3 px top
//! and 2 px bottom padding) and scrolls when there are more rows.
//! Not measured yet (see `tools/compare/cases-keys.txt`, cases `addr-*`): colours of the hovered and
//! the chosen row, the scrollbar, Up and Down at the ends, Page keys, Tab, what a list without a
//! backslash shows, hidden folders, how many rows at most.

pub const ROW_H: i32 = 39;
/// The first row starts this far below the panel's top edge.
pub const PAD_TOP: i32 = 3;
pub const PAD_BOTTOM: i32 = 2;
pub const MAX_H: i32 = 395;
pub const RADIUS: i32 = 8;
/// The text starts this far right of the panel's left edge (measured: 225 on a panel at 209).
pub const TEXT_X: i32 = 16;
/// Folders offered while typing, at most.
pub const MAX_COMPLETIONS: usize = 100;

/// Height of the panel for `rows` rows.
pub fn panel_height(rows: usize) -> i32 {
    (PAD_TOP + rows as i32 * ROW_H + PAD_BOTTOM).min(MAX_H)
}

/// The values `url1`, `url2`, ... of the `TypedPaths` key in the order of their numbers.
pub fn typed_paths_in_order(mut values: Vec<(String, String)>) -> Vec<String> {
    values.retain(|(name, text)| {
        !text.is_empty()
            && name
                .strip_prefix("url")
                .is_some_and(|n| n.parse::<u32>().is_ok())
    });
    values.sort_by_key(|(name, _)| name[3..].parse::<u32>().unwrap_or(u32::MAX));
    values.into_iter().map(|(_, text)| text).collect()
}

/// The paths to offer for `typed`. With a backslash in it, the sub folders of the part before the
/// last one whose names start with the rest (`folders_of` lists the folder names of a directory);
/// without, the recent paths that start with it.
pub fn completions(
    typed: &str,
    recent: &[String],
    folders_of: &dyn Fn(&str) -> Vec<String>,
) -> Vec<String> {
    let typed = typed.trim_start();
    if typed.is_empty() {
        return Vec::new();
    }
    let Some(cut) = typed.rfind(['\\', '/']) else {
        let low = typed.to_lowercase();
        return recent
            .iter()
            .filter(|p| p.to_lowercase().starts_with(&low))
            .cloned()
            .collect();
    };
    let (dir, prefix) = typed.split_at(cut + 1);
    let low = prefix.to_lowercase();
    let mut names: Vec<String> = folders_of(dir)
        .into_iter()
        .filter(|n| n.to_lowercase().starts_with(&low))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.truncate(MAX_COMPLETIONS);
    names.into_iter().map(|n| format!("{dir}{n}")).collect()
}

/// The list while it is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct List {
    pub items: Vec<String>,
    /// The row chosen with the keys (the text in the field is this row's).
    pub selected: Option<usize>,
    /// The row under the pointer.
    pub hover: Option<usize>,
    /// What the field held before a row was chosen; Up from the first row puts it back.
    pub original: String,
    /// The first row shown.
    pub scroll: usize,
}

impl List {
    pub fn new(items: Vec<String>, original: String) -> List {
        List {
            items,
            original,
            ..List::default()
        }
    }

    pub fn height(&self) -> i32 {
        panel_height(self.items.len())
    }

    /// How many rows are shown completely.
    pub fn rows_shown(&self) -> usize {
        (((self.height() - PAD_TOP - PAD_BOTTOM) / ROW_H).max(0) as usize).min(self.items.len())
    }

    /// Top of row `i` in the panel (negative or past the end when it is scrolled out).
    pub fn row_top(&self, i: usize) -> i32 {
        PAD_TOP + (i as i32 - self.scroll as i32) * ROW_H
    }

    /// The row at panel height `y`.
    pub fn row_at(&self, y: i32) -> Option<usize> {
        if y < PAD_TOP || y >= self.height() - PAD_BOTTOM {
            return None;
        }
        let i = self.scroll + ((y - PAD_TOP) / ROW_H) as usize;
        (i < self.items.len()).then_some(i)
    }

    fn keep_in_view(&mut self) {
        let shown = self.rows_shown().max(1);
        if let Some(sel) = self.selected {
            if sel < self.scroll {
                self.scroll = sel;
            } else if sel >= self.scroll + shown {
                self.scroll = sel + 1 - shown;
            }
        }
    }

    /// Down (`+1`) or Up (`-1`). Returns the text the field must show: the chosen row's, or what
    /// was typed before when Up leaves the first row. `None` when nothing changes.
    pub fn step(&mut self, dir: i32) -> Option<String> {
        if self.items.is_empty() {
            return None;
        }
        let next = match (self.selected, dir > 0) {
            (None, true) => Some(0),
            (None, false) => Some(self.items.len() - 1),
            (Some(i), true) if i + 1 < self.items.len() => Some(i + 1),
            (Some(_), true) => return None,
            (Some(0), false) => None,
            (Some(i), false) => Some(i - 1),
        };
        self.selected = next;
        self.keep_in_view();
        Some(match next {
            Some(i) => self.items[i].clone(),
            None => self.original.clone(),
        })
    }

    /// The mouse wheel: scroll by `rows` (positive down).
    pub fn scroll_by(&mut self, rows: i32) {
        let max = self.items.len().saturating_sub(self.rows_shown());
        self.scroll = (self.scroll as i32 + rows).clamp(0, max as i32) as usize;
    }
}

/// Coverage (0 to 255) of pixel `(x, y)` of a `w` by `h` panel with rounded corners of `radius`.
pub fn corner_alpha(x: i32, y: i32, w: i32, h: i32, radius: i32) -> u8 {
    let r = radius as f32;
    let mut hits = 0u32;
    for sy in 0..4 {
        for sx in 0..4 {
            let px = x as f32 + (sx as f32 + 0.5) / 4.0;
            let py = y as f32 + (sy as f32 + 0.5) / 4.0;
            let cx = px.clamp(r, w as f32 - r);
            let cy = py.clamp(r, h as f32 - r);
            if (px - cx).powi(2) + (py - cy).powi(2) <= r * r {
                hits += 1;
            }
        }
    }
    (hits * 255 / 16) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn typed_paths_follow_their_numbers_not_the_registry_order() {
        let got = typed_paths_in_order(vec![
            ("url10".into(), "C:\\ten".into()),
            ("url2".into(), "C:\\two".into()),
            ("url1".into(), "X:\\Tekforce".into()),
            ("MRUList".into(), "x".into()),
            ("url3".into(), String::new()),
            ("urlx".into(), "bad".into()),
        ]);
        assert_eq!(got, s(&["X:\\Tekforce", "C:\\two", "C:\\ten"]));
    }

    #[test]
    fn folders_that_start_with_the_text_keep_the_typed_case_before_the_name() {
        let root = |dir: &str| {
            assert_eq!(dir, "c:\\");
            s(&[
                "Windows.old",
                "Users",
                "Windows",
                "Program Files",
                "WinSxS-not",
            ])
        };
        // "WinSxS-not" also starts with "win": all three are offered, in name order.
        assert_eq!(
            completions("c:\\win", &[], &root),
            s(&["c:\\Windows", "c:\\Windows.old", "c:\\WinSxS-not"])
        );
        assert_eq!(completions("c:\\WIN", &[], &root).len(), 3);
        assert_eq!(completions("c:\\qq", &[], &root), Vec::<String>::new());
    }

    #[test]
    fn a_trailing_backslash_lists_every_folder() {
        let f = |_: &str| s(&["b", "A", "c"]);
        assert_eq!(
            completions("c:\\x\\", &[], &f),
            s(&["c:\\x\\A", "c:\\x\\b", "c:\\x\\c"])
        );
    }

    #[test]
    fn without_a_backslash_the_recent_paths_are_matched() {
        let recent = s(&["X:\\Tekforce", "C:\\Users\\a", "c:\\Windows"]);
        let none = |_: &str| Vec::new();
        assert_eq!(
            completions("c", &recent, &none),
            s(&["C:\\Users\\a", "c:\\Windows"])
        );
        assert!(completions("", &recent, &none).is_empty());
    }

    #[test]
    fn panel_height_follows_the_measured_cap() {
        assert_eq!(panel_height(1), 44);
        assert_eq!(panel_height(2), 83);
        assert_eq!(panel_height(9), 356);
        assert_eq!(panel_height(10), 395);
        assert_eq!(panel_height(25), MAX_H);
    }

    #[test]
    fn keys_walk_the_rows_and_up_from_the_first_gives_the_typed_text_back() {
        let mut l = List::new(s(&["a", "b", "c"]), "typed".into());
        assert_eq!(l.step(1).as_deref(), Some("a"));
        assert_eq!(l.step(1).as_deref(), Some("b"));
        assert_eq!(l.step(-1).as_deref(), Some("a"));
        assert_eq!(l.step(-1).as_deref(), Some("typed"));
        assert_eq!(l.selected, None);
        assert_eq!(l.step(-1).as_deref(), Some("c"));
        assert_eq!(l.step(1), None);
    }

    #[test]
    fn the_chosen_row_stays_in_view() {
        let items: Vec<String> = (0..25).map(|i| format!("p{i}")).collect();
        let mut l = List::new(items, String::new());
        assert_eq!(l.rows_shown(), 10);
        for _ in 0..12 {
            l.step(1);
        }
        assert_eq!(l.selected, Some(11));
        assert_eq!(l.scroll, 2);
        assert_eq!(l.row_top(11), PAD_TOP + 9 * ROW_H);
        for _ in 0..11 {
            l.step(-1);
        }
        assert_eq!(l.scroll, 0);
    }

    #[test]
    fn rows_are_found_by_height_and_wheel_scroll_is_limited() {
        let items: Vec<String> = (0..12).map(|i| i.to_string()).collect();
        let mut l = List::new(items, String::new());
        assert_eq!(l.row_at(0), None);
        assert_eq!(l.row_at(PAD_TOP), Some(0));
        assert_eq!(l.row_at(PAD_TOP + 2 * ROW_H + 5), Some(2));
        assert_eq!(l.row_at(l.height()), None);
        l.scroll_by(50);
        assert_eq!(l.scroll, 2);
        assert_eq!(l.row_at(PAD_TOP), Some(2));
        l.scroll_by(-50);
        assert_eq!(l.scroll, 0);
    }

    #[test]
    fn corners_are_cut_and_the_middle_is_solid() {
        assert_eq!(corner_alpha(0, 0, 100, 50, 8), 0);
        assert_eq!(corner_alpha(50, 25, 100, 50, 8), 255);
        assert_eq!(corner_alpha(0, 25, 100, 50, 8), 255);
        let edge = corner_alpha(2, 2, 100, 50, 8);
        assert!(edge > 0 && edge < 255);
    }
}
