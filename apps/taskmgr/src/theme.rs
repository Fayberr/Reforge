//! Measured Windows 11 dark-mode German Task Manager colors and geometry constants.
//!
//! All values match `docs/experiments/taskmgr-reference-2026-12-21.md`, sampled from stock
//! `Taskmgr.exe` on Windows 11 26H2 (build 26300.10251, 96 DPI, dark theme, `de-DE`).

/// Chrome, title strip, and navigation rail background (solid dark Mica fallback).
pub const CHROME_BG: u32 = 0x202020;
/// Main content panel surface.
pub const PANEL_BG: u32 = 0x191919;
/// Anti-aliased seam and rounded top-left corner edge between nav rail and panel.
pub const PANEL_CORNER_AA: u32 = 0x1D1D1D;
/// Search input fill.
pub const SEARCH_BG: u32 = 0x2D2D2D;
/// Search input top border.
pub const SEARCH_BORDER_TOP: u32 = 0x353535;
/// Search input side and bottom border.
pub const SEARCH_BORDER_SIDE: u32 = 0x303030;
/// Active navigation item pill fill.
pub const NAV_ACTIVE_BG: u32 = 0x2D2D2D;
/// Active navigation vertical accent pill.
pub const ACCENT_BLUE: u32 = 0x4CC2FF;
/// Divider between command bar and column header.
pub const CMD_DIVIDER: u32 = 0x2C2C2C;
/// Soft end-cap pixel for vertical command-bar dividers (`y=61`, `y=92`).
pub const CMD_DIVIDER_TIP: u32 = 0x272727;
/// Shadow line directly under `CMD_DIVIDER`.
pub const CMD_DIVIDER_SHADOW: u32 = 0x202020;
/// Divider between header and grid and between non-heatmap columns.
pub const TABLE_DIVIDER: u32 = 0x2D2D2D;
/// Vertical divider between heatmap columns (Level 0).
pub const HEATMAP_DIVIDER: u32 = 0x29323F;
/// Vertical divider between Level 1+ heatmap columns (Users tab reference).
pub const USERS_HEATMAP_DIVIDER_L1: u32 = 0x233C5F;
/// Services tab body vertical divider left pixel (`x - 1`).
pub const SERVICES_BODY_DIVIDER_L: u32 = 0x3B3B3B;
/// Services tab body vertical divider right pixel (`x`).
pub const SERVICES_BODY_DIVIDER_R: u32 = 0x17202A;
/// Focused or active column header fill.
pub const HEADER_ACTIVE_BG: u32 = 0x272727;
/// Crisp focus rectangle border around the focused Processes column header.
pub const HEADER_FOCUS_BORDER: u32 = 0xFFFFFF;
/// Vertical scrollbar track background.
pub const SCROLLBAR_TRACK: u32 = 0x171717;
/// Active selector card fill on the Performance page.
pub const PERF_CARD_ACTIVE: u32 = 0x272727;
/// Interior of the sidebar sparkline boxes.
pub const PERF_THUMB_BG: u32 = 0x292929;
/// Performance chart grid lines.
pub const PERF_GRID: u32 = 0x2C2C2C;
/// Performance chart and mini sparkline muted outer border (measured `#757575`).
pub const PERF_BORDER: u32 = 0x757575;
/// Performance curve stroke color.
pub const PERF_STROKE: u32 = 0x5C9EFA;
/// Performance curve area fill color.
pub const PERF_FILL: u32 = 0x0F1D34;
/// Network sparkline and curve stroke color (muted magenta matching stock Ethernet card).
pub const PERF_NET_STROKE: u32 = 0xD169A0;
/// Network sparkline and curve area fill color.
pub const PERF_NET_FILL: u32 = 0x2B1722;
/// Settings page card background and border.
pub const SETTINGS_CARD_BG: u32 = 0x242424;
pub const SETTINGS_CARD_BORDER: u32 = 0x353535;
pub const SETTINGS_TOGGLE_OFF: u32 = 0x3A3A3A;
/// Details tab column header vertical divider ticks.
pub const DETAILS_HEADER_DIVIDER: u32 = 0x636363;
/// Selected row background fill.
pub const ROW_SELECTED_BG: u32 = 0x2E2E2E;
/// Subtle hover fill for buttons and controls.
pub const BUTTON_HOVER_BG: u32 = 0x2C2C2C;
/// Primary white text.
pub const TEXT_PRIMARY: u32 = 0xFFFFFF;
/// Window title text color (active window, matching 6 of 7 reference captures).
pub const TEXT_TITLE: u32 = 0xFEFEFE;
/// Title bar caption button icon color (measured `#797979` across all 7 stock captures).
pub const TEXT_CAPTION: u32 = 0x797979;
/// Search placeholder text color.
pub const TEXT_PLACEHOLDER: u32 = 0xCECECE;
/// Disabled command bar button text color.
pub const TEXT_DISABLED: u32 = 0x6D6D6D;
/// Muted header label and status text color.
pub const TEXT_MUTED: u32 = 0xCDCDCD;
/// Dark-mode hyperlink accent color (App History reset link, measured `#99EBFF`).
pub const HYPERLINK_BLUE: u32 = 0x99EBFF;
/// Efficiency mode leaf icon color.
pub const EFFICIENCY_LEAF: u32 = 0x6CCB5F;

