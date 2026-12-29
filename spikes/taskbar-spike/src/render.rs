//! Offscreen dark Windows 11 taskbar renderer built on `reforge-ui` and `reforge-kit`.

use crate::layout::{
    ButtonKind, IconRgba, Rect, TaskbarConfig, TaskbarEntry, TaskbarLayout, compute_layout, spec,
};
use reforge_kit::{color::blend_rgb, draw, glyphs::Glyphs};
use reforge_ui::{Canvas, ModernText, TextRenderer, TextSurface};
use reforge_win::quick_settings::{NetKind, volume_glyph};

/// Dynamic right-tray data fed into each rendered taskbar frame.
#[derive(Clone, Debug)]
pub struct TrayRenderData {
    pub time_text: String,
    pub date_text: String,
    pub input_lang_code: String,
    pub net_connected: bool,
    pub net_kind: NetKind,
    pub volume_pct: u8,
    pub volume_muted: bool,
}

impl Default for TrayRenderData {
    fn default() -> Self {
        Self {
            time_text: "19:30".into(),
            date_text: "23.12.2026".into(),
            input_lang_code: "DEU".into(),
            net_connected: true,
            net_kind: NetKind::Ethernet,
            volume_pct: 50,
            volume_muted: false,
        }
    }
}

/// Reusable text and glyph caches so repeated paints avoid font creation overhead.
pub struct TaskbarRenderer {
    canvas: Canvas,
    clock_font: Option<ModernText>,
    clock_fallback: TextRenderer,
    glyphs_14: Glyphs,
    glyphs_12: Glyphs,
    glyphs_16: Glyphs,
}

impl TaskbarRenderer {
    pub fn new(width: i32, height: i32) -> Result<Self, String> {
        let canvas = Canvas::new(width.max(1), height.max(1))
            .map_err(|e| format!("Canvas::new({width}x{height}): {e}"))?;
        let clock_font = ModernText::new("Segoe UI Variable Text", 12.0)
            .ok()
            .or_else(|| ModernText::new("Segoe UI", 12.0).ok());
        let clock_fallback = TextRenderer::new("Segoe UI", 12);
        Ok(Self {
            canvas,
            clock_font,
            clock_fallback,
            glyphs_14: Glyphs::new(14),
            glyphs_12: Glyphs::new(12),
            glyphs_16: Glyphs::new(16),
        })
    }

    pub fn width(&self) -> i32 {
        self.canvas.width
    }

    pub fn height(&self) -> i32 {
        self.canvas.height
    }

    pub fn to_rgba(&self) -> Vec<u8> {
        self.canvas.to_rgba()
    }

    pub fn measure_text_w(&self, text: &str) -> i32 {
        if let Some(font) = self.clock_font.as_ref()
            && let Ok(w) = font.width(text)
        {
            return w.ceil() as i32;
        }
        self.clock_fallback.width(text)
    }

    pub fn measure_text_w_f32(&self, text: &str) -> f32 {
        if let Some(font) = self.clock_font.as_ref()
            && let Ok(w) = font.width(text)
        {
            return w;
        }
        self.clock_fallback.width(text) as f32
    }

    /// Paint the full taskbar surface, buttons, real icons, running pills, and tray cluster.
    pub fn render(
        &mut self,
        config: &TaskbarConfig,
        apps: &[TaskbarEntry],
        tray_data: &TrayRenderData,
    ) -> TaskbarLayout {
        let time_w = self.measure_text_w(&tray_data.time_text);
        let date_w = self.measure_text_w(&tray_data.date_text);
        let layout = compute_layout(config, apps, time_w.max(date_w));

        let w = self.canvas.width;
        let h = self.canvas.height;
        self.canvas.clear(spec::BG);
        // 1 px dark Fluent top border hairline separating taskbar from desktop/windows.
        self.canvas.fill_rect(0, 0, w, 1, spec::TOP_BORDER);

        for btn in &layout.buttons {
            let entry = if btn.kind == ButtonKind::App {
                apps.get(btn.index)
            } else {
                None
            };
            self.draw_button(btn, entry);
        }

        self.draw_tray(&layout, tray_data);

        // Keep unused height hint cleanly handled if custom taller bar is requested.
        let _ = h;
        layout
    }

