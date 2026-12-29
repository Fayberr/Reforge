//! The frame Windows 11 draws around its own flyouts and tooltips: rounded corners, a one pixel
//! translucent black rim and a small soft shadow under the panel.
//!
//! The shadow of a plain Win32 popup window (the one DWM adds to rounded windows) is several times
//! wider and darker than the one stock's XAML popups cast, and darkened the text around them.
//! So the panel is drawn into a per-pixel alpha window together with this frame instead.
//!
//! Measured on stock (2026-12-24, docs/experiments/popup-frame-2026-12-24.md), the same for
//! tooltips and context menus: about 20% black right under the edge, gone within 10 px, under 8%
//! beside it, almost nothing above it, and a rim of about 23% black.

/// Room the shadow needs around the panel.
pub const SHADOW_LEFT: i32 = 6;
pub const SHADOW_TOP: i32 = 3;
pub const SHADOW_RIGHT: i32 = 6;
pub const SHADOW_BOTTOM: i32 = 10;

/// Corner radius of a stock tooltip.
pub const TOOLTIP_RADIUS: i32 = 4;
/// Corner radius of a stock menu.
pub const MENU_RADIUS: i32 = 8;

const RIM_ALPHA: f32 = 0.23;
const SHADOW_ALPHA: f32 = 0.19;
const SHADOW_SIGMA: f32 = 3.0;
const SHADOW_DROP: f32 = 4.0;

/// A panel with its frame: premultiplied `0xAARRGGBB` pixels, top row first.
pub struct Framed {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
}

/// Cumulative normal distribution (Abramowitz and Stegun 7.1.26, good to 1e-5).
fn phi(x: f32) -> f32 {
    let z = x.abs() / std::f32::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.470_47 * z);
    let erf = 1.0 - t * (0.348_024_2 + t * (-0.095_879_8 + t * 0.747_855_6)) * (-z * z).exp();
    if x >= 0.0 {
        0.5 + 0.5 * erf
    } else {
        0.5 - 0.5 * erf
    }
}

/// Share of the shadow's blurred box that covers `at` on one axis.
fn spread(at: f32, from: f32, to: f32) -> f32 {
    phi((at - from) / SHADOW_SIGMA) - phi((at - to) / SHADOW_SIGMA)
}

/// How much of the pixel `(x, y)` lies inside the rounded box `(0, 0, w, h)` shrunk by `inset`.
fn coverage(x: i32, y: i32, w: i32, h: i32, radius: i32, inset: i32) -> f32 {
    let (x0, y0, x1, y1) = (inset, inset, w - inset, h - inset);
    if x < x0 || y < y0 || x >= x1 || y >= y1 {
        return 0.0;
    }
    let r = (radius - inset).max(0);
    let corner_x = if x < x0 + r {
        Some(x0 + r)
    } else if x >= x1 - r {
        Some(x1 - r)
    } else {
        None
    };
    let corner_y = if y < y0 + r {
        Some(y0 + r)
    } else if y >= y1 - r {
        Some(y1 - r)
    } else {
        None
    };
    let (Some(cx), Some(cy)) = (corner_x, corner_y) else {
        return 1.0;
    };
    let mut inside = 0;
    for sy in 0..4 {
        for sx in 0..4 {
            let dx = x as f32 + (sx as f32 + 0.5) / 4.0 - cx as f32;
            let dy = y as f32 + (sy as f32 + 0.5) / 4.0 - cy as f32;
            if dx * dx + dy * dy <= (r * r) as f32 {
                inside += 1;
            }
        }
    }
    inside as f32 / 16.0
}

