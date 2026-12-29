//! Win32 flyout window of Reforge Quick Settings: stock-matched dark Windows 11 rendering, the two
//! tile pages, subpages, async brightness and snapshot refresh, keyboard focus, UI Automation,
//! single-instance toggle and the resident instant-open mode.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use reforge_kit::{
    app::{self, AppHandler, AppWindow, PaintCtx, WindowConfig},
    color::{DirtyRect, blend_rgb},
    flyout_menu::{MenuEntry, MenuSpec},
    glyphs::Glyphs,
    settings::{self, AsyncSaver, WindowRect},
    single,
    tooltip::TooltipStyle,
    uia::{self, NodeInfo, Provider, control},
    uitext::UiText,
};
use reforge_ui::Canvas;
use reforge_win::quick_settings::{
    self, NetKind, PowerMode, QuickSettingsSnapshot, format_link_speed, volume_glyph,
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::{
        Dwm::{DWMWA_BORDER_COLOR, DwmSetWindowAttribute},
        Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
            ScreenToClient,
        },
    },
    UI::{
        Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE},
        WindowsAndMessaging::*,
    },
};

use crate::{
    audio_policy,
    draw::{self, Pill, text_surface},
    icons::{self, CaptionPainter, Icon, IconPainter},
    state::{
        ACCESSIBILITY_ITEMS, BrightnessState, HitTarget, POWER_OPTIONS, PROJECT_OPTIONS, Page,
        QsLayout, QsSettings, QsState, SideEffect, TileId, TileRect, flyout_rect, footer_battery,
        shorten_label, tile_active, tile_caption_lines, tile_glyph,
    },
    theme::QsTheme,
};

pub(crate) type R<T> = Result<T, Box<dyn std::error::Error>>;

pub(crate) const CLASS_NAME: &str = "ReforgeQuickSettings";
pub(crate) const SINGLE_MAGIC: usize = 0x5246_5153; // "RFQS"
const WM_BRIGHTNESS_READY: u32 = WM_APP + 1;
const WM_SNAPSHOT_READY: u32 = WM_APP + 2;
const WM_HIDE_RESIDENT: u32 = WM_APP + 3;
/// Answers with the number of frames painted so far (used to time resident wake-up).
pub(crate) const WM_QUERY_PAINTS: u32 = WM_APP + 4;
const BRIGHTNESS_NONE_SENTINEL: usize = usize::MAX;
const MENU_CENTER: usize = 1;
const MENU_SETTINGS: usize = 2;

type UiaNodeEntry = (i32, String, DirtyRect, Option<bool>);

thread_local! {
    static UIA_MIRROR: RefCell<Vec<UiaNodeEntry>> = const { RefCell::new(Vec::new()) };
}

struct QuickSettingsUia;

impl Provider for QuickSettingsUia {
    fn describe(&self, hwnd: HWND, id: i32) -> Option<NodeInfo> {
        if id == uia::ROOT_ID {
            return uia::root_info(hwnd);
        }
        UIA_MIRROR.with(|m| {
            m.borrow()
                .iter()
                .find(|(nid, _, _, _)| *nid == id)
                .map(|(_, name, rect, selected)| {
                    let slider =
                        id == 200 || id == 202 || ((600..700).contains(&id) && id % 2 == 1);
                    let ctype = if slider && selected.is_none() {
                        control::TEXT
                    } else {
                        control::BUTTON
                    };
                    let mut info = NodeInfo::new(name.clone(), ctype, "", *rect);
                    info.invokable = true;
                    info.selected = *selected;
                    info
                })
        })
    }

    fn children(&self, _hwnd: HWND, id: i32) -> Vec<i32> {
        if id == uia::ROOT_ID {
            UIA_MIRROR.with(|m| m.borrow().iter().map(|(nid, _, _, _)| *nid).collect())
        } else {
            Vec::new()
        }
    }

    fn parent(&self, id: i32) -> Option<i32> {
        if id == uia::ROOT_ID {
            None
        } else {
            Some(uia::ROOT_ID)
        }
    }
}

static UIA_PROVIDER: QuickSettingsUia = QuickSettingsUia;

pub(crate) fn sync_uia_mirror(state: &QsState) {
    UIA_MIRROR.with(|m| {
        *m.borrow_mut() = state.uia_nodes();
    });
}

pub(crate) fn uia_count() -> usize {
    UIA_MIRROR.with(|m| m.borrow().len())
}

struct Fonts {
    title: UiText,
    label: UiText,
    label_semi: UiText,
    small: UiText,
    caption: CaptionPainter,
    icons: IconPainter,
    glyph_12: Glyphs,
    glyph_16: Glyphs,
    glyph_18: Glyphs,
}

impl Fonts {
    fn new() -> Self {
        Self {
            title: UiText::new(14, 600),
            label: UiText::new(12, 400),
            label_semi: UiText::new(12, 600),
            small: UiText::new(11, 400),
            caption: CaptionPainter::default(),
            icons: IconPainter::default(),
            glyph_12: Glyphs::new(12),
            glyph_16: Glyphs::new(16),
            glyph_18: Glyphs::new(18),
        }
    }
}

/// Caption text box top relative to the pill bottom.
const CAPTION_DY: i32 = 8;
/// Footer row the gear and battery sit on.
const FOOTER_TEXT_Y: i32 = 302;

fn tile_icon(id: TileId, glyph: &'static str, network: NetKind) -> Icon {
    match id {
        TileId::Network if network == NetKind::Wifi => icons::WIFI,
        TileId::Bluetooth => icons::BLUETOOTH,
        TileId::Airplane => icons::AIRPLANE,
        TileId::Accessibility => icons::ACCESSIBILITY,
        TileId::LiveCaptions => icons::LIVE_CAPTIONS,
        TileId::NightLight => icons::NIGHT_LIGHT,
        _ => Icon::centered(glyph, 15.0),
    }
}

fn data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(|base| PathBuf::from(base).join("Reforge"))
        .unwrap_or_else(|| PathBuf::from("Reforge"))
}

fn settings_path() -> PathBuf {
    data_dir().join("quicksettings.json")
}

/// Work area `(left, top, right, bottom)` and monitor bottom of the primary monitor.
pub(crate) fn primary_work_area() -> ((i32, i32, i32, i32), i32) {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: read-only monitor queries writing into a local, size-initialized struct.
    let ok = unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        GetMonitorInfoW(monitor, &mut info).as_bool()
    };
    if !ok {
        return ((0, 0, 1920, 1032), 1080);
    }
    let w = info.rcWork;
    ((w.left, w.top, w.right, w.bottom), info.rcMonitor.bottom)
}

pub(crate) fn build_config(visible: bool) -> WindowConfig {
    let (work, monitor_bottom) = primary_work_area();
    let (l, t, _, _) = flyout_rect(work, monitor_bottom);
    let mut cfg = WindowConfig::new(
        CLASS_NAME,
        "Schnelleinstellungen",
        QsTheme::FLYOUT_W,
        QsTheme::FLYOUT_H,
    );
    cfg.placement = Some(WindowRect {
        x: l,
        y: t,
        width: QsTheme::FLYOUT_W,
        height: QsTheme::FLYOUT_H,
        maximized: false,
    });
    cfg.visible = visible;
    cfg.single_instance_magic = Some(SINGLE_MAGIC);
    cfg.uia_provider = Some(&UIA_PROVIDER);
    cfg.popup_flyout = true;
    cfg
}

