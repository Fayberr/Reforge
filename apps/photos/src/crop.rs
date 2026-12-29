//! Portable crop math for the `Bearbeiten` crop tool: the crop rectangle in image pixels, handle
//! dragging with optional aspect lock, screen mapping, pixel cropping and copy file naming.

use std::path::{Path, PathBuf};

use reforge_kit::color::DirtyRect;
use reforge_win::image_io::DecodedImage;

/// Smallest crop edge in image pixels (or the whole image edge if that is smaller).
pub const MIN_CROP: i32 = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AspectPreset {
    #[default]
    Free,
    Wide,
    Classic,
    Square,
}

impl AspectPreset {
    pub const ALL: [AspectPreset; 4] = [
        AspectPreset::Free,
        AspectPreset::Wide,
        AspectPreset::Classic,
        AspectPreset::Square,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Free => "Frei",
            Self::Wide => "16:9",
            Self::Classic => "4:3",
            Self::Square => "1:1",
        }
    }

    /// Width to height ratio, `None` for free cropping.
    pub fn ratio(self) -> Option<f64> {
        match self {
            Self::Free => None,
            Self::Wide => Some(16.0 / 9.0),
            Self::Classic => Some(4.0 / 3.0),
            Self::Square => Some(1.0),
        }
    }
}

/// A crop rectangle in image pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CropRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CropHandle {
    Move,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl CropHandle {
    /// Horizontal direction the handle pulls: -1 left edge, 1 right edge, 0 neither.
    fn dir_x(self) -> i32 {
        match self {
            Self::Left | Self::TopLeft | Self::BottomLeft => -1,
            Self::Right | Self::TopRight | Self::BottomRight => 1,
            _ => 0,
        }
    }

    fn dir_y(self) -> i32 {
        match self {
            Self::Top | Self::TopLeft | Self::TopRight => -1,
            Self::Bottom | Self::BottomLeft | Self::BottomRight => 1,
            _ => 0,
        }
    }
}

impl CropRect {
    pub fn full(img_w: u32, img_h: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            w: img_w.max(1) as i32,
            h: img_h.max(1) as i32,
        }
    }

    /// The largest centered rectangle of the preset's ratio (the whole image for `Free`).
    pub fn for_preset(preset: AspectPreset, img_w: u32, img_h: u32) -> Self {
        let full = Self::full(img_w, img_h);
        let Some(ratio) = preset.ratio() else {
            return full;
        };
        let w = ((full.h as f64 * ratio).round() as i32).clamp(1, full.w);
        let h = ((w as f64 / ratio).round() as i32).clamp(1, full.h);
        Self {
            x: (full.w - w) / 2,
            y: (full.h - h) / 2,
            w,
            h,
        }
    }

    pub fn is_full(&self, img_w: u32, img_h: u32) -> bool {
        *self == Self::full(img_w, img_h)
    }

    /// The rectangle after dragging `handle` by `(dx, dy)` image pixels from `self`. It always
    /// stays inside the image; with a ratio the opposite edge or corner stays anchored.
    pub fn dragged(
        self,
        handle: CropHandle,
        dx: i32,
        dy: i32,
        img_w: u32,
        img_h: u32,
        preset: AspectPreset,
    ) -> Self {
        let (iw, ih) = (img_w.max(1) as i32, img_h.max(1) as i32);
        if handle == CropHandle::Move {
            return Self {
                x: self.x.saturating_add(dx).clamp(0, (iw - self.w).max(0)),
                y: self.y.saturating_add(dy).clamp(0, (ih - self.h).max(0)),
                ..self
            };
        }
        let (sx, sy) = (handle.dir_x(), handle.dir_y());
        let min_w = MIN_CROP.min(iw);
        let min_h = MIN_CROP.min(ih);
        // Room between the anchored edge and the image border in the pulled direction.
        let right = self.x + self.w;
        let bottom = self.y + self.h;
        let room_w = match sx {
            -1 => right,
            1 => iw - self.x,
            _ => iw,
        };
        let room_h = match sy {
            -1 => bottom,
            1 => ih - self.y,
            _ => ih,
        };
        let want_w = self.w.saturating_add(dx.saturating_mul(sx));
        let want_h = self.h.saturating_add(dy.saturating_mul(sy));

        let (w, h) = match preset.ratio() {
            None => (
                want_w.clamp(min_w.min(room_w), room_w),
                want_h.clamp(min_h.min(room_h), room_h),
            ),
            Some(ratio) => {
                let wanted = match (sx, sy) {
                    (_, 0) => want_w as f64,
                    (0, _) => want_h as f64 * ratio,
                    _ => (want_w as f64).max(want_h as f64 * ratio),
                };
                let max_w = (room_w as f64).min(room_h as f64 * ratio).max(1.0);
                let low = (min_w as f64).max(min_h as f64 * ratio).min(max_w);
                let w = wanted.clamp(low, max_w);
                (
                    (w.round() as i32).clamp(1, room_w),
                    ((w / ratio).round() as i32).clamp(1, room_h),
                )
            }
        };

        let x = match sx {
            -1 => right - w,
            1 => self.x,
            // A vertical edge drag with a locked ratio keeps the horizontal center.
            _ => (self.x + (self.w - w) / 2).clamp(0, iw - w),
        };
        let y = match sy {
            -1 => bottom - h,
            1 => self.y,
            _ => (self.y + (self.h - h) / 2).clamp(0, ih - h),
        };
        Self { x, y, w, h }
    }

    /// Window coordinates of the rectangle for an image drawn at `(ox, oy)` with `scale`.
    pub fn to_screen(self, ox: f64, oy: f64, scale: f64) -> DirtyRect {
        (
            (ox + self.x as f64 * scale).round() as i32,
            (oy + self.y as f64 * scale).round() as i32,
            (ox + (self.x + self.w) as f64 * scale).round() as i32,
            (oy + (self.y + self.h) as f64 * scale).round() as i32,
        )
    }
}

