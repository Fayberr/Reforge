//! Vector icons of stock Windows 11 Photos that no Windows icon font contains (checked against
//! every Segoe Fluent Icons and MDL2 Assets glyph). The geometry was fitted by hand and by a
//! parameter search against `references/photos/dark-de-viewer.png`; no stock pixels are stored.
//! Portable, so the rasterizer is unit tested on any host.

use std::sync::OnceLock;

/// Geometry in icon-local pixel units; pixel `(i, j)` covers `[i, i + 1) x [j, j + 1)`.
#[derive(Clone, Copy, Debug)]
pub enum Shape {
    /// Filled rounded rectangle `x0, y0, x1, y1, radius`.
    Box(f32, f32, f32, f32, f32),
    /// Rounded rectangle outline `x0, y0, x1, y1, radius, stroke width`.
    Frame(f32, f32, f32, f32, f32, f32),
    /// Round-capped line `ax, ay, bx, by, width`.
    Line(f32, f32, f32, f32, f32),
    /// Ring `cx, cy, outer radius, inner radius` (inner 0 gives a disc).
    Ring(f32, f32, f32, f32),
    /// Filled polygon (even-odd).
    Poly(&'static [(f32, f32)]),
}

/// One paint step: `Some(alpha)` raises coverage to at least `alpha`, `None` cuts the shape out.
pub type Op = (Option<f32>, Shape);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Edit,
    Filmstrip,
    Dimensions,
    FileSize,
    ScanText,
    Fit,
    Fullscreen,
    Chevron,
    /// Stock's maximize box has subtly rounded corners.
    Maximize,
    /// Stock's caption close cross is thinner than the font glyph at this size.
    Close,
}

const EDIT: (i32, i32, &[Op]) = (
    19,
    19,
    &[
        (
            Some(1.0),
            Shape::Frame(1.0312, 1.0625, 14.9375, 15.0312, 1.4375, 1.0),
        ),
        (
            None,
            Shape::Poly(&[
                (7.725, 16.5),
                (7.4, 13.1813),
                (14.9313, 6.6),
                (19.0, 7.0),
                (19.0, 19.0),
                (7.0, 19.0),
            ]),
        ),
        (Some(1.0), Shape::Ring(10.5625, 5.5, 1.55, 0.425)),
        (Some(0.9688), Shape::Line(2.2375, 13.7, 7.5687, 8.475, 1.15)),
        (Some(0.8438), Shape::Line(8.7438, 8.6, 12.1, 11.7, 1.275)),
        (
            None,
            Shape::Poly(&[
                (7.9, 17.4),
                (9.1, 14.1),
                (15.7, 7.2),
                (18.4, 10.4),
                (11.6, 17.0),
            ]),
        ),
        (
            Some(1.0),
            Shape::Poly(&[
                (8.0, 17.0938),
                (8.4313, 13.85),
                (12.8187, 9.4375),
                (15.5875, 12.3),
                (11.2688, 16.525),
            ]),
        ),
        (
            Some(1.0),
            Shape::Poly(&[
                (13.4625, 8.7),
                (14.0625, 8.1),
                (16.4688, 7.9437),
                (17.0, 10.55),
                (16.8125, 11.2),
                (16.0, 11.3),
            ]),
        ),
    ],
);

const FILMSTRIP: (i32, i32, &[Op]) = (
    18,
    14,
    &[
        (
            Some(1.0),
            Shape::Frame(1.0, 1.0, 17.0, 13.0, 2.8125, 1.0625),
        ),
        (Some(1.0), Shape::Box(1.0, 9.0, 17.0, 10.0, 0.0)),
        (Some(1.0), Shape::Box(4.0, 10.0, 5.0, 12.0, 0.0)),
        (Some(1.0), Shape::Box(7.0, 10.0, 8.0, 12.0, 0.0)),
        (Some(1.0), Shape::Box(10.0, 10.0, 11.0, 12.0, 0.0)),
        (Some(1.0), Shape::Box(13.0, 10.0, 14.0, 12.0, 0.0)),
    ],
);

