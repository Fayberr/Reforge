//! The "diagnostic mode" switch: selftests turn it on so that code does not open real dialogs,
//! menus or tooltips that need a person.

use std::cell::Cell;

thread_local! {
    static TESTING: Cell<bool> = const { Cell::new(false) };
}

/// True on a thread that runs under a selftest.
pub fn is_diagnostic() -> bool {
    TESTING.with(Cell::get)
}

/// Marks the calling thread as running under a selftest.
pub fn diagnostic_mode() {
    TESTING.with(|t| t.set(true));
}
