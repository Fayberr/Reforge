//! Group-by bucketing, collapsible group headers, and layout helpers for Details and icon views.
//!
//! Group labels match stock Windows 11 German Explorer captures (`downloads-stock.png`).
//! Pure bucketing and layout math live outside `cfg(windows)` so host unit tests run on Linux.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// Height of a group header block in Details, in pixels (measured on stock, build 26300: the
/// next row or header starts right after it, there is no gap after a group's last row).
pub const GROUP_HEADER_H: i32 = 27;
/// Extra vertical gap after a collapsed group header in Details (measured on stock Win11 26H2:
/// collapsed groups sit on a 30 px vertical pitch, `GROUP_HEADER_H + COLLAPSED_GROUP_GAP`).
pub const COLLAPSED_GROUP_GAP: i32 = 3;
/// Height of a header block with a second line (a library folder, measured on stock).
pub const LIBRARY_HEADER_H: i32 = 45;
/// Width of the clickable chevron zone at the left of a header, from the pane's left edge.
pub const CHEVRON_ZONE_W: i32 = 24;
/// Stock starts the first header block one pixel below the top of the list body.
pub const DETAILS_GROUPS_TOP: i32 = 1;
/// Group header text color.
pub const GROUP_TEXT_COLOR: u32 = 0xffffff;
/// Chevron color inside group headers.
pub const GROUP_CHEVRON_COLOR: u32 = 0xcfcfcf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GroupBy {
    #[default]
    None,
    Modified,
    Name,
    Type,
    Size,
    Created,
    Authors,
    Tags,
    Title,
    /// A library's own arrangement: one group per library folder.
    Folder,
}

impl GroupBy {
    /// Default direction when choosing a group mode (dates/sizes newest/largest first).
    pub const fn default_ascending(self) -> bool {
        !matches!(self, GroupBy::Modified | GroupBy::Created | GroupBy::Size)
    }

    /// Shell property canonical name for text-property grouping modes.
    pub const fn property_key(self) -> Option<&'static str> {
        match self {
            GroupBy::Authors => Some("System.Author"),
            GroupBy::Tags => Some("System.Keywords"),
            GroupBy::Title => Some("System.Title"),
            _ => None,
        }
    }
}

/// Lightweight input item for portable grouping.
#[derive(Clone, Debug)]
pub struct GroupItem {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: u64,
    pub created: u64,
    pub type_name: String,
    pub prop_text: String,
}

/// One ordered, non-empty group of listing indices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupSection {
    pub key: String,
    pub label: String,
    /// Second header line (a library folder's location).
    pub subtitle: Option<String>,
    pub indices: Vec<usize>,
}

/// Return submenu entries for `"Gruppieren nach >"` so `commandbar.rs` and `context_menu_ui.rs`
/// can wire grouping without duplicating labels or IDs.
///
/// Matches Windows 11 26H2 stock Explorer: 8 properties when ungrouped (no `(Keine)`), and the
/// same 8 properties (radio dot on the active group) plus `(Keine)` without a radio dot when
/// currently grouped.
#[allow(dead_code)]
pub fn group_submenu_entries(
    active: GroupBy,
    id_base: usize,
) -> Vec<crate::flyout_menu::MenuEntry> {
    use crate::flyout_menu::MenuEntry;
    let mut entries = vec![
        MenuEntry::item(id_base, "Name").radio(active == GroupBy::Name),
        MenuEntry::item(id_base + 1, "Änderungsdatum").radio(active == GroupBy::Modified),
        MenuEntry::item(id_base + 2, "Typ").radio(active == GroupBy::Type),
        MenuEntry::item(id_base + 3, "Größe").radio(active == GroupBy::Size),
        MenuEntry::item(id_base + 4, "Erstelldatum").radio(active == GroupBy::Created),
        MenuEntry::item(id_base + 5, "Autoren").radio(active == GroupBy::Authors),
        MenuEntry::item(id_base + 6, "Markierungen").radio(active == GroupBy::Tags),
        MenuEntry::item(id_base + 7, "Titel").radio(active == GroupBy::Title),
    ];
    if active != GroupBy::None {
        entries.push(MenuEntry::item(id_base + 8, "(Keine)"));
    }
    entries
}

/// Map a selected submenu item ID back to a `GroupBy` value.
#[allow(dead_code)]
pub fn group_by_from_submenu_id(id_base: usize, id: usize) -> Option<GroupBy> {
    match id.checked_sub(id_base)? {
        0 => Some(GroupBy::Name),
        1 => Some(GroupBy::Modified),
        2 => Some(GroupBy::Type),
        3 => Some(GroupBy::Size),
        4 => Some(GroupBy::Created),
        5 => Some(GroupBy::Authors),
        6 => Some(GroupBy::Tags),
        7 => Some(GroupBy::Title),
        8 => Some(GroupBy::None),
        _ => None,
    }
}

/// Howard Hinnant's `days_from_civil`: days since 1970-01-01 (Thursday = day 0).
pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = year as i64 - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400; // [0, 399]
    let m = month as i64;
    let d = day as i64;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146_097 + doe - 719_468
}

/// Day of week where Monday = 0 .. Sunday = 6.
fn weekday_mon0(days_since_epoch: i64) -> i64 {
    (days_since_epoch + 3).rem_euclid(7)
}

/// Classify a local calendar date `(year, month, day)` relative to `today` into Windows 11's
/// German Explorer date buckets. Returns `(rank, key, label)` where rank 0 is `Heute`.
pub fn date_bucket(
    date: Option<(i32, u32, u32)>,
    today: (i32, u32, u32),
) -> (u8, &'static str, &'static str) {
    let Some((y, m, d)) = date else {
        return (9, "date:unspecified", "Nicht angegeben");
    };
    let (ty, tm, td) = today;
    let today_days = days_from_civil(ty, tm, td);
    let item_days = days_from_civil(y, m, d);
    let start_this_week = today_days - weekday_mon0(today_days);
    let start_last_week = start_this_week - 7;

    if item_days >= today_days {
        (0, "date:today", "Heute")
    } else if item_days == today_days - 1 {
        (1, "date:yesterday", "Gestern")
    } else if item_days >= start_this_week {
        (2, "date:earlier_week", "Anfang der Woche")
    } else if item_days >= start_last_week {
        (3, "date:last_week", "Letzte Woche")
    } else if y == ty && m == tm {
        (4, "date:earlier_month", "Anfang des Monats")
    } else if (y == ty && m + 1 == tm) || (y + 1 == ty && tm == 1 && m == 12) {
        (5, "date:last_month", "Letzten Monat")
    } else if y == ty {
        (6, "date:earlier_year", "Anfang dieses Jahres")
    } else if y + 1 == ty && today_days - item_days <= 365 {
        (7, "date:last_year", "Letztes Jahr")
    } else {
        (8, "date:long_ago", "Vor langer Zeit")
    }
}

