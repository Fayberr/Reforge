//! Backgrounds of the address and search fields: rounded rectangles whose corner anti-aliasing is
//! the rule measured from the reference (docs/experiments/chrome-parity.md): 4x4 samples per pixel,
//! a rounded rectangle plus an inner fill. Coordinates count from a top-left corner, the other three
//! corners mirror it.

/// Every partly covered pixel of a corner lies in a block of this side.
pub const CORNER: i32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Address,
    Search,
}

/// The share of pixel (x, y) covered by a rectangle that starts `inset` pixels in from the corner
/// and is rounded with `radius`. The 4x4 samples sit at `(k + phase) / 4` inside the pixel.
fn covered(x: i32, y: i32, inset: f32, radius: f32, phase: f32) -> f32 {
    let mut inside = 0;
    for j in 0..4 {
        for i in 0..4 {
            let sx = x as f32 + (i as f32 + phase) / 4.0 - inset;
            let sy = y as f32 + (j as f32 + phase) / 4.0 - inset;
            let (dx, dy) = ((radius - sx).max(0.0), (radius - sy).max(0.0));
            inside += u32::from(sx >= 0.0 && sy >= 0.0 && dx * dx + dy * dy <= radius * radius);
        }
    }
    inside as f32 / 16.0
}

/// How much of the field color pixel (x, y) of a corner gets: 0 is the background behind the
/// field, 1 the field. The search field's two translucent layers overlap, so it can exceed 1.
pub fn corner_coverage(field: Field, x: i32, y: i32) -> f32 {
    match field {
        Field::Address => covered(x, y, 0.0, 5.04, 0.5).max(covered(x, y, 1.0, 0.5, 0.5)),
        Field::Search => {
            let ring = (covered(x, y, 0.0, 4.48, 0.75) - covered(x, y, 0.5, 0.0, 0.75)).max(0.0);
            let inner = covered(x, y, 0.5, 3.0, 0.75);
            // Two layers of the same white at the field's alpha (13 of 224 over the background).
            ring + inner - ring * inner * 13.0 / 224.0
        }
    }
}

#[cfg_attr(not(windows), allow(unused_imports))]
pub use reforge_kit::color::mix;

/// The "This PC" monitor in front of the breadcrumb, in pixels of its 16 x 15 box.
pub const MONITOR_SIZE: (i32, i32) = (16, 15);
/// White at this opacity, on the field material.
pub const MONITOR_OPACITY: u8 = 200;

/// Is the point inside the rectangle (left, top, right, bottom) with this corner radius?
fn in_rounded((x, y): (f32, f32), (l, t, r, b): (f32, f32, f32, f32), radius: f32) -> bool {
    let dx = (l + radius - x).max(x - (r - radius)).max(0.0);
    let dy = (t + radius - y).max(y - (b - radius)).max(0.0);
    x >= l && x < r && y >= t && y < b && dx * dx + dy * dy <= radius * radius
}

/// Coverage (0..=255) of pixel (x, y) of the monitor, 8 x 8 samples. No glyph of the installed
/// icon fonts has these pixels, so the shape is described here: a 1.25 px screen ring, two posts
/// and a base, fitted to the capture.
pub fn monitor_coverage(x: i32, y: i32) -> u8 {
    let mut inside = 0u32;
    for j in 0..8 {
        for i in 0..8 {
            let p = (
                x as f32 + (i as f32 + 0.5) / 8.0,
                y as f32 + (j as f32 + 0.5) / 8.0,
            );
            // Outer and inner corner radius of the screen's top and bottom halves.
            let (outer, inner) = if p.1 < 6.0 {
                (2.5625, 1.375)
            } else {
                (2.3125, 1.375)
            };
            let screen = in_rounded(p, (0.625, 0.0, 15.375, 12.25), outer)
                && !in_rounded(p, (1.875, 1.25, 14.125, 11.125), inner);
            let posts = [5.5, 9.25]
                .iter()
                .any(|&l| in_rounded(p, (l, 11.5, l + 1.25, 13.7), 0.0));
            let base = in_rounded(p, (3.375, 13.5, 12.625, 14.75), 0.0);
            inside += u32::from(screen || posts || base);
        }
    }
    ((inside * 255 + 32) / 64) as u8
}

