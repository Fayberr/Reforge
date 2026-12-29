//! Portable state, layout geometry, hit-testing, and dry-run actions for Reforge Quick Settings.

use reforge_kit::color::DirtyRect;
use reforge_win::quick_settings::{DisplayTopology, NetKind, PowerMode, QuickSettingsSnapshot};
use serde::{Deserialize, Serialize};

use crate::theme::QsTheme;

/// Active view inside the Quick Settings flyout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Page {
    #[default]
    Main,
    Audio,
    Network,
    Bluetooth,
    Project,
    Power,
    Accessibility,
}

impl Page {
    pub fn title(self) -> &'static str {
        match self {
            Page::Main => "Schnelleinstellungen",
            Page::Audio => "Soundausgabe & Mixer",
            Page::Network => "Netzwerk",
            Page::Bluetooth => "Bluetooth",
            Page::Project => "Projizieren",
            Page::Power => "Energiemodus",
            Page::Accessibility => "Barrierefreiheit",
        }
    }

    pub fn settings_uri(self) -> &'static str {
        match self {
            Page::Main => "ms-settings:",
            Page::Audio => "ms-settings:sound",
            Page::Network => "ms-settings:network",
            Page::Bluetooth => "ms-settings:bluetooth",
            Page::Project => "ms-settings:display",
            Page::Power => "ms-settings:powersleep",
            Page::Accessibility => "ms-settings:easeofaccess",
        }
    }

    pub fn footer_link_label(self) -> &'static str {
        match self {
            Page::Main => "Alle Einstellungen",
            Page::Audio => "Weitere Soundeinstellungen",
            Page::Network => "Weitere Netzwerkeinstellungen",
            Page::Bluetooth => "Weitere Bluetooth-Einstellungen",
            Page::Project => "Weitere Anzeigeeinstellungen",
            Page::Power => "Weitere Energieeinstellungen",
            Page::Accessibility => "Weitere Barrierefreiheit-Einstellungen",
        }
    }
}

/// Number of tile pages on `Page::Main` (stock shows the same right-edge pager).
pub const MAIN_PAGES: u8 = 2;

/// Quick action tiles. Page 1 is the stock 26H2 set and order, page 2 holds the Reforge extras.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TileId {
    Network,
    Bluetooth,
    Airplane,
    Accessibility,
    LiveCaptions,
    NightLight,
    Power,
    Project,
    Center,
}

impl TileId {
    pub const PAGE1: [TileId; 6] = [
        TileId::Network,
        TileId::Bluetooth,
        TileId::Airplane,
        TileId::Accessibility,
        TileId::LiveCaptions,
        TileId::NightLight,
    ];
    pub const PAGE2: [TileId; 3] = [TileId::Power, TileId::Project, TileId::Center];

    pub fn page_tiles(main_page: u8) -> &'static [TileId] {
        if main_page == 0 {
            &Self::PAGE1
        } else {
            &Self::PAGE2
        }
    }

    /// Split pill with a separate chevron half.
    pub fn is_split(self) -> bool {
        matches!(
            self,
            TileId::Network | TileId::Bluetooth | TileId::Power | TileId::Project
        )
    }

    pub fn grid_pos(self) -> (i32, i32) {
        match self {
            TileId::Network | TileId::Power => (0, 0),
            TileId::Bluetooth | TileId::Project => (1, 0),
            TileId::Airplane | TileId::Center => (2, 0),
            TileId::Accessibility => (0, 1),
            TileId::LiveCaptions => (1, 1),
            TileId::NightLight => (2, 1),
        }
    }

    pub fn target_page(self) -> Option<Page> {
        match self {
            TileId::Network => Some(Page::Network),
            TileId::Bluetooth => Some(Page::Bluetooth),
            TileId::Power => Some(Page::Power),
            TileId::Accessibility => Some(Page::Accessibility),
            TileId::Project => Some(Page::Project),
            TileId::Airplane | TileId::LiveCaptions | TileId::NightLight | TileId::Center => None,
        }
    }
}

/// Asynchronous monitor brightness probe status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrightnessState {
    #[default]
    Probing,
    Available(u8),
    Unsupported,
}

/// Active slider being dragged by the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragTarget {
    Brightness,
    Volume,
    Session(usize),
}

/// Persisted lightweight settings stored in `%LOCALAPPDATA%\Reforge\quicksettings.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QsSettings {
    #[serde(default = "default_last_volume")]
    pub last_volume: u8,
}

fn default_last_volume() -> u8 {
    50
}

impl Default for QsSettings {
    fn default() -> Self {
        Self {
            last_volume: default_last_volume(),
        }
    }
}

/// Hover and hit-test target across every page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HitTarget {
    TileMain(TileId),
    TileChevron(TileId),
    PagerUp,
    PagerDown,
    PagerDot(u8),
    BrightnessSlider,
    VolumeMute,
    VolumeSlider,
    VolumeChevron,
    FooterSettings,
    BackButton,
    SubpageFooterLink,
    AudioDevice(usize),
    MixerMute(usize),
    MixerSlider(usize),
    ProjectOption(usize),
    PowerOption(usize),
    AccessibilityItem(usize),
}

impl HitTarget {
    pub fn uia_id(self) -> i32 {
        match self {
            HitTarget::TileMain(t) => 100 + t as i32 * 2,
            HitTarget::TileChevron(t) => 101 + t as i32 * 2,
            HitTarget::PagerUp => 150,
            HitTarget::PagerDown => 151,
            HitTarget::PagerDot(i) => 152 + i32::from(i),
            HitTarget::BrightnessSlider => 200,
            HitTarget::VolumeMute => 201,
            HitTarget::VolumeSlider => 202,
            HitTarget::VolumeChevron => 203,
            HitTarget::FooterSettings => 301,
            HitTarget::BackButton => 400,
            HitTarget::SubpageFooterLink => 401,
            HitTarget::AudioDevice(i) => 500 + i as i32,
            HitTarget::MixerMute(i) => 600 + i as i32 * 2,
            HitTarget::MixerSlider(i) => 601 + i as i32 * 2,
            HitTarget::ProjectOption(i) => 700 + i as i32,
            HitTarget::PowerOption(i) => 800 + i as i32,
            HitTarget::AccessibilityItem(i) => 900 + i as i32,
        }
    }
}

/// Computed rectangle for one quick action tile.
#[derive(Clone, Copy, Debug)]
pub struct TileRect {
    pub id: TileId,
    pub pill: DirtyRect,
    pub main_zone: DirtyRect,
    pub chevron_zone: Option<DirtyRect>,
    pub caption: DirtyRect,
}

/// Computed geometry for a slider row.
#[derive(Clone, Copy, Debug)]
pub struct SliderRect {
    pub icon_btn: DirtyRect,
    pub track: DirtyRect,
    pub chevron_btn: Option<DirtyRect>,
}

/// Accessibility item descriptor on `Page::Accessibility`.
#[derive(Clone, Copy, Debug)]
pub struct AccessibilityEntry {
    pub label: &'static str,
    pub detail: &'static str,
    pub glyph: &'static str,
    pub uri: &'static str,
}

pub const ACCESSIBILITY_ITEMS: [AccessibilityEntry; 4] = [
    AccessibilityEntry {
        label: "Bildschirmlupe",
        detail: "Inhalte auf dem Bildschirm vergrößern",
        glyph: "\u{E8A3}",
        uri: "ms-settings:easeofaccess-magnifier",
    },
    AccessibilityEntry {
        label: "Farbfilter",
        detail: "Kontrast und Farbwahrnehmung anpassen",
        glyph: "\u{E790}",
        uri: "ms-settings:easeofaccess-colorfilter",
    },
    AccessibilityEntry {
        label: "Hoher Kontrast",
        detail: "Kontrastdesigns aktivieren",
        glyph: "\u{E793}",
        uri: "ms-settings:easeofaccess-highcontrast",
    },
    AccessibilityEntry {
        label: "Alle Optionen",
        detail: "Barrierefreiheit in den Einstellungen öffnen",
        glyph: "\u{E776}",
        uri: "ms-settings:easeofaccess",
    },
];

pub const PROJECT_OPTIONS: [(DisplayTopology, &str, &str, &str); 4] = [
    (
        DisplayTopology::PcScreenOnly,
        "Nur PC-Bildschirm",
        "Nur auf dem Hauptbildschirm anzeigen",
        "\u{E7F4}",
    ),
    (
        DisplayTopology::Duplicate,
        "Duplizieren",
        "Dasselbe Bild auf allen Bildschirmen",
        "\u{E8B9}",
    ),
    (
        DisplayTopology::Extend,
        "Erweitern",
        "Desktop über alle Bildschirme verteilen",
        "\u{E7F4}",
    ),
    (
        DisplayTopology::SecondScreenOnly,
        "Nur zweiter Bildschirm",
        "Nur auf dem externen Bildschirm anzeigen",
        "\u{E7F4}",
    ),
];

pub const POWER_OPTIONS: [(&str, &str); 3] = [
    ("Energiesparmodus", "Niedriger Energieverbrauch"),
    ("Ausbalanciert", "Standard für Alltag und Arbeit"),
    ("Höchstleistung", "Maximale CPU-Leistung"),
];