/// The part of a name that decides its name group: stock skips leading blanks (the fixture's
/// ` fuehrend.txt` is listed first in "A - G", not under "Weitere"). Measured for U+0020 only.
pub fn name_for_ranges(name: &str) -> &str {
    name.trim_start_matches(|c: char| c.is_whitespace())
}

/// Classify a name into Windows 11's German alphabetical group buckets.
pub fn name_bucket(name: &str) -> (u8, &'static str, &'static str) {
    let Some(ch) = name.chars().next() else {
        return (4, "name:other", "Andere");
    };
    if ch.is_ascii_digit() {
        return (0, "name:0-9", "0 - 9");
    }
    let folded = match ch {
        'ä' | 'Ä' => 'A',
        'ö' | 'Ö' => 'O',
        'ü' | 'Ü' => 'U',
        'ß' => 'S',
        c => c.to_ascii_uppercase(),
    };
    match folded {
        'A'..='H' => (1, "name:a-h", "A - H"),
        'I'..='P' => (2, "name:i-p", "I - P"),
        'Q'..='Z' => (3, "name:q-z", "Q - Z"),
        _ => (4, "name:other", "Andere"),
    }
}

/// Classify an entry's size into Windows 11's German size buckets.
pub fn size_bucket(size: u64, is_dir: bool) -> (u8, &'static str, &'static str) {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;
    if is_dir {
        (0, "size:folder", "Ordner")
    } else if size == 0 {
        (1, "size:empty", "Leer (0 KB)")
    } else if size <= 16 * KB {
        (2, "size:tiny", "Sehr klein (0 - 16 KB)")
    } else if size <= MB {
        (3, "size:small", "Klein (16 KB - 1 MB)")
    } else if size <= 128 * MB {
        (4, "size:medium", "Mittel (1 - 128 MB)")
    } else if size <= GB {
        (5, "size:large", "Groß (128 MB - 1 GB)")
    } else if size <= 4 * GB {
        (6, "size:huge", "Sehr groß (1 - 4 GB)")
    } else {
        (7, "size:gigantic", "Riesig (> 4 GB)")
    }
}

/// Build ordered, non-empty groups for `items`. Indices inside each section preserve their
/// original order in `items` (so listing sort order is respected within each group).
pub fn build_groups(
    group_by: GroupBy,
    ascending: bool,
    today: (i32, u32, u32),
    items: &[GroupItem],
    to_local_ymd: impl Fn(u64) -> Option<(i32, u32, u32)>,
) -> Vec<GroupSection> {
    if group_by == GroupBy::None || items.is_empty() {
        return Vec::new();
    }

    match group_by {
        GroupBy::None | GroupBy::Folder => Vec::new(),
        GroupBy::Modified | GroupBy::Created => {
            let mut buckets: BTreeMap<u8, (String, String, Vec<usize>)> = BTreeMap::new();
            for (idx, item) in items.iter().enumerate() {
                let raw_ts = if group_by == GroupBy::Created {
                    item.created
                } else {
                    item.modified
                };
                let ymd = if raw_ts == 0 {
                    None
                } else {
                    to_local_ymd(raw_ts)
                };
                let (rank, key, label) = date_bucket(ymd, today);
                // Keep "Nicht angegeben" last regardless of direction; reverse 0..=8 when ascending.
                let order = if rank == 9 {
                    9
                } else if ascending {
                    8 - rank
                } else {
                    rank
                };
                let entry = buckets
                    .entry(order)
                    .or_insert_with(|| (key.to_string(), label.to_string(), Vec::new()));
                entry.2.push(idx);
            }
            buckets
                .into_values()
                .map(|(key, label, indices)| GroupSection {
                    key,
                    label,
                    subtitle: None,
                    indices,
                })
                .collect()
        }
        GroupBy::Authors | GroupBy::Tags | GroupBy::Title => {
            let labels: Vec<String> = items.iter().map(|i| i.prop_text.clone()).collect();
            build_text_property_groups(ascending, &labels, "Nicht angegeben", |a, b| {
                a.to_lowercase().cmp(&b.to_lowercase())
            })
        }
        GroupBy::Name => {
            let mut buckets: BTreeMap<u8, (String, String, Vec<usize>)> = BTreeMap::new();
            for (idx, item) in items.iter().enumerate() {
                let (rank, key, label) = name_bucket(&item.name);
                let order = if rank == 4 {
                    4
                } else if ascending {
                    rank
                } else {
                    3 - rank
                };
                let entry = buckets
                    .entry(order)
                    .or_insert_with(|| (key.to_string(), label.to_string(), Vec::new()));
                entry.2.push(idx);
            }
            buckets
                .into_values()
                .map(|(key, label, indices)| GroupSection {
                    key,
                    label,
                    subtitle: None,
                    indices,
                })
                .collect()
        }
        GroupBy::Size => {
            let mut buckets: BTreeMap<u8, (String, String, Vec<usize>)> = BTreeMap::new();
            for (idx, item) in items.iter().enumerate() {
                let (rank, key, label) = size_bucket(item.size, item.is_dir);
                // Keep folders on top like Explorer; reverse file size buckets when descending.
                let order = if rank == 0 {
                    0
                } else if ascending {
                    rank
                } else {
                    8 - rank
                };
                let entry = buckets
                    .entry(order)
                    .or_insert_with(|| (key.to_string(), label.to_string(), Vec::new()));
                entry.2.push(idx);
            }
            buckets
                .into_values()
                .map(|(key, label, indices)| GroupSection {
                    key,
                    label,
                    subtitle: None,
                    indices,
                })
                .collect()
        }
        GroupBy::Type => {
            let mut buckets: BTreeMap<String, (String, Vec<usize>)> = BTreeMap::new();
            for (idx, item) in items.iter().enumerate() {
                let label = if item.type_name.is_empty() {
                    if item.is_dir { "Dateiordner" } else { "Datei" }
                } else {
                    item.type_name.as_str()
                };
                let sort_key = label.to_lowercase();
                let entry = buckets
                    .entry(sort_key)
                    .or_insert_with(|| (label.to_string(), Vec::new()));
                entry.1.push(idx);
            }
            let mut sections: Vec<GroupSection> = buckets
                .into_iter()
                .map(|(k, (label, indices))| GroupSection {
                    key: format!("type:{k}"),
                    label,
                    subtitle: None,
                    indices,
                })
                .collect();
            if !ascending {
                sections.reverse();
            }
            sections
        }
    }
}

