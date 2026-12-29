//! Folder reading, natural sorting and Windows-formatted names, dates, sizes and icons.
//!
//! Everything platform specific is behind `cfg(windows)`. The data types are portable so the
//! rest of the workspace still type-checks and tests on a Linux host.
//!
//! Measured in docs/EXPERIMENTS.md (experiment 3): a bulk read plus a parallel natural sort of a
//! folder with 100,020 entries takes 81 ms and gives exactly the order the shell gives.

/// One file or folder. The name lives in the listing's arena.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    off: u32,
    len: u32,
    /// Win32 file attributes (`FILE_ATTRIBUTE_*`).
    pub attrs: u32,
    pub size: u64,
    /// Last write time as a Windows FILETIME (100 ns ticks since 1601, UTC).
    pub modified: u64,
    /// Creation time as a Windows FILETIME (100 ns ticks since 1601, UTC).
    pub created: u64,
    /// Last access time as a Windows FILETIME (100 ns ticks since 1601, UTC).
    pub accessed: u64,
}

pub const ATTR_READONLY: u32 = 0x1;
pub const ATTR_HIDDEN: u32 = 0x2;
pub const ATTR_SYSTEM: u32 = 0x4;
pub const ATTR_DIRECTORY: u32 = 0x10;
pub const ATTR_REPARSE_POINT: u32 = 0x400;

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.attrs & ATTR_DIRECTORY != 0
    }
    pub fn is_hidden(&self) -> bool {
        self.attrs & ATTR_HIDDEN != 0
    }
    pub fn is_system(&self) -> bool {
        self.attrs & ATTR_SYSTEM != 0
    }
    pub fn is_super_hidden(&self) -> bool {
        self.is_hidden() && self.is_system()
    }
}

/// The entries of one folder. Names are stored back to back, each followed by a NUL, so the
/// system's string comparison can read them in place without copying.
#[derive(Default, Clone)]
pub struct Listing {
    arena: Vec<u16>,
    entries: Vec<Entry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Modified,
    /// By localized shell type name (or extension fallback), then ascending name.
    Type,
    Size,
    Created,
    Accessed,
    Attributes,
    Extension,
}

impl SortKey {
    /// Default sort direction when clicking a new column header, matching Explorer:
    /// date and size columns start descending (newest / largest first), others ascending.
    pub const fn default_ascending(self) -> bool {
        !matches!(
            self,
            SortKey::Modified | SortKey::Created | SortKey::Accessed | SortKey::Size
        )
    }
}

impl Listing {
    pub fn push(&mut self, name: &[u16], attrs: u32, size: u64, modified: u64) {
        self.push_with_times(name, attrs, size, modified, 0, 0);
    }