/// Replace the kit's popup border color with the stock `#2f2f2f`.
pub(crate) fn set_stock_border(hwnd: HWND) {
    let color: u32 = 0x002f_2f2f;
    // SAFETY: passes a live four-byte COLORREF for our own window.
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, (&color as *const u32).cast(), 4);
    }
}

/// How one flyout instance behaves.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Options {
    /// Never touch the system: UI state changes only.
    pub dry_run: bool,
    /// Stay open when losing focus.
    pub keep_open: bool,
    /// Hide instead of closing, and show again on the next `toggle`.
    pub resident: bool,
}

pub(crate) struct QsHandler {
    pub state: QsState,
    fonts: Fonts,
    options: Options,
    hwnd: Option<HWND>,
    pub brightness_done: bool,
    saver: Option<AsyncSaver<QsSettings>>,
    last_hw_write: Instant,
    pending_drag_fx: SideEffect,
    close_requested: bool,
    wheel_accum: i32,
    refresh_slot: Arc<Mutex<Option<QuickSettingsSnapshot>>>,
    /// Frames painted so far.
    pub paints: u32,
    /// Last side effect requested by the UI, whether or not it ran.
    pub last_effect: SideEffect,
    /// Side effects that actually reached Windows. Must stay 0 in dry-run mode.
    pub live_effects: u32,
}

impl QsHandler {
    pub fn new(
        snapshot: QuickSettingsSnapshot,
        settings: QsSettings,
        options: Options,
        saver: Option<AsyncSaver<QsSettings>>,
    ) -> Self {
        let state = QsState::new(snapshot, settings, options.dry_run);
        sync_uia_mirror(&state);
        Self {
            state,
            fonts: Fonts::new(),
            options,
            hwnd: None,
            brightness_done: false,
            saver,
            last_hw_write: Instant::now() - Duration::from_secs(1),
            pending_drag_fx: SideEffect::None,
            close_requested: false,
            wheel_accum: 0,
            refresh_slot: Arc::new(Mutex::new(None)),
            paints: 0,
            last_effect: SideEffect::None,
            live_effects: 0,
        }
    }

    fn persist_settings(&self) {
        if !self.state.dry_run
            && let Some(saver) = &self.saver
        {
            saver.save_async(self.state.settings.clone());
        }
    }

    fn execute_side_effect(&mut self, fx: SideEffect, throttle: bool) {
        if fx == SideEffect::None {
            return;
        }
        self.last_effect = fx.clone();
        if self.state.dry_run {
            return;
        }
        if throttle && self.last_hw_write.elapsed() < Duration::from_millis(35) {
            self.pending_drag_fx = fx;
            return;
        }
        self.pending_drag_fx = SideEffect::None;
        self.last_hw_write = Instant::now();
        self.live_effects += 1;
        let res: Result<(), String> = match fx {
            SideEffect::None => Ok(()),
            SideEffect::SetMasterVolume(pct) => {
                self.persist_settings();
                quick_settings::set_master_volume(pct)
            }
            SideEffect::SetMasterMute(muted) => {
                self.persist_settings();
                quick_settings::set_master_mute(muted)
            }
            SideEffect::SetBrightness(pct) => quick_settings::set_monitor_brightness(pct),
            SideEffect::SetSessionVolume { pid, pct } => {
                quick_settings::set_session_volume(pid, pct)
            }
            SideEffect::SetSessionMute { pid, muted } => {
                quick_settings::set_session_mute(pid, muted)
            }
            SideEffect::SetPowerMode(mode) => quick_settings::set_power_mode(mode),
            SideEffect::SetDisplayTopology(topo) => quick_settings::set_display_topology(topo),
            SideEffect::SetDefaultAudio(id) => {
                let res = audio_policy::set_default_endpoint(&id);
                // The mixer sessions and volume belong to the new default endpoint now.
                self.refresh_snapshot_async();
                res
            }
            SideEffect::LaunchLiveCaptions => launch_live_captions(),
            SideEffect::OpenSettings(uri) => quick_settings::open_ms_settings(uri),
            SideEffect::OpenCenter => launch_center(),
            SideEffect::CloseFlyout => {
                self.close_requested = true;
                Ok(())
            }
        };
        if let Err(err) = res {
            self.state.status_hint = Some(shorten_label(&err, 42));
        }
    }

    fn flush_pending_drag_fx(&mut self) {
        let fx = std::mem::replace(&mut self.pending_drag_fx, SideEffect::None);
        if fx != SideEffect::None {
            self.execute_side_effect(fx, false);
        }
    }

    fn start_brightness_probe(&self, hwnd: HWND) {
        let hwnd_raw = hwnd.0 as usize;
        thread::spawn(move || {
            let result = quick_settings::query_monitor_brightness();
            let encoded = result.map_or(BRIGHTNESS_NONE_SENTINEL, usize::from);
            post(hwnd_raw, WM_BRIGHTNESS_READY, encoded);
        });
    }

    /// Re-read the system state off the UI thread and repaint when it arrives.
    fn refresh_snapshot_async(&self) {
        let Some(hwnd) = self.hwnd else {
            return;
        };
        let hwnd_raw = hwnd.0 as usize;
        let slot = Arc::clone(&self.refresh_slot);
        thread::spawn(move || {
            let snapshot = quick_settings::query_snapshot();
            if let Ok(mut guard) = slot.lock() {
                *guard = Some(snapshot);
            }
            post(hwnd_raw, WM_SNAPSHOT_READY, 0);
        });
    }

    fn apply_refresh(&mut self) {
        let Some(mut snapshot) = self.refresh_slot.lock().ok().and_then(|mut s| s.take()) else {
            return;
        };
        snapshot.display.brightness_pct = self.state.snapshot.display.brightness_pct;
        self.state.snapshot = snapshot;
    }

