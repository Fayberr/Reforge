//! Column header filter dropdown logic, bucketing, active filter state, and popup layout.
//!
//! 100% portable pure Rust so bucket semantics, filtering predicates, and popup geometry are
//! covered by host unit tests on Linux.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::grouping::name_for_ranges;
use crate::settings::ColumnId;

/// Width of the right-side filter chevron hit zone in each column header.
pub const CHEVRON_ZONE_W: i32 = 16;

/// Popup layout metrics matching Windows 11 26H2 stock Explorer `DropDown`.
pub const POPUP_ROW_H: i32 = 21;
pub const POPUP_MIN_W: i32 = 160;
pub const POPUP_MAX_W: i32 = 320;
pub const POPUP_MAX_VISIBLE_ROWS: usize = 16;
pub const POPUP_PAD_Y: i32 = 2;
pub const POPUP_CHECK_SIZE: i32 = 13;
pub const POPUP_CHECK_X: i32 = 5;
pub const POPUP_TEXT_X: i32 = 24;
pub const POPUP_SCROLLBAR_W: i32 = 17;
pub const MAX_FALLBACK_BUCKETS: usize = 64;

/// Stock popup colors (light compact `DropDown` from Win11 26H2 captures).
#[cfg_attr(not(windows), allow(dead_code))]
pub const POPUP_BG: u32 = 0xffffff;
#[cfg_attr(not(windows), allow(dead_code))]
pub const POPUP_BORDER: u32 = 0x7a7a7a;
#[cfg_attr(not(windows), allow(dead_code))]
pub const POPUP_HOVER_FILL: u32 = 0xcce8ff;
#[cfg_attr(not(windows), allow(dead_code))]
pub const POPUP_HOVER_BORDER: u32 = 0x99d1ff;
#[cfg_attr(not(windows), allow(dead_code))]
pub const POPUP_TEXT: u32 = 0x000000;
#[cfg_attr(not(windows), allow(dead_code))]
pub const POPUP_CHECK_BORDER: u32 = 0x767676;
#[cfg_attr(not(windows), allow(dead_code))]
pub const POPUP_CHECK_BG: u32 = 0xffffff;
#[cfg_attr(not(windows), allow(dead_code))]
pub const POPUP_CHECK_MARK: u32 = 0x000000;

/// One selectable bucket in a column header filter dropdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterBucket {
    pub key: String,
    pub label: String,
}

/// Lightweight entry snapshot for portable bucket computation and matching.
#[derive(Clone, Debug, Default)]
pub struct FilterItem {
    pub name: String,
    pub is_dir: bool,
    pub has_size: bool,
    pub size: u64,
    pub modified: u64,
    pub created: u64,
    pub accessed: u64,
    pub type_name: String,
    /// Pre-formatted cell text for fallback columns (Path, Extension, Attributes, etc.).
    pub text: String,
}

/// Active column filters for one tab/view.
///
/// Multiple checked buckets within the same column are OR'd; active filters across different
/// columns are AND'd.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColumnFilters {
    by_col: HashMap<ColumnId, HashSet<String>>,
}

impl ColumnFilters {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_active(&self) -> bool {
        !self.by_col.is_empty()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_column_active(&self, col: ColumnId) -> bool {
        self.by_col.get(&col).is_some_and(|s| !s.is_empty())
    }

    #[allow(dead_code)]
    pub fn is_checked(&self, col: ColumnId, key: &str) -> bool {
        self.by_col.get(&col).is_some_and(|s| s.contains(key))
    }

    pub fn checked_set(&self, col: ColumnId) -> HashSet<String> {
        self.by_col.get(&col).cloned().unwrap_or_default()
    }

    /// Toggle bucket `key` for `col`. Returns `true` if `key` is now checked.
    pub fn toggle(&mut self, col: ColumnId, key: &str) -> bool {
        let set = self.by_col.entry(col).or_default();
        let now_checked = if set.contains(key) {
            set.remove(key);
            false
        } else {
            set.insert(key.to_string());
            true
        };
        if set.is_empty() {
            self.by_col.remove(&col);
        }
        now_checked
    }

    pub fn clear(&mut self) {
        self.by_col.clear();
    }

    #[allow(dead_code)]
    pub fn clear_column(&mut self, col: ColumnId) {
        self.by_col.remove(&col);
    }

    pub fn active_columns(&self) -> Vec<ColumnId> {
        self.by_col.keys().copied().collect()
    }