/// Which handle of the on-screen rectangle `r` is at `(x, y)`, with `tol` pixels of slack.
/// Corners win over edges, the inside moves.
pub fn hit_handle(r: DirtyRect, x: i32, y: i32, tol: i32) -> Option<CropHandle> {
    if x < r.0 - tol || x > r.2 + tol || y < r.1 - tol || y > r.3 + tol {
        return None;
    }
    let near = |v: i32, edge: i32| (v - edge).abs() <= tol;
    let (l, rt) = (near(x, r.0), near(x, r.2));
    let (t, b) = (near(y, r.1), near(y, r.3));
    Some(match (l, rt, t, b) {
        (true, _, true, _) => CropHandle::TopLeft,
        (_, true, true, _) => CropHandle::TopRight,
        (true, _, _, true) => CropHandle::BottomLeft,
        (_, true, _, true) => CropHandle::BottomRight,
        (true, _, _, _) => CropHandle::Left,
        (_, true, _, _) => CropHandle::Right,
        (_, _, true, _) => CropHandle::Top,
        (_, _, _, true) => CropHandle::Bottom,
        _ => CropHandle::Move,
    })
}

/// A copy of the pixels inside `rect` (clipped to the image).
pub fn crop_image(img: &DecodedImage, rect: CropRect) -> DecodedImage {
    let (iw, ih) = (img.width as i32, img.height as i32);
    let x = rect.x.clamp(0, (iw - 1).max(0));
    let y = rect.y.clamp(0, (ih - 1).max(0));
    let w = rect.w.clamp(1, (iw - x).max(1));
    let h = rect.h.clamp(1, (ih - y).max(1));
    let mut bgra = Vec::with_capacity((w * h) as usize);
    for row in y..y + h {
        let start = row as usize * iw as usize + x as usize;
        bgra.extend_from_slice(&img.bgra[start..start + w as usize]);
    }
    DecodedImage {
        width: w as u32,
        height: h as u32,
        bgra,
        opaque: img.opaque,
        format_label: img.format_label.clone(),
    }
}

