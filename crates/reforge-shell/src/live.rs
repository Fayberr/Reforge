//! Reconcile a folder snapshot with the order already on screen. Small updates preserve row
//! order in the 2026-12-25 captures. An addition burst of five or more instead re-sorted.
use crate::Listing;
use std::collections::HashMap;

pub const MAX_INCREMENTAL: usize = 4;

/// Tracks whether an overlapped directory watch has pending I/O so `Drop` never waits forever
/// in `GetOverlappedResult(..., true)` after a failed arm or re-arm.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WatchArm {
    armed: bool,
}

impl WatchArm {
    pub const fn new() -> Self {
        Self { armed: false }
    }

    pub const fn is_armed(self) -> bool {
        self.armed
    }

    /// Record whether `ReadDirectoryChangesW` succeeded in starting an overlapped read.
    pub fn record_arm(&mut self, started: bool) {
        self.armed = started;
    }

    /// Mark the armed read complete after `WAIT_OBJECT_0` and nonblocking `GetOverlappedResult`.
    pub fn on_completed(&mut self) {
        self.armed = false;
    }

    /// Whether `Drop` should call `CancelIoEx`.
    pub const fn should_cancel_on_drop(self) -> bool {
        self.armed
    }

    /// Whether `Drop` should block in `GetOverlappedResult(..., true)` after `CancelIoEx`.
    /// When `CancelIoEx` returns `ERROR_NOT_FOUND` (1168), no I/O is pending.
    pub fn should_wait_on_drop(&mut self, cancel_error_not_found: bool) -> bool {
        let wait = self.armed && !cancel_error_not_found;
        self.armed = false;
        wait
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Added(String),
    Removed(String),
    Modified(String),
    Renamed(String, String),
}

pub struct Update {
    pub listing: Listing,
    /// Where each old row ended up, including renames. A removed row has no destination.
    pub old_rows: Vec<Option<usize>>,
    pub structural_changes: usize,
}

/// Follow identities through the event stream, then use the fresh snapshot for membership and
/// metadata. A name reused after a move or delete belongs to a different item.
pub fn reconcile(current: &Listing, fresh: &Listing, changes: &[Change]) -> Update {
    let mut order: Vec<_> = (0..current.len()).map(|i| Some(current.name(i))).collect();
    let mut slots: HashMap<_, _> = order
        .iter()
        .enumerate()
        .map(|(i, name)| (name.clone().unwrap(), i))
        .collect();
    for change in changes {
        match change {
            Change::Added(name) if !slots.contains_key(name) => {
                slots.insert(name.clone(), order.len());
                order.push(Some(name.clone()));
            }
            Change::Removed(name) => {
                if let Some(i) = slots.remove(name) {
                    order[i] = None;
                }
            }
            Change::Renamed(from, to) => {
                if let Some(i) = slots.remove(from) {
                    if let Some(replaced) = slots.insert(to.clone(), i) {
                        order[replaced] = None;
                    }
                    order[i] = Some(to.clone());
                } else if !slots.contains_key(to) {
                    slots.insert(to.clone(), order.len());
                    order.push(Some(to.clone()));
                }
            }
            Change::Added(_) | Change::Modified(_) => {}
        }
    }

    let mut fresh_rows: HashMap<_, _> = (0..fresh.len()).map(|i| (fresh.name(i), i)).collect();
    let mut old_rows = vec![None; current.len()];
    let mut listing = Listing::default();
    let mut structural_changes = 0;
    for (i, name) in order.into_iter().enumerate() {
        let row = name.as_ref().and_then(|n| fresh_rows.remove(n));
        if i < current.len() {
            if row.is_none() || name.as_deref() != Some(&current.name(i)) {
                structural_changes += 1;
            }
            old_rows[i] = row.map(|_| listing.len());
        } else if row.is_some() {
            structural_changes += 1;
        }
        if let Some(row) = row {
            append(&mut listing, fresh, row);
        }
    }
    // Entries that appeared during enumeration can be ahead of the watcher's read. Creation
    // time orders those when available; the snapshot order breaks ties.
    let mut unseen: Vec<_> = fresh_rows.into_values().collect();
    unseen.sort_unstable_by_key(|&i| (fresh.entry(i).created, i));
    structural_changes += unseen.len();
    for i in unseen {
        append(&mut listing, fresh, i);
    }
    Update {
        listing,
        old_rows,
        structural_changes,
    }
}

fn append(dst: &mut Listing, src: &Listing, i: usize) {
    let e = src.entry(i);
    dst.push_with_times(
        src.name_utf16(i),
        e.attrs,
        e.size,
        e.modified,
        e.created,
        e.accessed,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(names: &[&str]) -> Listing {
        let mut l = Listing::default();
        for n in names {
            let w: Vec<u16> = n.encode_utf16().collect();
            l.push(&w, 0, 1, 1);
        }
        l
    }

    fn names(l: &Listing) -> Vec<String> {
        (0..l.len()).map(|i| l.name(i)).collect()
    }

    #[test]
    fn new_items_go_to_the_end_in_event_order() {
        let cur = list(&["a", "c", "z"]);
        let fresh = list(&["a", "aa", "b", "c", "z"]);
        let update = reconcile(
            &cur,
            &fresh,
            &[Change::Added("b".into()), Change::Added("aa".into())],
        );
        assert_eq!(names(&update.listing), ["a", "c", "z", "b", "aa"]);
        assert_eq!(update.old_rows, [Some(0), Some(1), Some(2)]);
        assert_eq!(update.structural_changes, 2);
    }

    #[test]
    fn the_first_items_added_to_an_empty_folder_follow_event_order() {
        let update = reconcile(
            &Listing::default(),
            &list(&["a", "z"]),
            &[Change::Added("z".into()), Change::Added("a".into())],
        );
        assert_eq!(names(&update.listing), ["z", "a"]);
    }

    #[test]
    fn renames_follow_the_same_item_through_multiple_names() {
        let update = reconcile(
            &list(&["Öl", "b", "c"]),
            &list(&["b", "c", "ÖL", "Öl"]),
            &[
                Change::Renamed("Öl".into(), "intermediate".into()),
                Change::Renamed("intermediate".into(), "ÖL".into()),
                Change::Added("Öl".into()),
            ],
        );
        assert_eq!(names(&update.listing), ["ÖL", "b", "c", "Öl"]);
        assert_eq!(update.old_rows, [Some(0), Some(1), Some(2)]);
        assert_eq!(update.structural_changes, 2);
    }

    #[test]
    fn a_recreated_name_has_a_new_row() {
        let update = reconcile(
            &list(&["a", "b", "c"]),
            &list(&["a", "c"]),
            &[
                Change::Removed("a".into()),
                Change::Removed("b".into()),
                Change::Added("a".into()),
            ],
        );
        assert_eq!(names(&update.listing), ["c", "a"]);
        assert_eq!(update.old_rows, [None, None, Some(0)]);
        assert_eq!(update.structural_changes, 3);
    }

    #[test]
    fn metadata_writes_do_not_count_towards_a_resort() {
        let old = list(&["a"]);
        let mut fresh = Listing::default();
        fresh.push(&[b'a' as u16], 0, 50_000, 10);
        let update = reconcile(&old, &fresh, &[Change::Modified("a".into())]);
        assert_eq!(update.structural_changes, 0);
        assert_eq!(update.listing.entry(0).size, 50_000);
        assert_eq!(update.listing.entry(0).modified, 10);
    }

    #[test]
    fn a_burst_crosses_the_threshold_by_visible_items() {
        let changes: Vec<_> = ["a", "b", "c", "d", "e", "hidden"]
            .map(|n| Change::Added(n.into()))
            .into();
        let old = list(&["z"]);
        let small = reconcile(&old, &list(&["a", "b", "c", "d", "z"]), &changes);
        let large = reconcile(&old, &list(&["a", "b", "c", "d", "e", "z"]), &changes);
        assert_eq!(small.structural_changes, MAX_INCREMENTAL);
        assert_eq!(large.structural_changes, MAX_INCREMENTAL + 1);
    }

    #[test]
    fn watch_arm_failed_rearm_prevents_blocking_drop() {
        let mut arm = WatchArm::new();
        assert!(!arm.is_armed());
        assert!(!arm.should_cancel_on_drop());
        assert!(!arm.should_wait_on_drop(false));

        // Initial arm succeeds, completion clears it, failed re-arm keeps it unarmed.
        arm.record_arm(true);
        assert!(arm.is_armed());
        arm.on_completed();
        assert!(!arm.is_armed());
        arm.record_arm(false);
        assert!(!arm.is_armed());
        assert!(!arm.should_cancel_on_drop());
        assert!(!arm.should_wait_on_drop(false));
    }

    #[test]
    fn watch_arm_initial_arm_failure_prevents_blocking_drop() {
        let mut arm = WatchArm::new();
        arm.record_arm(false);
        assert!(!arm.is_armed());
        assert!(!arm.should_cancel_on_drop());
    }

    #[test]
    fn watch_arm_drop_waits_only_when_armed_and_cancel_found_io() {
        let mut arm = WatchArm::new();
        arm.record_arm(true);
        assert!(arm.should_cancel_on_drop());
        // ERROR_NOT_FOUND (1168) means no pending I/O remains.
        assert!(!arm.should_wait_on_drop(true));
        assert!(!arm.is_armed());

        arm.record_arm(true);
        assert!(arm.should_cancel_on_drop());
        assert!(arm.should_wait_on_drop(false));
        assert!(!arm.is_armed());
    }
}