/// Side effect requested by a user interaction. Never executed when `state.dry_run` is `true`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SideEffect {
    None,
    SetMasterVolume(u8),
    SetMasterMute(bool),
    SetBrightness(u8),
    SetSessionVolume { pid: u32, pct: u8 },
    SetSessionMute { pid: u32, muted: bool },
    SetPowerMode(PowerMode),
    SetDisplayTopology(DisplayTopology),
    OpenSettings(&'static str),
    OpenCenter,
    LaunchLiveCaptions,
    SetDefaultAudio(String),
    CloseFlyout,
}

/// Complete layout geometry for the current page and scroll offset.
#[derive(Clone, Debug)]
pub struct QsLayout {
    pub page: Page,
    pub tiles: Vec<TileRect>,
    pub pager_up: Option<DirtyRect>,
    pub pager_down: Option<DirtyRect>,
    pub pager_dots: [DirtyRect; MAIN_PAGES as usize],
    /// Only on the second tile page.
    pub brightness_slider: Option<SliderRect>,
    pub volume_slider: SliderRect,
    pub footer_rect: DirtyRect,
    pub footer_settings: DirtyRect,
    pub back_btn: DirtyRect,
    pub sub_body: DirtyRect,
    pub sub_footer_link: DirtyRect,
    pub audio_device_rects: Vec<DirtyRect>,
    pub mixer_header_y: i32,
    pub mixer_mute_rects: Vec<DirtyRect>,
    pub mixer_track_rects: Vec<DirtyRect>,
    pub mixer_row_rects: Vec<DirtyRect>,
    pub project_rects: Vec<DirtyRect>,
    pub power_rects: Vec<DirtyRect>,
    pub accessibility_rects: Vec<DirtyRect>,
    pub content_height: i32,
    pub max_scroll: i32,
}

/// Portable runtime state for the flyout.
#[derive(Clone, Debug)]
pub struct QsState {
    pub snapshot: QuickSettingsSnapshot,
    pub brightness: BrightnessState,
    pub page: Page,
    pub dry_run: bool,
    pub scroll_y: i32,
    pub dragging: Option<DragTarget>,
    pub settings: QsSettings,
    pub status_hint: Option<String>,
    /// Which tile page `Page::Main` shows, `0..MAIN_PAGES`.
    pub main_page: u8,
    /// Keyboard focus target used for keyboard navigation.
    pub focus: Option<HitTarget>,
    /// Whether the white keyboard focus ring should be painted.
    /// Hidden by default on mouse open, hover, click, page switch, and re-show;
    /// revealed on keyboard navigation (`Tab`, arrows, `Enter`, `Space`).
    pub keyboard_focus_visible: bool,
}

impl QsState {
    pub fn new(snapshot: QuickSettingsSnapshot, settings: QsSettings, dry_run: bool) -> Self {
        let brightness = match snapshot.display.brightness_pct {
            Some(pct) => BrightnessState::Available(pct),
            None => BrightnessState::Probing,
        };
        Self {
            snapshot,
            brightness,
            page: Page::Main,
            dry_run,
            scroll_y: 0,
            dragging: None,
            settings,
            status_hint: None,
            main_page: 0,
            focus: Some(HitTarget::TileMain(TileId::Network)),
            keyboard_focus_visible: false,
        }
    }

    pub fn set_page(&mut self, page: Page) {
        self.page = page;
        self.scroll_y = 0;
        self.dragging = None;
        self.status_hint = None;
        self.keyboard_focus_visible = false;
    }

    /// Switch the tile page, clamped to the existing pages. Returns whether it changed.
    pub fn set_main_page(&mut self, main_page: u8) -> bool {
        let next = main_page.min(MAIN_PAGES - 1);
        if next == self.main_page {
            return false;
        }
        self.main_page = next;
        self.dragging = None;
        self.status_hint = None;
        self.keyboard_focus_visible = false;
        if self.focus.is_some() {
            self.focus = self.focus_order().first().copied();
        }
        true
    }

    /// Wheel notch or `PageUp`/`PageDown` on the tile grid: `down` goes to the next page.
    pub fn flip_main_page(&mut self, down: bool) -> bool {
        let next = if down {
            self.main_page.saturating_add(1)
        } else {
            self.main_page.saturating_sub(1)
        };
        self.set_main_page(next)
    }

    /// Back to how a fresh flyout looks (used by the resident process on every show).
    pub fn reset_view(&mut self) {
        self.set_page(Page::Main);
        self.main_page = 0;
        self.focus = Some(HitTarget::TileMain(TileId::Network));
        self.keyboard_focus_visible = false;
    }

    /// Pointer hover/movement hides the keyboard focus ring.
    /// Returns `true` if visibility changed and the window should repaint.
    pub fn handle_pointer_move(&mut self) -> bool {
        if self.keyboard_focus_visible {
            self.keyboard_focus_visible = false;
            true
        } else {
            false
        }
    }

    pub fn apply_brightness_probe(&mut self, value: Option<u8>) {
        match value {
            Some(pct) => {
                let clamped = pct.min(100);
                self.brightness = BrightnessState::Available(clamped);
                self.snapshot.display.brightness_pct = Some(clamped);
            }
            None => {
                self.brightness = BrightnessState::Unsupported;
                self.snapshot.display.brightness_pct = None;
            }
        }
    }

    pub fn layout(&self) -> QsLayout {
        compute_layout(self.page, self.main_page, &self.snapshot, self.scroll_y)
    }

