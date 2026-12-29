//! Navigation pane (left) and status bar (bottom) chrome rendering.
//!
//! Coordinates and colors are measured from `references/explorer/dark-de-1919x1079.png`.

use reforge_shell::{draw_icon, enum_shell_folders, shell_item_info};
use reforge_ui::{Canvas, TextRenderer, theme};

use crate::{
    nav::{Location, with_trailing_slash},
    nav_tree::{Chevron, NavClick, NavTree, VisibleNavRow, nav_max_scroll},
    scrollbar::{self, HitPart, Orientation, ThumbGeometry, TrackRect},
};

/// Left edge of the window content inside the 1 px frame.
pub const CONTENT_X: i32 = 8;
/// Default right edge of the navigation pane including the 2 px left border and 4 px right divider.
pub const NAV_PANE_RIGHT: i32 = 277;
/// Minimum resizable navigation pane right edge in reference coordinates.
pub const NAV_WIDTH_MIN: i32 = 160;
/// Maximum resizable navigation pane right edge in reference coordinates.
pub const NAV_WIDTH_MAX: i32 = 520;
/// Top y of the horizontal divider line below the command bar.
pub const NAV_TOP_Y: i32 = 135;

const NAV_LEFT_BORDER: u32 = 0x131313;
const NAV_SEPARATOR: u32 = 0x383838;
const STATUS_SEPARATOR: u32 = 0xf7f7f7;
const STATUS_TEXT_Y_OFF: i32 = 4;
const VIEW_BTN_BOX_BORDER: u32 = 0x636363;
const VIEW_BTN_BOX_FILL: u32 = 0x4d4d4d;

/// Four columns of the vertical divider between the navigation pane and the list pane (x 273..277).
const DIVIDER_COLS: [u32; 4] = [0x131313, 0x202020, 0x2b2b2b, 0x202020];

/// Right-pointing collapsed chevron (7x11) on `#191919`, measured from `references/explorer/dark-de-1919x1079.png` at x=22..29, y=217..228.
#[rustfmt::skip]
const CHEVRON_RIGHT: [[u8; 7]; 11] = [
    [0x1b, 0x19, 0x19, 0x19, 0x19, 0x19, 0x19],
    [0xc8, 0x92, 0x1c, 0x19, 0x19, 0x19, 0x19],
    [0x8a, 0xd9, 0x95, 0x1c, 0x19, 0x19, 0x19],
    [0x1a, 0x8a, 0xd9, 0x95, 0x1c, 0x19, 0x19],
    [0x19, 0x1a, 0x8a, 0xd9, 0x95, 0x1b, 0x19],
    [0x19, 0x19, 0x1b, 0xba, 0xd9, 0x44, 0x19],
    [0x19, 0x1a, 0x8a, 0xd9, 0x8a, 0x1a, 0x19],
    [0x1a, 0x8a, 0xd9, 0x8a, 0x1a, 0x19, 0x19],
    [0x8a, 0xd9, 0x8a, 0x1a, 0x19, 0x19, 0x19],
    [0xc8, 0x8a, 0x1a, 0x19, 0x19, 0x19, 0x19],
    [0x1b, 0x19, 0x19, 0x19, 0x19, 0x19, 0x19],
];

/// Down-pointing expanded chevron (10x7) on `#191919`, measured from `references/explorer/dark-de-1919x1079.png` at x=20..30, y=794..801.
#[rustfmt::skip]
const CHEVRON_DOWN: [[u8; 10]; 7] = [
    [0x1b, 0x19, 0x19, 0x19, 0x19, 0x19, 0x19, 0x19, 0x1b, 0x19],
    [0xeb, 0xaa, 0x1c, 0x19, 0x19, 0x19, 0x1a, 0xa0, 0xeb, 0x1b],
    [0xa0, 0xff, 0xae, 0x1c, 0x19, 0x1a, 0xa1, 0xff, 0xa0, 0x19],
    [0x1a, 0xa1, 0xff, 0xa6, 0x1b, 0xa1, 0xff, 0xa1, 0x1a, 0x19],
    [0x19, 0x1a, 0xa1, 0xff, 0xda, 0xff, 0xa1, 0x1a, 0x19, 0x19],
    [0x19, 0x19, 0x1a, 0xa1, 0xff, 0xa1, 0x1a, 0x19, 0x19, 0x19],
    [0x19, 0x19, 0x19, 0x1a, 0x4d, 0x1a, 0x19, 0x19, 0x19, 0x19],
];

/// Pin glyph (11x11) on unselected `#191919` row, measured from `references/explorer/dark-de-1919x1079.png` at x=259..270, y=281..292.
#[rustfmt::skip]
const PIN_UNSELECTED: [[u32; 11]; 11] = [
    [0x191919, 0x191919, 0x191919, 0x191919, 0x191919, 0x282a2a, 0x858f94, 0x6f767b, 0x202121, 0x191919, 0x191919],
    [0x191919, 0x191919, 0x191919, 0x191919, 0x191919, 0x666d71, 0x95a0a6, 0x95a0a6, 0x7e878c, 0x202121, 0x191919],
    [0x191919, 0x191919, 0x191919, 0x191919, 0x282a2a, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x7e878c, 0x202121],
    [0x191919, 0x191919, 0x202121, 0x585d60, 0x8d989d, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x767e82],
    [0x191919, 0x4f5456, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x7e878c],
    [0x191919, 0x292a2b, 0x868f94, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x8e989d, 0x565c5f, 0x212121],
    [0x191919, 0x191919, 0x292a2b, 0x8e989d, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x666d71, 0x212121, 0x191919, 0x191919],
    [0x191919, 0x191919, 0x575d60, 0x95a0a6, 0x8e989d, 0x95a0a6, 0x95a0a6, 0x383b3c, 0x191919, 0x191919, 0x191919],
    [0x191919, 0x575d60, 0x95a0a6, 0x575c5f, 0x292a2b, 0x868f94, 0x95a0a6, 0x191919, 0x191919, 0x191919, 0x191919],
    [0x383b3c, 0x95a0a6, 0x575c5f, 0x191919, 0x191919, 0x292a2b, 0x484c4e, 0x191919, 0x191919, 0x191919, 0x191919],
    [0x202121, 0x383b3c, 0x191919, 0x191919, 0x191919, 0x191919, 0x191919, 0x191919, 0x191919, 0x191919, 0x191919],
];