/// Heatmap bucket colors (0..=4).
///
/// Levels 0 (`#11243E`) and 1 (`#08336E`) are directly measured from stock `Taskmgr.exe` captures.
/// Levels 2, 3, and 4 were not triggered during reference capture and are interpolated darker
/// progressive blues above the observed Level 1 color.
pub const HEATMAP_LEVEL_0: u32 = 0x11243E;
pub const HEATMAP_LEVEL_1: u32 = 0x08336E;
pub const HEATMAP_LEVEL_2: u32 = 0x094494;
pub const HEATMAP_LEVEL_3: u32 = 0x0A57BC;
pub const HEATMAP_LEVEL_4: u32 = 0x0D6CE0;

/// Map a heatmap intensity bucket (`0..=4`) to its cell background color.
pub fn heat_color(level: u8) -> u32 {
    match level {
        0 => HEATMAP_LEVEL_0,
        1 => HEATMAP_LEVEL_1,
        2 => HEATMAP_LEVEL_2,
        3 => HEATMAP_LEVEL_3,
        _ => HEATMAP_LEVEL_4,
    }
}

/// Top title and search bar height inside the client area.
pub const TOP_BAR_H: i32 = 52;
/// Search box width and height.
pub const SEARCH_W: i32 = 427;
pub const SEARCH_H: i32 = 32;
/// Navigation rail widths.
pub const NAV_W_EXPANDED: i32 = 240;
pub const NAV_W_COLLAPSED: i32 = 48;
/// Navigation item dimensions.
pub const NAV_ITEM_H: i32 = 36;
pub const NAV_ITEM_PITCH: i32 = 40;
pub const NAV_ITEM_X: i32 = 4;
pub const NAV_ITEM_TEXT_X: i32 = 48;
pub const NAV_ITEM_ICON_X: i32 = 16;
pub const HAMBURGER_TOP_OFFSET: i32 = 6;
pub const HAMBURGER_W: i32 = 32;
pub const HAMBURGER_H: i32 = 36;
pub const NAV_ITEMS_TOP_OFFSET: i32 = 46;
pub const NAV_FOOTER_BOTTOM_MARGIN: i32 = 6;
pub const NAV_ACCENT_W: i32 = 3;
pub const NAV_ACCENT_H: i32 = 16;
/// Main panel rounded top-left corner radius.
pub const PANEL_RADIUS: i32 = 8;
/// Command bar height.
pub const CMD_BAR_H: i32 = 48;
/// Width of an icon-only command button on narrow windows.
pub const CMD_ICON_W: i32 = 32;
/// Processes tab column header height.
pub const PROC_HEADER_H: i32 = 51;
/// Processes tab group section header height (`Apps (N)`, `Hintergrundprozesse (N)`).
pub const PROC_GROUP_H: i32 = 38;
/// Processes tab row height.
pub const PROC_ROW_H: i32 = 28;
/// Details tab column header height.
pub const DETAILS_HEADER_H: i32 = 24;
/// Details tab row height.
pub const DETAILS_ROW_H: i32 = 25;
/// Startup tab banner height above the column header (`y=99..151` -> header starts at `y=151`).
pub const STARTUP_BANNER_H: i32 = 48;
/// Startup tab column header height (`dark-de-startup.png`).
pub const STARTUP_HEADER_H: i32 = 34;
/// Startup tab row height (`dark-de-startup.png`).
pub const STARTUP_ROW_H: i32 = 28;
/// App History tab banner height above the column header (`y=99..160` -> header starts at `y=160`).
pub const APP_HISTORY_BANNER_H: i32 = 57;
/// App History tab column header height (`dark-de-apphistory.png`).
pub const APP_HISTORY_HEADER_H: i32 = 34;
/// App History tab row height (`dark-de-apphistory.png`).
pub const APP_HISTORY_ROW_H: i32 = 28;
/// Users tab column header height (`dark-de-users.png`).
pub const USERS_HEADER_H: i32 = 49;
/// Users tab row height (`dark-de-users.png`).
pub const USERS_ROW_H: i32 = 28;
/// Services tab column header height (`dark-de-services.png`).
pub const SERVICES_HEADER_H: i32 = 24;
/// Services tab row height (`dark-de-services.png`).
pub const SERVICES_ROW_H: i32 = 25;
/// Vertical scrollbar track width.
pub const SCROLLBAR_W: i32 = 17;