    pub fn push_with_times(
        &mut self,
        name: &[u16],
        attrs: u32,
        size: u64,
        modified: u64,
        created: u64,
        accessed: u64,
    ) {
        let off = self.arena.len() as u32;
        self.arena.extend_from_slice(name);
        self.arena.push(0);
        self.entries.push(Entry {
            off,
            len: name.len() as u32,
            attrs,
            size,
            modified,
            created,
            accessed,
        });
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entry(&self, i: usize) -> &Entry {
        &self.entries[i]
    }

    pub fn name_utf16(&self, i: usize) -> &[u16] {
        let e = &self.entries[i];
        &self.arena[e.off as usize..(e.off + e.len) as usize]
    }

    pub fn name(&self, i: usize) -> String {
        String::from_utf16_lossy(self.name_utf16(i))
    }

    /// Put the entries in the order of their tags, for a folder that has an order of its own (the
    /// Desktop namespace lists its system places first).
    pub fn order_by_tags(&mut self, tags: &mut [u32], ascending: bool) {
        let mut order: Vec<usize> = (0..self.entries.len().min(tags.len())).collect();
        order.sort_by_key(|&i| tags[i]);
        if !ascending {
            order.reverse();
        }
        let (entries, old) = (self.entries.clone(), tags.to_vec());
        for (to, &from) in order.iter().enumerate() {
            self.entries[to] = entries[from];
            tags[to] = old[from];
        }
    }

    /// Sort with folders first, like Explorer. Names use the natural-number comparison the
    /// system uses (`StrCmpLogicalW`). Runs on all cores; the result is the same as on one.
    #[cfg(windows)]
    pub fn sort(&mut self, key: SortKey, ascending: bool) {
        let mut empty_tags: Vec<u32> = Vec::new();
        self.sort_impl(key, ascending, &mut empty_tags, None, false);
    }

    /// Like `sort`, keeping a parallel per-entry tag slice in sync and optionally sorting
    /// `SortKey::Type` by `labels[tag]` (used for localized type names and search locations).
    #[cfg(windows)]
    pub fn sort_with_tags(
        &mut self,
        key: SortKey,
        ascending: bool,
        tags: &mut [u32],
        labels: Option<&[String]>,
    ) {
        self.sort_impl(key, ascending, tags, labels, false);
    }

    /// Search results have a distinct folder and tie order for newest first.
    #[cfg(windows)]
    pub fn sort_search(
        &mut self,
        key: SortKey,
        ascending: bool,
        tags: &mut [u32],
        labels: Option<&[String]>,
    ) {
        self.sort_impl(key, ascending, tags, labels, true);
    }

    #[cfg(windows)]
    fn sort_impl(
        &mut self,
        key: SortKey,
        ascending: bool,
        tags: &mut [u32],
        labels: Option<&[String]>,
        search: bool,
    ) {
        use rayon::prelude::*;
        let arena = &self.arena;
        let labels_w: Option<Vec<Vec<u16>>> = matches!(key, SortKey::Name | SortKey::Type)
            .then_some(())
            .and_then(|()| {
                labels.map(|ls| {
                    ls.iter()
                        .map(|s| s.encode_utf16().chain(std::iter::once(0)).collect())
                        .collect()
                })
            });
        let name_cmp = |a: &Entry, b: &Entry| -> std::cmp::Ordering {
            // SAFETY: both pointers point at NUL-terminated names inside `arena`, which outlives the call.
            let r = unsafe {
                windows::Win32::UI::Shell::StrCmpLogicalW(
                    windows::core::PCWSTR(arena.as_ptr().add(a.off as usize)),
                    windows::core::PCWSTR(arena.as_ptr().add(b.off as usize)),
                )
            };
            r.cmp(&0)
        };
        let logical_cmp = |a: &[u16], b: &[u16]| -> std::cmp::Ordering {
            // SAFETY: callers always pass NUL-terminated UTF-16 slices that outlive the call.
            let r = unsafe {
                windows::Win32::UI::Shell::StrCmpLogicalW(
                    windows::core::PCWSTR(a.as_ptr()),
                    windows::core::PCWSTR(b.as_ptr()),
                )
            };
            r.cmp(&0)
        };
        let ext_slice = |e: &Entry| -> &[u16] {
            if e.is_dir() {
                return &[0];
            }
            let start = e.off as usize;
            let end = start + e.len as usize;
            let n = &arena[start..end];
            match n.iter().rposition(|&c| c == b'.' as u16) {
                // Include the trailing NUL terminator stored right after the name in `arena`.
                Some(i) => &arena[start + i + 1..=end],
                None => &[0],
            }
        };
        let label_slice = |t: u32| -> &[u16] {
            labels_w
                .as_ref()
                .and_then(|ls| ls.get(t as usize))
                .map_or(&[0], Vec::as_slice)
        };
        let cmp_pair = |a: &Entry, at: u32, b: &Entry, bt: u32| -> std::cmp::Ordering {
            if search && key == SortKey::Modified && !ascending {
                return search_newest(a, b, || name_cmp(a, b));
            }
            let label_cmp = |ta: u32, tb: u32| logical_cmp(label_slice(ta), label_slice(tb));
            let ext_cmp = |ea: &Entry, eb: &Entry| logical_cmp(ext_slice(ea), ext_slice(eb));
            let has_labels = labels_w.is_some();
            compare_entries(
                key, ascending, a, at, b, bt, has_labels, name_cmp, ext_cmp, label_cmp,
            )
        };
        if tags.len() == self.entries.len() {
            let mut paired: Vec<(Entry, u32)> = self
                .entries
                .iter()
                .copied()
                .zip(tags.iter().copied())
                .collect();
            paired.par_sort_by(|(a, at), (b, bt)| cmp_pair(a, *at, b, *bt));
            for (i, (e, t)) in paired.into_iter().enumerate() {
                self.entries[i] = e;
                tags[i] = t;
            }
        } else {
            self.entries.par_sort_by(|a, b| cmp_pair(a, 0, b, 0));
        }
    }
}

/// Stock search puts folders first and naturally sorts equal timestamps A to Z,
/// even though the primary date order is descending (build 26300).
#[cfg(any(test, windows))]
fn search_newest(
    a: &Entry,
    b: &Entry,
    names: impl FnOnce() -> std::cmp::Ordering,
) -> std::cmp::Ordering {
    b.is_dir()
        .cmp(&a.is_dir())
        .then_with(|| b.modified.cmp(&a.modified))
        .then_with(names)
}

/// Shared comparison rules matching Explorer (measured on build 26300.10251, 2026-12-20 and
/// 2026-12-25): the ascending order is folders first, then the key, then the name A to Z. A
/// descending sort reverses folders and key, so folders come last, but items with an equal key
/// stay in A to Z order (Modified, Size and the other date and number columns). Times compare
/// to the whole second: stock lists three files that differ by milliseconds by name. The Type
/// column keeps folders on top in both directions and runs ties Z to A when descending.
#[allow(clippy::too_many_arguments)]
pub fn compare_entries(
    key: SortKey,
    ascending: bool,
    a: &Entry,
    at: u32,
    b: &Entry,
    bt: u32,
    has_labels: bool,
    name_cmp: impl Fn(&Entry, &Entry) -> std::cmp::Ordering,
    ext_cmp: impl Fn(&Entry, &Entry) -> std::cmp::Ordering,
    label_cmp: impl Fn(u32, u32) -> std::cmp::Ordering,
) -> std::cmp::Ordering {
    let folders_first = b.is_dir().cmp(&a.is_dir());
    let primary = match key {
        SortKey::Name => {
            if has_labels {
                label_cmp(at, bt)
            } else {
                name_cmp(a, b)
            }
        }
        SortKey::Modified => (a.modified / TICKS_PER_SECOND).cmp(&(b.modified / TICKS_PER_SECOND)),
        SortKey::Size => a.size.cmp(&b.size),
        SortKey::Created => (a.created / TICKS_PER_SECOND).cmp(&(b.created / TICKS_PER_SECOND)),
        SortKey::Accessed => (a.accessed / TICKS_PER_SECOND).cmp(&(b.accessed / TICKS_PER_SECOND)),
        SortKey::Attributes => (a.attrs & 0x37).cmp(&(b.attrs & 0x37)),
        SortKey::Extension => ext_cmp(a, b),
        SortKey::Type => {
            if has_labels {
                label_cmp(at, bt)
            } else {
                ext_cmp(a, b)
            }
        }
    };
    let rest = if key == SortKey::Name {
        primary
    } else {
        primary.then_with(|| name_cmp(a, b))
    };
    if key == SortKey::Type {
        return folders_first.then(if ascending { rest } else { rest.reverse() });
    }
    if matches!(
        key,
        SortKey::Modified | SortKey::Size | SortKey::Created | SortKey::Accessed
    ) {
        let by_key = folders_first.then(primary);
        let by_key = if ascending { by_key } else { by_key.reverse() };
        return by_key.then_with(|| name_cmp(a, b));
    }
    let ascending_order = folders_first.then(rest);
    if ascending {
        ascending_order
    } else {
        ascending_order.reverse()
    }
}

/// FILETIME ticks (100 ns) per second: stock compares file times at this resolution.
const TICKS_PER_SECOND: u64 = 10_000_000;

#[cfg(windows)]
mod drives;
#[cfg(windows)]
mod icon_service;
#[cfg(windows)]
mod nav_items;
#[cfg(windows)]
mod prop_service;
#[cfg(windows)]
pub mod thumbnails;
#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use drives::*;
#[cfg(windows)]
pub use icon_service::IconService;
#[cfg(windows)]
pub use nav_items::*;
#[cfg(windows)]
pub use win::*;

mod names;
pub use names::unique_name;
#[cfg(windows)]
pub mod compress_more;
#[cfg(windows)]
pub mod context_menu;
pub mod namespace_path;
#[cfg(windows)]
pub mod ops;

pub mod live;
#[cfg(windows)]
pub mod watch;

/// Which properties Tiles and Content rows show, per kind of item.
pub mod content_spec;
/// Portable drag decisions shared by the shell bridge and its host tests.
pub mod drag_policy;
#[cfg(windows)]
pub mod search;
#[cfg(any(windows, test))]
mod search_content;
pub mod search_query;
/// Portable bounded persistent disk cache for decoded thumbnails.
pub mod thumb_disk_cache;
/// Portable queue, notification-batching and jumbo-icon helpers for thumbnails and icons.
pub mod thumb_policy;
/// Undo journal for file operations (Ctrl+Z); the rules are portable, running an undo needs Windows.
pub mod undo;
/// Listing a .zip file's entries without decompressing.
pub mod zip_list;

#[cfg(test)]
mod sort_tests {
    use super::*;