/// Pin glyph (11x11) on selected `#333333` row, measured from `references/explorer/dark-de-1919x1079.png` at x=259..270, y=441..452.
#[rustfmt::skip]
const PIN_SELECTED: [[u32; 11]; 11] = [
    [0x333333, 0x333333, 0x333333, 0x333333, 0x333333, 0x3f4141, 0x889297, 0x777e83, 0x393a3a, 0x333333, 0x333333],
    [0x333333, 0x333333, 0x333333, 0x333333, 0x333333, 0x70777b, 0x95a0a6, 0x95a0a6, 0x838c91, 0x393a3a, 0x333333],
    [0x333333, 0x333333, 0x333333, 0x333333, 0x3f4141, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x838c91, 0x393a3a],
    [0x333333, 0x333333, 0x393a3a, 0x656a6d, 0x8e999e, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x7d8589],
    [0x333333, 0x5e6365, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x838c91],
    [0x333333, 0x404142, 0x899297, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x8f999e, 0x63696c, 0x3a3a3a],
    [0x333333, 0x333333, 0x404142, 0x8f999e, 0x95a0a6, 0x95a0a6, 0x95a0a6, 0x70777b, 0x3a3a3a, 0x333333, 0x333333],
    [0x333333, 0x333333, 0x646a6d, 0x95a0a6, 0x8f999e, 0x95a0a6, 0x95a0a6, 0x4b4e4f, 0x333333, 0x333333, 0x333333],
    [0x333333, 0x646a6d, 0x95a0a6, 0x64696c, 0x404142, 0x899297, 0x95a0a6, 0x333333, 0x333333, 0x333333, 0x333333],
    [0x4b4e4f, 0x95a0a6, 0x64696c, 0x333333, 0x333333, 0x404142, 0x585c5e, 0x333333, 0x333333, 0x333333, 0x333333],
    [0x393a3a, 0x4b4e4f, 0x333333, 0x333333, 0x333333, 0x333333, 0x333333, 0x333333, 0x333333, 0x333333, 0x333333],
];

/// Details view button (16x16), measured from `references/explorer/dark-de-1919x1079.png` at x=1863..1879, y=1051..1067.
#[rustfmt::skip]
const VIEW_DETAILS_SPRITE: [[u32; 16]; 16] = [
    [0x797979, 0xbababa, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xb4b2b2, 0x797979],
    [0xb2b2b2, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xbababa],
    [0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0],
    [0xc2c0c0, 0xc2c0c0, 0x181818, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x181818, 0xc2c0c0, 0xc2c0c0],
    [0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0],
    [0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0],
    [0xc2c0c0, 0xc2c0c0, 0x181818, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x181818, 0xc2c0c0, 0xc2c0c0],
    [0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0],
    [0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0],
    [0xc2c0c0, 0xc2c0c0, 0x181818, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x181818, 0xc2c0c0, 0xc2c0c0],
    [0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0],
    [0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0],
    [0xc2c0c0, 0xc2c0c0, 0x181818, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x181818, 0xc2c0c0, 0xc2c0c0],
    [0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0],
    [0xbababa, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xb4b2b2],
    [0x797777, 0xb2b1b1, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xc2c0c0, 0xbababa, 0x797979],
];

/// Large icons view button (16x16), measured from `references/explorer/dark-de-1919x1079.png` at x=1886..1902, y=1050..1066.
#[rustfmt::skip]
const VIEW_ICONS_SPRITE: [[u32; 16]; 16] = [
    [0x575757, 0xaeaeae, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xa5a3a3, 0x575757],
    [0xa3a3a3, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xaeaeae],
    [0xb9b7b7, 0xb9b7b7, 0x171717, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x171717, 0xb9b7b7, 0xb9b7b7],
    [0xb9b7b7, 0xb9b7b7, 0x000000, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0x000000, 0xb9b7b7, 0xb9b7b7],
    [0xb9b7b7, 0xb9b7b7, 0x000000, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0x000000, 0xb9b7b7, 0xb9b7b7],
    [0xb9b7b7, 0xb9b7b7, 0x000000, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0x000000, 0xb9b7b7, 0xb9b7b7],
    [0xb9b7b7, 0xb9b7b7, 0x000000, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0x000000, 0xb9b7b7, 0xb9b7b7],
    [0xb9b7b7, 0xb9b7b7, 0x000000, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0x000000, 0xb9b7b7, 0xb9b7b7],
    [0xb9b7b7, 0xb9b7b7, 0x000000, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0x000000, 0xb9b7b7, 0xb9b7b7],
    [0xb9b7b7, 0xb9b7b7, 0x000000, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0x000000, 0xb9b7b7, 0xb9b7b7],
    [0xb9b7b7, 0xb9b7b7, 0x000000, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0x000000, 0xb9b7b7, 0xb9b7b7],
    [0xb9b7b7, 0xb9b7b7, 0x171717, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x171717, 0xb9b7b7, 0xb9b7b7],
    [0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7],
    [0xb9b7b7, 0xb9b7b7, 0x171717, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x171717, 0xb9b7b7, 0xb9b7b7],
    [0xaeaeae, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xa5a3a3],
    [0x575555, 0xa3a2a2, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xb9b7b7, 0xaeaeae, 0x575757],
];

/// Renders the Explorer navigation pane and status bar.
pub struct Chrome {
    text: TextRenderer,
    /// The navigation tree. Built on a background thread in the live window (the shell takes
    /// 200 ms to list Quick Access and the drives), so this is empty until ready.
    tree: std::sync::Arc<std::sync::Mutex<NavTree>>,
    notify: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    pub nav_scroll_px: i32,
    /// Scroll to the marked row at the next paint (once it is in the tree).
    pub nav_reveal: bool,
    /// Cached per-row item mask from the last nav pane paint, for O(1) lock-free hover hit-testing.
    cached_is_item: Vec<bool>,
}

/// Build the navigation tree from the live Windows shell. Needs COM on the calling thread.
fn build_tree() -> NavTree {
    build_tree_timed(&mut |_, _| {})
}

type Info = (String, Option<reforge_shell::Icon>);
type Sections = Vec<(&'static str, f64)>;

pub(crate) const HOME_PARSING: &str = "shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}";
const GALLERY_PARSING: &str = "shell:::{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}";
const ONEDRIVE_PARSING: &str = "shell:::{018D5C66-4533-4307-9B53-224DE2ED1FE6}";
const LINUX_PARSING: &str = "shell:::{B2B4A4D1-2754-4140-A2EB-9A76D9D7CDC6}";

fn com_init() {
    // SAFETY: plain COM initialisation for this thread; the shell needs it.
    let _ = unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        )
    };
}