/// Measured Processes tab column widths.
pub const PROC_COL_NAME_W: i32 = 234;
pub const PROC_COL_STATUS_W: i32 = 120;
pub const PROC_COL_GPU_W: i32 = 73;
pub const PROC_COL_CPU_W: i32 = 73;
pub const PROC_COL_MEM_W: i32 = 73;
pub const PROC_COL_DISK_W: i32 = 73;
pub const PROC_COL_NET_W: i32 = 73;

pub const PROC_COL_WIDTHS: [i32; 7] = [
    PROC_COL_NAME_W,
    PROC_COL_STATUS_W,
    PROC_COL_GPU_W,
    PROC_COL_CPU_W,
    PROC_COL_MEM_W,
    PROC_COL_DISK_W,
    PROC_COL_NET_W,
];

/// Minimum and maximum draggable Processes column widths.
pub const PROC_COL_MIN_W: i32 = 48;
pub const PROC_COL_MAX_W: i32 = 520;

pub const PROC_COL_LABELS: [&str; 7] = [
    "Name",
    "Status",
    "GPU",
    "CPU",
    "Arbeitsspeicher",
    "Datentr\u{00E4}ger",
    "Netzwerk",
];

/// Measured Details tab column widths matching `dark-de-details.png`
/// (`Beschreibung` takes remaining width).
pub const DETAILS_COL_NAME_W: i32 = 145;
pub const DETAILS_COL_PID_W: i32 = 50;
pub const DETAILS_COL_STATUS_W: i32 = 100;
pub const DETAILS_COL_USER_W: i32 = 80;
pub const DETAILS_COL_CPU_W: i32 = 40;
pub const DETAILS_COL_MEM_W: i32 = 80;
pub const DETAILS_COL_ARCH_W: i32 = 60;

pub const DETAILS_FIXED_WIDTHS: [i32; 7] = [
    DETAILS_COL_NAME_W,
    DETAILS_COL_PID_W,
    DETAILS_COL_STATUS_W,
    DETAILS_COL_USER_W,
    DETAILS_COL_CPU_W,
    DETAILS_COL_MEM_W,
    DETAILS_COL_ARCH_W,
];

