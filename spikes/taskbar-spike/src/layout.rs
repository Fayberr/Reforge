//! Portable taskbar geometry, state, formatting, and pixel-blending logic.
//!
//! Compiles and unit-tests on both Linux and Windows hosts with zero Win32 dependencies.

#![cfg_attr(not(windows), allow(dead_code))]

/// Default Windows 11 dark-mode taskbar dimensions and Fluent color tokens (0x00RRGGBB).
pub mod spec {
    /// Standard Windows 11 taskbar height at 100% scale (96 DPI).
    pub const HEIGHT: i32 = 48;
    /// Default primary monitor width for the spike reference canvas.
    pub const DEFAULT_WIDTH: i32 = 2560;
    /// Solid dark taskbar background (matches measured dark chrome token in Reforge).
    pub const BG: u32 = 0x1c1c1c;
    /// Top 1 px hairline divider separating the taskbar from desktop/maximized windows.
    pub const TOP_BORDER: u32 = 0x333333;
    /// Active (foreground) app tile background fill.
    pub const ACTIVE_TILE_BG: u32 = 0x2d2d2d;
    /// Subtle inner highlight border on the active app tile.
    pub const ACTIVE_TILE_BORDER: u32 = 0x3b3b3b;
    /// Active running-app indicator pill color (measured Win11 dark accent across Reforge).
    pub const PILL_ACTIVE: u32 = 0x4cc2ff;
    /// Inactive or minimized running-app indicator pill color.
    pub const PILL_INACTIVE: u32 = 0x9a9a9a;
    /// Primary text and icon ink on dark taskbar.
    pub const TEXT_PRIMARY: u32 = 0xffffff;
    /// Secondary ink (date line, muted glyphs).
    pub const TEXT_SECONDARY: u32 = 0xe4e4e4;
    /// Show Desktop divider line color on far right edge.
    pub const DESKTOP_DIVIDER: u32 = 0x3d3d3d;

    /// App button hit box width/height.
    pub const BUTTON_W: i32 = 40;
    pub const BUTTON_H: i32 = 40;
    /// Gap between adjacent center-cluster buttons (pitch = BUTTON_W + BUTTON_GAP = 44 px).
    pub const BUTTON_GAP: i32 = 4;
    /// Standard Windows 11 taskbar icon size at 100% scale.
    pub const ICON_SIZE: i32 = 24;
    /// Running indicator pill geometry relative to the taskbar top (y=0).
    pub const PILL_H: i32 = 3;
    pub const PILL_W_ACTIVE: i32 = 16;
    pub const PILL_W_INACTIVE: i32 = 6;

    /// Right-hand system tray item widths (at 100% scale).
    pub const SHOW_DESKTOP_W: i32 = 12;
    pub const BELL_W: i32 = 32;
    pub const CLOCK_PADDING_X: i32 = 8;
    pub const CLOCK_MIN_W: i32 = 72;
    pub const QUICK_SETTINGS_W: i32 = 52;
    pub const LANG_W: i32 = 36;
    pub const CHEVRON_W: i32 = 30;
    pub const TRAY_RIGHT_MARGIN: i32 = 0;
    pub const TRAY_ITEM_H: i32 = 40;
}

/// Integer rectangle `(x, y, w, h)` in taskbar-local pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn right(self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(self) -> i32 {
        self.y + self.h
    }
}

/// Taskbar button role in the center (or left-aligned) cluster.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Start,
    Search,
    TaskView,
    App,
}

/// Running state of an app button on the taskbar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RunState {
    #[default]
    PinnedIdle,
    RunningInactive,
    RunningMinimized,
    RunningActive,
}

impl RunState {
    pub const fn is_running(self) -> bool {
        !matches!(self, Self::PinnedIdle)
    }

    pub const fn is_active(self) -> bool {
        matches!(self, Self::RunningActive)
    }
}

/// Decoded 32-bit straight-alpha RGBA icon (row-major `w * h * 4`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconRgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// A taskbar item model before layout coordinates are assigned.
#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct TaskbarEntry {
    pub id: String,
    pub label: String,
    pub exe_stem: String,
    pub kind: Option<ButtonKind>,
    pub pinned: bool,
    pub window_count: usize,
    pub state: RunState,
    pub icon: Option<IconRgba>,
}

/// Positioned button in taskbar-local coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedButton {
    pub index: usize,
    pub kind: ButtonKind,
    pub rect: Rect,
    pub icon_rect: Rect,
    pub pill_rect: Option<Rect>,
    pub state: RunState,
    pub window_count: usize,
}

