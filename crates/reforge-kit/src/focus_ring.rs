//! The keyboard focus frame of stock's controls: a white band 2 px wide with rounded corners,
//! drawn on the inner edge of the control's rectangle, and on most controls a 1 px darker line just
//! outside it (measured on stock's command bar button "Neu" and tab, 2026-12-25: white 255, outside
//! line 7 on a 25 background).

/// Coverage of a rounded frame `w` by `h` px: `(x, y, alpha)` for every pixel the band of width
/// `thick` along the inside of the outline touches. Corners have the outer radius `radius`; the
/// inner edge has `radius - thick` (at least 1). Antialiased with 4x4 samples.
pub fn coverage(w: i32, h: i32, radius: f32, thick: f32) -> Vec<(i32, i32, u8)> {
    let covered = |px: f32, py: f32, inset: f32, r: f32| -> bool {
        let (l, t, rr, b) = (inset, inset, w as f32 - inset, h as f32 - inset);
        if px < l || px >= rr || py < t || py >= b {
            return false;
        }
        let cx = px.clamp(l + r, rr - r);
        let cy = py.clamp(t + r, b - r);
        (px - cx).powi(2) + (py - cy).powi(2) <= r * r
    };
    let inner_r = (radius - thick).max(1.0);
    let band = thick.ceil() as i32 + 1;
    let mut out = Vec::new();
    for y in 0..h {
        for x in 0..w {
            // The interior needs no sampling.
            if x >= radius.ceil() as i32 + band
                && x < w - radius.ceil() as i32 - band
                && y >= band
                && y < h - band
            {
                continue;
            }
            let mut hits = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let (px, py) = (
                        x as f32 + (sx as f32 + 0.5) / 4.0,
                        y as f32 + (sy as f32 + 0.5) / 4.0,
                    );
                    if covered(px, py, 0.0, radius) && !covered(px, py, thick, inner_r) {
                        hits += 1;
                    }
                }
            }
            if hits > 0 {
                out.push((x, y, (hits * 255 / 16) as u8));
            }
        }
    }
    out
}

/// Draw the frame on `canvas` inside `rect` (`left, top, right, bottom`, right and bottom exclusive).
/// `shadow` adds the darker 1 px line just outside.
#[cfg(windows)]
pub fn draw(
    canvas: &mut reforge_ui::Canvas,
    rect: (i32, i32, i32, i32),
    radius: f32,
    shadow: bool,
) {
    let (x0, y0, x1, y1) = rect;
    if x1 - x0 < 6 || y1 - y0 < 6 {
        return;
    }
    if shadow {
        for (x, y, a) in coverage(x1 - x0 + 2, y1 - y0 + 2, radius + 1.0, 1.0) {
            canvas.blend_pixel(x0 - 1 + x, y0 - 1 + y, 0x07_0707, a);
        }
    }
    for (x, y, a) in coverage(x1 - x0, y1 - y0, radius, 2.0) {
        canvas.blend_pixel(x0 + x, y0 + y, 0xff_ffff, a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(cov: &[(i32, i32, u8)], x: i32, y: i32) -> u8 {
        cov.iter().find(|c| c.0 == x && c.1 == y).map_or(0, |c| c.2)
    }

    #[test]
    fn the_band_is_two_pixels_wide_on_straight_edges() {
        let c = coverage(40, 30, 4.0, 2.0);
        for y in [8, 15, 20] {
            assert_eq!(at(&c, 0, y), 255);
            assert_eq!(at(&c, 1, y), 255);
            assert_eq!(at(&c, 2, y), 0);
            assert_eq!(at(&c, 38, y), 255);
            assert_eq!(at(&c, 39, y), 255);
        }
        for x in [10, 20, 30] {
            assert_eq!(at(&c, x, 0), 255);
            assert_eq!(at(&c, x, 1), 255);
            assert_eq!(at(&c, x, 2), 0);
            assert_eq!(at(&c, x, 28), 255);
            assert_eq!(at(&c, x, 29), 255);
        }
    }

    #[test]
    fn the_corner_is_round_and_the_inside_is_untouched() {
        let c = coverage(40, 30, 4.0, 2.0);
        assert_eq!(at(&c, 0, 0), 0);
        assert!(at(&c, 1, 1) > 0 && at(&c, 1, 1) < 255);
        assert_eq!(at(&c, 20, 15), 0);
        assert_eq!(at(&c, 5, 5), 0);
    }

    #[test]
    fn a_thin_frame_is_one_pixel() {
        let c = coverage(20, 20, 2.0, 1.0);
        assert_eq!(at(&c, 10, 0), 255);
        assert_eq!(at(&c, 10, 1), 0);
    }
}
