//! Vector shapes for the few Task Manager icons that are not Segoe Fluent Icons glyphs: the
//! animated settings gear and navigation toggle, the overflow dots, the properties card and the
//! caption buttons. Every other command bar and navigation icon is the installed font's glyph
//! (`theme::GLYPH_*`). Each shape list is rasterized with 8x8 supersampling and cached once.

use std::sync::OnceLock;

/// Geometry in icon-local pixel units; pixel `(i, j)` covers `[i, i + 1) x [j, j + 1)`.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub enum Shape {
    /// Filled rounded rectangle `x0, y0, x1, y1, radius`.
    Box(f32, f32, f32, f32, f32),
    /// Rounded rectangle outline `x0, y0, x1, y1, radius, stroke width`.
    Frame(f32, f32, f32, f32, f32, f32),
    /// Round-capped line `ax, ay, bx, by, width`.
    Line(f32, f32, f32, f32, f32),
    /// Ring `cx, cy, outer radius, inner radius` (inner 0 gives a disc).
    Ring(f32, f32, f32, f32),
    /// Closed round-capped polyline `points, width`.
    Loop(&'static [(f32, f32)], f32),
    /// Parametric 6-tooth Fluent gear outline: smooth union of a body disc and three rotated
    /// rounded bars (`cx, cy, r_body, tooth_h, w_tip, r_round, fillet, stroke`).
    GearSdf {
        cx: f32,
        cy: f32,
        r_body: f32,
        tooth_h: f32,
        w_tip: f32,
        r_round: f32,
        fillet: f32,
        stroke: f32,
    },
}

/// One paint step: `Some(alpha)` raises coverage to at least `alpha`, `None` cuts the shape out.
pub type Op = (Option<f32>, Shape);

const SAMPLES: i32 = 8;

fn inside_box(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> bool {
    if x1 <= x0 || y1 <= y0 {
        return false;
    }
    let r = r.max(0.0).min(0.5 * (x1 - x0)).min(0.5 * (y1 - y0));
    let qx = (px - (x0 + x1) * 0.5).abs() - (x1 - x0) * 0.5 + r;
    let qy = (py - (y0 + y1) * 0.5).abs() - (y1 - y0) * 0.5 + r;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r <= 0.0
}

fn inside(shape: Shape, px: f32, py: f32) -> bool {
    match shape {
        Shape::Box(x0, y0, x1, y1, r) => inside_box(px, py, x0, y0, x1, y1, r),
        Shape::Frame(x0, y0, x1, y1, r, t) => {
            let t = t.max(0.1);
            inside_box(px, py, x0, y0, x1, y1, r)
                && !inside_box(px, py, x0 + t, y0 + t, x1 - t, y1 - t, (r - t).max(0.0))
        }
        Shape::Line(ax, ay, bx, by, t) => near_segment(px, py, (ax, ay), (bx, by), t),
        Shape::Ring(cx, cy, outer, inner) => {
            let d = (px - cx).hypot(py - cy);
            d <= outer && d > inner.max(0.0)
        }
        Shape::Loop(points, t) => points
            .iter()
            .enumerate()
            .any(|(i, &a)| near_segment(px, py, a, points[(i + 1) % points.len()], t)),
        Shape::GearSdf {
            cx,
            cy,
            r_body,
            tooth_h,
            w_tip,
            r_round,
            fillet,
            stroke,
        } => {
            let (dx, dy) = (px - cx, py - cy);
            let mut sdf = dx.hypot(dy) - r_body;
            let half_len = r_body + tooth_h;
            let kf = fillet.max(0.05);
            for k in 0..3 {
                let rad = (k as f32 * 60.0).to_radians();
                let (ca, sa) = (rad.cos(), rad.sin());
                let lx = (dx * ca + dy * sa).abs();
                let ly = (-dx * sa + dy * ca).abs();
                let qx = lx - (w_tip - r_round);
                let qy = ly - (half_len - r_round);
                let d_box = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r_round;
                let h = (0.5 + 0.5 * (sdf - d_box) / kf).clamp(0.0, 1.0);
                sdf = sdf * (1.0 - h) + d_box * h - kf * h * (1.0 - h);
            }
            sdf.abs() <= stroke * 0.5
        }
    }
}

fn near_segment(px: f32, py: f32, (ax, ay): (f32, f32), (bx, by): (f32, f32), t: f32) -> bool {
    let (dx, dy) = (bx - ax, by - ay);
    let u = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy + 1e-9)).clamp(0.0, 1.0);
    (px - ax - u * dx).hypot(py - ay - u * dy) <= t.max(0.05) * 0.5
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Gear,
    Hamburger,
    More,
    Props,
    CapMax,
    CapClose,
}

