//! Undo and redo for file operations (Ctrl+Z / Ctrl+Y), like Explorer.
//!
//! Every successful rename, move, copy, new folder and recycling delete made through `ops::FileOps`
//! is written to a journal as the information needed to reverse it. `undo_last` takes the newest
//! entry and reverses it, pushing redoable operations onto the redo stack. `redo_last` re-applies
//! the newest undone entry and pushes it back onto the undo stack without clearing the rest of
//! the redo stack. Recording a new operation clears the redo stack. The journal and its rules are
//! portable and tested on any host; running an entry needs Windows (`run`).
//!
//! What is undone, and how:
//! - rename: renamed back to the old name (redone by renaming to the new name again)
//! - move (also cut and paste, drag and drop): moved back, then renamed to the old name if the
//!   shell had to rename it on arrival ("a (2).txt") (redone by moving forward again)
//! - copy: the copies are moved to the Recycle Bin (redone by re-copying from the recorded sources
//!   when they still exist)
//! - new folder: the folder is moved to the Recycle Bin (redone by creating the folder again)
//! - delete to the Recycle Bin: restored with the Recycle Bin's own "undelete" command (not
//!   redoable automatically, to avoid accidental data loss)
//!
//! A permanent delete (Shift+Delete) has nothing to restore and is not recorded.

use std::{path::PathBuf, sync::Mutex};

/// How many operations can be undone or redone one after the other.
pub const MAX_ENTRIES: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndoAction {
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    /// `(original path, path it has now)` for every moved item.
    Move {
        pairs: Vec<(PathBuf, PathBuf)>,
    },
    Copy {
        created: Vec<PathBuf>,
        /// `(source path, created copy path)` pairs recorded when counts matched so redo can
        /// re-copy safely.
        sources: Vec<(PathBuf, PathBuf)>,
    },
    NewFolder {
        path: PathBuf,
    },
    Delete {
        /// Where the items were; empty when the shell reported a different number of items.
        originals: Vec<PathBuf>,
        /// Their place inside the Recycle Bin, as the file operation reported it.
        recycled: Vec<PathBuf>,
    },
}

impl UndoAction {
    /// What the user did, as the short name used in messages.
    pub fn label(&self) -> &'static str {
        match self {
            UndoAction::Rename { .. } => "rename",
            UndoAction::Move { .. } => "move",
            UndoAction::Copy { .. } => "copy",
            UndoAction::NewFolder { .. } => "new folder",
            UndoAction::Delete { .. } => "delete",
        }
    }

    /// Return the symmetric inverse `UndoAction` when one can be expressed directly in the same
    /// type (`Rename` and `Move`). `Copy` and `NewFolder` are re-applied forward via the redo
    /// execution path rather than represented as an inverse deletion, and `Delete` is never
    /// auto-redone to avoid accidental data loss.
    pub fn inverse(&self) -> Option<UndoAction> {
        match self {
            UndoAction::Rename { from, to }
                if move_back_target(from).is_some() && move_back_target(to).is_some() =>
            {
                Some(UndoAction::Rename {
                    from: to.clone(),
                    to: from.clone(),
                })
            }
            UndoAction::Move { pairs }
                if !pairs.is_empty()
                    && pairs.iter().all(|(orig, now)| {
                        move_back_target(orig).is_some() && move_back_target(now).is_some()
                    }) =>
            {
                Some(UndoAction::Move {
                    pairs: pairs
                        .iter()
                        .map(|(orig, now)| (now.clone(), orig.clone()))
                        .collect(),
                })
            }
            _ => None,
        }
    }

    /// Whether this operation can be safely re-applied on redo after being undone.
    pub fn can_redo(&self) -> bool {
        match self {
            UndoAction::Rename { .. } | UndoAction::Move { .. } => self.inverse().is_some(),
            UndoAction::Copy { sources, .. } => {
                !sources.is_empty()
                    && sources
                        .iter()
                        .all(|(src, dst)| src != dst && move_back_target(dst).is_some())
            }
            UndoAction::NewFolder { path } => move_back_target(path).is_some(),
            UndoAction::Delete { .. } => false,
        }
    }
}

/// Bounded undo/redo stack. Pushing a new user operation clears the redo stack.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UndoStack {
    undo: Vec<UndoAction>,
    redo: Vec<UndoAction>,
}