pub const DETAILS_COL_LABELS: [&str; 8] = [
    "Name",
    "PID",
    "Status",
    "Benutzername",
    "CPU",
    "Arbeitsspeicher",
    "Architektur",
    "Beschreibung",
];

/// Startup tab column widths (`Name`, `Herausgeber`, `Status`, `Startauswirkungen`).
pub const STARTUP_COL_WIDTHS: [i32; 4] = [215, 150, 100, 100];

pub const STARTUP_COL_LABELS: [&str; 4] = ["Name", "Herausgeber", "Status", "Startauswirkungen"];

/// App History tab column widths (`dark-de-apphistory.png`).
pub const APP_HISTORY_COL_WIDTHS: [i32; 4] = [198, 107, 107, 107];

pub const APP_HISTORY_COL_LABELS: [&str; 4] =
    ["Name", "CPU-Zeit", "Netzwerk", "Benachrichtigungen"];

/// Users tab column widths (`dark-de-users.png`).
pub const USERS_COL_WIDTHS: [i32; 6] = [215, 120, 73, 73, 73, 73];

pub const USERS_COL_LABELS: [&str; 6] = [
    "Benutzer",
    "Status",
    "CPU",
    "Arbeitsspeicher",
    "Datentr\u{00E4}ger",
    "Netzwerk",
];

/// Services tab column widths (`dark-de-services.png`; `Beschreibung` expands/shrinks).
pub const SERVICES_COL_NAME_W: i32 = 180;
pub const SERVICES_COL_PID_W: i32 = 50;
pub const SERVICES_COL_STATUS_W: i32 = 100;
pub const SERVICES_COL_GROUP_W: i32 = 100;

pub const SERVICES_COL_LABELS: [&str; 5] = ["Name", "PID", "Beschreibung", "Status", "Gruppe"];

/// Segoe Fluent Icons glyph codepoints used across navigation and controls.
pub const GLYPH_HAMBURGER: &str = "\u{E700}";
pub const GLYPH_SEARCH: &str = "\u{E721}";
pub const GLYPH_RUN_TASK: &str = "\u{EFDA}";
pub const GLYPH_END_TASK: &str = "\u{E733}";
/// The Details tab draws the smaller "blocked" circle.
pub const GLYPH_END_TASK_DETAILS: &str = "\u{F140}";
pub const GLYPH_EFFICIENCY: &str = "\u{EC0A}";
pub const GLYPH_MORE: &str = "\u{E712}";
pub const GLYPH_PROPERTIES: &str = "\u{E8A5}";
pub const GLYPH_DISCONNECT: &str = "\u{F69B}";
pub const GLYPH_MANAGE_USERS: &str = "\u{E716}";
pub const GLYPH_ENABLE: &str = "\u{F78C}";
pub const GLYPH_START: &str = "\u{E768}";
pub const GLYPH_STOP: &str = "\u{E71A}";
pub const GLYPH_RESTART: &str = "\u{E777}";
pub const GLYPH_OPEN_SERVICES: &str = "\u{E7C5}";
pub const GLYPH_CHEVRON_RIGHT: &str = "\u{E76C}";
pub const GLYPH_CHEVRON_DOWN: &str = "\u{E70D}";
pub const GLYPH_CHEVRON_UP: &str = "\u{E70E}";
pub const GLYPH_SETTINGS: &str = "\u{E713}";
pub const GLYPH_PROCESSES: &str = "\u{ECAA}";
pub const GLYPH_PERFORMANCE: &str = "\u{E9D9}";
pub const GLYPH_APP_HISTORY: &str = "\u{E81C}";
pub const GLYPH_STARTUP: &str = "\u{EC4A}";
pub const GLYPH_USERS: &str = "\u{E716}";
pub const GLYPH_DETAILS: &str = "\u{E8FD}";
pub const GLYPH_NAV_SERVICES: &str = "\u{EA86}";
pub const GLYPH_SERVICES: &str = "\u{E713}";