/// Run `f` and record how long it took under `name`.
fn timed<T>(sections: &mut Sections, name: &'static str, f: impl FnOnce() -> T) -> T {
    let t = std::time::Instant::now();
    let v = f();
    sections.push((name, t.elapsed().as_secs_f64() * 1000.0));
    v
}

fn special(parsing: &str, fallback: &str) -> Info {
    shell_item_info(parsing).unwrap_or_else(|| (fallback.to_string(), None))
}

/// Same as `build_tree`, and calls `stamp` with the name and duration (ms) of each section
/// (used by `--nav-timing` to find out where the start-up time of the pane goes).
///
/// Every section only asks the shell for names and icons and none depends on another, so they
/// are looked up on three threads at once and put together in the fixed order afterwards. A cold
/// start spends most of its time loading shell extensions, which is why this saves wall time.
pub fn build_tree_timed(stamp: &mut dyn FnMut(&str, f64)) -> NavTree {
    let onedrive_dir = std::env::var("OneDrive").ok().filter(|o| !o.is_empty());
    let onedrive_parsing = onedrive_dir.as_deref().unwrap_or(ONEDRIVE_PARSING);
    let ((home, gallery, network, linux, a), (onedrive, pc, drives, b), (quick, c)) =
        std::thread::scope(|scope| {
            let t1 = scope.spawn(|| {
                com_init();
                let mut s = Sections::new();
                let home = timed(&mut s, "home", || special(HOME_PARSING, "Start"));
                let gallery = timed(&mut s, "gallery", || special(GALLERY_PARSING, "Galerie"));
                let network = timed(&mut s, "network", || {
                    special("shell:NetworkPlacesFolder", "Netzwerk")
                });
                let linux = timed(&mut s, "linux", || special(LINUX_PARSING, "Linux"));
                (home, gallery, network, linux, s)
            });
            let t2 = scope.spawn(|| {
                com_init();
                let mut s = Sections::new();
                let onedrive = timed(&mut s, "onedrive", || special(onedrive_parsing, "OneDrive"));
                let pc = timed(&mut s, "this-pc", || {
                    shell_item_info("shell:MyComputerFolder")
                        .unwrap_or_else(|| ("Dieser PC".to_string(), None))
                });
                let drives = timed(&mut s, "drives", || {
                    reforge_shell::drives()
                        .into_iter()
                        .map(|d| {
                            let icon = shell_item_info(&d.root).and_then(|(_, ic)| ic);
                            (d, icon)
                        })
                        .collect::<Vec<_>>()
                });
                (onedrive, pc, drives, s)
            });
            let t3 = scope.spawn(|| {
                com_init();
                let mut s = Sections::new();
                let quick = timed(&mut s, "quick-access", || enum_shell_folders(HOME_PARSING));
                (quick, s)
            });
            (
                t1.join().expect("nav thread 1"),
                t2.join().expect("nav thread 2"),
                t3.join().expect("nav thread 3"),
            )
        });
    for (name, ms) in a.iter().chain(&b).chain(&c) {
        stamp(name, *ms);
    }

    let mut tree = NavTree::new();
    let push_special =
        |tree: &mut NavTree, (label, icon): Info, target: Option<Location>, expandable: bool| {
            let node = tree.make_node(label, target, icon, expandable, false, false);
            tree.push_node(node);
        };
    push_special(
        &mut tree,
        home,
        Some(Location::Shell("shell:Home".into())),
        false,
    );
    push_special(
        &mut tree,
        gallery,
        Some(Location::Shell("shell:Gallery".into())),
        false,
    );
    let onedrive_target = match &onedrive_dir {
        Some(od) => Location::folder(od),
        None => Location::Shell("shell:OneDrive".into()),
    };
    push_special(&mut tree, onedrive, Some(onedrive_target), true);

    tree.push_separator();

    // Quick Access folders (pinned + frequent)
    for folder in quick {
        let target = if folder.path.is_empty() {
            None
        } else {
            crate::nav::parse_typed(&folder.path, &str::to_string)
        };
        let node = tree.make_node(
            folder.name,
            target,
            folder.icon,
            false,
            false,
            folder.pinned,
        );
        tree.push_node(node);
    }

    tree.push_separator();

    // This PC (expanded) + drives as its children
    let (pc_label, pc_icon) = pc;
    let mut pc_node = tree.make_node(pc_label, Some(Location::ThisPc), pc_icon, true, true, false);
    pc_node.loaded = true;
    for (d, icon) in drives {
        let drive_node = tree.make_node(
            d.name,
            Some(Location::folder(&d.root)),
            icon,
            true,
            false,
            false,
        );
        pc_node.children.push(drive_node);
    }
    tree.push_node(pc_node);

    push_special(
        &mut tree,
        network,
        Some(Location::Shell("shell:NetworkPlacesFolder".into())),
        true,
    );
    push_special(
        &mut tree,
        linux,
        Some(Location::Shell("\\\\wsl.localhost".into())),
        true,
    );

    tree
}

/// `--nav-timing`: build the navigation tree twice in this fresh process and print how long each
/// section takes (the first build is the one a real start-up pays, the second one is warm).
pub fn nav_timing() -> Result<(), Box<dyn std::error::Error>> {
    // SAFETY: plain COM initialisation for this thread; the shell needs it.
    let _ = unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        )
    };
    for round in ["cold", "warm"] {
        let t0 = std::time::Instant::now();
        let mut stamp = |name: &str, ms: f64| println!("  {name}: {ms:.1} ms");
        let _tree = build_tree_timed(&mut stamp);
        println!(
            "{round}: total {:.1} ms",
            t0.elapsed().as_secs_f64() * 1000.0
        );
    }
    Ok(())
}

type Notify = std::sync::Arc<dyn Fn() + Send + Sync>;