    fn push_str(listing: &mut Listing, name: &str, attrs: u32, size: u64, modified: u64) {
        let w: Vec<u16> = name.encode_utf16().collect();
        listing.push(&w, attrs, size, modified);
    }

    #[test]
    fn search_newest_keeps_directories_first_and_ties_ascending() {
        let mut list = Listing::default();
        for (name, attrs, modified) in [
            ("older", 0, 10),
            ("z", 0, 12),
            ("folder", ATTR_DIRECTORY, 11),
            ("b", 0, 12),
        ] {
            push_str(&mut list, name, attrs, 0, modified);
        }
        let mut ids = [0, 1, 2, 3];
        ids.sort_by(|&a, &b| {
            search_newest(list.entry(a), list.entry(b), || {
                list.name(a).cmp(&list.name(b))
            })
        });
        assert_eq!(ids, [2, 3, 1, 0]);
    }

    fn sort_host(
        listing: &mut Listing,
        key: SortKey,
        ascending: bool,
        tags: &mut [u32],
        labels: Option<&[String]>,
    ) {
        let arena = &listing.arena;
        let name_str = |e: &Entry| {
            String::from_utf16_lossy(&arena[e.off as usize..(e.off + e.len) as usize])
                .to_lowercase()
        };
        let ext_str = |e: &Entry| {
            if e.is_dir() {
                return String::new();
            }
            let n = String::from_utf16_lossy(&arena[e.off as usize..(e.off + e.len) as usize]);
            n.rsplit_once('.')
                .map(|(_, ext)| ext.to_lowercase())
                .unwrap_or_default()
        };
        let mut paired: Vec<(Entry, u32)> = listing
            .entries
            .iter()
            .copied()
            .zip(tags.iter().copied())
            .collect();
        paired.sort_by(|(a, at), (b, bt)| {
            compare_entries(
                key,
                ascending,
                a,
                *at,
                b,
                *bt,
                labels.is_some(),
                |ea, eb| name_str(ea).cmp(&name_str(eb)),
                |ea, eb| ext_str(ea).cmp(&ext_str(eb)),
                |ta, tb| {
                    let la = labels
                        .and_then(|ls| ls.get(ta as usize))
                        .map(String::as_str)
                        .unwrap_or("")
                        .to_lowercase();
                    let lb = labels
                        .and_then(|ls| ls.get(tb as usize))
                        .map(String::as_str)
                        .unwrap_or("")
                        .to_lowercase();
                    la.cmp(&lb)
                },
            )
        });
        for (i, (e, t)) in paired.into_iter().enumerate() {
            listing.entries[i] = e;
            tags[i] = t;
        }
    }

