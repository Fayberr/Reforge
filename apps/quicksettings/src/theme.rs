//! Visual palette and layout metrics for the dark German Windows 11 Quick Settings flyout.
//!
//! Every value of the main view was sampled from `references/quicksettings/dark-de-main.png`
//! (stock `Win+A`, Windows 11 26H2, dark, 100 percent scale). The stock surface carries acrylic
//! noise of about +/-2 levels, so surfaces use the median of the sampled area.

/// Colors and pixel metrics of the dark Quick Settings flyout.
pub struct QsTheme;

impl QsTheme {
    // Window chrome and surfaces
    pub const SURFACE_BG: u32 = 0x292929;
    pub const OUTER_BORDER: u32 = 0x2F2F2F;
    pub const FOOTER_BG: u32 = 0x212121;
    pub const GRID_DIVIDER: u32 = 0x3A3A3A;
    pub const FOOTER_DIVIDER: u32 = 0x1D1D1D;
    pub const DIVIDER: u32 = 0x3A3A3A;
    pub const WINDOW_RADIUS: f32 = 9.0;

    // Tiles
    pub const TILE_BG: u32 = 0x353535;
    pub const TILE_HOVER: u32 = 0x3F3F3F;
    pub const TILE_BORDER: u32 = 0x444444;
    pub const TILE_BORDER_TOP: u32 = 0x484848;
    pub const ACCENT: u32 = 0x4CC2FF;
    pub const ACCENT_HOVER: u32 = 0x48B2E9;
    pub const ACCENT_BORDER: u32 = 0x5AC7FF;
    pub const ACCENT_BORDER_BOTTOM: u32 = 0x42A7DC;
    pub const ACCENT_FG: u32 = 0x000000;
    pub const FOCUS_RING: u32 = 0xFFFFFF;

    // Rows and icon buttons
    pub const ROW_HOVER: u32 = 0x3A3A3A;
    pub const ROW_SELECTED: u32 = 0x343C43;
    pub const ICON_BTN_HOVER: u32 = 0x383838;

    // Sliders
    pub const SLIDER_TRACK: u32 = 0x9A9A9A;
    pub const SLIDER_FILL: u32 = 0x4CC2FF;
    pub const SLIDER_THUMB_RING: u32 = 0x454545;
    pub const SLIDER_DOT: u32 = 0x4CC2FF;
    pub const SLIDER_DISABLED: u32 = 0x505050;

    // Pager on the right edge
    pub const PIP: u32 = 0x9E9E9E;
    pub const PIP_HOVER: u32 = 0xD0D0D0;

    // Text and status dots
    pub const TEXT_PRIMARY: u32 = 0xFFFFFF;
    pub const TEXT_SECONDARY: u32 = 0xCCCCCC;
    pub const TEXT_MUTED: u32 = 0x999999;
    pub const STATUS_GREEN: u32 = 0x6CCB5F;
    pub const STATUS_GREY: u32 = 0x6E6E6E;

    // Flyout geometry
    pub const FLYOUT_W: i32 = 360;
    pub const FLYOUT_H: i32 = 335;
    /// Gap to the right edge of the work area, and to a work area bottom above the monitor edge.
    pub const FLYOUT_MARGIN: i32 = 12;
    /// Gap to the monitor bottom when the work area reaches it (12 px above a 48 px taskbar).
    pub const FLYOUT_MARGIN_FULL_WORKAREA: i32 = 60;
    pub const PAD_X: i32 = 24;
    pub const GRID_DIVIDER_Y: i32 = 213;
    pub const FOOTER_DIVIDER_Y: i32 = 286;
    pub const FOOTER_H: i32 = 48;

    // 3x2 quick action tile grid (24 + 96 + 12 + 96 + 12 + 96 + 24 = 360)
    pub const TILE_W: i32 = 96;
    pub const TILE_PILL_H: i32 = 48;
    pub const TILE_GAP_X: i32 = 12;
    pub const TILE_ROW0_Y: i32 = 23;
    pub const TILE_ROW1_Y: i32 = 119;
    pub const TILE_CHEVRON_W: i32 = 48;
    pub const TILE_RADIUS: f32 = 5.25;
    pub const FOCUS_RADIUS: f32 = 8.25;
    pub const CAPTION_LINE_H: i32 = 16;

    // Pager geometry
    pub const PAGER_CX: i32 = 347;
    pub const PIP0_CY: f32 = 101.0;
    pub const PIP1_CY: f32 = 113.0;
    pub const PIP_ACTIVE_R: f32 = 2.9;
    pub const PIP_R: f32 = 1.95;

    // Sliders
    pub const VOLUME_CENTER_Y: i32 = 251;
    pub const BRIGHTNESS_CENTER_Y: i32 = 143;
    pub const SLIDER_X0: i32 = 57;
    pub const SLIDER_X1: i32 = 301;
    pub const SLIDER_TRACK_H: i32 = 4;
    pub const SLIDER_THUMB_R: f32 = 9.3;
    pub const SLIDER_DOT_R: f32 = 5.1;
    /// The thumb stays inside the track: its center travels `x0 + 9 ..= x1 - 9`.
    pub const SLIDER_THUMB_INSET: i32 = 9;

    // Subpage header and footer link
    pub const SUB_HEADER_H: i32 = 48;
    pub const SUB_FOOTER_LINK_H: i32 = 48;
    pub const ROW_RADIUS: f32 = 4.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_geometry_fits_flyout_exactly() {
        let total = QsTheme::PAD_X * 2 + QsTheme::TILE_W * 3 + QsTheme::TILE_GAP_X * 2;
        assert_eq!(total, QsTheme::FLYOUT_W);
        assert_eq!(
            QsTheme::FOOTER_DIVIDER_Y + QsTheme::FOOTER_H + 1,
            QsTheme::FLYOUT_H
        );
        assert_eq!((QsTheme::FLYOUT_W, QsTheme::FLYOUT_H), (360, 335));
    }

    #[test]
    fn no_em_dash_in_theme() {
        assert!(!include_str!("theme.rs").contains('\u{2014}'));
    }
}