/// Positioned system tray regions on the right edge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayLayout {
    pub overflow_chevron: Rect,
    pub input_lang: Option<Rect>,
    pub quick_settings: Rect,
    pub clock: Rect,
    pub notification_bell: Rect,
    pub show_desktop: Rect,
    pub left_edge: i32,
}

/// Configuration flags mirroring Windows `HKCU\...\Explorer\Advanced` & `Search`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskbarConfig {
    pub centered: bool,
    pub show_search_icon: bool,
    pub show_task_view: bool,
    pub show_input_lang: bool,
    pub auto_hide: bool,
    pub width: i32,
    pub height: i32,
}

impl Default for TaskbarConfig {
    fn default() -> Self {
        Self {
            centered: true,
            show_search_icon: true,
            show_task_view: false,
            show_input_lang: true,
            auto_hide: false,
            width: spec::DEFAULT_WIDTH,
            height: spec::HEIGHT,
        }
    }
}

/// Full computed taskbar layout for a single frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskbarLayout {
    pub bar_rect: Rect,
    pub buttons: Vec<PlacedButton>,
    pub overflow_app_count: usize,
    pub tray: TrayLayout,
}

/// Compute the right-hand system tray rects from right to left.
pub fn compute_tray_layout(config: &TaskbarConfig, clock_text_w: i32) -> TrayLayout {
    let h = config.height.max(spec::HEIGHT);
    let item_y = ((h - spec::TRAY_ITEM_H) / 2).max(1);
    let item_h = spec::TRAY_ITEM_H.min(h - 2);
    let mut cursor_right = config.width - spec::TRAY_RIGHT_MARGIN;

    let show_desktop = Rect::new(
        cursor_right - spec::SHOW_DESKTOP_W,
        0,
        spec::SHOW_DESKTOP_W,
        h,
    );
    cursor_right = show_desktop.x;

    let notification_bell = Rect::new(cursor_right - spec::BELL_W, item_y, spec::BELL_W, item_h);
    cursor_right = notification_bell.x;

    let clock_w = (clock_text_w + spec::CLOCK_PADDING_X * 2).max(spec::CLOCK_MIN_W);
    let clock = Rect::new(cursor_right - clock_w, item_y, clock_w, item_h);
    cursor_right = clock.x;

    let quick_settings = Rect::new(
        cursor_right - spec::QUICK_SETTINGS_W,
        item_y,
        spec::QUICK_SETTINGS_W,
        item_h,
    );
    cursor_right = quick_settings.x;

    let input_lang = if config.show_input_lang {
        let r = Rect::new(cursor_right - spec::LANG_W, item_y, spec::LANG_W, item_h);
        cursor_right = r.x;
        Some(r)
    } else {
        None
    };

    let overflow_chevron = Rect::new(
        cursor_right - spec::CHEVRON_W,
        item_y,
        spec::CHEVRON_W,
        item_h,
    );
    cursor_right = overflow_chevron.x;

    TrayLayout {
        overflow_chevron,
        input_lang,
        quick_settings,
        clock,
        notification_bell,
        show_desktop,
        left_edge: cursor_right,
    }
}

/// Compute the running-indicator pill centered at the bottom of `btn`.
pub fn pill_rect_for(btn: Rect, state: RunState) -> Option<Rect> {
    let w = match state {
        RunState::PinnedIdle => return None,
        RunState::RunningActive => spec::PILL_W_ACTIVE,
        RunState::RunningInactive | RunState::RunningMinimized => spec::PILL_W_INACTIVE,
    };
    let x = btn.x + (btn.w - w) / 2;
    let y = (btn.bottom() - 4).clamp(0, spec::HEIGHT - spec::PILL_H);
    Some(Rect::new(x, y, w, spec::PILL_H))
}