    #[test]
    fn descending_sort_puts_folders_last_but_keeps_ties_a_to_z() {
        const SECOND: u64 = 10_000_000;
        let mut l = Listing::default();
        push_str(&mut l, "zeta_dir", ATTR_DIRECTORY, 0, 10 * SECOND);
        push_str(&mut l, "alpha_dir", ATTR_DIRECTORY, 0, 10 * SECOND);
        push_str(&mut l, "charlie.txt", 0, 100, 50 * SECOND + 3_000_000);
        push_str(&mut l, "alpha.txt", 0, 100, 50 * SECOND + 9_000_000);
        push_str(&mut l, "bravo.txt", 0, 100, 50 * SECOND);
        push_str(&mut l, "big.txt", 0, 500, 20 * SECOND);
        push_str(&mut l, "small.txt", 0, 10, 90 * SECOND);
        let mut tags: Vec<u32> = (0..l.len() as u32).collect();

        sort_host(&mut l, SortKey::Size, false, &mut tags, None);
        let names: Vec<String> = (0..l.len()).map(|i| l.name(i)).collect();
        assert_eq!(
            names,
            vec![
                "big.txt",
                "alpha.txt",
                "bravo.txt",
                "charlie.txt",
                "small.txt",
                "alpha_dir",
                "zeta_dir",
            ]
        );

        sort_host(&mut l, SortKey::Modified, false, &mut tags, None);
        let names: Vec<String> = (0..l.len()).map(|i| l.name(i)).collect();
        assert_eq!(
            names,
            vec![
                "small.txt",
                "alpha.txt",
                "bravo.txt",
                "charlie.txt",
                "big.txt",
                "alpha_dir",
                "zeta_dir",
            ]
        );

        sort_host(&mut l, SortKey::Name, false, &mut tags, None);
        let names: Vec<String> = (0..l.len()).map(|i| l.name(i)).collect();
        assert_eq!(
            names,
            vec![
                "small.txt",
                "charlie.txt",
                "bravo.txt",
                "big.txt",
                "alpha.txt",
                "zeta_dir",
                "alpha_dir",
            ]
        );

        // Ascending puts the folders first again, in name order.
        sort_host(&mut l, SortKey::Name, true, &mut tags, None);
        let names: Vec<String> = (0..l.len()).map(|i| l.name(i)).collect();
        assert_eq!(names[..2], ["alpha_dir", "zeta_dir"]);
    }