/// Where Windows' property system puts each item: the range labels in the property's own order
/// and, per item, the range index (`None`: the item has no value, "Nicht angegeben").
#[derive(Clone, Debug, Default)]
pub struct Ranges {
    pub labels: Vec<String>,
    pub index: Vec<Option<u32>>,
    pub unspecified: String,
}

/// Where "no value" goes: stock lists it first when ascending, and for sizes (the folders) first
/// when descending too.
pub const UNSPECIFIED_KEY: &str = "r:none";

/// Groups for items placed into `ranges`: one group per range that has items, in range order
/// (reversed when descending), the unspecified group first (see [`UNSPECIFIED_KEY`]).
pub fn build_range_groups(
    ascending: bool,
    ranges: &Ranges,
    unspecified_last_desc: bool,
) -> Vec<GroupSection> {
    let mut by_index: BTreeMap<Option<u32>, Vec<usize>> = BTreeMap::new();
    for (i, idx) in ranges.index.iter().enumerate() {
        by_index.entry(*idx).or_default().push(i);
    }
    let section = |idx: Option<u32>, indices: Vec<usize>| match idx {
        Some(r) => GroupSection {
            key: format!("r:{r}"),
            label: ranges.labels.get(r as usize).cloned().unwrap_or_default(),
            subtitle: None,
            indices,
        },
        None => GroupSection {
            key: UNSPECIFIED_KEY.to_string(),
            label: ranges.unspecified.clone(),
            subtitle: None,
            indices,
        },
    };
    let mut out: Vec<GroupSection> = Vec::new();
    let mut unspecified = None;
    let mut ordered: Vec<(u32, Vec<usize>)> = Vec::new();
    for (idx, indices) in by_index {
        match idx {
            Some(r) => ordered.push((r, indices)),
            None => unspecified = Some(indices),
        }
    }
    if !ascending {
        ordered.reverse();
    }
    let unspecified_first = ascending || !unspecified_last_desc;
    if unspecified_first && let Some(ix) = unspecified.take() {
        out.push(section(None, ix));
    }
    out.extend(ordered.into_iter().map(|(r, ix)| section(Some(r), ix)));
    if let Some(ix) = unspecified {
        out.push(section(None, ix));
    }
    out
}

/// A library folder as a group header shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderGroup {
    pub path: String,
    pub name: String,
    pub location: String,
}

/// Groups of a library: one per library folder that has items, in the library's order, the
/// items of a group in their original order. `parents[i]` is the folder item `i` lives in; an
/// item from none of the folders gets a group of its own folder after those.
pub fn build_folder_groups(parents: &[String], folders: &[FolderGroup]) -> Vec<GroupSection> {
    let norm = |p: &str| p.trim_end_matches('\\').to_lowercase();
    let mut sections: Vec<GroupSection> = folders
        .iter()
        .map(|f| GroupSection {
            key: format!("folder:{}", norm(&f.path)),
            label: f.name.clone(),
            subtitle: Some(f.location.clone()),
            indices: Vec::new(),
        })
        .collect();
    for (i, parent) in parents.iter().enumerate() {
        let key = format!("folder:{}", norm(parent));
        if let Some(s) = sections.iter_mut().find(|s| s.key == key) {
            s.indices.push(i);
        } else {
            let p = parent.trim_end_matches('\\');
            let (location, name) = p.rsplit_once('\\').unwrap_or(("", p));
            sections.push(GroupSection {
                key,
                label: name.to_string(),
                subtitle: Some(location.to_string()),
                indices: vec![i],
            });
        }
    }
    sections.retain(|s| !s.indices.is_empty());
    sections
}

/// Groups by type text: one per distinct label, in the order of `cmp` (reversed when
/// descending), the items of a group in their original order.
pub fn build_type_groups(
    ascending: bool,
    labels: &[String],
    cmp: impl Fn(&str, &str) -> std::cmp::Ordering,
) -> Vec<GroupSection> {
    let mut sections: Vec<GroupSection> = Vec::new();
    let mut at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (i, label) in labels.iter().enumerate() {
        let key = label.to_lowercase();
        if let Some(&s) = at.get(&key) {
            sections[s].indices.push(i);
        } else {
            at.insert(key.clone(), sections.len());
            sections.push(GroupSection {
                key: format!("type:{key}"),
                label: label.clone(),
                subtitle: None,
                indices: vec![i],
            });
        }
    }
    sections.sort_by(|a, b| cmp(&a.label, &b.label));
    if !ascending {
        sections.reverse();
    }
    sections
}

