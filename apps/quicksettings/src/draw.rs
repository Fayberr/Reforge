//! Anti-aliased primitives of the flyout: window frame, tile pills, focus ring, sliders, pager.

use reforge_kit::color::{DirtyRect, blend_rgb};
use reforge_ui::{Canvas, TextSurface};

use crate::{state::slider_thumb_x, theme::QsTheme};

pub fn text_surface(bg: u32) -> TextSurface {
    TextSurface {
        premultiplied: bg,
        alpha: 255,
        backdrop: bg,
    }
}

#[inline]
fn blend_px(buf: &mut [u32], idx: usize, rgb: u32, cov: f32) {
    if cov <= 0.0 {
        return;
    }
    let dst = buf[idx] & 0x00ff_ffff;
    buf[idx] = blend_rgb(dst, rgb, cov.min(1.0));
}

/// Signed distance to a rounded rectangle with one radius per corner `[tl, tr, br, bl]`.
#[inline]
fn sdf(px: f32, py: f32, r: DirtyRect, radii: [f32; 4]) -> f32 {
    let (x0, y0, x1, y1) = (r.0 as f32, r.1 as f32, r.2 as f32, r.3 as f32);
    let hw = (x1 - x0) * 0.5;
    let hh = (y1 - y0) * 0.5;
    let (dx, dy) = (px - (x0 + hw), py - (y0 + hh));
    let radius = match (dx > 0.0, dy > 0.0) {
        (false, false) => radii[0],
        (true, false) => radii[1],
        (true, true) => radii[2],
        (false, true) => radii[3],
    }
    .min(hw)
    .min(hh)
    .max(0.0);
    let qx = dx.abs() - (hw - radius);
    let qy = dy.abs() - (hh - radius);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
}

fn clipped(canvas: &Canvas, rect: DirtyRect, clip: DirtyRect) -> DirtyRect {
    (
        rect.0.max(clip.0).max(0),
        rect.1.max(clip.1).max(0),
        rect.2.min(clip.2).min(canvas.width),
        rect.3.min(clip.3).min(canvas.height),
    )
}

/// Paint the flyout background: surface, dividers, footer band, 1 px border and rounded corners.
/// `grid_divider` is the rule between the tiles and the sliders (main view only).
pub fn window_frame(canvas: &mut Canvas, grid_divider: bool, clip: DirtyRect) {
    let (w, h) = (canvas.width, canvas.height);
    let full = (0, 0, w, h);
    let (x0, y0, x1, y1) = clipped(canvas, full, clip);
    let radii = [QsTheme::WINDOW_RADIUS; 4];
    let buf = canvas.pixels_mut();
    for y in y0..y1 {
        let base = if y == QsTheme::FOOTER_DIVIDER_Y {
            QsTheme::FOOTER_DIVIDER
        } else if y > QsTheme::FOOTER_DIVIDER_Y {
            QsTheme::FOOTER_BG
        } else if grid_divider && y == QsTheme::GRID_DIVIDER_Y {
            QsTheme::GRID_DIVIDER
        } else {
            QsTheme::SURFACE_BG
        };
        for x in x0..x1 {
            let d = sdf(x as f32 + 0.5, y as f32 + 0.5, full, radii);
            let outer = (0.5 - d).clamp(0.0, 1.0);
            let inner = (-0.5 - d).clamp(0.0, 1.0);
            let col = blend_rgb(QsTheme::OUTER_BORDER, base, inner);
            buf[(y * w + x) as usize] = blend_rgb(0, col, outer);
        }
    }
}

/// A filled rounded rectangle with a 1 px stroke whose top and bottom edges can differ.
#[derive(Clone, Copy)]
pub struct Pill {
    pub rect: DirtyRect,
    pub radius: f32,
    pub fill: u32,
    pub top: u32,
    pub side: u32,
    pub bottom: u32,
}

impl Pill {
    /// Same color all around (or no visible stroke when it equals `fill`).
    pub fn flat(rect: DirtyRect, radius: f32, fill: u32, stroke: u32) -> Self {
        Self {
            rect,
            radius,
            fill,
            top: stroke,
            side: stroke,
            bottom: stroke,
        }
    }

    pub fn draw(&self, canvas: &mut Canvas, clip: DirtyRect) {
        let (x0, y0, x1, y1) = clipped(canvas, self.rect, clip);
        let w = canvas.width;
        let buf = canvas.pixels_mut();
        for y in y0..y1 {
            let stroke = if y == self.rect.1 {
                self.top
            } else if y == self.rect.3 - 1 {
                self.bottom
            } else {
                self.side
            };
            for x in x0..x1 {
                let d = sdf(x as f32 + 0.5, y as f32 + 0.5, self.rect, [self.radius; 4]);
                let outer = (0.5 - d).clamp(0.0, 1.0);
                if outer <= 0.0 {
                    continue;
                }
                let inner = (-0.5 - d).clamp(0.0, 1.0);
                let col = blend_rgb(stroke, self.fill, inner);
                blend_px(buf, (y * w + x) as usize, col, outer);
            }
        }
    }
}

