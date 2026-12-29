//! Drawing for Reforge windows.
//!
//! Decided from measurements (docs/EXPERIMENTS.md): a window is painted into one memory bitmap and
//! shown with a single copy, and list and navigation text is drawn with classic GDI ClearType
//! plus the font's kerning pairs, which reproduces the Windows 11 Explorer text pixel for pixel.

/// Colors measured from `references/explorer/dark-de-1919x1079.png`, as 0xRRGGBB.
pub mod theme {
    pub const LIST_BG: u32 = 0x191919;
    pub const TEXT_PRIMARY: u32 = 0xFFFFFF;
    /// Date, type, size and column header text.
    pub const TEXT_SECONDARY: u32 = 0xDEDEDE;
    pub const SELECTION_FILL: u32 = 0x505050;
    pub const SELECTION_BORDER: u32 = 0xC3C3C3;
    /// Line between the command bar and the column header.
    pub const HEADER_LINE: u32 = 0x3A3A3A;
    pub const HEADER_DIVIDER: u32 = 0x636363;
    pub const INPUT_BG: u32 = 0x2C2C2C;
    pub const STATUS_BG: u32 = 0x1C1C1C;
    pub const NAV_SELECTED: u32 = 0x333333;
    pub const TAB_ACTIVE: u32 = 0x1F1F1F;
}

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
pub mod modern_text;
#[cfg(windows)]
pub use modern_text::ModernText;

pub mod text_surface;
pub use text_surface::TextSurface;