/// Groups by a text property (`Authors`, `Tags`, `Title`): case-insensitive buckets ordered by
/// `cmp` (reversed when descending), preserving original item order inside each bucket.
/// Empty or whitespace-only values are placed in `unspecified` at the end regardless of direction.
pub fn build_text_property_groups(
    ascending: bool,
    labels: &[String],
    unspecified: &str,
    cmp: impl Fn(&str, &str) -> std::cmp::Ordering,
) -> Vec<GroupSection> {
    let mut sections: Vec<GroupSection> = Vec::new();
    let mut at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut none_indices: Vec<usize> = Vec::new();
    for (i, raw) in labels.iter().enumerate() {
        let label = raw.trim();
        if label.is_empty() {
            none_indices.push(i);
            continue;
        }
        let key = label.to_lowercase();
        if let Some(&s) = at.get(&key) {
            sections[s].indices.push(i);
        } else {
            at.insert(key.clone(), sections.len());
            sections.push(GroupSection {
                key: format!("prop:{key}"),
                label: label.to_string(),
                subtitle: None,
                indices: vec![i],
            });
        }
    }
    sections.sort_by(|a, b| cmp(&a.label, &b.label));
    if !ascending {
        sections.reverse();
    }
    if !none_indices.is_empty() {
        sections.push(GroupSection {
            key: "prop:none".to_string(),
            label: unspecified.to_string(),
            subtitle: None,
            indices: none_indices,
        });
    }
    sections
}

/// Set whether `key` is collapsed in `collapsed`. Returns `true` if state changed.
pub fn set_collapsed(collapsed: &mut HashSet<String>, key: &str, is_collapsed: bool) -> bool {
    if is_collapsed {
        collapsed.insert(key.to_string())
    } else {
        collapsed.remove(key)
    }
}

/// Expand every collapsed group. Returns `true` if any group changed state.
pub fn expand_all(collapsed: &mut HashSet<String>) -> bool {
    let changed = !collapsed.is_empty();
    collapsed.clear();
    changed
}

/// Collapse every group key in `keys`. Returns `true` if any group changed state.
pub fn collapse_all<I, S>(collapsed: &mut HashSet<String>, keys: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut changed = false;
    for key in keys {
        if collapsed.insert(key.into()) {
            changed = true;
        }
    }
    changed
}

/// Positioned group header in Details document coordinates (y relative to `ROWS_TOP`).
#[derive(Clone, Debug)]
pub struct HeaderSlot {
    pub y: i32,
    /// Height of the header block: 27 px, 45 px with a second line.
    pub h: i32,
    pub subtitle: Option<String>,
    pub key: String,
    pub label: String,
    pub collapsed: bool,
    /// Listing indices of the group, collapsed or not.
    pub items: Vec<usize>,
}

/// Positioned item row in Details document coordinates (y relative to `ROWS_TOP`).
#[derive(Clone, Debug)]
pub struct RowSlot {
    pub y: i32,
    pub item_idx: usize,
}

/// Precomputed vertical positions for a grouped Details view.
#[derive(Clone, Debug, Default)]
pub struct GroupedDetailsLayout {
    pub headers: Vec<HeaderSlot>,
    pub rows: Vec<RowSlot>,
    pub total_h: i32,
}

impl GroupedDetailsLayout {
    pub fn build(sections: &[GroupSection], collapsed: &HashSet<String>, row_h: i32) -> Self {
        let mut headers = Vec::with_capacity(sections.len());
        let mut rows = Vec::new();
        let mut y = DETAILS_GROUPS_TOP;
        for sec in sections {
            let is_collapsed = collapsed.contains(&sec.key);
            let h = if sec.subtitle.is_some() {
                LIBRARY_HEADER_H
            } else {
                GROUP_HEADER_H
            };
            headers.push(HeaderSlot {
                y,
                h,
                subtitle: sec.subtitle.clone(),
                key: sec.key.clone(),
                label: sec.label.clone(),
                collapsed: is_collapsed,
                items: sec.indices.clone(),
            });
            y += h;
            if is_collapsed {
                y += COLLAPSED_GROUP_GAP;
            } else {
                for &idx in &sec.indices {
                    rows.push(RowSlot { y, item_idx: idx });
                    y += row_h;
                }
            }
        }
        Self {
            headers,
            rows,
            total_h: y,
        }
    }

    pub fn header_at(&self, doc_y: i32) -> Option<&HeaderSlot> {
        self.header_index_at(doc_y).map(|i| &self.headers[i])
    }

    pub fn header_index_at(&self, doc_y: i32) -> Option<usize> {
        let idx = self
            .headers
            .partition_point(|h| h.y <= doc_y)
            .checked_sub(1)?;
        let h = &self.headers[idx];
        (doc_y >= h.y && doc_y < h.y + h.h).then_some(idx)
    }

    pub fn row_at(&self, doc_y: i32, row_h: i32) -> Option<usize> {
        let idx = self.rows.partition_point(|r| r.y <= doc_y).checked_sub(1)?;
        let r = &self.rows[idx];
        (doc_y >= r.y && doc_y < r.y + row_h).then_some(r.item_idx)
    }

    pub fn y_of_item(&self, item_idx: usize) -> Option<i32> {
        self.rows
            .iter()
            .find(|r| r.item_idx == item_idx)
            .map(|r| r.y)
    }

    pub fn visible_items(&self) -> Vec<usize> {
        self.rows.iter().map(|r| r.item_idx).collect()
    }
}

/// Draw a crisp 9x5 downward (`v`) or 5x9 rightward (`>`) chevron matching Windows 11 Explorer.
#[cfg(windows)]
pub fn draw_chevron(canvas: &mut reforge_ui::Canvas, x: i32, y: i32, collapsed: bool, rgb: u32) {
    if collapsed {
        // Right-pointing '>' centered in a 9x9 box.
        for i in 0..4 {
            canvas.fill_rect(x + 2 + i, y + 1 + i, 1, 1, rgb);
            canvas.fill_rect(x + 2 + i, y + 7 - i, 1, 1, rgb);
        }
        canvas.fill_rect(x + 5, y + 4, 1, 1, rgb);
    } else {
        // Down-pointing 'v' centered in a 9x9 box.
        for i in 0..4 {
            canvas.fill_rect(x + i, y + 2 + i, 1, 1, rgb);
            canvas.fill_rect(x + 8 - i, y + 2 + i, 1, 1, rgb);
        }
        canvas.fill_rect(x + 4, y + 6, 1, 1, rgb);
    }
}

/// Height of a compact collapsible group header band in non-Details views (measured on Win11 26300).
pub const GROUP_ICON_HEADER_H: i32 = 28;