    fn hide_resident(&mut self, hwnd: HWND) {
        self.state.end_drag();
        self.flush_pending_drag_fx();
        // SAFETY: hides our own window.
        unsafe {
            let _ = ReleaseCapture();
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }

    /// Show the pre-warmed window at once with the cached state, then refresh it.
    fn show_resident(&mut self, hwnd: HWND) {
        self.state.reset_view();
        sync_uia_mirror(&self.state);
        let (work, monitor_bottom) = primary_work_area();
        let (x, y, _, _) = flyout_rect(work, monitor_bottom);
        // SAFETY: repositions, shows and activates our own window.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                QsTheme::FLYOUT_W,
                QsTheme::FLYOUT_H,
                SWP_SHOWWINDOW,
            );
            let _ = SetForegroundWindow(hwnd);
        }
        app::invalidate(hwnd);
        self.refresh_snapshot_async();
        self.start_brightness_probe(hwnd);
    }

    /// Close the flyout, or hide it when resident.
    fn dismiss(&mut self, hwnd: HWND) {
        if self.options.resident {
            self.hide_resident(hwnd);
        } else {
            close_window(hwnd);
        }
    }

    fn paint_tile(&self, ctx: &mut PaintCtx<'_, HitTarget>, t: &TileRect) {
        let all = (0, 0, ctx.width, ctx.height);
        let snap = &self.state.snapshot;
        let active = tile_active(t.id, snap);
        let pill = if active {
            Pill {
                rect: t.pill,
                radius: QsTheme::TILE_RADIUS,
                fill: QsTheme::ACCENT,
                top: QsTheme::ACCENT_BORDER,
                side: QsTheme::ACCENT_BORDER,
                bottom: QsTheme::ACCENT_BORDER_BOTTOM,
            }
        } else {
            Pill {
                rect: t.pill,
                radius: QsTheme::TILE_RADIUS,
                fill: QsTheme::TILE_BG,
                top: QsTheme::TILE_BORDER_TOP,
                side: QsTheme::TILE_BORDER,
                bottom: QsTheme::TILE_BORDER,
            }
        };
        pill.draw(ctx.canvas, all);

        // Hover tints only the half under the pointer.
        let hover = if active {
            QsTheme::ACCENT_HOVER
        } else {
            QsTheme::TILE_HOVER
        };
        let zone_fill = |ctx: &mut PaintCtx<'_, HitTarget>, zone: DirtyRect, target| {
            let alpha = ctx.hover.alpha_for(target);
            let fill = blend_rgb(pill.fill, hover, alpha);
            if alpha > 0.01 {
                Pill { fill, ..pill }.draw(ctx.canvas, zone);
            }
            fill
        };
        let main_bg = zone_fill(ctx, t.main_zone, HitTarget::TileMain(t.id));
        let chevron_bg = t
            .chevron_zone
            .map(|cz| zone_fill(ctx, cz, HitTarget::TileChevron(t.id)));

        let fg = if active {
            QsTheme::ACCENT_FG
        } else {
            QsTheme::TEXT_PRIMARY
        };
        let cy = ((t.pill.1 + t.pill.3) / 2) as f32;
        let cx = ((t.main_zone.0 + t.main_zone.2) / 2) as f32;
        let vec_icon = if self.state.main_page == 0 && self.state.page == Page::Main {
            match t.id {
                TileId::Network if snap.network.primary_kind == NetKind::Wifi => {
                    Some((crate::vectors::VecIcon::Wifi, (38, 41)))
                }
                TileId::Bluetooth => Some((crate::vectors::VecIcon::Bluetooth, (149, 40))),
                TileId::Airplane => Some((crate::vectors::VecIcon::Airplane, (278, 38))),
                TileId::LiveCaptions => Some((crate::vectors::VecIcon::LiveCaptions, (170, 134))),
                TileId::NightLight => Some((crate::vectors::VecIcon::NightLight, (279, 134))),
                _ => None,
            }
        } else {
            None
        };
        if let Some((vi, at)) = vec_icon {
            Self::draw_vector_icon(ctx.canvas, vi, at, fg);
        } else {
            let icon = tile_icon(t.id, tile_glyph(t.id, snap), snap.network.primary_kind);
            self.fonts
                .icons
                .draw(ctx.canvas, (cx, cy), icon, fg, main_bg);
        }
        if t.id == TileId::Accessibility {
            if self.state.main_page == 0 && self.state.page == Page::Main {
                Self::draw_vector_icon(
                    ctx.canvas,
                    crate::vectors::VecIcon::AccessChevron,
                    (75, 137),
                    fg,
                );
            } else {
                self.fonts.icons.draw(
                    ctx.canvas,
                    (cx, cy),
                    icons::ACCESSIBILITY_CHEVRON,
                    fg,
                    main_bg,
                );
            }
        }

        if let (Some(cz), Some(bg)) = (t.chevron_zone, chevron_bg) {
            // The two halves each carry their own 1 px stroke: a 2 px seam.
            let (top, bottom) = (t.pill.1, t.pill.3);
            let (seam, seam_bottom) = if active {
                (QsTheme::ACCENT_BORDER, QsTheme::ACCENT_HOVER)
            } else {
                (QsTheme::TILE_BORDER, QsTheme::TILE_BORDER)
            };
            ctx.canvas
                .fill_rect(cz.0 - 1, top, 2, bottom - top - 1, seam);
            ctx.canvas
                .fill_rect(cz.0 - 1, bottom - 2, 2, 1, seam_bottom);
            if self.state.main_page == 0 && self.state.page == Page::Main {
                Self::draw_vector_icon(
                    ctx.canvas,
                    crate::vectors::VecIcon::SplitChevron,
                    (cz.0 + 19, t.pill.1 + 17),
                    fg,
                );
            } else {
                let chevron_x = ((cz.0 + cz.2) / 2) as f32;
                self.fonts
                    .icons
                    .draw(ctx.canvas, (chevron_x, cy), icons::SPLIT_CHEVRON, fg, bg);
            }
        }

        let center = (t.pill.0 + t.pill.2) / 2;
        for (i, line) in tile_caption_lines(t.id, snap).iter().enumerate() {
            let top = t.pill.3 + CAPTION_DY + i as i32 * QsTheme::CAPTION_LINE_H;
            self.fonts
                .caption
                .draw(ctx.canvas, center, top, line, t.caption.2 - t.caption.0);
        }
    }

    fn paint_pager(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &QsLayout) {
        let cx = QsTheme::PAGER_CX as f32;
        let color = |ctx: &PaintCtx<'_, HitTarget>, target| {
            blend_rgb(
                QsTheme::PIP,
                QsTheme::PIP_HOVER,
                ctx.hover.alpha_for(target),
            )
        };
        for (i, cy) in [QsTheme::PIP0_CY, QsTheme::PIP1_CY].into_iter().enumerate() {
            let r = if i as u8 == self.state.main_page {
                QsTheme::PIP_ACTIVE_R
            } else {
                QsTheme::PIP_R
            };
            let col = color(ctx, HitTarget::PagerDot(i as u8));
            draw::circle(ctx.canvas, cx, cy, r, col);
        }
        if layout.pager_down.is_some() {
            let col = color(ctx, HitTarget::PagerDown);
            draw::pager_triangle(ctx.canvas, QsTheme::PAGER_CX, 126, true, col);
        }
        if layout.pager_up.is_some() {
            let col = color(ctx, HitTarget::PagerUp);
            draw::pager_triangle(ctx.canvas, QsTheme::PAGER_CX, 83, false, col);
        }
    }

    /// A 32 px icon button background that fades in on hover; returns the color under its glyph.
    fn icon_button(
        &self,
        ctx: &mut PaintCtx<'_, HitTarget>,
        rect: DirtyRect,
        target: HitTarget,
        base: u32,
    ) -> u32 {
        let alpha = ctx.hover.alpha_for(target);
        if alpha <= 0.01 {
            return base;
        }
        let color = blend_rgb(base, QsTheme::ICON_BTN_HOVER, alpha);
        let all = (0, 0, ctx.width, ctx.height);
        Pill::flat(rect, 4.0, color, color).draw(ctx.canvas, all);
        color
    }

    fn draw_vector_icon(
        canvas: &mut Canvas,
        icon: crate::vectors::VecIcon,
        at: (i32, i32),
        color: u32,
    ) {
        let (w, h, mask) = icon.mask();
        for row in 0..h {
            for col in 0..w {
                let a = mask[(row * w + col) as usize];
                if a > 0 {
                    canvas.blend_pixel(at.0 + col, at.1 + row, color, a);
                }
            }
        }
    }

    fn glyph(&self, canvas: &mut Canvas, at: (i32, i32), glyph: &str, color: u32, bg: u32) {
        self.fonts
            .glyph_16
            .draw(canvas, at, glyph, color, 255, text_surface(bg));
    }

    fn paint_main(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &QsLayout) {
        draw::window_frame(ctx.canvas, true, (0, 0, ctx.width, ctx.height));
        for t in &layout.tiles {
            self.paint_tile(ctx, t);
        }
        self.paint_pager(ctx, layout);

        if let Some(bs) = layout.brightness_slider {
            let at = (icons::SPEAKER_AT.0 as i32, QsTheme::BRIGHTNESS_CENTER_Y - 8);
            let (color, pct) = match self.state.brightness {
                BrightnessState::Available(p) => (QsTheme::TEXT_PRIMARY, Some(p)),
                _ => (QsTheme::TEXT_MUTED, None),
            };
            self.glyph(ctx.canvas, at, "\u{E706}", color, QsTheme::SURFACE_BG);
            if self.state.brightness == BrightnessState::Unsupported {
                self.fonts.small.draw_on_surface(
                    ctx.canvas,
                    (bs.track.0, QsTheme::BRIGHTNESS_CENTER_Y - 8),
                    "Helligkeit (nicht unterstützt)",
                    QsTheme::TEXT_MUTED,
                    255,
                    text_surface(QsTheme::SURFACE_BG),
                );
            } else {
                let hover = ctx.hover.alpha_for(HitTarget::BrightnessSlider);
                draw::slider(ctx.canvas, bs.track, pct.unwrap_or(0), pct.is_some(), hover);
            }
        }

        let vs = &layout.volume_slider;
        let audio = &self.state.snapshot.audio;
        let bg = self.icon_button(ctx, vs.icon_btn, HitTarget::VolumeMute, QsTheme::SURFACE_BG);
        if !audio.muted && audio.volume_pct > 66 {
            Self::draw_vector_icon(
                ctx.canvas,
                crate::vectors::VecIcon::Speaker,
                (23, 243),
                QsTheme::TEXT_PRIMARY,
            );
        } else {
            self.fonts.icons.draw(
                ctx.canvas,
                icons::SPEAKER_AT,
                icons::Icon {
                    glyph: volume_glyph(audio.volume_pct, audio.muted),
                    size: 16.0,
                    at: (0.0, 0.0),
                    gamma: 1.45,
                },
                QsTheme::TEXT_PRIMARY,
                bg,
            );
        }
        let hover = ctx.hover.alpha_for(HitTarget::VolumeSlider);
        draw::slider(ctx.canvas, vs.track, audio.volume_pct, true, hover);
        if let Some(cv) = vs.chevron_btn {
            let bg = self.icon_button(ctx, cv, HitTarget::VolumeChevron, QsTheme::SURFACE_BG);
            self.fonts.icons.draw(
                ctx.canvas,
                (0.0, 0.0),
                icons::MIXER,
                QsTheme::TEXT_PRIMARY,
                bg,
            );
            Self::draw_vector_icon(
                ctx.canvas,
                crate::vectors::VecIcon::MixerChevron,
                (328, 245),
                QsTheme::TEXT_PRIMARY,
            );
        }

        if let Some(hint) = &self.state.status_hint {
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (QsTheme::PAD_X, QsTheme::FOOTER_DIVIDER_Y - 18),
                hint,
                QsTheme::TEXT_MUTED,
                255,
                text_surface(QsTheme::SURFACE_BG),
            );
        }

        if let Some((glyph, text)) = footer_battery(&self.state.snapshot) {
            self.glyph(
                ctx.canvas,
                (QsTheme::PAD_X, FOOTER_TEXT_Y),
                glyph,
                QsTheme::TEXT_PRIMARY,
                QsTheme::FOOTER_BG,
            );
            self.fonts.label.draw_on_surface(
                ctx.canvas,
                (QsTheme::PAD_X + 22, FOOTER_TEXT_Y),
                &text,
                QsTheme::TEXT_PRIMARY,
                255,
                text_surface(QsTheme::FOOTER_BG),
            );
        }
        let _bg = self.icon_button(
            ctx,
            layout.footer_settings,
            HitTarget::FooterSettings,
            QsTheme::FOOTER_BG,
        );
        Self::draw_vector_icon(
            ctx.canvas,
            crate::vectors::VecIcon::Gear,
            (320, 300),
            QsTheme::TEXT_PRIMARY,
        );
    }

    fn paint_focus(&self, ctx: &mut PaintCtx<'_, HitTarget>) {
        if !self.state.keyboard_focus_visible {
            return;
        }
        let Some(focus) = self.state.focus else {
            return;
        };
        let Some(r) = self.state.target_rect(focus) else {
            return;
        };
        if self.state.page != Page::Main {
            let body = self.state.layout().sub_body;
            let in_chrome = matches!(focus, HitTarget::BackButton | HitTarget::SubpageFooterLink);
            if !in_chrome && (r.1 < body.1 || r.3 > body.3) {
                return;
            }
            let r = (r.0.max(1), r.1, r.2.min(ctx.width - 1), r.3);
            draw::focus_ring(ctx.canvas, r, [6.0; 4]);
            return;
        }
        // Tiles get the stock ring 3 px outside; a split half keeps a square inner side.
        let (grow, radii) = match focus {
            HitTarget::TileMain(id) if id.is_split() => {
                (3, [QsTheme::FOCUS_RADIUS, 0.0, 0.0, QsTheme::FOCUS_RADIUS])
            }
            HitTarget::TileChevron(_) => {
                (3, [0.0, QsTheme::FOCUS_RADIUS, QsTheme::FOCUS_RADIUS, 0.0])
            }
            HitTarget::TileMain(_) => (3, [QsTheme::FOCUS_RADIUS; 4]),
            _ => (0, [6.0; 4]),
        };
        let ring = (r.0 - grow, r.1 - grow, r.2 + grow, r.3 + grow);
        draw::focus_ring(ctx.canvas, ring, radii);
    }

    fn paint_subpage(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &QsLayout) {
        let w = ctx.width;
        let full = (0, 0, w, ctx.height);
        draw::window_frame(ctx.canvas, false, full);
        // Rows first: the header and footer are painted over whatever scrolled past them.
        let clip = layout.sub_body;
        match self.state.page {
            Page::Audio => self.paint_audio_subpage(ctx, layout, clip),
            Page::Network => self.paint_network_subpage(ctx, clip),
            Page::Bluetooth => self.paint_bluetooth_subpage(ctx, clip),
            Page::Project => self.paint_project_subpage(ctx, layout, clip),
            Page::Power => self.paint_power_subpage(ctx, layout, clip),
            Page::Accessibility => self.paint_accessibility_subpage(ctx, layout, clip),
            Page::Main => {}
        }
        draw::window_frame(ctx.canvas, false, (0, 0, w, clip.1));
        draw::window_frame(ctx.canvas, false, (0, clip.3, w, ctx.height));

        let back_bg = self.icon_button(
            ctx,
            layout.back_btn,
            HitTarget::BackButton,
            QsTheme::SURFACE_BG,
        );
        self.glyph(
            ctx.canvas,
            (layout.back_btn.0 + 8, layout.back_btn.1 + 8),
            "\u{E72B}",
            QsTheme::TEXT_PRIMARY,
            back_bg,
        );
        self.fonts.title.draw_on_surface(
            ctx.canvas,
            (54, 15),
            self.state.page.title(),
            QsTheme::TEXT_PRIMARY,
            255,
            text_surface(QsTheme::SURFACE_BG),
        );
        ctx.canvas
            .fill_rect(1, QsTheme::SUB_HEADER_H, w - 2, 1, QsTheme::DIVIDER);

        let alpha = ctx.hover.alpha_for(HitTarget::SubpageFooterLink);
        let link_bg = blend_rgb(QsTheme::FOOTER_BG, QsTheme::ROW_HOVER, alpha);
        let link = layout.sub_footer_link;
        if alpha > 0.01 {
            Pill::flat((8, link.1 + 8, w - 8, link.3 - 8), 4.0, link_bg, link_bg)
                .draw(ctx.canvas, full);
        }
        self.fonts.label.draw_on_surface(
            ctx.canvas,
            (20, link.1 + 16),
            self.state.page.footer_link_label(),
            QsTheme::TEXT_PRIMARY,
            255,
            text_surface(link_bg),
        );
        self.fonts.glyph_12.draw(
            ctx.canvas,
            (w - 30, link.1 + 18),
            "\u{E8A7}",
            QsTheme::TEXT_MUTED,
            255,
            text_surface(link_bg),
        );
    }

    fn paint_audio_subpage(
        &self,
        ctx: &mut PaintCtx<'_, HitTarget>,
        layout: &QsLayout,
        clip: DirtyRect,
    ) {
        let snap = &self.state.snapshot;
        for (i, (&r, dev)) in layout
            .audio_device_rects
            .iter()
            .zip(&snap.audio.devices)
            .enumerate()
        {
            if r.3 < clip.1 || r.1 > clip.3 {
                continue;
            }
            let ha = ctx.hover.alpha_for(HitTarget::AudioDevice(i));
            let base = if dev.is_default {
                QsTheme::ROW_SELECTED
            } else {
                QsTheme::SURFACE_BG
            };
            let bg = blend_rgb(base, QsTheme::ROW_HOVER, ha);
            Pill::flat(r, QsTheme::ROW_RADIUS, bg, bg).draw(ctx.canvas, clip);
            if dev.is_default {
                let bar = (r.0 + 3, r.1 + 9, r.0 + 6, r.3 - 9);
                Pill::flat(bar, 1.5, QsTheme::ACCENT, QsTheme::ACCENT).draw(ctx.canvas, clip);
            }
            let name = self.fonts.label.fit(&dev.name, r.2 - r.0 - 70);
            self.fonts.glyph_16.draw(
                ctx.canvas,
                (r.0 + 14, r.1 + 12),
                "\u{E7F5}",
                if dev.is_default {
                    QsTheme::ACCENT
                } else {
                    QsTheme::TEXT_SECONDARY
                },
                255,
                text_surface(bg),
            );
            self.fonts.label.draw_on_surface(
                ctx.canvas,
                (r.0 + 38, r.1 + 12),
                &name,
                QsTheme::TEXT_PRIMARY,
                255,
                text_surface(bg),
            );
            if dev.is_default {
                self.fonts.glyph_12.draw(
                    ctx.canvas,
                    (r.2 - 24, r.1 + 14),
                    "\u{E73E}",
                    QsTheme::ACCENT,
                    255,
                    text_surface(bg),
                );
            }
        }
        if snap.audio.devices.is_empty() {
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (20, clip.1 + 14),
                "Keine Audiogeräte gefunden",
                QsTheme::TEXT_MUTED,
                255,
                text_surface(QsTheme::SURFACE_BG),
            );
        }

        // Lautstärkemixer header
        if layout.mixer_header_y >= clip.1 - 24 && layout.mixer_header_y <= clip.3 {
            ctx.canvas.fill_rect(
                16,
                layout.mixer_header_y - 4,
                ctx.width - 32,
                1,
                QsTheme::DIVIDER,
            );
            self.fonts.label_semi.draw_on_surface(
                ctx.canvas,
                (18, layout.mixer_header_y + 4),
                "Lautstärkemixer",
                QsTheme::TEXT_SECONDARY,
                255,
                text_surface(QsTheme::SURFACE_BG),
            );
        }

        for (i, sess) in snap.audio.sessions.iter().enumerate() {
            let r = layout.mixer_row_rects[i];
            if r.3 < clip.1 || r.1 > clip.3 {
                continue;
            }
            let mute_r = layout.mixer_mute_rects[i];
            let track = layout.mixer_track_rects[i];
            let name = self.fonts.label.fit(&sess.name, r.2 - r.0 - 70);
            self.fonts.label.draw_on_surface(
                ctx.canvas,
                (r.0 + 10, r.1 + 3),
                &name,
                QsTheme::TEXT_PRIMARY,
                255,
                text_surface(QsTheme::SURFACE_BG),
            );
            let m_ha = ctx.hover.alpha_for(HitTarget::MixerMute(i));
            let m_bg = if m_ha > 0.01 {
                let col = blend_rgb(QsTheme::SURFACE_BG, QsTheme::ICON_BTN_HOVER, m_ha);
                Pill::flat(mute_r, 4.0, col, col).draw(ctx.canvas, clip);
                col
            } else {
                QsTheme::SURFACE_BG
            };
            self.fonts.glyph_16.draw(
                ctx.canvas,
                (mute_r.0 + 6, mute_r.1 + 5),
                volume_glyph(sess.volume_pct, sess.muted),
                if sess.muted {
                    QsTheme::TEXT_MUTED
                } else {
                    QsTheme::TEXT_PRIMARY
                },
                255,
                text_surface(m_bg),
            );
            let s_ha = ctx.hover.alpha_for(HitTarget::MixerSlider(i));
            draw::slider(ctx.canvas, track, sess.volume_pct, !sess.muted, s_ha);
            let pct_txt = format!("{}", sess.volume_pct);
            let pw = self.fonts.small.width(&pct_txt);
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (r.2 - 10 - pw, r.1 + 27),
                &pct_txt,
                QsTheme::TEXT_SECONDARY,
                255,
                text_surface(QsTheme::SURFACE_BG),
            );
        }

        if snap.audio.sessions.is_empty() && layout.mixer_header_y < clip.3 {
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (18, layout.mixer_header_y + 30),
                "Keine aktiven App-Audioströme",
                QsTheme::TEXT_MUTED,
                255,
                text_surface(QsTheme::SURFACE_BG),
            );
        }
    }

    fn paint_network_subpage(&self, ctx: &mut PaintCtx<'_, HitTarget>, clip: DirtyRect) {
        let mut y = clip.1 + 10 - self.state.scroll_y;
        if self.state.snapshot.network.adapters.is_empty() {
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (20, y + 6),
                "Keine Netzwerkadapter gefunden",
                QsTheme::TEXT_MUTED,
                255,
                text_surface(QsTheme::SURFACE_BG),
            );
            return;
        }
        for ad in &self.state.snapshot.network.adapters {
            let r = (12, y, ctx.width - 12, y + 54);
            if r.3 >= clip.1 && r.1 <= clip.3 {
                Pill::flat(
                    r,
                    QsTheme::ROW_RADIUS,
                    QsTheme::TILE_BG,
                    QsTheme::TILE_BORDER,
                )
                .draw(ctx.canvas, clip);
                let dot_col = if ad.connected {
                    QsTheme::STATUS_GREEN
                } else {
                    QsTheme::STATUS_GREY
                };
                draw::circle(
                    ctx.canvas,
                    (r.0 + 18) as f32,
                    (r.1 + 20) as f32,
                    4.0,
                    dot_col,
                );
                let kind_glyph = match ad.kind {
                    NetKind::Ethernet => "\u{E839}",
                    NetKind::Wifi => "\u{E701}",
                    NetKind::Other => "\u{E774}",
                };
                self.fonts.glyph_16.draw(
                    ctx.canvas,
                    (r.0 + 30, r.1 + 11),
                    kind_glyph,
                    QsTheme::TEXT_PRIMARY,
                    255,
                    text_surface(QsTheme::TILE_BG),
                );
                let name = self.fonts.label_semi.fit(&ad.name, r.2 - r.0 - 110);
                self.fonts.label_semi.draw_on_surface(
                    ctx.canvas,
                    (r.0 + 54, r.1 + 10),
                    &name,
                    QsTheme::TEXT_PRIMARY,
                    255,
                    text_surface(QsTheme::TILE_BG),
                );
                let status_label = if ad.connected {
                    "Verbunden"
                } else {
                    "Getrennt"
                };
                let sw = self.fonts.small.width(status_label);
                self.fonts.small.draw_on_surface(
                    ctx.canvas,
                    (r.2 - 12 - sw, r.1 + 11),
                    status_label,
                    if ad.connected {
                        QsTheme::STATUS_GREEN
                    } else {
                        QsTheme::TEXT_MUTED
                    },
                    255,
                    text_surface(QsTheme::TILE_BG),
                );

                let speed = format_link_speed(ad.link_mbps.saturating_mul(1_000_000));
                let detail = match (speed.is_empty(), ad.ipv4.is_empty()) {
                    (false, false) => format!("{speed}  \u{00B7}  {}", ad.ipv4),
                    (false, true) => speed,
                    (true, false) => ad.ipv4.clone(),
                    (true, true) => ad.description.clone(),
                };
                let fitted_detail = self.fonts.small.fit(&detail, r.2 - r.0 - 66);
                self.fonts.small.draw_on_surface(
                    ctx.canvas,
                    (r.0 + 54, r.1 + 31),
                    &fitted_detail,
                    QsTheme::TEXT_MUTED,
                    255,
                    text_surface(QsTheme::TILE_BG),
                );
            }
            y += 60;
        }
    }

    fn paint_bluetooth_subpage(&self, ctx: &mut PaintCtx<'_, HitTarget>, clip: DirtyRect) {
        let bt = &self.state.snapshot.bluetooth;
        let mut y = clip.1 + 10 - self.state.scroll_y;
        let badge_r = (12, y, ctx.width - 12, y + 34);
        let badge_col = if bt.radio_on {
            QsTheme::STATUS_GREEN
        } else {
            QsTheme::STATUS_GREY
        };
        let badge_text = if !bt.radio_present {
            "Kein Bluetooth-Adapter erkannt"
        } else if bt.radio_on {
            "Bluetooth ist aktiviert"
        } else {
            "Bluetooth ist deaktiviert"
        };
        Pill::flat(
            badge_r,
            QsTheme::ROW_RADIUS,
            QsTheme::TILE_BG,
            QsTheme::TILE_BORDER,
        )
        .draw(ctx.canvas, clip);
        draw::circle(
            ctx.canvas,
            (badge_r.0 + 16) as f32,
            (badge_r.1 + 17) as f32,
            4.0,
            badge_col,
        );
        self.fonts.label.draw_on_surface(
            ctx.canvas,
            (badge_r.0 + 30, badge_r.1 + 9),
            badge_text,
            QsTheme::TEXT_PRIMARY,
            255,
            text_surface(QsTheme::TILE_BG),
        );
        y += 44;

        if bt.devices.is_empty() {
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (20, y + 8),
                "Keine gekoppelten Geräte",
                QsTheme::TEXT_MUTED,
                255,
                text_surface(QsTheme::SURFACE_BG),
            );
            return;
        }

        for dev in &bt.devices {
            let r = (12, y, ctx.width - 12, y + 48);
            if r.3 >= clip.1 && r.1 <= clip.3 {
                Pill::flat(
                    r,
                    QsTheme::ROW_RADIUS,
                    QsTheme::TILE_BG,
                    QsTheme::TILE_BORDER,
                )
                .draw(ctx.canvas, clip);
                self.fonts.glyph_16.draw(
                    ctx.canvas,
                    (r.0 + 12, r.1 + 16),
                    "\u{E702}",
                    if dev.connected {
                        QsTheme::ACCENT
                    } else {
                        QsTheme::TEXT_SECONDARY
                    },
                    255,
                    text_surface(QsTheme::TILE_BG),
                );
                let name = self.fonts.label_semi.fit(&dev.name, r.2 - r.0 - 52);
                self.fonts.label_semi.draw_on_surface(
                    ctx.canvas,
                    (r.0 + 36, r.1 + 8),
                    &name,
                    QsTheme::TEXT_PRIMARY,
                    255,
                    text_surface(QsTheme::TILE_BG),
                );
                let sub = if dev.connected {
                    "Verbunden"
                } else if dev.remembered {
                    "Gekoppelt"
                } else {
                    "Gefunden"
                };
                self.fonts.small.draw_on_surface(
                    ctx.canvas,
                    (r.0 + 36, r.1 + 27),
                    sub,
                    if dev.connected {
                        QsTheme::ACCENT
                    } else {
                        QsTheme::TEXT_MUTED
                    },
                    255,
                    text_surface(QsTheme::TILE_BG),
                );
            }
            y += 54;
        }
    }

    fn paint_project_subpage(
        &self,
        ctx: &mut PaintCtx<'_, HitTarget>,
        layout: &QsLayout,
        clip: DirtyRect,
    ) {
        let cur = self.state.snapshot.display.topology;
        for (i, (&r, &(topo, title, desc, glyph))) in layout
            .project_rects
            .iter()
            .zip(&PROJECT_OPTIONS)
            .enumerate()
        {
            let selected = cur == topo;
            let ha = ctx.hover.alpha_for(HitTarget::ProjectOption(i));
            let base = if selected {
                QsTheme::ROW_SELECTED
            } else {
                QsTheme::TILE_BG
            };
            let bg = blend_rgb(base, QsTheme::TILE_HOVER, ha);
            Pill::flat(r, QsTheme::ROW_RADIUS, bg, QsTheme::TILE_BORDER).draw(ctx.canvas, clip);
            if selected {
                let bar = (r.0 + 3, r.1 + 10, r.0 + 6, r.3 - 10);
                Pill::flat(bar, 1.5, QsTheme::ACCENT, QsTheme::ACCENT).draw(ctx.canvas, clip);
            }
            self.fonts.glyph_18.draw(
                ctx.canvas,
                (r.0 + 16, r.1 + 17),
                glyph,
                if selected {
                    QsTheme::ACCENT
                } else {
                    QsTheme::TEXT_PRIMARY
                },
                255,
                text_surface(bg),
            );
            self.fonts.label_semi.draw_on_surface(
                ctx.canvas,
                (r.0 + 46, r.1 + 10),
                title,
                QsTheme::TEXT_PRIMARY,
                255,
                text_surface(bg),
            );
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (r.0 + 46, r.1 + 29),
                desc,
                QsTheme::TEXT_MUTED,
                255,
                text_surface(bg),
            );
        }
    }

    fn paint_power_subpage(
        &self,
        ctx: &mut PaintCtx<'_, HitTarget>,
        layout: &QsLayout,
        clip: DirtyRect,
    ) {
        let cur = &self.state.snapshot.power.mode;
        for (i, (&r, &(title, desc))) in layout.power_rects.iter().zip(&POWER_OPTIONS).enumerate() {
            let selected = matches!(
                (cur, i),
                (PowerMode::BestEfficiency, 0)
                    | (PowerMode::Balanced, 1)
                    | (PowerMode::BestPerformance, 2)
            );
            let ha = ctx.hover.alpha_for(HitTarget::PowerOption(i));
            let base = if selected {
                QsTheme::ROW_SELECTED
            } else {
                QsTheme::TILE_BG
            };
            let bg = blend_rgb(base, QsTheme::TILE_HOVER, ha);
            Pill::flat(r, QsTheme::ROW_RADIUS, bg, QsTheme::TILE_BORDER).draw(ctx.canvas, clip);
            if selected {
                let bar = (r.0 + 3, r.1 + 12, r.0 + 6, r.3 - 12);
                Pill::flat(bar, 1.5, QsTheme::ACCENT, QsTheme::ACCENT).draw(ctx.canvas, clip);
            }
            self.fonts.glyph_18.draw(
                ctx.canvas,
                (r.0 + 16, r.1 + 22),
                "\u{E945}",
                if selected {
                    QsTheme::ACCENT
                } else {
                    QsTheme::TEXT_PRIMARY
                },
                255,
                text_surface(bg),
            );
            self.fonts.label_semi.draw_on_surface(
                ctx.canvas,
                (r.0 + 46, r.1 + 14),
                title,
                QsTheme::TEXT_PRIMARY,
                255,
                text_surface(bg),
            );
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (r.0 + 46, r.1 + 34),
                desc,
                QsTheme::TEXT_MUTED,
                255,
                text_surface(bg),
            );
        }
    }

    fn paint_accessibility_subpage(
        &self,
        ctx: &mut PaintCtx<'_, HitTarget>,
        layout: &QsLayout,
        clip: DirtyRect,
    ) {
        for (i, (&r, entry)) in layout
            .accessibility_rects
            .iter()
            .zip(&ACCESSIBILITY_ITEMS)
            .enumerate()
        {
            let ha = ctx.hover.alpha_for(HitTarget::AccessibilityItem(i));
            let bg = blend_rgb(QsTheme::TILE_BG, QsTheme::TILE_HOVER, ha);
            Pill::flat(r, QsTheme::ROW_RADIUS, bg, QsTheme::TILE_BORDER).draw(ctx.canvas, clip);
            self.fonts.glyph_16.draw(
                ctx.canvas,
                (r.0 + 14, r.1 + 18),
                entry.glyph,
                QsTheme::ACCENT,
                255,
                text_surface(bg),
            );
            self.fonts.label_semi.draw_on_surface(
                ctx.canvas,
                (r.0 + 42, r.1 + 10),
                entry.label,
                QsTheme::TEXT_PRIMARY,
                255,
                text_surface(bg),
            );
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (r.0 + 42, r.1 + 28),
                entry.detail,
                QsTheme::TEXT_MUTED,
                255,
                text_surface(bg),
            );
            self.fonts.glyph_12.draw(
                ctx.canvas,
                (r.2 - 24, r.1 + 20),
                "\u{E76C}",
                QsTheme::TEXT_MUTED,
                255,
                text_surface(bg),
            );
        }
    }
}

