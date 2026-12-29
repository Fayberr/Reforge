//! Measured dark Windows 11 Media Player theme tokens and geometry constants.
//! Values are derived directly from `references/player/dark-de-player.png` (2560x1440, 100% DPI).

/// Visual palette and layout measurements matching stock Windows 11 Media Player.
pub struct PlayerTheme;

impl PlayerTheme {
    /// Pure black stage backing for aspect-ratio letterboxing.
    pub const STAGE_BG: u32 = 0x000000;
    /// Translucent overlay tint measured from stock top (`y=0..31`) and bottom (`y=1324..1439`)
    /// bars (`#1c1c1c` blended at ~70% opacity directly over video pixels).
    pub const OVERLAY_COLOR: u32 = 0x1c1c1c;
    pub const OVERLAY_TOP_ALPHA: f32 = 0.70;
    pub const OVERLAY_BOT_ALPHA: f32 = 0.70;
    /// Subtle 1 px feathered transition above the bottom overlay (matches stock `y=1323`).
    pub const OVERLAY_EDGE_ALPHA: f32 = 0.098;

    /// Solid surfaces used by side info pane and flyout menus.
    pub const INFO_BG: u32 = 0x1f1f1f;
    pub const MENU_BG: u32 = 0x2c2c2c;
    pub const BUTTON_HOVER: u32 = 0x383838;
    pub const BUTTON_ACTIVE: u32 = 0x424242;
    pub const DIVIDER: u32 = 0x2d2d2d;

    /// Signature stock Media Player orange-coral seekbar & active state accent (`#ff8232`).
    pub const ACCENT: u32 = 0xff8232;
    pub const ACCENT_HOVER: u32 = 0xff9a57;
    /// Inner gradient ring color measured from stock Play/Pause button (`#ed7525`).
    pub const PLAY_RING_INNER: u32 = 0xed7525;
    /// Outer crisp ring color measured from stock Play/Pause button (`#ffffff`).
    pub const PLAY_RING_OUTER: u32 = 0xffffff;
    /// Unfilled seekbar track color (`#ffffff` blended over overlay).
    pub const TRACK_BG: u32 = 0xffffff;
    pub const TRACK_FILL_ALPHA: f32 = 0.545;

    pub const TEXT_PRIMARY: u32 = 0xffffff;
    pub const TEXT_MUTED: u32 = 0xe6e6e6;
    pub const TEXT_DISABLED: u32 = 0x707070;

    /// Stock subtitle pill backdrop (`rgba(0, 0, 0, 0.68)`).
    pub const SUBTITLE_BG: u32 = 0x000000;
    pub const SUBTITLE_ALPHA: f32 = 0.68;

    /// Measured overlay bar heights (100% DPI).
    pub const TOP_BAR_H: i32 = 32;
    pub const BOTTOM_BAR_H: i32 = 116;
    pub const MINI_BOTTOM_BAR_H: i32 = 56;
    pub const INFO_PANE_W: i32 = 280;

    /// Seekbar row geometry inside the bottom bar (`y = bottom_y + 16`, 4 px tall).
    pub const SEEK_OFFSET_Y: i32 = 16;
    pub const SEEK_TRACK_H: i32 = 4;
    pub const SEEK_LEFT_PAD: i32 = 77;
    pub const SEEK_RIGHT_PAD: i32 = 77;
    pub const TRACK_HIT_H: i32 = 18;

    /// Transport controls row geometry (`center y = bottom_y + 74`).
    pub const CONTROLS_OFFSET_Y: i32 = 74;
    pub const CTRL_BTN_W: i32 = 40;
    pub const CTRL_BTN_H: i32 = 40;
    pub const CTRL_STEP: i32 = 44;
    pub const PLAY_DIAMETER: i32 = 56;
    pub const PLAY_SIDE_OFFSET: i32 = 51;

    /// Inline translucent volume slider flyout above the Volume button.
    pub const VOL_FLYOUT_W: i32 = 168;
    pub const VOL_FLYOUT_H: i32 = 44;

    /// Mini-Player (Picture-in-Picture `HWND_TOPMOST`) default size.
    pub const MINI_W: i32 = 480;
    pub const MINI_H: i32 = 270;

    /// Overlay inactivity auto-hide delay during playback (ms).
    pub const AUTO_HIDE_MS: u32 = 2500;
}
