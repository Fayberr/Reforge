//! Pixel-measured dark Windows 11 Photos theme tokens (`references/photos/dark-de-viewer.png`).

/// Measured colors and geometry for stock Windows 11 Photos dark mode (`1906x1052`).
pub struct PhotosTheme;

impl PhotosTheme {
    pub const CHROME_BG: u32 = 0x202020;
    pub const CANVAS_BG: u32 = 0x202020;
    pub const BOTTOM_BAR_BG: u32 = 0x272727;
    pub const EDIT_BAR_BG: u32 = 0x242424;
    pub const PANEL_BG: u32 = 0x1f1f1f;

    pub const PILL_BG: u32 = 0x2d2d2d;
    /// 1 px outline of the resting Bearbeiten and Öffnen mit pills.
    pub const PILL_EDGE: u32 = 0x303030;
    pub const PILL_HOVER: u32 = 0x383838;
    pub const PILL_BORDER: u32 = 0x3d3d3d;
    pub const ZOOM_PILL_BG: u32 = 0x343434;
    pub const ZOOM_PILL_EDGE: u32 = 0x373737;
    pub const ZOOM_PILL_TOP: u32 = 0x3b3b3b;

    pub const BUTTON_HOVER: u32 = 0x2c2c2c;
    pub const BUTTON_ACTIVE: u32 = 0x353535;
    pub const DIVIDER: u32 = 0x2d2d2d;
    pub const BOTTOM_SEP: u32 = 0x3a3a3a;

    pub const SLIDER_TRACK: u32 = 0x9d9d9d;
    /// Thumb center distance from the ends of the slider track.
    pub const SLIDER_INSET: f32 = 10.0;
    pub const SLIDER_THUMB_RING: u32 = 0x454545;
    pub const ACCENT: u32 = 0x4cc2ff;

    pub const TEXT_PRIMARY: u32 = 0xffffff;
    pub const TEXT_MUTED: u32 = 0xcecece;
    pub const TEXT_ZOOM: u32 = 0xd1d1d1;
    pub const TEXT_DISABLED: u32 = 0x6d6d6d;

    pub const TOP_BAR_H: i32 = 48;
    pub const EDIT_BAR_H: i32 = 44;
    pub const BOTTOM_BAR_H: i32 = 33;
    pub const FILMSTRIP_H: i32 = 76;
    pub const INFO_PANE_W: i32 = 300;
    pub const CANVAS_MARGIN: i32 = 0;
    /// Space kept free around the image while cropping.
    pub const CROP_MARGIN: i32 = 24;

    pub const CAPTION_W: i32 = 138;
    pub const FILM_THUMB_W: i32 = 64;
    pub const FILM_THUMB_H: i32 = 48;
    pub const FILM_THUMB_GAP: i32 = 8;

    pub const TOP_BTN_W: i32 = 36;
    pub const TOP_BTN_H: i32 = 32;
    pub const TOP_BTN_PITCH: i32 = 44;

    pub const BOTTOM_BTN_W: i32 = 32;
    pub const BOTTOM_BTN_H: i32 = 27;

    pub const NAV_ARROW_W: i32 = 38;
    pub const NAV_ARROW_H: i32 = 52;
    pub const NAV_ARROW_MARGIN: i32 = 16;
    pub const NAV_EDGE_REVEAL_PX: i32 = 96;
}
