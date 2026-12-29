//! Text composition into a premultiplied intermediate surface, then onto its backdrop.
//! Each render-target write quantizes to UNORM8. Combining the two operations changes pixels.

/// The color and alpha of a surface before text, and the opaque color behind that surface.
/// `premultiplied` contains RGB already multiplied by `alpha`, both in encoded color space.
#[derive(Clone, Copy, Debug)]
pub struct TextSurface {
    pub premultiplied: u32,
    pub alpha: u8,
    pub backdrop: u32,
}

impl TextSurface {
    /// Composite glyph coverage and brush opacity, preserving the intermediate quantization.
    pub fn blend(self, coverage: u8, rgb: u32, opacity: u8) -> u32 {
        let mul = |a: u32, b: u32| (a * b + 127) / 255;
        let a = mul(coverage as u32, opacity as u32);
        let alpha = a + mul(self.alpha as u32, 255 - a);
        let mut out = 0;
        for shift in [0, 8, 16] {
            let source =
                mul((rgb >> shift) & 255, a) + mul((self.premultiplied >> shift) & 255, 255 - a);
            // The final surface composition uses +128, the primitive tint uses +127.
            // Keeping these two quantizers distinct is visible at coverage 31 on background 44.
            let value = source + (((self.backdrop >> shift) & 255) * (255 - alpha) + 128) / 255;
            out |= value.min(255) << shift;
        }
        out
    }

    pub fn background(self) -> u32 {
        self.blend(0, 0, 255)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_coverage_replaces_any_translucent_surface() {
        let surface = TextSurface {
            premultiplied: 0x112233,
            alpha: 128,
            backdrop: 0x765432,
        };
        assert_eq!(surface.blend(255, 0xabcdef, 255), 0xabcdef);
        assert_eq!(surface.blend(255, 0xabcdef, 0), surface.background());
    }

    #[test]
    fn opaque_intermediate_ignores_the_backdrop() {
        let surface = TextSurface {
            premultiplied: 0x123456,
            alpha: 255,
            backdrop: 0xffffff,
        };
        let other = TextSurface {
            backdrop: 0,
            ..surface
        };
        for coverage in 0..=255 {
            assert_eq!(
                surface.blend(coverage, 0xfedcba, 197),
                other.blend(coverage, 0xfedcba, 197)
            );
        }
    }
}
