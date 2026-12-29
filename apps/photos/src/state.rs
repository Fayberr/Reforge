//! Portable theme tokens, viewport math, folder gallery, bounded LRU image cache,
//! layout geometry, and settings for Reforge Photos.

use std::{
    cmp::Ordering,
    path::{Path, PathBuf},
    sync::Arc,
};

use reforge_kit::{color::DirtyRect, settings::WindowRect};
use reforge_win::image_io::{DecodedImage, is_viewable_image_ext};
use serde::{Deserialize, Serialize};

pub use crate::crop::AspectPreset;
pub use crate::theme::PhotosTheme;

/// Which edit UI is showing below the top bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditMode {
    #[default]
    Off,
    /// Brightness, contrast, rotate and flip.
    Adjust,
    /// The crop rectangle is on the image.
    Crop,
}

/// Persisted viewer preferences (`%LOCALAPPDATA%\Reforge\photos.json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PhotosSettings {
    pub window: Option<WindowRect>,
    pub show_info: bool,
    pub show_filmstrip: bool,
    pub checker_bg: bool,
}

impl Default for PhotosSettings {
    fn default() -> Self {
        Self {
            window: None,
            show_info: false,
            show_filmstrip: false,
            checker_bg: true,
        }
    }
}

pub const MIN_ZOOM: f64 = 0.05;
pub const MAX_ZOOM: f64 = 32.0;
pub const SLIDER_MAX_ZOOM: f64 = 8.0;

pub const ZOOM_STEPS: &[f64] = &[
    0.05, 0.1, 0.15, 0.2, 0.25, 0.33, 0.5, 0.67, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0,
    12.0, 16.0, 24.0, 32.0,
];

/// Map a zoom scale onto slider position `0.0..=1.0` using a logarithmic curve anchored at
/// `fit_scale` (so fit zoom rests at the left end, matching stock Windows 11 Photos).
pub fn zoom_slider_fraction(scale: f64, fit_scale: f64) -> f64 {
    let min_s = fit_scale.clamp(0.10, 1.0);
    let max_s = SLIDER_MAX_ZOOM.max(min_s * 1.1);
    let s = scale.clamp(min_s, max_s);
    ((s / min_s).ln() / (max_s / min_s).ln()).clamp(0.0, 1.0)
}

/// Convert slider position `0.0..=1.0` back to a zoom scale anchored at `fit_scale`.
pub fn scale_from_slider_fraction(t: f64, fit_scale: f64) -> f64 {
    let min_s = fit_scale.clamp(0.10, 1.0);
    let max_s = SLIDER_MAX_ZOOM.max(min_s * 1.1);
    let ct = t.clamp(0.0, 1.0);
    (min_s * (max_s / min_s).powf(ct)).clamp(MIN_ZOOM, MAX_ZOOM)
}

/// Compact German file size formatter matching stock Photos (`3,2 MB`, `420 KB`, `512 B`).
pub fn format_size_compact_de(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB).replace('.', ",")
    } else if b >= MB {
        format!("{:.1} MB", b / MB).replace('.', ",")
    } else if b >= KB {
        let kb = b / KB;
        if kb >= 100.0 {
            format!("{:.0} KB", kb.round())
        } else {
            format!("{kb:.1} KB").replace('.', ",")
        }
    } else {
        format!("{bytes} B")
    }
}

/// Zoom state: automatic fit (never upscaling small images past 1:1) or explicit factor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ZoomMode {
    #[default]
    Fit,
    Custom(f64),
}

/// Camera transform for the image canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Viewport {
    pub zoom: ZoomMode,
    /// Horizontal pan offset relative to the centered position, in destination pixels.
    pub pan_x: f64,
    /// Vertical pan offset relative to the centered position, in destination pixels.
    pub pan_y: f64,
}

impl Viewport {
    pub fn fit_scale(img_w: u32, img_h: u32, canvas_w: i32, canvas_h: i32) -> f64 {
        if img_w == 0 || img_h == 0 {
            return 1.0;
        }
        let margin = PhotosTheme::CANVAS_MARGIN as f64;
        let avail_w = (canvas_w as f64 - 2.0 * margin).max(1.0);
        let avail_h = (canvas_h as f64 - 2.0 * margin).max(1.0);
        let sx = avail_w / img_w as f64;
        let sy = avail_h / img_h as f64;
        sx.min(sy).min(1.0).clamp(MIN_ZOOM, MAX_ZOOM)
    }

    pub fn effective_scale(&self, img_w: u32, img_h: u32, canvas_w: i32, canvas_h: i32) -> f64 {
        match self.zoom {
            ZoomMode::Fit => Self::fit_scale(img_w, img_h, canvas_w, canvas_h),
            ZoomMode::Custom(s) if s.is_finite() => s.clamp(MIN_ZOOM, MAX_ZOOM),
            ZoomMode::Custom(_) => Self::fit_scale(img_w, img_h, canvas_w, canvas_h),
        }
    }

    fn clamped_pan(
        &self,
        img_w: u32,
        img_h: u32,
        canvas_rect: DirtyRect,
        scale: f64,
    ) -> (f64, f64) {
        if matches!(self.zoom, ZoomMode::Fit) {
            return (0.0, 0.0);
        }
        let cw = (canvas_rect.2 - canvas_rect.0).max(1) as f64;
        let ch = (canvas_rect.3 - canvas_rect.1).max(1) as f64;
        let max_x = ((img_w as f64 * scale - cw) * 0.5).max(0.0);
        let max_y = ((img_h as f64 * scale - ch) * 0.5).max(0.0);
        (
            self.pan_x.clamp(-max_x, max_x),
            self.pan_y.clamp(-max_y, max_y),
        )
    }

    pub fn clamp_pan(&mut self, img_w: u32, img_h: u32, canvas_rect: DirtyRect) {
        let cw = (canvas_rect.2 - canvas_rect.0).max(1);
        let ch = (canvas_rect.3 - canvas_rect.1).max(1);
        let scale = self.effective_scale(img_w, img_h, cw, ch);
        let (px, py) = self.clamped_pan(img_w, img_h, canvas_rect, scale);
        self.pan_x = px;
        self.pan_y = py;
    }

    /// Top-left destination coordinate of the image inside the window.
    pub fn image_origin(&self, img_w: u32, img_h: u32, canvas_rect: DirtyRect) -> (f64, f64) {
        let cw = (canvas_rect.2 - canvas_rect.0).max(1);
        let ch = (canvas_rect.3 - canvas_rect.1).max(1);
        let scale = self.effective_scale(img_w, img_h, cw, ch);
        let (px, py) = self.clamped_pan(img_w, img_h, canvas_rect, scale);
        let ox = canvas_rect.0 as f64 + (cw as f64 - img_w as f64 * scale) * 0.5 + px;
        let oy = canvas_rect.1 as f64 + (ch as f64 - img_h as f64 * scale) * 0.5 + py;
        (ox, oy)
    }

    /// Whether dragging the image in the current view can pan horizontally or vertically.
    pub fn can_pan(&self, img_w: u32, img_h: u32, canvas_rect: DirtyRect) -> bool {
        let cw = (canvas_rect.2 - canvas_rect.0).max(1);
        let ch = (canvas_rect.3 - canvas_rect.1).max(1);
        let scale = self.effective_scale(img_w, img_h, cw, ch);
        img_w as f64 * scale > cw as f64 + 0.5 || img_h as f64 * scale > ch as f64 + 0.5
    }