/// Six-tooth Fluent gear outline generated parametrically around `(9.04, 10.00)` (no stored
/// coordinate table).
const GEAR: (i32, i32, &[Op]) = (
    18,
    19,
    &[
        (
            Some(0.877),
            Shape::GearSdf {
                cx: 9.040,
                cy: 10.000,
                r_body: 4.996,
                tooth_h: 1.809,
                w_tip: 1.554,
                r_round: 0.301,
                fillet: 0.837,
                stroke: 0.880,
            },
        ),
        (Some(0.960), Shape::Ring(9.040, 10.000, 2.100, 1.213)),
    ],
);

/// Three 1 px rules; the middle one is split 0.215 / 0.623 across two rows like stock.
const HAMBURGER: (i32, i32, &[Op]) = (
    18,
    15,
    &[
        (Some(0.874), Shape::Box(1.68, 3.0, 16.39, 4.0, 0.0)),
        (Some(0.215), Shape::Box(1.73, 7.0, 16.28, 8.0, 0.0)),
        (Some(0.623), Shape::Box(1.66, 8.0, 16.36, 9.0, 0.0)),
        (Some(0.874), Shape::Box(1.68, 12.0, 16.39, 13.0, 0.0)),
    ],
);

/// Three dots: a two-row body each plus its softer top row (matches Segoe Fluent Icons `E712`).
const MORE: (i32, i32, &[Op]) = (
    18,
    6,
    &[
        (Some(1.000), Shape::Box(1.18, 3.0, 4.34, 5.0, 0.0)),
        (Some(0.690), Shape::Box(1.88, 2.0, 3.51, 3.0, 0.0)),
        (Some(1.000), Shape::Box(7.36, 3.0, 10.64, 5.0, 0.0)),
        (Some(0.640), Shape::Box(8.00, 2.0, 10.00, 3.0, 0.0)),
        (Some(1.000), Shape::Box(13.66, 3.0, 16.82, 5.0, 0.0)),
        (Some(0.690), Shape::Box(14.49, 2.0, 16.12, 3.0, 0.0)),
    ],
);

/// Properties card: 1 px rounded frame with two bullet rows.
const PROPS: (i32, i32, &[Op]) = (
    14,
    18,
    &[
        (Some(1.000), Shape::Frame(2.0, 0.0, 14.0, 16.0, 2.65, 1.06)),
        (Some(1.000), Shape::Frame(4.0, 4.0, 7.0, 7.0, 0.65, 1.0)),
        (Some(1.000), Shape::Frame(4.0, 9.0, 7.0, 12.0, 0.65, 1.0)),
        (Some(0.971), Shape::Box(8.0, 5.0, 12.0, 6.0, 0.3)),
        (Some(0.971), Shape::Box(8.0, 10.0, 12.0, 11.0, 0.3)),
    ],
);

const CAP_MAX: (i32, i32, &[Op]) = (
    10,
    10,
    &[(
        Some(1.000),
        Shape::Frame(-0.045, 0.000, 10.050, 10.000, 1.560, 1.000),
    )],
);

const CAP_CLOSE: (i32, i32, &[Op]) = (
    10,
    10,
    &[
        (Some(1.000), Shape::Line(0.500, 0.500, 9.500, 9.500, 0.950)),
        (Some(1.000), Shape::Line(9.500, 0.500, 0.500, 9.500, 0.950)),
    ],
);

impl Icon {
    pub const ALL: [Icon; 6] = [
        Icon::Gear,
        Icon::Hamburger,
        Icon::More,
        Icon::Props,
        Icon::CapMax,
        Icon::CapClose,
    ];

    fn spec(self) -> (i32, i32, &'static [Op]) {
        match self {
            Icon::Gear => GEAR,
            Icon::Hamburger => HAMBURGER,
            Icon::More => MORE,
            Icon::Props => PROPS,
            Icon::CapMax => CAP_MAX,
            Icon::CapClose => CAP_CLOSE,
        }
    }

    /// `(width, height, coverage)`; rasterized once per process.
    pub fn mask(self) -> (i32, i32, &'static [u8]) {
        static MASKS: [OnceLock<Vec<u8>>; 6] = [const { OnceLock::new() }; 6];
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
            assert!(mask.iter().any(|&v| v > 150), "{icon:?} has no solid pixel");
            assert!(mask.contains(&0), "{icon:?} has no empty pixel");
        }
    }

    #[test]
    fn no_em_dash_in_icons() {
        assert!(!include_str!("icons.rs").contains('\u{2014}'));
    }
}