    fn draw_button(&mut self, btn: &crate::layout::PlacedButton, entry: Option<&TaskbarEntry>) {
        let r = btn.rect;
        let mut bg = spec::BG;

        if btn.state.is_active() {
            bg = spec::ACTIVE_TILE_BG;
            draw::rounded_rect(
                &mut self.canvas,
                (r.x, r.y, r.right(), r.bottom()),
                bg,
                spec::BG,
            );
            draw_subtle_tile_border(&mut self.canvas, r, spec::ACTIVE_TILE_BORDER, spec::BG);
        }

        match btn.kind {
            ButtonKind::Start => draw_fluent_start_logo(&mut self.canvas, btn.icon_rect, bg),
            ButtonKind::Search => self.draw_search_glyph(btn.icon_rect, bg),
            ButtonKind::TaskView => draw_task_view_icon(&mut self.canvas, btn.icon_rect, bg),
            ButtonKind::App => {
                if let Some(icon) = entry.and_then(|e| e.icon.as_ref()) {
                    blit_icon_rgba(&mut self.canvas, btn.icon_rect.x, btn.icon_rect.y, icon, bg);
                } else {
                    draw_fallback_app_icon(&mut self.canvas, btn.icon_rect, bg);
                }
            }
        }

        if let Some(pill) = btn.pill_rect {
            let color = if btn.state.is_active() {
                spec::PILL_ACTIVE
            } else {
                spec::PILL_INACTIVE
            };
            draw_pill(&mut self.canvas, pill, color, bg);
        }
    }

    fn draw_search_glyph(&mut self, icon_rect: Rect, bg: u32) {
        let surface = solid_surface(bg);
        let gx = icon_rect.x + (icon_rect.w - 16) / 2;
        let gy = icon_rect.y + (icon_rect.h - 16) / 2;
        // Segoe Fluent Icons Search magnifying glass (\u{E721}), matching Win11 taskbar.
        self.glyphs_16.draw(
            &mut self.canvas,
            (gx, gy),
            "\u{E721}",
            spec::TEXT_PRIMARY,
            255,
            surface,
        );
    }

    fn draw_tray(&mut self, layout: &TaskbarLayout, tray_data: &TrayRenderData) {
        let tray = &layout.tray;
        let surface = solid_surface(spec::BG);

        // Overflow chevron (^)
        let cx = tray.overflow_chevron.x + (tray.overflow_chevron.w - 12) / 2;
        let cy = tray.overflow_chevron.y + (tray.overflow_chevron.h - 12) / 2;
        self.glyphs_12.draw(
            &mut self.canvas,
            (cx, cy),
            "\u{E70E}",
            spec::TEXT_PRIMARY,
            235,
            surface,
        );

        // Input language indicator (DEU / ENG)
        if let Some(lang_r) = tray.input_lang {
            let lw = self.measure_text_w_f32(&tray_data.input_lang_code);
            let lx = lang_r.x as f32 + (lang_r.w as f32 - lw) * 0.5;
            let ly = (lang_r.y + (lang_r.h - 15) / 2) as f32;
            self.draw_text_f32(
                lx,
                ly,
                &tray_data.input_lang_code,
                spec::TEXT_PRIMARY,
                surface,
            );
        }

        // Quick settings cluster (Network + Speaker)
        let qs = tray.quick_settings;
        let net_glyph = if !tray_data.net_connected {
            "\u{F384}" // NetworkOffline
        } else {
            match tray_data.net_kind {
                NetKind::Ethernet => "\u{E839}", // Ethernet
                NetKind::Wifi => "\u{E701}",     // Wifi
                NetKind::Other => "\u{E774}",    // Globe
            }
        };
        let vol_glyph = volume_glyph(tray_data.volume_pct, tray_data.volume_muted);
        let qy = qs.y + (qs.h - 14) / 2;
        self.glyphs_14.draw(
            &mut self.canvas,
            (qs.x + 8, qy),
            net_glyph,
            spec::TEXT_PRIMARY,
            245,
            surface,
        );
        self.glyphs_14.draw(
            &mut self.canvas,
            (qs.x + 28, qy),
            vol_glyph,
            spec::TEXT_PRIMARY,
            245,
            surface,
        );

        // Right-aligned German clock (HH:MM over DD.MM.YYYY)
        let cr = tray.clock;
        let right_edge = (cr.right() - spec::CLOCK_PADDING_X) as f32;
        let tw = self.measure_text_w_f32(&tray_data.time_text);
        let dw = self.measure_text_w_f32(&tray_data.date_text);
        self.draw_text_f32(
            (right_edge - tw).round(),
            (cr.y + 5) as f32,
            &tray_data.time_text,
            spec::TEXT_PRIMARY,
            surface,
        );
        self.draw_text_f32(
            (right_edge - dw).round(),
            (cr.y + 21) as f32,
            &tray_data.date_text,
            spec::TEXT_SECONDARY,
            surface,
        );

        // Notification bell
        let br = tray.notification_bell;
        let bx = br.x + (br.w - 14) / 2;
        let by = br.y + (br.h - 14) / 2;
        self.glyphs_14.draw(
            &mut self.canvas,
            (bx, by),
            "\u{EA8F}",
            spec::TEXT_PRIMARY,
            240,
            surface,
        );

        // Far-right Show Desktop sliver divider (1 px vertical rule).
        let sd = tray.show_desktop;
        self.canvas
            .fill_rect(sd.x, 14, 1, 20, spec::DESKTOP_DIVIDER);
    }