    pub fn scroll_by(&mut self, delta_px: i32) {
        let layout = self.layout();
        self.scroll_y = (self.scroll_y + delta_px).clamp(0, layout.max_scroll);
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<(HitTarget, DirtyRect)> {
        let layout = self.layout();
        match self.page {
            Page::Main => {
                for t in &layout.tiles {
                    if let Some(cz) = t.chevron_zone
                        && rect_contains(cz, x, y)
                    {
                        return Some((HitTarget::TileChevron(t.id), cz));
                    }
                    if rect_contains(t.main_zone, x, y) {
                        return Some((HitTarget::TileMain(t.id), t.main_zone));
                    }
                }
                let mut fixed = vec![
                    (HitTarget::VolumeMute, layout.volume_slider.icon_btn),
                    (HitTarget::FooterSettings, layout.footer_settings),
                ];
                if let Some(r) = layout.pager_up {
                    fixed.push((HitTarget::PagerUp, r));
                }
                if let Some(r) = layout.pager_down {
                    fixed.push((HitTarget::PagerDown, r));
                }
                for (i, &r) in layout.pager_dots.iter().enumerate() {
                    fixed.push((HitTarget::PagerDot(i as u8), r));
                }
                if let Some(cv) = layout.volume_slider.chevron_btn {
                    fixed.push((HitTarget::VolumeChevron, cv));
                }
                if let Some(bs) = layout.brightness_slider
                    && matches!(self.brightness, BrightnessState::Available(_))
                {
                    fixed.push((HitTarget::BrightnessSlider, expand_slider_hit(bs.track)));
                }
                fixed.push((
                    HitTarget::VolumeSlider,
                    expand_slider_hit(layout.volume_slider.track),
                ));
                fixed.into_iter().find(|(_, r)| rect_contains(*r, x, y))
            }
            sub => {
                if rect_contains(layout.back_btn, x, y) {
                    return Some((HitTarget::BackButton, layout.back_btn));
                }
                if rect_contains(layout.sub_footer_link, x, y) {
                    return Some((HitTarget::SubpageFooterLink, layout.sub_footer_link));
                }
                if !rect_contains(layout.sub_body, x, y) {
                    return None;
                }
                match sub {
                    Page::Audio => {
                        for (i, &r) in layout.audio_device_rects.iter().enumerate() {
                            if rect_contains(r, x, y) {
                                return Some((HitTarget::AudioDevice(i), r));
                            }
                        }
                        for (i, &r) in layout.mixer_mute_rects.iter().enumerate() {
                            if rect_contains(r, x, y) {
                                return Some((HitTarget::MixerMute(i), r));
                            }
                        }
                        for (i, &tr) in layout.mixer_track_rects.iter().enumerate() {
                            let hr = expand_slider_hit(tr);
                            if rect_contains(hr, x, y) {
                                return Some((HitTarget::MixerSlider(i), hr));
                            }
                        }
                        None
                    }
                    Page::Project => layout
                        .project_rects
                        .iter()
                        .enumerate()
                        .find(|(_, r)| rect_contains(**r, x, y))
                        .map(|(i, r)| (HitTarget::ProjectOption(i), *r)),
                    Page::Power => layout
                        .power_rects
                        .iter()
                        .enumerate()
                        .find(|(_, r)| rect_contains(**r, x, y))
                        .map(|(i, r)| (HitTarget::PowerOption(i), *r)),
                    Page::Accessibility => layout
                        .accessibility_rects
                        .iter()
                        .enumerate()
                        .find(|(_, r)| rect_contains(**r, x, y))
                        .map(|(i, r)| (HitTarget::AccessibilityItem(i), *r)),
                    Page::Network | Page::Bluetooth | Page::Main => None,
                }
            }
        }
    }

    pub fn tooltip_for(&self, target: HitTarget) -> String {
        match target {
            HitTarget::TileMain(TileId::Network) => {
                format!("Netzwerk: {}", self.snapshot.network.primary_label)
            }
            HitTarget::TileChevron(TileId::Network) => "Netzwerkliste öffnen".to_string(),
            HitTarget::TileMain(TileId::Bluetooth) => {
                if self.snapshot.bluetooth.radio_on {
                    "Bluetooth aktiv".to_string()
                } else {
                    "Bluetooth aus".to_string()
                }
            }
            HitTarget::TileChevron(TileId::Bluetooth) => "Bluetooth-Geräte öffnen".to_string(),
            HitTarget::TileMain(TileId::Airplane) => "Flugzeugmodus-Einstellungen".to_string(),
            HitTarget::TileMain(TileId::LiveCaptions) => "Liveuntertitel starten".to_string(),
            HitTarget::TileMain(TileId::NightLight) => {
                if self.snapshot.display.night_light_on {
                    "Nachtmodus ist aktiv (Einstellungen öffnen)".to_string()
                } else {
                    "Nachtmodus öffnen".to_string()
                }
            }
            HitTarget::TileMain(TileId::Power) => {
                format!(
                    "Energiemodus: {}",
                    power_mode_caption(&self.snapshot.power.mode)
                )
            }
            HitTarget::TileChevron(TileId::Power) => "Energiemodus auswählen".to_string(),
            HitTarget::TileMain(TileId::Accessibility) => {
                "Barrierefreiheit-Optionen öffnen".to_string()
            }
            HitTarget::TileMain(TileId::Project) => {
                format!(
                    "Projizieren: {}",
                    topology_caption(self.snapshot.display.topology)
                )
            }
            HitTarget::TileChevron(TileId::Project) => "Projektionsmodus wählen".to_string(),
            HitTarget::TileMain(TileId::Center) => "Reforge Center öffnen".to_string(),
            HitTarget::PagerUp => "Vorherige Seite".to_string(),
            HitTarget::PagerDown => "Nächste Seite".to_string(),
            HitTarget::PagerDot(i) => format!("Seite {} von {MAIN_PAGES}", i + 1),
            HitTarget::BrightnessSlider => match self.brightness {
                BrightnessState::Available(p) => format!("Helligkeit: {p} %"),
                BrightnessState::Probing => "Helligkeit wird abgefragt...".to_string(),
                BrightnessState::Unsupported => "Helligkeit nicht unterstützt".to_string(),
            },
            HitTarget::VolumeMute => {
                if self.snapshot.audio.muted {
                    "Stummschaltung aufheben".to_string()
                } else {
                    "Stummschalten".to_string()
                }
            }
            HitTarget::VolumeSlider => {
                format!("Lautstärke: {} %", self.snapshot.audio.volume_pct)
            }
            HitTarget::VolumeChevron => "Soundausgabe & Lautstärkemixer".to_string(),
            HitTarget::FooterSettings => "Alle Windows-Einstellungen öffnen".to_string(),
            HitTarget::BackButton => "Zurück".to_string(),
            HitTarget::SubpageFooterLink => self.page.footer_link_label().to_string(),
            HitTarget::AudioDevice(i) => self
                .snapshot
                .audio
                .devices
                .get(i)
                .map(|d| d.name.clone())
                .unwrap_or_default(),
            HitTarget::MixerMute(i) => self
                .snapshot
                .audio
                .sessions
                .get(i)
                .map(|s| {
                    if s.muted {
                        format!("{} stumm aufheben", s.name)
                    } else {
                        format!("{} stummschalten", s.name)
                    }
                })
                .unwrap_or_default(),
            HitTarget::MixerSlider(i) => self
                .snapshot
                .audio
                .sessions
                .get(i)
                .map(|s| format!("{}: {} %", s.name, s.volume_pct))
                .unwrap_or_default(),
            HitTarget::ProjectOption(i) => PROJECT_OPTIONS
                .get(i)
                .map(|(_, l, _, _)| (*l).to_string())
                .unwrap_or_default(),
            HitTarget::PowerOption(i) => POWER_OPTIONS
                .get(i)
                .map(|(l, _)| (*l).to_string())
                .unwrap_or_default(),
            HitTarget::AccessibilityItem(i) => ACCESSIBILITY_ITEMS
                .get(i)
                .map(|e| e.label.to_string())
                .unwrap_or_default(),
            HitTarget::TileChevron(_) => String::new(),
        }
    }

    /// Process a primary click at `(x, y)` and return the side effect to run (if `!dry_run`).
    pub fn handle_click(&mut self, x: i32, y: i32) -> SideEffect {
        // A pointer click hides the keyboard focus ring, like stock.
        self.focus = None;
        self.keyboard_focus_visible = false;
        let Some((target, _)) = self.hit_test(x, y) else {
            return SideEffect::None;
        };
        let layout = self.layout();
        match target {
            HitTarget::BrightnessSlider => {
                let Some(bs) = layout.brightness_slider else {
                    return SideEffect::None;
                };
                let pct = slider_pct_from_x(thumb_span(bs.track), x);
                self.brightness = BrightnessState::Available(pct);
                self.snapshot.display.brightness_pct = Some(pct);
                self.dragging = Some(DragTarget::Brightness);
                SideEffect::SetBrightness(pct)
            }
            HitTarget::VolumeSlider => {
                let pct = slider_pct_from_x(thumb_span(layout.volume_slider.track), x);
                self.dragging = Some(DragTarget::Volume);
                self.set_volume(pct)
            }
            HitTarget::MixerSlider(i) => {
                let Some(&track) = layout.mixer_track_rects.get(i) else {
                    return SideEffect::None;
                };
                let pct = slider_pct_from_x(thumb_span(track), x);
                if let Some(sess) = self.snapshot.audio.sessions.get_mut(i) {
                    sess.volume_pct = pct;
                    if pct > 0 {
                        sess.muted = false;
                    }
                    let pid = sess.pid;
                    self.dragging = Some(DragTarget::Session(i));
                    return SideEffect::SetSessionVolume { pid, pct };
                }
                SideEffect::None
            }
            other => self.activate(other),
        }
    }

    fn set_volume(&mut self, pct: u8) -> SideEffect {
        self.snapshot.audio.volume_pct = pct;
        if pct > 0 {
            self.snapshot.audio.muted = false;
            self.settings.last_volume = pct;
        }
        SideEffect::SetMasterVolume(pct)
    }

    /// Press a button-like control (pointer click, `Enter` or `Space`).
    pub fn activate(&mut self, target: HitTarget) -> SideEffect {
        match target {
            HitTarget::TileMain(id) | HitTarget::TileChevron(id) => {
                if let Some(p) = id.target_page() {
                    self.set_page(p);
                    return SideEffect::None;
                }
                match id {
                    TileId::Airplane => {
                        SideEffect::OpenSettings("ms-settings:network-airplanemode")
                    }
                    TileId::LiveCaptions => SideEffect::LaunchLiveCaptions,
                    TileId::NightLight => SideEffect::OpenSettings("ms-settings:nightlight"),
                    TileId::Center => SideEffect::OpenCenter,
                    _ => SideEffect::None,
                }
            }
            HitTarget::PagerUp => {
                self.flip_main_page(false);
                SideEffect::None
            }
            HitTarget::PagerDown => {
                self.flip_main_page(true);
                SideEffect::None
            }
            HitTarget::PagerDot(i) => {
                self.set_main_page(i);
                SideEffect::None
            }
            HitTarget::VolumeMute => {
                let next_muted = !self.snapshot.audio.muted;
                if next_muted && self.snapshot.audio.volume_pct > 0 {
                    self.settings.last_volume = self.snapshot.audio.volume_pct;
                }
                self.snapshot.audio.muted = next_muted;
                SideEffect::SetMasterMute(next_muted)
            }
            HitTarget::VolumeChevron => {
                self.set_page(Page::Audio);
                SideEffect::None
            }
            HitTarget::FooterSettings => SideEffect::OpenSettings("ms-settings:"),
            HitTarget::BackButton => {
                self.set_page(Page::Main);
                SideEffect::None
            }
            HitTarget::SubpageFooterLink => SideEffect::OpenSettings(self.page.settings_uri()),
            HitTarget::AudioDevice(i) => self.select_audio_device(i),
            HitTarget::MixerMute(i) => {
                if let Some(sess) = self.snapshot.audio.sessions.get_mut(i) {
                    sess.muted = !sess.muted;
                    let (pid, muted) = (sess.pid, sess.muted);
                    return SideEffect::SetSessionMute { pid, muted };
                }
                SideEffect::None
            }
            HitTarget::ProjectOption(i) => {
                if let Some(&(topo, _, _, _)) = PROJECT_OPTIONS.get(i) {
                    self.snapshot.display.topology = topo;
                    return SideEffect::SetDisplayTopology(topo);
                }
                SideEffect::None
            }
            HitTarget::PowerOption(i) => {
                let mode = match i {
                    0 => PowerMode::BestEfficiency,
                    1 => PowerMode::Balanced,
                    _ => PowerMode::BestPerformance,
                };
                self.snapshot.power.mode = mode.clone();
                self.snapshot.power.scheme_name = power_mode_caption(&mode).to_string();
                SideEffect::SetPowerMode(mode)
            }
            HitTarget::AccessibilityItem(i) => ACCESSIBILITY_ITEMS
                .get(i)
                .map_or(SideEffect::None, |item| SideEffect::OpenSettings(item.uri)),
            HitTarget::BrightnessSlider | HitTarget::VolumeSlider | HitTarget::MixerSlider(_) => {
                SideEffect::None
            }
        }
    }

    /// Make endpoint `i` the default output. Updates the list in place (order stays stable).
    fn select_audio_device(&mut self, i: usize) -> SideEffect {
        let Some(dev) = self.snapshot.audio.devices.get(i) else {
            return SideEffect::None;
        };
        if dev.is_default {
            return SideEffect::None;
        }
        let (id, name) = (dev.id.clone(), dev.name.clone());
        for (n, d) in self.snapshot.audio.devices.iter_mut().enumerate() {
            d.is_default = n == i;
        }
        self.snapshot.audio.default_device_name = name;
        SideEffect::SetDefaultAudio(id)
    }

    /// Keyboard focus order of the current view.
    pub fn focus_order(&self) -> Vec<HitTarget> {
        let layout = self.layout();
        let mut order = Vec::new();
        match self.page {
            Page::Main => {
                for t in &layout.tiles {
                    order.push(HitTarget::TileMain(t.id));
                    if t.chevron_zone.is_some() {
                        order.push(HitTarget::TileChevron(t.id));
                    }
                }
                if layout.pager_up.is_some() {
                    order.push(HitTarget::PagerUp);
                }
                if layout.pager_down.is_some() {
                    order.push(HitTarget::PagerDown);
                }
                if layout.brightness_slider.is_some()
                    && matches!(self.brightness, BrightnessState::Available(_))
                {
                    order.push(HitTarget::BrightnessSlider);
                }
                order.extend([
                    HitTarget::VolumeMute,
                    HitTarget::VolumeSlider,
                    HitTarget::VolumeChevron,
                    HitTarget::FooterSettings,
                ]);
            }
            sub => {
                order.push(HitTarget::BackButton);
                match sub {
                    Page::Audio => {
                        order.extend(
                            (0..layout.audio_device_rects.len()).map(HitTarget::AudioDevice),
                        );
                        for i in 0..layout.mixer_row_rects.len() {
                            order.push(HitTarget::MixerMute(i));
                            order.push(HitTarget::MixerSlider(i));
                        }
                    }
                    Page::Project => {
                        order.extend((0..layout.project_rects.len()).map(HitTarget::ProjectOption))
                    }
                    Page::Power => {
                        order.extend((0..layout.power_rects.len()).map(HitTarget::PowerOption));
                    }
                    Page::Accessibility => order.extend(
                        (0..layout.accessibility_rects.len()).map(HitTarget::AccessibilityItem),
                    ),
                    Page::Network | Page::Bluetooth | Page::Main => {}
                }
                order.push(HitTarget::SubpageFooterLink);
            }
        }
        order
    }

    /// Rectangle of a control of the current view, for the focus ring.
    pub fn target_rect(&self, target: HitTarget) -> Option<DirtyRect> {
        let layout = self.layout();
        let tile = |id| layout.tiles.iter().find(|t| t.id == id);
        match target {
            HitTarget::TileMain(id) => tile(id).map(|t| t.main_zone),
            HitTarget::TileChevron(id) => tile(id).and_then(|t| t.chevron_zone),
            HitTarget::PagerUp => layout.pager_up,
            HitTarget::PagerDown => layout.pager_down,
            HitTarget::PagerDot(i) => layout.pager_dots.get(usize::from(i)).copied(),
            HitTarget::BrightnessSlider => {
                layout.brightness_slider.map(|b| expand_slider_hit(b.track))
            }
            HitTarget::VolumeMute => Some(layout.volume_slider.icon_btn),
            HitTarget::VolumeSlider => Some(expand_slider_hit(layout.volume_slider.track)),
            HitTarget::VolumeChevron => layout.volume_slider.chevron_btn,
            HitTarget::FooterSettings => Some(layout.footer_settings),
            HitTarget::BackButton => Some(layout.back_btn),
            HitTarget::SubpageFooterLink => Some(layout.sub_footer_link),
            HitTarget::AudioDevice(i) => layout.audio_device_rects.get(i).copied(),
            HitTarget::MixerMute(i) => layout.mixer_mute_rects.get(i).copied(),
            HitTarget::MixerSlider(i) => layout
                .mixer_track_rects
                .get(i)
                .map(|&t| expand_slider_hit(t)),
            HitTarget::ProjectOption(i) => layout.project_rects.get(i).copied(),
            HitTarget::PowerOption(i) => layout.power_rects.get(i).copied(),
            HitTarget::AccessibilityItem(i) => layout.accessibility_rects.get(i).copied(),
        }
    }

    fn move_focus(&mut self, step: isize) {
        let order = self.focus_order();
        if order.is_empty() {
            return;
        }
        let len = order.len() as isize;
        let next = match self.focus.and_then(|f| order.iter().position(|&t| t == f)) {
            Some(i) => (i as isize + step).rem_euclid(len),
            None => 0,
        };
        self.focus = Some(order[next as usize]);
    }

    /// Arrow keys change a focused slider by 2 percent, like the stock sliders.
    fn nudge_slider(&mut self, up: bool) -> Option<SideEffect> {
        let step = |v: u8| {
            if up {
                v.saturating_add(2).min(100)
            } else {
                v.saturating_sub(2)
            }
        };
        match self.focus? {
            HitTarget::VolumeSlider => {
                let pct = step(self.snapshot.audio.volume_pct);
                Some(self.set_volume(pct))
            }
            HitTarget::BrightnessSlider => {
                let BrightnessState::Available(cur) = self.brightness else {
                    return Some(SideEffect::None);
                };
                let pct = step(cur);
                self.brightness = BrightnessState::Available(pct);
                self.snapshot.display.brightness_pct = Some(pct);
                Some(SideEffect::SetBrightness(pct))
            }
            HitTarget::MixerSlider(i) => {
                let sess = self.snapshot.audio.sessions.get_mut(i)?;
                sess.volume_pct = step(sess.volume_pct);
                Some(SideEffect::SetSessionVolume {
                    pid: sess.pid,
                    pct: sess.volume_pct,
                })
            }
            _ => None,
        }
    }

    /// Keyboard handling apart from `Escape`. Returns `None` for keys it does not use.
    pub fn handle_key(&mut self, vk: u16, shift: bool) -> Option<SideEffect> {
        match vk {
            key::TAB => {
                self.keyboard_focus_visible = true;
                self.move_focus(if shift { -1 } else { 1 });
            }
            key::PAGE_UP | key::PAGE_DOWN if self.page == Page::Main => {
                self.flip_main_page(vk == key::PAGE_DOWN);
            }
            key::LEFT | key::RIGHT => {
                self.keyboard_focus_visible = true;
                if let Some(fx) = self.nudge_slider(vk == key::RIGHT) {
                    return Some(fx);
                }
                self.move_focus(if vk == key::RIGHT { 1 } else { -1 });
            }
            key::UP | key::DOWN => {
                self.keyboard_focus_visible = true;
                self.move_focus(if vk == key::DOWN { 1 } else { -1 });
            }
            key::ENTER | key::SPACE => {
                let target = self.focus?;
                self.keyboard_focus_visible = true;
                let before = (self.page, self.main_page);
                let fx = self.activate(target);
                if before != (self.page, self.main_page) {
                    self.focus = self.focus_order().first().copied();
                }
                return Some(fx);
            }
            _ => return None,
        }
        self.scroll_to_focus();
        Some(SideEffect::None)
    }

    /// Keep the focused list row inside the scrolling body of a subpage.
    fn scroll_to_focus(&mut self) {
        let Some(focus) = self.focus else {
            return;
        };
        if self.page == Page::Main
            || matches!(focus, HitTarget::BackButton | HitTarget::SubpageFooterLink)
        {
            return;
        }
        let body = self.layout().sub_body;
        let Some(r) = self.target_rect(focus) else {
            return;
        };
        if r.1 < body.1 {
            self.scroll_by(r.1 - body.1 - 8);
        } else if r.3 > body.3 {
            self.scroll_by(r.3 - body.3 + 8);
        }
    }

    /// Update the active dragged slider to pointer coordinate `x`.
    pub fn handle_drag(&mut self, x: i32) -> SideEffect {
        let Some(drag) = self.dragging else {
            return SideEffect::None;
        };
        let layout = self.layout();
        match drag {
            DragTarget::Brightness => {
                let Some(bs) = layout.brightness_slider else {
                    return SideEffect::None;
                };
                let pct = slider_pct_from_x(thumb_span(bs.track), x);
                if self.brightness == BrightnessState::Available(pct) {
                    return SideEffect::None;
                }
                self.brightness = BrightnessState::Available(pct);
                self.snapshot.display.brightness_pct = Some(pct);
                SideEffect::SetBrightness(pct)
            }
            DragTarget::Volume => {
                let pct = slider_pct_from_x(thumb_span(layout.volume_slider.track), x);
                if self.snapshot.audio.volume_pct == pct && (!self.snapshot.audio.muted || pct == 0)
                {
                    return SideEffect::None;
                }
                self.set_volume(pct)
            }
            DragTarget::Session(i) => {
                let Some(&track) = layout.mixer_track_rects.get(i) else {
                    return SideEffect::None;
                };
                let pct = slider_pct_from_x(thumb_span(track), x);
                if let Some(sess) = self.snapshot.audio.sessions.get_mut(i) {
                    if sess.volume_pct == pct && (!sess.muted || pct == 0) {
                        return SideEffect::None;
                    }
                    sess.volume_pct = pct;
                    if pct > 0 {
                        sess.muted = false;
                    }
                    let pid = sess.pid;
                    return SideEffect::SetSessionVolume { pid, pct };
                }
                SideEffect::None
            }
        }
    }

    pub fn end_drag(&mut self) {
        self.dragging = None;
    }

    /// Produce UIA node entries `(id, name, rect, toggled_or_selected)` for the current view.
    pub fn uia_nodes(&self) -> Vec<(i32, String, DirtyRect, Option<bool>)> {
        let layout = self.layout();
        let mut nodes = Vec::new();
        match self.page {
            Page::Main => {
                for target in self.focus_order() {
                    let Some(rect) = self.target_rect(target) else {
                        continue;
                    };
                    let (name, selected) = match target {
                        HitTarget::TileMain(id) => (
                            tile_caption(id, &self.snapshot),
                            Some(tile_active(id, &self.snapshot)),
                        ),
                        HitTarget::TileChevron(id) => {
                            (format!("{} öffnen", tile_caption(id, &self.snapshot)), None)
                        }
                        HitTarget::VolumeMute => {
                            (self.tooltip_for(target), Some(self.snapshot.audio.muted))
                        }
                        _ => (self.tooltip_for(target), None),
                    };
                    nodes.push((target.uia_id(), name, rect, selected));
                }
            }
            sub => {
                nodes.push((
                    HitTarget::BackButton.uia_id(),
                    "Zurück".to_string(),
                    layout.back_btn,
                    None,
                ));
                match sub {
                    Page::Audio => {
                        for (i, (&r, d)) in layout
                            .audio_device_rects
                            .iter()
                            .zip(&self.snapshot.audio.devices)
                            .enumerate()
                        {
                            nodes.push((
                                HitTarget::AudioDevice(i).uia_id(),
                                d.name.clone(),
                                r,
                                Some(d.is_default),
                            ));
                        }
                        for (i, (&tr, s)) in layout
                            .mixer_track_rects
                            .iter()
                            .zip(&self.snapshot.audio.sessions)
                            .enumerate()
                        {
                            nodes.push((
                                HitTarget::MixerSlider(i).uia_id(),
                                format!("{}: {} %", s.name, s.volume_pct),
                                expand_slider_hit(tr),
                                None,
                            ));
                        }
                    }
                    Page::Project => {
                        for (i, &r) in layout.project_rects.iter().enumerate() {
                            let (topo, label, _, _) = PROJECT_OPTIONS[i];
                            nodes.push((
                                HitTarget::ProjectOption(i).uia_id(),
                                label.to_string(),
                                r,
                                Some(self.snapshot.display.topology == topo),
                            ));
                        }
                    }
                    Page::Power => {
                        for (i, &r) in layout.power_rects.iter().enumerate() {
                            let selected = matches!(
                                (&self.snapshot.power.mode, i),
                                (PowerMode::BestEfficiency, 0)
                                    | (PowerMode::Balanced, 1)
                                    | (PowerMode::BestPerformance, 2)
                            );
                            nodes.push((
                                HitTarget::PowerOption(i).uia_id(),
                                POWER_OPTIONS[i].0.to_string(),
                                r,
                                Some(selected),
                            ));
                        }
                    }
                    Page::Accessibility => {
                        for (i, &r) in layout.accessibility_rects.iter().enumerate() {
                            nodes.push((
                                HitTarget::AccessibilityItem(i).uia_id(),
                                ACCESSIBILITY_ITEMS[i].label.to_string(),
                                r,
                                None,
                            ));
                        }
                    }
                    Page::Network | Page::Bluetooth | Page::Main => {}
                }
                nodes.push((
                    HitTarget::SubpageFooterLink.uia_id(),
                    self.page.footer_link_label().to_string(),
                    layout.sub_footer_link,
                    None,
                ));
            }
        }
        nodes
    }
}

/// Virtual key codes used by [`QsState::handle_key`] (kept here so host tests can run them).
pub mod key {
    pub const TAB: u16 = 0x09;
    pub const ENTER: u16 = 0x0D;
    pub const SPACE: u16 = 0x20;
    pub const PAGE_UP: u16 = 0x21;
    pub const PAGE_DOWN: u16 = 0x22;
    pub const LEFT: u16 = 0x25;
    pub const UP: u16 = 0x26;
    pub const RIGHT: u16 = 0x27;
    pub const DOWN: u16 = 0x28;
}

/// Where the flyout goes: 12 px from the right edge of the work area, and 12 px above its bottom.
/// When the work area reaches the monitor bottom (taskbar not reserving space), stock still sits
/// 12 px above the 48 px taskbar, so the bottom gap is 60 px.
pub fn flyout_rect(work_area: (i32, i32, i32, i32), monitor_bottom: i32) -> (i32, i32, i32, i32) {
    let (left, top, right, bottom) = work_area;
    let gap = if bottom >= monitor_bottom {
        QsTheme::FLYOUT_MARGIN_FULL_WORKAREA
    } else {
        QsTheme::FLYOUT_MARGIN
    };
    let x = (right - QsTheme::FLYOUT_MARGIN - QsTheme::FLYOUT_W).max(left);
    let y = (bottom - gap - QsTheme::FLYOUT_H).max(top);
    (x, y, x + QsTheme::FLYOUT_W, y + QsTheme::FLYOUT_H)
}

/// Pure rectangle containment check (`right`/`bottom` exclusive).
#[inline]
pub fn rect_contains(r: DirtyRect, x: i32, y: i32) -> bool {
    x >= r.0 && x < r.2 && y >= r.1 && y < r.3
}

/// Expand a thin `4 px` track into a comfortable `28 px` tall pointer hit box.
#[inline]
pub fn expand_slider_hit(track: DirtyRect) -> DirtyRect {
    let mid_y = (track.1 + track.3) / 2;
    (track.0 - 8, mid_y - 14, track.2 + 8, mid_y + 14)
}

/// Convert pointer X inside `track` into a clamped percentage `0..=100`.
pub fn slider_pct_from_x(track: DirtyRect, x: i32) -> u8 {
    let span = (track.2 - track.0).max(1);
    let clamped = (x - track.0).clamp(0, span);
    ((clamped as f32 / span as f32) * 100.0).round() as u8
}

/// The range the thumb center travels: the thumb never leaves the visible track.
pub fn thumb_span(track: DirtyRect) -> DirtyRect {
    (
        track.0 + QsTheme::SLIDER_THUMB_INSET,
        track.1,
        track.2 - QsTheme::SLIDER_THUMB_INSET,
        track.3,
    )
}

/// Compute the pixel X center of the slider thumb for `pct`.
pub fn slider_thumb_x(track: DirtyRect, pct: u8) -> i32 {
    let span = thumb_span(track);
    let width = (span.2 - span.0).max(0);
    span.0 + ((f32::from(pct.min(100)) / 100.0) * width as f32).round() as i32
}

/// Whether a quick-action tile renders in its active `#4cc2ff` accent state.
pub fn tile_active(id: TileId, snap: &QuickSettingsSnapshot) -> bool {
    match id {
        TileId::Network => snap.network.connected && !snap.network.airplane_mode,
        TileId::Bluetooth => snap.bluetooth.radio_on,
        TileId::Airplane => snap.network.airplane_mode,
        TileId::NightLight => snap.display.night_light_on,
        TileId::Power => matches!(
            snap.power.mode,
            PowerMode::BestPerformance | PowerMode::BestEfficiency
        ),
        TileId::Accessibility | TileId::LiveCaptions | TileId::Center => false,
        TileId::Project => {
            snap.display.monitor_count > 1
                || matches!(
                    snap.display.topology,
                    DisplayTopology::Extend
                        | DisplayTopology::Duplicate
                        | DisplayTopology::SecondScreenOnly
                )
        }
    }
}

/// Segoe Fluent Icons glyph for a tile.
pub fn tile_glyph(id: TileId, snap: &QuickSettingsSnapshot) -> &'static str {
    match id {
        TileId::Network => match snap.network.primary_kind {
            NetKind::Ethernet if snap.network.connected => "\u{E839}",
            NetKind::Other if snap.network.connected => "\u{E774}",
            _ => "\u{E701}",
        },
        TileId::Bluetooth => "\u{E702}",
        TileId::Airplane => "\u{E709}",
        TileId::Accessibility => "\u{E776}",
        TileId::LiveCaptions => "\u{ED1E}",
        TileId::NightLight => "\u{F08C}",
        TileId::Power => "\u{E945}",
        TileId::Project => "\u{E7F4}",
        TileId::Center => "\u{E90F}",
    }
}

