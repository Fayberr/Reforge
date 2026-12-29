//! Cut items are dimmed until the clipboard changes or the cut is cleared.
use std::{cell::RefCell, collections::HashSet};

#[derive(Default)]
struct CutState {
    sequence: Option<u32>,
    paths: HashSet<String>,
}

thread_local! {
    static CUT: RefCell<CutState> = RefCell::new(CutState::default());
}

fn key(path: &str) -> String {
    path.trim_end_matches('\\').to_lowercase()
}

/// Read the clipboard again if it changed. True when the set of cut items changed.
pub fn refresh() -> bool {
    use reforge_shell::ops;
    let sequence = ops::clipboard_sequence();
    if CUT.with(|s| s.borrow().sequence) == Some(sequence) {
        return false;
    }
    let Ok(paths) = ops::clipboard_cut_paths() else {
        return false;
    };
    if sequence != ops::clipboard_sequence() {
        return false;
    }
    let paths = paths.iter().map(|p| key(&p.to_string_lossy())).collect();
    CUT.with(|cell| {
        let mut state = cell.borrow_mut();
        let changed = state.paths != paths;
        *state = CutState {
            sequence: Some(sequence),
            paths,
        };
        changed
    })
}

pub fn any() -> bool {
    CUT.with(|s| !s.borrow().paths.is_empty())
}

pub fn is_cut(path: &str) -> bool {
    CUT.with(|s| s.borrow().paths.contains(&key(path)))
}

/// Esc clears the current cut. A different clipboard payload can arrive before the next timer.
pub fn clear() -> bool {
    refresh();
    let sequence = CUT.with(|cell| {
        let state = cell.borrow();
        state.sequence.filter(|_| !state.paths.is_empty())
    });
    let Some(sequence) = sequence else {
        return false;
    };
    if !reforge_shell::ops::clipboard_clear_if_unchanged(sequence).unwrap_or(false) {
        return false;
    }
    CUT.with(|s| *s.borrow_mut() = CutState::default());
    true
}