    fn draw_text_f32(&mut self, x: f32, y: f32, text: &str, color: u32, surface: TextSurface) {
        if let Some(font) = self.clock_font.as_ref()
            && font
                .draw_on_surface(&mut self.canvas, (x, y), text, color, 255, surface)
                .is_ok()
        {
            return;
        }
        self.clock_fallback.draw(
            self.canvas.hdc(),
            x.round() as i32,
            y.round() as i32,
            text,
            color,
        );
    }
}

fn solid_surface(bg: u32) -> TextSurface {
    TextSurface {
        premultiplied: bg,
        alpha: 255,
        backdrop: bg,
    }
}

/// Blit a straight-alpha RGBA icon onto the canvas blended over `bg`.
fn blit_icon_rgba(canvas: &mut Canvas, dst_x: i32, dst_y: i32, icon: &IconRgba, bg: u32) {
    let w = icon.width as i32;
    let h = icon.height as i32;
    for py in 0..h {
        for px in 0..w {
            let idx = ((py * w + px) * 4) as usize;
            let a = icon.pixels[idx + 3];
            if a == 0 {
                continue;
            }
            let rgb = (u32::from(icon.pixels[idx]) << 16)
                | (u32::from(icon.pixels[idx + 1]) << 8)
                | u32::from(icon.pixels[idx + 2]);
            if a == 255 {
                canvas.fill_rect(dst_x + px, dst_y + py, 1, 1, rgb);
            } else {
                let blended = blend_rgb(bg, rgb, f32::from(a) / 255.0);
                canvas.fill_rect(dst_x + px, dst_y + py, 1, 1, blended);
            }
        }
    }
}

/// Draw a 4-pane blue Fluent Windows Start logo (4x4 supersampled SDF rounded panes).
fn draw_fluent_start_logo(canvas: &mut Canvas, icon_rect: Rect, bg: u32) {
    let size = 20.0f32;
    let ox = icon_rect.x + (icon_rect.w - size as i32) / 2;
    let oy = icon_rect.y + (icon_rect.h - size as i32) / 2;
    let gap = 1.5f32;
    let pane = (size - gap) * 0.5;
    let radius = 1.4f32;

    let rects = [
        (0.0, 0.0, pane, pane),
        (pane + gap, 0.0, pane, pane),
        (0.0, pane + gap, pane, pane),
        (pane + gap, pane + gap, pane, pane),
    ];

    let samples = 4;
    for py in 0..20 {
        for px in 0..20 {
            let mut cov_sum = 0.0f32;
            for sy in 0..samples {
                let y = py as f32 + (sy as f32 + 0.5) / samples as f32;
                for sx in 0..samples {
                    let x = px as f32 + (sx as f32 + 0.5) / samples as f32;
                    let inside = rects.iter().any(|&(rx, ry, rw, rh)| {
                        rounded_box_sdf(x, y, rx, ry, rw, rh, radius) <= 0.0
                    });
                    if inside {
                        cov_sum += 1.0;
                    }
                }
            }
            let cov = cov_sum / (samples * samples) as f32;
            if cov <= 0.0 {
                continue;
            }
            // Diagonal Fluent cyan-to-azure gradient matching Windows 11 Start emblem.
            let t = ((px as f32 + py as f32) / 38.0).clamp(0.0, 1.0);
            let logo_rgb = blend_rgb(0x4dc4ff, 0x0b72d6, t);
            let out = blend_rgb(bg, logo_rgb, cov);
            canvas.fill_rect(ox + px, oy + py, 1, 1, out);
        }
    }
}