/// Anti-aliased 11x7 downward chevron matching stock Windows 11 26300 group headers.
#[cfg(windows)]
const OPEN_CHEVRON_11X7: [(i32, i32, u32); 22] = [
    (0, 0, 36),
    (10, 0, 36),
    (0, 1, 127),
    (1, 1, 116),
    (9, 1, 116),
    (10, 1, 116),
    (1, 2, 139),
    (2, 2, 116),
    (8, 2, 116),
    (9, 2, 138),
    (2, 3, 139),
    (3, 3, 116),
    (7, 3, 116),
    (8, 3, 138),
    (3, 4, 139),
    (4, 4, 116),
    (6, 4, 116),
    (7, 4, 138),
    (4, 5, 139),
    (5, 5, 161),
    (6, 5, 138),
    (5, 6, 94),
];

#[cfg(windows)]
thread_local! {
    static GROUP_HEADER_FONT: reforge_ui::TextRenderer = reforge_ui::TextRenderer::new("Segoe UI", 15);
}

/// Draw a Windows 11 26300 collapsible group header (11x7 chevron, 15 px label, no trailing line).
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub fn draw_group_header_clean(
    canvas: &mut reforge_ui::Canvas,
    pane_left: i32,
    pane_right: i32,
    y: i32,
    label: &str,
    collapsed: bool,
    clip: (i32, i32, i32, i32),
) {
    draw_header_lines(
        canvas,
        pane_left,
        pane_right,
        y,
        (0, 0),
        label,
        collapsed,
        clip,
    );
}

/// The header drawing with the label and the chevron moved down by `shift` (label, chevron).
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn draw_header_lines(
    canvas: &mut reforge_ui::Canvas,
    pane_left: i32,
    pane_right: i32,
    y: i32,
    shift: (i32, i32),
    label: &str,
    collapsed: bool,
    clip: (i32, i32, i32, i32),
) {
    let band_top = y.max(clip.1);
    let band_bot = (y + GROUP_ICON_HEADER_H).min(clip.3);
    if band_top >= band_bot {
        return;
    }
    let chev_x = pane_left + 6;
    let chev_y = y + 10 + shift.1;
    if collapsed {
        if chev_y >= clip.1 && chev_y + 9 <= clip.3 {
            draw_chevron(canvas, chev_x, chev_y - 1, true, GROUP_CHEVRON_COLOR);
        }
    } else {
        for &(dx, dy, g) in &OPEN_CHEVRON_11X7 {
            let (px, py) = (chev_x + dx, chev_y + dy);
            if px >= clip.0 && px < clip.2 && py >= band_top && py < band_bot {
                canvas.fill_rect(px, py, 1, 1, (g << 16) | (g << 8) | g);
            }
        }
    }
    let label_x = pane_left + 21;
    let max_label_w = (pane_right - label_x - 20).max(20);
    GROUP_HEADER_FONT.with(|font| {
        let shown = font.fit_end_ellipsis(label, max_label_w);
        font.draw_clipped(
            canvas.hdc(),
            label_x,
            y + 3 + shift.0,
            &shown,
            GROUP_TEXT_COLOR,
            (clip.0, band_top, clip.2, band_bot),
        );
    });
}

/// Draw a group header block of the Details view. Stock draws it like the icon views' header,
/// one pixel higher (measured: chevron top 9 px and label ink top 7 px below the block top). A
/// header with a second line (a library folder) has its first line 2 px and its chevron 2 px
/// lower, and the second line, in the list's own 12 px text, 19 px below the first.
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub fn draw_details_group_header(
    canvas: &mut reforge_ui::Canvas,
    text: &reforge_ui::TextRenderer,
    pane_left: i32,
    pane_right: i32,
    block_y: i32,
    label: &str,
    subtitle: Option<&str>,
    collapsed: bool,
    clip: (i32, i32, i32, i32),
) {
    let shift = if subtitle.is_some() { (2, 2) } else { (0, 0) };
    draw_header_lines(
        canvas,
        pane_left,
        pane_right,
        block_y - 1,
        shift,
        label,
        collapsed,
        clip,
    );
    if let Some(sub) = subtitle {
        let x = pane_left + 21;
        let top = block_y + SUBTITLE_DY;
        let (y0, y1) = (top.max(clip.1), (top + 16).min(clip.3));
        if y0 < y1 {
            let shown = text.fit_end_ellipsis(sub, (pane_right - x - 20).max(20));
            text.draw_clipped(
                canvas.hdc(),
                x,
                top,
                &shown,
                GROUP_TEXT_COLOR,
                (clip.0, y0, clip.2, y1),
            );
        }
    }
}

