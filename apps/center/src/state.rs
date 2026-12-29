//! Portable layout, theme palette, search filtering, hit-testing, and settings for Reforge Center.
//!
//! All coordinates are pure integer rectangles computed once per layout pass so painting,
//! hit-testing, hover animations, tooltips, scrollbars, and UI Automation share one source of truth.

use std::collections::BTreeMap;

use reforge_kit::{
    color::DirtyRect,
    scrollbar::{self, TRACK_SIZE, TrackRect},
    settings::WindowRect,
};
use serde::{Deserialize, Serialize};

use crate::data::{
    COMPONENTS, ComponentId, DriftState, HOOK_COMPONENTS, SuiteSnapshot, format_bytes_de,
    format_log_line,
};

/// Measured dark German Windows 11 Settings Fluent palette.
pub struct CenterTheme;

impl CenterTheme {
    pub const BASE_BG: u32 = 0x202020;
    pub const CARD_BG: u32 = 0x2B2B2B;
    pub const CARD_BORDER: u32 = 0x353535;
    pub const CARD_HOVER: u32 = 0x323232;
    pub const NAV_ACTIVE: u32 = 0x2D2D2D;
    pub const NAV_HOVER: u32 = 0x282828;
    pub const SEARCH_BG: u32 = 0x2D2D2D;
    pub const SEARCH_BORDER_TOP: u32 = 0x353535;
    pub const SEARCH_BORDER_SIDE: u32 = 0x303030;
    pub const ACCENT: u32 = 0x4CC2FF;
    pub const ACCENT_BADGE: u32 = 0x0078D4;
    pub const BUTTON_BG: u32 = 0x373737;
    pub const BUTTON_BORDER_TOP: u32 = 0x454545;
    pub const BUTTON_HOVER: u32 = 0x3E3E3E;
    pub const BUTTON_DISABLED_BG: u32 = 0x2A2A2A;
    pub const TOGGLE_OFF_BORDER: u32 = 0x9E9E9E;
    pub const TOGGLE_KNOB_OFF: u32 = 0xCECECE;
    pub const TOGGLE_KNOB_ON: u32 = 0x191919;
    pub const INSET_BG: u32 = 0x191919;
    pub const TEXT_PRIMARY: u32 = 0xFFFFFF;
    pub const TEXT_SECONDARY: u32 = 0xCECECE;
    pub const TEXT_MUTED: u32 = 0x9E9E9E;
    pub const DIVIDER: u32 = 0x323232;

    pub const PILL_ACTIVE_BG: u32 = 0x143347;
    pub const PILL_ACTIVE_FG: u32 = 0x4CC2FF;
    pub const PILL_READY_BG: u32 = 0x1E3622;
    pub const PILL_READY_FG: u32 = 0x6CCB5F;
    pub const PILL_WARN_BG: u32 = 0x422B16;
    pub const PILL_WARN_FG: u32 = 0xFCE100;
    pub const PILL_PLANNED_BG: u32 = 0x363636;
    pub const PILL_PLANNED_FG: u32 = 0xCECECE;

    pub const RAIL_W: i32 = 304;
    pub const TITLEBAR_H: i32 = 48;
    pub const BACK_BTN_X: i32 = 8;
    pub const BACK_BTN_Y: i32 = 8;
    pub const BACK_BTN_W: i32 = 36;
    pub const BACK_BTN_H: i32 = 32;
    pub const TITLEBAR_TITLE_X: i32 = 52;
    pub const TITLEBAR_TITLE_Y: i32 = 15;
    pub const SEARCH_Y: i32 = 8;
    pub const SEARCH_W: i32 = 380;
    pub const SEARCH_H: i32 = 32;
    pub const HEADER_Y: i32 = 60;
    pub const HEADER_H: i32 = 56;
    pub const NAV_X: i32 = 12;
    pub const NAV_START_Y: i32 = 124;
    pub const NAV_H: i32 = 36;
    pub const NAV_PITCH: i32 = 40;

    pub const CONTENT_PAD_X: i32 = 36;
    pub const TITLE_Y: i32 = 62;
    pub const CONTENT_TOP_Y: i32 = 114;
    pub const MAX_CONTENT_W: i32 = 940;
    pub const CARD_H: i32 = 68;
    pub const CARD_GAP: i32 = 4;
    pub const SECTION_H: i32 = 34;
    pub const TOGGLE_W: i32 = 40;
    pub const TOGGLE_H: i32 = 20;
    pub const BUTTON_H: i32 = 32;
    pub const TEXT_DISABLED: u32 = 0x6E6E6E;
}

/// All 6 navigation pages in Reforge Center.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Page {
    #[default]
    Home,
    Components,
    Safety,
    Storage,
    Logs,
    About,
}

impl Page {
    pub const ALL: [Page; 6] = [
        Page::Home,
        Page::Components,
        Page::Safety,
        Page::Storage,
        Page::Logs,
        Page::About,
    ];

    pub fn index(self) -> usize {
        match self {
            Page::Home => 0,
            Page::Components => 1,
            Page::Safety => 2,
            Page::Storage => 3,
            Page::Logs => 4,
            Page::About => 5,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Page::Home => "Startseite",
            Page::Components => "Komponenten",
            Page::Safety => "Sicherheit & Hooks",
            Page::Storage => "Speicher & Cache",
            Page::Logs => "Protokolle",
            Page::About => "Info",
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Page::Home => "\u{E80F}",
            Page::Components => "\u{E74C}",
            Page::Safety => "\u{E83D}",
            Page::Storage => "\u{EDA2}",
            Page::Logs => "\u{E7BA}",
            Page::About => "\u{E946}",
        }
    }

    /// Multi-tone Fluent left-rail icon colors `(primary, accent)` matching Windows 11 Settings.
    pub fn icon_palette(self) -> (u32, u32) {
        match self {
            Page::Home => (0xF27442, 0xFFB078),       // orange-coral
            Page::Components => (0x4CC2FF, 0x0078D4), // sky-blue
            Page::Safety => (0x3CCB7F, 0x10893E),     // emerald-green
            Page::Storage => (0x2BC0C8, 0x5C6BC0),    // teal-indigo
            Page::Logs => (0xFCC419, 0xE67700),       // amber-gold
            Page::About => (0x8B7CFF, 0x4CC2FF),      // violet-blue
        }
    }

    pub fn as_arg(self) -> &'static str {
        match self {
            Page::Home => "home",
            Page::Components => "components",
            Page::Safety => "safety",
            Page::Storage => "storage",
            Page::Logs => "logs",
            Page::About => "about",
        }
    }

    pub fn from_arg(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "home" | "start" | "startseite" => Some(Page::Home),
            "components" | "komponenten" => Some(Page::Components),
            "safety" | "hooks" | "sicherheit" => Some(Page::Safety),
            "storage" | "cache" | "speicher" => Some(Page::Storage),
            "logs" | "protokolle" => Some(Page::Logs),
            "about" | "info" => Some(Page::About),
            _ => None,
        }
    }
}

/// Active log tab on the `Protokolle` page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogTab {
    #[default]
    Launcher,
    Watcher,
}

impl LogTab {
    pub fn file_name(self) -> &'static str {
        match self {
            LogTab::Launcher => "launcher.log",
            LogTab::Watcher => "watcher.log",
        }
    }
}

/// Persisted settings stored atomically in `<root>/center.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterSettings {
    pub window: Option<WindowRect>,
    #[serde(default)]
    pub last_page: Page,
    #[serde(default)]
    pub log_tab: LogTab,
}

/// Visual tone for right-aligned status pills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PillKind {
    Active,
    Installed,
    Ready,
    Warn,
    Planned,
}

impl PillKind {
    pub fn colors(self) -> (u32, u32) {
        match self {
            PillKind::Active => (CenterTheme::PILL_ACTIVE_BG, CenterTheme::PILL_ACTIVE_FG),
            PillKind::Installed => (CenterTheme::PILL_READY_BG, CenterTheme::PILL_READY_FG),
            PillKind::Ready => (CenterTheme::PILL_ACTIVE_BG, CenterTheme::PILL_ACTIVE_FG),
            PillKind::Warn => (CenterTheme::PILL_WARN_BG, CenterTheme::PILL_WARN_FG),
            PillKind::Planned => (CenterTheme::PILL_PLANNED_BG, CenterTheme::PILL_PLANNED_FG),
        }
    }
}

/// Right-aligned status pill metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusPill {
    pub label: String,
    pub kind: PillKind,
}