fn push_bounded(stack: &mut Vec<UndoAction>, action: UndoAction) {
    stack.push(action);
    let extra = stack.len().saturating_sub(MAX_ENTRIES);
    stack.drain(..extra);
}

impl UndoStack {
    pub const fn new() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    /// Record a new user operation. Clears the redo stack and caps undo at `MAX_ENTRIES`.
    pub fn push(&mut self, action: UndoAction) {
        push_bounded(&mut self.undo, action);
        self.redo.clear();
    }

    /// Push an operation back onto the undo stack after a redo WITHOUT clearing the redo stack.
    pub fn push_undo_from_redo(&mut self, action: UndoAction) {
        push_bounded(&mut self.undo, action);
    }

    /// Take the newest undoable entry.
    pub fn pop(&mut self) -> Option<UndoAction> {
        self.undo.pop()
    }

    /// Peek at the newest undoable entry without taking it.
    pub fn peek(&self) -> Option<&UndoAction> {
        self.undo.last()
    }

    pub fn len(&self) -> usize {
        self.undo.len()
    }

    pub fn is_empty(&self) -> bool {
        self.undo.is_empty()
    }

    /// Push an undone operation onto the redo stack, capped at `MAX_ENTRIES`.
    pub fn push_redo(&mut self, action: UndoAction) {
        push_bounded(&mut self.redo, action);
    }

    /// Take the newest redoable entry.
    pub fn pop_redo(&mut self) -> Option<UndoAction> {
        self.redo.pop()
    }

    /// Peek at the newest redoable entry without taking it.
    pub fn peek_redo(&self) -> Option<&UndoAction> {
        self.redo.last()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// Drop all undo and redo entries.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

static JOURNAL: Mutex<UndoStack> = Mutex::new(UndoStack::new());

fn journal() -> std::sync::MutexGuard<'static, UndoStack> {
    JOURNAL.lock().unwrap_or_else(|e| e.into_inner())
}

/// Remember an operation that just succeeded. Clears the redo stack, and the oldest undo entry
/// falls out beyond `MAX_ENTRIES`.
pub fn record(action: UndoAction) {
    journal().push(action);
}

/// Push an operation back onto the undo stack after a redo without clearing the redo stack.
pub fn push_undo_from_redo(action: UndoAction) {
    journal().push_undo_from_redo(action);
}

/// Take the newest undoable entry.
pub fn pop() -> Option<UndoAction> {
    journal().pop()
}

/// What the newest undoable operation was (`rename`, `move`, ...), without taking it.
pub fn newest_label() -> Option<&'static str> {
    journal().peek().map(UndoAction::label)
}

/// How many operations can be undone.
pub fn depth() -> usize {
    journal().len()
}

/// Push an undone operation onto the redo stack.
pub fn push_redo(action: UndoAction) {
    journal().push_redo(action);
}

/// Take the newest redoable entry.
pub fn pop_redo() -> Option<UndoAction> {
    journal().pop_redo()
}

/// Whether there is an undone operation that can be redone.
pub fn can_redo() -> bool {
    journal().can_redo()
}

/// How many operations can be redone.
pub fn redo_depth() -> usize {
    journal().redo_len()
}

/// What the newest redoable operation was (`rename`, `move`, ...), without taking it.
pub fn newest_redo_label() -> Option<&'static str> {
    journal().peek_redo().map(UndoAction::label)
}

pub fn clear() {
    journal().clear();
}

/// For a move that has to be reversed: where `now` goes back to, and the name it must get there.
/// `None` when the original path has no parent or no file name.
pub fn move_back_target(
    original: &std::path::Path,
) -> Option<(&std::path::Path, &std::ffi::OsStr)> {
    Some((original.parent()?, original.file_name()?))
}

#[cfg(windows)]
pub use run::{Undone, redo_last, redo_last_for_selftest, undo_last, undo_last_for_selftest};

#[cfg(windows)]
mod run {
    use super::*;
    use crate::ops::FileOps;
    use std::sync::atomic::AtomicBool;
    use windows::{
        Win32::Foundation::{E_ABORT, E_FAIL, HWND},
        core::{Error, Result},
    };