    /// Zoom by multiplicative `factor`, keeping the image pixel under `(cursor_x, cursor_y)` fixed.
    pub fn zoom_at(
        &mut self,
        factor: f64,
        cursor_x: f64,
        cursor_y: f64,
        canvas_rect: DirtyRect,
        img_w: u32,
        img_h: u32,
    ) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let cw = (canvas_rect.2 - canvas_rect.0).max(1);
        let ch = (canvas_rect.3 - canvas_rect.1).max(1);
        let cur_scale = self.effective_scale(img_w, img_h, cw, ch);
        self.set_zoom_at(
            cur_scale * factor,
            cursor_x,
            cursor_y,
            canvas_rect,
            img_w,
            img_h,
        );
    }

    /// Set exact zoom `target_scale`, anchored around `(cursor_x, cursor_y)`.
    pub fn set_zoom_at(
        &mut self,
        target_scale: f64,
        cursor_x: f64,
        cursor_y: f64,
        canvas_rect: DirtyRect,
        img_w: u32,
        img_h: u32,
    ) {
        if !target_scale.is_finite() || img_w == 0 || img_h == 0 {
            return;
        }
        let cw = (canvas_rect.2 - canvas_rect.0).max(1);
        let ch = (canvas_rect.3 - canvas_rect.1).max(1);
        let old_scale = self.effective_scale(img_w, img_h, cw, ch);
        let (old_ox, old_oy) = self.image_origin(img_w, img_h, canvas_rect);
        let img_x = (cursor_x - old_ox) / old_scale;
        let img_y = (cursor_y - old_oy) / old_scale;

        let new_scale = target_scale.clamp(MIN_ZOOM, MAX_ZOOM);
        self.zoom = ZoomMode::Custom(new_scale);
        let center_x = canvas_rect.0 as f64 + (cw as f64 - img_w as f64 * new_scale) * 0.5;
        let center_y = canvas_rect.1 as f64 + (ch as f64 - img_h as f64 * new_scale) * 0.5;
        self.pan_x = (cursor_x - img_x * new_scale) - center_x;
        self.pan_y = (cursor_y - img_y * new_scale) - center_y;
        self.clamp_pan(img_w, img_h, canvas_rect);
    }

    /// Step zoom up or down along `ZOOM_STEPS`, anchored at `(cursor_x, cursor_y)`.
    pub fn step_zoom(
        &mut self,
        zoom_in: bool,
        cursor_x: f64,
        cursor_y: f64,
        canvas_rect: DirtyRect,
        img_w: u32,
        img_h: u32,
    ) {
        let cw = (canvas_rect.2 - canvas_rect.0).max(1);
        let ch = (canvas_rect.3 - canvas_rect.1).max(1);
        let cur = self.effective_scale(img_w, img_h, cw, ch);
        let next = if zoom_in {
            ZOOM_STEPS
                .iter()
                .copied()
                .find(|&s| s > cur + 1e-3)
                .unwrap_or(MAX_ZOOM)
        } else {
            ZOOM_STEPS
                .iter()
                .rev()
                .copied()
                .find(|&s| s < cur - 1e-3)
                .unwrap_or(MIN_ZOOM)
        };
        self.set_zoom_at(next, cursor_x, cursor_y, canvas_rect, img_w, img_h);
    }

    pub fn pan_by(&mut self, dx: f64, dy: f64, canvas_rect: DirtyRect, img_w: u32, img_h: u32) {
        if matches!(self.zoom, ZoomMode::Fit) {
            return;
        }
        self.pan_x += dx;
        self.pan_y += dy;
        self.clamp_pan(img_w, img_h, canvas_rect);
    }

    pub fn reset_fit(&mut self) {
        self.zoom = ZoomMode::Fit;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }

    /// Toggle between `Fit` and `100%` (anchored at cursor when zooming in).
    pub fn toggle_fit_or_100(
        &mut self,
        cursor_x: f64,
        cursor_y: f64,
        canvas_rect: DirtyRect,
        img_w: u32,
        img_h: u32,
    ) {
        let cw = (canvas_rect.2 - canvas_rect.0).max(1);
        let ch = (canvas_rect.3 - canvas_rect.1).max(1);
        let fit = Self::fit_scale(img_w, img_h, cw, ch);
        let cur = self.effective_scale(img_w, img_h, cw, ch);
        if matches!(self.zoom, ZoomMode::Fit) && fit < 0.999 {
            self.set_zoom_at(1.0, cursor_x, cursor_y, canvas_rect, img_w, img_h);
        } else if (cur - 1.0).abs() < 1e-3 && fit < 0.999 {
            self.reset_fit();
        } else if matches!(self.zoom, ZoomMode::Fit) {
            // Small image that already fits at 1:1 toggles to 200% on double-click.
            self.set_zoom_at(2.0, cursor_x, cursor_y, canvas_rect, img_w, img_h);
        } else {
            self.reset_fit();
        }
    }

    pub fn zoom_percent(&self, img_w: u32, img_h: u32, canvas_rect: DirtyRect) -> u32 {
        let cw = (canvas_rect.2 - canvas_rect.0).max(1);
        let ch = (canvas_rect.3 - canvas_rect.1).max(1);
        (self.effective_scale(img_w, img_h, cw, ch) * 100.0).round() as u32
    }
}

/// Natural filename comparison approximating Windows `StrCmpLogicalW` for ASCII digits
/// and case-insensitive Unicode text.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = 0usize;
    let mut j = 0usize;

    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let a_start = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let b_start = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let a_digits = &ab[a_start..i];
            let b_digits = &bb[b_start..j];
            let a_trim = trim_leading_zeros(a_digits);
            let b_trim = trim_leading_zeros(b_digits);
            let ord = a_trim
                .len()
                .cmp(&b_trim.len())
                .then_with(|| a_trim.cmp(b_trim));
            if ord != Ordering::Equal {
                return ord;
            }
            // Equal numeric value: match StrCmpLogicalW tie-break (longer leading-zero run first
            // only matters if strings differ otherwise; keep deterministic order).
            let zero_ord = a_digits.len().cmp(&b_digits.len());
            if zero_ord != Ordering::Equal {
                return zero_ord;
            }
        } else {
            let ca = a[i..].chars().next().unwrap();
            let cb = b[j..].chars().next().unwrap();
            let ord = cmp_chars_ci(ca, cb);
            if ord != Ordering::Equal {
                return ord;
            }
            i += ca.len_utf8();
            j += cb.len_utf8();
        }
    }

    ab.len().cmp(&bb.len())
}

fn trim_leading_zeros(digits: &[u8]) -> &[u8] {
    let first_nz = digits
        .iter()
        .position(|&b| b != b'0')
        .unwrap_or(digits.len());
    &digits[first_nz..]
}