/// Executable action triggered by a button or toggle switch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    OpenApp(String),
    OpenAppArgs { path: String, args: Vec<String> },
    ClearCache,
    OpenDataDir,
    OpenBinDir,
    Refresh,
    CheckDrift,
    ToggleKillSwitch,
    ToggleHook(&'static str),
    ResetManifest(String),
    SwitchLog(LogTab),
    GoPage(Page),
}

/// Interactive control kind on a Settings card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlKind {
    Toggle { on: bool },
    Button { label: String },
    TabPill { label: String, selected: bool },
}

/// A positioned, hit-testable control inside the main content area (already scrolled into viewport Y).
#[derive(Clone, Debug)]
pub struct ControlSlot {
    pub rect: DirtyRect,
    pub kind: ControlKind,
    pub enabled: bool,
    pub action: Action,
    pub tooltip: String,
    pub a11y_name: String,
}

/// Compact summary metric tile used at the top of `Startseite`.
#[derive(Clone, Debug)]
pub struct MetricTile {
    pub rect: DirtyRect,
    pub glyph: &'static str,
    pub glyph_color: u32,
    pub label: String,
    pub value: String,
    pub value_color: u32,
}

/// Visual block positioned in scrolled viewport coordinates.
#[derive(Clone, Debug)]
pub enum LayoutBlock {
    SectionHeader {
        rect: DirtyRect,
        text: String,
    },
    Metrics {
        tiles: [MetricTile; 3],
    },
    Card {
        rect: DirtyRect,
        glyph: &'static str,
        glyph_color: u32,
        title: String,
        subtitle: String,
        pill: Option<StatusPill>,
        control_idx: Option<usize>,
    },
    LogHeader {
        tab_indices: [usize; 2],
        btn_indices: Vec<usize>,
    },
    LogSurface {
        rect: DirtyRect,
        lines: Vec<String>,
    },
    InfoPanel {
        rect: DirtyRect,
        title: String,
        subtitle: String,
        rows: Vec<(String, String)>,
    },
    EmptyNotice {
        rect: DirtyRect,
        text: String,
    },
}

/// Hover/focus target across the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HitTarget {
    BackButton,
    Nav(usize),
    SearchBox,
    SearchClear,
    Control(usize),
}

impl HitTarget {
    pub fn uia_id(self) -> i32 {
        match self {
            HitTarget::BackButton => 90,
            HitTarget::Nav(i) => 100 + i as i32,
            HitTarget::SearchBox => 200,
            HitTarget::SearchClear => 201,
            HitTarget::Control(i) => 300 + i as i32,
        }
    }
}

/// Full computed geometry for one frame.
#[derive(Clone, Debug)]
pub struct CenterLayout {
    pub width: i32,
    pub height: i32,
    pub page: Page,
    pub titlebar_rect: DirtyRect,
    pub back_btn_rect: DirtyRect,
    pub can_go_back: bool,
    pub rail_rect: DirtyRect,
    pub search_rect: DirtyRect,
    pub search_clear_rect: Option<DirtyRect>,
    pub nav_rects: [DirtyRect; 6],
    pub content_rect: DirtyRect,
    pub title_pos: (i32, i32),
    pub scroll_viewport: DirtyRect,
    pub content_height: i32,
    pub scroll_y: i32,
    pub max_scroll: i32,
    pub vscroll_track: Option<TrackRect>,
    pub blocks: Vec<LayoutBlock>,
    pub controls: Vec<ControlSlot>,
    pub status_banner: Option<(DirtyRect, String)>,
}

/// Pure rectangle containment check (right/bottom exclusive).
#[inline]
pub fn rect_contains(r: DirtyRect, x: i32, y: i32) -> bool {
    x >= r.0 && x < r.2 && y >= r.1 && y < r.3
}

/// Characters accepted by the live search box.
pub fn is_printable_search_char(ch: char) -> bool {
    !ch.is_control() && ch != '\u{7f}'
}

fn matches_query(query: &str, fields: &[&str]) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return true;
    }
    if q.is_ascii() {
        let ql = q.to_ascii_lowercase();
        fields.iter().any(|f| {
            if f.is_ascii() {
                f.to_ascii_lowercase().contains(&ql)
            } else {
                f.to_lowercase().contains(&ql)
            }
        })
    } else {
        let ql = q.to_lowercase();
        fields.iter().any(|f| f.to_lowercase().contains(&ql))
    }
}

struct Builder {
    x0: i32,
    w: i32,
    y: i32,
    scroll_y: i32,
    blocks: Vec<LayoutBlock>,
    controls: Vec<ControlSlot>,
}

impl Builder {
    fn new(x0: i32, w: i32, start_y: i32, scroll_y: i32) -> Self {
        Self {
            x0,
            w,
            y: start_y,
            scroll_y,
            blocks: Vec::new(),
            controls: Vec::new(),
        }
    }

    fn section(&mut self, text: impl Into<String>) {
        let top = self.y - self.scroll_y;
        self.blocks.push(LayoutBlock::SectionHeader {
            rect: (self.x0, top + 10, self.x0 + self.w, top + 30),
            text: text.into(),
        });
        self.y += CenterTheme::SECTION_H;
    }

    fn spacer(&mut self, px: i32) {
        self.y += px;
    }