/// The 2 px white keyboard focus ring. `radii` are `[tl, tr, br, bl]` of its outer edge.
pub fn focus_ring(canvas: &mut Canvas, rect: DirtyRect, radii: [f32; 4]) {
    let all = (0, 0, canvas.width, canvas.height);
    let (x0, y0, x1, y1) = clipped(canvas, rect, all);
    let inner = (rect.0 + 2, rect.1 + 2, rect.2 - 2, rect.3 - 2);
    let inner_radii = radii.map(|r| (r - 2.0).max(0.0));
    let w = canvas.width;
    let buf = canvas.pixels_mut();
    for y in y0..y1 {
        for x in x0..x1 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let outer = (0.5 - sdf(px, py, rect, radii)).clamp(0.0, 1.0);
            let hole = (0.5 - sdf(px, py, inner, inner_radii)).clamp(0.0, 1.0);
            blend_px(buf, (y * w + x) as usize, QsTheme::FOCUS_RING, outer - hole);
        }
    }
}

pub fn circle(canvas: &mut Canvas, cx: f32, cy: f32, r: f32, rgb: u32) {
    let all = (0, 0, canvas.width, canvas.height);
    let around = (
        (cx - r - 1.0).floor() as i32,
        (cy - r - 1.0).floor() as i32,
        (cx + r + 1.0).ceil() as i32,
        (cy + r + 1.0).ceil() as i32,
    );
    let (x0, y0, x1, y1) = clipped(canvas, around, all);
    let w = canvas.width;
    let buf = canvas.pixels_mut();
    for y in y0..y1 {
        for x in x0..x1 {
            let d = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy) - r;
            blend_px(buf, (y * w + x) as usize, rgb, 0.5 - d);
        }
    }
}

pub fn soft_circle(canvas: &mut Canvas, cx: f32, cy: f32, r: f32, feather: f32, rgb: u32) {
    let half = feather.max(1.0) * 0.5;
    let all = (0, 0, canvas.width, canvas.height);
    let around = (
        (cx - r - half - 1.0).floor() as i32,
        (cy - r - half - 1.0).floor() as i32,
        (cx + r + half + 1.0).ceil() as i32,
        (cy + r + half + 1.0).ceil() as i32,
    );
    let (x0, y0, x1, y1) = clipped(canvas, around, all);
    let w = canvas.width;
    let buf = canvas.pixels_mut();
    for y in y0..y1 {
        for x in x0..x1 {
            let d = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy) - r;
            let cov = ((half - d) / (half * 2.0)).clamp(0.0, 1.0);
            blend_px(buf, (y * w + x) as usize, rgb, cov);
        }
    }
}

/// One slider as stock draws it: 4 px track, accent part up to the thumb, ring and accent dot
/// with stock's measured ~2 px radial anti-aliasing falloff.
pub fn slider(canvas: &mut Canvas, track: DirtyRect, pct: u8, enabled: bool, hover: f32) {
    let all = (0, 0, canvas.width, canvas.height);
    let (rest, fill) = if enabled {
        (QsTheme::SLIDER_TRACK, QsTheme::SLIDER_FILL)
    } else {
        (QsTheme::SLIDER_DISABLED, QsTheme::SLIDER_DISABLED)
    };
    Pill::flat(track, 2.0, rest, rest).draw(canvas, all);
    if !enabled {
        return;
    }
    let thumb_x = slider_thumb_x(track, pct);
    let fill_end = (thumb_x - 9).max(track.0);
    if fill_end > track.0 {
        let filled = (track.0, track.1, fill_end, track.3);
        Pill::flat(filled, 2.0, fill, fill).draw(canvas, all);
    }
    let cy = (track.1 + track.3) as f32 * 0.5;
    soft_circle(
        canvas,
        thumb_x as f32,
        cy,
        9.25,
        1.60,
        QsTheme::SLIDER_THUMB_RING,
    );
    soft_circle(
        canvas,
        thumb_x as f32,
        cy,
        5.05 + hover * 1.5,
        1.5,
        QsTheme::SLIDER_DOT,
    );
}

/// The small solid triangle of the pager, 8 px wide and 6 px tall. `down` points it down.
/// The half width of each row was read from the stock capture.
pub fn pager_triangle(canvas: &mut Canvas, cx: i32, top: i32, down: bool, rgb: u32) {
    const HALF: [f32; 6] = [3.9, 3.9, 3.33, 2.7, 1.9, 1.25];
    for (i, &half) in HALF.iter().enumerate() {
        let y = if down {
            top + i as i32
        } else {
            top + (HALF.len() - 1 - i) as i32
        };
        for x in cx - 4..cx + 4 {
            let cover = (x as f32 + 1.0).min(cx as f32 + half) - (x as f32).max(cx as f32 - half);
            let alpha = (cover.clamp(0.0, 1.0) * 255.0).round() as u8;
            canvas.blend_pixel(x, y, rgb, alpha);
        }
    }
}
