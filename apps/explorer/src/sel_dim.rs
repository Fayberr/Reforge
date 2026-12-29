//! The dim look of selected items while the list does not have keyboard focus.
//!
//! Stock draws a selection in the list as a dark grey pill (`#333333`, a `#2a2a2a` edge, no focus
//! ring) when the window is not active or the focus is in the navigation pane, the address box or
//! the search box (measured on the hidden desktop, 2026-12-20: Details, Large icons and Tiles).
//! The colors equal the navigation pane's selection pill. A selection in a list that has focus
//! keeps the brighter look measured on the real screen.

// The painting that uses the colors is Windows only; the state is tested on every host.
#![cfg_attr(not(windows), allow(dead_code))]

use std::cell::Cell;

thread_local! {
    static DIM: Cell<bool> = const { Cell::new(false) };
}

pub const FILL: u32 = 0x333333;
pub const EDGE: u32 = 0x2a2a2a;
/// Pixel (0, 0), pixels (1, 0) and (0, 1), pixel (1, 1) of each corner.
pub const CORNER: [u32; 3] = [0x1e1e1e, 0x282828, 0x313131];

/// The window chrome above the command bar when the window is not active. Windows replaces the
/// Mica material by a flat colour then: the title strip goes from `#0a0a0a` to `#202020`, the
/// active tab and the navigation row from `#1f1f1f` to `#2c2c2c` (stock on the hidden desktop,
/// 2026-12-23).
pub const STRIP_ACTIVE: u32 = 0x0a;
pub const STRIP_INACTIVE: u32 = 0x20;
pub const ROW_ACTIVE: u32 = 0x1f;
pub const ROW_INACTIVE: u32 = 0x2c;

/// Move a pixel that was drawn over the grey `from` to the grey `to`, keeping white at white, so
/// anti-aliased text and glyphs stay correct over the new background.
pub fn lift(pixel: u32, from: u32, to: u32) -> u32 {
    let channel = |shift: u32| {
        let v = ((pixel >> shift) & 0xff) as i32;
        let span = (255 - from as i32).max(1);
        let delta = (to as i32 - from as i32) * (255 - v);
        ((v + (delta + span / 2) / span).clamp(0, 255) as u32) << shift
    };
    (pixel & 0xff00_0000) | channel(16) | channel(8) | channel(0)
}

/// `lift` inside the active tab, whose edge curves blend the strip colour into the tab colour:
/// values up to the tab colour are moved along that ramp.
pub fn lift_tab(pixel: u32) -> u32 {
    let grey = (pixel >> 16) & 0xff;
    if grey > ROW_ACTIVE || (pixel >> 8) & 0xff > ROW_ACTIVE || pixel & 0xff > ROW_ACTIVE {
        return lift(pixel, ROW_ACTIVE, ROW_INACTIVE);
    }
    let channel = |shift: u32| {
        let v = ((pixel >> shift) & 0xff).max(STRIP_ACTIVE);
        let out = STRIP_INACTIVE
            + ((v - STRIP_ACTIVE) * (ROW_INACTIVE - STRIP_INACTIVE)
                + (ROW_ACTIVE - STRIP_ACTIVE) / 2)
                / (ROW_ACTIVE - STRIP_ACTIVE);
        out << shift
    };
    (pixel & 0xff00_0000) | channel(16) | channel(8) | channel(0)
}

/// Set for the duration of one paint (see `window.rs`).
pub fn set(dim: bool) {
    DIM.with(|d| d.set(dim));
}

pub fn is_dim() -> bool {
    DIM.with(Cell::get)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_inactive_chrome_maps_backgrounds_and_keeps_white() {
        assert_eq!(lift(0x0a0a0a, STRIP_ACTIVE, STRIP_INACTIVE), 0x202020);
        assert_eq!(lift(0x1f1f1f, ROW_ACTIVE, ROW_INACTIVE), 0x2c2c2c);
        assert_eq!(lift(0x2c2c2c, ROW_ACTIVE, ROW_INACTIVE), 0x383838);
        assert_eq!(lift(0xffffff, ROW_ACTIVE, ROW_INACTIVE), 0xffffff);
        assert_eq!(lift_tab(0x0a0a0a), 0x202020);
        assert_eq!(lift_tab(0x1f1f1f), 0x2c2c2c);
        assert_eq!(lift_tab(0xffffff), 0xffffff);
        // The tab separator: `#1e1e1e` over the active strip is stock's `#323232` when inactive.
        assert_eq!(lift(0x1e1e1e, STRIP_ACTIVE, STRIP_INACTIVE), 0x323232);
    }

    #[test]
    fn the_dim_state_is_per_thread_and_defaults_to_bright() {
        assert!(!is_dim());
        set(true);
        assert!(is_dim());
        set(false);
        assert!(!is_dim());
    }
}