    /// What `undo_last` or `redo_last` did.
    pub struct Undone {
        pub what: &'static str,
        /// Items that exist again (or have their restored/re-applied name), to select after
        /// refreshing.
        pub paths: Vec<PathBuf>,
    }

    /// Reverse the newest recorded operation. `Ok(None)` when there is nothing to undo. An entry
    /// that fails is dropped, because what happened to the files is no longer known.
    pub fn undo_last(owner: HWND) -> Result<Option<Undone>> {
        undo_with(owner, false)
    }

    /// Like `undo_last` for the invisible selftests: no dialogs, and the copies and new folders
    /// that are undone are deleted for good instead of piling up in the Recycle Bin.
    pub fn undo_last_for_selftest(owner: HWND) -> Result<Option<Undone>> {
        undo_with(owner, true)
    }

    /// Re-apply the most recently undone operation. `Ok(None)` when there is nothing to redo.
    /// An entry that fails is dropped, because what happened to the files is no longer known.
    pub fn redo_last(owner: HWND) -> Result<Option<Undone>> {
        redo_with(owner, false)
    }

    /// Like `redo_last` for the invisible selftests: no dialogs.
    pub fn redo_last_for_selftest(owner: HWND) -> Result<Option<Undone>> {
        redo_with(owner, true)
    }

    fn undo_with(owner: HWND, quiet: bool) -> Result<Option<Undone>> {
        let Some(action) = pop() else {
            return Ok(None);
        };
        let what = action.label();
        let paths = reverse(owner, &action, quiet)?;
        if action.can_redo() {
            let redo_entry = match action {
                UndoAction::Rename { from, to } => UndoAction::Rename {
                    from: paths.first().cloned().unwrap_or(from),
                    to,
                },
                UndoAction::Move { pairs } if paths.len() == pairs.len() => UndoAction::Move {
                    pairs: paths
                        .iter()
                        .cloned()
                        .zip(pairs.into_iter().map(|(_, now)| now))
                        .collect(),
                },
                other => other,
            };
            push_redo(redo_entry);
        }
        Ok(Some(Undone { what, paths }))
    }

    fn redo_with(owner: HWND, quiet: bool) -> Result<Option<Undone>> {
        let Some(action) = pop_redo() else {
            return Ok(None);
        };
        let what = action.label();
        let (paths, undo_entry) = reapply(owner, &action, quiet)?;
        push_undo_from_redo(undo_entry);
        Ok(Some(Undone { what, paths }))
    }