impl AppHandler for QsHandler {
    type HoverTarget = HitTarget;

    fn on_create(&mut self, hwnd: HWND) {
        self.hwnd = Some(hwnd);
        self.start_brightness_probe(hwnd);
    }

    fn dismiss_on_deactivate(&self) -> bool {
        if self.options.keep_open {
            return false;
        }
        if self.options.resident {
            // The shell would close the window; a resident flyout only hides.
            if let Some(hwnd) = self.hwnd {
                post(hwnd.0 as usize, WM_HIDE_RESIDENT, 0);
            }
            return false;
        }
        true
    }

    fn paint(&mut self, ctx: &mut PaintCtx<'_, Self::HoverTarget>) {
        let layout = self.state.layout();
        if self.state.page == Page::Main {
            self.paint_main(ctx, &layout);
        } else {
            self.paint_subpage(ctx, &layout);
        }
        self.paint_focus(ctx);
        self.paints = self.paints.wrapping_add(1);
    }

    fn hover_at(&self, x: i32, y: i32) -> Option<(Self::HoverTarget, DirtyRect)> {
        self.state.hit_test(x, y)
    }

    fn tooltip_at(&self, x: i32, y: i32) -> Option<(usize, Vec<String>, TooltipStyle)> {
        let (target, _) = self.state.hit_test(x, y)?;
        let text = self.state.tooltip_for(target);
        if text.is_empty() {
            return None;
        }
        Some((target.uia_id() as usize, vec![text], TooltipStyle::Chrome))
    }