/// Top of the second header line's text box below the block top.
pub const SUBTITLE_DY: i32 = 25;

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, is_dir: bool, size: u64, modified: u64, type_name: &str) -> GroupItem {
        GroupItem {
            name: name.to_string(),
            is_dir,
            size,
            modified,
            created: modified,
            type_name: type_name.to_string(),
            prop_text: String::new(),
        }
    }

    #[test]
    fn leading_blanks_do_not_decide_the_name_group() {
        assert_eq!(name_for_ranges(" fuehrend.txt"), "fuehrend.txt");
        assert_eq!(name_for_ranges("a & b.txt"), "a & b.txt");
        assert_eq!(name_for_ranges("  "), "");
        assert_eq!(name_for_ranges("_unter.txt"), "_unter.txt");
    }

    fn ranges(index: Vec<Option<u32>>) -> Ranges {
        Ranges {
            labels: vec!["A".into(), "B".into(), "C".into()],
            index,
            unspecified: "none".into(),
        }
    }

    #[test]
    fn range_groups_follow_the_range_order_and_reverse_when_descending() {
        let r = ranges(vec![Some(2), Some(0), None, Some(2), Some(1)]);
        let asc = build_range_groups(true, &r, false);
        let labels: Vec<&str> = asc.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["none", "A", "B", "C"]);
        assert_eq!(asc[3].indices, vec![0, 3]);
        let desc = build_range_groups(false, &r, false);
        let labels: Vec<&str> = desc.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["none", "C", "B", "A"]);
        // Dates put the unspecified group last when descending.
        let desc = build_range_groups(false, &r, true);
        assert_eq!(desc.last().unwrap().key, UNSPECIFIED_KEY);
        assert_eq!(desc[0].label, "C");
    }

    #[test]
    fn range_groups_skip_ranges_without_items() {
        let r = ranges(vec![Some(2), Some(2)]);
        let groups = build_range_groups(true, &r, false);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].label, "C");
    }

    #[test]
    fn library_groups_use_the_library_order_and_show_the_location() {
        let folders = vec![
            FolderGroup {
                path: "C:\\Users\\derfa\\Documents".into(),
                name: "Dokumente".into(),
                location: "C:\\Users\\derfa".into(),
            },
            FolderGroup {
                path: "C:\\Users\\Public\\Documents".into(),
                name: "Dokumente".into(),
                location: "C:\\Users\\Public".into(),
            },
        ];
        let parents: Vec<String> = [
            "C:\\Users\\Public\\Documents",
            "c:\\users\\derfa\\documents\\",
            "D:\\Elsewhere",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let groups = build_folder_groups(&parents, &folders);
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].indices, vec![1]);
        assert_eq!(groups[0].subtitle.as_deref(), Some("C:\\Users\\derfa"));
        assert_eq!(groups[1].indices, vec![0]);
        assert_eq!(groups[2].label, "Elsewhere");
        assert_eq!(groups[2].subtitle.as_deref(), Some("D:"));
    }

    #[test]
    fn library_header_blocks_are_taller_and_rows_follow_directly() {
        let sections = vec![
            GroupSection {
                key: "folder:a".into(),
                label: "Dokumente".into(),
                subtitle: Some("C:\\Users\\derfa".into()),
                indices: vec![0, 1],
            },
            GroupSection {
                key: "r:1".into(),
                label: "B".into(),
                subtitle: None,
                indices: vec![2],
            },
        ];
        let layout = GroupedDetailsLayout::build(&sections, &HashSet::new(), 28);
        assert_eq!(layout.headers[0].h, LIBRARY_HEADER_H);
        assert_eq!(layout.rows[0].y, DETAILS_GROUPS_TOP + LIBRARY_HEADER_H);
        assert_eq!(layout.headers[1].y, layout.rows[1].y + 28);
        assert_eq!(layout.headers[1].h, GROUP_HEADER_H);
        assert_eq!(layout.rows[2].y, layout.headers[1].y + GROUP_HEADER_H);
        let mut collapsed = HashSet::new();
        collapsed.insert("folder:a".to_string());
        let layout = GroupedDetailsLayout::build(&sections, &collapsed, 28);
        assert_eq!(
            layout.headers[1].y,
            DETAILS_GROUPS_TOP + LIBRARY_HEADER_H + COLLAPSED_GROUP_GAP
        );
        assert_eq!(layout.headers[0].items, vec![0, 1]);
    }

    #[test]
    fn german_date_buckets_match_windows_11_labels() {
        // Today is Wednesday, 2026-04-15.
        let today = (2026, 4, 15);
        assert_eq!(date_bucket(Some((2026, 4, 15)), today).2, "Heute");
        assert_eq!(date_bucket(Some((2026, 4, 14)), today).2, "Gestern");
        assert_eq!(
            date_bucket(Some((2026, 4, 13)), today).2,
            "Anfang der Woche"
        );
        assert_eq!(date_bucket(Some((2026, 4, 12)), today).2, "Letzte Woche");
        assert_eq!(date_bucket(Some((2026, 4, 6)), today).2, "Letzte Woche");
        assert_eq!(
            date_bucket(Some((2026, 4, 1)), today).2,
            "Anfang des Monats"
        );
        assert_eq!(date_bucket(Some((2026, 3, 20)), today).2, "Letzten Monat");
        assert_eq!(
            date_bucket(Some((2026, 1, 10)), today).2,
            "Anfang dieses Jahres"
        );
        assert_eq!(date_bucket(Some((2025, 12, 31)), today).2, "Letztes Jahr");
        assert_eq!(date_bucket(Some((2024, 6, 1)), today).2, "Vor langer Zeit");
        assert_eq!(date_bucket(None, today).2, "Nicht angegeben");
    }

    #[test]
    fn date_bucket_year_boundary_last_month() {
        let today = (2026, 1, 20);
        assert_eq!(date_bucket(Some((2025, 12, 15)), today).2, "Letzten Monat");
        assert_eq!(date_bucket(Some((2025, 5, 1)), today).2, "Letztes Jahr");
        // Live Windows 11 26300 puts 2025-06-15 (>12 months before 2026-12-23) in "Vor langer Zeit".
        assert_eq!(
            date_bucket(Some((2025, 6, 15)), (2026, 12, 23)).2,
            "Vor langer Zeit"
        );
    }

    #[test]
    fn name_and_size_buckets_classify_properly() {
        assert_eq!(name_bucket("123.txt").2, "0 - 9");
        assert_eq!(name_bucket("alpha").2, "A - H");
        assert_eq!(name_bucket("Äpfel").2, "A - H");
        assert_eq!(name_bucket("notes.md").2, "I - P");
        assert_eq!(name_bucket("Öl.txt").2, "I - P");
        assert_eq!(name_bucket("Übung").2, "Q - Z");
        assert_eq!(name_bucket("_tmp").2, "Andere");

        assert_eq!(size_bucket(0, true).2, "Ordner");
        assert_eq!(size_bucket(0, false).2, "Leer (0 KB)");
        assert_eq!(size_bucket(1024, false).2, "Sehr klein (0 - 16 KB)");
        assert_eq!(size_bucket(500 * 1024, false).2, "Klein (16 KB - 1 MB)");
        assert_eq!(
            size_bucket(10 * 1024 * 1024, false).2,
            "Mittel (1 - 128 MB)"
        );
        assert_eq!(
            size_bucket(500 * 1024 * 1024, false).2,
            "Groß (128 MB - 1 GB)"
        );
        assert_eq!(
            size_bucket(2 * 1024 * 1024 * 1024, false).2,
            "Sehr groß (1 - 4 GB)"
        );
        assert_eq!(
            size_bucket(5 * 1024 * 1024 * 1024, false).2,
            "Riesig (> 4 GB)"
        );
    }

    #[test]
    fn build_groups_orders_modified_desc_and_handles_collapse() {
        let today = (2026, 4, 15);
        let items = vec![
            item("old.zip", false, 100, 1, "ZIP"),
            item("today.txt", false, 10, 3, "Text"),
            item("yest.png", false, 20, 2, "PNG"),
            item("unknown.bin", false, 30, 0, "BIN"),
        ];
        let map = |ts: u64| match ts {
            3 => Some((2026, 4, 15)),
            2 => Some((2026, 4, 14)),
            1 => Some((2020, 1, 1)),
            _ => None,
        };
        let groups = build_groups(GroupBy::Modified, false, today, &items, map);
        let labels: Vec<&str> = groups.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(
            labels,
            vec!["Heute", "Gestern", "Vor langer Zeit", "Nicht angegeben"]
        );

        let groups_asc = build_groups(GroupBy::Modified, true, today, &items, map);
        let labels_asc: Vec<&str> = groups_asc.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(
            labels_asc,
            vec!["Vor langer Zeit", "Gestern", "Heute", "Nicht angegeben"]
        );

        let mut collapsed = HashSet::new();
        collapsed.insert("date:yesterday".to_string());
        let layout = GroupedDetailsLayout::build(&groups, &collapsed, 28);
        assert_eq!(layout.headers.len(), 4);
        assert_eq!(layout.rows.len(), 3);
        assert_eq!(layout.header_at(DETAILS_GROUPS_TOP).unwrap().label, "Heute");
        assert_eq!(
            layout.row_at(DETAILS_GROUPS_TOP + GROUP_HEADER_H + 5, 28),
            Some(1)
        );
        assert!(layout.y_of_item(2).is_none());
        assert_eq!(layout.visible_items(), vec![1, 0, 3]);
    }

    #[test]
    fn group_submenu_ungrouped_and_grouped_match_stock() {
        fn entry_label(e: &crate::flyout_menu::MenuEntry) -> &str {
            match e {
                crate::flyout_menu::MenuEntry::Item { label, .. } => label.as_str(),
                crate::flyout_menu::MenuEntry::Separator => "---",
            }
        }
        let expected_8 = [
            "Name",
            "Änderungsdatum",
            "Typ",
            "Größe",
            "Erstelldatum",
            "Autoren",
            "Markierungen",
            "Titel",
        ];

        // Ungrouped: exactly 8 items, NO (Keine), none checked.
        let ungrouped = group_submenu_entries(GroupBy::None, 500);
        let ungrouped_labels: Vec<&str> = ungrouped.iter().map(entry_label).collect();
        assert_eq!(ungrouped_labels, expected_8);
        assert!(ungrouped.iter().all(|e| !e.is_checked()));

        // Grouped: 9 items, active item has radio dot, (Keine) is last with NO radio dot.
        let grouped = group_submenu_entries(GroupBy::Modified, 500);
        let grouped_labels: Vec<&str> = grouped.iter().map(entry_label).collect();
        assert_eq!(grouped_labels[..8], expected_8);
        assert_eq!(grouped_labels[8], "(Keine)");
        assert_eq!(grouped.len(), 9);
        assert!(grouped[1].is_checked());
        assert!(!grouped[8].is_checked());
        for (idx, entry) in grouped.iter().enumerate() {
            assert_eq!(entry.is_checked(), idx == 1);
        }

        // Round-trip all 9 IDs.
        assert_eq!(group_by_from_submenu_id(500, 500), Some(GroupBy::Name));
        assert_eq!(group_by_from_submenu_id(500, 501), Some(GroupBy::Modified));
        assert_eq!(group_by_from_submenu_id(500, 502), Some(GroupBy::Type));
        assert_eq!(group_by_from_submenu_id(500, 503), Some(GroupBy::Size));
        assert_eq!(group_by_from_submenu_id(500, 504), Some(GroupBy::Created));
        assert_eq!(group_by_from_submenu_id(500, 505), Some(GroupBy::Authors));
        assert_eq!(group_by_from_submenu_id(500, 506), Some(GroupBy::Tags));
        assert_eq!(group_by_from_submenu_id(500, 507), Some(GroupBy::Title));
        assert_eq!(group_by_from_submenu_id(500, 508), Some(GroupBy::None));
        assert_eq!(group_by_from_submenu_id(500, 509), None);
    }

    #[test]
    fn build_groups_created_uses_created_timestamps_and_unspecified_fallback() {
        let today = (2026, 4, 15);
        let mut items = vec![
            item("a.txt", false, 1, 1, "Text"),
            item("b.txt", false, 1, 3, "Text"),
            item("c.txt", false, 1, 2, "Text"),
        ];
        // Make `created` intentionally differ from `modified`.
        items[0].created = 3; // Heute
        items[1].created = 0; // Nicht angegeben
        items[2].created = 2; // Gestern
        let map = |ts: u64| match ts {
            3 => Some((2026, 4, 15)),
            2 => Some((2026, 4, 14)),
            1 => Some((2020, 1, 1)),
            _ => None,
        };
        assert!(!GroupBy::Created.default_ascending());
        let desc = build_groups(GroupBy::Created, false, today, &items, map);
        let labels_desc: Vec<&str> = desc.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(labels_desc, vec!["Heute", "Gestern", "Nicht angegeben"]);
        assert_eq!(desc[0].indices, vec![0]);
        assert_eq!(desc[1].indices, vec![2]);
        assert_eq!(desc[2].indices, vec![1]);

        let asc = build_groups(GroupBy::Created, true, today, &items, map);
        let labels_asc: Vec<&str> = asc.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(labels_asc, vec!["Gestern", "Heute", "Nicht angegeben"]);
    }

    #[test]
    fn build_groups_text_properties_bucket_case_insensitively_with_unspecified_last() {
        let make = |name: &str, is_dir: bool, prop: &str| GroupItem {
            name: name.into(),
            is_dir,
            size: 0,
            modified: 0,
            created: 0,
            type_name: String::new(),
            prop_text: prop.into(),
        };
        let items = vec![
            make("z.docx", false, "Zora"),
            make("dir", true, ""),
            make("a1.docx", false, "Alice"),
            make("empty.txt", false, "   "),
            make("a2.docx", false, "alice"),
            make("m.docx", false, "Max"),
        ];
        for g in [GroupBy::Authors, GroupBy::Tags, GroupBy::Title] {
            assert!(g.default_ascending());
            assert!(g.property_key().is_some());
            let asc = build_groups(g, true, (2026, 4, 15), &items, |_| None);
            let labels_asc: Vec<&str> = asc.iter().map(|s| s.label.as_str()).collect();
            assert_eq!(labels_asc, vec!["Alice", "Max", "Zora", "Nicht angegeben"]);
            assert_eq!(asc[0].indices, vec![2, 4]);
            assert_eq!(asc[3].indices, vec![1, 3]);

            let desc = build_groups(g, false, (2026, 4, 15), &items, |_| None);
            let labels_desc: Vec<&str> = desc.iter().map(|s| s.label.as_str()).collect();
            assert_eq!(labels_desc, vec!["Zora", "Max", "Alice", "Nicht angegeben"]);
            assert_eq!(desc[3].indices, vec![1, 3]);
        }
    }

    #[test]
    fn group_by_serde_round_trips_all_variants() {
        let all = [
            GroupBy::None,
            GroupBy::Modified,
            GroupBy::Name,
            GroupBy::Type,
            GroupBy::Size,
            GroupBy::Created,
            GroupBy::Authors,
            GroupBy::Tags,
            GroupBy::Title,
            GroupBy::Folder,
        ];
        for variant in all {
            let json = serde_json::to_string(&variant).unwrap();
            let decoded: GroupBy = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, variant);
        }
        // Backwards compatibility with existing settings.json values.
        assert_eq!(
            serde_json::from_str::<GroupBy>("\"Modified\"").unwrap(),
            GroupBy::Modified
        );
        assert_eq!(
            serde_json::from_str::<GroupBy>("\"None\"").unwrap(),
            GroupBy::None
        );
    }

    #[test]
    fn collapse_helpers_and_header_index_at_update_layout() {
        let sections = vec![
            GroupSection {
                key: "date:today".into(),
                label: "Heute".into(),
                subtitle: None,
                indices: vec![0, 1],
            },
            GroupSection {
                key: "date:earlier_week".into(),
                label: "Anfang der Woche".into(),
                subtitle: None,
                indices: vec![2, 3, 4],
            },
            GroupSection {
                key: "date:last_week".into(),
                label: "Letzte Woche".into(),
                subtitle: None,
                indices: vec![5],
            },
        ];
        let mut collapsed = HashSet::new();
        let layout = GroupedDetailsLayout::build(&sections, &collapsed, 28);
        assert_eq!(layout.header_index_at(DETAILS_GROUPS_TOP), Some(0));
        assert_eq!(
            layout.header_index_at(DETAILS_GROUPS_TOP + GROUP_HEADER_H + 28 * 2),
            Some(1)
        );
        assert_eq!(
            layout.header_index_at(DETAILS_GROUPS_TOP + GROUP_HEADER_H + 5),
            None
        );
        assert_eq!(layout.visible_items(), vec![0, 1, 2, 3, 4, 5]);

        // Collapse one group.
        assert!(set_collapsed(&mut collapsed, "date:earlier_week", true));
        assert!(!set_collapsed(&mut collapsed, "date:earlier_week", true));
        let layout = GroupedDetailsLayout::build(&sections, &collapsed, 28);
        assert!(!layout.headers[0].collapsed);
        assert!(layout.headers[1].collapsed);
        assert!(!layout.headers[2].collapsed);
        assert_eq!(layout.headers[1].items, vec![2, 3, 4]);
        assert_eq!(layout.visible_items(), vec![0, 1, 5]);

        // Collapse all groups.
        assert!(collapse_all(
            &mut collapsed,
            sections.iter().map(|s| s.key.as_str())
        ));
        assert!(!collapse_all(
            &mut collapsed,
            sections.iter().map(|s| s.key.as_str())
        ));
        let layout = GroupedDetailsLayout::build(&sections, &collapsed, 28);
        assert!(layout.headers.iter().all(|h| h.collapsed));
        assert!(layout.rows.is_empty());
        let pitch = GROUP_HEADER_H + COLLAPSED_GROUP_GAP;
        assert_eq!(pitch, 30);
        assert_eq!(layout.headers[0].y, DETAILS_GROUPS_TOP);
        assert_eq!(layout.headers[1].y, DETAILS_GROUPS_TOP + pitch);
        assert_eq!(layout.headers[2].y, DETAILS_GROUPS_TOP + 2 * pitch);
        assert_eq!(layout.total_h, DETAILS_GROUPS_TOP + 3 * pitch);
        assert_eq!(layout.header_index_at(DETAILS_GROUPS_TOP), Some(0));
        assert_eq!(
            layout.header_index_at(DETAILS_GROUPS_TOP + GROUP_HEADER_H),
            None
        );
        assert_eq!(layout.header_index_at(DETAILS_GROUPS_TOP + pitch), Some(1));
        assert_eq!(
            layout.header_index_at(DETAILS_GROUPS_TOP + 2 * pitch),
            Some(2)
        );

        // Expand one group back.
        assert!(set_collapsed(&mut collapsed, "date:today", false));
        let layout = GroupedDetailsLayout::build(&sections, &collapsed, 28);
        assert!(!layout.headers[0].collapsed);
        assert!(layout.headers[1].collapsed);
        assert!(layout.headers[2].collapsed);
        assert_eq!(layout.visible_items(), vec![0, 1]);

        // Expand all groups.
        assert!(expand_all(&mut collapsed));
        assert!(!expand_all(&mut collapsed));
        let layout = GroupedDetailsLayout::build(&sections, &collapsed, 28);
        assert!(layout.headers.iter().all(|h| !h.collapsed));
        assert_eq!(layout.visible_items(), vec![0, 1, 2, 3, 4, 5]);
    }
}