/// Build the full layout for the taskbar buttons and right-side system tray.
///
/// Honors centering (`config.centered`), shifts left smoothly if the centered cluster would
/// collide with the system tray, and reports `overflow_app_count` if even left-aligned buttons
/// exceed the available bar width.
pub fn compute_layout(
    config: &TaskbarConfig,
    apps: &[TaskbarEntry],
    clock_text_w: i32,
) -> TaskbarLayout {
    let tray = compute_tray_layout(config, clock_text_w);
    let h = config.height.max(spec::HEIGHT);
    let btn_y = ((h - spec::BUTTON_H) / 2).max(1);
    let btn_h = spec::BUTTON_H.min(h - 2);
    let pitch = spec::BUTTON_W + spec::BUTTON_GAP;

    let mut kinds: Vec<(Option<usize>, ButtonKind, RunState, usize)> = Vec::new();
    kinds.push((None, ButtonKind::Start, RunState::PinnedIdle, 0));
    if config.show_search_icon {
        kinds.push((None, ButtonKind::Search, RunState::PinnedIdle, 0));
    }
    if config.show_task_view {
        kinds.push((None, ButtonKind::TaskView, RunState::PinnedIdle, 0));
    }
    let fixed_count = kinds.len();
    for (idx, app) in apps.iter().enumerate() {
        kinds.push((Some(idx), ButtonKind::App, app.state, app.window_count));
    }

    let safe_margin_x = 8;
    let max_right = (tray.left_edge - safe_margin_x).max(safe_margin_x);
    let avail_w = (max_right - safe_margin_x).max(0);
    let max_slots = if avail_w >= spec::BUTTON_W {
        ((avail_w + spec::BUTTON_GAP) / pitch) as usize
    } else {
        0
    };

    let visible_total = kinds.len().min(max_slots);
    let visible_apps = visible_total.saturating_sub(fixed_count);
    let overflow_app_count = apps.len().saturating_sub(visible_apps);
    kinds.truncate(visible_total);

    let cluster_w = if kinds.is_empty() {
        0
    } else {
        kinds.len() as i32 * spec::BUTTON_W + (kinds.len() as i32 - 1) * spec::BUTTON_GAP
    };

    let start_x = if config.centered {
        let centered_x = (config.width - cluster_w) / 2;
        let clamped_right = centered_x.min(max_right - cluster_w);
        clamped_right.max(safe_margin_x)
    } else {
        safe_margin_x
    };

    let mut buttons = Vec::with_capacity(kinds.len());
    for (slot_i, (app_idx, kind, state, window_count)) in kinds.into_iter().enumerate() {
        let x = start_x + slot_i as i32 * pitch;
        let rect = Rect::new(x, btn_y, spec::BUTTON_W, btn_h);
        let icon_rect = Rect::new(
            x + (spec::BUTTON_W - spec::ICON_SIZE) / 2,
            btn_y + (btn_h - spec::ICON_SIZE) / 2,
            spec::ICON_SIZE,
            spec::ICON_SIZE,
        );
        let pill_rect = pill_rect_for(rect, state);
        buttons.push(PlacedButton {
            index: app_idx.unwrap_or(slot_i),
            kind,
            rect,
            icon_rect,
            pill_rect,
            state,
            window_count,
        });
    }

    TaskbarLayout {
        bar_rect: Rect::new(0, 0, config.width, h),
        buttons,
        overflow_app_count,
        tray,
    }
}

/// Format local clock time and German date (`HH:MM`, `DD.MM.YYYY`).
pub fn format_german_clock(
    hour: u16,
    minute: u16,
    day: u16,
    month: u16,
    year: u16,
) -> (String, String) {
    (
        format!("{hour:02}:{minute:02}"),
        format!("{day:02}.{month:02}.{year:04}"),
    )
}

/// Map a Windows primary LANGID (low 10 bits of `HKL`) to the 3-letter taskbar language code.
pub fn lang_id_to_code(lang_id: u16) -> &'static str {
    match lang_id & 0x03ff {
        0x07 => "DEU",
        0x09 => "ENG",
        0x0c => "FRA",
        0x0a => "ESP",
        0x10 => "ITA",
        0x13 => "NLD",
        0x15 => "POL",
        0x16 => "POR",
        0x19 => "RUS",
        0x11 => "JPN",
        0x12 => "KOR",
        0x04 => "CHS",
        _ => "INT",
    }
}