/// Draw a clean two-card Task View icon if enabled in config.
fn draw_task_view_icon(canvas: &mut Canvas, icon_rect: Rect, bg: u32) {
    let x = icon_rect.x + 3;
    let y = icon_rect.y + 5;
    draw::rounded_rect(canvas, (x, y, x + 13, y + 10), 0x808080, bg);
    draw::rounded_rect(canvas, (x + 1, y + 1, x + 12, y + 9), 0x2b2b2b, 0x808080);
    draw::rounded_rect(canvas, (x + 5, y + 4, x + 18, y + 14), 0xf2f2f2, bg);
    draw::rounded_rect(canvas, (x + 6, y + 5, x + 17, y + 13), 0x1c1c1c, 0xf2f2f2);
}

/// Draw a minimal placeholder badge when an app exposes no icon resource.
fn draw_fallback_app_icon(canvas: &mut Canvas, icon_rect: Rect, bg: u32) {
    draw::rounded_rect(
        canvas,
        (
            icon_rect.x + 2,
            icon_rect.y + 2,
            icon_rect.right() - 2,
            icon_rect.bottom() - 2,
        ),
        0x3c3c3c,
        bg,
    );
    draw::rounded_rect(
        canvas,
        (
            icon_rect.x + 7,
            icon_rect.y + 7,
            icon_rect.right() - 7,
            icon_rect.bottom() - 7,
        ),
        0x9e9e9e,
        0x3c3c3c,
    );
}

/// Draw a subtle 1 px top-edge / perimeter border on the active taskbar tile.
fn draw_subtle_tile_border(canvas: &mut Canvas, r: Rect, border: u32, behind: u32) {
    let soft = blend_rgb(behind, border, 0.55);
    canvas.fill_rect(r.x + 3, r.y, r.w - 6, 1, border);
    canvas.fill_rect(r.x + 3, r.bottom() - 1, r.w - 6, 1, soft);
    canvas.fill_rect(r.x, r.y + 3, 1, r.h - 6, soft);
    canvas.fill_rect(r.right() - 1, r.y + 3, 1, r.h - 6, soft);
}

/// Draw an anti-aliased horizontal capsule indicator pill (`h = 3 px`).
fn draw_pill(canvas: &mut Canvas, pill: Rect, color: u32, bg: u32) {
    let (x, y, w, h) = (pill.x, pill.y, pill.w, pill.h);
    if w <= 2 || h <= 0 {
        canvas.fill_rect(x, y, w, h, color);
        return;
    }
    canvas.fill_rect(x + 1, y, w - 2, h, color);
    let end_mid = blend_rgb(bg, color, 0.92);
    let end_cap = blend_rgb(bg, color, 0.45);
    for row in 0..h {
        let c = if row == 0 || row == h - 1 {
            end_cap
        } else {
            end_mid
        };
        canvas.fill_rect(x, y + row, 1, 1, c);
        canvas.fill_rect(x + w - 1, y + row, 1, 1, c);
    }
}

fn rounded_box_sdf(x: f32, y: f32, rx: f32, ry: f32, rw: f32, rh: f32, radius: f32) -> f32 {
    let cx = rx + rw * 0.5;
    let cy = ry + rh * 0.5;
    let qx = (x - cx).abs() - (rw * 0.5 - radius);
    let qy = (y - cy).abs() - (rh * 0.5 - radius);
    let out = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    out + inside - radius
}