/// Concise German caption of a tile (tooltips and UI Automation).
pub fn tile_caption(id: TileId, snap: &QuickSettingsSnapshot) -> String {
    match id {
        TileId::Network => {
            if snap.network.connected && !snap.network.airplane_mode {
                shorten_label(&snap.network.primary_label, 15)
            } else {
                "WLAN".to_string()
            }
        }
        TileId::Bluetooth => match snap.bluetooth.devices.iter().find(|d| d.connected) {
            Some(dev) if snap.bluetooth.radio_on => shorten_label(&dev.name, 14),
            _ => "Bluetooth".to_string(),
        },
        TileId::Airplane => "Flugzeugmodus".to_string(),
        TileId::Accessibility => "Barrierefreiheit".to_string(),
        TileId::LiveCaptions => "Liveuntertitel".to_string(),
        TileId::NightLight => "Nachtmodus".to_string(),
        TileId::Power => power_mode_caption(&snap.power.mode).to_string(),
        TileId::Project => topology_caption(snap.display.topology).to_string(),
        TileId::Center => "Reforge Center".to_string(),
    }
}

/// The caption as drawn under the pill. Stock breaks `Flugzeugmodus` into two lines.
pub fn tile_caption_lines(id: TileId, snap: &QuickSettingsSnapshot) -> Vec<String> {
    match id {
        TileId::Airplane => vec!["Flugzeug-".to_string(), "modus".to_string()],
        _ => vec![tile_caption(id, snap)],
    }
}

