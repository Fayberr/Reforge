//! One Explorer window per desktop: forwards launch requests via `reforge_kit::single`.

use std::sync::Mutex;

use windows::Win32::Foundation::LPARAM;

use crate::launch::{self, Launch};

/// Win32 class name of the Explorer window on this desktop.
pub(crate) fn class_name() -> &'static str {
    TEST_CLASS.get().map_or("ReforgeExplorer", String::as_str)
}

// No diagnostic sender can address a normal Explorer window, even on a shared desktop.
static TEST_CLASS: std::sync::OnceLock<String> = std::sync::OnceLock::new();
pub(crate) fn use_test_class(parent: u32) {
    TEST_CLASS.get_or_init(|| format!("ReforgeExplorerTest{parent}"));
}

/// Marks a `WM_COPYDATA` message as an open request ("RFR1").
pub const MAGIC: usize = 0x5246_5231;

/// What the first window of this process should select once it is shown.
static INITIAL_SELECT: Mutex<Option<String>> = Mutex::new(None);

pub fn set_initial_select(name: Option<String>) {
    if let Ok(mut s) = INITIAL_SELECT.lock() {
        *s = name;
    }
}

pub fn take_initial_select() -> Option<String> {
    INITIAL_SELECT.lock().ok().and_then(|mut s| s.take())
}

/// Hand `request` to a running Reforge window on this desktop. True when it was taken (the caller
/// should then exit).
pub fn forward(request: Option<&Launch>) -> bool {
    let payload = request.map(launch::encode).unwrap_or_default();
    reforge_kit::single::forward(class_name(), MAGIC, &payload)
}

/// Parse the data of a `WM_COPYDATA` message. None if it is not ours or does not hold a location.
/// An empty request (`Some(None)`) means "just come to the front".
pub fn parse_message(lp: LPARAM, expand: &dyn Fn(&str) -> String) -> Option<Option<Launch>> {
    let text = reforge_kit::single::parse_message(lp, MAGIC)?;
    if text.is_empty() {
        return Some(None);
    }
    launch::decode(&text, expand).map(Some)
}