const DIMENSIONS: (i32, i32, &[Op]) = (
    14,
    12,
    &[
        (
            Some(0.785),
            Shape::Frame(0.9688, 1.6875, 10.1875, 10.4688, 1.0125, 0.875),
        ),
        (Some(0.1113), Shape::Box(1.875, 2.0, 9.5, 3.0625, 0.0)),
        (Some(0.665), Shape::Box(1.8125, 1.0, 9.0625, 2.0, 0.0)),
        (Some(0.455), Shape::Box(5.375, 3.125, 10.5, 4.0312, 1.375)),
        (Some(0.79), Shape::Box(4.9375, 3.9375, 11.25, 4.875, 0.375)),
        (Some(0.2988), Shape::Box(4.0312, 4.5625, 5.5, 10.0, 0.8438)),
        (
            Some(0.8213),
            Shape::Box(4.8125, 4.5312, 5.9062, 10.0312, 0.5),
        ),
        (Some(0.665), Shape::Box(2.125, 9.75, 12.25, 11.0, 0.0)),
        (Some(0.3925), Shape::Box(1.875, 9.25, 12.0, 10.0, 0.0)),
        (Some(1.0), Shape::Box(8.0, 6.5, 9.0, 9.625, 0.0)),
        (Some(0.9688), Shape::Box(12.0938, 6.0, 13.0, 10.1875, 0.5)),
        (Some(0.79), Shape::Box(8.25, 5.8125, 12.375, 6.625, 0.25)),
        (
            Some(0.7975),
            Shape::Box(10.3125, 4.625, 12.0625, 6.875, 0.3125),
        ),
    ],
);

const FILE_SIZE: (i32, i32, &[Op]) = (
    14,
    14,
    &[
        (
            Some(0.455),
            Shape::Frame(0.9688, 2.0312, 13.0, 12.2812, 1.6875, 1.0),
        ),
        (Some(0.75), Shape::Frame(2.0, 2.0, 12.0, 12.625, 0.0, 1.0)),
        (Some(0.6288), Shape::Box(1.3125, 1.2812, 11.0, 3.0, 0.4375)),
        (Some(0.04), Shape::Box(3.5, 3.0, 3.5, 5.0, 0.0)),
        (Some(0.6025), Shape::Box(7.5625, 2.9375, 9.125, 5.0, 0.5625)),
        (Some(1.0), Shape::Box(8.75, 2.0, 9.875, 5.375, 0.0)),
        (Some(0.7275), Shape::Box(4.625, 3.5, 10.0, 6.0, 0.0)),
        (Some(0.705), Shape::Box(4.0, 3.5, 9.0, 4.4375, 0.1875)),
        (Some(0.9375), Shape::Box(2.9688, 7.0, 11.0312, 8.0, 0.4375)),
        (
            Some(0.9375),
            Shape::Box(2.875, 7.9375, 4.0, 11.9375, -0.0625),
        ),
        (
            Some(0.9375),
            Shape::Box(10.0, 7.9375, 11.125, 11.9375, -0.0625),
        ),
        (Some(0.79), Shape::Box(1.4375, 11.0, 12.5625, 11.75, 0.125)),
    ],
);

const SCAN_TEXT: (i32, i32, &[Op]) = (
    16,
    16,
    &[
        (
            Some(1.0),
            Shape::Frame(1.0, 1.0, 15.0, 15.0, 2.8125, 1.0625),
        ),
        (None, Shape::Box(5.875, 0.0, 10.125, 16.0, 0.0)),
        (None, Shape::Box(0.0, 5.875, 16.0, 10.125, 0.0)),
        (Some(1.0), Shape::Box(3.9375, 4.0312, 12.0625, 5.0, 0.525)),
        (Some(1.0), Shape::Box(3.9375, 7.0312, 12.0625, 8.0, 0.525)),
        (Some(1.0), Shape::Box(3.9375, 10.0312, 9.0625, 11.0, 0.525)),
    ],
);