    fn on_click(&mut self, hwnd: HWND, x: i32, y: i32, _double: bool) {
        let fx = self.state.handle_click(x, y);
        if self.state.dragging.is_some() {
            // SAFETY: captures mouse input on our own window for the active slider drag.
            unsafe {
                let _ = SetCapture(hwnd);
            }
        }
        self.execute_side_effect(fx, false);
        sync_uia_mirror(&self.state);
        app::invalidate(hwnd);
        if self.close_requested {
            self.close_requested = false;
            self.dismiss(hwnd);
        }
    }

    fn on_mouse_move(&mut self, hwnd: HWND, x: i32, _y: i32) {
        if self.state.dragging.is_some() {
            let fx = self.state.handle_drag(x);
            if fx != SideEffect::None {
                self.execute_side_effect(fx, true);
                app::invalidate(hwnd);
            }
        } else if self.state.handle_pointer_move() {
            app::invalidate(hwnd);
        }
    }

    fn on_wheel(&mut self, hwnd: HWND, delta: i32, _ctrl: bool, _shift: bool) {
        if delta == 0 {
            return;
        }
        if self.state.page == Page::Main {
            // One tile page per notch; small touchpad deltas add up first.
            self.wheel_accum += delta;
            if self.wheel_accum.abs() < WHEEL_DELTA as i32 {
                return;
            }
            let down = self.wheel_accum < 0;
            self.wheel_accum = 0;
            if !self.state.flip_main_page(down) {
                return;
            }
        } else {
            self.state.scroll_by(if delta > 0 { -36 } else { 36 });
        }
        sync_uia_mirror(&self.state);
        app::invalidate(hwnd);
    }

