//! Pixel alpha helpers that do not need Windows, so they are tested on every host.

/// Premultiplied BGRA to straight BGRA, in place. Opaque and fully transparent pixels are kept.
pub fn unpremultiply(bgra: &mut [u8]) {
    for p in bgra.as_chunks_mut::<4>().0.iter_mut() {
        let a = u32::from(p[3]);
        if a != 0 && a != 255 {
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::unpremultiply;

    #[test]
    fn restores_straight_alpha() {
        // Half alpha: premultiplied (64, 32, 16) is straight (128, 64, 32).
        let mut px = [64u8, 32, 16, 128];
        unpremultiply(&mut px);
        assert_eq!(px, [128, 64, 32, 128]);
    }

    #[test]
    fn keeps_opaque_and_transparent_pixels() {
        let mut px = [10u8, 20, 30, 255, 7, 8, 9, 0];
        unpremultiply(&mut px);
        assert_eq!(px, [10, 20, 30, 255, 7, 8, 9, 0]);
    }

    #[test]
    fn never_overflows_on_inconsistent_input() {
        // A channel larger than alpha is invalid premultiplied data; the result is clamped.
        let mut px = [250u8, 250, 250, 10];
        unpremultiply(&mut px);
        assert_eq!(px, [255, 255, 255, 10]);
    }
}