/// Paint the monitor with its box at (x0, y0) on a field whose color there is `behind`.
#[cfg(windows)]
pub fn paint_monitor(canvas: &mut reforge_ui::Canvas, (x0, y0): (i32, i32), behind: u32) {
    // Computed once: hover fades repaint the address bar many times a second.
    const WIDTH: usize = MONITOR_SIZE.0 as usize;
    const HEIGHT: usize = MONITOR_SIZE.1 as usize;
    static MASK: std::sync::OnceLock<[[u8; WIDTH]; HEIGHT]> = std::sync::OnceLock::new();
    let mask = MASK.get_or_init(|| {
        std::array::from_fn(|y| std::array::from_fn(|x| monitor_coverage(x as i32, y as i32)))
    });
    let material = crate::strip_surfaces::FIELD;
    for (y, row) in (0..).zip(mask) {
        for (x, &coverage) in (0..).zip(row) {
            if coverage == 0 {
                continue;
            }
            let rgb = if behind == material.background() {
                material.blend(coverage, 0xffffff, MONITOR_OPACITY)
            } else {
                let alpha = f32::from(coverage) * f32::from(MONITOR_OPACITY) / (255.0 * 255.0);
                mix(behind, 0xffffff, alpha)
            };
            canvas.fill_rect(x0 + x, y0 + y, 1, 1, rgb);
        }
    }
}

/// Paint the field over `behind`, which already fills the area around it.
#[cfg(windows)]
pub fn paint(
    canvas: &mut reforge_ui::Canvas,
    (x0, y0, x1, y1): (i32, i32, i32, i32),
    field: Field,
    fill: u32,
    behind: u32,
) {
    canvas.fill_rect(x0, y0, x1 - x0, y1 - y0, fill);
    for j in 0..CORNER.min(y1 - y0) {
        for i in 0..CORNER.min(x1 - x0) {
            let coverage = corner_coverage(field, i, j);
            if coverage == 1.0 {
                continue;
            }
            let rgb = mix(behind, fill, coverage);
            for (x, y) in [
                (x0 + i, y0 + j),
                (x1 - 1 - i, y0 + j),
                (x0 + i, y1 - 1 - j),
                (x1 - 1 - i, y1 - 1 - j),
            ] {
                canvas.fill_rect(x, y, 1, 1, rgb);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gray levels of a corner over 0x1f with field color 0x2c.
    fn levels(field: Field) -> [[u32; 5]; 4] {
        let painted = levels_at(field);
        std::array::from_fn(|y| std::array::from_fn(|x| painted(x as i32, y as i32)))
    }

    fn levels_at(field: Field) -> impl Fn(i32, i32) -> u32 {
        move |x, y| mix(0x1f1f1f, 0x2c2c2c, corner_coverage(field, x, y)) & 255
    }

    #[test]
    fn address_corner_levels() {
        assert_eq!(
            levels(Field::Address),
            [
                [31, 31, 35, 40, 44],
                [31, 43, 44, 44, 44],
                [35, 44, 44, 44, 44],
                [40, 44, 44, 44, 44],
            ]
        );
    }

    #[test]
    fn monitor_edges() {
        // The screen's left side is 1.25 px wide: 3/8 of one column and 7/8 of the next.
        assert_eq!((monitor_coverage(0, 6), monitor_coverage(1, 6)), (96, 223));
        // Its top edge: a full row and a quarter of the next; nothing inside.
        assert_eq!((monitor_coverage(8, 0), monitor_coverage(8, 1)), (255, 64));
        assert_eq!(monitor_coverage(8, 6), 0);
    }

    #[test]
    fn corners_are_complete_within_the_block() {
        for field in [Field::Address, Field::Search] {
            let painted = levels_at(field);
            for k in 0..12 {
                assert_eq!(painted(CORNER, k), 44, "{field:?} {k}");
                assert_eq!(painted(k, CORNER), 44, "{field:?} {k}");
            }
        }
    }
}