    fn on_key(&mut self, hwnd: HWND, vk: u16, _ctrl: bool, shift: bool, _alt: bool) -> bool {
        if vk == VK_ESCAPE.0 {
            if self.state.page != Page::Main {
                self.state.set_page(Page::Main);
                sync_uia_mirror(&self.state);
                app::invalidate(hwnd);
            } else {
                self.dismiss(hwnd);
            }
            return true;
        }
        let Some(fx) = self.state.handle_key(vk, shift) else {
            return false;
        };
        self.execute_side_effect(fx, false);
        sync_uia_mirror(&self.state);
        app::invalidate(hwnd);
        true
    }

    fn context_menu(&mut self, hwnd: HWND, screen_pt: POINT) -> Option<MenuSpec> {
        let mut pt = screen_pt;
        // SAFETY: converts a screen point into client coordinates of our own window.
        let converted = unsafe { ScreenToClient(hwnd, &mut pt).as_bool() };
        let on_gear = converted
            && self.state.page == Page::Main
            && matches!(
                self.state.hit_test(pt.x, pt.y),
                Some((HitTarget::FooterSettings, _))
            );
        on_gear.then(|| {
            MenuSpec::new(vec![
                MenuEntry::item(MENU_CENTER, "Reforge Center öffnen").icon('\u{E90F}'),
                MenuEntry::item(MENU_SETTINGS, "Windows-Einstellungen").icon('\u{E713}'),
            ])
        })
    }