pub fn power_mode_caption(mode: &PowerMode) -> &'static str {
    match mode {
        PowerMode::BestEfficiency => "Energiesparen",
        PowerMode::Balanced => "Ausbalanciert",
        PowerMode::BestPerformance => "Höchstleistung",
        PowerMode::Custom(_) => "Benutzerdef.",
    }
}

pub fn topology_caption(topo: DisplayTopology) -> &'static str {
    match topo {
        DisplayTopology::PcScreenOnly => "Nur PC",
        DisplayTopology::Duplicate => "Duplizieren",
        DisplayTopology::Extend => "Erweitern",
        DisplayTopology::SecondScreenOnly => "Zweiter",
        DisplayTopology::Unknown => "Projizieren",
    }
}

/// Shorten a Windows audio endpoint name (e.g. `"IEMs (USB Audio)"` -> `"IEMs"`).
pub fn shorten_device_name(name: &str, max_chars: usize) -> String {
    let base = name.split(" (").next().unwrap_or(name).trim();
    let chosen = if base.is_empty() { name.trim() } else { base };
    shorten_label(chosen, max_chars)
}

/// Truncate `text` cleanly with an ellipsis if it exceeds `max_chars`.
pub fn shorten_label(text: &str, max_chars: usize) -> String {
    let t = text.trim();
    if t.chars().count() <= max_chars {
        return t.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let prefix: String = t.chars().take(keep).collect();
    format!("{prefix}\u{2026}")
}

/// Left side of the footer: the battery, only on machines that have one (stock leaves it empty).
pub fn footer_battery(snap: &QuickSettingsSnapshot) -> Option<(&'static str, String)> {
    if !snap.power.has_battery {
        return None;
    }
    let pct = snap.power.battery_pct?;
    let glyph = if snap.power.on_ac {
        "\u{E83E}"
    } else {
        "\u{E83F}"
    };
    Some((glyph, format!("{pct} %")))
}

/// Compute all rectangles for `page` (and tile page `main_page`) at `scroll_y`.
pub fn compute_layout(
    page: Page,
    main_page: u8,
    snap: &QuickSettingsSnapshot,
    scroll_y: i32,
) -> QsLayout {
    let tiles = TileId::page_tiles(main_page)
        .iter()
        .map(|&id| {
            let (col, row) = id.grid_pos();
            let x = QsTheme::PAD_X + col * (QsTheme::TILE_W + QsTheme::TILE_GAP_X);
            let y = if row == 0 {
                QsTheme::TILE_ROW0_Y
            } else {
                QsTheme::TILE_ROW1_Y
            };
            let pill = (x, y, x + QsTheme::TILE_W, y + QsTheme::TILE_PILL_H);
            let (main_zone, chevron_zone) = if id.is_split() {
                let split_x = pill.2 - QsTheme::TILE_CHEVRON_W;
                (
                    (pill.0, pill.1, split_x, pill.3),
                    Some((split_x, pill.1, pill.2, pill.3)),
                )
            } else {
                (pill, None)
            };
            let caption = (
                x - 6,
                pill.3 + 8,
                x + QsTheme::TILE_W + 6,
                pill.3 + 8 + QsTheme::CAPTION_LINE_H * 2,
            );
            TileRect {
                id,
                pill,
                main_zone,
                chevron_zone,
                caption,
            }
        })
        .collect();

    let make_slider = |cy: i32, has_chevron: bool| SliderRect {
        icon_btn: (17, cy - 16, 49, cy + 16),
        track: (
            QsTheme::SLIDER_X0,
            cy - QsTheme::SLIDER_TRACK_H / 2,
            QsTheme::SLIDER_X1,
            cy + QsTheme::SLIDER_TRACK_H / 2,
        ),
        chevron_btn: has_chevron.then_some((305, cy - 16, 343, cy + 16)),
    };
    let brightness_slider =
        (main_page > 0).then(|| make_slider(QsTheme::BRIGHTNESS_CENTER_Y, false));
    let volume_slider = make_slider(QsTheme::VOLUME_CENTER_Y, true);

    let pager = |y0: i32, y1: i32| (QsTheme::PAGER_CX - 9, y0, QsTheme::PAGER_CX + 10, y1);
    let pager_up = (main_page > 0).then(|| pager(79, 95));
    let pager_dots = [pager(95, 108), pager(108, 120)];
    let pager_down = (main_page + 1 < MAIN_PAGES).then(|| pager(120, 137));

    let footer_rect = (
        0,
        QsTheme::FOOTER_DIVIDER_Y,
        QsTheme::FLYOUT_W,
        QsTheme::FLYOUT_H,
    );
    let footer_settings = (313, 294, 345, 326);

    let back_btn = (12, 8, 44, 40);
    let sub_body = (
        0,
        QsTheme::SUB_HEADER_H + 1,
        QsTheme::FLYOUT_W,
        QsTheme::FLYOUT_H - QsTheme::SUB_FOOTER_LINK_H - 1,
    );
    let sub_footer_link = (
        0,
        QsTheme::FLYOUT_H - QsTheme::SUB_FOOTER_LINK_H,
        QsTheme::FLYOUT_W,
        QsTheme::FLYOUT_H,
    );
    let view_h = (sub_body.3 - sub_body.1).max(1);

    let mut audio_device_rects = Vec::new();
    let mut mixer_header_y = 0;
    let mut mixer_mute_rects = Vec::new();
    let mut mixer_track_rects = Vec::new();
    let mut mixer_row_rects = Vec::new();
    let mut project_rects = Vec::new();
    let mut power_rects = Vec::new();
    let mut accessibility_rects = Vec::new();

    let mut cy = sub_body.1 + 8;
    match page {
        Page::Audio => {
            for _ in &snap.audio.devices {
                let r = (
                    12,
                    cy - scroll_y,
                    QsTheme::FLYOUT_W - 12,
                    cy + 40 - scroll_y,
                );
                audio_device_rects.push(r);
                cy += 42;
            }
            if snap.audio.devices.is_empty() {
                cy += 36;
            }
            cy += 8;
            mixer_header_y = cy - scroll_y;
            cy += 26;
            for _ in &snap.audio.sessions {
                let ry = cy - scroll_y;
                let row = (12, ry, QsTheme::FLYOUT_W - 12, ry + 54);
                let mute = (20, ry + 22, 48, ry + 48);
                let track = (54, ry + 33, QsTheme::FLYOUT_W - 60, ry + 37);
                mixer_row_rects.push(row);
                mixer_mute_rects.push(mute);
                mixer_track_rects.push(track);
                cy += 58;
            }
            if snap.audio.sessions.is_empty() {
                cy += 36;
            }
        }
        Page::Project => {
            for _ in PROJECT_OPTIONS {
                let r = (
                    12,
                    cy - scroll_y,
                    QsTheme::FLYOUT_W - 12,
                    cy + 52 - scroll_y,
                );
                project_rects.push(r);
                cy += 57;
            }
        }
        Page::Power => {
            for _ in POWER_OPTIONS {
                let r = (
                    12,
                    cy - scroll_y,
                    QsTheme::FLYOUT_W - 12,
                    cy + 62 - scroll_y,
                );
                power_rects.push(r);
                cy += 68;
            }
        }
        Page::Accessibility => {
            for _ in ACCESSIBILITY_ITEMS {
                let r = (
                    12,
                    cy - scroll_y,
                    QsTheme::FLYOUT_W - 12,
                    cy + 52 - scroll_y,
                );
                accessibility_rects.push(r);
                cy += 57;
            }
        }
        Page::Network => {
            cy += (snap.network.adapters.len().max(1) as i32) * 58;
        }
        Page::Bluetooth => {
            cy += 38 + (snap.bluetooth.devices.len().max(1) as i32) * 50;
        }
        Page::Main => {}
    }

    let content_height = (cy - sub_body.1 + 8).max(0);
    let max_scroll = (content_height - view_h).max(0);

    QsLayout {
        page,
        tiles,
        pager_up,
        pager_down,
        pager_dots,
        brightness_slider,
        volume_slider,
        footer_rect,
        footer_settings,
        back_btn,
        sub_body,
        sub_footer_link,
        audio_device_rects,
        mixer_header_y,
        mixer_mute_rects,
        mixer_track_rects,
        mixer_row_rects,
        project_rects,
        power_rects,
        accessibility_rects,
        content_height,
        max_scroll,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reforge_win::quick_settings::{
        AudioDevice, AudioSession, AudioSnapshot, BluetoothDeviceInfo, BluetoothSnapshot,
        DisplaySnapshot, NetAdapterInfo, NetworkSnapshot, PowerSnapshot,
    };

    fn sample_snapshot() -> QuickSettingsSnapshot {
        QuickSettingsSnapshot {
            audio: AudioSnapshot {
                volume_pct: 64,
                muted: false,
                default_device_name: "IEMs (USB Audio)".to_string(),
                devices: vec![
                    AudioDevice {
                        id: "1".to_string(),
                        name: "IEMs (USB Audio)".to_string(),
                        is_default: true,
                    },
                    AudioDevice {
                        id: "2".to_string(),
                        name: "LG ULTRAGEAR (NVIDIA High Definition Audio)".to_string(),
                        is_default: false,
                    },
                ],
                sessions: vec![AudioSession {
                    pid: 4242,
                    name: "Spotify".to_string(),
                    volume_pct: 80,
                    muted: false,
                    is_system: false,
                }],
                available: true,
            },
            network: NetworkSnapshot {
                connected: true,
                primary_label: "Ethernet 2".to_string(),
                primary_kind: NetKind::Ethernet,
                airplane_mode: false,
                adapters: vec![NetAdapterInfo {
                    name: "Ethernet 2".to_string(),
                    description: "Realtek 2.5GbE".to_string(),
                    kind: NetKind::Ethernet,
                    connected: true,
                    link_mbps: 1000,
                    ipv4: "192.0.2.10".to_string(),
                }],
            },
            bluetooth: BluetoothSnapshot {
                radio_present: true,
                radio_on: true,
                devices: vec![BluetoothDeviceInfo {
                    name: "Echo Dot-KNM".to_string(),
                    connected: true,
                    remembered: true,
                }],
            },
            power: PowerSnapshot {
                has_battery: false,
                battery_pct: None,
                on_ac: true,
                energy_saver: false,
                mode: PowerMode::BestPerformance,
                scheme_name: "Höchstleistung".to_string(),
            },
            display: DisplaySnapshot {
                monitor_count: 2,
                topology: DisplayTopology::Extend,
                brightness_pct: Some(70),
                night_light_on: false,
            },
            work_area: (0, 0, 1920, 1032),
        }
    }

    fn state() -> QsState {
        QsState::new(sample_snapshot(), QsSettings::default(), true)
    }

    fn center(r: DirtyRect) -> (i32, i32) {
        ((r.0 + r.2) / 2, (r.1 + r.3) / 2)
    }

    fn click(state: &mut QsState, r: DirtyRect) -> SideEffect {
        let (x, y) = center(r);
        state.handle_click(x, y)
    }

    fn tile(state: &QsState, id: TileId) -> TileRect {
        *state
            .layout()
            .tiles
            .iter()
            .find(|t| t.id == id)
            .expect("tile on this page")
    }

    #[test]
    fn page_one_matches_stock_tile_order_and_geometry() {
        let layout = state().layout();
        let ids: Vec<TileId> = layout.tiles.iter().map(|t| t.id).collect();
        assert_eq!(ids, TileId::PAGE1);
        assert_eq!(layout.tiles[0].pill, (24, 23, 120, 71));
        assert_eq!(layout.tiles[1].pill, (132, 23, 228, 71));
        assert_eq!(layout.tiles[2].pill, (240, 23, 336, 71));
        assert_eq!(layout.tiles[5].pill, (240, 119, 336, 167));
        assert!(layout.brightness_slider.is_none());
        assert!(layout.tiles[3].chevron_zone.is_none());
    }

    #[test]
    fn tile_states_captions_and_glyphs() {
        let snap = sample_snapshot();
        assert!(tile_active(TileId::Network, &snap));
        assert!(tile_active(TileId::Bluetooth, &snap));
        assert!(!tile_active(TileId::Airplane, &snap));
        assert!(!tile_active(TileId::NightLight, &snap));
        assert!(!tile_active(TileId::LiveCaptions, &snap));
        assert!(tile_active(TileId::Power, &snap));
        assert!(tile_active(TileId::Project, &snap));
        assert_eq!(tile_caption(TileId::Network, &snap), "Ethernet 2");
        assert_eq!(tile_caption(TileId::Bluetooth, &snap), "Echo Dot-KNM");
        assert_eq!(
            tile_caption_lines(TileId::Airplane, &snap),
            ["Flugzeug-", "modus"]
        );
        assert_eq!(tile_glyph(TileId::NightLight, &snap), "\u{F08C}");
    }

    #[test]
    fn pager_switches_pages_by_click_dots_wheel_and_keys() {
        let mut state = state();
        let down = state.layout().pager_down.expect("next page button");
        assert!(state.layout().pager_up.is_none());
        assert_eq!(click(&mut state, down), SideEffect::None);
        assert_eq!(state.main_page, 1);
        let layout = state.layout();
        let ids: Vec<TileId> = layout.tiles.iter().map(|t| t.id).collect();
        assert_eq!(ids, TileId::PAGE2);
        assert!(layout.brightness_slider.is_some());
        assert!(layout.pager_down.is_none());
        let up = layout.pager_up.expect("previous page button");
        click(&mut state, up);
        assert_eq!(state.main_page, 0);
        let dot = state.layout().pager_dots[1];
        click(&mut state, dot);
        assert_eq!(state.main_page, 1);
        assert!(!state.flip_main_page(true));
        assert!(state.flip_main_page(false));
        assert!(!state.flip_main_page(false));
        state.handle_key(key::PAGE_DOWN, false);
        assert_eq!(state.main_page, 1);
        state.handle_key(key::PAGE_UP, false);
        assert_eq!(state.main_page, 0);
    }

    #[test]
    fn keyboard_focus_moves_activates_and_hides_on_click() {
        let mut state = state();
        assert_eq!(state.focus, Some(HitTarget::TileMain(TileId::Network)));
        assert!(!state.keyboard_focus_visible);
        state.handle_key(key::TAB, false);
        assert!(state.keyboard_focus_visible);
        assert_eq!(state.focus, Some(HitTarget::TileChevron(TileId::Network)));
        assert_eq!(state.handle_key(key::ENTER, false), Some(SideEffect::None));
        assert_eq!(state.page, Page::Network);
        assert!(!state.keyboard_focus_visible);
        assert_eq!(state.focus, Some(HitTarget::BackButton));
        state.handle_key(key::SPACE, false);
        assert_eq!(state.page, Page::Main);
        assert!(!state.keyboard_focus_visible);
        state.focus = Some(HitTarget::VolumeSlider);
        assert_eq!(
            state.handle_key(key::RIGHT, false),
            Some(SideEffect::SetMasterVolume(66))
        );
        assert!(state.keyboard_focus_visible);
        assert_eq!(state.handle_key(0x41, false), None);
        state.handle_click(2, 2);
        assert_eq!(state.focus, None);
        assert!(!state.keyboard_focus_visible);
        state.reset_view();
        assert_eq!(state.focus, Some(HitTarget::TileMain(TileId::Network)));
        assert!(!state.keyboard_focus_visible);
    }

    #[test]
    fn keyboard_focus_visible_transitions() {
        let mut state = state();
        // Default false on open.
        assert!(!state.keyboard_focus_visible);
        assert!(!state.handle_pointer_move());

        // Arrow key reveals focus ring.
        state.handle_key(key::DOWN, false);
        assert!(state.keyboard_focus_visible);

        // Mouse move clears it to false.
        assert!(state.handle_pointer_move());
        assert!(!state.keyboard_focus_visible);
        assert!(!state.handle_pointer_move());

        // Keyboard arrow reveals again, then click clears.
        state.handle_key(key::LEFT, false);
        assert!(state.keyboard_focus_visible);
        state.handle_click(2, 2);
        assert!(!state.keyboard_focus_visible);

        // Keyboard Tab reveals, then main page switch resets to false.
        state.handle_key(key::TAB, false);
        assert!(state.keyboard_focus_visible);
        assert!(state.set_main_page(1));
        assert!(!state.keyboard_focus_visible);

        // Keyboard arrow reveals, then subpage switch resets to false.
        state.handle_key(key::RIGHT, false);
        assert!(state.keyboard_focus_visible);
        state.set_page(Page::Audio);
        assert!(!state.keyboard_focus_visible);

        // Keyboard Tab reveals, then re-open (reset_view) resets to false.
        state.handle_key(key::TAB, false);
        assert!(state.keyboard_focus_visible);
        state.reset_view();
        assert!(!state.keyboard_focus_visible);
    }

    #[test]
    fn slider_thumb_stays_inside_the_track() {
        let track = state().layout().volume_slider.track;
        assert_eq!(track, (57, 249, 301, 253));
        // Stock reference at 100 percent: thumb center x = 292.
        assert_eq!(slider_thumb_x(track, 100), 292);
        assert_eq!(slider_thumb_x(track, 0), 66);
        let span = thumb_span(track);
        assert_eq!(slider_pct_from_x(span, 0), 0);
        assert_eq!(slider_pct_from_x(span, 179), 50);
        assert_eq!(slider_pct_from_x(span, 500), 100);
    }

    #[test]
    fn flyout_anchor_uses_stock_margins() {
        // Work area reaching the monitor bottom: 60 px gap (12 px above a 48 px taskbar).
        assert_eq!(
            flyout_rect((0, 0, 2560, 1440), 1440),
            (2188, 1045, 2548, 1380)
        );
        // Work area ending above the taskbar: 12 px gap.
        assert_eq!(
            flyout_rect((0, 0, 2560, 1392), 1440),
            (2188, 1045, 2548, 1380)
        );
        assert_eq!(flyout_rect((0, 0, 300, 200), 200), (0, 0, 360, 335));
    }

    #[test]
    fn shorten_device_name_strips_driver_suffix() {
        assert_eq!(shorten_device_name("IEMs (USB Audio)", 20), "IEMs");
        assert_eq!(
            shorten_device_name("LG ULTRAGEAR (NVIDIA High Definition Audio)", 20),
            "LG ULTRAGEAR"
        );
        assert_eq!(
            shorten_label("Sehr langer Bluetooth-Gerätename", 14),
            "Sehr langer B\u{2026}"
        );
    }

    #[test]
    fn footer_shows_only_a_real_battery() {
        let mut snap = sample_snapshot();
        assert_eq!(footer_battery(&snap), None);
        snap.power.has_battery = true;
        snap.power.battery_pct = Some(83);
        assert_eq!(footer_battery(&snap).map(|f| f.1), Some("83 %".to_string()));
    }

    #[test]
    fn split_tile_hit_testing_distinguishes_main_and_chevron() {
        let state = state();
        let net = tile(&state, TileId::Network);
        let cz = net.chevron_zone.expect("Network tile must be split");
        let hit = |r: DirtyRect| {
            let (x, y) = center(r);
            state.hit_test(x, y).map(|h| h.0)
        };
        assert_eq!(
            hit(net.main_zone),
            Some(HitTarget::TileMain(TileId::Network))
        );
        assert_eq!(hit(cz), Some(HitTarget::TileChevron(TileId::Network)));
    }

    #[test]
    fn settings_tiles_request_side_effects_without_page_switch() {
        let mut state = state();
        for (id, fx) in [
            (
                TileId::Airplane,
                SideEffect::OpenSettings("ms-settings:network-airplanemode"),
            ),
            (TileId::LiveCaptions, SideEffect::LaunchLiveCaptions),
            (
                TileId::NightLight,
                SideEffect::OpenSettings("ms-settings:nightlight"),
            ),
        ] {
            let r = tile(&state, id).pill;
            assert_eq!(click(&mut state, r), fx);
            assert_eq!(state.page, Page::Main);
        }
        state.set_main_page(1);
        let r = tile(&state, TileId::Center).pill;
        assert_eq!(click(&mut state, r), SideEffect::OpenCenter);
    }

    #[test]
    fn subpage_navigation_and_back_button() {
        let mut state = state();
        let vol_cv = state.layout().volume_slider.chevron_btn.unwrap();
        assert_eq!(click(&mut state, vol_cv), SideEffect::None);
        assert_eq!(state.page, Page::Audio);
        let back = state.layout().back_btn;
        assert_eq!(click(&mut state, back), SideEffect::None);
        assert_eq!(state.page, Page::Main);
        let acc = tile(&state, TileId::Accessibility).pill;
        click(&mut state, acc);
        assert_eq!(state.page, Page::Accessibility);
    }

    #[test]
    fn audio_device_click_selects_in_place() {
        let mut state = state();
        state.set_page(Page::Audio);
        let rects = state.layout().audio_device_rects;
        assert_eq!(click(&mut state, rects[0]), SideEffect::None);
        assert_eq!(
            click(&mut state, rects[1]),
            SideEffect::SetDefaultAudio("2".to_string())
        );
        assert!(state.snapshot.audio.devices[1].is_default);
        assert!(!state.snapshot.audio.devices[0].is_default);
        assert!(state.snapshot.audio.default_device_name.starts_with("LG"));
        assert_eq!(state.page, Page::Audio);
    }

    #[test]
    fn volume_mute_and_drag_update_in_memory_state() {
        let mut state = state();
        let mute_btn = state.layout().volume_slider.icon_btn;
        assert_eq!(click(&mut state, mute_btn), SideEffect::SetMasterMute(true));
        assert!(state.snapshot.audio.muted);
        assert_eq!(state.settings.last_volume, 64);

        let track = state.layout().volume_slider.track;
        assert_eq!(
            state.handle_click(179, track.1),
            SideEffect::SetMasterVolume(50)
        );
        assert!(!state.snapshot.audio.muted);
        assert_eq!(state.handle_drag(track.2), SideEffect::SetMasterVolume(100));
        state.end_drag();
        assert!(state.dragging.is_none());
    }

    #[test]
    fn brightness_slider_lives_on_page_two() {
        let mut snap = sample_snapshot();
        snap.display.brightness_pct = None;
        let mut state = QsState::new(snap, QsSettings::default(), true);
        assert_eq!(state.brightness, BrightnessState::Probing);
        state.set_main_page(1);
        let track = state.layout().brightness_slider.expect("page 2").track;
        let y = (track.1 + track.3) / 2;
        assert!(state.hit_test(track.0 + 10, y).is_none());

        state.apply_brightness_probe(Some(70));
        assert_eq!(
            state.hit_test(track.0 + 10, y).map(|h| h.0),
            Some(HitTarget::BrightnessSlider)
        );
        assert_eq!(state.handle_click(179, y), SideEffect::SetBrightness(50));
        assert_eq!(state.handle_drag(0), SideEffect::SetBrightness(0));

        state.apply_brightness_probe(None);
        assert_eq!(state.brightness, BrightnessState::Unsupported);
        assert!(state.hit_test(track.0 + 10, y).is_none());
    }

    #[test]
    fn audio_mixer_slider_and_mute_update_session() {
        let mut state = state();
        state.set_page(Page::Audio);
        let layout = state.layout();
        assert_eq!(
            click(&mut state, layout.mixer_mute_rects[0]),
            SideEffect::SetSessionMute {
                pid: 4242,
                muted: true
            }
        );
        let track = layout.mixer_track_rects[0];
        let span = thumb_span(track);
        let quarter = span.0 + (span.2 - span.0) / 4;
        let fx = state.handle_click(quarter, track.1);
        assert!(matches!(
            fx,
            SideEffect::SetSessionVolume {
                pid: 4242,
                pct: 24..=26
            }
        ));
        assert!(!state.snapshot.audio.sessions[0].muted);
    }

    #[test]
    fn power_and_project_subpages_update_selection() {
        let mut state = state();
        state.set_page(Page::Power);
        let p_opt = state.layout().power_rects[1];
        assert_eq!(
            state.handle_click(p_opt.0 + 10, p_opt.1 + 10),
            SideEffect::SetPowerMode(PowerMode::Balanced)
        );
        assert_eq!(state.snapshot.power.mode, PowerMode::Balanced);

        state.set_page(Page::Project);
        let d_opt = state.layout().project_rects[1];
        assert_eq!(
            state.handle_click(d_opt.0 + 10, d_opt.1 + 10),
            SideEffect::SetDisplayTopology(DisplayTopology::Duplicate)
        );
        assert_eq!(state.snapshot.display.topology, DisplayTopology::Duplicate);
    }

    #[test]
    fn settings_json_round_trip() {
        let s = QsSettings { last_volume: 73 };
        let raw = serde_json::to_string(&s).unwrap();
        let back: QsSettings = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn rapid_page_flip_and_all_subpages_round_trip() {
        let mut state = state();
        for step in 0..20 {
            let down = step % 2 == 0;
            assert!(state.flip_main_page(down));
            assert_eq!(state.main_page, if down { 1 } else { 0 });
        }
        // Extra flip up on page 0 or down on page 1 is a clean no-op.
        assert!(!state.flip_main_page(false));
        assert_eq!(state.main_page, 0);
        for sub in [
            Page::Audio,
            Page::Network,
            Page::Bluetooth,
            Page::Project,
            Page::Power,
            Page::Accessibility,
        ] {
            state.set_page(sub);
            assert_eq!(state.page, sub);
            let back = state.layout().back_btn;
            state.handle_click(back.0 + 4, back.1 + 4);
            assert_eq!(state.page, Page::Main);
        }
    }

    #[test]
    fn slider_drag_clamps_to_zero_and_hundred() {
        let mut state = state();
        let vol_track = state.layout().volume_slider.track;
        let mid_x = (vol_track.0 + vol_track.2) / 2;
        let _ = state.handle_click(mid_x, vol_track.1 + 1);
        assert_eq!(state.handle_drag(-100), SideEffect::SetMasterVolume(0));
        assert_eq!(state.snapshot.audio.volume_pct, 0);
        assert_eq!(state.handle_drag(900), SideEffect::SetMasterVolume(100));
        assert_eq!(state.snapshot.audio.volume_pct, 100);
        state.end_drag();

        state.set_main_page(1);
        state.apply_brightness_probe(Some(50));
        let br_track = state.layout().brightness_slider.unwrap().track;
        let br_mid = (br_track.0 + br_track.2) / 2;
        let _ = state.handle_click(br_mid, br_track.1 + 1);
        assert_eq!(state.handle_drag(-50), SideEffect::SetBrightness(0));
        assert_eq!(state.handle_drag(500), SideEffect::SetBrightness(100));
        state.end_drag();
    }

    #[test]
    fn no_em_dash_in_state_source() {
        assert!(!include_str!("state.rs").contains('\u{2014}'));
    }
}