const FIT: (i32, i32, &[Op]) = (
    18,
    14,
    &[
        (Some(1.0), Shape::Frame(1.0, 1.0, 17.0, 13.0, 1.625, 1.0625)),
        (Some(1.0), Shape::Line(3.5, 5.4375, 3.5625, 4.0, 1.0938)),
        (Some(1.0), Shape::Line(3.9062, 3.5312, 5.55, 3.5, 1.0)),
        (Some(1.0), Shape::Line(14.5, 5.4375, 14.4375, 4.0, 1.0938)),
        (Some(1.0), Shape::Line(14.0938, 3.5312, 12.45, 3.5, 1.0)),
        (Some(1.0), Shape::Line(3.5, 8.5625, 3.5625, 10.0, 1.0938)),
        (Some(1.0), Shape::Line(3.9062, 10.4688, 5.55, 10.5, 1.0)),
        (Some(1.0), Shape::Line(14.5, 8.5625, 14.4375, 10.0, 1.0938)),
        (Some(1.0), Shape::Line(14.0938, 10.4688, 12.45, 10.5, 1.0)),
        (Some(1.0), Shape::Ring(9.0, 7.0, 3.0625, 0.0)),
    ],
);

const FULLSCREEN: (i32, i32, &[Op]) = (
    15,
    15,
    &[
        (Some(0.9688), Shape::Box(7.3, 1.0, 13.6875, 1.8813, 0.3125)),
        (Some(0.9062), Shape::Box(12.4688, 1.0, 13.69, 7.125, 0.6875)),
        (Some(1.0), Shape::Line(12.2312, 2.3, 3.175, 11.325, 1.125)),
        (Some(1.0), Shape::Box(1.15, 7.0, 2.4375, 13.2188, 0.675)),
        (Some(1.0), Shape::Box(1.625, 12.125, 7.625, 13.3375, 0.5625)),
    ],
);

const CHEVRON: (i32, i32, &[Op]) = (
    10,
    8,
    &[
        (Some(1.0), Shape::Line(1.5625, 2.3, 4.875, 5.6, 1.0)),
        (Some(1.0), Shape::Line(5.125, 5.6, 8.4375, 2.3, 1.0)),
    ],
);

const MAXIMIZE: (i32, i32, &[Op]) = (
    12,
    12,
    &[(Some(1.0), Shape::Frame(1.0, 1.0, 11.0, 11.0, 1.5, 1.0))],
);

const CLOSE: (i32, i32, &[Op]) = (
    10,
    10,
    &[
        (Some(0.935), Shape::Line(0.08, 0.08, 9.92, 9.92, 0.90)),
        (Some(0.935), Shape::Line(9.92, 0.08, 0.08, 9.92, 0.90)),
    ],
);

const SAMPLES: i32 = 8;

fn inside_box(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> bool {
    if x1 <= x0 || y1 <= y0 {
        return false;
    }
    let qx = (px - (x0 + x1) * 0.5).abs() - (x1 - x0) * 0.5 + r;
    let qy = (py - (y0 + y1) * 0.5).abs() - (y1 - y0) * 0.5 + r;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r <= 0.0
}

fn inside(shape: Shape, px: f32, py: f32) -> bool {
    match shape {
        Shape::Box(x0, y0, x1, y1, r) => inside_box(px, py, x0, y0, x1, y1, r),
        Shape::Frame(x0, y0, x1, y1, r, t) => {
            inside_box(px, py, x0, y0, x1, y1, r)
                && !inside_box(px, py, x0 + t, y0 + t, x1 - t, y1 - t, (r - t).max(0.0))
        }
        Shape::Line(ax, ay, bx, by, t) => {
            let (dx, dy) = (bx - ax, by - ay);
            let u =
                (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy + 1e-9)).clamp(0.0, 1.0);
            (px - ax - u * dx).hypot(py - ay - u * dy) <= t * 0.5
        }
        Shape::Ring(cx, cy, outer, inner) => {
            let d = (px - cx).hypot(py - cy);
            d <= outer && d > inner
        }
        Shape::Poly(points) => {
            let mut hit = false;
            for (i, &(ax, ay)) in points.iter().enumerate() {
                let (bx, by) = points[(i + 1) % points.len()];
                if (ay > py) != (by > py) && px < (bx - ax) * (py - ay) / (by - ay + 1e-12) + ax {
                    hit = !hit;
                }
            }
            hit
        }
    }
}