/// A navigation tree lookup running (or finished) on its own thread.
struct Lookup {
    tree: std::sync::Arc<std::sync::Mutex<NavTree>>,
    /// Called by the thread when it is done; may be filled in after the thread started.
    notify: std::sync::Arc<std::sync::Mutex<Option<Notify>>>,
    done: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

static PREFETCH: std::sync::Mutex<Option<Lookup>> = std::sync::Mutex::new(None);

fn take_prefetch() -> Option<Lookup> {
    PREFETCH.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Start the thread that asks the shell for the navigation pane's items and keep it for
/// `Chrome::new_async`.
fn start_nav_lookup(notify: Option<Notify>) -> Lookup {
    use std::sync::{Arc, Mutex, atomic::AtomicBool, atomic::Ordering};
    let tree = Arc::new(Mutex::new(NavTree::new()));
    let slot = Arc::new(Mutex::new(notify));
    let done = Arc::new(AtomicBool::new(false));
    let (t, n, d) = (tree.clone(), slot.clone(), done.clone());
    let _ = std::thread::Builder::new()
        .name("reforge-nav-items".into())
        .spawn(move || {
            com_init();
            let built = build_tree();
            if let Ok(mut t) = t.lock() {
                *t = built;
            }
            // Mark the result done and read the callback under one lock, so a window that
            // registers right now either gets called here or sees `done` itself.
            let callback = {
                let g = n.lock().unwrap_or_else(|e| e.into_inner());
                d.store(true, Ordering::SeqCst);
                g.clone()
            };
            if let Some(cb) = callback {
                cb();
            }
        });
    Lookup {
        tree,
        notify: slot,
        done,
    }
}

/// Start looking up the navigation pane's items now. Call this first thing at start-up so the
/// shell's cold-start work overlaps with everything else the window needs.
pub fn prefetch_nav() {
    let lookup = start_nav_lookup(None);
    *PREFETCH.lock().unwrap_or_else(|e| e.into_inner()) = Some(lookup);
}

/// A count as stock writes it in German: "4.384".
pub(crate) fn grouped_count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

impl Chrome {
    /// Build the navigation tree from the live Windows shell right here, then return.
    pub fn new() -> Chrome {
        Chrome {
            text: TextRenderer::segoe_ui_12(),
            tree: std::sync::Arc::new(std::sync::Mutex::new(build_tree())),
            notify: None,
            nav_scroll_px: 0,
            nav_reveal: false,
            cached_is_item: Vec::new(),
        }
    }

    /// Return at once with an empty navigation tree and fill it in on a worker thread.
    /// `notify` is called from that thread when the rows are ready, so the window can repaint.
    /// If `prefetch_nav` already started the lookup, that one is taken over instead.
    pub fn new_async(notify: std::sync::Arc<dyn Fn() + Send + Sync>) -> Chrome {
        let tree = match take_prefetch() {
            Some(p) => {
                let finished = {
                    let mut slot = p.notify.lock().unwrap_or_else(|e| e.into_inner());
                    *slot = Some(notify.clone());
                    p.done.load(std::sync::atomic::Ordering::SeqCst)
                };
                if finished {
                    notify();
                }
                p.tree
            }
            None => start_nav_lookup(Some(notify.clone())).tree,
        };
        Chrome {
            text: TextRenderer::segoe_ui_12(),
            tree,
            notify: Some(notify),
            nav_scroll_px: 0,
            nav_reveal: false,
            cached_is_item: Vec::new(),
        }
    }

    /// True once the navigation rows have been built.
    pub fn ready(&self) -> bool {
        self.tree.lock().is_ok_and(|t| !t.is_empty())
    }

    pub fn nav_loading(&self) -> bool {
        self.tree.lock().is_ok_and(|t| t.is_loading())
    }

    pub fn nav_row_count(&self) -> usize {
        self.tree.lock().map_or(0, |t| t.flatten().len())
    }

    pub fn nav_max_scroll(&self, status_top: i32) -> i32 {
        nav_max_scroll(self.nav_row_count(), status_top)
    }

    pub fn nav_scroll_by(&mut self, delta_px: i32, status_top: i32) {
        let max_s = self.nav_max_scroll(status_top);
        self.nav_scroll_px = crate::nav_tree::nav_snap_scroll(self.nav_scroll_px + delta_px, max_s);
    }

    pub fn nav_set_scroll(&mut self, scroll_px: i32, status_top: i32) {
        let max_s = self.nav_max_scroll(status_top);
        self.nav_scroll_px = crate::nav_tree::nav_snap_scroll(scroll_px, max_s);
    }

    /// Compute the navigation pane's vertical scrollbar geometry, or `None` when rows fit.
    pub fn nav_scrollbar_geom(
        &self,
        nav_right: i32,
        status_top: i32,
        expanded: bool,
    ) -> Option<ThumbGeometry> {
        let max_s = self.nav_max_scroll(status_top);
        if max_s <= 0 {
            return None;
        }
        let divider_x = nav_right - 4;
        let track = TrackRect {
            x: divider_x - scrollbar::TRACK_SIZE,
            y: NAV_TOP_Y + 1,
            w: scrollbar::TRACK_SIZE,
            h: (status_top - (NAV_TOP_Y + 1)).max(0),
        };
        let viewport = (status_top - crate::density::nav_rows_top()).max(1);
        // Measured on stock at three heights: the thumb is sized for a viewport 32 px shorter than
        // the track and a content of `rows * 32 + 29` (within 1 px); it moves over the real range.
        let basis = (
            track.h - 32,
            self.nav_row_count() as i32 * crate::density::nav_row_h() + 29,
        );
        scrollbar::compute_thumb_with(
            track,
            Orientation::Vertical,
            self.nav_scroll_px,
            max_s,
            viewport,
            expanded,
            Some(basis),
        )
    }

    /// Hit-test a click at reference `(x, y)` in the navigation pane (chevron toggle or navigate).
    pub fn nav_click_at(
        &self,
        x: i32,
        y: i32,
        nav_right: i32,
        status_top: i32,
    ) -> Option<NavClick> {
        if y >= status_top {
            return None;
        }
        let has_sb = self.nav_max_scroll(status_top) > 0;
        let content_right = nav_right - 4 - if has_sb { scrollbar::TRACK_SIZE } else { 0 };
        self.tree
            .lock()
            .ok()?
            .hit_test(x, y, CONTENT_X, content_right, self.nav_scroll_px)
    }

    /// Whether the folder row leading to `target` is pinned to quick access.
    pub fn nav_is_pinned(&self, target: &Location) -> bool {
        self.tree.lock().ok().is_some_and(|tree| {
            tree.flatten().iter().any(|row| {
                matches!(
                    row,
                    VisibleNavRow::Item { target: Some(t), pinned: true, .. } if t == target
                )
            })
        })
    }

    /// Toggle expand/collapse on a nav tree node, spawning background enumeration if needed.
    pub fn toggle_nav_node(&self, node_id: u64) {
        let req = self
            .tree
            .lock()
            .ok()
            .and_then(|mut t| t.toggle_node(node_id));
        if let Some(loc) = req {
            let notify = self
                .notify
                .clone()
                .unwrap_or_else(|| std::sync::Arc::new(|| {}));
            crate::nav_tree::win::spawn_expand(self.tree.clone(), node_id, loc, notify);
        }
    }

    /// Locate a visible row matching `loc` (used by selftests to find real click coordinates).
    pub fn nav_find_target(&self, loc: &Location) -> Option<(usize, i32, Chevron)> {
        let rows = self.tree.lock().ok()?.flatten();
        for (idx, row) in rows.iter().enumerate() {
            if let VisibleNavRow::Item {
                target: Some(t),
                indent,
                chevron,
                ..
            } = row
            {
                let matches = match (t, loc) {
                    (Location::ThisPc, Location::ThisPc) => true,
                    (Location::Folder(a), Location::Folder(b)) => a.eq_ignore_ascii_case(b),
                    (Location::Shell(a), Location::Shell(b)) => a.eq_ignore_ascii_case(b),
                    _ => false,
                };
                if matches {
                    return Some((idx, *indent, *chevron));
                }
            }
        }
        None
    }

    /// The location a click at reference (x, y) in the navigation pane leads to, if any.
    pub fn nav_target_at(
        &self,
        x: i32,
        y: i32,
        nav_right: i32,
        status_top: i32,
    ) -> Option<Location> {
        match self.nav_click_at(x, y, nav_right, status_top)? {
            NavClick::Navigate(loc) => Some(loc),
            NavClick::ToggleChevron(_) => None,
        }
    }

    /// O(1), zero-allocation hover hit-test for navigation pane rows (returns row index and rect).
    pub fn nav_row_at(
        &self,
        x: i32,
        y: i32,
        nav_right: i32,
        status_top: i32,
    ) -> Option<(usize, crate::hover::DirtyRect)> {
        if y < NAV_TOP_Y + 1 || y >= status_top || x < CONTENT_X + 2 {
            return None;
        }
        let divider_x = nav_right - 4;
        let max_scroll = nav_max_scroll(self.cached_is_item.len(), status_top);
        let content_right = divider_x
            - if max_scroll > 0 {
                scrollbar::TRACK_SIZE
            } else {
                0
            };
        if x >= content_right {
            return None;
        }
        let doc_y = y - crate::density::nav_rows_top() + self.nav_scroll_px.max(0);
        if doc_y < 0 {
            return None;
        }
        let idx = (doc_y / crate::density::nav_row_h()) as usize;
        if self.cached_is_item.get(idx).copied() != Some(true) {
            return None;
        }
        let y0 = crate::density::nav_rows_top() + idx as i32 * crate::density::nav_row_h()
            - self.nav_scroll_px;
        let top = y0.max(NAV_TOP_Y + 1);
        let bot = (y0 + crate::density::nav_row_h()).min(status_top);
        (top < bot).then_some((idx, (10, top, content_right, bot)))
    }

    /// The visible rows of the navigation pane in order.
    pub fn nav_rows(&self) -> Vec<crate::nav_tree::VisibleNavRow> {
        self.tree.lock().map(|t| t.flatten()).unwrap_or_default()
    }

    /// The rectangle of row `idx` in reference coordinates, cut to the pane (`None` when it is
    /// scrolled out of sight).
    pub fn nav_row_rect(
        &self,
        idx: usize,
        nav_right: i32,
        status_top: i32,
    ) -> Option<(i32, i32, i32, i32)> {
        let divider_x = nav_right - 4;
        let max_scroll = nav_max_scroll(self.cached_is_item.len(), status_top);
        let content_right = divider_x
            - if max_scroll > 0 {
                scrollbar::TRACK_SIZE
            } else {
                0
            };
        let y0 = crate::density::nav_rows_top() + idx as i32 * crate::density::nav_row_h()
            - self.nav_scroll_px;
        let (top, bot) = (
            y0.max(NAV_TOP_Y + 1),
            (y0 + crate::density::nav_row_h()).min(status_top),
        );
        (top < bot).then_some((10, top, content_right, bot))
    }

    /// Scroll so that row `idx` is fully visible.
    pub fn nav_ensure_visible(&mut self, idx: usize, status_top: i32) {
        let h = crate::density::nav_row_h();
        let y0 = crate::density::nav_rows_top() + idx as i32 * h;
        if y0 < self.nav_scroll_px + crate::density::nav_rows_top() - h / 2 {
            self.nav_set_scroll(y0 - crate::density::nav_rows_top(), status_top);
        } else if y0 + h > self.nav_scroll_px + status_top {
            self.nav_set_scroll(y0 + h - status_top, status_top);
        }
    }

    /// The row whose place is `loc`.
    pub fn nav_find_target_row(&self, loc: Option<&Location>) -> Option<usize> {
        self.nav_find_target(loc?).map(|(idx, _, _)| idx)
    }

    /// Paint the navigation pane (left border, background, items, right divider) down to `status_top`.
    #[allow(clippy::too_many_arguments)]
    pub fn paint_nav_pane(
        &mut self,
        canvas: &mut Canvas,
        loc: &Location,
        status_top: i32,
        nav_right: i32,
        sb_hover: HitPart,
        sb_dragging: bool,
        hover: &crate::hover::HoverEngine,
        dirty: Option<crate::hover::DirtyRect>,
    ) {
        use crate::hover::{HoverTarget, blend_rgb, draw as hdraw, rects_intersect};

        let pane_h = (status_top - NAV_TOP_Y).max(0);
        let divider_x = nav_right - 4;
        let body_y = NAV_TOP_Y + 1;
        let body_h = (pane_h - 1).max(0);

        let rows = self.tree.lock().map(|t| t.flatten()).unwrap_or_default();
        self.cached_is_item.clear();
        self.cached_is_item
            .extend(rows.iter().map(|r| matches!(r, VisibleNavRow::Item { .. })));

        let max_scroll = nav_max_scroll(rows.len(), status_top);
        self.nav_scroll_px = self.nav_scroll_px.clamp(0, max_scroll);
        let sb_w = if max_scroll > 0 {
            scrollbar::TRACK_SIZE
        } else {
            0
        };
        let content_right = divider_x - sb_w;

        // Compute Y repaint band: full pane when `dirty` is None, or row-aligned band when partial.
        let (clear_y0, clear_y1) = if let Some(d) = dirty {
            let mut y0 = d.1.max(body_y);
            let mut y1 = d.3.min(status_top);
            // Expand to full intersecting rows so no row is half-cleared or double-blended.
            for idx in 0..rows.len() {
                let ry0 = crate::density::nav_rows_top() + idx as i32 * crate::density::nav_row_h()
                    - self.nav_scroll_px;
                let ry1 = ry0 + crate::density::nav_row_h();
                if ry1 > d.1 && ry0 < d.3 {
                    y0 = y0.min(ry0.max(body_y));
                    y1 = y1.max(ry1.min(status_top));
                }
            }
            (y0, y1)
        } else {
            (body_y, status_top)
        };

        if dirty
            .is_none_or(|d| rects_intersect(d, (CONTENT_X, NAV_TOP_Y, nav_right, NAV_TOP_Y + 1)))
        {
            canvas.fill_rect(
                CONTENT_X,
                NAV_TOP_Y,
                nav_right - CONTENT_X,
                1,
                theme::HEADER_LINE,
            );
        }
        if clear_y0 < clear_y1 {
            let ch = clear_y1 - clear_y0;
            if dirty
                .is_none_or(|d| rects_intersect(d, (CONTENT_X, body_y, CONTENT_X + 2, status_top)))
            {
                canvas.fill_rect(CONTENT_X, clear_y0, 2, ch, NAV_LEFT_BORDER);
            }
            canvas.fill_rect(
                CONTENT_X + 2,
                clear_y0,
                (divider_x - (CONTENT_X + 2)).max(0),
                ch,
                theme::LIST_BG,
            );
            if dirty.is_none_or(|d| rects_intersect(d, (divider_x, body_y, nav_right, status_top)))
            {
                for (i, color) in DIVIDER_COLS.into_iter().enumerate() {
                    canvas.fill_rect(divider_x + i as i32, clear_y0, 1, ch, color);
                }
            }
        }
        let _ = body_h;

        let norm_loc = match loc {
            Location::ThisPc => Location::ThisPc,
            Location::Shell(s) => Location::Shell(s.to_lowercase()),
            Location::Folder(p) => Location::Folder(with_trailing_slash(p).to_lowercase()),
            Location::Search { .. } => Location::Search {
                root: String::new(),
                query: String::new(),
            },
        };

        let matches_location = |t: &Location| match (t, &norm_loc) {
            (Location::ThisPc, Location::ThisPc) => true,
            (Location::Shell(a), Location::Shell(b)) => a.eq_ignore_ascii_case(b),
            (Location::Folder(a), Location::Folder(b)) => a.to_lowercase() == *b,
            _ => false,
        };
        // A folder the tree does not show (a parent is collapsed or not listed) is marked on the
        // deepest visible row that contains it, like stock does.
        let ancestor_row = match &norm_loc {
            Location::Folder(path)
                if !rows.iter().any(|r| {
                    matches!(r, VisibleNavRow::Item { target: Some(t), .. } if matches_location(t))
                }) =>
            {
                crate::nav_tree::nearest_ancestor_row(&rows, path)
            }
            _ => None,
        };
        if self.nav_reveal {
            let marked = rows.iter().position(
                |r| matches!(r, VisibleNavRow::Item { target: Some(t), .. } if matches_location(t)),
            );
            if let Some(idx) = marked {
                self.nav_reveal = false;
                let through = matches!(norm_loc, Location::ThisPc)
                    .then(|| crate::nav_tree::nav_last_child(&rows, idx))
                    .flatten();
                self.nav_scroll_px = crate::nav_tree::nav_reveal_scroll(
                    self.nav_scroll_px,
                    idx,
                    through,
                    rows.len(),
                    max_scroll,
                    status_top,
                );
            }
        }
        for (idx, row) in rows.iter().enumerate() {
            let y0 = crate::density::nav_rows_top() + idx as i32 * crate::density::nav_row_h()
                - self.nav_scroll_px;
            // Content was laid out for 32 px rows; compact rows keep it centred.
            let yc = y0 + crate::density::nav_content_dy();
            let xo = crate::density::nav_content_dx();
            if y0 + crate::density::nav_row_h() <= clear_y0 {
                continue;
            }
            if y0 >= clear_y1 {
                break;
            }
            let row_clip_top = y0.max(body_y);
            let row_clip_bot = (y0 + crate::density::nav_row_h()).min(status_top);
            match row {
                VisibleNavRow::Separator => {
                    let sy = yc + 16;
                    if sy >= body_y && sy < status_top {
                        canvas.fill_rect(18, sy, (content_right - 26).max(0), 1, NAV_SEPARATOR);
                    }
                }
                VisibleNavRow::Item {
                    label,
                    target,
                    icon,
                    chevron,
                    indent,
                    pinned,
                    ..
                } => {
                    let selected =
                        target.as_ref().is_some_and(matches_location) || ancestor_row == Some(idx);
                    let ha = hover.alpha_for(HoverTarget::NavRow(idx));
                    let row_fill = if selected {
                        blend_rgb(theme::NAV_SELECTED, 0x3c3c3c, ha)
                    } else if ha > 0.0 {
                        blend_rgb(theme::LIST_BG, crate::hover::NAV_ROW_HOVER, ha)
                    } else {
                        theme::LIST_BG
                    };
                    if selected && ha == 0.0 {
                        if y0 >= body_y && y0 + crate::density::nav_row_h() <= status_top {
                            draw_nav_selection(
                                canvas,
                                10,
                                y0,
                                (content_right - 10).max(8),
                                crate::density::nav_row_h(),
                            );
                        } else {
                            canvas.fill_rect(
                                11,
                                row_clip_top,
                                (content_right - 12).max(4),
                                (row_clip_bot - row_clip_top).max(0),
                                theme::NAV_SELECTED,
                            );
                        }
                    } else if ha > 0.0 && !selected {
                        // Hover alone: stock's radius 2 rounded row, no border.
                        if y0 >= body_y && y0 + crate::density::nav_row_h() <= status_top {
                            hdraw::aa_rounded_rect(
                                canvas,
                                (
                                    10,
                                    y0,
                                    (content_right - 10).max(8) + 10,
                                    y0 + crate::density::nav_row_h(),
                                ),
                                row_fill,
                                theme::LIST_BG,
                                &hdraw::R2,
                            );
                        } else {
                            canvas.fill_rect(
                                11,
                                row_clip_top,
                                (content_right - 12).max(4),
                                (row_clip_bot - row_clip_top).max(0),
                                row_fill,
                            );
                        }
                    } else if selected {
                        if y0 >= body_y && y0 + crate::density::nav_row_h() <= status_top {
                            hdraw::nav_pill(
                                canvas,
                                10,
                                y0,
                                (content_right - 10).max(8),
                                crate::density::nav_row_h(),
                                theme::LIST_BG,
                                row_fill,
                            );
                        } else {
                            canvas.fill_rect(
                                11,
                                row_clip_top,
                                (content_right - 12).max(4),
                                (row_clip_bot - row_clip_top).max(0),
                                row_fill,
                            );
                        }
                    }

                    let bg_grey = row_fill & 0xff;
                    match if crate::density::nav_chevrons_visible() {
                        *chevron
                    } else {
                        Chevron::None
                    } {
                        Chevron::None => {}
                        Chevron::Collapsed => {
                            if yc + 11 >= body_y
                                && yc + 22 <= status_top
                                && 29 + indent <= content_right
                            {
                                draw_chevron(
                                    canvas,
                                    22 + indent + xo,
                                    yc + 11,
                                    &CHEVRON_RIGHT,
                                    0xd9,
                                    bg_grey,
                                );
                            }
                        }
                        Chevron::Expanded => {
                            if yc + 12 >= body_y
                                && yc + 19 <= status_top
                                && 30 + indent <= content_right
                            {
                                draw_chevron(
                                    canvas,
                                    20 + indent + xo,
                                    yc + 12,
                                    &CHEVRON_DOWN,
                                    0xff,
                                    bg_grey,
                                );
                            }
                        }
                    }

                    let hdc = canvas.hdc();
                    if let Some(ic) = icon
                        && yc + 8 >= body_y
                        && yc + 24 <= status_top
                        && 42 + indent + xo + 16 <= content_right
                    {
                        draw_icon(ic, hdc, 42 + indent + xo, yc + 8, false);
                    }

                    let text_x = 63 + indent + xo;
                    let text_right = if *pinned {
                        content_right - 18
                    } else {
                        content_right - 5
                    };
                    if text_right > text_x + 4 {
                        let fitted = self.text.fit_end_ellipsis(label, text_right - text_x);
                        self.text.draw_clipped(
                            hdc,
                            text_x,
                            yc + 8,
                            &fitted,
                            theme::TEXT_PRIMARY,
                            (text_x, row_clip_top, text_right, row_clip_bot),
                        );
                    }

                    if *pinned && yc + 11 >= body_y && yc + 22 <= status_top {
                        let pin_x = content_right - 14;
                        if pin_x > 10 {
                            if ha == 0.0 {
                                let pin = if selected {
                                    &PIN_SELECTED
                                } else {
                                    &PIN_UNSELECTED
                                };
                                draw_sprite_11(canvas, pin_x, yc + 11, pin);
                            } else {
                                hdraw::pin_on_bg(
                                    canvas,
                                    pin_x,
                                    yc + 11,
                                    &PIN_UNSELECTED,
                                    theme::LIST_BG,
                                    row_fill,
                                );
                            }
                        }
                    }
                }
            }
        }

        if max_scroll > 0
            && let Some(geom) = self.nav_scrollbar_geom(
                nav_right,
                status_top,
                sb_hover != HitPart::None || sb_dragging,
            )
            && dirty.is_none_or(|d| {
                let tr = geom.track;
                rects_intersect(d, (tr.x, tr.y, tr.x + tr.w, tr.y + tr.h))
            })
        {
            scrollbar::paint_scrollbar(canvas, &geom, sb_hover, sb_dragging);
        }
    }

    /// Paint the empty-folder (or no-search-results) message centered horizontally across the
    /// list pane. Stock draws it white, ten pixels below the top of the rows (measured 2026-12-19
    /// in Details and in search results).
    pub fn paint_empty_message(
        &self,
        canvas: &mut Canvas,
        layout: crate::view::Layout,
        is_details: bool,
        no_results: bool,
    ) {
        let msg = if no_results {
            "Es wurden keine Suchergebnisse gefunden."
        } else {
            "Dieser Ordner ist leer."
        };
        let w = self.text.width(msg);
        let x = layout.left + ((layout.right - layout.left) - w).max(0) / 2;
        let y = if is_details {
            crate::view::ROWS_TOP + 10
        } else {
            crate::view_modes::ITEMS_TOP + 10
        };
        if y + 18 <= layout.bottom && layout.right - layout.left > 40 {
            self.text.draw(canvas.hdc(), x, y, msg, theme::TEXT_PRIMARY);
        }
    }

    /// Paint the bottom status bar from `CONTENT_X` to `right`, `STATUS_H` tall ending at `bottom`.
    #[allow(clippy::too_many_arguments)]
    pub fn paint_status_bar(
        &self,
        canvas: &mut Canvas,
        right: i32,
        bottom: i32,
        (item_count, selected_count, selected_bytes): (usize, usize, Option<u64>),
        view_mode: crate::settings::ViewMode,
        // Stock shows no view buttons on `Start`.
        view_buttons: bool,
        hover: &crate::hover::HoverEngine,
    ) {
        use crate::hover::{HoverTarget, blend_rgb};
        let h = crate::frame::STATUS_H;
        let top = bottom - h;
        canvas.fill_rect(CONTENT_X, top, right - CONTENT_X, h, theme::STATUS_BG);

        let hdc = canvas.hdc();
        let text_y = top + STATUS_TEXT_Y_OFF;
        let items_label = if item_count == 1 {
            "1 Element".to_string()
        } else {
            format!("{} Elemente", grouped_count(item_count))
        };
        let mut x = 22;
        self.text
            .draw(hdc, x, text_y, &items_label, theme::TEXT_SECONDARY);
        x += self.text.width(&items_label) + 10;
        canvas.fill_rect(x, top + 6, 1, 12, STATUS_SEPARATOR);
        x += 11;

        // Two view-mode buttons on the right.
        let btn1_x = right - 52; // 1858 in 1910
        if selected_count > 0 {
            // One text run like stock's "1 Element ausgewählt (10 Bytes)" (measured 2026-12-20):
            // the size of the selected files sits in brackets behind the count, then one separator.
            let mut sel_label = if selected_count == 1 {
                "1 Element ausgewählt".to_string()
            } else {
                format!("{} Elemente ausgewählt", grouped_count(selected_count))
            };
            if let Some(bytes) = selected_bytes {
                sel_label.push_str(&format!(" ({})", reforge_shell::size(bytes)));
            }
            let sel_label = self
                .text
                .fit_end_ellipsis(&sel_label, (btn1_x - x - 8 - 11).max(0));
            self.text
                .draw(hdc, x, text_y, &sel_label, theme::TEXT_SECONDARY);
            x += self.text.width(&sel_label) + 10;
            canvas.fill_rect(x, top + 6, 1, 12, STATUS_SEPARATOR);
        }

        if view_buttons && btn1_x > x + 8 {
            // Only two views have a pressed button in stock (Details and Large icons, checked on
            // all eight views); the pressed one does not react to the pointer and its icon sits
            // one pixel right and down. The other one gets a 1 px `#c3c3c3` ring on hover.
            let details_pressed = view_mode == crate::settings::ViewMode::Details;
            let large_pressed = view_mode == crate::settings::ViewMode::LargeIcons;
            if details_pressed {
                canvas.fill_rect(btn1_x, top, 24, h, VIEW_BTN_BOX_FILL);
                canvas.stroke_rect(btn1_x, top, 24, h, VIEW_BTN_BOX_BORDER);
                draw_sprite_16(canvas, btn1_x + 5, top + 5, &VIEW_DETAILS_SPRITE);
            } else {
                let ha = hover.alpha_for(HoverTarget::StatusViewBtn(0));
                if ha > 0.0 {
                    let ring = blend_rgb(theme::STATUS_BG, 0xc3c3c3, ha);
                    canvas.stroke_rect(btn1_x, top, 24, h, ring);
                }
                draw_sprite_16(canvas, btn1_x + 4, top + 4, &VIEW_DETAILS_IDLE);
            }
            if large_pressed {
                canvas.fill_rect(btn1_x + 24, top, 24, h, VIEW_BTN_BOX_FILL);
                canvas.stroke_rect(btn1_x + 24, top, 24, h, VIEW_BTN_BOX_BORDER);
                draw_sprite_16(canvas, btn1_x + 29, top + 5, &VIEW_ICONS_PRESSED);
            } else {
                let ha = hover.alpha_for(HoverTarget::StatusViewBtn(1));
                if ha > 0.0 {
                    let ring = blend_rgb(theme::STATUS_BG, 0xc3c3c3, ha);
                    canvas.stroke_rect(btn1_x + 24, top, 24, h, ring);
                }
                draw_sprite_16(canvas, btn1_x + 28, top + 4, &VIEW_ICONS_SPRITE);
            }
        }
    }
}

/// Draw the 263x32 navigation pane selection pill with antialiased 1 px outer edge.
fn draw_nav_selection(canvas: &mut Canvas, x: i32, y: i32, w: i32, h: i32) {
    canvas.fill_rect(x + 1, y + 1, w - 2, h - 2, theme::NAV_SELECTED);
    canvas.fill_rect(x + 2, y, w - 4, 1, 0x2a2a2a);
    canvas.fill_rect(x + 2, y + h - 1, w - 4, 1, 0x2a2a2a);
    canvas.fill_rect(x, y + 2, 1, h - 4, 0x2a2a2a);
    canvas.fill_rect(x + w - 1, y + 2, 1, h - 4, 0x2a2a2a);
    for (cx, cy, c) in [
        (x, y, 0x1e1e1e),
        (x + 1, y, 0x282828),
        (x, y + 1, 0x282828),
        (x + 1, y + 1, 0x313131),
        (x + w - 1, y, 0x1e1e1e),
        (x + w - 2, y, 0x282828),
        (x + w - 1, y + 1, 0x282828),
        (x + w - 2, y + 1, 0x313131),
        (x, y + h - 1, 0x1e1e1e),
        (x + 1, y + h - 1, 0x282828),
        (x, y + h - 2, 0x282828),
        (x + 1, y + h - 2, 0x313131),
        (x + w - 1, y + h - 1, 0x1e1e1e),
        (x + w - 2, y + h - 1, 0x282828),
        (x + w - 1, y + h - 2, 0x282828),
        (x + w - 2, y + h - 2, 0x313131),
    ] {
        canvas.fill_rect(cx, cy, 1, 1, c);
    }
}

fn draw_chevron<const W: usize, const H: usize>(
    canvas: &mut Canvas,
    x: i32,
    y: i32,
    sprite: &[[u8; W]; H],
    fg: u32,
    bg_grey: u32,
) {
    let span = fg - 0x19;
    for (r, row) in sprite.iter().enumerate() {
        for (c, &v) in row.iter().enumerate() {
            let v = v as u32;
            if v != 0x19 {
                let g = if bg_grey == 0x19 {
                    v
                } else {
                    (fg * (v - 0x19) + bg_grey * (fg - v) + span / 2) / span
                };
                canvas.fill_rect(x + c as i32, y + r as i32, 1, 1, g << 16 | g << 8 | g);
            }
        }
    }
}

fn draw_sprite_11(canvas: &mut Canvas, x: i32, y: i32, sprite: &[[u32; 11]; 11]) {
    for (r, row) in sprite.iter().enumerate() {
        for (c, &rgb) in row.iter().enumerate() {
            canvas.fill_rect(x + c as i32, y + r as i32, 1, 1, rgb);
        }
    }
}

// The reference sprites have opposite states. Stock uses the same eight shade pairs
// for both, measured by comparing the Large icons and Details status bars.
const VIEW_DETAILS_IDLE: [[u32; 16]; 16] = change_button_state(VIEW_DETAILS_SPRITE);
const VIEW_ICONS_PRESSED: [[u32; 16]; 16] = change_button_state(VIEW_ICONS_SPRITE);
const fn change_button_state(mut sprite: [[u32; 16]; 16]) -> [[u32; 16]; 16] {
    let mut i = 0;
    while i < 256 {
        let c = &mut sprite[i / 16][i % 16];
        *c = match *c {
            0xc2c0c0 => 0xb9b7b7,
            0xb9b7b7 => 0xc2c0c0,
            0x181818 => 0x171717,
            0x171717 => 0x181818,
            0xbababa => 0xaeaeae,
            0xaeaeae => 0xbababa,
            0x797979 => 0x575757,
            0x575757 => 0x797979,
            0xb4b2b2 => 0xa5a3a3,
            0xa5a3a3 => 0xb4b2b2,
            0xb2b2b2 => 0xa3a3a3,
            0xa3a3a3 => 0xb2b2b2,
            0x797777 => 0x575555,
            0x575555 => 0x797777,
            0xb2b1b1 => 0xa3a2a2,
            0xa3a2a2 => 0xb2b1b1,
            other => other,
        };
        i += 1;
    }
    sprite
}

fn draw_sprite_16(canvas: &mut Canvas, x: i32, y: i32, sprite: &[[u32; 16]; 16]) {
    for (r, row) in sprite.iter().enumerate() {
        for (c, &rgb) in row.iter().enumerate() {
            canvas.fill_rect(x + c as i32, y + r as i32, 1, 1, rgb);
        }
    }
}
