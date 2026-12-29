//! Colour helpers shared by the drawing code.

/// Rectangle `(x0, y0, x1, y1)` in reference coordinates (`x1` and `y1` exclusive).
pub type DirtyRect = (i32, i32, i32, i32);

/// Linearly blend `base` toward `highlight` (both `0x00RRGGBB`) by `alpha` in `[0.0, 1.0]`.
/// Exact at endpoints: `alpha <= 0.0` returns `base`, `alpha >= 1.0` returns `highlight`.
#[inline]
pub fn blend_rgb(base: u32, highlight: u32, alpha: f32) -> u32 {
    if alpha <= 0.0 {
        return base;
    }
    if alpha >= 1.0 {
        return highlight;
    }
    let a = alpha.clamp(0.0, 1.0);
    let blend_ch = |b: u32, h: u32| -> u32 {
        let bf = b as f32;
        let hf = h as f32;
        (bf + (hf - bf) * a).round().clamp(0.0, 255.0) as u32
    };
    let r = blend_ch((base >> 16) & 0xff, (highlight >> 16) & 0xff);
    let g = blend_ch((base >> 8) & 0xff, (highlight >> 8) & 0xff);
    let b = blend_ch(base & 0xff, highlight & 0xff);
    (r << 16) | (g << 8) | b
}

/// `behind` moved towards `fill` by `coverage`, per channel.
pub fn mix(behind: u32, fill: u32, coverage: f32) -> u32 {
    [0, 8, 16].into_iter().fold(0, |out, shift| {
        let (b, f) = (
            ((behind >> shift) & 255) as f32,
            ((fill >> shift) & 255) as f32,
        );
        out | (((b + (f - b) * coverage + 0.5).clamp(0.0, 255.0) as u32) << shift)
    })
}
