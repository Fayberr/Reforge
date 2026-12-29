//! Two-phase filter for 2x video. The shared image viewer deliberately uses
//! nearest-neighbour at this zoom, which makes chroma edges visibly blocky.
use reforge_kit::color::DirtyRect;
use reforge_win::image_io::DecodedImage;

#[inline]
fn filter<const HORIZONTAL: bool>(near: u32, center: u32, far: u32) -> u32 {
    // Separate the channels into 16-bit lanes to avoid cross-channel carries.
    let lanes = |p: u32| (u64::from(p) | (u64::from(p) << 24)) & 0xff00ff00ff;
    let weights = if HORIZONTAL { (5, 10, 1) } else { (3, 12, 1) };
    let sum = (weights.0 * lanes(near)
        + weights.1 * lanes(center)
        + weights.2 * lanes(far)
        + 0x800080008)
        >> 4;
    0xff000000 | (sum as u32 & 0xff00ff) | ((sum >> 24) as u32 & 0xff00)
}

pub fn double_video(dst: &mut [u32], stride: usize, image: &DecodedImage, clip: DirtyRect) {
    let w = image.width as usize;
    let h = image.height as usize;
    let mut row = vec![0; w];
    let x0 = clip.0 as usize / 2;
    let x1 = (clip.2 as usize).div_ceil(2).min(w);
    for y in clip.1 as usize..(clip.3 as usize).min(h * 2) {
        let cy = y / 2;
        let above = cy.saturating_sub(1);
        let below = (cy + 1).min(h - 1);
        let (near, far) = if y % 2 == 0 {
            (above, below)
        } else {
            (below, above)
        };
        let src = &image.bgra;
        for x in x0.saturating_sub(1)..(x1 + 1).min(w) {
            row[x] = filter::<false>(src[near * w + x], src[cy * w + x], src[far * w + x]);
        }
        let out = &mut dst[y * stride..(y + 1) * stride];
        for x in x0..x1 {
            let left = row[x.saturating_sub(1)];
            let right = row[(x + 1).min(w - 1)];
            out[2 * x] = filter::<true>(left, row[x], right);
            out[2 * x + 1] = filter::<true>(right, row[x], left);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipped_repaint_matches_full_frame() {
        let image = DecodedImage {
            width: 3,
            height: 2,
            bgra: vec![0, 0xff0000, 0xff00, 0xff, 0xffffff, 0x888888],
            opaque: true,
            format_label: String::new(),
        };
        let mut frame = [0; 24];
        let mut clip = [0; 24];
        double_video(&mut frame, 6, &image, (0, 0, 6, 4));
        double_video(&mut clip, 6, &image, (2, 1, 4, 3));
        for i in 0..24 {
            assert_eq!(
                clip[i],
                if (2..4).contains(&(i % 6)) && (1..3).contains(&(i / 6)) {
                    frame[i]
                } else {
                    0
                }
            );
        }
    }

    #[test]
    fn filter_preserves_solids_and_channel_boundaries() {
        for p in [0xff00ff, 0xffff, 0x112233, 0xffffff, 0x00ff00] {
            assert_eq!(filter::<false>(p, p, p), 0xff000000 | p);
        }
        assert_eq!(filter::<false>(0xff0000, 0xff00, 0xff), 0xff30bf10);
    }
}