    fn name_of(path: &std::path::Path) -> Result<String> {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| Error::from(E_FAIL))
    }

    fn reverse(owner: HWND, action: &UndoAction, quiet: bool) -> Result<Vec<PathBuf>> {
        let ops = FileOps::unrecorded(owner, quiet);
        match action {
            UndoAction::Rename { from, to } => Ok(vec![ops.rename_item(to, &name_of(from)?)?]),
            UndoAction::Move { pairs } => {
                let mut back = Vec::new();
                for (original, now) in pairs {
                    let (parent, name) =
                        move_back_target(original).ok_or_else(|| Error::from(E_FAIL))?;
                    let moved = ops
                        .move_items(std::slice::from_ref(now), parent)?
                        .into_iter()
                        .next()
                        .ok_or_else(|| Error::from(E_ABORT))?;
                    if moved.file_name() != Some(name) {
                        back.push(ops.rename_item(&moved, &name.to_string_lossy())?);
                    } else {
                        back.push(moved);
                    }
                }
                Ok(back)
            }
            UndoAction::Copy { created, .. } => {
                ops.delete_items(created, quiet)?;
                Ok(Vec::new())
            }
            UndoAction::NewFolder { path } => {
                ops.delete_items(std::slice::from_ref(path), quiet)?;
                Ok(Vec::new())
            }
            UndoAction::Delete {
                originals,
                recycled,
            } => {
                restore(owner, recycled)?;
                Ok(originals.clone())
            }
        }
    }

    fn reapply(
        owner: HWND,
        action: &UndoAction,
        quiet: bool,
    ) -> Result<(Vec<PathBuf>, UndoAction)> {
        let ops = FileOps::unrecorded(owner, quiet);
        match action {
            UndoAction::Rename { from, to } => {
                let renamed = ops.rename_item(from, &name_of(to)?)?;
                Ok((
                    vec![renamed.clone()],
                    UndoAction::Rename {
                        from: from.clone(),
                        to: renamed,
                    },
                ))
            }
            UndoAction::Move { pairs } => {
                let mut moved_paths = Vec::new();
                let mut undo_pairs = Vec::new();
                for (original, target) in pairs {
                    let (parent, name) =
                        move_back_target(target).ok_or_else(|| Error::from(E_FAIL))?;
                    let moved = ops
                        .move_items(std::slice::from_ref(original), parent)?
                        .into_iter()
                        .next()
                        .ok_or_else(|| Error::from(E_ABORT))?;
                    let final_path =
                        if moved.file_name() != Some(name) && !parent.join(name).exists() {
                            ops.rename_item(&moved, &name.to_string_lossy())?
                        } else {
                            moved
                        };
                    undo_pairs.push((original.clone(), final_path.clone()));
                    moved_paths.push(final_path);
                }
                Ok((moved_paths, UndoAction::Move { pairs: undo_pairs }))
            }
            UndoAction::Copy { sources, .. } => {
                if sources.is_empty() {
                    return Err(E_FAIL.into());
                }
                for (src, target) in sources {
                    if !src.exists() {
                        return Err(E_FAIL.into());
                    }
                    move_back_target(target).ok_or_else(|| Error::from(E_FAIL))?;
                }
                let mut created = Vec::new();
                let mut undo_sources = Vec::new();
                for (src, target) in sources {
                    let (parent, name) =
                        move_back_target(target).ok_or_else(|| Error::from(E_FAIL))?;
                    let copied = ops
                        .copy_items(std::slice::from_ref(src), parent)?
                        .into_iter()
                        .next()
                        .ok_or_else(|| Error::from(E_ABORT))?;
                    let final_path =
                        if copied.file_name() != Some(name) && !parent.join(name).exists() {
                            ops.rename_item(&copied, &name.to_string_lossy())?
                        } else {
                            copied
                        };
                    undo_sources.push((src.clone(), final_path.clone()));
                    created.push(final_path);
                }
                Ok((
                    created.clone(),
                    UndoAction::Copy {
                        created,
                        sources: undo_sources,
                    },
                ))
            }
            UndoAction::NewFolder { path } => {
                let (parent, name) = move_back_target(path).ok_or_else(|| Error::from(E_FAIL))?;
                let created = ops.create_folder_named(parent, &name.to_string_lossy())?;
                Ok((
                    vec![created.clone()],
                    UndoAction::NewFolder { path: created },
                ))
            }
            UndoAction::Delete { .. } => Err(E_FAIL.into()),
        }
    }

    /// Ask the Recycle Bin to restore exactly the items this process put there.
    fn restore(owner: HWND, recycled: &[PathBuf]) -> Result<()> {
        let cancel = AtomicBool::new(false);
        let listing = reforge_win::namespace::enumerate("shell:RecycleBinFolder", &cancel)?;
        let ids: Vec<String> = listing
            .items
            .iter()
            .filter(|item| {
                item.filesystem.as_ref().is_some_and(|p| {
                    recycled
                        .iter()
                        .any(|q| q.to_string_lossy().eq_ignore_ascii_case(p))
                })
            })
            .map(|item| item.id.clone())
            .collect();
        if ids.is_empty() {
            // Emptied or restored in the meantime.
            return Err(E_FAIL.into());
        }
        reforge_win::namespace::invoke_verb(owner, &listing.target.id, &ids, "undelete")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    // The journal is process wide: tests that use it must not run at the same time.
    static SERIAL: Mutex<()> = Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn rename(a: &str, b: &str) -> UndoAction {
        UndoAction::Rename {
            from: a.into(),
            to: b.into(),
        }
    }

    #[test]
    fn newest_entry_comes_out_first() {
        let _g = serial();
        clear();
        record(rename("a", "b"));
        record(rename("c", "d"));
        assert_eq!(depth(), 2);
        assert_eq!(pop(), Some(rename("c", "d")));
        assert_eq!(pop(), Some(rename("a", "b")));
        assert_eq!(pop(), None);
    }

    #[test]
    fn the_journal_keeps_only_the_newest_entries() {
        let _g = serial();
        clear();
        for i in 0..MAX_ENTRIES + 5 {
            record(rename(&format!("a{i}"), "x"));
        }
        assert_eq!(depth(), MAX_ENTRIES);
        // The five oldest are gone: the oldest left is number 5.
        let mut oldest = None;
        while let Some(a) = pop() {
            oldest = Some(a);
        }
        assert_eq!(oldest, Some(rename("a5", "x")));
    }

    #[test]
    fn move_back_goes_to_the_original_folder_under_the_original_name() {
        let original = Path::new("data/docs/report.txt");
        let (parent, name) = move_back_target(original).unwrap();
        assert_eq!(parent, Path::new("data/docs"));
        assert_eq!(name, std::ffi::OsStr::new("report.txt"));
        assert!(move_back_target(Path::new("")).is_none());
    }

    #[test]
    fn labels_name_what_is_undone() {
        assert_eq!(rename("a", "b").label(), "rename");
        assert_eq!(
            UndoAction::Copy {
                created: vec![],
                sources: vec![],
            }
            .label(),
            "copy"
        );
    }

    #[test]
    fn push_undo_redo_undo_roundtrip() {
        let mut stack = UndoStack::new();
        let r1 = rename("a.txt", "b.txt");
        let m1 = UndoAction::Move {
            pairs: vec![("src/x.txt".into(), "dst/x.txt".into())],
        };
        let c1 = UndoAction::Copy {
            created: vec!["dst/y.txt".into()],
            sources: vec![("src/y.txt".into(), "dst/y.txt".into())],
        };
        let f1 = UndoAction::NewFolder {
            path: "dir/New Folder".into(),
        };

        stack.push(r1.clone());
        stack.push(m1.clone());
        stack.push(c1.clone());
        stack.push(f1.clone());
        assert_eq!(stack.len(), 4);
        assert!(!stack.can_redo());
        assert_eq!(stack.redo_len(), 0);

        // Undo two operations.
        let undone1 = stack.pop().unwrap();
        assert_eq!(undone1, f1);
        stack.push_redo(undone1);
        let undone2 = stack.pop().unwrap();
        assert_eq!(undone2, c1);
        stack.push_redo(undone2);

        assert_eq!(stack.len(), 2);
        assert!(stack.can_redo());
        assert_eq!(stack.redo_len(), 2);
        assert_eq!(stack.peek_redo(), Some(&c1));

        // Redo one: remaining redo entry stays intact.
        let redone1 = stack.pop_redo().unwrap();
        assert_eq!(redone1, c1);
        stack.push_undo_from_redo(redone1);
        assert_eq!(stack.len(), 3);
        assert_eq!(stack.redo_len(), 1);
        assert_eq!(stack.peek_redo(), Some(&f1));

        // Redo the second one.
        let redone2 = stack.pop_redo().unwrap();
        assert_eq!(redone2, f1);
        stack.push_undo_from_redo(redone2);
        assert_eq!(stack.len(), 4);
        assert!(!stack.can_redo());

        // Undo again returns the same top entry.
        assert_eq!(stack.pop(), Some(f1));
        assert_eq!(stack.pop(), Some(c1));
        assert_eq!(stack.pop(), Some(m1));
        assert_eq!(stack.pop(), Some(r1));
        assert!(stack.is_empty());
    }

    #[test]
    fn new_push_clears_redo_stack() {
        let mut stack = UndoStack::new();
        stack.push(rename("a", "b"));
        let undone = stack.pop().unwrap();
        stack.push_redo(undone);
        assert!(stack.can_redo());
        assert_eq!(stack.redo_len(), 1);

        stack.push(rename("c", "d"));
        assert!(!stack.can_redo());
        assert_eq!(stack.redo_len(), 0);
        assert_eq!(stack.peek_redo(), None);
        assert_eq!(stack.pop_redo(), None);
    }

    #[test]
    fn redo_stack_is_capped_at_max_entries() {
        let mut stack = UndoStack::new();
        for i in 0..MAX_ENTRIES + 7 {
            stack.push_redo(rename(&format!("r{i}"), "x"));
        }
        assert_eq!(stack.redo_len(), MAX_ENTRIES);
        let mut oldest = None;
        while let Some(a) = stack.pop_redo() {
            oldest = Some(a);
        }
        assert_eq!(oldest, Some(rename("r7", "x")));
    }

    #[test]
    fn push_undo_from_redo_caps_undo_without_clearing_redo() {
        let mut stack = UndoStack::new();
        stack.push_redo(rename("keep", "redo"));
        for i in 0..MAX_ENTRIES + 3 {
            stack.push_undo_from_redo(rename(&format!("u{i}"), "x"));
        }
        assert_eq!(stack.len(), MAX_ENTRIES);
        assert_eq!(stack.redo_len(), 1);
        assert_eq!(stack.peek_redo(), Some(&rename("keep", "redo")));
    }

    #[test]
    fn inverse_and_can_redo_cover_all_variants() {
        let r = rename("dir/a.txt", "dir/b.txt");
        assert!(r.can_redo());
        assert_eq!(r.inverse(), Some(rename("dir/b.txt", "dir/a.txt")));
        assert_eq!(r.inverse().unwrap().inverse(), Some(r));

        let bad_r = rename("", "dir/b.txt");
        assert!(!bad_r.can_redo());
        assert_eq!(bad_r.inverse(), None);

        let m = UndoAction::Move {
            pairs: vec![("a/1.txt".into(), "b/1.txt".into())],
        };
        assert!(m.can_redo());
        let m_inv = m.inverse().unwrap();
        assert_eq!(
            m_inv,
            UndoAction::Move {
                pairs: vec![("b/1.txt".into(), "a/1.txt".into())],
            }
        );
        assert_eq!(m_inv.inverse(), Some(m));

        let empty_m = UndoAction::Move { pairs: vec![] };
        assert!(!empty_m.can_redo());
        assert_eq!(empty_m.inverse(), None);

        let copy_with_sources = UndoAction::Copy {
            created: vec!["dst/a.txt".into()],
            sources: vec![("src/a.txt".into(), "dst/a.txt".into())],
        };
        assert!(copy_with_sources.can_redo());
        assert_eq!(copy_with_sources.inverse(), None);

        let copy_without_sources = UndoAction::Copy {
            created: vec!["dst/a.txt".into()],
            sources: vec![],
        };
        assert!(!copy_without_sources.can_redo());
        assert_eq!(copy_without_sources.inverse(), None);

        let self_copy = UndoAction::Copy {
            created: vec!["src/a.txt".into()],
            sources: vec![("src/a.txt".into(), "src/a.txt".into())],
        };
        assert!(!self_copy.can_redo());

        let nf = UndoAction::NewFolder {
            path: "dir/New Folder".into(),
        };
        assert!(nf.can_redo());
        assert_eq!(nf.inverse(), None);

        let bad_nf = UndoAction::NewFolder { path: "".into() };
        assert!(!bad_nf.can_redo());

        let del = UndoAction::Delete {
            originals: vec!["dir/a.txt".into()],
            recycled: vec!["$Recycle.Bin/a.txt".into()],
        };
        assert!(!del.can_redo());
        assert_eq!(del.inverse(), None);
    }

    #[test]
    fn clear_empties_both_undo_and_redo() {
        let mut stack = UndoStack::new();
        stack.push(rename("a", "b"));
        stack.push_redo(rename("c", "d"));
        stack.clear();
        assert!(stack.is_empty());
        assert!(!stack.can_redo());
    }

    #[test]
    fn journal_module_helpers_roundtrip_and_clear_redo() {
        let _g = serial();
        clear();
        assert!(!can_redo());
        assert_eq!(redo_depth(), 0);
        assert_eq!(newest_redo_label(), None);

        record(rename("a", "b"));
        let undone = pop().unwrap();
        push_redo(undone.clone());
        assert!(can_redo());
        assert_eq!(redo_depth(), 1);
        assert_eq!(newest_redo_label(), Some("rename"));

        let redone = pop_redo().unwrap();
        push_undo_from_redo(redone);
        assert_eq!(depth(), 1);
        assert!(!can_redo());

        push_redo(undone);
        assert!(can_redo());
        record(rename("x", "y"));
        assert!(!can_redo());
        assert_eq!(depth(), 2);

        clear();
        assert_eq!(depth(), 0);
        assert!(!can_redo());
    }

    #[test]
    fn no_em_dash_in_this_file() {
        assert!(!include_str!("undo.rs").contains('\u{2014}'));
    }
}
