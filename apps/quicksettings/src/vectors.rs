//! Vector icons matched geometrically against the stock Windows 11 reference captures.
//! No stock pixels are stored; each icon is a compact list of parametric shapes rasterized
//! with 8x8 supersampling and cached once per process.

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
    /// Round-capped circular arc `cx, cy, radius, stroke, a0_deg, a1_deg` (screen degrees).
    Arc(f32, f32, f32, f32, f32, f32),
    /// Filled polygon (even-odd).
    Poly(&'static [(f32, f32)]),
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
        Shape::Line(ax, ay, bx, by, t) => {
            let (dx, dy) = (bx - ax, by - ay);
            let u =
                (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy + 1e-9)).clamp(0.0, 1.0);
            (px - ax - u * dx).hypot(py - ay - u * dy) <= t.max(0.05) * 0.5
        }
        Shape::Ring(cx, cy, outer, inner) => {
            let d = (px - cx).hypot(py - cy);
            d <= outer && d > inner.max(0.0)
        }
        Shape::Arc(cx, cy, r, t, a0, a1) => {
            let half_t = t.max(0.05) * 0.5;
            let span = (a1 - a0).rem_euclid(360.0);
            if a1 - a0 >= 360.0 || span == 0.0 {
                return ((px - cx).hypot(py - cy) - r).abs() <= half_t;
            }
            let ang = (py - cy).atan2(px - cx).to_degrees();
            let rel = (ang - a0).rem_euclid(360.0);
            if rel <= span && ((px - cx).hypot(py - cy) - r).abs() <= half_t {
                return true;
            }
            let (r0, r1) = (a0.to_radians(), a1.to_radians());
            (px - (cx + r * r0.cos())).hypot(py - (cy + r * r0.sin())) <= half_t
                || (px - (cx + r * r1.cos())).hypot(py - (cy + r * r1.sin())) <= half_t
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

/// Rasterize `ops` into a `w * h` coverage mask (0..=255) with `samples x samples` supersampling.
pub fn rasterize(w: i32, h: i32, ops: &[Op], samples: i32) -> Vec<u8> {
    let samples = samples.max(1);
    let mut mask = Vec::with_capacity((w * h).max(0) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0f32;
            for sy in 0..samples {
                let py = y as f32 + (sy as f32 + 0.5) / samples as f32;
                for sx in 0..samples {
                    let px = x as f32 + (sx as f32 + 0.5) / samples as f32;
                    let mut v = 0.0f32;
                    for &(alpha, shape) in ops {
                        if inside(shape, px, py) {
                            v = alpha.map_or(0.0, |a| v.max(a));
                        }
                    }
                    sum += v;
                }
            }
            let cov = sum / (samples * samples) as f32;
            mask.push((cov * 255.0).round().clamp(0.0, 255.0) as u8);
        }
    }
    mask
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VecIcon {
    Wifi,
    Bluetooth,
    Airplane,
    Accessibility,
    LiveCaptions,
    NightLight,
    Speaker,
    Gear,
    SplitChevron,
    AccessChevron,
    MixerChevron,
}

const WIFI: (i32, i32, &[Op]) = (
    20,
    15,
    &[
        (
            Some(0.850),
            Shape::Arc(9.951, 12.844, 9.907, 1.042, 223.074, 317.588),
        ),
        (
            Some(0.937),
            Shape::Arc(10.020, 12.485, 6.900, 1.010, 227.720, 313.917),
        ),
        (
            Some(1.000),
            Shape::Arc(10.021, 12.440, 4.041, 1.007, 225.810, 314.000),
        ),
        (Some(1.000), Shape::Ring(10.007, 11.548, 1.264, 0.000)),
    ],
);

const BLUETOOTH: (i32, i32, &[Op]) = (
    14,
    17,
    &[
        (Some(0.983), Shape::Line(7.000, 2.007, 7.000, 14.365, 0.633)),
        (Some(0.821), Shape::Line(7.066, 1.293, 11.400, 4.835, 0.850)),
        (
            Some(0.827),
            Shape::Line(11.382, 4.840, 2.762, 10.889, 0.850),
        ),
        (
            Some(0.801),
            Shape::Line(7.050, 15.032, 11.454, 10.947, 0.954),
        ),
        (
            Some(0.847),
            Shape::Line(11.244, 10.921, 2.818, 5.330, 0.850),
        ),
    ],
);

const AIRPLANE: (i32, i32, &[Op]) = (
    20,
    19,
    &[
        (Some(0.778), Shape::Line(8.000, 2.034, 8.405, 7.577, 1.245)),
        (Some(0.943), Shape::Line(8.835, 0.887, 11.618, 6.747, 0.958)),
        (
            Some(0.940),
            Shape::Line(11.440, 7.302, 15.510, 7.826, 0.913),
        ),
        (
            Some(0.942),
            Shape::Arc(15.567, 8.912, 1.232, 0.977, -90.370, 92.486),
        ),
        (
            Some(0.858),
            Shape::Line(11.741, 10.581, 16.075, 10.362, 1.115),
        ),
        (
            Some(0.888),
            Shape::Line(11.654, 11.141, 8.364, 17.097, 0.820),
        ),
        (
            Some(0.996),
            Shape::Line(8.435, 10.453, 7.872, 15.562, 0.931),
        ),
        (
            Some(0.872),
            Shape::Line(8.110, 10.500, 5.334, 10.454, 1.073),
        ),
        (
            Some(0.863),
            Shape::Line(5.967, 10.463, 3.164, 12.483, 0.955),
        ),
        (Some(0.911), Shape::Line(3.041, 5.600, 3.076, 11.973, 0.773)),
        (Some(0.944), Shape::Line(3.488, 5.788, 5.674, 7.412, 0.962)),
        (Some(0.909), Shape::Line(5.560, 7.707, 8.404, 7.535, 1.000)),
    ],
);

const ACCESSIBILITY: (i32, i32, &[Op]) = (
    18,
    18,
    &[
        (
            Some(0.921),
            Shape::Arc(10.015, 4.434, 1.802, 0.901, 0.000, 360.000),
        ),
        (Some(0.790), Shape::Line(4.400, 5.044, 15.522, 5.386, 1.015)),
        (Some(0.768), Shape::Line(4.240, 5.940, 6.931, 7.631, 1.130)),
        (
            Some(0.832),
            Shape::Line(15.070, 6.170, 12.398, 7.898, 0.883),
        ),
        (Some(0.892), Shape::Line(8.049, 7.483, 6.500, 14.960, 0.921)),
        (
            Some(0.732),
            Shape::Line(12.196, 7.584, 13.284, 15.504, 1.130),
        ),
        (
            Some(0.770),
            Shape::Line(7.370, 15.840, 10.054, 11.944, 1.005),
        ),
        (
            Some(0.842),
            Shape::Line(12.152, 15.631, 10.171, 11.544, 1.003),
        ),
    ],
);

const LIVE_CAPTIONS: (i32, i32, &[Op]) = (
    20,
    18,
    &[
        (
            Some(0.990),
            Shape::Frame(2.060, 3.063, 18.000, 15.000, 2.500, 0.995),
        ),
        (Some(0.990), Shape::Box(4.000, 10.000, 12.000, 11.000, 0.00)),
        (
            Some(0.990),
            Shape::Box(13.000, 10.000, 16.000, 11.000, 0.00),
        ),
        (Some(0.990), Shape::Box(4.000, 12.000, 8.000, 13.000, 0.00)),
        (Some(0.990), Shape::Box(9.000, 12.000, 16.000, 13.000, 0.00)),
    ],
);

const NIGHT_LIGHT: (i32, i32, &[Op]) = (
    18,
    18,
    &[
        (Some(0.982), Shape::Ring(9.096, 9.220, 3.601, 0.000)),
        (None, Shape::Ring(7.210, 7.012, 3.400, 0.053)),
        (
            Some(0.953),
            Shape::Arc(9.032, 9.037, 3.296, 0.975, 0.000, 360.000),
        ),
        (Some(1.000), Shape::Line(9.007, 2.380, 9.058, 3.400, 0.950)),
        (
            Some(0.906),
            Shape::Line(9.000, 15.056, 9.037, 15.551, 1.192),
        ),
        (Some(0.987), Shape::Line(2.346, 9.033, 3.000, 8.990, 1.106)),
        (
            Some(0.975),
            Shape::Line(14.744, 9.014, 15.558, 9.056, 1.074),
        ),
        (Some(1.000), Shape::Line(4.729, 4.119, 4.680, 4.599, 0.876)),
        (
            Some(1.000),
            Shape::Line(13.582, 4.223, 13.145, 4.669, 0.832),
        ),
        (
            Some(1.000),
            Shape::Line(4.191, 13.644, 4.546, 13.300, 0.958),
        ),
        (
            Some(1.000),
            Shape::Line(13.860, 13.623, 13.368, 13.156, 0.862),
        ),
    ],
);

const SPEAKER: (i32, i32, &[Op]) = (
    20,
    18,
    &[
        (
            Some(1.000),
            Shape::Frame(2.025, 6.049, 7.126, 12.000, 1.573, 0.938),
        ),
        (None, Shape::Box(5.840, 6.655, 7.415, 11.451, 0.000)),
        (Some(0.954), Shape::Line(5.656, 6.060, 8.837, 3.676, 0.993)),
        (
            Some(0.998),
            Shape::Line(5.251, 11.463, 8.688, 14.493, 1.014),
        ),
        (Some(1.000), Shape::Line(8.521, 3.922, 8.498, 14.437, 0.972)),
        (
            Some(0.998),
            Shape::Arc(8.650, 9.126, 3.209, 1.029, -48.321, 47.035),
        ),
        (
            Some(0.952),
            Shape::Arc(8.650, 9.126, 5.934, 1.036, -47.484, 43.716),
        ),
        (
            Some(0.837),
            Shape::Arc(8.650, 9.185, 8.720, 1.169, -46.085, 46.071),
        ),
    ],
);

/// Six-tooth Fluent gear outline generated parametrically (no stored coordinate table).
const GEAR: (i32, i32, &[Op]) = (
    18,
    20,
    &[
        (
            Some(0.898),
            Shape::GearSdf {
                cx: 9.040,
                cy: 10.000,
                r_body: 4.995,
                tooth_h: 1.814,
                w_tip: 1.554,
                r_round: 0.276,
                fillet: 0.751,
                stroke: 0.880,
            },
        ),
        (Some(0.995), Shape::Ring(9.011, 10.000, 2.082, 1.263)),
    ],
);

const SPLIT_CHEVRON: (i32, i32, &[Op]) = (
    10,
    14,
    &[
        (Some(1.000), Shape::Line(2.951, 2.349, 7.650, 7.017, 1.296)),
        (Some(1.000), Shape::Line(7.650, 7.017, 2.951, 11.685, 1.296)),
    ],
);

const ACCESS_CHEVRON: (i32, i32, &[Op]) = (
    12,
    14,
    &[
        (Some(0.971), Shape::Line(5.550, 2.550, 9.065, 6.000, 1.150)),
        (Some(0.971), Shape::Line(9.065, 6.000, 5.550, 9.450, 1.150)),
    ],
);

const MIXER_CHEVRON: (i32, i32, &[Op]) = (
    12,
    14,
    &[
        (Some(0.969), Shape::Line(4.550, 3.522, 8.065, 7.000, 1.150)),
        (Some(0.969), Shape::Line(8.065, 7.000, 4.550, 10.478, 1.150)),
    ],
);

impl VecIcon {
    pub const ALL: [VecIcon; 11] = [
        VecIcon::Wifi,
        VecIcon::Bluetooth,
        VecIcon::Airplane,
        VecIcon::Accessibility,
        VecIcon::LiveCaptions,
        VecIcon::NightLight,
        VecIcon::Speaker,
        VecIcon::Gear,
        VecIcon::SplitChevron,
        VecIcon::AccessChevron,
        VecIcon::MixerChevron,
    ];

    fn spec(self) -> (i32, i32, &'static [Op]) {
        match self {
            VecIcon::Wifi => WIFI,
            VecIcon::Bluetooth => BLUETOOTH,
            VecIcon::Airplane => AIRPLANE,
            VecIcon::Accessibility => ACCESSIBILITY,
            VecIcon::LiveCaptions => LIVE_CAPTIONS,
            VecIcon::NightLight => NIGHT_LIGHT,
            VecIcon::Speaker => SPEAKER,
            VecIcon::Gear => GEAR,
            VecIcon::SplitChevron => SPLIT_CHEVRON,
            VecIcon::AccessChevron => ACCESS_CHEVRON,
            VecIcon::MixerChevron => MIXER_CHEVRON,
        }
    }

    /// `(width, height, coverage)`; rasterized once per process.
    pub fn mask(self) -> (i32, i32, &'static [u8]) {
        static MASKS: [OnceLock<Vec<u8>>; 11] = [const { OnceLock::new() }; 11];
        let (w, h, ops) = self.spec();
        // LiveCaptions frame sits 1/16 px below the pixel edge, matching stock at 16x16 SS.
        let ss = if self == VecIcon::LiveCaptions {
            16
        } else {
            SAMPLES
        };
        let mask = MASKS[self as usize].get_or_init(|| rasterize(w, h, ops, ss));
        (w, h, mask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_rasterizes_with_solid_and_empty_pixels() {
        for icon in VecIcon::ALL {
            let (w, h, mask) = icon.mask();
            assert_eq!(mask.len(), (w * h) as usize, "{icon:?}");
            assert!(mask.iter().any(|&v| v > 150), "{icon:?} has no solid pixel");
            assert!(mask.contains(&0), "{icon:?} has no empty pixel");
        }
    }

    #[test]
    fn no_em_dash_in_icons() {
        assert!(!include_str!("vectors.rs").contains('\u{2014}'));
    }
}