    #[test]
    fn type_sort_keeps_folders_on_top_in_both_directions() {
        let mut l = Listing::default();
        push_str(&mut l, "docs", ATTR_DIRECTORY, 0, 1);
        push_str(&mut l, "alpha.txt", 0, 1, 1);
        push_str(&mut l, "bravo.txt", 0, 1, 1);
        push_str(&mut l, "clip.mp4", 0, 1, 1);
        let types = vec![
            "Dateiordner".to_string(),
            "Textdokument".to_string(),
            "Textdokument".to_string(),
            "MP4-Datei".to_string(),
        ];
        let mut tags: Vec<u32> = (0..l.len() as u32).collect();

        sort_host(&mut l, SortKey::Type, true, &mut tags, Some(&types));
        let names: Vec<String> = (0..l.len()).map(|i| l.name(i)).collect();
        assert_eq!(names, vec!["docs", "clip.mp4", "alpha.txt", "bravo.txt"]);

        // Measured on stock: the folder stays first, the rest is reversed including the ties.
        sort_host(&mut l, SortKey::Type, false, &mut tags, Some(&types));
        let names: Vec<String> = (0..l.len()).map(|i| l.name(i)).collect();
        assert_eq!(names, vec!["docs", "bravo.txt", "alpha.txt", "clip.mp4"]);
    }