    /// Returns `true` if an item matches all active column filters (AND across columns, OR within
    /// a column).
    pub fn matches(&self, mut key_for: impl FnMut(ColumnId) -> Option<String>) -> bool {
        for (&col, selected) in &self.by_col {
            if selected.is_empty() {
                continue;
            }
            let Some(key) = key_for(col) else {
                return false;
            };
            if !selected.contains(&key) {
                return false;
            }
        }
        true
    }
}

/// Classify a file/folder name into Windows 11 German stock filter buckets using en-dash
/// (`U+2013`). Leading whitespace is ignored, matching stock Explorer.
pub fn name_filter_bucket(name: &str) -> (u8, &'static str, &'static str) {
    let trimmed = name_for_ranges(name);
    let Some(ch) = trimmed.chars().next() else {
        return (5, "name:other", "Andere");
    };
    if ch.is_ascii_digit() || ch.is_ascii_punctuation() {
        return (0, "name:0-9", "0 \u{2013} 9");
    }
    let folded = match ch {
        'ä' | 'Ä' | 'à' | 'À' | 'á' | 'Á' | 'â' | 'Â' | 'ã' | 'Ã' | 'å' | 'Å' => 'A',
        'ö' | 'Ö' | 'ò' | 'Ò' | 'ó' | 'Ó' | 'ô' | 'Ô' | 'õ' | 'Õ' => 'O',
        'ü' | 'Ü' | 'ù' | 'Ù' | 'ú' | 'Ú' | 'û' | 'Û' => 'U',
        'ß' => 'S',
        c => c.to_ascii_uppercase(),
    };
    match folded {
        'A'..='G' => (1, "name:a-g", "A \u{2013} G"),
        'H'..='M' => (2, "name:h-m", "H \u{2013} M"),
        'N'..='S' => (3, "name:n-s", "N \u{2013} S"),
        'T'..='Z' => (4, "name:t-z", "T \u{2013} Z"),
        _ => (5, "name:other", "Andere"),
    }
}

/// Classify a size into Windows 11 German stock filter buckets using en-dash (`U+2013`).
pub fn size_filter_bucket(
    size: u64,
    is_dir: bool,
    has_size: bool,
) -> (u8, &'static str, &'static str) {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;
    if is_dir || !has_size {
        (7, "size:unspecified", "Nicht angegeben")
    } else if size == 0 {
        (0, "size:empty", "Leer (0 KB)")
    } else if size <= 16 * KB {
        (1, "size:tiny", "Sehr klein (0\u{2013}16 KB)")
    } else if size <= MB {
        (2, "size:small", "Klein (16 KB \u{2013} 1 MB)")
    } else if size <= 128 * MB {
        (3, "size:medium", "Mittel (1\u{2013}128 MB)")
    } else if size <= GB {
        (4, "size:large", "Groß (128 MB \u{2013} 1 GB)")
    } else if size <= 4 * GB {
        (5, "size:huge", "Riesig (1\u{2013}4 GB)")
    } else {
        (6, "size:gigantic", "Gigantisch (> 4 GB)")
    }
}

/// Return `(key, label)` for an item's Type column bucket.
pub fn type_filter_bucket(type_name: &str, is_dir: bool) -> (String, String) {
    let label = if type_name.is_empty() {
        if is_dir { "Dateiordner" } else { "Datei" }
    } else {
        type_name
    };
    (format!("type:{}", label.to_lowercase()), label.to_string())
}

/// Compute the bucket key for `item` on column `col`. Returns `None` when the item has no
/// non-empty value for a fallback text column.
pub fn item_bucket_key(
    col: ColumnId,
    item: &FilterItem,
    today: (i32, u32, u32),
    to_local_ymd: impl Fn(u64) -> Option<(i32, u32, u32)>,
) -> Option<String> {
    match col {
        ColumnId::Name => Some(name_filter_bucket(&item.name).1.to_string()),
        ColumnId::Modified => {
            let ymd = (item.modified != 0)
                .then(|| to_local_ymd(item.modified))
                .flatten();
            Some(crate::grouping::date_bucket(ymd, today).1.to_string())
        }
        ColumnId::Created => {
            let ymd = (item.created != 0)
                .then(|| to_local_ymd(item.created))
                .flatten();
            Some(crate::grouping::date_bucket(ymd, today).1.to_string())
        }
        ColumnId::Accessed => {
            let ymd = (item.accessed != 0)
                .then(|| to_local_ymd(item.accessed))
                .flatten();
            Some(crate::grouping::date_bucket(ymd, today).1.to_string())
        }
        ColumnId::Type => Some(type_filter_bucket(&item.type_name, item.is_dir).0),
        ColumnId::Size => Some(
            size_filter_bucket(item.size, item.is_dir, item.has_size)
                .1
                .to_string(),
        ),
        _ => {
            let trimmed = item.text.trim();
            (!trimmed.is_empty()).then(|| format!("val:{trimmed}"))
        }
    }
}

/// Build the ordered list of non-empty filter buckets for column `col` from unfiltered `items`.
pub fn build_buckets(
    col: ColumnId,
    items: &[FilterItem],
    today: (i32, u32, u32),
    to_local_ymd: impl Fn(u64) -> Option<(i32, u32, u32)>,
) -> Vec<FilterBucket> {
    match col {
        ColumnId::Name => {
            let mut map: BTreeMap<u8, (&'static str, &'static str)> = BTreeMap::new();
            for item in items {
                let (rank, key, label) = name_filter_bucket(&item.name);
                map.entry(rank).or_insert((key, label));
            }
            map.into_values()
                .map(|(k, l)| FilterBucket {
                    key: k.to_string(),
                    label: l.to_string(),
                })
                .collect()
        }
        ColumnId::Modified | ColumnId::Created | ColumnId::Accessed => {
            let mut map: BTreeMap<u8, (&'static str, &'static str)> = BTreeMap::new();
            for item in items {
                let ft = match col {
                    ColumnId::Modified => item.modified,
                    ColumnId::Created => item.created,
                    ColumnId::Accessed => item.accessed,
                    _ => 0,
                };
                let ymd = (ft != 0).then(|| to_local_ymd(ft)).flatten();
                let (rank, key, label) = crate::grouping::date_bucket(ymd, today);
                map.entry(rank).or_insert((key, label));
            }
            map.into_values()
                .map(|(k, l)| FilterBucket {
                    key: k.to_string(),
                    label: l.to_string(),
                })
                .collect()
        }
        ColumnId::Type => {
            let mut map: BTreeMap<String, (String, String)> = BTreeMap::new();
            for item in items {
                let (key, label) = type_filter_bucket(&item.type_name, item.is_dir);
                map.entry(label.to_lowercase()).or_insert((key, label));
            }
            map.into_values()
                .map(|(key, label)| FilterBucket { key, label })
                .collect()
        }
        ColumnId::Size => {
            let mut map: BTreeMap<u8, (&'static str, &'static str)> = BTreeMap::new();
            for item in items {
                let (rank, key, label) = size_filter_bucket(item.size, item.is_dir, item.has_size);
                map.entry(rank).or_insert((key, label));
            }
            map.into_values()
                .map(|(k, l)| FilterBucket {
                    key: k.to_string(),
                    label: l.to_string(),
                })
                .collect()
        }
        _ => {
            let mut map: BTreeMap<String, String> = BTreeMap::new();
            for item in items {
                let val = item.text.trim();
                if val.is_empty() {
                    continue;
                }
                map.entry(val.to_lowercase())
                    .or_insert_with(|| val.to_string());
            }
            map.into_values()
                .take(MAX_FALLBACK_BUCKETS)
                .map(|label| FilterBucket {
                    key: format!("val:{label}"),
                    label,
                })
                .collect()
        }
    }
}

/// Geometry and interaction state for the column filter popup window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PopupLayout {
    pub width: i32,
    pub height: i32,
    pub row_count: usize,
    pub visible_rows: usize,
    pub scroll: usize,
    pub hover: Option<usize>,
    pub focused: Option<usize>,
    pub has_scrollbar: bool,
}