/// Rasterize `ops` into a `w * h` coverage mask (0..=255) with 8x8 supersampling.
pub fn rasterize(w: i32, h: i32, ops: &[Op]) -> Vec<u8> {
    let mut mask = Vec::with_capacity((w * h).max(0) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0f32;
            for sy in 0..SAMPLES {
                let py = y as f32 + (sy as f32 + 0.5) / SAMPLES as f32;
                for sx in 0..SAMPLES {
                    let px = x as f32 + (sx as f32 + 0.5) / SAMPLES as f32;
                    let mut v = 0.0f32;
                    for &(alpha, shape) in ops {
                        if inside(shape, px, py) {
                            v = alpha.map_or(0.0, |a| v.max(a));
                        }
                    }
                    sum += v;
                }
            }
            let cov = sum / (SAMPLES * SAMPLES) as f32;
            mask.push((cov * 255.0).round().clamp(0.0, 255.0) as u8);
        }
    }
    mask
}

impl Icon {
    pub const ALL: [Icon; 10] = [
        Icon::Edit,
        Icon::Filmstrip,
        Icon::Dimensions,
        Icon::FileSize,
        Icon::ScanText,
        Icon::Fit,
        Icon::Fullscreen,
        Icon::Chevron,
        Icon::Maximize,
        Icon::Close,
    ];

    fn spec(self) -> (i32, i32, &'static [Op]) {
        match self {
            Icon::Edit => EDIT,
            Icon::Filmstrip => FILMSTRIP,
            Icon::Dimensions => DIMENSIONS,
            Icon::FileSize => FILE_SIZE,
            Icon::ScanText => SCAN_TEXT,
            Icon::Fit => FIT,
            Icon::Fullscreen => FULLSCREEN,
            Icon::Chevron => CHEVRON,
            Icon::Maximize => MAXIMIZE,
            Icon::Close => CLOSE,
        }
    }

    /// `(width, height, coverage)`; rasterized once per process.
    pub fn mask(self) -> (i32, i32, &'static [u8]) {
        static MASKS: [OnceLock<Vec<u8>>; 10] = [const { OnceLock::new() }; 10];
        let (w, h, ops) = self.spec();
        let mask = MASKS[self as usize].get_or_init(|| rasterize(w, h, ops));
        (w, h, mask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_rasterizes_with_solid_and_empty_pixels() {
        for icon in Icon::ALL {
            let (w, h, mask) = icon.mask();
            assert_eq!(mask.len(), (w * h) as usize, "{icon:?}");
            assert!(mask.iter().any(|&v| v > 180), "{icon:?} has no solid pixel");
            assert!(mask.contains(&0), "{icon:?} has no empty pixel");
        }
    }

    #[test]
    fn cut_out_and_alpha_ops_compose() {
        let ops: [Op; 3] = [
            (Some(1.0), Shape::Box(0.0, 0.0, 4.0, 1.0, 0.0)),
            (None, Shape::Box(1.0, 0.0, 2.0, 1.0, 0.0)),
            (Some(0.5), Shape::Box(2.0, 0.0, 3.0, 1.0, 0.0)),
        ];
        // Half alpha never lowers an already solid pixel.
        assert_eq!(rasterize(4, 1, &ops), vec![255, 0, 255, 255]);
    }
}