    fn on_menu_choice(&mut self, _hwnd: HWND, id: usize) {
        match id {
            MENU_CENTER => self.execute_side_effect(SideEffect::OpenCenter, false),
            MENU_SETTINGS => {
                self.execute_side_effect(SideEffect::OpenSettings("ms-settings:"), false);
            }
            _ => {}
        }
    }

    fn on_copy_data(&mut self, hwnd: HWND, payload: &str) -> bool {
        match payload {
            "toggle" | "" => {
                // SAFETY: read-only visibility query on our own window.
                let visible = unsafe { IsWindowVisible(hwnd).as_bool() };
                if !self.options.resident {
                    close_window(hwnd);
                } else if visible {
                    self.hide_resident(hwnd);
                } else {
                    self.show_resident(hwnd);
                }
                true
            }
            "quit" => {
                close_window(hwnd);
                true
            }
            _ => false,
        }
    }

    fn on_user_message(
        &mut self,
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        _lp: LPARAM,
    ) -> Option<LRESULT> {
        match msg {
            WM_BRIGHTNESS_READY => {
                let value = if wp.0 == BRIGHTNESS_NONE_SENTINEL {
                    None
                } else {
                    Some((wp.0.min(100)) as u8)
                };
                self.brightness_done = true;
                self.state.apply_brightness_probe(value);
                sync_uia_mirror(&self.state);
                if self.state.main_page > 0 {
                    app::invalidate(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_SNAPSHOT_READY => {
                self.apply_refresh();
                sync_uia_mirror(&self.state);
                app::invalidate(hwnd);
                Some(LRESULT(0))
            }
            WM_HIDE_RESIDENT => {
                self.hide_resident(hwnd);
                Some(LRESULT(0))
            }
            WM_QUERY_PAINTS => Some(LRESULT(self.paints as isize)),
            // Alt+F4 hides a resident flyout instead of ending the process.
            WM_SYSCOMMAND if self.options.resident && (wp.0 & 0xfff0) == SC_CLOSE as usize => {
                self.hide_resident(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED | WM_CANCELMODE => {
                if self.state.dragging.is_some() {
                    self.state.end_drag();
                    self.flush_pending_drag_fx();
                    if msg == WM_LBUTTONUP || msg == WM_CANCELMODE {
                        // SAFETY: releases mouse capture acquired during slider drag.
                        unsafe {
                            let _ = ReleaseCapture();
                        }
                    }
                    app::invalidate(hwnd);
                    return Some(LRESULT(0));
                }
                None
            }
            _ => None,
        }
    }
}

/// Post a scalar notification to a window of ours from any thread.
fn post(hwnd_raw: usize, msg: u32, value: usize) {
    let target = HWND(hwnd_raw as *mut std::ffi::c_void);
    // SAFETY: posting a scalar message; Windows ignores it if the window has already closed.
    unsafe {
        if IsWindow(Some(target)).as_bool() {
            let _ = PostMessageW(Some(target), msg, WPARAM(value), LPARAM(0));
        }
    }
}

/// Hide at once (so the shell does not reactivate it) and close our own flyout.
fn close_window(hwnd: HWND) {
    // SAFETY: hides and asynchronously closes our own window.
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

fn launch_live_captions() -> Result<(), String> {
    Command::new("LiveCaptions.exe")
        .spawn()
        .map(|_| ())
        .or_else(|_| quick_settings::open_ms_settings("ms-settings:easeofaccess-closedcaptioning"))
}

fn launch_center() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().unwrap_or_else(|| Path::new("."));
    let candidate = dir.join("reforge-center.exe");
    let target = if candidate.exists() {
        candidate
    } else {
        data_dir().join("bin").join("reforge-center.exe")
    };
    Command::new(&target)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("{}: {e}", target.display()))
}

pub fn run(args: &[String]) -> R<()> {
    app::init_com();
    let has = |flag: &str| args.iter().any(|a| a == flag);

    if has("--toggle") || has("--quit") {
        let payload = if has("--quit") { "quit" } else { "toggle" };
        return if single::forward(CLASS_NAME, SINGLE_MAGIC, payload) {
            Ok(())
        } else {
            Err("no running ReforgeQuickSettings flyout accepted the message".into())
        };
    }

    if let Some(result) = crate::diag::run(args) {
        return result;
    }

    let options = Options {
        dry_run: has("--dry-run"),
        keep_open: has("--keep-open"),
        resident: has("--resident"),
    };
    // A second `--resident` start leaves the running one alone; a plain start toggles it.
    let message = if options.resident { "ping" } else { "toggle" };
    if options.resident {
        if window_exists() {
            return Ok(());
        }
    } else if single::forward(CLASS_NAME, SINGLE_MAGIC, message) {
        return Ok(());
    }

    let snap = quick_settings::query_snapshot();
    let spath = settings_path();
    let loaded: QsSettings = settings::load_json_or_default(&spath);
    let saver = (!options.dry_run).then(|| AsyncSaver::start_json("qs-save", spath));
    let win = AppWindow::create(
        build_config(!options.resident),
        QsHandler::new(snap, loaded, options, saver),
    )?;
    set_stock_border(win.hwnd());
    if options.resident {
        // Pre-warm: fonts, glyph caches and the first frame exist before the first toggle.
        let _ = win.paint_and_snapshot();
    }
    win.run();
    Ok(())
}

/// Whether a flyout window exists on this desktop.
pub(crate) fn find_window() -> Option<HWND> {
    let class: Vec<u16> = CLASS_NAME.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `class` is NUL-terminated and lives across the lookup.
    unsafe { FindWindowW(windows::core::PCWSTR(class.as_ptr()), None) }.ok()
}

fn window_exists() -> bool {
    find_window().is_some()
}