impl PopupLayout {
    pub fn new(row_count: usize, max_label_w: i32) -> Self {
        let has_scrollbar = row_count > POPUP_MAX_VISIBLE_ROWS;
        let sb_w = if has_scrollbar { POPUP_SCROLLBAR_W } else { 0 };
        let width = (POPUP_TEXT_X + max_label_w + 14 + sb_w).clamp(POPUP_MIN_W, POPUP_MAX_W);
        let visible_rows = row_count.min(POPUP_MAX_VISIBLE_ROWS);
        let height = 2 + POPUP_PAD_Y * 2 + (visible_rows as i32) * POPUP_ROW_H;
        Self {
            width,
            height,
            row_count,
            visible_rows,
            scroll: 0,
            hover: None,
            focused: (row_count > 0).then_some(0),
            has_scrollbar,
        }
    }

    pub fn max_scroll(&self) -> usize {
        self.row_count.saturating_sub(self.visible_rows)
    }

    pub fn content_right(&self) -> i32 {
        let sb_w = if self.has_scrollbar {
            POPUP_SCROLLBAR_W
        } else {
            0
        };
        self.width - 1 - sb_w
    }

    pub fn row_top(&self, idx: usize) -> i32 {
        1 + POPUP_PAD_Y + (idx as isize - self.scroll as isize) as i32 * POPUP_ROW_H
    }