fn cmp_chars_ci(a: char, b: char) -> Ordering {
    let mut la = a.to_lowercase();
    let mut lb = b.to_lowercase();
    loop {
        match (la.next(), lb.next()) {
            (Some(ca), Some(cb)) => {
                let ord = ca.cmp(&cb);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
        }
    }
}

fn file_name_key(path: &Path) -> String {
    let s = path.to_string_lossy();
    s.rsplit(['/', '\\'])
        .next()
        .unwrap_or(s.as_ref())
        .to_string()
}

fn paths_match(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

/// Naturally sorted list of viewable images in a folder.
#[derive(Clone, Debug, Default)]
pub struct FolderGallery {
    pub items: Vec<PathBuf>,
    pub index: usize,
}

impl FolderGallery {
    pub fn from_paths(mut paths: Vec<PathBuf>, current: Option<&Path>) -> Self {
        paths.sort_by(|a, b| natural_cmp(&file_name_key(a), &file_name_key(b)));
        let index = current
            .and_then(|c| paths.iter().position(|p| paths_match(p, c)))
            .unwrap_or(0);
        Self {
            items: paths,
            index,
        }
    }

    pub fn from_directory(dir: &Path, current: Option<&Path>) -> Self {
        let mut paths = Vec::new();
        if let Ok(read_dir) = std::fs::read_dir(dir) {
            for entry in read_dir.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let is_img = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(is_viewable_image_ext);
                if is_img {
                    paths.push(path);
                }
            }
        }
        Self::from_paths(paths, current)
    }

    pub fn from_target(target: &Path) -> Self {
        if target.is_dir() {
            Self::from_directory(target, None)
        } else {
            let parent = target.parent().filter(|p| !p.as_os_str().is_empty());
            let mut gallery = match parent {
                Some(dir) => Self::from_directory(dir, Some(target)),
                None => Self::default(),
            };
            if gallery.is_empty() && target.is_file() {
                gallery.items.push(target.to_path_buf());
                gallery.index = 0;
            } else if !gallery.select_path(target) && target.is_file() {
                gallery.items.push(target.to_path_buf());
                gallery
                    .items
                    .sort_by(|a, b| natural_cmp(&file_name_key(a), &file_name_key(b)));
                gallery.select_path(target);
            }
            gallery
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn current(&self) -> Option<&Path> {
        self.items.get(self.index).map(PathBuf::as_path)
    }

    pub fn position_label(&self) -> String {
        if self.items.is_empty() {
            String::new()
        } else {
            format!("{} / {}", self.index + 1, self.items.len())
        }
    }

    pub fn next(&mut self) -> Option<&Path> {
        if self.items.len() <= 1 {
            return None;
        }
        self.index = (self.index + 1) % self.items.len();
        self.current()
    }

    pub fn prev(&mut self) -> Option<&Path> {
        if self.items.len() <= 1 {
            return None;
        }
        self.index = (self.index + self.items.len() - 1) % self.items.len();
        self.current()
    }

    pub fn first(&mut self) -> Option<&Path> {
        if self.items.is_empty() {
            return None;
        }
        self.index = 0;
        self.current()
    }

    pub fn last(&mut self) -> Option<&Path> {
        if self.items.is_empty() {
            return None;
        }
        self.index = self.items.len() - 1;
        self.current()
    }

    pub fn select_path(&mut self, path: &Path) -> bool {
        if let Some(pos) = self.items.iter().position(|p| paths_match(p, path)) {
            self.index = pos;
            true
        } else {
            false
        }
    }

    pub fn select_index(&mut self, idx: usize) -> Option<&Path> {
        if idx < self.items.len() {
            self.index = idx;
            self.current()
        } else {
            None
        }
    }

    pub fn remove_current(&mut self) -> Option<PathBuf> {
        if self.items.is_empty() {
            return None;
        }
        let removed = self.items.remove(self.index);
        if !self.items.is_empty() && self.index >= self.items.len() {
            self.index = self.items.len() - 1;
        } else if self.items.is_empty() {
            self.index = 0;
        }
        Some(removed)
    }
}

struct CacheEntry {
    path: PathBuf,
    image: Arc<DecodedImage>,
    bytes: usize,
    last_used: u64,
}

/// Bounded LRU cache of decoded full-resolution images.
pub struct ImageCache {
    entries: Vec<CacheEntry>,
    max_entries: usize,
    max_bytes: usize,
    total_bytes: usize,
    tick: u64,
}

impl Default for ImageCache {
    fn default() -> Self {
        Self::new(Self::MAX_ENTRIES, Self::MAX_BYTES)
    }
}

impl ImageCache {
    pub const MAX_ENTRIES: usize = 5;
    pub const MAX_BYTES: usize = 160 << 20;

    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: Vec::new(),
            max_entries: max_entries.max(1),
            max_bytes,
            total_bytes: 0,
            tick: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.entries.iter().any(|e| paths_match(&e.path, path))
    }

    pub fn get(&mut self, path: &Path) -> Option<Arc<DecodedImage>> {
        let pos = self
            .entries
            .iter()
            .position(|e| paths_match(&e.path, path))?;
        self.tick += 1;
        self.entries[pos].last_used = self.tick;
        Some(Arc::clone(&self.entries[pos].image))
    }

    pub fn insert(&mut self, path: PathBuf, image: Arc<DecodedImage>) {
        let bytes = image.byte_len();
        self.tick += 1;
        if let Some(pos) = self
            .entries
            .iter()
            .position(|e| paths_match(&e.path, &path))
        {
            self.total_bytes = self.total_bytes.saturating_sub(self.entries[pos].bytes);
            self.entries[pos].image = image;
            self.entries[pos].bytes = bytes;
            self.entries[pos].last_used = self.tick;
        } else {
            self.entries.push(CacheEntry {
                path,
                image,
                bytes,
                last_used: self.tick,
            });
            self.total_bytes = self.total_bytes.saturating_add(bytes);
        }
        self.evict_excess();
    }

    pub fn invalidate(&mut self, path: &Path) {
        if let Some(pos) = self.entries.iter().position(|e| paths_match(&e.path, path)) {
            let removed = self.entries.remove(pos);
            self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
        }
    }

    fn evict_excess(&mut self) {
        while self.entries.len() > 1
            && (self.entries.len() > self.max_entries || self.total_bytes > self.max_bytes)
        {
            let Some((oldest_idx, _)) = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.last_used)
            else {
                break;
            };
            let removed = self.entries.remove(oldest_idx);
            self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
        }
    }

    /// Return up to 4 adjacent gallery paths `[next, prev, next+1, prev-1]` not yet cached.
    /// The current image and cached neighbours count as just used, so that loading the missing
    /// ones evicts images further away first.
    pub fn prefetch_targets(&mut self, gallery: &FolderGallery) -> Vec<PathBuf> {
        let len = gallery.len();
        if len <= 1 {
            return Vec::new();
        }
        let idx = gallery.index;
        let offsets = [
            (idx + 1) % len,
            (idx + len - 1) % len,
            (idx + 2) % len,
            (idx + len - 2) % len,
        ];
        let mut seen = vec![idx];
        let mut out = Vec::new();
        for cand in offsets {
            if seen.contains(&cand) {
                continue;
            }
            seen.push(cand);
            let path = &gallery.items[cand];
            if self.get(path).is_none() {
                out.push(path.clone());
            }
        }
        if let Some(current) = gallery.current() {
            let _ = self.get(current);
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitTarget {
    Edit,
    RotateRight,
    Delete,
    Print,
    Share,
    More,
    OpenWith,
    EditBrightnessSlider,
    EditContrastSlider,
    EditRotateLeft,
    EditFlipH,
    EditReset,
    EditSaveCopy,
    EditCrop,
    EditRotateRight,
    CropAspect(AspectPreset),
    CropApply,
    ScanText,
    Filmstrip,
    Slideshow,
    BottomInfo,
    ZoomFit,
    ZoomPercent,
    ZoomOut,
    ZoomSlider,
    ZoomIn,
    Fullscreen,
    PrevArrow,
    NextArrow,
    FilmItem(usize),
    InfoOpenLocation,
    InfoCopyPath,
}

impl HitTarget {
    pub fn uia_id(self) -> i32 {
        match self {
            Self::Edit => 9,
            Self::RotateRight => 11,
            Self::Delete => 13,
            Self::Print => 14,
            Self::Share => 15,
            Self::More => 16,
            Self::OpenWith => 17,
            Self::EditBrightnessSlider => 18,
            Self::EditContrastSlider => 19,
            Self::EditRotateLeft => 50,
            Self::EditFlipH => 51,
            Self::EditReset => 52,
            Self::EditSaveCopy => 53,
            Self::EditCrop => 54,
            Self::EditRotateRight => 55,
            Self::CropApply => 56,
            Self::CropAspect(p) => 60 + p as i32,
            Self::ScanText => 29,
            Self::Filmstrip => 20,
            Self::Slideshow => 21,
            Self::BottomInfo => 22,
            Self::ZoomFit => 23,
            Self::ZoomPercent => 24,
            Self::ZoomOut => 25,
            Self::ZoomSlider => 26,
            Self::ZoomIn => 27,
            Self::Fullscreen => 28,
            Self::PrevArrow => 30,
            Self::NextArrow => 31,
            Self::InfoOpenLocation => 40,
            Self::InfoCopyPath => 41,
            Self::FilmItem(i) => 100 + i as i32,
        }
    }

    pub fn from_uia_id(id: i32) -> Option<Self> {
        match id {
            9 => Some(Self::Edit),
            11 => Some(Self::RotateRight),
            13 => Some(Self::Delete),
            14 => Some(Self::Print),
            15 => Some(Self::Share),
            16 => Some(Self::More),
            17 => Some(Self::OpenWith),
            18 => Some(Self::EditBrightnessSlider),
            19 => Some(Self::EditContrastSlider),
            50 => Some(Self::EditRotateLeft),
            51 => Some(Self::EditFlipH),
            52 => Some(Self::EditReset),
            53 => Some(Self::EditSaveCopy),
            54 => Some(Self::EditCrop),
            55 => Some(Self::EditRotateRight),
            56 => Some(Self::CropApply),
            60..=63 => AspectPreset::ALL
                .get((id - 60) as usize)
                .map(|&p| Self::CropAspect(p)),
            29 => Some(Self::ScanText),
            20 => Some(Self::Filmstrip),
            21 => Some(Self::Slideshow),
            22 => Some(Self::BottomInfo),
            23 => Some(Self::ZoomFit),
            24 => Some(Self::ZoomPercent),
            25 => Some(Self::ZoomOut),
            26 => Some(Self::ZoomSlider),
            27 => Some(Self::ZoomIn),
            28 => Some(Self::Fullscreen),
            30 => Some(Self::PrevArrow),
            31 => Some(Self::NextArrow),
            40 => Some(Self::InfoOpenLocation),
            41 => Some(Self::InfoCopyPath),
            100.. => Some(Self::FilmItem((id - 100) as usize)),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Edit => "Bearbeiten",
            Self::RotateRight => "Nach rechts drehen",
            Self::Delete => "Löschen",
            Self::Print => "Drucken",
            Self::Share => "Teilen",
            Self::More => "Weitere Optionen",
            Self::OpenWith => "Öffnen mit",
            Self::EditBrightnessSlider => "Helligkeit",
            Self::EditContrastSlider => "Kontrast",
            Self::EditRotateLeft => "Nach links drehen",
            Self::EditFlipH => "Horizontal spiegeln",
            Self::EditReset => "Zurücksetzen",
            Self::EditSaveCopy => "Kopie speichern",
            Self::EditCrop => "Zuschneiden",
            Self::EditRotateRight => "Nach rechts drehen",
            Self::CropAspect(p) => p.label(),
            Self::CropApply => "Anwenden",
            Self::ScanText => "Text scannen",
            Self::Filmstrip => "Filmstreifen",
            Self::Slideshow => "Diashow",
            Self::BottomInfo => "Dateiinformationen",
            Self::ZoomFit => "An Fenster anpassen",
            Self::ZoomPercent => "Zoomstufe",
            Self::ZoomOut => "Verkleinern",
            Self::ZoomSlider => "Zoomregler",
            Self::ZoomIn => "Vergrößern",
            Self::Fullscreen => "Vollbild",
            Self::PrevArrow => "Vorheriges Bild",
            Self::NextArrow => "Nächstes Bild",
            Self::InfoOpenLocation => "Dateipfad öffnen",
            Self::InfoCopyPath => "Bild kopieren",
            Self::FilmItem(_) => "Miniaturansicht",
        }
    }

    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Edit => "Bild anpassen (E)",
            Self::RotateRight => "Nach rechts drehen (R)",
            Self::Delete => "Löschen (Entf)",
            Self::Print => "Drucken (Strg+P)",
            Self::Share => "Kopieren / Teilen (Strg+C)",
            Self::More => "Weitere Optionen",
            Self::OpenWith => "Öffnen mit",
            Self::EditBrightnessSlider => "Helligkeit anpassen",
            Self::EditContrastSlider => "Kontrast anpassen",
            Self::EditRotateLeft => "Nach links drehen (Strg+Umschalt+R)",
            Self::EditFlipH => "Horizontal spiegeln",
            Self::EditReset => "Alle Anpassungen zurücksetzen",
            Self::EditSaveCopy => "Bearbeitete Kopie speichern",
            Self::EditCrop => "Zuschneiden ein- oder ausschalten (C)",
            Self::EditRotateRight => "Nach rechts drehen (R)",
            Self::CropAspect(AspectPreset::Free) => "Freies Seitenverhältnis",
            Self::CropAspect(_) => "Seitenverhältnis festlegen",
            Self::CropApply => "Zuschnitt anwenden (Eingabe)",
            Self::ScanText => "Text scannen (noch nicht verfügbar)",
            Self::Filmstrip => "Filmstreifen umschalten (F)",
            Self::Slideshow => "Diashow starten/beenden (F5)",
            Self::BottomInfo => "Dateiinformationen (I)",
            Self::ZoomFit => "An Fenster anpassen / 100% (0 / 1)",
            Self::ZoomPercent => "Zwischen Anpassen und 100% umschalten",
            Self::ZoomOut => "Verkleinern (-)",
            Self::ZoomSlider => "Zoomstufe ziehen",
            Self::ZoomIn => "Vergrößern (+)",
            Self::Fullscreen => "Vollbild umschalten (F11)",
            Self::PrevArrow => "Vorheriges Bild (Pfeil links)",
            Self::NextArrow => "Nächstes Bild (Pfeil rechts)",
            Self::InfoOpenLocation => "Ordner im Explorer öffnen",
            Self::InfoCopyPath => "Bild in Zwischenablage kopieren",
            Self::FilmItem(_) => "Bild anzeigen",
        }
    }
}

#[inline]
pub fn rect_contains(r: DirtyRect, x: i32, y: i32) -> bool {
    x >= r.0 && x < r.2 && y >= r.1 && y < r.3
}

/// Complete computed geometry for one frame of Reforge Photos.
#[derive(Clone, Debug)]
pub struct Layout {
    pub width: i32,
    pub height: i32,
    pub top_bar: Option<DirtyRect>,
    pub edit_bar: Option<DirtyRect>,
    pub bottom_bar: Option<DirtyRect>,
    pub filmstrip_rect: Option<DirtyRect>,
    pub info_rect: Option<DirtyRect>,
    /// The area the image belongs to; `canvas_rect` is inset from it while cropping so that the
    /// handles stay reachable.
    pub work_rect: DirtyRect,
    pub canvas_rect: DirtyRect,
    pub top_buttons: Vec<(HitTarget, DirtyRect)>,
    pub edit_buttons: Vec<(HitTarget, DirtyRect)>,
    pub bottom_buttons: Vec<(HitTarget, DirtyRect)>,
    pub zoom_slider_track: Option<DirtyRect>,
    pub edit_brightness_track: Option<DirtyRect>,
    pub edit_contrast_track: Option<DirtyRect>,
    pub bottom_separators: Vec<i32>,
    pub nav_prev: Option<DirtyRect>,
    pub nav_next: Option<DirtyRect>,
    pub film_items: Vec<(usize, DirtyRect)>,
    pub info_open_location: Option<DirtyRect>,
    pub info_copy_path: Option<DirtyRect>,
}

impl Layout {
    #[allow(clippy::too_many_arguments)]
    pub fn compute(
        width: i32,
        height: i32,
        show_info: bool,
        show_filmstrip: bool,
        edit: EditMode,
        fullscreen: bool,
        gallery_len: usize,
        active_index: usize,
    ) -> Self {
        let w = width.max(1);
        let h = height.max(1);

        let top_bar = if fullscreen {
            None
        } else {
            Some((0, 0, w, PhotosTheme::TOP_BAR_H.min(h)))
        };
        let top_h = top_bar.map_or(0, |r| r.3);

        let edit_bar =
            if edit != EditMode::Off && !fullscreen && h - top_h > PhotosTheme::EDIT_BAR_H + 120 {
                Some((0, top_h, w, top_h + PhotosTheme::EDIT_BAR_H))
            } else {
                None
            };
        let work_top = edit_bar.map_or(top_h, |r| r.3);

        let bottom_bar = if fullscreen {
            None
        } else {
            let bh = PhotosTheme::BOTTOM_BAR_H.min((h - work_top).max(0));
            let by = (h - bh).max(work_top);
            Some((0, by, w, h))
        };
        let bottom_y = bottom_bar.map_or(h, |r| r.1);

        let filmstrip_rect =
            if show_filmstrip && !fullscreen && bottom_y - work_top > PhotosTheme::FILMSTRIP_H + 80
            {
                let fy0 = bottom_y - PhotosTheme::FILMSTRIP_H;
                Some((0, fy0, w, bottom_y))
            } else {
                None
            };
        let work_bottom = filmstrip_rect.map_or(bottom_y, |r| r.1);

        let info_rect = if show_info && !fullscreen && w > PhotosTheme::INFO_PANE_W + 220 {
            let ix0 = w - PhotosTheme::INFO_PANE_W;
            Some((ix0, work_top, w, work_bottom))
        } else {
            None
        };
        let canvas_right = info_rect.map_or(w, |r| r.0);
        let work_rect = (
            0,
            work_top,
            canvas_right.max(1),
            work_bottom.max(work_top + 1),
        );
        let cropping = edit == EditMode::Crop && edit_bar.is_some();
        let inset = PhotosTheme::CROP_MARGIN;
        let canvas_rect = if cropping
            && work_rect.2 - work_rect.0 > 4 * inset
            && work_rect.3 - work_rect.1 > 4 * inset
        {
            (
                work_rect.0 + inset,
                work_rect.1 + inset,
                work_rect.2 - inset,
                work_rect.3 - inset,
            )
        } else {
            work_rect
        };

        // Top bar geometry measured on `dark-de-viewer.png` (1906x1052).
        let mut top_buttons = Vec::with_capacity(7);
        if top_bar.is_some() {
            // Left cluster: Bearbeiten pill + Rotate, Delete, Print, Share, More.
            top_buttons.push((HitTarget::Edit, (7, 6, 122, 42)));
            let half_w = PhotosTheme::TOP_BTN_W / 2;
            for (i, target) in [
                HitTarget::RotateRight,
                HitTarget::Delete,
                HitTarget::Print,
                HitTarget::Share,
                HitTarget::More,
            ]
            .into_iter()
            .enumerate()
            {
                let cx = 154 + PhotosTheme::TOP_BTN_PITCH * i as i32;
                if cx + half_w < w - PhotosTheme::CAPTION_W - 130 {
                    top_buttons.push((target, (cx - half_w, 8, cx + half_w, 40)));
                }
            }
            // Right cluster: the Öffnen mit pill left of the caption buttons.
            let ow_x0 = w - 264;
            if ow_x0 > 360 {
                top_buttons.push((HitTarget::OpenWith, (ow_x0, 8, w - 153, 40)));
            }
        }

        // Inline edit bar below the top bar.
        let mut edit_buttons = Vec::with_capacity(12);
        let mut edit_brightness_track = None;
        let mut edit_contrast_track = None;
        if let Some(eb) = edit_bar {
            let mid_y = eb.1 + (eb.3 - eb.1) / 2;
            let (y0, y1) = (mid_y - 14, mid_y + 14);
            let save_x0 = w - 12 - 126;
            let reset_x0 = save_x0 - 8 - 102;
            // Everything left of this stays clear of Zurücksetzen and Kopie speichern.
            let limit = reset_x0 - 8;
            let mut x = 12;
            edit_buttons.push((HitTarget::EditCrop, (x, y0, x + 112, y1)));
            x += 124;
            if edit == EditMode::Crop {
                for preset in AspectPreset::ALL {
                    if x + 52 <= limit {
                        edit_buttons.push((HitTarget::CropAspect(preset), (x, y0, x + 52, y1)));
                        x += 56;
                    }
                }
                if x + 8 + 92 <= limit {
                    edit_buttons.push((HitTarget::CropApply, (x + 8, y0, x + 100, y1)));
                }
            } else {
                // Label, 104 px track, value.
                for (target, label_w, track) in [
                    (
                        HitTarget::EditBrightnessSlider,
                        68,
                        &mut edit_brightness_track,
                    ),
                    (HitTarget::EditContrastSlider, 60, &mut edit_contrast_track),
                ] {
                    let t0 = x + label_w;
                    if t0 + 104 + 44 <= limit {
                        *track = Some((t0, mid_y - 2, t0 + 104, mid_y + 2));
                        edit_buttons.push((target, (t0 - 4, eb.1 + 6, t0 + 108, eb.3 - 6)));
                        x = t0 + 104 + 52;
                    }
                }
                for target in [
                    HitTarget::EditRotateLeft,
                    HitTarget::EditRotateRight,
                    HitTarget::EditFlipH,
                ] {
                    if x + 32 <= limit {
                        edit_buttons.push((target, (x, y0, x + 32, y1)));
                        x += 38;
                    }
                }
            }
            if reset_x0 > 136 {
                edit_buttons.push((HitTarget::EditReset, (reset_x0, y0, save_x0 - 8, y1)));
                edit_buttons.push((HitTarget::EditSaveCopy, (save_x0, y0, w - 12, y1)));
            }
        }

        // Bottom bar geometry measured on `dark-de-viewer.png`; icons sit 8 px into their
        // button rects (see `window.rs`).
        let mut bottom_buttons = Vec::with_capacity(10);
        let mut zoom_slider_track = None;
        let mut bottom_separators = Vec::with_capacity(3);
        if let Some(bb) = bottom_bar {
            let bh = bb.3 - bb.1;
            let by0 = bb.1 + (bh - PhotosTheme::BOTTOM_BTN_H).max(0) / 2;
            let by1 = by0 + PhotosTheme::BOTTOM_BTN_H.min(bh);
            let button = |x0: i32| (x0, by0, x0 + PhotosTheme::BOTTOM_BTN_W, by1);

            bottom_buttons.push((HitTarget::Filmstrip, button(12)));
            bottom_buttons.push((HitTarget::Slideshow, button(53)));

            // Center cluster: Info and Scan text.
            let mid_x = w / 2;
            bottom_buttons.push((HitTarget::BottomInfo, button(mid_x - 24)));
            bottom_buttons.push((HitTarget::ScanText, button(mid_x + 16)));

            // Right cluster anchored to the right edge.
            let fit_r = button(w - 418);
            if fit_r.0 > mid_x + 56 {
                bottom_separators.push(w - 54);
                let cy = bb.1 + 16;
                zoom_slider_track = Some((w - 225, cy - 2, w - 123, cy + 2));
                bottom_buttons.push((HitTarget::ZoomFit, fit_r));
                bottom_buttons.push((
                    HitTarget::ZoomPercent,
                    (w - 373, bb.1 + 5, w - 290, bb.1 + 27),
                ));
                bottom_buttons.push((HitTarget::ZoomOut, button(w - 278)));
                bottom_buttons.push((HitTarget::ZoomSlider, (w - 228, bb.1, w - 120, bb.3)));
                bottom_buttons.push((HitTarget::ZoomIn, button(w - 100)));
                bottom_buttons.push((HitTarget::Fullscreen, button(w - 44)));
            }
        }

        // Canvas floating navigation arrows (computed always for geometry/hit tests;
        // visibility is gated by `nav_arrows_visible`).
        let (nav_prev, nav_next) = if gallery_len > 1
            && !cropping
            && (canvas_rect.2 - canvas_rect.0) > 160
            && (canvas_rect.3 - canvas_rect.1) > 120
        {
            let ay0 =
                canvas_rect.1 + ((canvas_rect.3 - canvas_rect.1) - PhotosTheme::NAV_ARROW_H) / 2;
            let ay1 = ay0 + PhotosTheme::NAV_ARROW_H;
            let px0 = canvas_rect.0 + PhotosTheme::NAV_ARROW_MARGIN;
            let nx1 = canvas_rect.2 - PhotosTheme::NAV_ARROW_MARGIN;
            (
                Some((px0, ay0, px0 + PhotosTheme::NAV_ARROW_W, ay1)),
                Some((nx1 - PhotosTheme::NAV_ARROW_W, ay0, nx1, ay1)),
            )
        } else {
            (None, None)
        };

        // Filmstrip thumbnails centered around active_index.
        let mut film_items = Vec::new();
        if let Some(fr) = filmstrip_rect
            && gallery_len > 0
        {
            let step = PhotosTheme::FILM_THUMB_W + PhotosTheme::FILM_THUMB_GAP;
            let avail_w = (fr.2 - fr.0 - 24).max(PhotosTheme::FILM_THUMB_W);
            let max_visible = ((avail_w + PhotosTheme::FILM_THUMB_GAP) / step).max(1) as usize;
            let count = gallery_len.min(max_visible);
            let half = count / 2;
            let clamped_active = active_index.min(gallery_len - 1);
            let start = if gallery_len <= count {
                0
            } else {
                clamped_active.saturating_sub(half).min(gallery_len - count)
            };
            let strip_w = count as i32 * PhotosTheme::FILM_THUMB_W
                + (count.saturating_sub(1)) as i32 * PhotosTheme::FILM_THUMB_GAP;
            let mut sx = fr.0 + (fr.2 - fr.0 - strip_w) / 2;
            let sy0 = fr.1 + (PhotosTheme::FILMSTRIP_H - PhotosTheme::FILM_THUMB_H) / 2;
            let sy1 = sy0 + PhotosTheme::FILM_THUMB_H;
            for idx in start..start + count {
                film_items.push((idx, (sx, sy0, sx + PhotosTheme::FILM_THUMB_W, sy1)));
                sx += step;
            }
        }

        // Info pane action buttons.
        let (info_open_location, info_copy_path) = if let Some(ir) = info_rect {
            let pad = 16;
            let btn_h = 30;
            let gap = 8;
            let inner_w = (ir.2 - ir.0 - 2 * pad).max(40);
            let bw = (inner_w - gap) / 2;
            let by1 = ir.3 - 18;
            let by0 = by1 - btn_h;
            if by0 > ir.1 + 180 {
                let r1 = (ir.0 + pad, by0, ir.0 + pad + bw, by1);
                let r2 = (r1.2 + gap, by0, ir.2 - pad, by1);
                (Some(r1), Some(r2))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

        Self {
            width: w,
            height: h,
            top_bar,
            edit_bar,
            bottom_bar,
            filmstrip_rect,
            info_rect,
            work_rect,
            canvas_rect,
            top_buttons,
            edit_buttons,
            bottom_buttons,
            zoom_slider_track,
            edit_brightness_track,
            edit_contrast_track,
            bottom_separators,
            nav_prev,
            nav_next,
            film_items,
            info_open_location,
            info_copy_path,
        }
    }

    /// Auto-hide navigation arrows unless the pointer is inside the canvas and within
    /// `NAV_EDGE_REVEAL_PX` (96 px) of the left or right edge.
    pub fn nav_arrows_visible(&self, cursor_x: i32, cursor_y: i32) -> (bool, bool) {
        let cr = self.canvas_rect;
        if cursor_y < cr.1 || cursor_y >= cr.3 {
            return (false, false);
        }
        let show_prev = self.nav_prev.is_some()
            && cursor_x >= cr.0
            && cursor_x < cr.0 + PhotosTheme::NAV_EDGE_REVEAL_PX;
        let show_next = self.nav_next.is_some()
            && cursor_x >= cr.2 - PhotosTheme::NAV_EDGE_REVEAL_PX
            && cursor_x < cr.2;
        (show_prev, show_next)
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<(HitTarget, DirtyRect)> {
        for &(target, r) in &self.top_buttons {
            if rect_contains(r, x, y) {
                return Some((target, r));
            }
        }
        for &(target, r) in &self.edit_buttons {
            if rect_contains(r, x, y) {
                return Some((target, r));
            }
        }
        for &(target, r) in &self.bottom_buttons {
            if rect_contains(r, x, y) {
                return Some((target, r));
            }
        }
        let (show_prev, show_next) = self.nav_arrows_visible(x, y);
        if show_prev
            && let Some(r) = self.nav_prev
            && rect_contains(r, x, y)
        {
            return Some((HitTarget::PrevArrow, r));
        }
        if show_next
            && let Some(r) = self.nav_next
            && rect_contains(r, x, y)
        {
            return Some((HitTarget::NextArrow, r));
        }
        for &(idx, r) in &self.film_items {
            if rect_contains(r, x, y) {
                return Some((HitTarget::FilmItem(idx), r));
            }
        }
        if let Some(r) = self.info_open_location
            && rect_contains(r, x, y)
        {
            return Some((HitTarget::InfoOpenLocation, r));
        }
        if let Some(r) = self.info_copy_path
            && rect_contains(r, x, y)
        {
            return Some((HitTarget::InfoCopyPath, r));
        }
        None
    }

    pub fn rect_of(&self, target: HitTarget) -> Option<DirtyRect> {
        match target {
            HitTarget::PrevArrow => self.nav_prev,
            HitTarget::NextArrow => self.nav_next,
            HitTarget::InfoOpenLocation => self.info_open_location,
            HitTarget::InfoCopyPath => self.info_copy_path,
            HitTarget::FilmItem(idx) => self
                .film_items
                .iter()
                .find(|(i, _)| *i == idx)
                .map(|(_, r)| *r),
            other => self
                .top_buttons
                .iter()
                .chain(self.edit_buttons.iter())
                .chain(self.bottom_buttons.iter())
                .find(|(t, _)| *t == other)
                .map(|(_, r)| *r),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_img(w: u32, h: u32) -> Arc<DecodedImage> {
        Arc::new(DecodedImage {
            width: w,
            height: h,
            bgra: vec![0xff33_6699; (w * h) as usize],
            opaque: true,
            format_label: "PNG".to_string(),
        })
    }

    #[test]
    fn fit_scale_downscales_large_and_keeps_small_1_to_1() {
        // Exact stock Windows 11 Photos parity at 1906x1052: canvas is 1906x971 -> 67 %!
        let stock_fit = Viewport::fit_scale(2560, 1440, 1906, 971);
        assert!((stock_fit - 971.0 / 1440.0).abs() < 1e-6);
        assert_eq!((stock_fit * 100.0).round() as u32, 67);

        let large = Viewport::fit_scale(2560, 1440, 1280, 719);
        assert!((large - 719.0 / 1440.0).abs() < 1e-6);

        let small = Viewport::fit_scale(400, 300, 1280, 719);
        assert_eq!(small, 1.0);

        let tall = Viewport::fit_scale(1000, 4000, 800, 600);
        assert!((tall - (600.0 / 4000.0)).abs() < 1e-6);
    }

    #[test]
    fn zoom_slider_roundtrip_and_compact_size() {
        let fit = Viewport::fit_scale(2560, 1440, 1906, 971);
        assert!((zoom_slider_fraction(fit, fit) - 0.0).abs() < 1e-6);
        assert!((zoom_slider_fraction(SLIDER_MAX_ZOOM, fit) - 1.0).abs() < 1e-6);
        let mid = scale_from_slider_fraction(0.5, fit);
        assert!((zoom_slider_fraction(mid, fit) - 0.5).abs() < 1e-6);
        assert_eq!(format_size_compact_de(3_337_363), "3,2 MB");
        assert_eq!(format_size_compact_de(420_000), "410 KB");
        assert_eq!(format_size_compact_de(512), "512 B");
    }

    #[test]
    fn zoom_extremes_10_to_1600_percent_and_narrow_viewport() {
        let narrow = Layout::compute(640, 480, false, false, EditMode::Off, false, 3, 1);
        assert_eq!(narrow.top_bar, Some((0, 0, 640, PhotosTheme::TOP_BAR_H)));
        assert_eq!(narrow.bottom_bar, Some((0, 447, 640, 480)));
        // Ensure top buttons never overlap OpenWith or caption buttons at 640px.
        let rects = &narrow.top_buttons;
        for (i, (a, ra)) in rects.iter().enumerate() {
            for (b, rb) in &rects[i + 1..] {
                assert!(
                    ra.2 <= rb.0 || rb.2 <= ra.0 || ra.3 <= rb.1 || rb.3 <= ra.1,
                    "640px top bar overlap: {a:?} vs {b:?}"
                );
            }
        }

        let mut vp = Viewport::default();
        vp.set_zoom_at(0.10, 320.0, 240.0, narrow.canvas_rect, 4000, 3000);
        assert_eq!(vp.zoom_percent(4000, 3000, narrow.canvas_rect), 10);
        vp.set_zoom_at(16.0, 320.0, 240.0, narrow.canvas_rect, 4000, 3000);
        assert_eq!(vp.zoom_percent(4000, 3000, narrow.canvas_rect), 1600);
        vp.set_zoom_at(f64::NAN, 320.0, 240.0, narrow.canvas_rect, 4000, 3000);
        assert_eq!(vp.zoom_percent(4000, 3000, narrow.canvas_rect), 1600);
    }

    #[test]
    fn cursor_anchored_zoom_preserves_pixel_under_cursor() {
        let canvas = (0, 48, 1280, 756);
        let mut vp = Viewport::default();
        let (img_w, img_h) = (2560, 1440);
        let (cx, cy) = (740.0, 360.0);

        let s0 = vp.effective_scale(img_w, img_h, 1280, 708);
        let (ox0, oy0) = vp.image_origin(img_w, img_h, canvas);
        let ix0 = (cx - ox0) / s0;
        let iy0 = (cy - oy0) / s0;

        vp.zoom_at(3.0, cx, cy, canvas, img_w, img_h);
        let s1 = vp.effective_scale(img_w, img_h, 1280, 708);
        let (ox1, oy1) = vp.image_origin(img_w, img_h, canvas);
        let ix1 = (cx - ox1) / s1;
        let iy1 = (cy - oy1) / s1;

        assert!((s1 - s0 * 3.0).abs() < 1e-6);
        assert!((ix1 - ix0).abs() < 1e-4);
        assert!((iy1 - iy0).abs() < 1e-4);
    }

    #[test]
    fn pan_clamps_to_image_bounds() {
        let canvas = (0, 48, 1000, 648);
        let mut vp = Viewport {
            zoom: ZoomMode::Custom(1.0),
            pan_x: 0.0,
            pan_y: 0.0,
        };
        // 2000x1200 image at 1.0 in 1000x600 canvas -> max pan is +/-500, +/-300.
        vp.pan_by(5000.0, -5000.0, canvas, 2000, 1200);
        assert!((vp.pan_x - 500.0).abs() < 1e-6);
        assert!((vp.pan_y + 300.0).abs() < 1e-6);

        // Smaller than canvas locks pan to zero.
        vp.pan_by(200.0, 200.0, canvas, 400, 300);
        assert_eq!(vp.pan_x, 0.0);
        assert_eq!(vp.pan_y, 0.0);

        vp.reset_fit();
        assert_eq!(vp.zoom, ZoomMode::Fit);
        assert_eq!(vp.pan_x, 0.0);
    }

    #[test]
    fn gallery_natural_sort_wrap_and_remove() {
        let paths = vec![
            PathBuf::from("C:\\pics\\img10.png"),
            PathBuf::from("C:\\pics\\IMG2.png"),
            PathBuf::from("C:\\pics\\img1.png"),
            PathBuf::from("C:\\pics\\img20.jpg"),
        ];
        let mut g = FolderGallery::from_paths(paths, Some(Path::new("C:\\pics\\img2.png")));
        let names: Vec<_> = g.items.iter().map(|p| file_name_key(p)).collect();
        assert_eq!(
            names,
            vec!["img1.png", "IMG2.png", "img10.png", "img20.jpg"]
        );
        assert_eq!(g.index, 1);
        assert_eq!(g.position_label(), "2 / 4");

        assert_eq!(g.next(), Some(Path::new("C:\\pics\\img10.png")));
        assert_eq!(g.last(), Some(Path::new("C:\\pics\\img20.jpg")));
        assert_eq!(g.next(), Some(Path::new("C:\\pics\\img1.png")));
        assert_eq!(g.prev(), Some(Path::new("C:\\pics\\img20.jpg")));
        assert_eq!(g.first(), Some(Path::new("C:\\pics\\img1.png")));

        let removed = g.remove_current().unwrap();
        assert_eq!(removed, PathBuf::from("C:\\pics\\img1.png"));
        assert_eq!(g.len(), 3);
        assert_eq!(g.current(), Some(Path::new("C:\\pics\\IMG2.png")));
    }

    #[test]
    fn image_cache_lru_byte_cap_and_prefetch_targets() {
        let mut cache = ImageCache::new(3, 100 * 100 * 4 * 2 + 64);
        let p = |name: &str| PathBuf::from(format!("C:\\pics\\{name}"));

        cache.insert(p("a.png"), dummy_img(100, 100));
        cache.insert(p("b.png"), dummy_img(100, 100));
        assert_eq!(cache.len(), 2);

        // Touch a.png so b.png becomes oldest.
        assert!(cache.get(&p("a.png")).is_some());
        cache.insert(p("c.png"), dummy_img(100, 100));
        assert_eq!(cache.len(), 2);
        assert!(cache.contains(&p("a.png")));
        assert!(cache.contains(&p("c.png")));
        assert!(!cache.contains(&p("b.png")));

        let g = FolderGallery::from_paths(
            vec![p("1.png"), p("2.png"), p("3.png"), p("4.png"), p("5.png")],
            Some(&p("3.png")),
        );
        let mut c2 = ImageCache::default();
        c2.insert(p("4.png"), dummy_img(10, 10));
        let targets = c2.prefetch_targets(&g);
        // Priority is [next=4, prev=2, next+1=5, prev-1=1], minus already-cached 4.
        assert_eq!(targets, vec![p("2.png"), p("5.png"), p("1.png")]);

        // A neighbour cached long ago survives the images loaded after the prefetch request.
        let mut c3 = ImageCache::new(3, usize::MAX);
        c3.insert(p("4.png"), dummy_img(10, 10));
        c3.insert(p("9.png"), dummy_img(10, 10));
        c3.insert(p("3.png"), dummy_img(10, 10));
        let _ = c3.prefetch_targets(&g);
        c3.insert(p("2.png"), dummy_img(10, 10));
        assert!(c3.contains(&p("4.png")) && !c3.contains(&p("9.png")));
    }

    #[test]
    fn layout_hit_testing_and_pan_open_area() {
        let layout = Layout::compute(1906, 1052, false, false, EditMode::Off, false, 5, 2);
        assert_eq!(layout.top_bar, Some((0, 0, 1906, 48)));
        assert_eq!(layout.bottom_bar, Some((0, 1019, 1906, 1052)));
        assert_eq!(layout.canvas_rect, (0, 48, 1906, 1019));
        let fit_pct = Viewport::default().zoom_percent(2560, 1440, layout.canvas_rect);
        assert_eq!(fit_pct, 67);

        // Unhovered center cursor hides floating navigation arrows.
        assert_eq!(layout.nav_arrows_visible(953, 520), (false, false));
        // Hovering near left or right edge reveals that arrow.
        assert_eq!(layout.nav_arrows_visible(20, 520), (true, false));
        assert_eq!(layout.nav_arrows_visible(1880, 520), (false, true));

        let (_, r_ow) = layout
            .top_buttons
            .iter()
            .find(|(t, _)| *t == HitTarget::OpenWith)
            .copied()
            .unwrap();
        assert!(r_ow.2 <= 1906 - PhotosTheme::CAPTION_W);

        let (_, r_rot) = layout
            .top_buttons
            .iter()
            .find(|(t, _)| *t == HitTarget::RotateRight)
            .copied()
            .unwrap();
        assert_eq!(
            layout.hit_test((r_rot.0 + r_rot.2) / 2, (r_rot.1 + r_rot.3) / 2),
            Some((HitTarget::RotateRight, r_rot))
        );

        let r_next = layout.nav_next.unwrap();
        assert_eq!(
            layout.hit_test((r_next.0 + r_next.2) / 2, (r_next.1 + r_next.3) / 2),
            Some((HitTarget::NextArrow, r_next))
        );

        // With info pane, filmstrip, and edit bar open.
        let full = Layout::compute(1280, 800, true, true, EditMode::Adjust, false, 5, 2);
        assert_eq!(full.edit_bar, Some((0, 48, 1280, 92)));
        assert_eq!(full.bottom_bar, Some((0, 767, 1280, 800)));
        assert_eq!(full.filmstrip_rect, Some((0, 691, 1280, 767)));
        assert_eq!(full.info_rect, Some((980, 92, 1280, 691)));
        assert_eq!(full.canvas_rect, (0, 92, 980, 691));
        assert_eq!(full.film_items.len(), 5);

        // Fullscreen hides all chrome and fills the entire viewport.
        let fs = Layout::compute(1920, 1080, true, true, EditMode::Crop, true, 5, 2);
        assert_eq!(fs.top_bar, None);
        assert_eq!(fs.bottom_bar, None);
        assert_eq!(fs.edit_bar, None);
        assert_eq!(fs.canvas_rect, (0, 0, 1920, 1080));

        // Open center of the canvas returns None so drag-to-pan can start.
        assert_eq!(layout.hit_test(953, 520), None);
    }

    #[test]
    fn stock_chrome_rects_match_the_reference() {
        let l = Layout::compute(1906, 1052, false, false, EditMode::Off, false, 2, 0);
        let at = |t| l.rect_of(t).unwrap();
        assert_eq!(at(HitTarget::Edit), (7, 6, 122, 42));
        assert_eq!(at(HitTarget::OpenWith), (1642, 8, 1753, 40));
        assert_eq!(at(HitTarget::ZoomPercent), (1533, 1024, 1616, 1046));
        // Icons are drawn 8 px into these rects: info at x=937, scan text at 977, fit at 1496.
        assert_eq!(at(HitTarget::BottomInfo).0 + 8, 937);
        assert_eq!(at(HitTarget::ScanText).0 + 8, 977);
        assert_eq!(at(HitTarget::ZoomFit).0 + 8, 1496);
        assert_eq!(at(HitTarget::Fullscreen).0 + 8, 1870);
        assert_eq!(l.zoom_slider_track, Some((1681, 1033, 1783, 1037)));
        assert_eq!(l.bottom_separators, vec![1852]);
    }

    #[test]
    fn edit_bar_modes_do_not_overlap() {
        for width in [640, 900, 1280, 1906] {
            for mode in [EditMode::Adjust, EditMode::Crop] {
                let l = Layout::compute(width, 800, false, false, mode, false, 2, 0);
                let rects = &l.edit_buttons;
                for (i, (a, ra)) in rects.iter().enumerate() {
                    for (b, rb) in &rects[i + 1..] {
                        assert!(
                            ra.2 <= rb.0 || rb.2 <= ra.0 || ra.3 <= rb.1 || rb.3 <= ra.1,
                            "{width} {mode:?}: {a:?} overlaps {b:?}"
                        );
                    }
                }
            }
        }
        let crop = Layout::compute(1280, 800, false, false, EditMode::Crop, false, 2, 0);
        assert!(crop.rect_of(HitTarget::CropApply).is_some());
        assert!(crop.rect_of(HitTarget::EditSaveCopy).is_some());
        assert_eq!(crop.edit_brightness_track, None);
        assert_eq!(crop.nav_next, None);
        let m = PhotosTheme::CROP_MARGIN;
        assert_eq!(crop.canvas_rect.0, crop.work_rect.0 + m);
        assert_eq!(crop.canvas_rect.3, crop.work_rect.3 - m);
        let adjust = Layout::compute(1280, 800, false, false, EditMode::Adjust, false, 2, 0);
        assert!(adjust.rect_of(HitTarget::EditContrastSlider).is_some());
        assert_eq!(adjust.canvas_rect, adjust.work_rect);
    }

    #[test]
    fn uia_ids_round_trip() {
        let mut all = vec![
            HitTarget::EditCrop,
            HitTarget::EditRotateRight,
            HitTarget::CropApply,
            HitTarget::ScanText,
            HitTarget::FilmItem(3),
        ];
        all.extend(AspectPreset::ALL.map(HitTarget::CropAspect));
        for t in all {
            assert_eq!(HitTarget::from_uia_id(t.uia_id()), Some(t));
        }
    }

    #[test]
    fn no_em_dash_in_photos_sources() {
        let em_dash = '\u{2014}';
        let files = [
            include_str!("main.rs"),
            include_str!("state.rs"),
            include_str!("theme.rs"),
            include_str!("window.rs"),
            include_str!("crop.rs"),
            include_str!("icons.rs"),
        ];
        for (idx, content) in files.iter().enumerate() {
            assert!(
                !content.contains(em_dash),
                "found forbidden em-dash in source file index {idx}"
            );
        }
    }
}