    fn metrics(&mut self, data: [(&'static str, u32, String, String, u32); 3]) {
        let gap = 12;
        let tile_w = (self.w - gap * 2) / 3;
        let top = self.y - self.scroll_y;
        let h = 76;
        let tiles = [0, 1, 2].map(|i| {
            let (glyph, glyph_color, label, value, value_color) = data[i].clone();
            let tx = self.x0 + i as i32 * (tile_w + gap);
            let tw = if i == 2 {
                self.x0 + self.w - tx
            } else {
                tile_w
            };
            MetricTile {
                rect: (tx, top, tx + tw, top + h),
                glyph,
                glyph_color,
                label,
                value,
                value_color,
            }
        });
        self.blocks.push(LayoutBlock::Metrics { tiles });
        self.y += h + 12;
    }

    #[allow(clippy::too_many_arguments)]
    fn card(
        &mut self,
        glyph: &'static str,
        glyph_color: u32,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        pill: Option<StatusPill>,
        control: Option<(ControlKind, bool, Action, String)>,
    ) {
        let title_s = title.into();
        let subtitle_s = subtitle.into();
        let top = self.y - self.scroll_y;
        let h = CenterTheme::CARD_H;
        let rect = (self.x0, top, self.x0 + self.w, top + h);
        let control_idx = control.map(|(kind, enabled, action, tooltip)| {
            let cr = match &kind {
                ControlKind::Button { label } => {
                    let chars = label.chars().count() as i32;
                    let bw = if self.w < 460 {
                        (chars * 6 + 22).clamp(68, 136)
                    } else {
                        (chars * 7 + 28).clamp(92, 168)
                    };
                    let cy = top + (h - CenterTheme::BUTTON_H) / 2;
                    let right = rect.2 - if self.w < 460 { 12 } else { 18 };
                    (right - bw, cy, right, cy + CenterTheme::BUTTON_H)
                }
                ControlKind::Toggle { .. } => {
                    let cy = top + (h - CenterTheme::TOGGLE_H) / 2;
                    let right = rect.2 - if self.w < 460 { 12 } else { 18 };
                    (
                        right - CenterTheme::TOGGLE_W,
                        cy,
                        right,
                        cy + CenterTheme::TOGGLE_H,
                    )
                }
                ControlKind::TabPill { label, .. } => {
                    let bw = ((label.chars().count() as i32) * 7 + 28).max(96);
                    let cy = top + (h - CenterTheme::BUTTON_H) / 2;
                    let right = rect.2 - 18;
                    (right - bw, cy, right, cy + CenterTheme::BUTTON_H)
                }
            };
            let idx = self.controls.len();
            self.controls.push(ControlSlot {
                rect: cr,
                kind,
                enabled,
                action,
                tooltip,
                a11y_name: title_s.clone(),
            });
            idx
        });
        self.blocks.push(LayoutBlock::Card {
            rect,
            glyph,
            glyph_color,
            title: title_s,
            subtitle: subtitle_s,
            pill,
            control_idx,
        });
        self.y += h + CenterTheme::CARD_GAP;
    }

    fn empty(&mut self, text: impl Into<String>) {
        let top = self.y - self.scroll_y;
        self.blocks.push(LayoutBlock::EmptyNotice {
            rect: (self.x0, top, self.x0 + self.w, top + 56),
            text: text.into(),
        });
        self.y += 60;
    }
}

fn drift_status_pill(drift: Option<&DriftState>, has_manifest: bool) -> StatusPill {
    match drift {
        Some(DriftState::Active) => StatusPill {
            label: "Aktiv".to_string(),
            kind: PillKind::Installed,
        },
        Some(DriftState::Drift(_)) => StatusPill {
            label: "Drift erkannt".to_string(),
            kind: PillKind::Warn,
        },
        Some(DriftState::Inactive) => StatusPill {
            label: "Inaktiv".to_string(),
            kind: PillKind::Planned,
        },
        Some(DriftState::Unknown(_)) => {
            if has_manifest {
                StatusPill {
                    label: "Installiert".to_string(),
                    kind: PillKind::Installed,
                }
            } else {
                StatusPill {
                    label: "Inaktiv".to_string(),
                    kind: PillKind::Planned,
                }
            }
        }
        None => {
            if has_manifest {
                StatusPill {
                    label: "Aktiv".to_string(),
                    kind: PillKind::Active,
                }
            } else {
                StatusPill {
                    label: "Inaktiv".to_string(),
                    kind: PillKind::Planned,
                }
            }
        }
    }
}

fn hook_display_title(component: &str) -> &'static str {
    match component {
        "explorer" => "Explorer-Ordner-Hook",
        "explorer-watch" => "Explorer-Watcher (Win+E)",
        "photos" => "Photos Dateiverknüpfung",
        "player" => "Video-Player Dateiverknüpfung",
        _ => "Hook",
    }
}

impl CenterLayout {
    #[allow(clippy::too_many_arguments)]
    pub fn compute(
        width: i32,
        height: i32,
        page: Page,
        search_query: &str,
        snapshot: &SuiteSnapshot,
        drift_status: &BTreeMap<String, DriftState>,
        can_go_back: bool,
        log_tab: LogTab,
        requested_scroll: i32,
        status_message: Option<&str>,
    ) -> Self {
        let width = width.max(640);
        let height = height.max(420);
        let titlebar_rect = (0, 0, width, CenterTheme::TITLEBAR_H);
        let back_btn_rect = (
            CenterTheme::BACK_BTN_X,
            CenterTheme::BACK_BTN_Y,
            CenterTheme::BACK_BTN_X + CenterTheme::BACK_BTN_W,
            CenterTheme::BACK_BTN_Y + CenterTheme::BACK_BTN_H,
        );

        let rail_w = CenterTheme::RAIL_W.min(width / 3);
        let rail_rect = (0, CenterTheme::TITLEBAR_H, rail_w, height);

        // Centered ~380 px search box inside the 48 px top title bar.
        let min_search_x = 186;
        let max_search_right = (width - 150).max(min_search_x + 180);
        let search_w = CenterTheme::SEARCH_W.min(max_search_right - min_search_x);
        let search_x = ((width - search_w) / 2).clamp(min_search_x, max_search_right - search_w);
        let search_rect = (
            search_x,
            CenterTheme::SEARCH_Y,
            search_x + search_w,
            CenterTheme::SEARCH_Y + CenterTheme::SEARCH_H,
        );
        let search_clear_rect = if search_query.is_empty() {
            None
        } else {
            Some((
                search_rect.2 - 52,
                search_rect.1 + 4,
                search_rect.2 - 28,
                search_rect.3 - 4,
            ))
        };
        let nav_rects = std::array::from_fn(|i| {
            let y = CenterTheme::NAV_START_Y + i as i32 * CenterTheme::NAV_PITCH;
            (
                CenterTheme::NAV_X,
                y,
                rail_w - CenterTheme::NAV_X,
                y + CenterTheme::NAV_H,
            )
        });

        let pad_x = if width < 820 {
            20
        } else {
            CenterTheme::CONTENT_PAD_X
        };
        let content_rect = (rail_w, CenterTheme::TITLEBAR_H, width, height);
        let title_pos = (rail_w + pad_x, CenterTheme::TITLE_Y);
        let status_h = if status_message.is_some() { 38 } else { 0 };
        let viewport_bottom = height - status_h;
        let scroll_viewport = (rail_w, CenterTheme::CONTENT_TOP_Y, width, viewport_bottom);

        let avail_w = (width - rail_w - pad_x * 2 - TRACK_SIZE).max(320);
        let content_w = avail_w.min(CenterTheme::MAX_CONTENT_W);
        let content_x0 = rail_w + pad_x;
        let view_h = (scroll_viewport.3 - scroll_viewport.1).max(120);

        // Two-pass layout: measure content height at scroll 0, clamp scroll, then build final rects.
        let (measured_h, _, _) = build_page_content(
            content_x0,
            content_w,
            CenterTheme::CONTENT_TOP_Y,
            view_h,
            0,
            page,
            search_query,
            snapshot,
            drift_status,
            log_tab,
        );
        let max_scroll = (measured_h - view_h).max(0);
        let scroll_y = requested_scroll.clamp(0, max_scroll);
        let (content_height, blocks, controls) = build_page_content(
            content_x0,
            content_w,
            CenterTheme::CONTENT_TOP_Y,
            view_h,
            scroll_y,
            page,
            search_query,
            snapshot,
            drift_status,
            log_tab,
        );

        let vscroll_track = if max_scroll > 0 {
            scrollbar::compute_pane_tracks(
                scroll_viewport.0,
                scroll_viewport.1,
                scroll_viewport.2,
                scroll_viewport.3,
                true,
                false,
            )
            .0
        } else {
            None
        };

        let status_banner = status_message.map(|msg| {
            (
                (content_x0, height - 34, content_x0 + content_w, height - 8),
                msg.to_string(),
            )
        });

        Self {
            width,
            height,
            page,
            titlebar_rect,
            back_btn_rect,
            can_go_back,
            rail_rect,
            search_rect,
            search_clear_rect,
            nav_rects,
            content_rect,
            title_pos,
            scroll_viewport,
            content_height,
            scroll_y,
            max_scroll,
            vscroll_track,
            blocks,
            controls,
            status_banner,
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<(HitTarget, DirtyRect)> {
        if rect_contains(self.back_btn_rect, x, y) {
            return Some((HitTarget::BackButton, self.back_btn_rect));
        }
        if let Some(cr) = self.search_clear_rect
            && rect_contains(cr, x, y)
        {
            return Some((HitTarget::SearchClear, cr));
        }
        if rect_contains(self.search_rect, x, y) {
            return Some((HitTarget::SearchBox, self.search_rect));
        }
        for (i, &r) in self.nav_rects.iter().enumerate() {
            if rect_contains(r, x, y) {
                return Some((HitTarget::Nav(i), r));
            }
        }
        if y >= self.scroll_viewport.1 && y < self.scroll_viewport.3 {
            if let Some(tr) = self.vscroll_track
                && tr.contains(x, y)
            {
                return None;
            }
            for (i, slot) in self.controls.iter().enumerate() {
                if rect_contains(slot.rect, x, y) {
                    return Some((HitTarget::Control(i), slot.rect));
                }
            }
        }
        None
    }

    pub fn control_rect(&self, idx: usize) -> Option<DirtyRect> {
        self.controls.get(idx).map(|c| c.rect)
    }
}

#[allow(clippy::too_many_arguments)]
fn build_page_content(
    x0: i32,
    w: i32,
    start_y: i32,
    view_h: i32,
    scroll_y: i32,
    page: Page,
    query: &str,
    snap: &SuiteSnapshot,
    drift_status: &BTreeMap<String, DriftState>,
    log_tab: LogTab,
) -> (i32, Vec<LayoutBlock>, Vec<ControlSlot>) {
    let mut b = Builder::new(x0, w, start_y, scroll_y);
    let q = query.trim();

    match page {
        Page::Home => {
            if q.is_empty() {
                let hook_count = snap.active_hook_count();
                let ks_value = if snap.kill_switch_active {
                    "Aktiv".to_string()
                } else {
                    "Aus".to_string()
                };
                let ks_color = if snap.kill_switch_active {
                    CenterTheme::PILL_WARN_FG
                } else {
                    CenterTheme::PILL_READY_FG
                };
                b.metrics([
                    (
                        "\u{E83D}",
                        CenterTheme::ACCENT,
                        "Aktive Hooks".to_string(),
                        hook_count.to_string(),
                        CenterTheme::TEXT_PRIMARY,
                    ),
                    (
                        if snap.kill_switch_active {
                            "\u{E7BA}"
                        } else {
                            "\u{E930}"
                        },
                        ks_color,
                        "Not-Aus".to_string(),
                        ks_value,
                        ks_color,
                    ),
                    (
                        "\u{EDA2}",
                        CenterTheme::ACCENT,
                        "Vorschaubild-Cache".to_string(),
                        format_bytes_de(snap.cache_bytes),
                        CenterTheme::TEXT_PRIMARY,
                    ),
                ]);
            }

            b.section("Empfohlene Einstellungen");
            let mut shown = 0usize;

            let exp_bin = snap.find_bin("reforge-explorer.exe");
            let exp_hooked = snap.has_manifest("explorer");
            if matches_query(q, &["File Explorer", "Ordnerfenster", "explorer"]) {
                let pill = if exp_hooked {
                    StatusPill {
                        label: "Aktiv".to_string(),
                        kind: PillKind::Active,
                    }
                } else if exp_bin.is_some() {
                    StatusPill {
                        label: "Bereit".to_string(),
                        kind: PillKind::Ready,
                    }
                } else {
                    StatusPill {
                        label: "Fehlt".to_string(),
                        kind: PillKind::Planned,
                    }
                };
                let control = match exp_bin {
                    Some(bin) => Some((
                        ControlKind::Button {
                            label: "Öffnen".to_string(),
                        },
                        true,
                        Action::OpenApp(bin.path.to_string_lossy().into_owned()),
                        "Reforge File Explorer starten".to_string(),
                    )),
                    None => Some((
                        ControlKind::Button {
                            label: "Nicht installiert".to_string(),
                        },
                        false,
                        Action::OpenBinDir,
                        "reforge-explorer.exe wurde nicht gefunden".to_string(),
                    )),
                };
                b.card(
                    "\u{E8B7}",
                    CenterTheme::ACCENT,
                    "File Explorer",
                    "Schneller Ersatz für Ordnerfenster, Tabs, Suche und Vorschau",
                    Some(pill),
                    control,
                );
                shown += 1;
            }

            if matches_query(q, &["Not-Aus", "Kill-Switch", "disabled", "Fallback"]) {
                let ks_pill = if snap.kill_switch_active {
                    Some(StatusPill {
                        label: "Aktiv".to_string(),
                        kind: PillKind::Warn,
                    })
                } else {
                    None
                };
                b.card(
                    "\u{E83D}",
                    if snap.kill_switch_active {
                        CenterTheme::PILL_WARN_FG
                    } else {
                        CenterTheme::ACCENT
                    },
                    "Not-Aus (Kill-Switch)",
                    "Schaltet neue Aufrufe sofort zurück auf den Windows-Standard",
                    ks_pill,
                    Some((
                        ControlKind::Toggle {
                            on: snap.kill_switch_active,
                        },
                        true,
                        Action::ToggleKillSwitch,
                        format!("Erstellt oder entfernt {}", snap.disabled_path.display()),
                    )),
                );
                shown += 1;
            }

            if matches_query(q, &["Vorschaubild-Cache", "Cache", "Speicher"]) {
                let file_word = if snap.cache_files == 1 {
                    "Datei"
                } else {
                    "Dateien"
                };
                b.card(
                    "\u{EDA2}",
                    CenterTheme::TEXT_PRIMARY,
                    "Vorschaubild-Cache",
                    format!(
                        "{} {file_word}, {}",
                        snap.cache_files,
                        format_bytes_de(snap.cache_bytes)
                    ),
                    None,
                    Some((
                        ControlKind::Button {
                            label: "Cache leeren".to_string(),
                        },
                        snap.cache_files > 0,
                        Action::ClearCache,
                        "Entfernt zwischengespeicherte Vorschaubilder".to_string(),
                    )),
                );
                shown += 1;
            }

            let mut quick_shown = 0usize;
            for comp in &COMPONENTS[1..4] {
                let Some(exe) = comp.exe_name else { continue };
                if !matches_query(q, &[comp.title, comp.subtitle, exe, comp.key]) {
                    continue;
                }
                if quick_shown == 0 {
                    b.spacer(8);
                    b.section("Schnellstart");
                }
                let bin = snap.find_bin(exe);
                let pill = if bin.is_some() {
                    StatusPill {
                        label: "Bereit".to_string(),
                        kind: PillKind::Ready,
                    }
                } else {
                    StatusPill {
                        label: "Nicht installiert".to_string(),
                        kind: PillKind::Planned,
                    }
                };
                let control = bin.map(|found| {
                    (
                        ControlKind::Button {
                            label: "Öffnen".to_string(),
                        },
                        true,
                        Action::OpenApp(found.path.to_string_lossy().into_owned()),
                        format!("{} starten", comp.title),
                    )
                });
                b.card(
                    comp.glyph,
                    CenterTheme::ACCENT,
                    comp.title,
                    comp.subtitle,
                    Some(pill),
                    control,
                );
                quick_shown += 1;
                shown += 1;
            }

            if shown == 0 {
                b.empty(format!("Keine Treffer für „{q}“."));
            }
        }
        Page::Components => {
            let mut shown = 0usize;
            for comp in &COMPONENTS {
                let parent_match = matches_query(
                    q,
                    &[
                        comp.title,
                        comp.subtitle,
                        comp.status_detail,
                        comp.exe_name.unwrap_or(""),
                        comp.key,
                    ],
                );
                let sub_exp_hook = comp.id == ComponentId::Explorer
                    && !q.is_empty()
                    && matches_query(
                        q,
                        &[
                            "Explorer-Ordner-Hook",
                            "Ordner- und Laufwerk-Verben",
                            "HKCU",
                        ],
                    );
                let sub_exp_watch = comp.id == ComponentId::Explorer
                    && !q.is_empty()
                    && matches_query(
                        q,
                        &["Explorer-Watcher", "Win+E", "explorer-watch", "Taskleiste"],
                    );
                let sub_photos_hook = comp.id == ComponentId::Photos
                    && !q.is_empty()
                    && matches_query(q, &["Photos Dateiverknüpfung", "PNG", "JPG", "WebP"]);
                let sub_player_hook = comp.id == ComponentId::Player
                    && !q.is_empty()
                    && matches_query(q, &["Video-Player Dateiverknüpfung", "MP4", "MKV", "MOV"]);
                let sub_qs_res = comp.id == ComponentId::Flyouts
                    && !q.is_empty()
                    && matches_query(
                        q,
                        &[
                            "Schnelleinstellungen Resident-Modus",
                            "--resident",
                            "Hintergrund",
                        ],
                    );
                let any_sub_match = sub_exp_hook
                    || sub_exp_watch
                    || sub_photos_hook
                    || sub_player_hook
                    || sub_qs_res;
                if !parent_match && !any_sub_match {
                    continue;
                }
                if shown == 0 {
                    b.section("Alle Komponenten");
                }
                if parent_match {
                    let bin = comp.exe_name.and_then(|e| snap.find_bin(e));
                    let pill = if comp.planned {
                        StatusPill {
                            label: "Geplant".to_string(),
                            kind: PillKind::Planned,
                        }
                    } else if comp.hookable && snap.has_manifest(comp.key) {
                        StatusPill {
                            label: "Installiert".to_string(),
                            kind: PillKind::Installed,
                        }
                    } else if bin.is_some() {
                        StatusPill {
                            label: "Bereit".to_string(),
                            kind: PillKind::Ready,
                        }
                    } else {
                        StatusPill {
                            label: "Nicht installiert".to_string(),
                            kind: PillKind::Planned,
                        }
                    };
                    let subtitle = if let Some(found) = bin {
                        format!(
                            "{}  |  {} ({})",
                            comp.subtitle,
                            found.name,
                            format_bytes_de(found.size_bytes)
                        )
                    } else if comp.planned {
                        format!("{}  |  {}", comp.subtitle, comp.status_detail)
                    } else {
                        comp.subtitle.to_string()
                    };
                    let control = if comp.planned {
                        None
                    } else if comp.id == ComponentId::Rf {
                        bin.map(|found| {
                            (
                                ControlKind::Button {
                                    label: "Ordner öffnen".to_string(),
                                },
                                true,
                                Action::OpenBinDir,
                                format!(
                                    "Ordner mit {} öffnen (CLI: rf --help)",
                                    found.path.display()
                                ),
                            )
                        })
                    } else {
                        bin.map(|found| {
                            (
                                ControlKind::Button {
                                    label: "Öffnen".to_string(),
                                },
                                true,
                                Action::OpenApp(found.path.to_string_lossy().into_owned()),
                                format!("{} starten", comp.title),
                            )
                        })
                    };
                    b.card(
                        comp.glyph,
                        if comp.planned {
                            CenterTheme::TEXT_MUTED
                        } else {
                            CenterTheme::ACCENT
                        },
                        comp.title,
                        subtitle,
                        Some(pill),
                        control,
                    );
                    shown += 1;
                }

                match comp.id {
                    ComponentId::Explorer => {
                        let cli_ok = snap.has_reforge_cli();
                        if parent_match || sub_exp_hook {
                            let exp_on = snap.has_manifest("explorer");
                            b.card(
                                "\u{E71B}",
                                CenterTheme::TEXT_SECONDARY,
                                "Explorer-Ordner-Hook",
                                if cli_ok {
                                    "Ersetzt Ordner- und Laufwerk-Verben (per-user HKCU mit Undo-Manifest)"
                                } else {
                                    "reforge.exe nicht in bin/ gefunden"
                                },
                                None,
                                Some((
                                    ControlKind::Toggle { on: exp_on },
                                    cli_ok,
                                    Action::ToggleHook("explorer"),
                                    "reforge install/uninstall explorer --apply --confirm-real-registry"
                                        .to_string(),
                                )),
                            );
                            shown += 1;
                        }
                        if parent_match || sub_exp_watch {
                            let watch_on = snap.has_manifest("explorer-watch");
                            b.card(
                                "\u{E7B3}",
                                CenterTheme::TEXT_SECONDARY,
                                "Explorer-Watcher (Win+E)",
                                if cli_ok {
                                    "Startet reforge-watcher.exe bei Anmeldung für Win+E und Taskleiste"
                                } else {
                                    "reforge.exe nicht in bin/ gefunden"
                                },
                                None,
                                Some((
                                    ControlKind::Toggle { on: watch_on },
                                    cli_ok,
                                    Action::ToggleHook("explorer-watch"),
                                    "reforge install/uninstall explorer-watch --apply --confirm-real-registry"
                                        .to_string(),
                                )),
                            );
                            shown += 1;
                        }
                    }
                    ComponentId::Photos if parent_match || sub_photos_hook => {
                        let cli_ok = snap.has_reforge_cli();
                        let photos_on = snap.has_manifest("photos");
                        b.card(
                            "\u{E71B}",
                            CenterTheme::TEXT_SECONDARY,
                            "Photos Dateiverknüpfung",
                            if cli_ok {
                                "Registriert Reforge Photos für PNG, JPG, WebP, BMP, GIF (per-user HKCU)"
                            } else {
                                "reforge.exe nicht in bin/ gefunden"
                            },
                            None,
                            Some((
                                ControlKind::Toggle { on: photos_on },
                                cli_ok,
                                Action::ToggleHook("photos"),
                                "reforge install/uninstall photos --apply --confirm-real-registry"
                                    .to_string(),
                            )),
                        );
                        shown += 1;
                    }
                    ComponentId::Player if parent_match || sub_player_hook => {
                        let cli_ok = snap.has_reforge_cli();
                        let player_on = snap.has_manifest("player");
                        b.card(
                            "\u{E71B}",
                            CenterTheme::TEXT_SECONDARY,
                            "Video-Player Dateiverknüpfung",
                            if cli_ok {
                                "Registriert Reforge Player für MP4, MKV, MOV, WebM, AVI (per-user HKCU)"
                            } else {
                                "reforge.exe nicht in bin/ gefunden"
                            },
                            None,
                            Some((
                                ControlKind::Toggle { on: player_on },
                                cli_ok,
                                Action::ToggleHook("player"),
                                "reforge install/uninstall player --apply --confirm-real-registry"
                                    .to_string(),
                            )),
                        );
                        shown += 1;
                    }
                    ComponentId::Flyouts if parent_match || sub_qs_res => {
                        let qs_bin = snap.find_bin("reforge-quicksettings.exe");
                        b.card(
                            "\u{E7E8}",
                            CenterTheme::TEXT_SECONDARY,
                            "Schnelleinstellungen Resident-Modus",
                            "Startet reforge-quicksettings.exe vorab im Hintergrund (--resident) für sofortiges Öffnen",
                            None,
                            qs_bin.map(|found| {
                                (
                                    ControlKind::Button {
                                        label: "Resident starten".to_string(),
                                    },
                                    true,
                                    Action::OpenAppArgs {
                                        path: found.path.to_string_lossy().into_owned(),
                                        args: vec!["--resident".to_string()],
                                    },
                                    "reforge-quicksettings.exe --resident starten".to_string(),
                                )
                            }),
                        );
                        shown += 1;
                    }
                    _ => {}
                }
            }
            if shown == 0 {
                b.empty(format!("Keine Komponenten für „{q}“ gefunden."));
            }
        }
        Page::Safety => {
            let mut total_shown = 0usize;
            if matches_query(
                q,
                &[
                    "Not-Aus",
                    "Kill-Switch",
                    "Sofort-Schutz",
                    "disabled",
                    "Fallback",
                ],
            ) {
                b.section("Sofort-Schutz");
                let ks_pill = if snap.kill_switch_active {
                    Some(StatusPill {
                        label: "Aktiv".to_string(),
                        kind: PillKind::Warn,
                    })
                } else {
                    None
                };
                b.card(
                    "\u{E83D}",
                    if snap.kill_switch_active {
                        CenterTheme::PILL_WARN_FG
                    } else {
                        CenterTheme::ACCENT
                    },
                    "Not-Aus (Kill-Switch)",
                    format!("Marker-Datei: {}", snap.disabled_path.display()),
                    ks_pill,
                    Some((
                        ControlKind::Toggle {
                            on: snap.kill_switch_active,
                        },
                        true,
                        Action::ToggleKillSwitch,
                        "Sofortiger Rückfall auf Stock-Explorer ohne Deinstallation".to_string(),
                    )),
                );
                total_shown += 1;
            }

            let cli_ok = snap.has_reforge_cli();
            let mut probe_shown = 0usize;
            for &comp in &HOOK_COMPONENTS {
                let title = hook_display_title(comp);
                if !matches_query(q, &[comp, title, "drift", "registry", "status"]) {
                    continue;
                }
                if probe_shown == 0 {
                    if total_shown > 0 {
                        b.spacer(8);
                    }
                    b.section("Live-Registry-Status (nur lesend)");
                }
                let has_manifest = snap.has_manifest(comp);
                let drift = drift_status.get(comp);
                let pill = drift_status_pill(drift, has_manifest);
                let subtitle = match drift {
                    Some(d) => d
                        .detail_text()
                        .unwrap_or_else(|| "Read-only via reforge.exe status".to_string()),
                    None if cli_ok => {
                        "Prüft HKCU-Werte schreibgeschützt via reforge.exe status".to_string()
                    }
                    None => "reforge.exe nicht in bin/ gefunden".to_string(),
                };
                let glyph_color = match pill.kind {
                    PillKind::Warn => CenterTheme::PILL_WARN_FG,
                    PillKind::Installed => CenterTheme::PILL_READY_FG,
                    PillKind::Active | PillKind::Ready => CenterTheme::ACCENT,
                    PillKind::Planned => CenterTheme::TEXT_MUTED,
                };
                b.card(
                    "\u{E9D5}",
                    glyph_color,
                    title,
                    subtitle,
                    Some(pill),
                    Some((
                        ControlKind::Button {
                            label: "Prüfen".to_string(),
                        },
                        cli_ok,
                        Action::CheckDrift,
                        format!("reforge.exe status {comp} (nur lesend)"),
                    )),
                );
                probe_shown += 1;
                total_shown += 1;
            }

            let mut matched = 0usize;
            for m in &snap.manifests {
                if !matches_query(q, &[&m.component, &m.file_name, "manifest", "hook"]) {
                    continue;
                }
                if matched == 0 {
                    if total_shown > 0 {
                        b.spacer(8);
                    }
                    b.section("Installierte Hook-Manifeste");
                }
                let drift = drift_status.get(&m.component);
                let pill = drift_status_pill(drift, true);
                let entry_word = if m.change_count == 1 {
                    "Eintrag"
                } else {
                    "Einträge"
                };
                let mut subtitle = format!(
                    "{}  |  {} {entry_word}  |  {}",
                    m.file_name,
                    m.change_count,
                    format_bytes_de(m.file_bytes)
                );
                if let Some(DriftState::Drift(notes)) = drift
                    && !notes.is_empty()
                {
                    subtitle = format!("{subtitle}  |  {}", notes[0]);
                }
                b.card(
                    "\u{E8A5}",
                    if matches!(drift, Some(DriftState::Drift(_))) {
                        CenterTheme::PILL_WARN_FG
                    } else {
                        CenterTheme::ACCENT
                    },
                    format!("Hook: {}", m.component),
                    subtitle,
                    Some(pill),
                    Some((
                        ControlKind::Button {
                            label: "Zurücksetzen".to_string(),
                        },
                        cli_ok,
                        Action::ResetManifest(m.component.clone()),
                        format!(
                            "reforge uninstall {} --apply --confirm-real-registry",
                            m.component
                        ),
                    )),
                );
                matched += 1;
                total_shown += 1;
            }
            if q.is_empty() && snap.manifests.is_empty() {
                if total_shown > 0 {
                    b.spacer(8);
                }
                b.section("Installierte Hook-Manifeste");
                b.empty("Keine aktiven Hooks gefunden.");
            }

            if matches_query(
                q,
                &[
                    "Sicherheitsgarantien",
                    "Sicherheitsregeln",
                    "SAFETY",
                    "Systemdateien",
                    "Stock-Fallback",
                    "Undo",
                ],
            ) {
                if total_shown > 0 {
                    b.spacer(8);
                }
                b.section("Sicherheitsgarantien");
                let top = b.y - b.scroll_y;
                let panel_h = 136;
                b.blocks.push(LayoutBlock::InfoPanel {
                    rect: (b.x0, top, b.x0 + b.w, top + panel_h),
                    title: "Sicherheitsregeln (docs/SAFETY.md)".to_string(),
                    subtitle: "Alle aktiven Änderungen sind protokolliert und umkehrbar."
                        .to_string(),
                    rows: vec![
                        (
                            "Systemdateien".to_string(),
                            "Keine Änderungen in System32, WinSxS oder Windows-Ordnern".to_string(),
                        ),
                        (
                            "Stock-Fallback".to_string(),
                            "Automatischer Rückfall bei Absturz oder aktivem Not-Aus".to_string(),
                        ),
                        (
                            "Exaktes Undo".to_string(),
                            "Jedes Manifest sichert Vorher-Werte vor dem ersten Schreibvorgang"
                                .to_string(),
                        ),
                    ],
                });
                b.y += panel_h + 8;
                total_shown += 1;
            }

            if total_shown == 0 && !q.is_empty() {
                b.empty(format!("Keine Treffer für „{q}“."));
            }
        }
        Page::Storage => {
            let mut total_shown = 0usize;
            if matches_query(
                q,
                &[
                    "Vorschaubild-Cache",
                    "Cache",
                    "Speicher",
                    "Cache-Verwaltung",
                ],
            ) {
                b.section("Cache-Verwaltung");
                let file_word = if snap.cache_files == 1 {
                    "Datei"
                } else {
                    "Dateien"
                };
                b.card(
                    "\u{EDA2}",
                    CenterTheme::ACCENT,
                    "Vorschaubild-Cache",
                    format!(
                        "{} {file_word} in {} ({})",
                        snap.cache_files,
                        snap.cache_dir.display(),
                        format_bytes_de(snap.cache_bytes)
                    ),
                    Some(StatusPill {
                        label: format_bytes_de(snap.cache_bytes),
                        kind: PillKind::Ready,
                    }),
                    Some((
                        ControlKind::Button {
                            label: "Cache leeren".to_string(),
                        },
                        snap.cache_files > 0,
                        Action::ClearCache,
                        "Löscht ausschließlich Dateien innerhalb des Cache-Ordners".to_string(),
                    )),
                );
                total_shown += 1;
            }

            let mut matched = 0usize;
            for bin in &snap.installed_bins {
                if !matches_query(q, &[&bin.name, &bin.path.to_string_lossy()]) {
                    continue;
                }
                if matched == 0 {
                    if total_shown > 0 {
                        b.spacer(8);
                    }
                    b.section("Installierte Programme");
                }
                let origin = if bin.from_bin_dir {
                    "Installiert in bin/"
                } else {
                    "Neben dieser App gefunden"
                };
                b.card(
                    "\u{E756}",
                    CenterTheme::TEXT_PRIMARY,
                    &bin.name,
                    format!("{}  |  {}", origin, format_bytes_de(bin.size_bytes)),
                    None,
                    Some((
                        ControlKind::Button {
                            label: "Ordner öffnen".to_string(),
                        },
                        true,
                        Action::OpenBinDir,
                        bin.path.to_string_lossy().into_owned(),
                    )),
                );
                matched += 1;
                total_shown += 1;
            }
            if q.is_empty() && snap.installed_bins.is_empty() {
                if total_shown > 0 {
                    b.spacer(8);
                }
                b.section("Installierte Programme");
                b.empty("Keine Reforge-Programme gefunden.");
            } else if total_shown == 0 && !q.is_empty() {
                b.empty(format!("Keine Programme für „{q}“ gefunden."));
            }
        }
        Page::Logs => {
            let top = b.y - b.scroll_y;
            let wrap = b.w < 560;
            let bar_h = if wrap { 78 } else { 40 };
            let (tab_l, tab_w, btn_refresh, btn_open) = if wrap {
                let tw = ((b.w - 8) / 2).clamp(96, 132);
                let bw = ((b.w - 8) / 2).clamp(96, 128);
                let tl = (b.x0, top, b.x0 + tw, top + 32);
                let tww = (tl.2 + 8, top, tl.2 + 8 + tw, top + 32);
                let br = (b.x0, top + 38, b.x0 + bw, top + 70);
                let bo = (br.2 + 8, top + 38, br.2 + 8 + bw, top + 70);
                (tl, tww, br, bo)
            } else {
                let tl = (b.x0, top, b.x0 + 132, top + 32);
                let tww = (b.x0 + 140, top, b.x0 + 272, top + 32);
                let btn_open_w = 128;
                let btn_refresh_w = 120;
                let bo = (b.x0 + b.w - btn_open_w, top, b.x0 + b.w, top + 32);
                let br = (bo.0 - 8 - btn_refresh_w, top, bo.0 - 8, top + 32);
                (tl, tww, br, bo)
            };
            let t0 = b.controls.len();
            b.controls.push(ControlSlot {
                rect: tab_l,
                kind: ControlKind::TabPill {
                    label: "launcher.log".to_string(),
                    selected: log_tab == LogTab::Launcher,
                },
                enabled: true,
                action: Action::SwitchLog(LogTab::Launcher),
                tooltip: "Starter-Protokoll anzeigen".to_string(),
                a11y_name: "launcher.log".to_string(),
            });
            let t1 = b.controls.len();
            b.controls.push(ControlSlot {
                rect: tab_w,
                kind: ControlKind::TabPill {
                    label: "watcher.log".to_string(),
                    selected: log_tab == LogTab::Watcher,
                },
                enabled: true,
                action: Action::SwitchLog(LogTab::Watcher),
                tooltip: "Watcher-Protokoll anzeigen".to_string(),
                a11y_name: "watcher.log".to_string(),
            });
            let b0 = b.controls.len();
            b.controls.push(ControlSlot {
                rect: btn_refresh,
                kind: ControlKind::Button {
                    label: "Aktualisieren".to_string(),
                },
                enabled: true,
                action: Action::Refresh,
                tooltip: "Protokolle und Status neu laden".to_string(),
                a11y_name: "Aktualisieren".to_string(),
            });
            let b1 = b.controls.len();
            b.controls.push(ControlSlot {
                rect: btn_open,
                kind: ControlKind::Button {
                    label: "Ordner öffnen".to_string(),
                },
                enabled: true,
                action: Action::OpenDataDir,
                tooltip: "Datenordner im Explorer öffnen".to_string(),
                a11y_name: "Ordner öffnen".to_string(),
            });
            b.blocks.push(LayoutBlock::LogHeader {
                tab_indices: [t0, t1],
                btn_indices: vec![b0, b1],
            });
            b.y += bar_h + 6;

            let raw_lines = match log_tab {
                LogTab::Launcher => &snap.launcher_log,
                LogTab::Watcher => &snap.watcher_log,
            };
            let filtered: Vec<String> = raw_lines
                .iter()
                .rev()
                .filter_map(|raw| {
                    let formatted = format_log_line(raw);
                    matches_query(q, &[raw.as_str(), formatted.as_str()]).then_some(formatted)
                })
                .collect();
            let line_h = 19;
            let min_box_h = (view_h - bar_h - 32).max(220);
            let needed_h = (filtered.len() as i32 * line_h + 36).max(min_box_h);
            let box_top = b.y - b.scroll_y;
            b.blocks.push(LayoutBlock::LogSurface {
                rect: (b.x0, box_top, b.x0 + b.w, box_top + needed_h),
                lines: filtered,
            });
            b.y += needed_h + 12;
        }
        Page::About => {
            let mut total_shown = 0usize;
            if matches_query(
                q,
                &[
                    "Reforge Suite",
                    "Suite-Informationen",
                    "Version",
                    "Datenordner",
                    "Komponenten",
                    "Hooks",
                    "Info",
                ],
            ) {
                b.section("Suite-Informationen");
                let top = b.y - b.scroll_y;
                let panel_h = 200;
                let built_count = COMPONENTS.iter().filter(|c| !c.planned).count() + 1;
                let planned_count = COMPONENTS.iter().filter(|c| c.planned).count();
                b.blocks.push(LayoutBlock::InfoPanel {
                    rect: (b.x0, top, b.x0 + b.w, top + panel_h),
                    title: "Reforge Suite".to_string(),
                    subtitle: "Native Rust-Ersatzkomponenten für Windows 11".to_string(),
                    rows: vec![
                        ("Version".to_string(), env!("CARGO_PKG_VERSION").to_string()),
                        (
                            "Datenordner".to_string(),
                            snap.root_dir.to_string_lossy().into_owned(),
                        ),
                        (
                            "Komponenten".to_string(),
                            format!("{built_count} gebaut, {planned_count} geplant"),
                        ),
                        (
                            "Aktive Hooks".to_string(),
                            snap.active_hook_count().to_string(),
                        ),
                        (
                            "Installierte Programme".to_string(),
                            format!(
                                "{} Dateien ({})",
                                snap.installed_bins.len(),
                                format_bytes_de(snap.bin_total_bytes())
                            ),
                        ),
                    ],
                });
                b.y += panel_h + 12;
                total_shown += 1;
            }

            let mut comps_shown = 0usize;
            for comp in &COMPONENTS {
                if !matches_query(
                    q,
                    &[
                        comp.title,
                        comp.status_detail,
                        comp.exe_name.unwrap_or(""),
                        comp.key,
                    ],
                ) {
                    continue;
                }
                if comps_shown == 0 {
                    b.section("Alle Komponenten");
                }
                let status = if comp.planned {
                    "Geplant"
                } else if comp.hookable && snap.has_manifest(comp.key) {
                    "Installiert"
                } else if comp.exe_name.and_then(|e| snap.find_bin(e)).is_some() {
                    "Bereit"
                } else {
                    "Nicht installiert"
                };
                b.card(
                    comp.glyph,
                    if comp.planned {
                        CenterTheme::TEXT_MUTED
                    } else {
                        CenterTheme::ACCENT
                    },
                    comp.title,
                    comp.status_detail,
                    Some(StatusPill {
                        label: status.to_string(),
                        kind: if comp.planned {
                            PillKind::Planned
                        } else if status == "Installiert" {
                            PillKind::Installed
                        } else if status == "Bereit" {
                            PillKind::Ready
                        } else {
                            PillKind::Planned
                        },
                    }),
                    None,
                );
                comps_shown += 1;
                total_shown += 1;
            }
            if total_shown == 0 && !q.is_empty() {
                b.empty(format!("Keine Treffer für „{q}“."));
            }
        }
    }

    let content_height = (b.y - start_y + 20).max(0);
    (content_height, b.blocks, b.controls)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{InstalledBin, ManifestSummary};
    use std::path::PathBuf;

    fn sample_snapshot() -> SuiteSnapshot {
        SuiteSnapshot {
            root_dir: PathBuf::from("C:\\Data\\Reforge"),
            bin_dir: PathBuf::from("C:\\Data\\Reforge\\bin"),
            cache_dir: PathBuf::from("C:\\Data\\Reforge\\cache"),
            disabled_path: PathBuf::from("C:\\Data\\Reforge\\disabled"),
            kill_switch_active: false,
            manifests: vec![ManifestSummary {
                file_name: "manifest-explorer.json".to_string(),
                component: "explorer".to_string(),
                change_count: 4,
                file_bytes: 512,
                path: PathBuf::from("C:\\Data\\Reforge\\manifest-explorer.json"),
            }],
            installed_bins: vec![
                InstalledBin {
                    name: "reforge-explorer.exe".to_string(),
                    path: PathBuf::from("C:\\Data\\Reforge\\bin\\reforge-explorer.exe"),
                    size_bytes: 1_500_000,
                    from_bin_dir: true,
                },
                InstalledBin {
                    name: "reforge-photos.exe".to_string(),
                    path: PathBuf::from("C:\\Data\\Reforge\\bin\\reforge-photos.exe"),
                    size_bytes: 900_000,
                    from_bin_dir: true,
                },
            ],
            cache_bytes: 4096,
            cache_files: 3,
            launcher_log: vec!["ok start".to_string(), "fallback".to_string()],
            watcher_log: vec!["watching".to_string()],
        }
    }

    #[test]
    fn page_arg_round_trip() {
        for p in Page::ALL {
            assert_eq!(Page::from_arg(p.as_arg()), Some(p));
        }
        assert_eq!(Page::from_arg("unknown"), None);
    }

    #[test]
    fn search_filters_components_and_home_cards() {
        let snap = sample_snapshot();
        let drift = BTreeMap::new();
        let full = CenterLayout::compute(
            1280,
            800,
            Page::Components,
            "",
            &snap,
            &drift,
            false,
            LogTab::Launcher,
            0,
            None,
        );
        let filtered = CenterLayout::compute(
            1280,
            800,
            Page::Components,
            "video",
            &snap,
            &drift,
            false,
            LogTab::Launcher,
            0,
            None,
        );
        let full_cards = full
            .blocks
            .iter()
            .filter(|b| matches!(b, LayoutBlock::Card { .. }))
            .count();
        let filtered_cards = filtered
            .blocks
            .iter()
            .filter(|b| matches!(b, LayoutBlock::Card { .. }))
            .count();
        assert!(full_cards >= 12);
        assert_eq!(filtered_cards, 2);

        let none = CenterLayout::compute(
            1280,
            800,
            Page::Components,
            "zzzzzz",
            &snap,
            &drift,
            false,
            LogTab::Launcher,
            0,
            None,
        );
        assert!(
            none.blocks
                .iter()
                .any(|b| matches!(b, LayoutBlock::EmptyNotice { .. }))
        );
    }

    #[test]
    fn hit_test_finds_back_nav_search_and_controls() {
        let snap = sample_snapshot();
        let drift = BTreeMap::new();
        let layout = CenterLayout::compute(
            1280,
            800,
            Page::Home,
            "kill",
            &snap,
            &drift,
            true,
            LogTab::Launcher,
            0,
            None,
        );
        assert_eq!(
            layout.hit_test(layout.back_btn_rect.0 + 4, layout.back_btn_rect.1 + 4),
            Some((HitTarget::BackButton, layout.back_btn_rect))
        );
        // Search box sits centered inside the 48 px top title bar.
        assert_eq!(layout.search_rect.1, 8);
        assert_eq!(layout.search_rect.3, 40);
        let center_x = (layout.search_rect.0 + layout.search_rect.2) / 2;
        assert!((center_x - 640).abs() <= 2);

        let nav0 = layout.nav_rects[0];
        assert_eq!(
            layout.hit_test(nav0.0 + 10, nav0.1 + 10),
            Some((HitTarget::Nav(0), nav0))
        );
        assert_eq!(
            layout.hit_test(layout.search_rect.0 + 8, layout.search_rect.1 + 8),
            Some((HitTarget::SearchBox, layout.search_rect))
        );
        assert!(layout.search_clear_rect.is_some());
        let cr = layout.search_clear_rect.unwrap();
        assert_eq!(
            layout.hit_test(cr.0 + 2, cr.1 + 2),
            Some((HitTarget::SearchClear, cr))
        );
        let ctrl = &layout.controls[0];
        assert_eq!(ctrl.action, Action::ToggleKillSwitch);
        assert_eq!(
            layout.hit_test(ctrl.rect.0 + 4, ctrl.rect.1 + 4),
            Some((HitTarget::Control(0), ctrl.rect))
        );
    }

    #[test]
    fn settings_json_round_trip() {
        let s = CenterSettings {
            window: Some(WindowRect {
                x: 10,
                y: 20,
                width: 1280,
                height: 800,
                maximized: false,
            }),
            last_page: Page::Safety,
            log_tab: LogTab::Watcher,
        };
        let raw = serde_json::to_string(&s).unwrap();
        let back: CenterSettings = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn quicksettings_and_rf_cards_cover_resident_and_cli() {
        let mut snap = sample_snapshot();
        snap.installed_bins.push(InstalledBin {
            name: "reforge-quicksettings.exe".to_string(),
            path: PathBuf::from("C:\\Data\\Reforge\\bin\\reforge-quicksettings.exe"),
            size_bytes: 750_000,
            from_bin_dir: true,
        });
        snap.installed_bins.push(InstalledBin {
            name: "rf.exe".to_string(),
            path: PathBuf::from("C:\\Data\\Reforge\\bin\\rf.exe"),
            size_bytes: 420_000,
            from_bin_dir: true,
        });
        let drift = BTreeMap::new();
        let layout = CenterLayout::compute(
            1280,
            800,
            Page::Components,
            "",
            &snap,
            &drift,
            false,
            LogTab::Launcher,
            0,
            None,
        );
        let card = layout
            .blocks
            .iter()
            .find_map(|b| match b {
                LayoutBlock::Card {
                    title,
                    pill,
                    control_idx,
                    ..
                } if title == "Schnelleinstellungen" => Some((pill.as_ref(), *control_idx)),
                _ => None,
            })
            .expect("Schnelleinstellungen card should be present");
        let pill = card.0.expect("status pill should be present");
        assert_eq!(pill.label, "Bereit");
        assert_eq!(pill.kind, PillKind::Ready);
        let slot = &layout.controls[card.1.expect("open button should be present")];
        assert!(matches!(
            &slot.kind,
            ControlKind::Button { label } if label == "Öffnen"
        ));
        assert!(matches!(
            &slot.action,
            Action::OpenApp(p) if p.ends_with("reforge-quicksettings.exe")
        ));

        let resident = layout.controls.iter().find(|c| {
            matches!(&c.action, Action::OpenAppArgs { path, args } if path.ends_with("reforge-quicksettings.exe") && args == &vec!["--resident".to_string()])
        });
        assert!(resident.is_some(), "resident launch button should exist");

        let rf_card = layout.blocks.iter().find_map(|b| match b {
            LayoutBlock::Card {
                title,
                subtitle,
                pill,
                ..
            } if title == "Schnelle Befehle (rf.exe)" => Some((subtitle.clone(), pill.clone())),
            _ => None,
        });
        let (rf_sub, rf_pill) = rf_card.expect("rf.exe card should be present");
        assert!(rf_sub.contains("rf.exe"));
        assert_eq!(rf_pill.unwrap().label, "Bereit");
    }

    #[test]
    fn safety_page_displays_drift_badges() {
        let snap = sample_snapshot();
        let mut drift = BTreeMap::new();
        drift.insert("explorer".to_string(), DriftState::Active);
        drift.insert(
            "photos".to_string(),
            DriftState::Drift(vec!["HKCU\\Software\\Classes\\.png differs".to_string()]),
        );
        drift.insert("player".to_string(), DriftState::Inactive);

        let layout = CenterLayout::compute(
            1280,
            800,
            Page::Safety,
            "",
            &snap,
            &drift,
            false,
            LogTab::Launcher,
            0,
            None,
        );
        let labels: Vec<String> = layout
            .blocks
            .iter()
            .filter_map(|b| match b {
                LayoutBlock::Card { title, pill, .. } => {
                    pill.as_ref().map(|p| format!("{title}: {}", p.label))
                }
                _ => None,
            })
            .collect();
        assert!(labels.iter().any(|l| l == "Explorer-Ordner-Hook: Aktiv"));
        assert!(
            labels
                .iter()
                .any(|l| l == "Photos Dateiverknüpfung: Drift erkannt")
        );
        assert!(
            labels
                .iter()
                .any(|l| l == "Video-Player Dateiverknüpfung: Inaktiv")
        );
    }

    #[test]
    fn logs_header_wraps_without_overlap_at_640() {
        let snap = sample_snapshot();
        let drift = BTreeMap::new();
        let layout = CenterLayout::compute(
            640,
            480,
            Page::Logs,
            "",
            &snap,
            &drift,
            false,
            LogTab::Launcher,
            0,
            None,
        );
        assert_eq!(layout.controls.len(), 4);
        for i in 0..layout.controls.len() {
            for j in (i + 1)..layout.controls.len() {
                let a = layout.controls[i].rect;
                let b = layout.controls[j].rect;
                let overlaps = a.0 < b.2 && a.2 > b.0 && a.1 < b.3 && a.3 > b.1;
                assert!(
                    !overlaps,
                    "log header controls {i} ({a:?}) and {j} ({b:?}) overlap at 640x480"
                );
            }
        }
    }

    #[test]
    fn search_zero_matches_clean_empty_state_all_pages() {
        let snap = sample_snapshot();
        let drift = BTreeMap::new();
        for page in [
            Page::Home,
            Page::Components,
            Page::Safety,
            Page::Storage,
            Page::About,
        ] {
            let layout = CenterLayout::compute(
                1280,
                800,
                page,
                "zzzzzz_no_match",
                &snap,
                &drift,
                false,
                LogTab::Launcher,
                0,
                None,
            );
            let cards = layout
                .blocks
                .iter()
                .filter(|b| matches!(b, LayoutBlock::Card { .. }))
                .count();
            let panels = layout
                .blocks
                .iter()
                .filter(|b| matches!(b, LayoutBlock::InfoPanel { .. }))
                .count();
            let empties = layout
                .blocks
                .iter()
                .filter(|b| matches!(b, LayoutBlock::EmptyNotice { .. }))
                .count();
            assert_eq!(
                (cards, panels, empties),
                (0, 0, 1),
                "page {page:?} should show exactly 1 EmptyNotice on 0 matches"
            );
        }
    }

    #[test]
    fn search_unicode_german_case_insensitive() {
        assert!(matches_query("öffnen", &["ÖFFNEN"]));
        assert!(matches_query("ÄPFEL", &["äpfel"]));
        assert!(matches_query("verknüpfung", &["Photos Dateiverknüpfung"]));
        assert!(!matches_query("über", &["unter"]));

        let mut snap = sample_snapshot();
        snap.installed_bins.push(InstalledBin {
            name: "reforge-quicksettings.exe".to_string(),
            path: PathBuf::from("C:\\Data\\Reforge\\bin\\reforge-quicksettings.exe"),
            size_bytes: 1000,
            from_bin_dir: true,
        });
        let drift = BTreeMap::new();
        let layout = CenterLayout::compute(
            1280,
            800,
            Page::Components,
            "RESIDENT",
            &snap,
            &drift,
            false,
            LogTab::Launcher,
            0,
            None,
        );
        let cards = layout
            .blocks
            .iter()
            .filter(|b| matches!(b, LayoutBlock::Card { .. }))
            .count();
        assert_eq!(
            cards, 2,
            "search for RESIDENT should match Schnelleinstellungen + Resident sub-card"
        );

        let sub_only = CenterLayout::compute(
            1280,
            800,
            Page::Components,
            "HINTERGRUND",
            &snap,
            &drift,
            false,
            LogTab::Launcher,
            0,
            None,
        );
        let sub_cards = sub_only
            .blocks
            .iter()
            .filter(|b| matches!(b, LayoutBlock::Card { .. }))
            .count();
        assert_eq!(
            sub_cards, 1,
            "sub-card search for HINTERGRUND should match 1 card"
        );
    }

    #[test]
    fn corrupt_and_empty_settings_fallback_to_default() {
        assert!(serde_json::from_str::<CenterSettings>("").is_err());
        assert!(serde_json::from_str::<CenterSettings>("{broken").is_err());
        assert!(serde_json::from_str::<CenterSettings>(r#"{"last_page":"bogus"}"#).is_err());
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!(
            "reforge-center-corrupt-{}-{nanos}.json",
            std::process::id()
        ));
        std::fs::write(&p, "{not valid json").unwrap();
        let loaded: CenterSettings = reforge_kit::settings::load_json_or_default(&p);
        assert_eq!(loaded, CenterSettings::default());
        std::fs::write(&p, "").unwrap();
        let loaded_empty: CenterSettings = reforge_kit::settings::load_json_or_default(&p);
        assert_eq!(loaded_empty, CenterSettings::default());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn no_em_dash_in_state_source() {
        assert!(!include_str!("state.rs").contains('\u{2014}'));
    }
}