/// Normalize a shortcut or executable name for matching running windows to pinned shortcuts.
pub fn normalize_app_key(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    let trimmed = lower
        .strip_suffix(".exe")
        .or_else(|| lower.strip_suffix(".lnk"))
        .unwrap_or(&lower);
    trimmed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

/// Merge pinned shortcuts with running windows (Windows 11 combined taskbar grouping).
///
/// Running windows matching a pinned item by normalized exe stem or display label attach to that
/// pin (promoting its `RunState` and incrementing `window_count`). Non-pinned running windows are
/// appended after the pins, preserving encounter order per unique exe key.
pub fn merge_pins_and_windows(
    mut pins: Vec<TaskbarEntry>,
    running: Vec<TaskbarEntry>,
) -> Vec<TaskbarEntry> {
    for w in running {
        let win_key = normalize_app_key(&w.exe_stem);
        let win_label_key = normalize_app_key(&w.label);
        let matched = pins.iter_mut().find(|p| {
            let pk = normalize_app_key(&p.exe_stem);
            let pl = normalize_app_key(&p.label);
            (!win_key.is_empty() && !pk.is_empty() && (pk == win_key || pl == win_key))
                || (!win_label_key.is_empty() && !pl.is_empty() && pl == win_label_key)
                || (pk.contains("explorer") && win_key == "explorer")
        });

        if let Some(target) = matched {
            target.window_count += w.window_count.max(1);
            target.state = promote_state(target.state, w.state);
            if target.icon.is_none() {
                target.icon = w.icon;
            }
        } else {
            let mut item = w;
            item.pinned = false;
            item.window_count = item.window_count.max(1);
            if !item.state.is_running() {
                item.state = RunState::RunningInactive;
            }
            pins.push(item);
        }
    }
    pins
}

fn promote_state(current: RunState, incoming: RunState) -> RunState {
    match (current, incoming) {
        (RunState::RunningActive, _) | (_, RunState::RunningActive) => RunState::RunningActive,
        (RunState::RunningInactive, _) | (_, RunState::RunningInactive) => {
            RunState::RunningInactive
        }
        (RunState::RunningMinimized, _) | (_, RunState::RunningMinimized) => {
            RunState::RunningMinimized
        }
        _ => RunState::PinnedIdle,
    }
}

/// Downsample or copy a straight-alpha RGBA image to `dst_w x dst_h` using box averaging.
pub fn resize_rgba_box(src: &IconRgba, dst_w: u32, dst_h: u32) -> IconRgba {
    if src.width == dst_w && src.height == dst_h {
        return src.clone();
    }
    if src.width == 0 || src.height == 0 || dst_w == 0 || dst_h == 0 {
        return IconRgba {
            width: dst_w,
            height: dst_h,
            pixels: vec![0; (dst_w * dst_h * 4) as usize],
        };
    }

    let mut out = vec![0u8; (dst_w * dst_h * 4) as usize];
    for dy in 0..dst_h {
        let sy0 = (dy as f32 * src.height as f32) / dst_h as f32;
        let sy1 = ((dy + 1) as f32 * src.height as f32) / dst_h as f32;
        let y_start = sy0.floor() as u32;
        let y_end = (sy1.ceil() as u32).min(src.height);

        for dx in 0..dst_w {
            let sx0 = (dx as f32 * src.width as f32) / dst_w as f32;
            let sx1 = ((dx + 1) as f32 * src.width as f32) / dst_w as f32;
            let x_start = sx0.floor() as u32;
            let x_end = (sx1.ceil() as u32).min(src.width);

            let (mut sum_r, mut sum_g, mut sum_b, mut sum_a, mut total_w) =
                (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for sy in y_start..y_end {
                let wy = (sy1.min((sy + 1) as f32) - sy0.max(sy as f32)).max(0.0);
                for sx in x_start..x_end {
                    let wx = (sx1.min((sx + 1) as f32) - sx0.max(sx as f32)).max(0.0);
                    let w = wx * wy;
                    let idx = ((sy * src.width + sx) * 4) as usize;
                    let a = src.pixels[idx + 3] as f32 / 255.0;
                    // Premultiply during filtering so transparent fringes do not bleed dark halos.
                    sum_r += src.pixels[idx] as f32 * a * w;
                    sum_g += src.pixels[idx + 1] as f32 * a * w;
                    sum_b += src.pixels[idx + 2] as f32 * a * w;
                    sum_a += a * w;
                    total_w += w;
                }
            }

            let dst_idx = ((dy * dst_w + dx) * 4) as usize;
            if total_w > 0.0 && sum_a > 1e-5 {
                let a_out = (sum_a / total_w).clamp(0.0, 1.0);
                out[dst_idx] = (sum_r / sum_a).round().clamp(0.0, 255.0) as u8;
                out[dst_idx + 1] = (sum_g / sum_a).round().clamp(0.0, 255.0) as u8;
                out[dst_idx + 2] = (sum_b / sum_a).round().clamp(0.0, 255.0) as u8;
                out[dst_idx + 3] = (a_out * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    IconRgba {
        width: dst_w,
        height: dst_h,
        pixels: out,
    }
}

/// Summary metrics comparing two same-size RGB/RGBA buffers over a sub-rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiffStats {
    pub total_px: usize,
    pub diff_gt8_px: usize,
    pub diff_gt8_pct: f64,
    pub mae: f64,
}

/// Compute mean absolute channel error and `> 8` max-channel diff percentage over `rect`.
pub fn diff_rgba_region(
    a: &[u8],
    b: &[u8],
    stride_px: usize,
    height_px: usize,
    rect: Rect,
) -> DiffStats {
    let x0 = rect.x.max(0) as usize;
    let y0 = rect.y.max(0) as usize;
    let x1 = rect.right().max(0).min(stride_px as i32) as usize;
    let y1 = rect.bottom().max(0).min(height_px as i32) as usize;
    if x0 >= x1 || y0 >= y1 {
        return DiffStats {
            total_px: 0,
            diff_gt8_px: 0,
            diff_gt8_pct: 0.0,
            mae: 0.0,
        };
    }

    let mut total = 0usize;
    let mut gt8 = 0usize;
    let mut abs_sum = 0u64;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = (y * stride_px + x) * 4;
            let dr = (a[idx] as i32 - b[idx] as i32).unsigned_abs();
            let dg = (a[idx + 1] as i32 - b[idx + 1] as i32).unsigned_abs();
            let db = (a[idx + 2] as i32 - b[idx + 2] as i32).unsigned_abs();
            if dr.max(dg).max(db) > 8 {
                gt8 += 1;
            }
            abs_sum += (dr + dg + db) as u64;
            total += 1;
        }
    }

    DiffStats {
        total_px: total,
        diff_gt8_px: gt8,
        diff_gt8_pct: gt8 as f64 * 100.0 / total as f64,
        mae: abs_sum as f64 / (total as f64 * 3.0),
    }
}

/// Write an RGBA buffer as a PNG file.
pub fn write_png(
    path: &std::path::Path,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {e}"))?;
    }
    let file =
        std::fs::File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let writer = std::io::BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder
        .write_header()
        .map_err(|e| format!("png header: {e}"))?;
    png_writer
        .write_image_data(rgba)
        .map_err(|e| format!("png data: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_apps(n: usize) -> Vec<TaskbarEntry> {
        (0..n)
            .map(|i| TaskbarEntry {
                id: format!("app-{i}"),
                label: format!("App {i}"),
                exe_stem: format!("app{i}"),
                kind: Some(ButtonKind::App),
                pinned: true,
                window_count: usize::from(i < 2),
                state: match i {
                    0 => RunState::RunningActive,
                    1 => RunState::RunningInactive,
                    _ => RunState::PinnedIdle,
                },
                icon: None,
            })
            .collect()
    }

    #[test]
    fn centered_layout_is_horizontally_symmetric_on_2560x48() {
        let cfg = TaskbarConfig::default();
        let apps = sample_apps(14);
        let layout = compute_layout(&cfg, &apps, 64);

        assert_eq!(layout.overflow_app_count, 0);
        // Start + Search + 14 apps = 16 buttons.
        assert_eq!(layout.buttons.len(), 16);
        assert_eq!(layout.buttons[0].kind, ButtonKind::Start);
        assert_eq!(layout.buttons[1].kind, ButtonKind::Search);

        let left = layout.buttons.first().unwrap().rect.x;
        let right = layout.buttons.last().unwrap().rect.right();
        let center_x = (left + right) / 2;
        assert!((center_x - 1280).abs() <= 1, "center_x={center_x}");
        assert!(right < layout.tray.left_edge);
    }

    #[test]
    fn pill_geometry_matches_active_inactive_and_idle() {
        let btn = Rect::new(100, 4, 40, 40);
        assert_eq!(pill_rect_for(btn, RunState::PinnedIdle), None);

        let inactive = pill_rect_for(btn, RunState::RunningInactive).unwrap();
        assert_eq!(inactive.w, 6);
        assert_eq!(inactive.h, 3);
        assert_eq!(inactive.x, 117);
        assert_eq!(inactive.y, 40);

        let active = pill_rect_for(btn, RunState::RunningActive).unwrap();
        assert_eq!(active.w, 16);
        assert_eq!(active.h, 3);
        assert_eq!(active.x, 112);
        assert_eq!(active.y, 40);

        let minimized = pill_rect_for(btn, RunState::RunningMinimized).unwrap();
        assert_eq!(minimized, inactive);
    }

    #[test]
    fn right_tray_items_are_contiguous_and_right_anchored() {
        let cfg = TaskbarConfig::default();
        let tray = compute_tray_layout(&cfg, 62);
        assert_eq!(tray.show_desktop.right(), 2560);
        assert_eq!(tray.notification_bell.right(), tray.show_desktop.x);
        assert_eq!(tray.clock.right(), tray.notification_bell.x);
        assert_eq!(tray.quick_settings.right(), tray.clock.x);
        let lang = tray.input_lang.unwrap();
        assert_eq!(lang.right(), tray.quick_settings.x);
        assert_eq!(tray.overflow_chevron.right(), lang.x);
        assert_eq!(tray.left_edge, tray.overflow_chevron.x);
        assert!(tray.clock.w >= 72);
    }

    #[test]
    fn narrow_width_shifts_left_and_reports_overflow() {
        let cfg = TaskbarConfig {
            width: 500,
            ..TaskbarConfig::default()
        };
        let apps = sample_apps(14);
        let layout = compute_layout(&cfg, &apps, 64);

        assert!(layout.overflow_app_count > 0);
        let last = layout.buttons.last().unwrap().rect.right();
        assert!(last <= layout.tray.left_edge - 8);
        assert_eq!(
            layout.buttons.len() + layout.overflow_app_count,
            2 + apps.len()
        );
    }

    #[test]
    fn german_clock_and_lang_codes_format_cleanly() {
        assert_eq!(
            format_german_clock(9, 5, 3, 4, 2026),
            ("09:05".to_string(), "03.04.2026".to_string())
        );
        assert_eq!(
            format_german_clock(19, 32, 23, 12, 2026),
            ("19:32".to_string(), "23.12.2026".to_string())
        );
        assert_eq!(lang_id_to_code(0x0407), "DEU");
        assert_eq!(lang_id_to_code(0x0409), "ENG");
        assert_eq!(lang_id_to_code(0x040c), "FRA");
    }

    #[test]
    fn merge_pins_attaches_running_windows_and_appends_unpinned() {
        let pins = vec![
            TaskbarEntry {
                id: "pin-explorer".into(),
                label: "File Explorer".into(),
                exe_stem: "explorer".into(),
                pinned: true,
                state: RunState::PinnedIdle,
                ..Default::default()
            },
            TaskbarEntry {
                id: "pin-vscode".into(),
                label: "Visual Studio Code".into(),
                exe_stem: "code".into(),
                pinned: true,
                state: RunState::PinnedIdle,
                ..Default::default()
            },
        ];
        let running = vec![
            TaskbarEntry {
                id: "win-1".into(),
                label: "Start - Datei-Explorer".into(),
                exe_stem: "explorer.exe".into(),
                window_count: 1,
                state: RunState::RunningActive,
                ..Default::default()
            },
            TaskbarEntry {
                id: "win-2".into(),
                label: "Dokumente".into(),
                exe_stem: "explorer.exe".into(),
                window_count: 1,
                state: RunState::RunningInactive,
                ..Default::default()
            },
            TaskbarEntry {
                id: "win-3".into(),
                label: "Eingabeaufforderung".into(),
                exe_stem: "cmd.exe".into(),
                window_count: 1,
                state: RunState::RunningMinimized,
                ..Default::default()
            },
        ];

        let merged = merge_pins_and_windows(pins, running);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].window_count, 2);
        assert_eq!(merged[0].state, RunState::RunningActive);
        assert_eq!(merged[1].window_count, 0);
        assert_eq!(merged[1].state, RunState::PinnedIdle);
        assert!(!merged[2].pinned);
        assert_eq!(merged[2].exe_stem, "cmd.exe");
        assert_eq!(merged[2].state, RunState::RunningMinimized);
    }

    #[test]
    fn box_resize_preserves_solid_color_and_alpha() {
        let src = IconRgba {
            width: 4,
            height: 4,
            pixels: [76u8, 194, 255, 255].repeat(16),
        };
        let dst = resize_rgba_box(&src, 2, 2);
        assert_eq!(dst.pixels.len(), 16);
        assert_eq!(&dst.pixels[0..4], &[76, 194, 255, 255]);
    }

    #[test]
    fn source_contains_no_em_dashes() {
        let files = [
            include_str!("layout.rs"),
            include_str!("main.rs"),
            include_str!("render.rs"),
            include_str!("win.rs"),
        ];
        for src in files {
            assert!(!src.contains('\u{2014}'), "em-dash found in taskbar spike");
        }
    }
}