    pub fn row_rect(&self, idx: usize) -> (i32, i32, i32, i32) {
        let top = self.row_top(idx);
        (1, top, self.content_right(), top + POPUP_ROW_H)
    }

    pub fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        if x < 1 || x >= self.content_right() {
            return None;
        }
        let body_top = 1 + POPUP_PAD_Y;
        let body_bottom = body_top + (self.visible_rows as i32) * POPUP_ROW_H;
        if y < body_top || y >= body_bottom {
            return None;
        }
        let idx = self.scroll + ((y - body_top) / POPUP_ROW_H) as usize;
        (idx < self.row_count).then_some(idx)
    }

    pub fn scroll_by(&mut self, delta: i32) {
        if self.row_count <= self.visible_rows {
            self.scroll = 0;
            return;
        }
        let max = self.max_scroll() as i32;
        self.scroll = (self.scroll as i32 + delta).clamp(0, max) as usize;
    }

    pub fn ensure_visible(&mut self, idx: usize) {
        if idx < self.scroll {
            self.scroll = idx;
        } else if self.visible_rows > 0 && idx >= self.scroll + self.visible_rows {
            self.scroll = idx + 1 - self.visible_rows;
        }
        self.scroll = self.scroll.min(self.max_scroll());
    }

    pub fn step_focus(&mut self, delta: i32) -> Option<usize> {
        if self.row_count == 0 {
            self.focused = None;
            return None;
        }
        let cur = self.focused.unwrap_or(0) as i32;
        let next = (cur + delta).clamp(0, (self.row_count - 1) as i32) as usize;
        self.focused = Some(next);
        self.ensure_visible(next);
        Some(next)
    }

    /// Compute the popup top-left screen position anchored below a column header chevron,
    /// optionally clamped within `work_area = (left, top, right, bottom)`.
    pub fn anchor_pos(
        chevron_left_x: i32,
        header_bottom_y: i32,
        width: i32,
        height: i32,
        work_area: Option<(i32, i32, i32, i32)>,
    ) -> (i32, i32) {
        let (mut x, mut y) = (chevron_left_x, header_bottom_y);
        if let Some((wl, wt, wr, wb)) = work_area {
            if x + width > wr {
                x = (wr - width).max(wl);
            }
            if x < wl {
                x = wl;
            }
            if y + height > wb {
                y = (wb - height).max(wt);
            }
            if y < wt {
                y = wt;
            }
        }
        (x, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, is_dir: bool, size: u64, modified: u64, type_name: &str) -> FilterItem {
        FilterItem {
            name: name.to_string(),
            is_dir,
            has_size: !is_dir,
            size,
            modified,
            created: 0,
            accessed: 0,
            type_name: type_name.to_string(),
            text: String::new(),
        }
    }

    #[test]
    fn name_buckets_match_win11_stock_fixture() {
        let items = vec![
            item("alpha.txt", false, 6, 1, "Textdokument"),
            item("beta.csv", false, 6, 1, "CSV"),
            item("bild.png", false, 6, 1, "PNG-Datei"),
            item("gamma.txt", false, 6, 1, "Textdokument"),
            item("Ordner A", true, 0, 1, "Dateiordner"),
            item("Ordner B", true, 0, 1, "Dateiordner"),
            item("zeta.txt", false, 6, 1, "Textdokument"),
        ];
        let buckets = build_buckets(ColumnId::Name, &items, (2026, 3, 5), |_| {
            Some((2026, 1, 10))
        });
        let labels: Vec<&str> = buckets.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, vec!["A \u{2013} G", "N \u{2013} S", "T \u{2013} Z"]);
        for b in &buckets {
            assert!(!b.label.contains('\u{2014}'), "no em-dash allowed");
        }
    }

    #[test]
    fn name_buckets_cover_digits_symbols_umlauts_and_other() {
        assert_eq!(name_filter_bucket("01_file.txt").2, "0 \u{2013} 9");
        assert_eq!(name_filter_bucket("_private").2, "0 \u{2013} 9");
        assert_eq!(name_filter_bucket(".env").2, "0 \u{2013} 9");
        assert_eq!(name_filter_bucket(" alpha").2, "A \u{2013} G");
        assert_eq!(name_filter_bucket("Äpfel").2, "A \u{2013} G");
        assert_eq!(name_filter_bucket("hallo").2, "H \u{2013} M");
        assert_eq!(name_filter_bucket("Müller").2, "H \u{2013} M");
        assert_eq!(name_filter_bucket("Öl").2, "N \u{2013} S");
        assert_eq!(name_filter_bucket("über").2, "T \u{2013} Z");
        assert_eq!(name_filter_bucket("日本語").2, "Andere");
        assert_eq!(name_filter_bucket("").2, "Andere");
    }

    #[test]
    fn size_buckets_cover_all_windows_ranges() {
        const KB: u64 = 1024;
        const MB: u64 = 1024 * KB;
        const GB: u64 = 1024 * MB;

        assert_eq!(size_filter_bucket(0, false, true).2, "Leer (0 KB)");
        assert_eq!(
            size_filter_bucket(6, false, true).2,
            "Sehr klein (0\u{2013}16 KB)"
        );
        assert_eq!(
            size_filter_bucket(16 * KB, false, true).2,
            "Sehr klein (0\u{2013}16 KB)"
        );
        assert_eq!(
            size_filter_bucket(16 * KB + 1, false, true).2,
            "Klein (16 KB \u{2013} 1 MB)"
        );
        assert_eq!(
            size_filter_bucket(MB, false, true).2,
            "Klein (16 KB \u{2013} 1 MB)"
        );
        assert_eq!(
            size_filter_bucket(MB + 1, false, true).2,
            "Mittel (1\u{2013}128 MB)"
        );
        assert_eq!(
            size_filter_bucket(128 * MB + 1, false, true).2,
            "Groß (128 MB \u{2013} 1 GB)"
        );
        assert_eq!(
            size_filter_bucket(GB + 1, false, true).2,
            "Riesig (1\u{2013}4 GB)"
        );
        assert_eq!(
            size_filter_bucket(4 * GB + 1, false, true).2,
            "Gigantisch (> 4 GB)"
        );
        assert_eq!(size_filter_bucket(0, true, false).2, "Nicht angegeben");
        assert_eq!(size_filter_bucket(100, false, false).2, "Nicht angegeben");

        let items = vec![
            item("a.txt", false, 6, 1, "Textdokument"),
            item("Ordner A", true, 0, 1, "Dateiordner"),
        ];
        let buckets = build_buckets(ColumnId::Size, &items, (2026, 3, 5), |_| None);
        let labels: Vec<&str> = buckets.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(
            labels,
            vec!["Sehr klein (0\u{2013}16 KB)", "Nicht angegeben"]
        );
    }

    #[test]
    fn date_buckets_reuse_grouping_and_skip_empty() {
        let items = vec![
            item("old.txt", false, 10, 10, "Text"),
            item("today.txt", false, 10, 20, "Text"),
            item("none.txt", false, 10, 0, "Text"),
        ];
        let buckets = build_buckets(ColumnId::Modified, &items, (2026, 3, 5), |ft| match ft {
            10 => Some((2026, 1, 10)),
            20 => Some((2026, 3, 5)),
            _ => None,
        });
        let keys: Vec<&str> = buckets.iter().map(|b| b.key.as_str()).collect();
        assert_eq!(
            keys,
            vec!["date:today", "date:earlier_year", "date:unspecified"]
        );
    }

    #[test]
    fn type_buckets_are_sorted_and_deduplicated_case_insensitively() {
        let items = vec![
            item("a.txt", false, 1, 1, "Textdokument"),
            item("b.png", false, 1, 1, "PNG-Datei"),
            item("c.txt", false, 1, 1, "textdokument"),
            item("d", true, 0, 1, ""),
        ];
        let buckets = build_buckets(ColumnId::Type, &items, (2026, 3, 5), |_| None);
        let labels: Vec<&str> = buckets.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, vec!["Dateiordner", "PNG-Datei", "Textdokument"]);
    }

    #[test]
    fn fallback_column_buckets_deduplicate_skip_empty_and_cap_at_64() {
        let mut items = Vec::new();
        items.push(FilterItem {
            text: "   ".to_string(),
            ..Default::default()
        });
        for i in (0..80).rev() {
            items.push(FilterItem {
                text: format!("ext_{i:02}"),
                ..Default::default()
            });
        }
        items.push(FilterItem {
            text: "EXT_00".to_string(),
            ..Default::default()
        });
        let buckets = build_buckets(ColumnId::Extension, &items, (2026, 3, 5), |_| None);
        assert_eq!(buckets.len(), MAX_FALLBACK_BUCKETS);
        assert_eq!(buckets[0].label, "ext_00");
        assert_eq!(buckets[63].label, "ext_63");
    }

    #[test]
    fn column_filters_or_within_column_and_across_columns() {
        let mut filters = ColumnFilters::new();
        assert!(!filters.is_active());

        assert!(filters.toggle(ColumnId::Name, "name:a-g"));
        assert!(filters.toggle(ColumnId::Name, "name:t-z"));
        assert!(filters.is_active());
        assert!(filters.is_column_active(ColumnId::Name));
        assert!(!filters.is_column_active(ColumnId::Size));

        let today = (2026, 3, 5);
        let alpha = item("alpha.txt", false, 6, 1, "Textdokument");
        let ordner = item("Ordner A", true, 0, 1, "Dateiordner");
        let zeta = item("zeta.txt", false, 0, 1, "Textdokument");

        let match_item = |f: &ColumnFilters, it: &FilterItem| {
            f.matches(|col| item_bucket_key(col, it, today, |_| Some((2026, 1, 10))))
        };

        assert!(match_item(&filters, &alpha));
        assert!(!match_item(&filters, &ordner));
        assert!(match_item(&filters, &zeta));

        // Add Size filter: AND across columns.
        assert!(filters.toggle(ColumnId::Size, "size:tiny"));
        assert!(filters.is_checked(ColumnId::Size, "size:tiny"));
        assert!(!filters.is_checked(ColumnId::Size, "size:empty"));
        assert!(match_item(&filters, &alpha));
        assert!(!match_item(&filters, &zeta));

        // Unchecking last bucket in a column deactivates that column.
        assert!(!filters.toggle(ColumnId::Size, "size:tiny"));
        assert!(!filters.is_column_active(ColumnId::Size));
        assert!(match_item(&filters, &zeta));

        // clear_column removes only that column.
        assert!(filters.toggle(ColumnId::Size, "size:tiny"));
        filters.clear_column(ColumnId::Size);
        assert!(!filters.is_column_active(ColumnId::Size));
        assert!(filters.is_column_active(ColumnId::Name));

        // Clear all restores everything.
        filters.clear();
        assert!(!filters.is_active());
        assert!(match_item(&filters, &ordner));
    }

    #[test]
    fn popup_layout_clamps_width_scrolls_and_hit_tests() {
        let p = PopupLayout::new(3, 40);
        assert_eq!(p.width, POPUP_MIN_W);
        assert_eq!(p.visible_rows, 3);
        assert!(!p.has_scrollbar);
        assert_eq!(p.height, 2 + POPUP_PAD_Y * 2 + 3 * POPUP_ROW_H);
        assert_eq!(p.row_at(10, 1 + POPUP_PAD_Y + 5), Some(0));
        assert_eq!(p.row_at(10, 1 + POPUP_PAD_Y + POPUP_ROW_H + 5), Some(1));
        assert_eq!(p.row_at(0, 10), None);
        assert_eq!(p.row_at(p.width, 10), None);

        let mut wide = PopupLayout::new(25, 600);
        assert_eq!(wide.width, POPUP_MAX_W);
        assert_eq!(wide.visible_rows, POPUP_MAX_VISIBLE_ROWS);
        assert!(wide.has_scrollbar);
        assert_eq!(wide.max_scroll(), 9);
        assert_eq!(wide.row_at(wide.width - 5, 10), None);
        wide.scroll_by(100);
        assert_eq!(wide.scroll, 9);
        assert_eq!(wide.row_at(10, 1 + POPUP_PAD_Y + 5), Some(9));

        wide.focused = Some(9);
        assert_eq!(wide.step_focus(-1), Some(8));
        assert_eq!(wide.scroll, 8);
        wide.scroll_by(-100);
        assert_eq!(wide.scroll, 0);

        let (ax, ay) = PopupLayout::anchor_pos(1850, 161, 200, 100, Some((0, 0, 1920, 1040)));
        assert_eq!(ax, 1720);
        assert_eq!(ay, 161);
        let (bx, by) = PopupLayout::anchor_pos(500, 990, 200, 100, Some((0, 0, 1920, 1040)));
        assert_eq!(bx, 500);
        assert_eq!(by, 940);
    }
}