/// `<stem>_bearbeitet.png` next to `source`, numbered if that already exists, so neither the
/// original nor an earlier copy is ever overwritten.
pub fn edited_copy_path(source: &Path, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let parent = source.parent().unwrap_or_else(|| Path::new("."));
    let stem = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Bild".to_string());
    let mut path = parent.join(format!("{stem}_bearbeitet.png"));
    let mut n = 2u32;
    while exists(&path) {
        path = parent.join(format!("{stem}_bearbeitet ({n}).png"));
        n += 1;
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered(w: u32, h: u32) -> DecodedImage {
        DecodedImage {
            width: w,
            height: h,
            bgra: (0..w * h).collect(),
            opaque: true,
            format_label: "PNG".to_string(),
        }
    }

    #[test]
    fn presets_are_centered_and_as_large_as_possible() {
        let full = CropRect::full(2560, 1440);
        assert_eq!(
            CropRect::for_preset(AspectPreset::Free, 2560, 1440),
            CropRect {
                x: 0,
                y: 0,
                w: 2560,
                h: 1440
            }
        );
        assert_eq!(CropRect::for_preset(AspectPreset::Wide, 2560, 1440), full);
        let square = CropRect::for_preset(AspectPreset::Square, 2560, 1440);
        assert_eq!(
            (square.x, square.y, square.w, square.h),
            (560, 0, 1440, 1440)
        );
        let tall = CropRect::for_preset(AspectPreset::Classic, 600, 1200);
        assert_eq!((tall.x, tall.y, tall.w, tall.h), (0, 375, 600, 450));
    }

    #[test]
    fn free_drag_moves_edges_and_clamps_to_the_image() {
        let r = CropRect::full(1000, 800);
        let a = r.dragged(CropHandle::TopLeft, 100, 50, 1000, 800, AspectPreset::Free);
        assert_eq!((a.x, a.y, a.w, a.h), (100, 50, 900, 750));
        // Dragging far past the opposite edge stops at the minimum size.
        let b = a.dragged(CropHandle::Left, 5000, 0, 1000, 800, AspectPreset::Free);
        assert_eq!((b.x, b.w), (1000 - MIN_CROP, MIN_CROP));
        // Outward drags stop at the image border.
        let c = a.dragged(
            CropHandle::TopLeft,
            -999,
            -999,
            1000,
            800,
            AspectPreset::Free,
        );
        assert_eq!(c, r);
        // Moving keeps the size and stays inside.
        let d = CropRect {
            x: 100,
            y: 100,
            w: 200,
            h: 200,
        }
        .dragged(CropHandle::Move, 9999, -9999, 1000, 800, AspectPreset::Free);
        assert_eq!((d.x, d.y, d.w, d.h), (800, 0, 200, 200));
    }

    #[test]
    fn locked_ratio_drag_keeps_ratio_and_anchor() {
        let preset = AspectPreset::Square;
        let r = CropRect::for_preset(preset, 2000, 1000);
        assert_eq!((r.x, r.y, r.w, r.h), (500, 0, 1000, 1000));
        let a = r.dragged(CropHandle::BottomRight, -400, -100, 2000, 1000, preset);
        assert_eq!((a.x, a.y, a.w, a.h), (500, 0, 900, 900));
        let b = a.dragged(CropHandle::TopLeft, -5000, -5000, 2000, 1000, preset);
        // The bottom right corner (1400, 900) stays put.
        assert_eq!((b.x + b.w, b.y + b.h, b.w, b.h), (1400, 900, 900, 900));
        for preset in [
            AspectPreset::Wide,
            AspectPreset::Classic,
            AspectPreset::Square,
        ] {
            let ratio = preset.ratio().unwrap();
            let start = CropRect::for_preset(preset, 1920, 1280);
            for handle in [
                CropHandle::Left,
                CropHandle::Right,
                CropHandle::Top,
                CropHandle::Bottom,
                CropHandle::TopLeft,
                CropHandle::BottomRight,
            ] {
                for delta in [-3000, -333, -1, 1, 250, 3000] {
                    let c = start.dragged(handle, delta, delta, 1920, 1280, preset);
                    assert!(c.x >= 0 && c.y >= 0, "{preset:?} {handle:?} {delta}: {c:?}");
                    assert!(c.x + c.w <= 1920 && c.y + c.h <= 1280, "{c:?}");
                    assert!(
                        (c.w as f64 / ratio - c.h as f64).abs() <= 1.0,
                        "{preset:?} {handle:?} {delta}: {c:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn screen_mapping_and_handle_hits() {
        let r = CropRect {
            x: 100,
            y: 100,
            w: 800,
            h: 600,
        }
        .to_screen(10.0, 20.0, 0.5);
        assert_eq!(r, (60, 70, 460, 370));
        assert_eq!(hit_handle(r, 58, 72, 8), Some(CropHandle::TopLeft));
        assert_eq!(hit_handle(r, 461, 369, 8), Some(CropHandle::BottomRight));
        assert_eq!(hit_handle(r, 260, 66, 8), Some(CropHandle::Top));
        assert_eq!(hit_handle(r, 464, 200, 8), Some(CropHandle::Right));
        assert_eq!(hit_handle(r, 260, 200, 8), Some(CropHandle::Move));
        assert_eq!(hit_handle(r, 500, 200, 8), None);
    }

    #[test]
    fn crop_image_copies_exactly_the_selected_rows() {
        let img = numbered(5, 4);
        let out = crop_image(
            &img,
            CropRect {
                x: 1,
                y: 2,
                w: 3,
                h: 2,
            },
        );
        assert_eq!((out.width, out.height), (3, 2));
        assert_eq!(out.bgra, vec![11, 12, 13, 16, 17, 18]);
        // Out of range rectangles are clipped instead of panicking.
        let clipped = crop_image(
            &img,
            CropRect {
                x: 4,
                y: 3,
                w: 10,
                h: 10,
            },
        );
        assert_eq!(
            (clipped.width, clipped.height, clipped.bgra),
            (1, 1, vec![19])
        );
    }

    #[test]
    fn copy_name_never_overwrites() {
        let src = Path::new("pics/holiday.jpg");
        assert_eq!(
            edited_copy_path(src, |_| false),
            Path::new("pics").join("holiday_bearbeitet.png")
        );
        let taken = [
            Path::new("pics").join("holiday_bearbeitet.png"),
            Path::new("pics").join("holiday_bearbeitet (2).png"),
        ];
        assert_eq!(
            edited_copy_path(src, |p| taken.iter().any(|t| t == p)),
            Path::new("pics").join("holiday_bearbeitet (3).png")
        );
    }

    #[test]
    fn tiny_and_large_images_crop_and_clamp_safely() {
        // 1x1 and 16x16 images with every preset and extreme drags.
        for (w, h) in [(1, 1), (16, 16), (4000, 3000)] {
            for preset in AspectPreset::ALL {
                let start = CropRect::for_preset(preset, w, h);
                assert!(start.x >= 0 && start.y >= 0);
                assert!(start.w >= 1 && start.h >= 1);
                assert!(start.x + start.w <= w as i32 && start.y + start.h <= h as i32);
                for handle in [
                    CropHandle::Move,
                    CropHandle::Left,
                    CropHandle::Right,
                    CropHandle::Top,
                    CropHandle::Bottom,
                    CropHandle::TopLeft,
                    CropHandle::BottomRight,
                ] {
                    for (dx, dy) in [(-10_000, -10_000), (10_000, 10_000), (500, -500)] {
                        let c = start.dragged(handle, dx, dy, w, h, preset);
                        assert!(c.x >= 0 && c.y >= 0, "{w}x{h} {preset:?} {handle:?}: {c:?}");
                        assert!(c.w >= 1 && c.h >= 1, "{w}x{h} {preset:?} {handle:?}: {c:?}");
                        assert!(c.x + c.w <= w as i32 && c.y + c.h <= h as i32);
                    }
                }
            }
        }
        let one = numbered(1, 1);
        let cropped = crop_image(&one, CropRect::full(1, 1));
        assert_eq!(
            (cropped.width, cropped.height, cropped.bgra),
            (1, 1, vec![0])
        );
    }
}