/// Put the frame around the opaque panel `content` (`0x00RRGGBB`, `w` by `h`). The panel's outer
/// one pixel ring is replaced by the rim.
pub fn frame(content: &[u32], w: i32, h: i32, radius: i32) -> Framed {
    let width = w + SHADOW_LEFT + SHADOW_RIGHT;
    let height = h + SHADOW_TOP + SHADOW_BOTTOM;
    let columns: Vec<f32> = (0..width)
        .map(|x| spread((x - SHADOW_LEFT) as f32 + 0.5, 0.0, w as f32))
        .collect();
    let mut pixels = vec![0u32; (width.max(0) * height.max(0)) as usize];
    for (row, line) in pixels.chunks_mut(width.max(1) as usize).enumerate() {
        let y = row as i32 - SHADOW_TOP;
        let under = spread(y as f32 + 0.5, SHADOW_DROP, h as f32 + SHADOW_DROP) * SHADOW_ALPHA;
        for (column, pixel) in line.iter_mut().enumerate() {
            let x = column as i32 - SHADOW_LEFT;
            let shadow = under * columns[column];
            let outer = coverage(x, y, w, h, radius, 0);
            let inner = if outer > 0.0 {
                coverage(x, y, w, h, radius, 1)
            } else {
                0.0
            };
            let rim = 1.0 - (1.0 - RIM_ALPHA) * (1.0 - shadow);
            let alpha = inner + (outer - inner) * rim + (1.0 - outer) * shadow;
            let rgb = if inner > 0.0 {
                content.get((y * w + x) as usize).copied().unwrap_or(0)
            } else {
                0
            };
            let channel = |shift: u32| {
                ((((rgb >> shift) & 0xff) as f32 * inner).round() as u32).min(255) << shift
            };
            let a = (alpha * 255.0).round().clamp(0.0, 255.0) as u32;
            *pixel = a << 24 | channel(16) | channel(8) | channel(0);
        }
    }
    Framed {
        width,
        height,
        pixels,
    }
}

/// Show `canvas` framed in the layered window `hwnd`, its panel at screen `(left, top)`.
#[cfg(windows)]
pub fn present(
    hwnd: windows::Win32::Foundation::HWND,
    canvas: &reforge_ui::Canvas,
    (left, top): (i32, i32),
    radius: i32,
) -> bool {
    // Text drawn by GDI may still sit in its batch.
    reforge_win::frame::flush();
    let framed = frame(canvas.pixels(), canvas.width, canvas.height, radius);
    reforge_win::popup::present_layered(
        hwnd,
        (left - SHADOW_LEFT, top - SHADOW_TOP),
        (framed.width, framed.height),
        &framed.pixels,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: i32 = 92;
    const H: i32 = 32;

    fn alpha(f: &Framed, x: i32, y: i32) -> f32 {
        let at = (y + SHADOW_TOP) * f.width + x + SHADOW_LEFT;
        (f.pixels[at as usize] >> 24) as f32 / 255.0
    }

    #[test]
    fn the_shadow_is_as_small_as_stocks() {
        let f = frame(&vec![0x2e2e2e; (W * H) as usize], W, H, TOOLTIP_RADIUS);
        // Stock's values under, beside and above a tooltip, as black coverage.
        for (dy, stock) in [(0, 0.17), (2, 0.13), (4, 0.075), (6, 0.035)] {
            let ours = alpha(&f, W / 2, H + dy);
            assert!((ours - stock).abs() < 0.035, "below {dy}: {ours}");
        }
        for (dx, stock) in [(1, 0.077), (2, 0.056), (3, 0.032), (4, 0.018)] {
            let ours = alpha(&f, -dx, H / 2);
            assert!((ours - stock).abs() < 0.02, "beside {dx}: {ours}");
            assert_eq!(ours, alpha(&f, W - 1 + dx, H / 2));
        }
        assert!(alpha(&f, W / 2, -1) < 0.03);
        assert!(alpha(&f, W / 2, H + SHADOW_BOTTOM - 1) < 0.01);
        assert!(alpha(&f, -SHADOW_LEFT, H / 2) < 0.01);
    }

    #[test]
    fn the_panel_is_opaque_inside_a_translucent_rim() {
        let f = frame(&vec![0x2e2e2e; (W * H) as usize], W, H, TOOLTIP_RADIUS);
        let inside = ((10 + SHADOW_TOP) * f.width + 10 + SHADOW_LEFT) as usize;
        assert_eq!(f.pixels[inside], 0xff2e_2e2e);
        for (x, y) in [(W / 2, 0), (0, H / 2), (W - 1, H / 2), (W / 2, H - 1)] {
            let rim = alpha(&f, x, y);
            assert!((0.2..0.45).contains(&rim), "rim at {x},{y}: {rim}");
        }
        // The very corner is rounded away.
        assert!(alpha(&f, 0, 0) < 0.1);
        // Premultiplied: no channel may exceed the alpha.
        for p in &f.pixels {
            let a = p >> 24;
            assert!((p >> 16 & 0xff) <= a && (p >> 8 & 0xff) <= a && (p & 0xff) <= a);
        }
    }
}