    #[test]
    fn type_sort_uses_localized_type_labels_with_name_tiebreaker() {
        let mut l = Listing::default();
        // Raw extension order (.aaa < .bbb < .ccc) disagrees with localized type names.
        push_str(&mut l, "second.ccc", 0, 1, 1);
        push_str(&mut l, "first.ccc", 0, 1, 1);
        push_str(&mut l, "notes.aaa", 0, 1, 1);
        push_str(&mut l, "image.bbb", 0, 1, 1);
        let types = vec![
            "Archive File".to_string(),
            "Archive File".to_string(),
            "Text Document".to_string(),
            "Bitmap Image".to_string(),
        ];
        let mut tags: Vec<u32> = (0..l.len() as u32).collect();

        sort_host(&mut l, SortKey::Type, true, &mut tags, Some(&types));
        let names: Vec<String> = (0..l.len()).map(|i| l.name(i)).collect();
        assert_eq!(
            names,
            vec!["first.ccc", "second.ccc", "image.bbb", "notes.aaa"]
        );

        sort_host(&mut l, SortKey::Type, false, &mut tags, Some(&types));
        let names: Vec<String> = (0..l.len()).map(|i| l.name(i)).collect();
        assert_eq!(
            names,
            vec!["notes.aaa", "image.bbb", "second.ccc", "first.ccc"]
        );
    }

    #[test]
    fn default_sort_direction_matches_explorer() {
        assert!(!SortKey::Modified.default_ascending());
        assert!(!SortKey::Created.default_ascending());
        assert!(!SortKey::Accessed.default_ascending());
        assert!(!SortKey::Size.default_ascending());
        assert!(SortKey::Name.default_ascending());
        assert!(SortKey::Type.default_ascending());
        assert!(SortKey::Attributes.default_ascending());
        assert!(SortKey::Extension.default_ascending());
    }

    #[test]
    fn entry_super_hidden_requires_both_hidden_and_system() {
        let mut l = Listing::default();
        push_str(&mut l, "normal.txt", 0, 1, 0);
        push_str(&mut l, ".hidden", ATTR_HIDDEN, 1, 0);
        push_str(&mut l, "sys.dat", ATTR_SYSTEM, 1, 0);
        push_str(&mut l, "desktop.ini", ATTR_HIDDEN | ATTR_SYSTEM, 1, 0);
        push_str(
            &mut l,
            "$RECYCLE.BIN",
            ATTR_DIRECTORY | ATTR_HIDDEN | ATTR_SYSTEM,
            0,
            0,
        );

        assert!(!l.entry(0).is_hidden());
        assert!(!l.entry(0).is_system());
        assert!(!l.entry(0).is_super_hidden());

        assert!(l.entry(1).is_hidden());
        assert!(!l.entry(1).is_system());
        assert!(!l.entry(1).is_super_hidden());

        assert!(!l.entry(2).is_hidden());
        assert!(l.entry(2).is_system());
        assert!(!l.entry(2).is_super_hidden());

        assert!(l.entry(3).is_hidden());
        assert!(l.entry(3).is_system());
        assert!(l.entry(3).is_super_hidden());

        assert!(l.entry(4).is_dir());
        assert!(l.entry(4).is_super_hidden());
    }

    #[test]
    fn a_folders_own_order_follows_the_tags_both_ways() {
        let mut l = Listing::default();
        for name in ["Start", "Galerie", "a.txt"] {
            l.push(&name.encode_utf16().collect::<Vec<_>>(), 0, 0, 0);
        }
        // The listing was sorted some other way: tags say which entry each row holds.
        let mut tags = vec![2, 0, 1];
        l.order_by_tags(&mut tags, true);
        assert_eq!(tags, [0, 1, 2]);
        assert_eq!(
            [l.name(0), l.name(1), l.name(2)],
            ["Galerie", "a.txt", "Start"]
        );
        l.order_by_tags(&mut tags, false);
        assert_eq!(tags, [2, 1, 0]);
        assert_eq!(l.name(0), "Start");
    }
}
