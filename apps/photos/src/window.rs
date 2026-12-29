//! Win32 window, paint loop, background prefetch worker, dark Fluent menus, UI Automation,
//! animated GIF playback, slideshow, fullscreen, inline Quick-Adjust editor,
//! hidden-desktop `--selftest`, `--render`, and `--bench` for Reforge Photos.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs::File,
    io::{BufRead, BufWriter, Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use reforge_kit::{
    app::{self, AppHandler, AppWindow, HOVER_TIMER, PaintCtx, WindowConfig},
    color::{DirtyRect, blend_rgb},
    draw as hdraw,
    flyout_menu::{self, MenuEntry, MenuSpec},
    glyphs::Glyphs,
    settings::{self, AsyncSaver, WindowRect},
    single,
    tooltip::{self, TIMER as TOOLTIP_TIMER, TooltipStyle},
    uia::{self, NodeInfo, Provider, control},
    uitext::UiText,
};
use reforge_ui::{Canvas, TextSurface};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{
        ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
        ScreenToClient,
    },
    UI::{
        Controls::WM_MOUSELEAVE,
        Input::KeyboardAndMouse::{
            ReleaseCapture, SetCapture, VK_ADD, VK_DELETE, VK_END, VK_ESCAPE, VK_F5, VK_F11,
            VK_HOME, VK_LEFT, VK_NUMPAD0, VK_NUMPAD1, VK_OEM_MINUS, VK_OEM_PLUS, VK_RETURN,
            VK_RIGHT, VK_SUBTRACT,
        },
        WindowsAndMessaging::*,
    },
};

use crate::{
    crop::{AspectPreset, CropHandle, CropRect, crop_image, edited_copy_path, hit_handle},
    icons::Icon,
    state::{
        EditMode, FolderGallery, HitTarget, ImageCache, Layout, PhotosSettings, PhotosTheme,
        Viewport, ZoomMode, format_size_compact_de, rect_contains, scale_from_slider_fraction,
        zoom_slider_fraction,
    },
};
use reforge_win::{
    fast_decode::{DecodeScratch, decode_thumbnail},
    image_io::{
        AnimatedFrame, DecodedImage, ExifMetadata, blit_image_viewport, decode_full_image,
        decode_gif_frames, read_exif_metadata,
    },
};

type R<T> = Result<T, Box<dyn std::error::Error>>;

const CLASS_NAME: &str = "ReforgePhotos";
const SINGLE_MAGIC: usize = 0x5246_5031; // "RFP1"
const WM_PREFETCH_READY: u32 = WM_APP + 1;
const GIF_TIMER_ID: usize = 500;
const SLIDESHOW_TIMER_ID: usize = 501;
const NAV_POLL_TIMER_ID: usize = 502;
const NAV_POLL_INTERVAL_MS: u32 = 120;
const SLIDESHOW_INTERVAL_MS: u32 = 3000;
const DEFAULT_W: i32 = 1280;
const DEFAULT_H: i32 = 800;
const CROP_HIT_TOL: i32 = 10;

const MENU_COPY: usize = 1;
const MENU_ROTATE_CCW: usize = 2;
const MENU_FLIP_H: usize = 3;
const MENU_WALLPAPER: usize = 4;
const MENU_OPEN_LOCATION: usize = 5;
const MENU_SLIDESHOW: usize = 6;
const MENU_FULLSCREEN: usize = 7;
const MENU_INFO: usize = 8;
const MENU_PRINT: usize = 9;
const MENU_FILMSTRIP: usize = 10;
const MENU_CHECKER: usize = 11;
const MENU_OPEN_WITH: usize = 12;
const MENU_DELETE: usize = 13;

#[derive(Clone, Copy)]
struct SendHwnd(isize);

impl SendHwnd {
    fn from_hwnd(hwnd: HWND) -> Self {
        Self(hwnd.0 as isize)
    }

    fn post_ready(self) {
        if self.0 == 0 {
            return;
        }
        let hwnd = HWND(self.0 as *mut std::ffi::c_void);
        // SAFETY: `PostMessageW` is thread-safe for a live window; if it has already closed,
        // Windows returns an error which we ignore.
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_PREFETCH_READY, WPARAM(0), LPARAM(0));
        }
    }
}

enum PrefetchCommand {
    Update {
        generation: u64,
        hwnd: SendHwnd,
        full_paths: Vec<PathBuf>,
        thumb_paths: Vec<PathBuf>,
    },
    Shutdown,
}

enum PrefetchResult {
    Full {
        path: PathBuf,
        image: Arc<DecodedImage>,
    },
    Thumb {
        path: PathBuf,
        image: Arc<DecodedImage>,
    },
}

struct PrefetchWorker {
    tx: mpsc::Sender<PrefetchCommand>,
    rx: mpsc::Receiver<PrefetchResult>,
    generation: Arc<AtomicU64>,
}

impl PrefetchWorker {
    fn spawn() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<PrefetchCommand>();
        let (res_tx, res_rx) = mpsc::channel::<PrefetchResult>();
        let generation = Arc::new(AtomicU64::new(0));
        let gen_worker = Arc::clone(&generation);

        let _ = thread::Builder::new()
            .name("reforge-photos-prefetch".into())
            .spawn(move || {
                let mut scratch = DecodeScratch::default();
                while let Ok(first) = cmd_rx.recv() {
                    let mut latest = first;
                    // Coalesce rapid navigation requests to the newest one.
                    while let Ok(more) = cmd_rx.try_recv() {
                        latest = more;
                    }
                    let (job_gen, hwnd, full_paths, thumb_paths) = match latest {
                        PrefetchCommand::Shutdown => break,
                        PrefetchCommand::Update {
                            generation,
                            hwnd,
                            full_paths,
                            thumb_paths,
                        } => (generation, hwnd, full_paths, thumb_paths),
                    };

                    for path in full_paths {
                        if gen_worker.load(Ordering::Relaxed) != job_gen {
                            break;
                        }
                        if let Ok(decoded) = decode_full_image(&path) {
                            let _ = res_tx.send(PrefetchResult::Full {
                                path,
                                image: Arc::new(decoded),
                            });
                            hwnd.post_ready();
                        }
                    }

                    for path in thumb_paths {
                        if gen_worker.load(Ordering::Relaxed) != job_gen {
                            break;
                        }
                        if let Some(thumb) = decode_film_thumb(&mut scratch, &path) {
                            let _ = res_tx.send(PrefetchResult::Thumb {
                                path,
                                image: Arc::new(thumb),
                            });
                            hwnd.post_ready();
                        }
                    }
                }
            });

        Self {
            tx: cmd_tx,
            rx: res_rx,
            generation,
        }
    }

    fn request(&self, hwnd: HWND, full_paths: Vec<PathBuf>, thumb_paths: Vec<PathBuf>) {
        if full_paths.is_empty() && thumb_paths.is_empty() {
            return;
        }
        let next_gen = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.tx.send(PrefetchCommand::Update {
            generation: next_gen,
            hwnd: SendHwnd::from_hwnd(hwnd),
            full_paths,
            thumb_paths,
        });
    }

    fn drain(&self) -> Vec<PrefetchResult> {
        let mut out = Vec::new();
        while let Ok(item) = self.rx.try_recv() {
            out.push(item);
        }
        out
    }
}

impl Drop for PrefetchWorker {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        let _ = self.tx.send(PrefetchCommand::Shutdown);
    }
}

fn decode_film_thumb(scratch: &mut DecodeScratch, path: &Path) -> Option<DecodedImage> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if let Some(fast) = decode_thumbnail(scratch, path, &ext, PhotosTheme::FILM_THUMB_W) {
        return Some(DecodedImage {
            width: fast.w,
            height: fast.h,
            bgra: fast.bgra,
            opaque: fast.opaque,
            format_label: ext.to_ascii_uppercase(),
        });
    }
    let full = decode_full_image(path).ok()?;
    let (tw, th) = fit_thumb_dims(
        full.width,
        full.height,
        PhotosTheme::FILM_THUMB_W,
        PhotosTheme::FILM_THUMB_H,
    );
    let mut bgra = vec![0u32; (tw * th) as usize];
    let scale = (tw as f64 / full.width as f64).min(th as f64 / full.height as f64);
    blit_image_viewport(
        &mut bgra,
        tw,
        th,
        &full,
        (0, 0, tw, th),
        scale,
        0.0,
        0.0,
        false,
        PhotosTheme::CHROME_BG,
    );
    Some(DecodedImage {
        width: tw as u32,
        height: th as u32,
        bgra,
        opaque: full.opaque,
        format_label: full.format_label,
    })
}

fn fit_thumb_dims(src_w: u32, src_h: u32, box_w: i32, box_h: i32) -> (i32, i32) {
    if src_w == 0 || src_h == 0 {
        return (1, 1);
    }
    let s = (box_w as f64 / src_w as f64)
        .min(box_h as f64 / src_h as f64)
        .min(1.0);
    (
        (src_w as f64 * s).round().max(1.0) as i32,
        (src_h as f64 * s).round().max(1.0) as i32,
    )
}

#[derive(Clone, Debug, Default)]
struct FileMeta {
    size_compact: String,
    size_text: String,
    modified_text: String,
    folder_text: String,
    file_name: String,
    exif: ExifMetadata,
}

impl FileMeta {
    fn read(path: &Path) -> Self {
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let folder_text = path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (size_compact, size_text, modified_text) = match std::fs::metadata(path) {
            Ok(meta) => {
                let sc = format_size_compact_de(meta.len());
                let sz = reforge_shell::size(meta.len());
                let mt = reforge_shell::date_time(meta.last_write_time());
                (sc, sz, mt)
            }
            Err(_) => ("-".to_string(), "-".to_string(), "-".to_string()),
        };
        let exif = read_exif_metadata(path);
        Self {
            size_compact,
            size_text,
            modified_text,
            folder_text,
            file_name,
            exif,
        }
    }
}

/// UI-thread mirror read by `PhotosUia`.
#[derive(Clone, Debug, Default)]
struct UiaMirror {
    nodes: Vec<(i32, String, i32, DirtyRect, bool)>,
}

thread_local! {
    static UIA_MIRROR: RefCell<UiaMirror> = const { RefCell::new(UiaMirror { nodes: Vec::new() }) };
}

fn sync_uia_mirror(
    layout: &Layout,
    show_info: bool,
    show_filmstrip: bool,
    (edit, preset): (EditMode, AspectPreset),
    slideshow: bool,
    fullscreen: bool,
) {
    UIA_MIRROR.with(|m| {
        let mut nodes = Vec::with_capacity(28);
        for &(target, rect) in layout
            .top_buttons
            .iter()
            .chain(layout.edit_buttons.iter())
            .chain(layout.bottom_buttons.iter())
        {
            let selected = match target {
                HitTarget::Edit => edit != EditMode::Off,
                HitTarget::EditCrop => edit == EditMode::Crop,
                HitTarget::CropAspect(p) => p == preset,
                HitTarget::BottomInfo => show_info,
                HitTarget::Filmstrip => show_filmstrip,
                HitTarget::Slideshow => slideshow,
                HitTarget::Fullscreen => fullscreen,
                _ => false,
            };
            nodes.push((
                target.uia_id(),
                target.label().to_string(),
                control::BUTTON,
                rect,
                selected,
            ));
        }
        if let Some(r) = layout.nav_prev {
            nodes.push((
                HitTarget::PrevArrow.uia_id(),
                HitTarget::PrevArrow.label().to_string(),
                control::BUTTON,
                r,
                false,
            ));
        }
        if let Some(r) = layout.nav_next {
            nodes.push((
                HitTarget::NextArrow.uia_id(),
                HitTarget::NextArrow.label().to_string(),
                control::BUTTON,
                r,
                false,
            ));
        }
        if let Some(r) = layout.info_open_location {
            nodes.push((
                HitTarget::InfoOpenLocation.uia_id(),
                HitTarget::InfoOpenLocation.label().to_string(),
                control::BUTTON,
                r,
                false,
            ));
        }
        if let Some(r) = layout.info_copy_path {
            nodes.push((
                HitTarget::InfoCopyPath.uia_id(),
                HitTarget::InfoCopyPath.label().to_string(),
                control::BUTTON,
                r,
                false,
            ));
        }
        m.borrow_mut().nodes = nodes;
    });
}

struct PhotosUia;

impl Provider for PhotosUia {
    fn describe(&self, hwnd: HWND, id: i32) -> Option<NodeInfo> {
        if id == uia::ROOT_ID {
            return uia::root_info(hwnd);
        }
        UIA_MIRROR.with(|m| {
            m.borrow()
                .nodes
                .iter()
                .find(|(nid, _, _, _, _)| *nid == id)
                .map(|(_, name, ctype, rect, selected)| {
                    let mut info = NodeInfo::new(name.clone(), *ctype, "", *rect);
                    info.invokable = true;
                    if matches!(
                        HitTarget::from_uia_id(id),
                        Some(
                            HitTarget::Edit
                                | HitTarget::EditCrop
                                | HitTarget::CropAspect(_)
                                | HitTarget::BottomInfo
                                | HitTarget::Filmstrip
                                | HitTarget::Slideshow
                                | HitTarget::Fullscreen
                        )
                    ) {
                        info.selected = Some(*selected);
                    }
                    info
                })
        })
    }

    fn children(&self, _hwnd: HWND, id: i32) -> Vec<i32> {
        if id == uia::ROOT_ID {
            UIA_MIRROR.with(|m| {
                m.borrow()
                    .nodes
                    .iter()
                    .map(|(nid, _, _, _, _)| *nid)
                    .collect()
            })
        } else {
            Vec::new()
        }
    }

    fn parent(&self, id: i32) -> Option<i32> {
        if id == uia::ROOT_ID {
            None
        } else {
            Some(uia::ROOT_ID)
        }
    }
}

static UIA_PROVIDER: PhotosUia = PhotosUia;

struct Fonts {
    title: UiText,
    body: UiText,
    body_semi: UiText,
    small: UiText,
    button: UiText,
    glyph_16: Glyphs,
    glyph_14: Glyphs,
    glyph_10: Glyphs,
    glyph_20: Glyphs,
}

impl Fonts {
    fn new() -> Self {
        Self {
            title: UiText::new(14, 600),
            body: UiText::new(13, 400),
            body_semi: UiText::new(13, 600),
            small: UiText::new(12, 400),
            button: UiText::new(14, 400),
            glyph_16: Glyphs::new(16),
            glyph_14: Glyphs::new(14),
            glyph_10: Glyphs::new(10),
            glyph_20: Glyphs::new(20),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragMode {
    Pan(i32, i32),
    ZoomSlider,
    BrightnessSlider,
    ContrastSlider,
    /// Dragging a crop handle from the rectangle `start` and pointer position `from`.
    Crop {
        handle: CropHandle,
        start: CropRect,
        from: (i32, i32),
    },
}

struct SavedWindowStyle {
    style: isize,
    rect: RECT,
}

/// Draw the stock horizontal slider: 4 px track, `#454545` thumb ring of radius 10.5 with a soft
/// accent core of radius 5 (measured on the zoom slider in `dark-de-viewer.png`).
fn paint_fluent_slider(canvas: &mut Canvas, track: DirtyRect, fraction: f64, _behind: u32) {
    let (x0, y0, x1, y1) = track;
    let tw = (x1 - x0).max(1);
    let th = (y1 - y0).max(2);
    let cy = (y0 + y1) as f32 * 0.5;
    let span = (tw as f32 - 2.0 * PhotosTheme::SLIDER_INSET).max(1.0);
    let cx = x0 as f32 + PhotosTheme::SLIDER_INSET + 0.08 + fraction.clamp(0.0, 1.0) as f32 * span;

    let split = (cx.round() as i32).clamp(x0, x1);
    if fraction > 0.005 {
        canvas.fill_rect(x0, y0, split - x0, th, PhotosTheme::ACCENT);
    }
    let end_flat = (x1 - 3).max(split);
    canvas.fill_rect(split, y0, end_flat - split, th, PhotosTheme::SLIDER_TRACK);
    // Rounded right pill endcap matching stock's 4 px track cap.
    let cap_cx = x1 as f32 - 2.25;
    let cap_r = th as f32 * 0.5;
    let (cw0, ch0) = (canvas.width, canvas.height);
    let cap_px = canvas.pixels_mut();
    for py in y0.max(0)..y1.min(ch0) {
        let dy = py as f32 + 0.5 - cy;
        for px in end_flat.max(0)..x1.min(cw0) {
            let dx = (px as f32 + 0.5 - cap_cx).max(0.0);
            let cov = (cap_r + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
            if cov > 0.0 {
                let at = (py * cw0 + px) as usize;
                cap_px[at] = 0xff00_0000
                    | blend_rgb(cap_px[at] & 0x00ff_ffff, PhotosTheme::SLIDER_TRACK, cov);
            }
        }
    }

    // Stock's accent core has a soft edge: coverage by distance from the center, as measured.
    const CORE: [(f32, f32); 11] = [
        (3.95, 1.0),
        (4.20, 0.935),
        (4.40, 0.921),
        (4.60, 0.857),
        (4.80, 0.713),
        (5.00, 0.596),
        (5.20, 0.435),
        (5.40, 0.237),
        (5.60, 0.125),
        (5.80, 0.103),
        (6.00, 0.0),
    ];
    let core_at = |d: f32| {
        let next = CORE.iter().position(|&(at, _)| at >= d);
        match next {
            Some(0) => 1.0,
            Some(i) => {
                let ((d0, c0), (d1, c1)) = (CORE[i - 1], CORE[i]);
                c0 + (c1 - c0) * (d - d0) / (d1 - d0)
            }
            None => 0.0,
        }
    };

    let (cw, ch) = (canvas.width, canvas.height);
    let pixels = canvas.pixels_mut();
    for py in ((cy - 12.0) as i32).max(0)..((cy + 13.0) as i32).min(ch) {
        for px in ((cx - 12.0) as i32).max(0)..((cx + 13.0) as i32).min(cw) {
            let (dx, dy) = (px as f32 + 0.5 - cx, py as f32 + 0.5 - cy);
            // Past the thumb's right edge the track shows unchanged.
            if dx > 9.75 && (y0..y1).contains(&py) {
                continue;
            }
            let dist = dx.hypot(dy);
            // Stock's thumb ring has a soft 2 px outer falloff (measured d=9.37..11.55).
            const RING: [(f32, f32); 11] = [
                (9.125, 1.000),
                (9.375, 0.994),
                (9.625, 0.914),
                (9.875, 0.813),
                (10.125, 0.702),
                (10.375, 0.567),
                (10.625, 0.525),
                (10.875, 0.312),
                (11.125, 0.190),
                (11.375, 0.043),
                (11.625, 0.000),
            ];
            let ring = match RING.iter().position(|&(at, _)| at >= dist) {
                Some(0) => 1.0,
                Some(i) => {
                    let ((d0, c0), (d1, c1)) = (RING[i - 1], RING[i]);
                    c0 + (c1 - c0) * (dist - d0) / (d1 - d0)
                }
                None => 0.0,
            };
            if ring <= 0.0 {
                continue;
            }
            let at = (py * cw + px) as usize;
            let under = blend_rgb(
                pixels[at] & 0x00ff_ffff,
                PhotosTheme::SLIDER_THUMB_RING,
                ring,
            );
            pixels[at] = 0xff00_0000 | blend_rgb(under, PhotosTheme::ACCENT, core_at(dist));
        }
    }
}

fn slider_fraction_from_x(track: DirtyRect, x: i32) -> f64 {
    let inset = f64::from(PhotosTheme::SLIDER_INSET);
    let start = track.0 as f64 + inset;
    let span = ((track.2 - track.0) as f64 - 2.0 * inset).max(1.0);
    ((x as f64 - start) / span).clamp(0.0, 1.0)
}

/// Blend a vector icon's coverage in `color` onto the canvas with its top left at `(x, y)`.
fn draw_vector_icon(canvas: &mut Canvas, icon: Icon, (x, y): (i32, i32), color: u32) {
    let (w, h, mask) = icon.mask();
    let (cw, ch) = (canvas.width, canvas.height);
    let pixels = canvas.pixels_mut();
    for row in 0..h {
        for col in 0..w {
            let cov = mask[(row * w + col) as usize];
            let (px, py) = (x + col, y + row);
            if cov == 0 || px < 0 || py < 0 || px >= cw || py >= ch {
                continue;
            }
            let at = (py * cw + px) as usize;
            let under = pixels[at] & 0x00ff_ffff;
            pixels[at] = 0xff00_0000 | blend_rgb(under, color, f32::from(cov) / 255.0);
        }
    }
}

/// Anti-aliased rounded box with the stock pill radius: `edge` is `(top, sides and bottom)` of
/// an optional 1 px outline, `behind` shows through outside the corners.
fn rounded_box(
    canvas: &mut Canvas,
    r: DirtyRect,
    fill: u32,
    edge: Option<(u32, u32)>,
    behind: u32,
) {
    const RADIUS: f32 = 5.25;
    const N: i32 = 6;
    let (w, h) = (r.2 - r.0, r.3 - r.1);
    if w < 2 * N || h < 2 * N {
        canvas.fill_rect(r.0, r.1, w, h, fill);
        return;
    }
    let (top, side) = edge.unwrap_or((fill, fill));
    canvas.fill_rect(r.0, r.1, w, h, side);
    canvas.fill_rect(r.0 + 1, r.1 + 1, w - 2, h - 2, fill);
    canvas.fill_rect(r.0, r.1, w, 1, top);
    // Coverage of a circle of `radius` for the pixel `(i, j)` counted from the corner.
    let cover = |i: i32, j: i32, center: f32, radius: f32| {
        let dx = (center - (i as f32 + 0.5)).max(0.0);
        let dy = (center - (j as f32 + 0.5)).max(0.0);
        (radius + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0)
    };
    for j in 0..N {
        for i in 0..N {
            let outer = cover(i, j, RADIUS, RADIUS);
            let inner = if i == 0 || j == 0 {
                0.0
            } else {
                cover(i, j, RADIUS, RADIUS - 1.0)
            };
            for (px, py, line) in [
                (r.0 + i, r.1 + j, top),
                (r.2 - 1 - i, r.1 + j, top),
                (r.0 + i, r.3 - 1 - j, side),
                (r.2 - 1 - i, r.3 - 1 - j, side),
            ] {
                let c = blend_rgb(blend_rgb(behind, line, outer), fill, inner);
                canvas.fill_rect(px, py, 1, 1, c);
            }
        }
    }
}

/// Write `img` as a new PNG; fails instead of replacing an existing file.
fn save_decoded_png(img: &DecodedImage, path: &Path) -> R<()> {
    let mut rgba = Vec::with_capacity(img.bgra.len() * 4);
    for &px in &img.bgra {
        let a = (px >> 24) & 0xff;
        let r = (px >> 16) & 0xff;
        let g = (px >> 8) & 0xff;
        let b = px & 0xff;
        if img.opaque || a == 255 {
            rgba.extend_from_slice(&[r as u8, g as u8, b as u8, 255]);
        } else if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            let unp =
                |ch: u32| -> u8 { (ch * 255 + a / 2).checked_div(a).unwrap_or(0).min(255) as u8 };
            rgba.extend_from_slice(&[unp(r), unp(g), unp(b), a as u8]);
        }
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let file = BufWriter::new(File::options().write(true).create_new(true).open(path)?);
    let mut enc = png::Encoder::new(file, img.width, img.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&rgba)?;
    Ok(())
}

struct PhotosHandler {
    gallery: FolderGallery,
    original_image: Option<Arc<DecodedImage>>,
    current_image: Option<Arc<DecodedImage>>,
    current_meta: FileMeta,
    error_text: Option<String>,
    cache: ImageCache,
    thumbs: HashMap<PathBuf, Arc<DecodedImage>>,
    prefetch: PrefetchWorker,
    show_info: bool,
    show_filmstrip: bool,
    checker_bg: bool,
    edit: EditMode,
    crop_rect: CropRect,
    crop_preset: AspectPreset,
    /// Crop, rotate or flip changed the pixels since the file was loaded.
    pixels_edited: bool,
    edit_brightness: i32,
    edit_contrast: i32,
    slideshow: bool,
    fullscreen: bool,
    saved_window_style: Option<SavedWindowStyle>,
    gif_frames: Vec<AnimatedFrame>,
    gif_index: usize,
    last_payload: String,
    last_status: String,
    last_decode_ms: f64,
    saver: Option<AsyncSaver<PhotosSettings>>,
    hwnd: Cell<Option<HWND>>,
    layout: RefCell<Layout>,
    viewport: RefCell<Viewport>,
    drag: Cell<Option<DragMode>>,
    cursor_pt: Cell<(i32, i32)>,
    prev_arrow_vis: Cell<(bool, bool)>,
    fonts: Fonts,
    client: (i32, i32),
}

impl PhotosHandler {
    fn new(
        initial_path: Option<&Path>,
        settings: &PhotosSettings,
        saver: Option<AsyncSaver<PhotosSettings>>,
        size: (i32, i32),
    ) -> Self {
        let layout = Layout::compute(
            size.0,
            size.1,
            settings.show_info,
            settings.show_filmstrip,
            EditMode::Off,
            false,
            0,
            0,
        );
        let mut this = Self {
            gallery: FolderGallery::default(),
            original_image: None,
            current_image: None,
            current_meta: FileMeta::default(),
            error_text: None,
            cache: ImageCache::default(),
            thumbs: HashMap::new(),
            prefetch: PrefetchWorker::spawn(),
            show_info: settings.show_info,
            show_filmstrip: settings.show_filmstrip,
            checker_bg: settings.checker_bg,
            edit: EditMode::Off,
            crop_rect: CropRect::full(1, 1),
            crop_preset: AspectPreset::Free,
            pixels_edited: false,
            edit_brightness: 0,
            edit_contrast: 0,
            slideshow: false,
            fullscreen: false,
            saved_window_style: None,
            gif_frames: Vec::new(),
            gif_index: 0,
            last_payload: String::new(),
            last_status: String::new(),
            last_decode_ms: 0.0,
            saver,
            hwnd: Cell::new(None),
            layout: RefCell::new(layout),
            viewport: RefCell::new(Viewport::default()),
            drag: Cell::new(None),
            cursor_pt: Cell::new((size.0 / 2, size.1 / 2)),
            prev_arrow_vis: Cell::new((false, false)),
            fonts: Fonts::new(),
            client: size,
        };
        if let Some(p) = initial_path {
            this.open_target(p, None);
        } else {
            this.recompute_layout();
        }
        this
    }

    fn snapshot_settings(&self, placement: Option<WindowRect>) -> PhotosSettings {
        PhotosSettings {
            window: placement,
            show_info: self.show_info,
            show_filmstrip: self.show_filmstrip,
            checker_bg: self.checker_bg,
        }
    }

    fn save_async(&self, hwnd: HWND) {
        if let Some(saver) = &self.saver {
            saver.save_async(self.snapshot_settings(app::window_placement(hwnd)));
        }
    }

    fn recompute_layout(&self) {
        let l = Layout::compute(
            self.client.0,
            self.client.1,
            self.show_info,
            self.show_filmstrip,
            self.edit,
            self.fullscreen,
            self.gallery.len(),
            self.gallery.index,
        );
        sync_uia_mirror(
            &l,
            self.show_info,
            self.show_filmstrip,
            (self.edit, self.crop_preset),
            self.slideshow,
            self.fullscreen,
        );
        *self.layout.borrow_mut() = l;
    }

    fn stop_gif_timer(&self, hwnd: HWND) {
        // SAFETY: stops our own GIF playback timer on our live window.
        unsafe {
            let _ = KillTimer(Some(hwnd), GIF_TIMER_ID);
        }
    }

    fn schedule_gif_timer(&self, hwnd: HWND) {
        if let Some(frame) = self.gif_frames.get(self.gif_index) {
            let delay = frame.delay_ms.max(20);
            // SAFETY: arms our own GIF playback timer on our live window.
            unsafe {
                let _ = SetTimer(Some(hwnd), GIF_TIMER_ID, delay, None);
            }
        }
    }

    fn advance_gif_frame(&mut self, hwnd: HWND) {
        // Editing works on a frozen frame.
        if self.gif_frames.len() <= 1 || self.edit != EditMode::Off {
            self.stop_gif_timer(hwnd);
            return;
        }
        self.gif_index = (self.gif_index + 1) % self.gif_frames.len();
        let frame_img = Arc::new(self.gif_frames[self.gif_index].image.clone());
        self.original_image = Some(Arc::clone(&frame_img));
        self.current_image = Some(frame_img);
        self.schedule_gif_timer(hwnd);
        let canvas = self.layout.borrow().canvas_rect;
        app::invalidate_rect(hwnd, canvas);
    }

    fn open_target(&mut self, target: &Path, hwnd: Option<HWND>) {
        self.gallery = FolderGallery::from_target(target);
        self.thumbs.clear();
        if let Some(current) = self.gallery.current().map(Path::to_path_buf) {
            self.load_path(&current, hwnd);
        } else {
            self.original_image = None;
            self.current_image = None;
            self.gif_frames.clear();
            self.current_meta = FileMeta::default();
            self.error_text = Some("Keine unterstützte Bilddatei gefunden.".to_string());
            self.recompute_layout();
        }
        if let Some(h) = hwnd {
            self.update_title(h);
            app::invalidate(h);
        }
    }

    fn load_path(&mut self, path: &Path, hwnd: Option<HWND>) {
        let t0 = Instant::now();
        self.current_meta = FileMeta::read(path);
        self.viewport.borrow_mut().reset_fit();
        self.edit_brightness = 0;
        self.edit_contrast = 0;
        self.pixels_edited = false;
        self.last_status.clear();
        if self.edit == EditMode::Crop {
            self.edit = EditMode::Adjust;
        }
        self.gif_frames.clear();
        self.gif_index = 0;
        if let Some(h) = hwnd {
            self.stop_gif_timer(h);
        }

        let is_gif = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("gif"));

        let mut loaded_animated = false;
        if is_gif && let Ok(Some(frames)) = decode_gif_frames(path) {
            let first = Arc::new(frames[0].image.clone());
            self.gif_frames = frames;
            self.original_image = Some(Arc::clone(&first));
            self.current_image = Some(first);
            self.error_text = None;
            loaded_animated = true;
            if let Some(h) = hwnd
                && self.edit == EditMode::Off
            {
                self.schedule_gif_timer(h);
            }
        }

        if !loaded_animated {
            if let Some(cached) = self.cache.get(path) {
                self.original_image = Some(Arc::clone(&cached));
                self.current_image = Some(cached);
                self.error_text = None;
            } else {
                match decode_full_image(path) {
                    Ok(decoded) => {
                        let arc = Arc::new(decoded);
                        self.cache.insert(path.to_path_buf(), Arc::clone(&arc));
                        self.original_image = Some(Arc::clone(&arc));
                        self.current_image = Some(arc);
                        self.error_text = None;
                    }
                    Err(e) => {
                        self.original_image = None;
                        self.current_image = None;
                        self.error_text = Some(format!("Bild konnte nicht geöffnet werden: {e}"));
                    }
                }
            }
        }
        self.last_decode_ms = t0.elapsed().as_secs_f64() * 1000.0;

        self.recompute_layout();
        if let Some(h) = hwnd {
            self.update_title(h);
            self.kick_prefetch(h);
            app::invalidate(h);
        }
    }

    fn apply_adjustments(&mut self, hwnd: HWND) {
        if let Some(orig) = &self.original_image {
            let adjusted = if self.edit_brightness == 0 && self.edit_contrast == 0 {
                Arc::clone(orig)
            } else {
                Arc::new(orig.adjust_brightness_contrast(self.edit_brightness, self.edit_contrast))
            };
            self.current_image = Some(adjusted);
            app::invalidate(hwnd);
        }
    }

    /// `Zurücksetzen`: back to the file as it was loaded (crop, rotate, flip and sliders).
    fn reset_edits(&mut self, hwnd: HWND) {
        let cropping = self.edit == EditMode::Crop;
        if let Some(path) = self.gallery.current().map(Path::to_path_buf) {
            self.load_path(&path, Some(hwnd));
        }
        if cropping {
            self.set_crop_mode(hwnd, true);
        }
    }

    fn is_modified(&self) -> bool {
        self.pixels_edited || self.edit_brightness != 0 || self.edit_contrast != 0
    }

    /// `Kopie speichern`: write a new `<stem>_bearbeitet.png`, never over an existing file.
    fn save_edit_copy(&mut self, hwnd: HWND) -> Option<PathBuf> {
        let img = self.current_image.as_ref()?;
        let out_path = edited_copy_path(self.gallery.current()?, Path::exists);
        let saved = save_decoded_png(img, &out_path);
        app::invalidate(hwnd);
        match saved {
            Ok(()) => {
                let name = out_path.file_name().unwrap_or_default().to_string_lossy();
                self.last_status = format!("Gespeichert: {name}");
                Some(out_path)
            }
            Err(e) => {
                self.last_status = format!("Speichern fehlgeschlagen: {e}");
                None
            }
        }
    }

    fn toggle_edit(&mut self, hwnd: HWND) {
        if self.edit == EditMode::Off {
            if self.slideshow {
                self.toggle_slideshow(hwnd);
            }
            self.edit = EditMode::Adjust;
            self.stop_gif_timer(hwnd);
        } else {
            self.edit = EditMode::Off;
            self.drag.set(None);
            self.last_status.clear();
            if self.gif_frames.len() > 1 {
                self.schedule_gif_timer(hwnd);
            }
        }
        self.recompute_layout();
        app::invalidate(hwnd);
    }

    fn set_crop_mode(&mut self, hwnd: HWND, on: bool) {
        if on {
            let Some((w, h)) = self.current_image.as_ref().map(|i| (i.width, i.height)) else {
                return;
            };
            if self.edit == EditMode::Off {
                self.toggle_edit(hwnd);
            }
            self.edit = EditMode::Crop;
            self.crop_rect = CropRect::for_preset(self.crop_preset, w, h);
            self.viewport.borrow_mut().reset_fit();
        } else if self.edit == EditMode::Crop {
            self.edit = EditMode::Adjust;
            self.drag.set(None);
        }
        self.recompute_layout();
        app::invalidate(hwnd);
    }

    fn set_crop_preset(&mut self, hwnd: HWND, preset: AspectPreset) {
        self.crop_preset = preset;
        if let Some(img) = &self.current_image {
            self.crop_rect = CropRect::for_preset(preset, img.width, img.height);
        }
        self.recompute_layout();
        app::invalidate(hwnd);
    }

    /// Replace the in-memory image after crop, rotate or flip. The file and the decode cache
    /// keep the original pixels; an animation stops on the edited frame.
    fn replace_pixels(&mut self, hwnd: HWND, image: DecodedImage) {
        self.stop_gif_timer(hwnd);
        self.gif_frames.clear();
        self.gif_index = 0;
        if self.edit == EditMode::Crop {
            self.crop_rect = CropRect::for_preset(self.crop_preset, image.width, image.height);
        }
        self.original_image = Some(Arc::new(image));
        self.pixels_edited = true;
        self.apply_adjustments(hwnd);
    }

    /// `Anwenden`: cut the image down to the crop rectangle and leave crop mode.
    fn apply_crop(&mut self, hwnd: HWND) {
        if self.edit != EditMode::Crop {
            return;
        }
        let rect = self.crop_rect;
        self.set_crop_mode(hwnd, false);
        let Some(orig) = self.original_image.clone() else {
            return;
        };
        if !rect.is_full(orig.width, orig.height) {
            self.viewport.borrow_mut().reset_fit();
            self.replace_pixels(hwnd, crop_image(&orig, rect));
        }
    }

    /// Screen rectangle of the crop selection, while cropping.
    fn crop_screen_rect(&self) -> Option<DirtyRect> {
        let img = self.current_image.as_ref()?;
        let layout = self.layout.borrow();
        if self.edit != EditMode::Crop || layout.edit_bar.is_none() {
            return None;
        }
        let cr = layout.canvas_rect;
        let vp = self.viewport.borrow();
        let scale = vp.effective_scale(
            img.width,
            img.height,
            (cr.2 - cr.0).max(1),
            (cr.3 - cr.1).max(1),
        );
        let (ox, oy) = vp.image_origin(img.width, img.height, cr);
        Some(self.crop_rect.to_screen(ox, oy, scale))
    }

    fn drag_crop(&mut self, hwnd: HWND, x: i32, y: i32) {
        let Some(DragMode::Crop {
            handle,
            start,
            from,
        }) = self.drag.get()
        else {
            return;
        };
        let Some(img) = &self.current_image else {
            return;
        };
        let cr = self.layout.borrow().canvas_rect;
        let scale = self.viewport.borrow().effective_scale(
            img.width,
            img.height,
            (cr.2 - cr.0).max(1),
            (cr.3 - cr.1).max(1),
        );
        let delta = |a: i32, b: i32| (f64::from(a - b) / scale).round() as i32;
        self.crop_rect = start.dragged(
            handle,
            delta(x, from.0),
            delta(y, from.1),
            img.width,
            img.height,
            self.crop_preset,
        );
        let work = self.layout.borrow().work_rect;
        app::invalidate_rect(hwnd, work);
    }

    fn toggle_slideshow(&mut self, hwnd: HWND) {
        self.slideshow = !self.slideshow;
        if self.slideshow {
            // SAFETY: arms a 3-second slideshow timer on our live window.
            unsafe {
                let _ = SetTimer(Some(hwnd), SLIDESHOW_TIMER_ID, SLIDESHOW_INTERVAL_MS, None);
            }
        } else {
            // SAFETY: stops our slideshow timer on our live window.
            unsafe {
                let _ = KillTimer(Some(hwnd), SLIDESHOW_TIMER_ID);
            }
        }
        self.recompute_layout();
        app::invalidate(hwnd);
    }

    fn toggle_fullscreen(&mut self, hwnd: HWND) {
        let entering = !self.fullscreen;
        if entering {
            // SAFETY: reads our own window style and bounds before switching to borderless.
            let (style, rect) = unsafe {
                let s = GetWindowLongPtrW(hwnd, GWL_STYLE);
                let mut rc = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rc);
                (s, rc)
            };
            self.saved_window_style = Some(SavedWindowStyle { style, rect });
            if !reforge_kit::diagnostic::is_diagnostic() {
                // SAFETY: queries the monitor containing our own window and fills its bounds.
                unsafe {
                    let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                    let mut mi = MONITORINFO {
                        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if GetMonitorInfoW(mon, &mut mi).as_bool() {
                        let r = mi.rcMonitor;
                        let _ = SetWindowLongPtrW(
                            hwnd,
                            GWL_STYLE,
                            (style & !(WS_OVERLAPPEDWINDOW.0 as isize)) | (WS_POPUP.0 as isize),
                        );
                        let _ = SetWindowPos(
                            hwnd,
                            Some(HWND_TOP),
                            r.left,
                            r.top,
                            r.right - r.left,
                            r.bottom - r.top,
                            SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                        );
                    }
                }
            }
            self.fullscreen = true;
        } else {
            if let Some(saved) = self.saved_window_style.take()
                && !reforge_kit::diagnostic::is_diagnostic()
            {
                let r = saved.rect;
                // SAFETY: restores the saved window style and rect of our own window.
                unsafe {
                    let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, saved.style);
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                    );
                }
            }
            self.fullscreen = false;
        }
        if self.fullscreen && self.edit == EditMode::Crop {
            self.edit = EditMode::Adjust;
        }
        self.recompute_layout();
        app::invalidate(hwnd);
    }

    fn kick_prefetch(&mut self, hwnd: HWND) {
        let full_paths = self.cache.prefetch_targets(&self.gallery);
        let mut thumb_paths = Vec::new();
        if self.show_filmstrip {
            let layout = self.layout.borrow();
            for &(idx, _) in &layout.film_items {
                if let Some(p) = self.gallery.items.get(idx)
                    && !self.thumbs.contains_key(p)
                {
                    thumb_paths.push(p.clone());
                }
            }
        }
        self.prefetch.request(hwnd, full_paths, thumb_paths);
    }

    fn drain_prefetch(&mut self, hwnd: HWND) {
        let results = self.prefetch.drain();
        let mut redraw_strip = false;
        for item in results {
            match item {
                PrefetchResult::Full { path, image } => {
                    if !self.cache.contains(&path) {
                        self.cache.insert(path, image);
                    }
                }
                PrefetchResult::Thumb { path, image } => {
                    self.thumbs.insert(path, image);
                    redraw_strip = true;
                }
            }
        }
        if redraw_strip && let Some(fr) = self.layout.borrow().filmstrip_rect {
            app::invalidate_rect(hwnd, fr);
        }
    }

    fn update_title(&self, hwnd: HWND) {
        let title = if self.current_meta.file_name.is_empty() {
            "Reforge Photos".to_string()
        } else {
            format!("{} - Reforge Photos", self.current_meta.file_name)
        };
        let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: updates the title text of our own live window using a NUL-terminated buffer.
        unsafe {
            let _ = SetWindowTextW(hwnd, windows::core::PCWSTR(wide.as_ptr()));
        }
    }

    fn navigate_next(&mut self, hwnd: HWND) {
        if let Some(p) = self.gallery.next().map(Path::to_path_buf) {
            self.load_path(&p, Some(hwnd));
        }
    }

    fn navigate_prev(&mut self, hwnd: HWND) {
        if let Some(p) = self.gallery.prev().map(Path::to_path_buf) {
            self.load_path(&p, Some(hwnd));
        }
    }

    fn rotate_cw(&mut self, hwnd: HWND) {
        if let Some(rotated) = self.original_image.as_ref().map(|o| o.rotate_90_cw()) {
            self.viewport.borrow_mut().reset_fit();
            self.replace_pixels(hwnd, rotated);
        }
    }

    fn rotate_ccw(&mut self, hwnd: HWND) {
        if let Some(rotated) = self.original_image.as_ref().map(|o| o.rotate_90_ccw()) {
            self.viewport.borrow_mut().reset_fit();
            self.replace_pixels(hwnd, rotated);
        }
    }

    fn flip_horizontal(&mut self, hwnd: HWND) {
        if let Some(flipped) = self.original_image.as_ref().map(|o| o.flip_horizontal()) {
            self.replace_pixels(hwnd, flipped);
        }
    }

    fn zoom_anchor(&self) -> (f64, f64, DirtyRect) {
        let canvas = self.layout.borrow().canvas_rect;
        let (cx, cy) = self.cursor_pt.get();
        let ax = if rect_contains(canvas, cx, cy) {
            cx as f64
        } else {
            (canvas.0 + canvas.2) as f64 * 0.5
        };
        let ay = if rect_contains(canvas, cx, cy) {
            cy as f64
        } else {
            (canvas.1 + canvas.3) as f64 * 0.5
        };
        (ax, ay, canvas)
    }

    fn apply_zoom_slider_x(&mut self, hwnd: HWND, x: i32) {
        if self.edit == EditMode::Crop {
            return;
        }
        let (Some(track), Some(img)) = (
            self.layout.borrow().zoom_slider_track,
            self.current_image.clone(),
        ) else {
            return;
        };
        let canvas = self.layout.borrow().canvas_rect;
        let cw = (canvas.2 - canvas.0).max(1);
        let ch = (canvas.3 - canvas.1).max(1);
        let fit = Viewport::fit_scale(img.width, img.height, cw, ch);
        let t = slider_fraction_from_x(track, x);
        if t <= 0.005 {
            self.viewport.borrow_mut().reset_fit();
        } else {
            let target_scale = scale_from_slider_fraction(t, fit);
            let cx = (canvas.0 + canvas.2) as f64 * 0.5;
            let cy = (canvas.1 + canvas.3) as f64 * 0.5;
            self.viewport.borrow_mut().set_zoom_at(
                target_scale,
                cx,
                cy,
                canvas,
                img.width,
                img.height,
            );
        }
        app::invalidate(hwnd);
    }

    fn apply_brightness_slider_x(&mut self, hwnd: HWND, x: i32) {
        let Some(track) = self.layout.borrow().edit_brightness_track else {
            return;
        };
        let t = slider_fraction_from_x(track, x);
        self.edit_brightness = ((t * 200.0) - 100.0).round() as i32;
        self.apply_adjustments(hwnd);
    }

    fn apply_contrast_slider_x(&mut self, hwnd: HWND, x: i32) {
        let Some(track) = self.layout.borrow().edit_contrast_track else {
            return;
        };
        let t = slider_fraction_from_x(track, x);
        self.edit_contrast = ((t * 200.0) - 100.0).round() as i32;
        self.apply_adjustments(hwnd);
    }

    fn zoom_step(&mut self, hwnd: HWND, zoom_in: bool) {
        if self.edit == EditMode::Crop {
            return;
        }
        if let Some(img) = &self.current_image {
            let (ax, ay, canvas) = self.zoom_anchor();
            self.viewport
                .borrow_mut()
                .step_zoom(zoom_in, ax, ay, canvas, img.width, img.height);
            app::invalidate(hwnd);
        }
    }

    fn zoom_fit(&mut self, hwnd: HWND) {
        self.viewport.borrow_mut().reset_fit();
        app::invalidate(hwnd);
    }

    fn zoom_100(&mut self, hwnd: HWND) {
        if self.edit == EditMode::Crop {
            return;
        }
        if let Some(img) = &self.current_image {
            let (ax, ay, canvas) = self.zoom_anchor();
            self.viewport
                .borrow_mut()
                .set_zoom_at(1.0, ax, ay, canvas, img.width, img.height);
            app::invalidate(hwnd);
        }
    }

    fn toggle_fit_100(&mut self, hwnd: HWND, cursor: Option<(i32, i32)>) {
        if self.edit == EditMode::Crop {
            return;
        }
        if let Some(img) = &self.current_image {
            let (ax, ay, canvas) = if let Some((x, y)) = cursor {
                (x as f64, y as f64, self.layout.borrow().canvas_rect)
            } else {
                self.zoom_anchor()
            };
            self.viewport
                .borrow_mut()
                .toggle_fit_or_100(ax, ay, canvas, img.width, img.height);
            app::invalidate(hwnd);
        }
    }

    fn toggle_info(&mut self, hwnd: HWND) {
        self.show_info = !self.show_info;
        self.recompute_layout();
        self.save_async(hwnd);
        app::invalidate(hwnd);
    }

    fn toggle_filmstrip(&mut self, hwnd: HWND) {
        self.show_filmstrip = !self.show_filmstrip;
        self.recompute_layout();
        if self.show_filmstrip {
            self.kick_prefetch(hwnd);
        }
        self.save_async(hwnd);
        app::invalidate(hwnd);
    }

    fn toggle_checker(&mut self, hwnd: HWND) {
        self.checker_bg = !self.checker_bg;
        self.save_async(hwnd);
        app::invalidate(hwnd);
    }

    fn copy_current_image(&self, hwnd: HWND) {
        if reforge_kit::diagnostic::is_diagnostic() {
            return;
        }
        if let Some(img) = &self.current_image {
            let _ = reforge_win::image_io::copy_image_to_clipboard(Some(hwnd), img);
        }
    }

    fn print_current_image(&self, hwnd: HWND) {
        if reforge_kit::diagnostic::is_diagnostic() {
            return;
        }
        if let Some(path) = self.gallery.current() {
            let _ = reforge_win::image_io::print_image(hwnd, path);
        }
    }

    fn set_wallpaper_current(&self) {
        if reforge_kit::diagnostic::is_diagnostic() {
            return;
        }
        if let Some(path) = self.gallery.current() {
            let _ = reforge_win::image_io::set_desktop_wallpaper(path);
        }
    }

    fn open_location_current(&self) {
        if reforge_kit::diagnostic::is_diagnostic() {
            return;
        }
        if let Some(path) = self.gallery.current() {
            let _ = Command::new("explorer.exe")
                .arg(format!("/select,{}", path.display()))
                .spawn();
        }
    }

    fn open_with_current(&self, hwnd: HWND) {
        if reforge_kit::diagnostic::is_diagnostic() {
            return;
        }
        if let Some(path) = self.gallery.current() {
            let _ = reforge_win::image_io::open_with_dialog(hwnd, path);
        }
    }

    fn delete_current(&mut self, hwnd: HWND) {
        if reforge_kit::diagnostic::is_diagnostic() {
            return;
        }
        let Some(path) = self.gallery.current().map(Path::to_path_buf) else {
            return;
        };
        let _apt = reforge_shell::ops::Apartment::new();
        if reforge_shell::ops::delete_items(hwnd, std::slice::from_ref(&path), false).is_ok()
            && !path.exists()
        {
            self.cache.invalidate(&path);
            self.thumbs.remove(&path);
            self.gallery.remove_current();
            if let Some(next) = self.gallery.current().map(Path::to_path_buf) {
                self.load_path(&next, Some(hwnd));
            } else {
                self.original_image = None;
                self.current_image = None;
                self.current_meta = FileMeta::default();
                self.error_text = Some("Keine weiteren Bilder in diesem Ordner.".to_string());
                self.recompute_layout();
                self.update_title(hwnd);
                app::invalidate(hwnd);
            }
        }
    }

    fn build_menu(&self) -> MenuSpec {
        let has_img = self.current_image.is_some();
        let has_path = self.gallery.current().is_some();
        MenuSpec::new(vec![
            MenuEntry::item(MENU_COPY, "Kopieren")
                .shortcut("Strg+C")
                .icon('\u{E8C8}')
                .enabled(has_img),
            MenuEntry::item(MENU_ROTATE_CCW, "Nach links drehen")
                .shortcut("Strg+Umschalt+R")
                .icon('\u{E7A7}')
                .enabled(has_img),
            MenuEntry::item(MENU_FLIP_H, "Horizontal spiegeln")
                .icon('\u{E8AB}')
                .enabled(has_img),
            MenuEntry::item(MENU_PRINT, "Drucken")
                .shortcut("Strg+P")
                .icon('\u{E749}')
                .enabled(has_path),
            MenuEntry::Separator,
            MenuEntry::item(MENU_WALLPAPER, "Als Hintergrund festlegen").enabled(has_path),
            MenuEntry::item(MENU_OPEN_LOCATION, "Im Explorer anzeigen")
                .icon('\u{E838}')
                .enabled(has_path),
            MenuEntry::item(MENU_OPEN_WITH, "Öffnen mit...").enabled(has_path),
            MenuEntry::Separator,
            MenuEntry::item(MENU_SLIDESHOW, "Diashow")
                .shortcut("F5")
                .icon('\u{E786}')
                .check(self.slideshow),
            MenuEntry::item(MENU_FULLSCREEN, "Vollbild")
                .shortcut("F11")
                .icon('\u{E740}')
                .check(self.fullscreen),
            MenuEntry::item(MENU_INFO, "Dateiinformationen")
                .shortcut("I")
                .icon('\u{E946}')
                .check(self.show_info),
            MenuEntry::item(MENU_FILMSTRIP, "Filmstreifen")
                .shortcut("F")
                .check(self.show_filmstrip),
            MenuEntry::item(MENU_CHECKER, "Schachbrett bei Transparenz").check(self.checker_bg),
            MenuEntry::Separator,
            MenuEntry::item(MENU_DELETE, "Löschen")
                .shortcut("Entf")
                .icon('\u{E74D}')
                .enabled(has_path),
        ])
    }

    fn show_more_menu(&mut self, hwnd: HWND, btn_rect: DirtyRect) {
        let mut pt = POINT {
            x: btn_rect.0,
            y: btn_rect.3 + 4,
        };
        // SAFETY: converts local button corner of our window to screen coordinates.
        unsafe {
            let _ = ClientToScreen(hwnd, &mut pt);
        }
        let spec = self.build_menu();
        if let Ok(Some(id)) = flyout_menu::show(hwnd, pt, false, spec) {
            self.on_menu_choice(hwnd, id);
        }
    }

    /// Hover, pressed-state fill and accent underline of an icon button; returns the fill.
    fn button_fill(
        &self,
        ctx: &mut PaintCtx<'_, HitTarget>,
        target: HitTarget,
        rect: DirtyRect,
        base_bg: u32,
        active: bool,
    ) -> u32 {
        let alpha = ctx.hover.alpha_for(target);
        let resting = if active {
            PhotosTheme::BUTTON_ACTIVE
        } else {
            base_bg
        };
        let fill = blend_rgb(resting, PhotosTheme::BUTTON_HOVER, alpha);
        if active || alpha > 0.0 {
            hdraw::rounded_rect(ctx.canvas, rect, fill, base_bg);
        }
        if active {
            let bar_w = ((rect.2 - rect.0) - 12).max(10);
            let bar_x = rect.0 + ((rect.2 - rect.0) - bar_w) / 2;
            ctx.canvas
                .fill_rect(bar_x, rect.3 - 2, bar_w, 2, PhotosTheme::ACCENT);
        }
        fill
    }

    /// An icon button whose glyph box starts at `offset` inside `rect`.
    #[allow(clippy::too_many_arguments)]
    fn draw_glyph_button(
        &self,
        ctx: &mut PaintCtx<'_, HitTarget>,
        target: HitTarget,
        rect: DirtyRect,
        base_bg: u32,
        active: bool,
        font: &Glyphs,
        glyph: &str,
        offset: (i32, i32),
    ) {
        let fill = self.button_fill(ctx, target, rect, base_bg, active);
        let surface = TextSurface {
            premultiplied: fill,
            alpha: 255,
            backdrop: base_bg,
        };
        font.draw(
            ctx.canvas,
            (rect.0 + offset.0, rect.1 + offset.1),
            glyph,
            PhotosTheme::TEXT_PRIMARY,
            255,
            surface,
        );
    }

    /// An outlined pill button; returns the surface for its label.
    fn draw_pill(
        &self,
        ctx: &mut PaintCtx<'_, HitTarget>,
        target: HitTarget,
        rect: DirtyRect,
        behind: u32,
        active: bool,
    ) -> TextSurface {
        let alpha = ctx.hover.alpha_for(target);
        let resting = if active {
            PhotosTheme::BUTTON_ACTIVE
        } else {
            PhotosTheme::PILL_BG
        };
        let fill = blend_rgb(resting, PhotosTheme::PILL_HOVER, alpha);
        let edge = if active {
            PhotosTheme::ACCENT
        } else {
            blend_rgb(PhotosTheme::PILL_EDGE, PhotosTheme::PILL_BORDER, alpha)
        };
        rounded_box(ctx.canvas, rect, fill, Some((edge, edge)), behind);
        TextSurface {
            premultiplied: fill,
            alpha: 255,
            backdrop: behind,
        }
    }

    fn draw_centered_label(
        &self,
        canvas: &mut Canvas,
        rect: DirtyRect,
        label: &str,
        color: u32,
        surface: TextSurface,
    ) {
        let lx = rect.0 + ((rect.2 - rect.0) - self.fonts.small.width(label)) / 2;
        let ly = rect.1 + ((rect.3 - rect.1) - 16) / 2;
        self.fonts
            .small
            .draw_on_surface(canvas, (lx, ly), label, color, 255, surface);
    }

    fn paint_top_bar(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &Layout) {
        let Some(tb) = layout.top_bar else {
            return;
        };
        let bg = PhotosTheme::CHROME_BG;
        // Seamless #202020 top bar with no bottom divider line.
        ctx.canvas
            .fill_rect(tb.0, tb.1, tb.2 - tb.0, tb.3 - tb.1, bg);

        let bar_surf = TextSurface {
            premultiplied: bg,
            alpha: 255,
            backdrop: bg,
        };

        for &(target, rect) in &layout.top_buttons {
            let font = match target {
                HitTarget::More => &self.fonts.glyph_20,
                _ => &self.fonts.glyph_16,
            };
            let (glyph, offset) = match target {
                HitTarget::Edit => {
                    let open = self.edit != EditMode::Off;
                    let surface = self.draw_pill(ctx, target, rect, bg, open);
                    draw_vector_icon(
                        ctx.canvas,
                        Icon::Edit,
                        (rect.0 + 11, rect.1 + 9),
                        PhotosTheme::TEXT_PRIMARY,
                    );
                    self.fonts.button.draw_on_surface(
                        ctx.canvas,
                        (rect.0 + 36, rect.1 + 8),
                        "Bearbeiten",
                        PhotosTheme::TEXT_PRIMARY,
                        255,
                        surface,
                    );
                    continue;
                }
                HitTarget::OpenWith => {
                    let surface = self.draw_pill(ctx, target, rect, bg, false);
                    self.fonts.button.draw_on_surface(
                        ctx.canvas,
                        (rect.0 + 12, rect.1 + 6),
                        "Öffnen mit",
                        PhotosTheme::TEXT_PRIMARY,
                        255,
                        surface,
                    );
                    draw_vector_icon(
                        ctx.canvas,
                        Icon::Chevron,
                        (rect.0 + 88, rect.1 + 12),
                        PhotosTheme::TEXT_MUTED,
                    );
                    continue;
                }
                HitTarget::RotateRight => ("\u{E7AD}", (10, 8)),
                HitTarget::Delete => ("\u{E74D}", (10, 8)),
                HitTarget::Print => ("\u{E749}", (10, 8)),
                HitTarget::Share => ("\u{E72D}", (10, 8)),
                HitTarget::More => ("\u{E712}", (8, 7)),
                _ => continue,
            };
            self.draw_glyph_button(ctx, target, rect, bg, false, font, glyph, offset);
            if target == HitTarget::More {
                // Match stock's 3-row ellipsis height inside the 32 px top button box.
                let clip_fill =
                    blend_rgb(bg, PhotosTheme::BUTTON_HOVER, ctx.hover.alpha_for(target));
                ctx.canvas
                    .fill_rect(rect.0 + 4, rect.1 + 18, rect.2 - rect.0 - 8, 2, clip_fill);
            }
        }

        // Centered filename in 12 px white Segoe UI Variable.
        let title_text = if self.current_meta.file_name.is_empty() {
            "Reforge Photos"
        } else {
            &self.current_meta.file_name
        };
        let left_bound = layout
            .top_buttons
            .iter()
            .filter(|(t, _)| *t != HitTarget::OpenWith)
            .map(|(_, r)| r.2)
            .max()
            .unwrap_or(16)
            + 16;
        let right_bound = layout
            .top_buttons
            .iter()
            .find(|(t, _)| *t == HitTarget::OpenWith)
            .map_or(layout.width - PhotosTheme::CAPTION_W - 16, |(_, r)| {
                r.0 - 16
            });
        let max_avail = right_bound - left_bound;
        if max_avail >= 40 {
            let fitted = self.fonts.small.fit(title_text, max_avail);
            let tw = self.fonts.small.width(&fitted);
            let ideal_x = (layout.width - tw + 1) / 2;
            let tx = ideal_x.clamp(left_bound, (right_bound - tw).max(left_bound));
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (tx, tb.1 + 16),
                &fitted,
                PhotosTheme::TEXT_PRIMARY,
                255,
                bar_surf,
            );
        }

        self.paint_captions(ctx);
    }

    /// Caption buttons with the glyphs where stock's taller title bar puts them; the hit and
    /// hover rectangles stay the kit's.
    fn paint_captions(&self, ctx: &mut PaintCtx<'_, HitTarget>) {
        let buttons = app::caption_buttons_for(ctx.width);
        let max_glyph = if ctx.maximized {
            "\u{E923}"
        } else {
            "\u{E922}"
        };
        for (hit, rect, glyph, x) in [
            (HTMINBUTTON, buttons.min, "\u{E921}", ctx.width - 126),
            (HTMAXBUTTON, buttons.max, max_glyph, ctx.width - 78),
            (HTCLOSE, buttons.close, "", ctx.width - 30),
        ] {
            let fill = if ctx.hovered_caption != Some(hit) {
                PhotosTheme::CHROME_BG
            } else if hit == HTCLOSE {
                0xc42b1c
            } else {
                PhotosTheme::PILL_BG
            };
            ctx.canvas
                .fill_rect(rect.0, rect.1, rect.2 - rect.0, rect.3 - rect.1, fill);
            if hit == HTCLOSE {
                draw_vector_icon(ctx.canvas, Icon::Close, (x, 19), PhotosTheme::TEXT_PRIMARY);
                continue;
            }
            if hit == HTMAXBUTTON && !ctx.maximized {
                draw_vector_icon(
                    ctx.canvas,
                    Icon::Maximize,
                    (x - 1, 18),
                    PhotosTheme::TEXT_PRIMARY,
                );
                continue;
            }
            let surface = TextSurface {
                premultiplied: fill,
                alpha: 255,
                backdrop: fill,
            };
            self.fonts.glyph_10.draw(
                ctx.canvas,
                (x, 19),
                glyph,
                PhotosTheme::TEXT_PRIMARY,
                255,
                surface,
            );
        }
    }

    fn paint_edit_bar(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &Layout) {
        let Some(eb) = layout.edit_bar else {
            return;
        };
        let bg = PhotosTheme::EDIT_BAR_BG;
        ctx.canvas
            .fill_rect(eb.0, eb.1, eb.2 - eb.0, eb.3 - eb.1, bg);
        ctx.canvas
            .fill_rect(eb.0, eb.3 - 1, eb.2 - eb.0, 1, PhotosTheme::DIVIDER);

        let surf = TextSurface {
            premultiplied: bg,
            alpha: 255,
            backdrop: bg,
        };
        let text_y = eb.1 + (eb.3 - eb.1) / 2 - 8;

        for (track, label, label_w, value) in [
            (
                layout.edit_brightness_track,
                "Helligkeit",
                68,
                self.edit_brightness,
            ),
            (
                layout.edit_contrast_track,
                "Kontrast",
                60,
                self.edit_contrast,
            ),
        ] {
            let Some(track) = track else {
                continue;
            };
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (track.0 - label_w, text_y),
                label,
                PhotosTheme::TEXT_MUTED,
                255,
                surf,
            );
            paint_fluent_slider(ctx.canvas, track, f64::from(value + 100) / 200.0, bg);
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (track.2 + 10, text_y),
                &format!("{value:+}"),
                PhotosTheme::TEXT_PRIMARY,
                255,
                surf,
            );
        }

        for &(target, rect) in &layout.edit_buttons {
            let (label, active, color) = match target {
                HitTarget::EditRotateLeft | HitTarget::EditRotateRight | HitTarget::EditFlipH => {
                    let glyph = match target {
                        HitTarget::EditRotateLeft => "\u{E7A7}",
                        HitTarget::EditRotateRight => "\u{E7AD}",
                        _ => "\u{E8AB}",
                    };
                    let font = &self.fonts.glyph_14;
                    self.draw_glyph_button(ctx, target, rect, bg, false, font, glyph, (9, 7));
                    continue;
                }
                HitTarget::EditCrop => (
                    "Zuschneiden",
                    self.edit == EditMode::Crop,
                    PhotosTheme::TEXT_PRIMARY,
                ),
                HitTarget::CropAspect(p) => {
                    (p.label(), p == self.crop_preset, PhotosTheme::TEXT_PRIMARY)
                }
                HitTarget::CropApply => ("Anwenden", false, PhotosTheme::TEXT_PRIMARY),
                HitTarget::EditReset => (
                    "Zurücksetzen",
                    false,
                    if self.is_modified() {
                        PhotosTheme::TEXT_PRIMARY
                    } else {
                        PhotosTheme::TEXT_MUTED
                    },
                ),
                HitTarget::EditSaveCopy => (
                    "Kopie speichern",
                    self.is_modified(),
                    PhotosTheme::TEXT_PRIMARY,
                ),
                _ => continue,
            };
            let ps = self.draw_pill(ctx, target, rect, bg, active);
            self.draw_centered_label(ctx.canvas, rect, label, color, ps);
        }

        // Save result, only where it fits between the tools and the right-hand buttons.
        if !self.last_status.is_empty()
            && let Some(reset) = layout.rect_of(HitTarget::EditReset)
        {
            let tools_end = layout
                .edit_buttons
                .iter()
                .filter(|(_, r)| r.2 <= reset.0)
                .map(|(_, r)| r.2)
                .max()
                .unwrap_or(0);
            let avail = reset.0 - tools_end - 32;
            if avail > 80 {
                let text = self.fonts.small.fit(&self.last_status, avail);
                let tx = reset.0 - 16 - self.fonts.small.width(&text);
                self.fonts.small.draw_on_surface(
                    ctx.canvas,
                    (tx, text_y),
                    &text,
                    PhotosTheme::TEXT_MUTED,
                    255,
                    surf,
                );
            }
        }
    }

    fn paint_canvas(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &Layout) {
        let cr = layout.canvas_rect;
        let work = layout.work_rect;
        let clip = match ctx.dirty {
            Some(d) => {
                let x0 = work.0.max(d.0);
                let y0 = work.1.max(d.1);
                let x1 = work.2.min(d.2);
                let y1 = work.3.min(d.3);
                if x0 >= x1 || y0 >= y1 {
                    return;
                }
                (x0, y0, x1, y1)
            }
            None => work,
        };
        ctx.canvas.fill_rect(
            clip.0,
            clip.1,
            clip.2 - clip.0,
            clip.3 - clip.1,
            PhotosTheme::CANVAS_BG,
        );

        if let Some(img) = &self.current_image {
            let vp = self.viewport.borrow();
            let cw = (cr.2 - cr.0).max(1);
            let ch = (cr.3 - cr.1).max(1);
            let scale = vp.effective_scale(img.width, img.height, cw, ch);
            let (ox, oy) = vp.image_origin(img.width, img.height, cr);
            let (dw, dh) = (ctx.canvas.width, ctx.canvas.height);
            blit_image_viewport(
                ctx.canvas.pixels_mut(),
                dw,
                dh,
                img,
                clip,
                scale,
                ox,
                oy,
                self.checker_bg,
                PhotosTheme::CANVAS_BG,
            );
        } else {
            let msg = self
                .error_text
                .as_deref()
                .unwrap_or("Bilddatei hier öffnen");
            let tw = self.fonts.body.width(msg);
            let tx = cr.0 + ((cr.2 - cr.0) - tw) / 2;
            let ty = cr.1 + ((cr.3 - cr.1) - 18) / 2 + 18;
            let surface = TextSurface {
                premultiplied: PhotosTheme::CANVAS_BG,
                alpha: 255,
                backdrop: PhotosTheme::CANVAS_BG,
            };
            self.fonts.glyph_20.draw(
                ctx.canvas,
                (cr.0 + ((cr.2 - cr.0) - 20) / 2, ty - 34),
                "\u{EB9F}",
                PhotosTheme::TEXT_DISABLED,
                255,
                surface,
            );
            self.fonts.body.draw_on_surface(
                ctx.canvas,
                (tx, ty),
                msg,
                PhotosTheme::TEXT_MUTED,
                255,
                surface,
            );
        }

        if let Some(sel) = self.crop_screen_rect() {
            self.paint_crop_overlay(ctx.canvas, work, clip, sel);
            return;
        }

        // Auto-hide < and > floating navigation arrows unless pointer is within 96 px of edge.
        let (cx, cy) = self.cursor_pt.get();
        let (show_prev, show_next) = layout.nav_arrows_visible(cx, cy);
        for (visible, opt_r, target, glyph) in [
            (show_prev, layout.nav_prev, HitTarget::PrevArrow, "\u{E76B}"),
            (show_next, layout.nav_next, HitTarget::NextArrow, "\u{E76C}"),
        ] {
            if !visible {
                continue;
            }
            if let Some(r) = opt_r {
                let alpha = ctx.hover.alpha_for(target);
                let fill = blend_rgb(0x282828, 0x3b3b3b, alpha);
                hdraw::rounded_field_bordered(
                    ctx.canvas,
                    r,
                    fill,
                    PhotosTheme::PILL_BORDER,
                    PhotosTheme::CANVAS_BG,
                );
                let surf = TextSurface {
                    premultiplied: fill,
                    alpha: 255,
                    backdrop: PhotosTheme::CANVAS_BG,
                };
                let gx = r.0 + ((r.2 - r.0) - 14) / 2;
                let gy = r.1 + ((r.3 - r.1) - 14) / 2;
                let fg = if alpha > 0.1 {
                    PhotosTheme::TEXT_PRIMARY
                } else {
                    PhotosTheme::TEXT_MUTED
                };
                self.fonts
                    .glyph_14
                    .draw(ctx.canvas, (gx, gy), glyph, fg, 255, surf);
            }
        }
    }

    /// Dimmed surroundings, white frame with corner brackets and edge grips, and
    /// rule-of-thirds lines. Only pixels inside `clip` are touched.
    fn paint_crop_overlay(
        &self,
        canvas: &mut Canvas,
        work: DirtyRect,
        clip: DirtyRect,
        sel: DirtyRect,
    ) {
        let (cw, ch) = (canvas.width, canvas.height);
        let pixels = canvas.pixels_mut();
        let mut shade = |r: DirtyRect, color: u32, alpha: f32| {
            let x0 = r.0.max(clip.0).max(work.0).max(0);
            let y0 = r.1.max(clip.1).max(work.1).max(0);
            let x1 = r.2.min(clip.2).min(work.2).min(cw);
            let y1 = r.3.min(clip.3).min(work.3).min(ch);
            for y in y0..y1 {
                for x in x0..x1 {
                    let at = (y * cw + x) as usize;
                    pixels[at] = 0xff00_0000 | blend_rgb(pixels[at] & 0x00ff_ffff, color, alpha);
                }
            }
        };
        let (x0, y0, x1, y1) = sel;
        // Mask: above, below, left and right of the selection.
        for r in [
            (work.0, work.1, work.2, y0),
            (work.0, y1, work.2, work.3),
            (work.0, y0, x0, y1),
            (x1, y0, work.2, y1),
        ] {
            shade(r, 0x000000, 0.6);
        }
        let white = 0xffffff;
        for i in 1..3 {
            let gx = x0 + (x1 - x0) * i / 3;
            let gy = y0 + (y1 - y0) * i / 3;
            shade((gx, y0, gx + 1, y1), white, 0.55);
            shade((x0, gy, x1, gy + 1), white, 0.55);
        }
        for r in [
            (x0, y0, x1, y0 + 1),
            (x0, y1 - 1, x1, y1),
            (x0, y0, x0 + 1, y1),
            (x1 - 1, y0, x1, y1),
        ] {
            shade(r, white, 1.0);
        }
        // Corner brackets (3 px, straddling the frame) and grips in the middle of each edge.
        let arm = 20.min((x1 - x0) / 3).min((y1 - y0) / 3).max(3);
        for (cx, sx) in [(x0 - 2, 1), (x1 + 2, -1)] {
            for (cy, sy) in [(y0 - 2, 1), (y1 + 2, -1)] {
                let span = |a: i32, dir: i32, len: i32| {
                    if dir > 0 { (a, a + len) } else { (a - len, a) }
                };
                let (hx0, hx1) = span(cx, sx, arm);
                let (hy0, hy1) = span(cy, sy, 3);
                shade((hx0, hy0, hx1, hy1), white, 1.0);
                let (vx0, vx1) = span(cx, sx, 3);
                let (vy0, vy1) = span(cy, sy, arm);
                shade((vx0, vy0, vx1, vy1), white, 1.0);
            }
        }
        let (mx, my) = ((x0 + x1) / 2, (y0 + y1) / 2);
        let half = arm / 2 + 1;
        for r in [
            (mx - half, y0 - 2, mx + half, y0 + 1),
            (mx - half, y1 - 1, mx + half, y1 + 2),
            (x0 - 2, my - half, x0 + 1, my + half),
            (x1 - 1, my - half, x1 + 2, my + half),
        ] {
            shade(r, white, 1.0);
        }
    }

    fn paint_filmstrip(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &Layout) {
        let Some(fr) = layout.filmstrip_rect else {
            return;
        };
        ctx.canvas
            .fill_rect(fr.0, fr.1, fr.2 - fr.0, fr.3 - fr.1, PhotosTheme::CHROME_BG);
        ctx.canvas
            .fill_rect(fr.0, fr.1, fr.2 - fr.0, 1, PhotosTheme::DIVIDER);

        let (dw, dh) = (ctx.canvas.width, ctx.canvas.height);
        for &(idx, r) in &layout.film_items {
            let active = idx == self.gallery.index;
            let hover_alpha = ctx.hover.alpha_for(HitTarget::FilmItem(idx));
            let slot_bg = if active {
                PhotosTheme::BUTTON_ACTIVE
            } else {
                blend_rgb(0x282828, 0x3a3a3a, hover_alpha)
            };
            ctx.canvas
                .fill_rect(r.0, r.1, r.2 - r.0, r.3 - r.1, slot_bg);
            if let Some(path) = self.gallery.items.get(idx)
                && let Some(thumb) = self.thumbs.get(path)
            {
                let inner_w = r.2 - r.0 - 4;
                let inner_h = r.3 - r.1 - 4;
                let scale = (inner_w as f64 / thumb.width as f64)
                    .min(inner_h as f64 / thumb.height as f64)
                    .min(1.0);
                let ox = r.0 as f64 + 2.0 + (inner_w as f64 - thumb.width as f64 * scale) * 0.5;
                let oy = r.1 as f64 + 2.0 + (inner_h as f64 - thumb.height as f64 * scale) * 0.5;
                blit_image_viewport(
                    ctx.canvas.pixels_mut(),
                    dw,
                    dh,
                    thumb,
                    (r.0 + 2, r.1 + 2, r.2 - 2, r.3 - 2),
                    scale,
                    ox,
                    oy,
                    false,
                    slot_bg,
                );
            }
            if active {
                let c = PhotosTheme::ACCENT;
                ctx.canvas.fill_rect(r.0, r.1, r.2 - r.0, 2, c);
                ctx.canvas.fill_rect(r.0, r.3 - 2, r.2 - r.0, 2, c);
                ctx.canvas.fill_rect(r.0, r.1, 2, r.3 - r.1, c);
                ctx.canvas.fill_rect(r.2 - 2, r.1, 2, r.3 - r.1, c);
            }
        }
    }

    fn paint_info_pane(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &Layout) {
        let Some(ir) = layout.info_rect else {
            return;
        };
        ctx.canvas
            .fill_rect(ir.0, ir.1, ir.2 - ir.0, ir.3 - ir.1, PhotosTheme::PANEL_BG);
        ctx.canvas
            .fill_rect(ir.0, ir.1, 1, ir.3 - ir.1, PhotosTheme::DIVIDER);

        let surf = TextSurface {
            premultiplied: PhotosTheme::PANEL_BG,
            alpha: 255,
            backdrop: PhotosTheme::PANEL_BG,
        };
        let x = ir.0 + 16;
        let max_w = ir.2 - ir.0 - 32;
        let mut y = ir.1 + 18;

        self.fonts.title.draw_on_surface(
            ctx.canvas,
            (x, y),
            "Informationen",
            PhotosTheme::TEXT_PRIMARY,
            255,
            surf,
        );
        y += 30;
        ctx.canvas.fill_rect(x, y, max_w, 1, PhotosTheme::DIVIDER);
        y += 16;

        let name = if self.current_meta.file_name.is_empty() {
            "Keine Datei"
        } else {
            &self.current_meta.file_name
        };
        let name_fit = self.fonts.body_semi.fit(name, max_w);
        self.fonts.body_semi.draw_on_surface(
            ctx.canvas,
            (x, y),
            &name_fit,
            PhotosTheme::TEXT_PRIMARY,
            255,
            surf,
        );
        y += 28;

        let (dims, fmt, zoom_str) = if let Some(img) = &self.current_image {
            let pct =
                self.viewport
                    .borrow()
                    .zoom_percent(img.width, img.height, layout.canvas_rect);
            (
                format!("{} x {} px", img.width, img.height),
                img.format_label.clone(),
                format!("{pct} %"),
            )
        } else {
            ("-".to_string(), "-".to_string(), "-".to_string())
        };

        let mut rows: Vec<(&str, String)> = vec![
            ("Abmessungen", dims),
            ("Format", fmt),
            ("Dateigröße", self.current_meta.size_text.clone()),
            ("Geändert", self.current_meta.modified_text.clone()),
            ("Zoom", zoom_str),
        ];
        if !self.gif_frames.is_empty() {
            rows.push(("Bilder (GIF)", format!("{}", self.gif_frames.len())));
        }

        for (label, value) in rows {
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (x, y),
                label,
                PhotosTheme::TEXT_MUTED,
                255,
                surf,
            );
            let vw = self.fonts.body.width(&value);
            let vx = (ir.2 - 16 - vw).max(x + 92);
            let fit_v = self.fonts.body.fit(&value, ir.2 - 16 - vx);
            self.fonts.body.draw_on_surface(
                ctx.canvas,
                (vx, y - 1),
                &fit_v,
                PhotosTheme::TEXT_PRIMARY,
                255,
                surf,
            );
            y += 26;
        }

        let exif_rows = self.current_meta.exif.rows_de();
        if !exif_rows.is_empty() {
            y += 4;
            ctx.canvas.fill_rect(x, y, max_w, 1, PhotosTheme::DIVIDER);
            y += 12;
            self.fonts.body_semi.draw_on_surface(
                ctx.canvas,
                (x, y),
                "Aufnahmedaten (EXIF)",
                PhotosTheme::TEXT_PRIMARY,
                255,
                surf,
            );
            y += 24;
            for (label, value) in exif_rows {
                if y + 22 > layout.info_open_location.map_or(ir.3 - 12, |r| r.1 - 12) {
                    break;
                }
                self.fonts.small.draw_on_surface(
                    ctx.canvas,
                    (x, y),
                    label,
                    PhotosTheme::TEXT_MUTED,
                    255,
                    surf,
                );
                let vw = self.fonts.body.width(&value);
                let vx = (ir.2 - 16 - vw).max(x + 88);
                let fit_v = self.fonts.body.fit(&value, ir.2 - 16 - vx);
                self.fonts.body.draw_on_surface(
                    ctx.canvas,
                    (vx, y - 1),
                    &fit_v,
                    PhotosTheme::TEXT_PRIMARY,
                    255,
                    surf,
                );
                y += 24;
            }
        }

        y += 8;
        if y + 40 < layout.info_open_location.map_or(ir.3 - 12, |r| r.1 - 12) {
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (x, y),
                "Ordner",
                PhotosTheme::TEXT_MUTED,
                255,
                surf,
            );
            y += 20;
            let folder = &self.current_meta.folder_text;
            let wrapped = tooltip::wrap_lines_with(std::slice::from_ref(folder), max_w, 3, |s| {
                self.fonts.small.width(s)
            })
            .0;
            for line in wrapped {
                self.fonts.small.draw_on_surface(
                    ctx.canvas,
                    (x, y),
                    &line,
                    PhotosTheme::TEXT_PRIMARY,
                    255,
                    surf,
                );
                y += 18;
            }
        }

        if let Some(r) = layout.info_open_location {
            let alpha = ctx.hover.alpha_for(HitTarget::InfoOpenLocation);
            let fill = blend_rgb(PhotosTheme::BUTTON_HOVER, PhotosTheme::BUTTON_ACTIVE, alpha);
            hdraw::rounded_rect(ctx.canvas, r, fill, PhotosTheme::PANEL_BG);
            let bsurf = TextSurface {
                premultiplied: fill,
                alpha: 255,
                backdrop: PhotosTheme::PANEL_BG,
            };
            let lbl = "Dateipfad öffnen";
            let lw = self.fonts.small.width(lbl);
            let lx = r.0 + ((r.2 - r.0) - lw) / 2;
            let ly = r.1 + ((r.3 - r.1) - 16) / 2;
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (lx, ly),
                lbl,
                PhotosTheme::TEXT_PRIMARY,
                255,
                bsurf,
            );
        }
        if let Some(r) = layout.info_copy_path {
            let alpha = ctx.hover.alpha_for(HitTarget::InfoCopyPath);
            let fill = blend_rgb(PhotosTheme::BUTTON_HOVER, PhotosTheme::BUTTON_ACTIVE, alpha);
            hdraw::rounded_rect(ctx.canvas, r, fill, PhotosTheme::PANEL_BG);
            let bsurf = TextSurface {
                premultiplied: fill,
                alpha: 255,
                backdrop: PhotosTheme::PANEL_BG,
            };
            let lbl = "Bild kopieren";
            let lw = self.fonts.small.width(lbl);
            let lx = r.0 + ((r.2 - r.0) - lw) / 2;
            let ly = r.1 + ((r.3 - r.1) - 16) / 2;
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (lx, ly),
                lbl,
                PhotosTheme::TEXT_PRIMARY,
                255,
                bsurf,
            );
        }
    }

    fn paint_bottom_bar(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &Layout) {
        let Some(bb) = layout.bottom_bar else {
            return;
        };
        let bg = PhotosTheme::BOTTOM_BAR_BG;
        let top = bb.1;
        ctx.canvas.fill_rect(bb.0, top, bb.2 - bb.0, bb.3 - top, bg);

        let surf = TextSurface {
            premultiplied: bg,
            alpha: 255,
            backdrop: bg,
        };
        let separator = |canvas: &mut Canvas, x: i32| {
            canvas.fill_rect(x, top + 10, 1, 12, PhotosTheme::BOTTOM_SEP);
        };

        // Left metadata: PNG | [icon] 2560 x 1440 | [icon] 3.2 MB.
        if let Some(img) = &self.current_image {
            let right_limit = layout
                .rect_of(HitTarget::BottomInfo)
                .map_or(layout.width / 2 - 24, |r| r.0 - 8);
            let label = |canvas: &mut Canvas, x: i32, text: &str| {
                self.fonts.small.draw_on_surface(
                    canvas,
                    (x, top + 8),
                    text,
                    PhotosTheme::TEXT_MUTED,
                    255,
                    surf,
                );
                x + self.fonts.small.width(text)
            };
            let mut end = 101;
            if end + self.fonts.small.width(&img.format_label) < right_limit {
                end = label(ctx.canvas, end, &img.format_label);
                let dims = format!("{} x {}", img.width, img.height);
                let sep = end + 9;
                if sep + 29 + self.fonts.small.width(&dims) < right_limit {
                    separator(ctx.canvas, sep);
                    draw_vector_icon(
                        ctx.canvas,
                        Icon::Dimensions,
                        (sep + 8, top + 10),
                        PhotosTheme::TEXT_MUTED,
                    );
                    end = label(ctx.canvas, sep + 29, &dims);
                    let size = &self.current_meta.size_compact;
                    let sep = end + 8;
                    if !size.is_empty() && sep + 29 + self.fonts.small.width(size) < right_limit {
                        separator(ctx.canvas, sep);
                        draw_vector_icon(ctx.canvas, Icon::FileSize, (sep + 8, top + 9), 0xc1c1c1);
                        label(ctx.canvas, sep + 29, size);
                    }
                }
            }
        }

        for &sx in &layout.bottom_separators {
            ctx.canvas
                .fill_rect(sx, top + 4, 1, 24, PhotosTheme::BOTTOM_SEP);
        }

        let (zoom_pct_text, slider_frac) = if let Some(img) = &self.current_image {
            let cw = (layout.canvas_rect.2 - layout.canvas_rect.0).max(1);
            let ch = (layout.canvas_rect.3 - layout.canvas_rect.1).max(1);
            let fit = Viewport::fit_scale(img.width, img.height, cw, ch);
            let vp = self.viewport.borrow();
            let cur = vp.effective_scale(img.width, img.height, cw, ch);
            let pct = (cur * 100.0).round() as u32;
            (format!("{pct} %"), zoom_slider_fraction(cur, fit))
        } else {
            ("-".to_string(), 0.0)
        };

        let is_fit = matches!(self.viewport.borrow().zoom, ZoomMode::Fit);
        let white = PhotosTheme::TEXT_PRIMARY;

        for &(target, rect) in &layout.bottom_buttons {
            // Icons without a Windows glyph are vector shapes, the rest Fluent Icons.
            let (vector, glyph, active) = match target {
                HitTarget::Filmstrip => (Some((Icon::Filmstrip, 6)), "", self.show_filmstrip),
                HitTarget::Slideshow => (
                    None,
                    if self.slideshow {
                        "\u{E769}"
                    } else {
                        "\u{E786}"
                    },
                    self.slideshow,
                ),
                HitTarget::BottomInfo => (None, "\u{E946}", self.show_info),
                HitTarget::ScanText => (Some((Icon::ScanText, 5)), "", false),
                HitTarget::ZoomFit => (Some((Icon::Fit, 6)), "", !is_fit),
                HitTarget::ZoomOut => (None, "\u{E71F}", false),
                HitTarget::ZoomIn => (None, "\u{E8A3}", false),
                HitTarget::Fullscreen if self.fullscreen => (None, "\u{E73F}", true),
                HitTarget::Fullscreen => (Some((Icon::Fullscreen, 6)), "", false),
                HitTarget::ZoomPercent => {
                    let alpha = ctx.hover.alpha_for(target);
                    let fill = blend_rgb(PhotosTheme::ZOOM_PILL_BG, PhotosTheme::PILL_HOVER, alpha);
                    let edge = (PhotosTheme::ZOOM_PILL_TOP, PhotosTheme::ZOOM_PILL_EDGE);
                    rounded_box(ctx.canvas, rect, fill, Some(edge), bg);
                    let ps = TextSurface {
                        premultiplied: fill,
                        alpha: 255,
                        backdrop: bg,
                    };
                    self.fonts.small.draw_on_surface(
                        ctx.canvas,
                        (rect.0 + 12, rect.1 + 3),
                        &zoom_pct_text,
                        PhotosTheme::TEXT_ZOOM,
                        255,
                        ps,
                    );
                    draw_vector_icon(
                        ctx.canvas,
                        Icon::Chevron,
                        (rect.0 + 58, rect.1 + 7),
                        PhotosTheme::TEXT_MUTED,
                    );
                    continue;
                }
                HitTarget::ZoomSlider => {
                    if let Some(track) = layout.zoom_slider_track {
                        paint_fluent_slider(ctx.canvas, track, slider_frac, bg);
                    }
                    continue;
                }
                _ => continue,
            };
            if let Some((icon, dy)) = vector {
                self.button_fill(ctx, target, rect, bg, active);
                draw_vector_icon(ctx.canvas, icon, (rect.0 + 8, rect.1 + dy), white);
            } else {
                let font = &self.fonts.glyph_16;
                self.draw_glyph_button(ctx, target, rect, bg, active, font, glyph, (8, 5));
            }
        }
    }
}

impl AppHandler for PhotosHandler {
    type HoverTarget = HitTarget;

    fn on_create(&mut self, hwnd: HWND) {
        self.hwnd.set(Some(hwnd));
        self.update_title(hwnd);
        if self.current_image.is_some() {
            self.kick_prefetch(hwnd);
        }
        if self.gif_frames.len() > 1 {
            self.schedule_gif_timer(hwnd);
        }
    }

    fn on_resize(&mut self, _hwnd: HWND, width: i32, height: i32) {
        self.client = (width, height);
        self.recompute_layout();
        if let Some(img) = &self.current_image {
            let canvas = self.layout.borrow().canvas_rect;
            self.viewport
                .borrow_mut()
                .clamp_pan(img.width, img.height, canvas);
        }
    }

    fn paint(&mut self, ctx: &mut PaintCtx<'_, HitTarget>) {
        if (ctx.width, ctx.height) != self.client {
            self.client = (ctx.width, ctx.height);
            self.recompute_layout();
        }
        let layout = self.layout.borrow().clone();
        self.paint_canvas(ctx, &layout);
        self.paint_top_bar(ctx, &layout);
        self.paint_edit_bar(ctx, &layout);
        self.paint_filmstrip(ctx, &layout);
        self.paint_info_pane(ctx, &layout);
        self.paint_bottom_bar(ctx, &layout);
    }

    fn is_caption_drag(&self, x: i32, y: i32) -> bool {
        !self.fullscreen
            && (0..PhotosTheme::TOP_BAR_H).contains(&y)
            && self.layout.borrow().hit_test(x, y).is_none()
            && app::caption_buttons_for(self.client.0).hit(x, y).is_none()
    }

    fn hover_at(&self, x: i32, y: i32) -> Option<(HitTarget, DirtyRect)> {
        self.cursor_pt.set((x, y));

        // Repaint left/right arrow zones when edge reveal visibility changes.
        let new_vis = self.layout.borrow().nav_arrows_visible(x, y);
        let old_vis = self.prev_arrow_vis.replace(new_vis);
        if new_vis != old_vis
            && let Some(hwnd) = self.hwnd.get()
        {
            let layout = self.layout.borrow();
            if new_vis.0 != old_vis.0
                && let Some(r) = layout.nav_prev
            {
                app::invalidate_rect(hwnd, r);
            }
            if new_vis.1 != old_vis.1
                && let Some(r) = layout.nav_next
            {
                app::invalidate_rect(hwnd, r);
            }
            // Start a lightweight cursor-leave poll only while an edge arrow is visible,
            // since reforge-kit handles WM_MOUSELEAVE without forwarding it to on_user_message.
            let was_any = old_vis.0 || old_vis.1;
            let now_any = new_vis.0 || new_vis.1;
            if now_any && !was_any {
                // SAFETY: arms a periodic timer on our own window.
                unsafe {
                    let _ = SetTimer(Some(hwnd), NAV_POLL_TIMER_ID, NAV_POLL_INTERVAL_MS, None);
                }
            } else if !now_any && was_any {
                // SAFETY: stops our own timer when arrows hide.
                unsafe {
                    let _ = KillTimer(Some(hwnd), NAV_POLL_TIMER_ID);
                }
            }
        }

        if let Some(DragMode::Pan(lx, ly)) = self.drag.get() {
            let (dx, dy) = ((x - lx) as f64, (y - ly) as f64);
            self.drag.set(Some(DragMode::Pan(x, y)));
            if let Some(img) = &self.current_image {
                let canvas = self.layout.borrow().canvas_rect;
                self.viewport
                    .borrow_mut()
                    .pan_by(dx, dy, canvas, img.width, img.height);
                if let Some(hwnd) = self.hwnd.get() {
                    app::invalidate_rect(hwnd, canvas);
                }
            }
            return None;
        }
        self.layout.borrow().hit_test(x, y)
    }

    /// Slider and crop handle drags. The kit forwards pointer motion only through this hook.
    fn on_mouse_move(&mut self, hwnd: HWND, x: i32, y: i32) {
        match self.drag.get() {
            Some(DragMode::Crop { .. }) => self.drag_crop(hwnd, x, y),
            Some(DragMode::ZoomSlider) => self.apply_zoom_slider_x(hwnd, x),
            Some(DragMode::BrightnessSlider) => self.apply_brightness_slider_x(hwnd, x),
            Some(DragMode::ContrastSlider) => self.apply_contrast_slider_x(hwnd, x),
            Some(DragMode::Pan(..)) | None => {}
        }
    }

    fn tooltip_at(&self, x: i32, y: i32) -> Option<(usize, Vec<String>, TooltipStyle)> {
        if self.drag.get().is_some() {
            return None;
        }
        let (target, _) = self.layout.borrow().hit_test(x, y)?;
        Some((
            target.uia_id() as usize,
            vec![target.tooltip().to_string()],
            TooltipStyle::Chrome,
        ))
    }

    fn on_click(&mut self, hwnd: HWND, x: i32, y: i32, double: bool) {
        self.cursor_pt.set((x, y));
        let hit = self.layout.borrow().hit_test(x, y);
        if let Some((target, rect)) = hit {
            match target {
                HitTarget::Edit => self.toggle_edit(hwnd),
                HitTarget::RotateRight => self.rotate_cw(hwnd),
                HitTarget::Delete => self.delete_current(hwnd),
                HitTarget::Print => self.print_current_image(hwnd),
                HitTarget::Share => self.copy_current_image(hwnd),
                HitTarget::More => self.show_more_menu(hwnd, rect),
                HitTarget::OpenWith => self.open_with_current(hwnd),
                HitTarget::EditBrightnessSlider => {
                    self.drag.set(Some(DragMode::BrightnessSlider));
                    self.apply_brightness_slider_x(hwnd, x);
                    // SAFETY: captures pointer input for smooth slider dragging on our own window.
                    unsafe {
                        SetCapture(hwnd);
                    }
                }
                HitTarget::EditContrastSlider => {
                    self.drag.set(Some(DragMode::ContrastSlider));
                    self.apply_contrast_slider_x(hwnd, x);
                    // SAFETY: captures pointer input for smooth slider dragging on our own window.
                    unsafe {
                        SetCapture(hwnd);
                    }
                }
                HitTarget::EditRotateLeft => self.rotate_ccw(hwnd),
                HitTarget::EditRotateRight => self.rotate_cw(hwnd),
                HitTarget::EditFlipH => self.flip_horizontal(hwnd),
                HitTarget::EditReset => self.reset_edits(hwnd),
                HitTarget::EditCrop => self.set_crop_mode(hwnd, self.edit != EditMode::Crop),
                HitTarget::CropAspect(preset) => self.set_crop_preset(hwnd, preset),
                HitTarget::CropApply => self.apply_crop(hwnd),
                // Stock extracts text here; Reforge only says so in the tooltip for now.
                HitTarget::ScanText => {}
                HitTarget::EditSaveCopy => {
                    let _ = self.save_edit_copy(hwnd);
                }
                HitTarget::Filmstrip => self.toggle_filmstrip(hwnd),
                HitTarget::Slideshow => self.toggle_slideshow(hwnd),
                HitTarget::BottomInfo => self.toggle_info(hwnd),
                HitTarget::ZoomFit | HitTarget::ZoomPercent => self.toggle_fit_100(hwnd, None),
                HitTarget::ZoomOut => self.zoom_step(hwnd, false),
                HitTarget::ZoomSlider => {
                    self.drag.set(Some(DragMode::ZoomSlider));
                    self.apply_zoom_slider_x(hwnd, x);
                    // SAFETY: captures pointer input for smooth slider dragging on our own window.
                    unsafe {
                        SetCapture(hwnd);
                    }
                }
                HitTarget::ZoomIn => self.zoom_step(hwnd, true),
                HitTarget::Fullscreen => self.toggle_fullscreen(hwnd),
                HitTarget::PrevArrow => self.navigate_prev(hwnd),
                HitTarget::NextArrow => self.navigate_next(hwnd),
                HitTarget::FilmItem(idx) => {
                    if let Some(p) = self.gallery.select_index(idx).map(Path::to_path_buf) {
                        self.load_path(&p, Some(hwnd));
                    }
                }
                HitTarget::InfoOpenLocation => self.open_location_current(),
                HitTarget::InfoCopyPath => self.copy_current_image(hwnd),
            }
            return;
        }

        if let Some(sel) = self.crop_screen_rect() {
            if let Some(handle) = hit_handle(sel, x, y, CROP_HIT_TOL) {
                self.drag.set(Some(DragMode::Crop {
                    handle,
                    start: self.crop_rect,
                    from: (x, y),
                }));
                // SAFETY: captures pointer input for our own live window while dragging a handle.
                unsafe {
                    SetCapture(hwnd);
                }
            }
            return;
        }

        let canvas = self.layout.borrow().canvas_rect;
        if rect_contains(canvas, x, y) {
            if double {
                self.toggle_fit_100(hwnd, Some((x, y)));
            } else if let Some(img) = &self.current_image
                && self
                    .viewport
                    .borrow()
                    .can_pan(img.width, img.height, canvas)
            {
                self.drag.set(Some(DragMode::Pan(x, y)));
                // SAFETY: captures pointer input for our own live window during pan dragging.
                unsafe {
                    SetCapture(hwnd);
                }
            }
        }
    }

    fn context_menu(&mut self, _hwnd: HWND, _screen_pt: POINT) -> Option<MenuSpec> {
        Some(self.build_menu())
    }

    fn on_menu_choice(&mut self, hwnd: HWND, id: usize) {
        match id {
            MENU_COPY => self.copy_current_image(hwnd),
            MENU_ROTATE_CCW => self.rotate_ccw(hwnd),
            MENU_FLIP_H => self.flip_horizontal(hwnd),
            MENU_PRINT => self.print_current_image(hwnd),
            MENU_WALLPAPER => self.set_wallpaper_current(),
            MENU_OPEN_LOCATION => self.open_location_current(),
            MENU_OPEN_WITH => self.open_with_current(hwnd),
            MENU_SLIDESHOW => self.toggle_slideshow(hwnd),
            MENU_FULLSCREEN => self.toggle_fullscreen(hwnd),
            MENU_INFO => self.toggle_info(hwnd),
            MENU_FILMSTRIP => self.toggle_filmstrip(hwnd),
            MENU_CHECKER => self.toggle_checker(hwnd),
            MENU_DELETE => self.delete_current(hwnd),
            _ => {}
        }
    }

    fn on_key(&mut self, hwnd: HWND, vk: u16, ctrl: bool, shift: bool, alt: bool) -> bool {
        match vk {
            x if x == VK_LEFT.0 => {
                self.navigate_prev(hwnd);
                true
            }
            x if x == VK_RIGHT.0 => {
                self.navigate_next(hwnd);
                true
            }
            x if x == VK_HOME.0 => {
                if let Some(p) = self.gallery.first().map(Path::to_path_buf) {
                    self.load_path(&p, Some(hwnd));
                }
                true
            }
            x if x == VK_END.0 => {
                if let Some(p) = self.gallery.last().map(Path::to_path_buf) {
                    self.load_path(&p, Some(hwnd));
                }
                true
            }
            x if x == VK_F5.0 => {
                self.toggle_slideshow(hwnd);
                true
            }
            x if x == VK_F11.0 => {
                self.toggle_fullscreen(hwnd);
                true
            }
            x if x == VK_RETURN.0 && !alt && self.edit == EditMode::Crop => {
                self.apply_crop(hwnd);
                true
            }
            x if x == b'C' as u16 && !ctrl => {
                self.set_crop_mode(hwnd, self.edit != EditMode::Crop);
                true
            }
            x if x == VK_ESCAPE.0 => {
                if self.edit == EditMode::Crop {
                    self.set_crop_mode(hwnd, false);
                } else if self.fullscreen {
                    self.toggle_fullscreen(hwnd);
                } else if self.slideshow {
                    self.toggle_slideshow(hwnd);
                } else if self.edit != EditMode::Off {
                    self.toggle_edit(hwnd);
                } else {
                    // SAFETY: asks our own window to close.
                    unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                true
            }
            x if x == b'E' as u16 => {
                self.toggle_edit(hwnd);
                true
            }
            x if x == b'P' as u16 && ctrl => {
                self.print_current_image(hwnd);
                true
            }
            x if x == b'R' as u16 => {
                if ctrl && shift {
                    self.rotate_ccw(hwnd);
                } else {
                    self.rotate_cw(hwnd);
                }
                true
            }
            x if x == b'C' as u16 && ctrl => {
                self.copy_current_image(hwnd);
                true
            }
            x if x == VK_DELETE.0 => {
                self.delete_current(hwnd);
                true
            }
            x if x == b'I' as u16 || (x == VK_RETURN.0 && alt) => {
                self.toggle_info(hwnd);
                true
            }
            x if x == b'F' as u16 => {
                self.toggle_filmstrip(hwnd);
                true
            }
            x if x == b'0' as u16 || x == VK_NUMPAD0.0 => {
                self.zoom_fit(hwnd);
                true
            }
            x if x == b'1' as u16 || x == VK_NUMPAD1.0 => {
                self.zoom_100(hwnd);
                true
            }
            x if x == VK_OEM_PLUS.0 || x == VK_ADD.0 => {
                self.zoom_step(hwnd, true);
                true
            }
            x if x == VK_OEM_MINUS.0 || x == VK_SUBTRACT.0 => {
                self.zoom_step(hwnd, false);
                true
            }
            _ => false,
        }
    }

    fn on_wheel(&mut self, hwnd: HWND, delta: i32, _ctrl: bool, _shift: bool) {
        // The crop rectangle works on the fitted image, so zoom stays fixed while cropping.
        if delta == 0 || self.edit == EditMode::Crop {
            return;
        }
        if let Some(img) = &self.current_image {
            let factor = if delta > 0 { 1.15 } else { 1.0 / 1.15 };
            let (ax, ay, canvas) = self.zoom_anchor();
            self.viewport
                .borrow_mut()
                .zoom_at(factor, ax, ay, canvas, img.width, img.height);
            app::invalidate(hwnd);
        }
    }

    fn on_copy_data(&mut self, hwnd: HWND, payload: &str) -> bool {
        self.last_payload = payload.to_string();
        if !payload.is_empty() {
            let path = PathBuf::from(payload);
            if path.exists() {
                self.open_target(&path, Some(hwnd));
            }
        }
        true
    }

    fn on_close(&mut self, hwnd: HWND, placement: Option<WindowRect>) {
        self.stop_gif_timer(hwnd);
        // SAFETY: stops our nav-arrow leave poll timer on window close.
        unsafe {
            let _ = KillTimer(Some(hwnd), NAV_POLL_TIMER_ID);
        }
        if self.slideshow {
            // SAFETY: stops our slideshow timer on window close.
            unsafe {
                let _ = KillTimer(Some(hwnd), SLIDESHOW_TIMER_ID);
            }
            self.slideshow = false;
        }
        if let Some(saver) = &self.saver {
            saver.flush_save(self.snapshot_settings(placement));
        }
    }

    fn on_user_message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PREFETCH_READY => {
                self.drain_prefetch(hwnd);
                Some(LRESULT(0))
            }
            WM_TIMER => match wp.0 {
                GIF_TIMER_ID => {
                    self.advance_gif_frame(hwnd);
                    Some(LRESULT(0))
                }
                SLIDESHOW_TIMER_ID => {
                    self.navigate_next(hwnd);
                    Some(LRESULT(0))
                }
                NAV_POLL_TIMER_ID => {
                    let mut pt = POINT::default();
                    let mut rc = RECT::default();
                    // SAFETY: queries pointer position and our own window client rect.
                    let outside = unsafe {
                        GetCursorPos(&mut pt).is_ok()
                            && ScreenToClient(hwnd, &mut pt).as_bool()
                            && GetClientRect(hwnd, &mut rc).is_ok()
                            && (pt.x < rc.left
                                || pt.x >= rc.right
                                || pt.y < rc.top
                                || pt.y >= rc.bottom)
                    };
                    if outside {
                        self.cursor_pt.set((-1, -1));
                        let old = self.prev_arrow_vis.replace((false, false));
                        let layout = self.layout.borrow();
                        if old.0
                            && let Some(r) = layout.nav_prev
                        {
                            app::invalidate_rect(hwnd, r);
                        }
                        if old.1
                            && let Some(r) = layout.nav_next
                        {
                            app::invalidate_rect(hwnd, r);
                        }
                        // SAFETY: stops our own timer once the pointer has left.
                        unsafe {
                            let _ = KillTimer(Some(hwnd), NAV_POLL_TIMER_ID);
                        }
                    }
                    Some(LRESULT(0))
                }
                _ => None,
            },
            WM_LBUTTONUP => {
                if self.drag.take().is_some() {
                    // SAFETY: balances SetCapture called when dragging started.
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
                Some(LRESULT(0))
            }
            WM_SETCURSOR => {
                let (x, y) = self.cursor_pt.get();
                let handle = match self.drag.get() {
                    Some(DragMode::Crop { handle, .. }) => Some(handle),
                    _ => self
                        .crop_screen_rect()
                        .and_then(|sel| hit_handle(sel, x, y, CROP_HIT_TOL)),
                }?;
                if (lp.0 & 0xffff) as u32 != HTCLIENT {
                    return None;
                }
                let id = match handle {
                    CropHandle::Move => IDC_SIZEALL,
                    CropHandle::Left | CropHandle::Right => IDC_SIZEWE,
                    CropHandle::Top | CropHandle::Bottom => IDC_SIZENS,
                    CropHandle::TopLeft | CropHandle::BottomRight => IDC_SIZENWSE,
                    CropHandle::TopRight | CropHandle::BottomLeft => IDC_SIZENESW,
                };
                // SAFETY: loads a shared system cursor and sets it for this message only.
                unsafe {
                    if let Ok(cursor) = LoadCursorW(None, id) {
                        SetCursor(Some(cursor));
                    }
                }
                Some(LRESULT(1))
            }
            WM_CAPTURECHANGED => {
                self.drag.set(None);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

fn build_config(placement: Option<WindowRect>, visible: bool, size: (i32, i32)) -> WindowConfig {
    let mut cfg = WindowConfig::new(CLASS_NAME, "Reforge Photos", size.0, size.1);
    cfg.placement = placement;
    cfg.visible = visible;
    cfg.single_instance_magic = Some(SINGLE_MAGIC);
    cfg.uia_provider = Some(&UIA_PROVIDER);
    cfg.custom_titlebar_h = Some(PhotosTheme::TOP_BAR_H);
    cfg
}

fn save_canvas_png(pixels: &[u32], w: i32, h: i32, path: &Path) -> R<()> {
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for &p in pixels {
        rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let file = BufWriter::new(File::create(path)?);
    let mut enc = png::Encoder::new(file, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&rgb)?;
    Ok(())
}

/// Write a tiny valid 2-frame animated GIF89a (4x4, frame 0 red, frame 1 blue, 80 ms delay each)
/// for deterministic animated GIF decode testing without external fixtures.
fn write_test_animated_gif(path: &Path) -> R<()> {
    let mut b = Vec::new();
    // Header + Logical Screen Descriptor (4x4, GCT with 2 colors).
    b.extend_from_slice(b"GIF89a");
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&[0x80, 0x00, 0x00]); // GCT flag=1, size=2
    // GCT: color 0 = red, color 1 = blue.
    b.extend_from_slice(&[255, 0, 0, 0, 0, 255]);
    // Netscape 2.0 Application Extension (loop forever).
    b.extend_from_slice(&[0x21, 0xff, 0x0b]);
    b.extend_from_slice(b"NETSCAPE2.0");
    b.extend_from_slice(&[0x03, 0x01, 0x00, 0x00, 0x00]);

    for color_idx in [0u8, 1u8] {
        // Graphic Control Extension (delay = 8 centiseconds = 80 ms).
        b.extend_from_slice(&[0x21, 0xf9, 0x04, 0x04, 0x08, 0x00, 0x00, 0x00]);
        // Image Descriptor (0,0, 4x4).
        b.push(0x2c);
        b.extend_from_slice(&0u16.to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.push(0x00);
        // Uncompressed LZW stream (min code size = 2: clear=4, end=5, 16 pixels of `color_idx`).
        b.push(0x02);
        // Pack 3-bit codes LSB-first: [clear, 16x color_idx, end] = 18 codes = 54 bits = 7 bytes.
        let mut bitbuf = 0u64;
        let mut bitpos = 0u32;
        let mut codes = vec![4u8];
        codes.resize(17, color_idx);
        codes.push(5u8);
        let mut lzw = Vec::new();
        for c in codes {
            bitbuf |= (c as u64) << bitpos;
            bitpos += 3;
            while bitpos >= 8 {
                lzw.push((bitbuf & 0xff) as u8);
                bitbuf >>= 8;
                bitpos -= 8;
            }
        }
        if bitpos > 0 {
            lzw.push((bitbuf & 0xff) as u8);
        }
        b.push(lzw.len() as u8);
        b.extend_from_slice(&lzw);
        b.push(0x00);
    }
    b.push(0x3b);
    std::fs::write(path, b)?;
    Ok(())
}

fn generate_test_pngs(scratch: &Path) -> R<(PathBuf, PathBuf, PathBuf)> {
    std::fs::create_dir_all(scratch)?;
    let p1 = scratch.join("01-landscape.png");
    let p2 = scratch.join("02-alpha.png");
    let p3 = scratch.join("03-medium.png");

    // 1. 2560x1440 rich RGB landscape PNG.
    {
        let (w, h) = (2560u32, 1440u32);
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            let yf = y as f32 / h as f32;
            for x in 0..w {
                let xf = x as f32 / w as f32;
                let ridge = 0.58 + 0.14 * (xf * 7.0).sin() + 0.06 * (xf * 19.0 + 1.2).cos();
                let (r, g, b) = if yf < ridge {
                    let t = (yf / ridge).clamp(0.0, 1.0);
                    let r = 24.0 + 215.0 * t * t;
                    let g = 46.0 + 125.0 * t;
                    let b = 104.0 + 95.0 * (1.0 - t * 0.5);
                    (r as u8, g as u8, b as u8)
                } else {
                    let t = ((yf - ridge) / (1.0 - ridge)).clamp(0.0, 1.0);
                    let wave = ((xf * 40.0 + yf * 24.0).sin() * 8.0) as i32;
                    let r = (22.0 + 18.0 * (1.0 - t)) as i32 + wave;
                    let g = (38.0 + 30.0 * (1.0 - t)) as i32 + wave;
                    let b = (56.0 + 34.0 * (1.0 - t)) as i32 + wave;
                    (
                        r.clamp(0, 255) as u8,
                        g.clamp(0, 255) as u8,
                        b.clamp(0, 255) as u8,
                    )
                };
                let dx = xf - 0.72;
                let dy = yf - 0.32;
                let dist = (dx * dx * 2.5 + dy * dy).sqrt();
                let glow = ((0.22 - dist).max(0.0) / 0.22).powi(2);
                rgb.push((r as f32 + glow * 160.0).min(255.0) as u8);
                rgb.push((g as f32 + glow * 130.0).min(255.0) as u8);
                rgb.push((b as f32 + glow * 85.0).min(255.0) as u8);
            }
        }
        let file = BufWriter::new(File::create(&p1)?);
        let mut enc = png::Encoder::new(file, w, h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&rgb)?;
    }

    // 2. 400x300 RGBA transparent PNG.
    {
        let (w, h) = (400u32, 300u32);
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        let (cx, cy) = (200.0f32, 150.0f32);
        for y in 0..h {
            for x in 0..w {
                let dx = x as f32 - cx;
                let dy = y as f32 - cy;
                let d = (dx * dx + dy * dy).sqrt();
                if d < 92.0 {
                    let a = if d > 76.0 { 220 } else { 180 };
                    rgba.extend_from_slice(&[76, 194, 255, a]);
                } else {
                    rgba.extend_from_slice(&[0, 0, 0, 0]);
                }
            }
        }
        let file = BufWriter::new(File::create(&p2)?);
        let mut enc = png::Encoder::new(file, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&rgba)?;
    }

    // 3. 640x480 RGB medium PNG.
    {
        let (w, h) = (640u32, 480u32);
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                let tile = ((x / 32) ^ (y / 32)) & 1;
                let r = if tile == 0 { 42 } else { 220 };
                let g = ((y * 255) / h) as u8;
                let b = ((x * 255) / w) as u8;
                rgb.extend_from_slice(&[r, g, b]);
            }
        }
        let file = BufWriter::new(File::create(&p3)?);
        let mut enc = png::Encoder::new(file, w, h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&rgb)?;
    }

    Ok((p1, p2, p3))
}

/// An 8x8 JPEG with camera, exposure, aperture, ISO, focal length and capture date EXIF tags.
const EXIF_JPEG: &[u8] = &[
    0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01,
    0x00, 0x01, 0x00, 0x00, 0xff, 0xe1, 0x00, 0xba, 0x45, 0x78, 0x69, 0x66, 0x00, 0x00, 0x4d, 0x4d,
    0x00, 0x2a, 0x00, 0x00, 0x00, 0x08, 0x00, 0x03, 0x01, 0x0f, 0x00, 0x02, 0x00, 0x00, 0x00, 0x08,
    0x00, 0x00, 0x00, 0x32, 0x01, 0x10, 0x00, 0x02, 0x00, 0x00, 0x00, 0x0a, 0x00, 0x00, 0x00, 0x3a,
    0x87, 0x69, 0x00, 0x04, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x44, 0x00, 0x00, 0x00, 0x00,
    0x52, 0x65, 0x66, 0x6f, 0x72, 0x67, 0x65, 0x00, 0x54, 0x65, 0x73, 0x74, 0x43, 0x61, 0x6d, 0x20,
    0x31, 0x00, 0x00, 0x05, 0x82, 0x9a, 0x00, 0x05, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x86,
    0x82, 0x9d, 0x00, 0x05, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x8e, 0x88, 0x27, 0x00, 0x03,
    0x00, 0x00, 0x00, 0x01, 0x00, 0xc8, 0x00, 0x00, 0x90, 0x03, 0x00, 0x02, 0x00, 0x00, 0x00, 0x14,
    0x00, 0x00, 0x00, 0x96, 0x92, 0x0a, 0x00, 0x05, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0xaa,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x7d, 0x00, 0x00, 0x00, 0x0e,
    0x00, 0x00, 0x00, 0x05, 0x32, 0x30, 0x32, 0x36, 0x3a, 0x30, 0x35, 0x3a, 0x31, 0x37, 0x20, 0x31,
    0x34, 0x3a, 0x33, 0x30, 0x3a, 0x30, 0x30, 0x00, 0x00, 0x00, 0x00, 0x23, 0x00, 0x00, 0x00, 0x01,
    0xff, 0xdb, 0x00, 0x43, 0x00, 0x0a, 0x07, 0x07, 0x08, 0x07, 0x06, 0x0a, 0x08, 0x08, 0x08, 0x0b,
    0x0a, 0x0a, 0x0b, 0x0e, 0x18, 0x10, 0x0e, 0x0d, 0x0d, 0x0e, 0x1d, 0x15, 0x16, 0x11, 0x18, 0x23,
    0x1f, 0x25, 0x24, 0x22, 0x1f, 0x22, 0x21, 0x26, 0x2b, 0x37, 0x2f, 0x26, 0x29, 0x34, 0x29, 0x21,
    0x22, 0x30, 0x41, 0x31, 0x34, 0x39, 0x3b, 0x3e, 0x3e, 0x3e, 0x25, 0x2e, 0x44, 0x49, 0x43, 0x3c,
    0x48, 0x37, 0x3d, 0x3e, 0x3b, 0xff, 0xdb, 0x00, 0x43, 0x01, 0x0a, 0x0b, 0x0b, 0x0e, 0x0d, 0x0e,
    0x1c, 0x10, 0x10, 0x1c, 0x3b, 0x28, 0x22, 0x28, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b,
    0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b,
    0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b,
    0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0x3b, 0xff, 0xc0, 0x00, 0x11, 0x08, 0x00,
    0x08, 0x00, 0x08, 0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01, 0xff, 0xc4, 0x00,
    0x1f, 0x00, 0x00, 0x01, 0x05, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0xff, 0xc4,
    0x00, 0xb5, 0x10, 0x00, 0x02, 0x01, 0x03, 0x03, 0x02, 0x04, 0x03, 0x05, 0x05, 0x04, 0x04, 0x00,
    0x00, 0x01, 0x7d, 0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13,
    0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15,
    0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25,
    0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46,
    0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66,
    0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86,
    0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4,
    0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2,
    0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9,
    0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5,
    0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xff, 0xc4, 0x00, 0x1f, 0x01, 0x00, 0x03, 0x01, 0x01, 0x01, 0x01,
    0x01, 0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05,
    0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0xff, 0xc4, 0x00, 0xb5, 0x11, 0x00, 0x02, 0x01, 0x02, 0x04,
    0x04, 0x03, 0x04, 0x07, 0x05, 0x04, 0x04, 0x00, 0x01, 0x02, 0x77, 0x00, 0x01, 0x02, 0x03, 0x11,
    0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13, 0x22, 0x32, 0x81, 0x08,
    0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0, 0x15, 0x62, 0x72, 0xd1, 0x0a,
    0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x35,
    0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55,
    0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75,
    0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93,
    0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa,
    0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8,
    0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6,
    0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xff, 0xda, 0x00,
    0x0c, 0x03, 0x01, 0x00, 0x02, 0x11, 0x03, 0x11, 0x00, 0x3f, 0x00, 0x28, 0xa2, 0x8a, 0xd8, 0xc8,
    0xff, 0xd9,
];

fn require(cond: bool, what: &str) -> R<()> {
    if cond { Ok(()) } else { Err(what.into()) }
}

fn pack_pt(x: i32, y: i32) -> LPARAM {
    LPARAM((((y as u16) as isize) << 16) | ((x as u16) as isize))
}

/// Press on `from`, move to `to` and release, through our own hidden window's message loop.
fn drag_mouse(hwnd: HWND, from: (i32, i32), to: (i32, i32)) {
    // SAFETY: posts synthetic pointer messages only to our own hidden window.
    unsafe {
        SendMessageW(
            hwnd,
            WM_LBUTTONDOWN,
            Some(WPARAM(1)),
            Some(pack_pt(from.0, from.1)),
        );
        SendMessageW(
            hwnd,
            WM_MOUSEMOVE,
            Some(WPARAM(1)),
            Some(pack_pt(to.0, to.1)),
        );
        SendMessageW(
            hwnd,
            WM_LBUTTONUP,
            Some(WPARAM(0)),
            Some(pack_pt(to.0, to.1)),
        );
    }
}

/// Click the center of `target` through the window messages.
fn click_target(win: &AppWindow<PhotosHandler>, target: HitTarget) -> R<()> {
    let r = win
        .with_handler(|h| h.layout.borrow().rect_of(target))
        .ok_or_else(|| format!("{target:?} is not on screen"))?;
    let c = ((r.0 + r.2) / 2, (r.1 + r.3) / 2);
    drag_mouse(win.hwnd(), c, c);
    Ok(())
}

fn pump_for(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        app::pump_messages();
        thread::sleep(Duration::from_millis(5));
    }
}

fn send_via_child(payload: &str) -> R<(Option<i32>, Duration)> {
    let exe = std::env::current_exe()?;
    let mut child = Command::new(exe)
        .args(["--send", payload])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    loop {
        app::pump_messages();
        if let Some(status) = child.try_wait()? {
            return Ok((status.code(), start.elapsed()));
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            return Err("single-instance child did not exit within 10 s".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn selftest(scratch: &Path) -> R<()> {
    let (p1, p2, _p3) = generate_test_pngs(scratch)?;
    let gif_path = scratch.join("04-anim.gif");
    write_test_animated_gif(&gif_path)?;
    let settings_path = scratch.join("photos.json");

    let initial = PhotosSettings::default();
    let saver = AsyncSaver::<PhotosSettings>::start_json("photos-save", settings_path.clone());
    let win = AppWindow::create(
        build_config(None, false, (DEFAULT_W, DEFAULT_H)),
        PhotosHandler::new(Some(&p1), &initial, Some(saver), (DEFAULT_W, DEFAULT_H)),
    )?;
    let hwnd = win.hwnd();

    // 1. Paint & decode of 2560x1440 PNG, exact stock bar colors and seamless canvas.
    let (w, h, pixels) = win.paint_and_snapshot();
    let px = |buf: &[u32], x: i32, y: i32| buf[(y * w + x) as usize] & 0x00ff_ffff;
    require(
        w == DEFAULT_W && h == DEFAULT_H,
        "client rect should be 1280x800",
    )?;
    require(
        px(&pixels, 2, 2) == PhotosTheme::CHROME_BG,
        "top bar should be #202020",
    )?;
    require(
        px(&pixels, 500, PhotosTheme::TOP_BAR_H - 1) == PhotosTheme::CHROME_BG,
        "top bar should have no harsh bottom divider",
    )?;
    require(
        px(&pixels, 2, h - 2) == PhotosTheme::BOTTOM_BAR_BG,
        "bottom bar should be #272727",
    )?;
    let center_px = px(
        &pixels,
        w / 2,
        (PhotosTheme::TOP_BAR_H + h - PhotosTheme::BOTTOM_BAR_H) / 2,
    );
    require(
        center_px != PhotosTheme::CANVAS_BG && center_px != PhotosTheme::BOTTOM_BAR_BG,
        "decoded 2560x1440 image should paint non-blank pixels",
    )?;
    let decode_ms = win.with_handler(|h| h.last_decode_ms);
    println!(
        "PASS 1/18 paint & decode ({w}x{h}, 2560x1440 PNG in {decode_ms:.2} ms, center #{center_px:06x})"
    );

    // 2. Exact 67% fit zoom at stock 1906x1052 + zoom slider drag.
    {
        let layout_stock = Layout::compute(1906, 1052, false, false, EditMode::Off, false, 2, 0);
        let pct = Viewport::default().zoom_percent(2560, 1440, layout_stock.canvas_rect);
        require(
            pct == 67,
            &format!("expected 67% fit zoom at 1906x1052, got {pct}%"),
        )?;
        let (show_l, show_r) = layout_stock.nav_arrows_visible(953, 520);
        require(
            !show_l && !show_r,
            "floating nav arrows should be hidden when cursor is unhovered/centered",
        )?;
    }
    win.with_handler(|h| -> R<()> {
        let track = h
            .layout
            .borrow()
            .zoom_slider_track
            .ok_or("missing zoom slider track")?;
        h.apply_zoom_slider_x(hwnd, track.2);
        let pct_max = h
            .viewport
            .borrow()
            .zoom_percent(2560, 1440, h.layout.borrow().canvas_rect);
        require(
            pct_max >= 790,
            &format!("zoom slider right edge should reach ~800%, got {pct_max}%"),
        )?;
        h.apply_zoom_slider_x(hwnd, track.0);
        require(
            matches!(h.viewport.borrow().zoom, ZoomMode::Fit),
            "zoom slider left edge should reset to Fit",
        )?;
        Ok(())
    })?;
    println!(
        "PASS 2/18 67% fit zoom at 1906x1052, zoom slider drag (Fit..800%), hidden nav arrows"
    );

    // 3. Zoom, pan clamping, rotate CW/CCW, flip H.
    win.with_handler(|h| -> R<()> {
        let img = h.current_image.clone().ok_or("missing image")?;
        let canvas = h.layout.borrow().canvas_rect;
        let cw = canvas.2 - canvas.0;
        let ch = canvas.3 - canvas.1;
        h.viewport
            .borrow_mut()
            .set_zoom_at(2.0, 640.0, 400.0, canvas, img.width, img.height);
        require(
            (h.viewport
                .borrow()
                .effective_scale(img.width, img.height, cw, ch)
                - 2.0)
                .abs()
                < 1e-6,
            "zoom should reach 200%",
        )?;
        h.viewport
            .borrow_mut()
            .pan_by(99999.0, -99999.0, canvas, img.width, img.height);
        let max_px = ((img.width as f64 * 2.0 - cw as f64) * 0.5).max(0.0);
        require(
            (h.viewport.borrow().pan_x - max_px).abs() < 1e-3,
            "pan X should clamp to image edge",
        )?;
        h.zoom_100(hwnd);
        require(
            h.viewport
                .borrow()
                .zoom_percent(img.width, img.height, canvas)
                == 100,
            "zoom 100%",
        )?;
        h.zoom_fit(hwnd);
        require(
            matches!(h.viewport.borrow().zoom, ZoomMode::Fit),
            "zoom Fit",
        )?;

        h.rotate_cw(hwnd);
        let r1 = h.current_image.as_ref().unwrap();
        require(
            r1.width == 1440 && r1.height == 2560,
            "rotate CW should swap to 1440x2560",
        )?;
        h.rotate_ccw(hwnd);
        let r2 = h.current_image.as_ref().unwrap();
        require(
            r2.width == 2560 && r2.height == 1440,
            "rotate CCW should restore 2560x1440",
        )?;
        let before_flip = r2.bgra[0];
        let before_right = r2.bgra[2559];
        h.flip_horizontal(hwnd);
        let r3 = h.current_image.as_ref().unwrap();
        require(
            r3.bgra[0] == before_right && r3.bgra[2559] == before_flip,
            "flip horizontal should mirror row pixels",
        )?;
        Ok(())
    })?;
    println!(
        "PASS 3/18 zoom, pan clamping, rotate CW/CCW (2560x1440 <-> 1440x2560), flip horizontal"
    );

    // 4. Bearbeiten bar: brightness/contrast, Kopie speichern, Zurücksetzen.
    let original_file = std::fs::read(&p1)?;
    let original_px = win.with_handler(|h| h.original_image.as_ref().map(|i| i.bgra.clone()));
    let original_px = original_px.ok_or("missing image")?;
    // Undo the rotations and flip of step 3.
    win.with_handler(|h| h.reset_edits(hwnd));
    let original_px = {
        let fresh = win.with_handler(|h| h.original_image.clone());
        let fresh = fresh.ok_or("reset lost the image")?;
        require(
            fresh.bgra != original_px,
            "reset should undo the flip of step 3",
        )?;
        fresh.bgra.clone()
    };
    click_target(&win, HitTarget::Edit)?;
    win.with_handler(|h| -> R<()> {
        require(
            h.edit == EditMode::Adjust && h.layout.borrow().edit_bar.is_some(),
            "Bearbeiten should open the edit bar",
        )?;
        require(!h.is_modified(), "fresh image should not count as modified")?;
        let track = h
            .layout
            .borrow()
            .edit_brightness_track
            .ok_or("missing brightness track")?;
        h.apply_brightness_slider_x(hwnd, track.2);
        require(h.edit_brightness == 100, "slider end should be +100")?;
        h.edit_brightness = 40;
        h.edit_contrast = 20;
        h.apply_adjustments(hwnd);
        require(
            h.current_image.as_ref().map(|i| i.bgra[0]) != Some(original_px[0]),
            "adjustment should modify pixels",
        )?;
        let copy = h
            .save_edit_copy(hwnd)
            .ok_or("Kopie speichern should write a PNG")?;
        require(
            copy.file_name()
                .is_some_and(|n| n == "01-landscape_bearbeitet.png"),
            &format!("unexpected copy name {}", copy.display()),
        )?;
        let again = h.save_edit_copy(hwnd).ok_or("second copy failed")?;
        require(
            again
                .file_name()
                .is_some_and(|n| n == "01-landscape_bearbeitet (2).png"),
            "second copy must not overwrite the first",
        )?;
        h.reset_edits(hwnd);
        require(
            h.edit_brightness == 0
                && h.current_image.as_ref().map(|i| i.bgra[0]) == Some(original_px[0]),
            "Zurücksetzen should restore the original pixel",
        )?;
        Ok(())
    })?;
    require(
        std::fs::read(&p1)? == original_file,
        "Kopie speichern must not touch the original file",
    )?;
    println!(
        "PASS 4/18 Bearbeiten bar, brightness/contrast, copy naming, Zurücksetzen, original kept"
    );

    // 5. Crop mode: overlay rectangle and handle drags through real mouse messages.
    click_target(&win, HitTarget::EditCrop)?;
    let (sel, scale) = win.with_handler(|h| -> R<(DirtyRect, f64)> {
        require(
            h.edit == EditMode::Crop,
            "Zuschneiden should enter crop mode",
        )?;
        let sel = h.crop_screen_rect().ok_or("no crop rectangle")?;
        require(
            h.crop_rect.is_full(2560, 1440),
            "free crop should start with the whole image",
        )?;
        let cr = h.layout.borrow().canvas_rect;
        let scale = h
            .viewport
            .borrow()
            .effective_scale(2560, 1440, cr.2 - cr.0, cr.3 - cr.1);
        Ok((sel, scale))
    })?;
    drag_mouse(hwnd, (sel.2, sel.3), (sel.2 - 200, sel.3 - 100));
    let after_br = win.with_handler(|h| h.crop_rect);
    let want = (
        2560 - (200.0 / scale).round() as i32,
        1440 - (100.0 / scale).round() as i32,
    );
    require(
        (after_br.x, after_br.y) == (0, 0) && (after_br.w, after_br.h) == want,
        &format!("bottom right drag gave {after_br:?}, expected size {want:?}"),
    )?;
    let sel = win
        .with_handler(|h| h.crop_screen_rect())
        .ok_or("no crop rectangle")?;
    drag_mouse(hwnd, (sel.0, sel.1), (sel.0 + 50, sel.1 + 40));
    let after_tl = win.with_handler(|h| h.crop_rect);
    require(
        after_tl.x > 0 && after_tl.y > 0 && after_tl.x + after_tl.w == after_br.w,
        &format!("top left drag should keep the right edge: {after_tl:?}"),
    )?;
    let sel = win
        .with_handler(|h| h.crop_screen_rect())
        .ok_or("no crop rectangle")?;
    let mid = ((sel.0 + sel.2) / 2, (sel.1 + sel.3) / 2);
    drag_mouse(hwnd, mid, (mid.0 + 3000, mid.1 + 3000));
    let moved = win.with_handler(|h| h.crop_rect);
    require(
        (moved.w, moved.h) == (after_tl.w, after_tl.h)
            && (moved.x + moved.w, moved.y + moved.h) == (2560, 1440),
        &format!("move should clamp to the image corner: {moved:?}"),
    )?;
    println!("PASS 5/18 crop rectangle: corner drags and move/clamp (scale {scale:.4}, {moved:?})");

    // 6. Aspect presets and overlay pixels.
    click_target(&win, HitTarget::CropAspect(AspectPreset::Classic))?;
    let classic = win.with_handler(|h| h.crop_rect);
    require(
        (classic.w, classic.h) == (1920, 1440),
        &format!("4:3 preset gave {classic:?}"),
    )?;
    click_target(&win, HitTarget::CropAspect(AspectPreset::Wide))?;
    require(
        win.with_handler(|h| h.crop_rect.is_full(2560, 1440)),
        "16:9 of a 2560x1440 image is the whole image",
    )?;
    click_target(&win, HitTarget::CropAspect(AspectPreset::Square))?;
    let square = win.with_handler(|h| h.crop_rect);
    require(
        (square.x, square.y, square.w, square.h) == (560, 0, 1440, 1440),
        &format!("1:1 preset gave {square:?}"),
    )?;
    let sel = win
        .with_handler(|h| h.crop_screen_rect())
        .ok_or("no crop rectangle")?;
    drag_mouse(hwnd, (sel.2, sel.3), (sel.2 - 120, sel.3 - 30));
    let square = win.with_handler(|h| h.crop_rect);
    require(
        square.w == square.h && square.w < 1440,
        &format!("locked 1:1 drag gave {square:?}"),
    )?;
    let sel = win
        .with_handler(|h| h.crop_screen_rect())
        .ok_or("no crop rectangle")?;
    let (sw, _, shot) = win.paint_and_snapshot();
    let at = |x: i32, y: i32| shot[(y * sw + x) as usize] & 0x00ff_ffff;
    let grid_x = sel.0 + (sel.2 - sel.0) / 3;
    let third = sel.1 + (sel.3 - sel.1) / 2 + 37;
    require(
        at(sel.0 - 1, sel.1 - 1) == 0xffffff,
        "corner bracket should be white",
    )?;
    let grid = at(grid_x, third);
    let beside = at(grid_x + 6, third);
    require(grid != beside, "rule of thirds line should be drawn")?;
    let dimmed = at(sel.0 - 20, third);
    require(
        (dimmed >> 16) < 0x66 && ((dimmed >> 8) & 0xff) < 0x66 && (dimmed & 0xff) < 0x66,
        &format!("outside of the selection should be dimmed, got #{dimmed:06x}"),
    )?;
    println!(
        "PASS 6/18 presets 4:3, 16:9, 1:1 (locked drag {}x{}), white frame, thirds grid, dim mask #{dimmed:06x}",
        square.w, square.h
    );

    // 7. Anwenden crops the in-memory image only.
    let expected_first = original_px[(square.y * 2560 + square.x) as usize];
    click_target(&win, HitTarget::CropApply)?;
    win.with_handler(|h| -> R<()> {
        let img = h.current_image.clone().ok_or("missing image")?;
        require(h.edit == EditMode::Adjust, "apply should leave crop mode")?;
        require(
            (img.width as i32, img.height as i32) == (square.w, square.h),
            &format!("cropped size {}x{}", img.width, img.height),
        )?;
        require(img.bgra[0] == expected_first, "cropped top left pixel")?;
        require(h.is_modified(), "a crop counts as a modification")?;
        let cached = h.cache.get(&p1).ok_or("original not cached")?;
        require(
            (cached.width, cached.height) == (2560, 1440),
            "the decode cache must keep the original",
        )
    })?;
    require(
        std::fs::read(&p1)? == original_file,
        "Anwenden must not touch the file",
    )?;
    println!(
        "PASS 7/18 Anwenden cropped to {}x{}, file and cache untouched",
        square.w, square.h
    );

    // 8. Kopie speichern writes the cropped pixels to a new file.
    let cropped = win
        .with_handler(|h| h.current_image.clone())
        .ok_or("missing image")?;
    let copy = win
        .with_handler(|h| h.save_edit_copy(hwnd))
        .ok_or("saving the crop failed")?;
    let back = decode_full_image(&copy)?;
    require(
        (back.width, back.height) == (cropped.width, cropped.height) && back.bgra == cropped.bgra,
        "saved copy should decode to exactly the cropped pixels",
    )?;
    require(
        std::fs::read(&p1)? == original_file,
        "saving must not touch the original",
    )?;
    println!(
        "PASS 8/18 Kopie speichern: {} ({}x{}) pixel exact",
        copy.file_name().unwrap_or_default().to_string_lossy(),
        back.width,
        back.height
    );

    // 9. Zurücksetzen restores the whole original; Enter applies, Esc leaves crop first.
    click_target(&win, HitTarget::EditReset)?;
    win.with_handler(|h| -> R<()> {
        let img = h.current_image.clone().ok_or("missing image")?;
        require(
            img.bgra == original_px && !h.is_modified(),
            "reset should restore all original pixels",
        )?;
        h.on_key(hwnd, b'C' as u16, false, false, false);
        require(h.edit == EditMode::Crop, "C should enter crop mode")?;
        h.set_crop_preset(hwnd, AspectPreset::Classic);
        h.on_key(hwnd, VK_RETURN.0, false, false, false);
        require(
            h.current_image.as_ref().map(|i| (i.width, i.height)) == Some((1920, 1440)),
            "Enter should apply the crop",
        )?;
        h.rotate_cw(hwnd);
        require(
            h.current_image.as_ref().map(|i| (i.width, i.height)) == Some((1440, 1920)),
            "rotate should keep the crop",
        )?;
        h.on_key(hwnd, b'C' as u16, false, false, false);
        h.on_key(hwnd, VK_ESCAPE.0, false, false, false);
        require(
            h.edit == EditMode::Adjust,
            "first Esc should leave crop mode",
        )?;
        h.on_key(hwnd, VK_ESCAPE.0, false, false, false);
        require(
            h.edit == EditMode::Off,
            "second Esc should close Bearbeiten",
        )?;
        h.reset_edits(hwnd);
        h.set_crop_preset(hwnd, AspectPreset::Free);
        Ok(())
    })?;
    println!("PASS 9/18 Zurücksetzen, C / Enter / Esc keys, rotate after crop");

    // 10. Slideshow (F5) and Fullscreen (F11) toggles + Esc exit chain.
    win.with_handler(|h| -> R<()> {
        h.on_key(hwnd, VK_F5.0, false, false, false);
        require(h.slideshow, "F5 should start slideshow")?;
        h.on_key(hwnd, VK_F11.0, false, false, false);
        require(
            h.fullscreen && h.layout.borrow().top_bar.is_none(),
            "F11 should enter fullscreen and hide chrome",
        )?;
        h.on_key(hwnd, VK_ESCAPE.0, false, false, false);
        require(!h.fullscreen, "first Esc should exit fullscreen")?;
        h.on_key(hwnd, VK_ESCAPE.0, false, false, false);
        require(!h.slideshow, "second Esc should stop slideshow")?;
        Ok(())
    })?;
    win.with_handler(|h| h.toggle_slideshow(hwnd));
    let before = win.with_handler(|h| h.gallery.index);
    // SAFETY: delivers our own slideshow timer tick to our own hidden window.
    unsafe {
        SendMessageW(
            hwnd,
            WM_TIMER,
            Some(WPARAM(SLIDESHOW_TIMER_ID)),
            Some(LPARAM(0)),
        );
    }
    require(
        win.with_handler(|h| h.gallery.index) != before,
        "slideshow tick should advance",
    )?;
    win.with_handler(|h| {
        h.toggle_slideshow(hwnd);
        h.open_target(&p1, Some(hwnd));
    });
    println!(
        "PASS 10/18 slideshow (F5, timer advance) and fullscreen (F11) toggles + Esc exit order"
    );

    // 11. Animated GIF multi-frame decode, playback and pause.
    let frames =
        decode_gif_frames(&gif_path)?.ok_or("animated test GIF should decode multiple frames")?;
    require(
        frames.len() == 2 && frames[0].delay_ms == 80,
        &format!(
            "expected 2 frames @ 80 ms, got {} frames @ {} ms",
            frames.len(),
            frames[0].delay_ms
        ),
    )?;
    require(
        frames[0].image.bgra[0] != frames[1].image.bgra[0],
        "GIF frames 0 and 1 should differ in color",
    )?;
    win.with_handler(|h| h.open_target(&gif_path, Some(hwnd)));
    let mut seen = [false; 2];
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && !(seen[0] && seen[1]) {
        app::pump_messages();
        let idx = win.with_handler(|h| h.gif_index);
        if let Some(slot) = seen.get_mut(idx) {
            *slot = true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    require(seen == [true, true], "GIF playback should show both frames")?;
    win.with_handler(|h| h.toggle_edit(hwnd));
    let frozen = win.with_handler(|h| h.gif_index);
    pump_for(260);
    require(
        win.with_handler(|h| h.gif_index) == frozen,
        "GIF should pause while editing",
    )?;
    win.with_handler(|h| h.toggle_edit(hwnd));
    pump_for(130);
    require(
        win.with_handler(|h| h.gif_index) != frozen,
        "GIF should resume after editing",
    )?;
    println!(
        "PASS 11/18 animated GIF: decode ({} frames, {} ms), playback, pause in Bearbeiten, resume",
        frames.len(),
        frames[0].delay_ms
    );

    // 12. EXIF through WIC into the Info pane rows.
    let exif_path = scratch.join("05-exif.jpg");
    std::fs::write(&exif_path, EXIF_JPEG)?;
    let rows = read_exif_metadata(&exif_path).rows_de();
    let shown: Vec<String> = rows.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let has = |k: &str, v: &str| rows.iter().any(|(rk, rv)| *rk == k && rv.contains(v));
    require(
        rows.len() == 6
            && has("Kamera", "TestCam")
            && has("Aufnahme", "17.05.2026")
            && has("ISO", "200")
            && has("Belichtung", "1/125")
            && has("Blende", "2,8")
            && has("Brennweite", "35"),
        &format!("unexpected EXIF rows: {shown:?}"),
    )?;
    println!("PASS 12/18 EXIF: {}", shown.join("; "));

    // 13. Dry run: destructive and shell actions do nothing in diagnostic mode.
    win.with_handler(|h| {
        h.open_target(&p1, Some(hwnd));
        h.delete_current(hwnd);
        h.copy_current_image(hwnd);
        h.set_wallpaper_current();
        h.open_location_current();
        h.open_with_current(hwnd);
        h.on_key(hwnd, b'P' as u16, true, false, false);
        h.on_key(hwnd, VK_DELETE.0, false, false, false);
    });
    click_target(&win, HitTarget::ScanText)?;
    // Remove the copies this run saved, so the folder order below is the fixtures' again.
    for name in ["", " (2)", " (3)"] {
        let copy = scratch.join(format!("01-landscape_bearbeitet{name}.png"));
        if copy.exists() {
            std::fs::remove_file(&copy)?;
        }
    }
    win.with_handler(|h| h.open_target(&p1, Some(hwnd)));
    require(
        reforge_kit::diagnostic::is_diagnostic() && p1.exists(),
        "delete must be a no-op in the selftest",
    )?;
    println!(
        "PASS 13/18 dry_run={} delete/copy/print/wallpaper/shell dialogs skipped",
        reforge_kit::diagnostic::is_diagnostic()
    );

    // 7. Folder navigation + prefetch cache hit + warm switch.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app::pump_messages();
        let ready = win.with_handler(|h| h.cache.contains(&p2));
        if ready || Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    require(
        win.with_handler(|h| h.cache.contains(&p2)),
        "background prefetch should cache adjacent image 02-alpha.png",
    )?;
    let t_sw = Instant::now();
    win.with_handler(|h| h.navigate_next(hwnd));
    let _ = win.paint_and_snapshot();
    let switch_ms = t_sw.elapsed().as_secs_f64() * 1000.0;
    let cur_name = win.with_handler(|h| h.current_meta.file_name.clone());
    require(
        cur_name == "02-alpha.png",
        "next should select 02-alpha.png",
    )?;
    println!("PASS 14/18 prefetch cache hit + warm switch to {cur_name} in {switch_ms:.2} ms");

    // 8. Transparent PNG checkerboard paint + seamless #202020 canvas bg.
    let (_, _, alpha_px) = win.paint_and_snapshot();
    require(
        px(&alpha_px, 16, PhotosTheme::TOP_BAR_H + 16) == PhotosTheme::CANVAS_BG,
        "canvas bg outside image should be #202020",
    )?;
    let canvas_mid = win.with_handler(|h| {
        let cr = h.layout.borrow().canvas_rect;
        let ox = (cr.0 + cr.2) / 2 - 190;
        let oy = (cr.1 + cr.3) / 2 - 140;
        (ox, oy)
    });
    let c0 = px(&alpha_px, canvas_mid.0, canvas_mid.1);
    let c1 = px(&alpha_px, canvas_mid.0 + 8, canvas_mid.1);
    require(
        (c0 == 0x1e1e1e && c1 == 0x282828) || (c0 == 0x282828 && c1 == 0x1e1e1e),
        &format!("transparent corners should draw checkerboard, got #{c0:06x} / #{c1:06x}"),
    )?;
    win.with_handler(|h| h.toggle_checker(hwnd));
    let (_, _, solid_px) = win.paint_and_snapshot();
    require(
        px(&solid_px, canvas_mid.0, canvas_mid.1) == PhotosTheme::CANVAS_BG,
        "disabling checkerboard should composite over #202020",
    )?;
    win.with_handler(|h| h.toggle_checker(hwnd));
    println!(
        "PASS 15/18 transparent PNG alpha checkerboard (#{c0:06x} / #{c1:06x}) and solid toggle"
    );

    // 9. Info pane & Filmstrip toggles.
    win.with_handler(|h| {
        h.toggle_info(hwnd);
        h.toggle_filmstrip(hwnd);
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app::pump_messages();
        if win.with_handler(|h| !h.thumbs.is_empty()) || Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let (_, _, panel_px) = win.paint_and_snapshot();
    let info_sample = px(&panel_px, w - 10, PhotosTheme::TOP_BAR_H + 10);
    let film_sample = px(
        &panel_px,
        10,
        h - PhotosTheme::BOTTOM_BAR_H - PhotosTheme::FILMSTRIP_H / 2,
    );
    require(
        info_sample == PhotosTheme::PANEL_BG,
        "info pane surface should be #1f1f1f",
    )?;
    require(
        film_sample == PhotosTheme::CHROME_BG,
        "filmstrip surface should be #202020",
    )?;
    println!(
        "PASS 16/18 info pane (#{info_sample:06x}) and filmstrip (#{film_sample:06x}) toggles"
    );

    // 10. Hover engine fade + timer stops at idle.
    let rot_r = win.with_handler(|h| h.layout.borrow().rect_of(HitTarget::RotateRight).unwrap());
    let (hx, hy) = ((rot_r.0 + rot_r.2) / 2, (rot_r.1 + rot_r.3) / 2);
    // SAFETY: sends mouse-move and hover-timer messages only to our own hidden window.
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(pack_pt(hx, hy)));
    }
    require(win.hover_timer_active(), "hover timer should start on move")?;
    for _ in 0..8 {
        thread::sleep(Duration::from_millis(16));
        // SAFETY: advances our own hover timer.
        unsafe {
            SendMessageW(hwnd, WM_TIMER, Some(WPARAM(HOVER_TIMER)), Some(LPARAM(0)));
        }
    }
    let alpha = win.hover_alpha(HitTarget::RotateRight);
    require(
        alpha > 0.9,
        &format!("hover alpha should reach >0.9, got {alpha}"),
    )?;
    // SAFETY: sends mouse leave and timer ticks only to our own hidden window.
    unsafe {
        SendMessageW(hwnd, WM_MOUSELEAVE, Some(WPARAM(0)), Some(LPARAM(0)));
    }
    for _ in 0..14 {
        thread::sleep(Duration::from_millis(16));
        // SAFETY: advances our own hover fade-out timer.
        unsafe {
            SendMessageW(hwnd, WM_TIMER, Some(WPARAM(HOVER_TIMER)), Some(LPARAM(0)));
        }
    }
    require(!win.hover_timer_active(), "hover timer must stop when idle")?;
    println!("PASS 17/18 hover engine settled (alpha {alpha:.2}) and stopped timer at idle");

    // 11. Dwell tooltip & dark Fluent menu.
    tooltip::force_for_test(true);
    // SAFETY: triggers tooltip dwell directly on our own hidden window.
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(pack_pt(hx, hy)));
        SendMessageW(hwnd, WM_TIMER, Some(WPARAM(TOOLTIP_TIMER)), Some(LPARAM(0)));
    }
    let tip = win.tooltip_showing();
    tooltip::force_for_test(false);
    let (tip_text, tip_size) = tip.ok_or("tooltip popup did not open")?;
    require(
        tip_size.1 == tooltip::CHROME_TIP_H && tip_text.contains("drehen"),
        &format!("unexpected tooltip: {tip_text:?} {tip_size:?}"),
    )?;
    let spec = win.with_handler(|h| h.build_menu());
    let menu_canvas = flyout_menu::render_offscreen(&spec, None).ok_or("menu failed to render")?;
    let mbg = menu_canvas.pixels()[(2 * menu_canvas.width + 2) as usize] & 0x00ff_ffff;
    require(
        mbg == flyout_menu::BG,
        &format!("menu bg mismatch: #{mbg:06x}"),
    )?;
    println!(
        "     tooltip ({}x{}) + dark Fluent menu ({}x{}, #{mbg:06x})",
        tip_size.0, tip_size.1, menu_canvas.width, menu_canvas.height
    );

    // 12. UI Automation + single-instance handoff + atomic settings persistence.
    // SAFETY: queries UIA root provider on our own hidden window.
    let uia_res = unsafe {
        SendMessageW(
            hwnd,
            WM_GETOBJECT,
            Some(WPARAM(0)),
            Some(LPARAM(uia::UIA_ROOT_OBJECT_ID as isize)),
        )
    };
    let kids = UIA_PROVIDER.children(hwnd, uia::ROOT_ID);
    require(
        uia_res.0 != 0 && kids.len() >= 15,
        &format!(
            "unexpected UIA response: {}, kids={}",
            uia_res.0,
            kids.len()
        ),
    )?;
    let p2_str = p2.to_string_lossy().into_owned();
    let (code, took) = send_via_child(&p2_str)?;
    let received = win.with_handler(|h| h.last_payload.clone());
    require(
        code == Some(0) && received == p2_str,
        &format!("single-instance failed: exit={code:?}, received={received:?}"),
    )?;
    win.with_handler(|h| {
        if let Some(saver) = &h.saver {
            saver.flush_save(h.snapshot_settings(app::window_placement(hwnd)));
        }
    });
    let reloaded: PhotosSettings = settings::load_json_or_default(&settings_path);
    require(
        reloaded.show_info
            && reloaded.show_filmstrip
            && reloaded.checker_bg
            && reloaded.window.is_some(),
        &format!("reloaded settings mismatch: {reloaded:?}"),
    )?;
    println!(
        "     UIA ({} controls) + single-instance ({took:?}) + settings round-trip",
        kids.len()
    );

    // 13. Custom title bar WM_NCHITTEST returns HTCAPTION and HTCLOSE.
    let drag_hit = reforge_win::frame::test_hit(hwnd, 500, 20);
    let close_hit = reforge_win::frame::test_hit(hwnd, w - 20, 16);
    require(
        drag_hit == LRESULT(HTCAPTION as isize) && close_hit == LRESULT(HTCLOSE as isize),
        &format!(
            "custom titlebar hit test mismatch: drag={} (expected {}), close={} (expected {})",
            drag_hit.0, HTCAPTION, close_hit.0, HTCLOSE
        ),
    )?;
    println!(
        "PASS 18/18 tooltip, menu, UIA, single instance, settings, custom title bar hit tests"
    );

    win.destroy();
    Ok(())
}

/// Diagnostic: draw every line of `spec` (`face|px|weight|dx|dy|text`) into its own 160x32 cell
/// (12 cells per row, origin at 8,8 plus the fractional offset), for pixel matching against stock.
/// A face written `gdi:<name>` is drawn with classic GDI ClearType (whole pixels, regular weight).
fn probe_sheet(spec: &Path, out: &Path) -> R<()> {
    const COLS: i32 = 12;
    let text = std::fs::read_to_string(spec)?;
    let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    let (w, h) = (COLS * 160, (lines.len() as i32 + COLS - 1) / COLS * 32);
    let mut canvas = reforge_ui::Canvas::new(w, h)?;
    canvas.fill_rect(0, 0, w, h, PhotosTheme::CHROME_BG);
    let surface = TextSurface {
        premultiplied: PhotosTheme::CHROME_BG,
        alpha: 255,
        backdrop: PhotosTheme::CHROME_BG,
    };
    let mut fonts: HashMap<(String, u32, i32), reforge_ui::ModernText> = HashMap::new();
    for (i, line) in lines.iter().enumerate() {
        let f: Vec<&str> = line.splitn(6, '|').collect();
        require(f.len() == 6, "bad probe line")?;
        let (px, weight): (f32, i32) = (f[1].parse()?, f[2].parse()?);
        let (dx, dy): (f32, f32) = (f[3].parse()?, f[4].parse()?);
        if let Some(face) = f[0].strip_prefix("gdi:") {
            reforge_ui::TextRenderer::new(face, px as i32).draw(
                canvas.hdc(),
                i as i32 % COLS * 160 + 8,
                i as i32 / COLS * 32 + 8,
                f[5],
                0xffffff,
            );
            continue;
        }
        let key = (f[0].to_string(), px.to_bits(), weight);
        if !fonts.contains_key(&key) {
            let font = reforge_ui::ModernText::with_weight(f[0], px, weight)?;
            fonts.insert(key.clone(), font);
        }
        let pos = (
            (i as i32 % COLS * 160 + 8) as f32 + dx,
            (i as i32 / COLS * 32 + 8) as f32 + dy,
        );
        fonts[&key].draw_on_surface(&mut canvas, pos, f[5], 0xffffff, 255, surface)?;
    }
    let pixels = canvas.pixels().to_vec();
    save_canvas_png(&pixels, w, h, out)?;
    println!("wrote {} ({w}x{h}, {} cells)", out.display(), lines.len());
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_preview(
    image_path: &Path,
    out_path: &Path,
    size: (i32, i32),
    show_info: bool,
    show_filmstrip: bool,
    edit: EditMode,
    preset: AspectPreset,
    zoom_pct: Option<u32>,
) -> R<()> {
    let settings = PhotosSettings {
        window: None,
        show_info,
        show_filmstrip,
        checker_bg: true,
    };
    let mut handler = PhotosHandler::new(Some(image_path), &settings, None, size);
    handler.edit = edit;
    handler.crop_preset = preset;
    if let Some(img) = &handler.current_image {
        handler.crop_rect = CropRect::for_preset(preset, img.width, img.height);
        if let Some(pct) = zoom_pct {
            let scale =
                (f64::from(pct) / 100.0).clamp(crate::state::MIN_ZOOM, crate::state::MAX_ZOOM);
            handler.viewport.borrow_mut().zoom = ZoomMode::Custom(scale);
        }
    }
    // Place cursor away from edges so auto-hide nav arrows stay hidden like stock.
    handler.cursor_pt.set((size.0 / 2, size.1 / 2));
    handler.recompute_layout();

    let win = AppWindow::create(build_config(None, false, size), handler)?;
    let hwnd = win.hwnd();
    if show_filmstrip {
        let count = win.with_handler(|h| h.layout.borrow().film_items.len());
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app::pump_messages();
            let got = win.with_handler(|h| h.thumbs.len());
            if got >= count || Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    let _ = hwnd;
    let (w, h, pixels) = win.paint_and_snapshot();
    win.destroy();
    save_canvas_png(&pixels, w, h, out_path)?;
    println!("wrote {} ({w}x{h})", out_path.display());
    Ok(())
}

fn bench_one(img_path: &Path) -> R<()> {
    let t0 = Instant::now();
    app::init_com();
    let initial = PhotosSettings::default();
    let win = AppWindow::create(
        build_config(None, true, (DEFAULT_W, DEFAULT_H)),
        PhotosHandler::new(Some(img_path), &initial, None, (DEFAULT_W, DEFAULT_H)),
    )?;
    let visible_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let decode_ms = win.with_handler(|h| h.last_decode_ms);
    let _ = win.paint_and_snapshot();
    let first_frame_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let next_target = win.with_handler(|h| {
        if h.gallery.len() > 1 {
            Some(h.gallery.items[(h.gallery.index + 1) % h.gallery.len()].clone())
        } else {
            None
        }
    });
    if let Some(nt) = next_target {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app::pump_messages();
            if win.with_handler(|h| h.cache.contains(&nt)) || Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
    let t_sw = Instant::now();
    let hwnd = win.hwnd();
    win.with_handler(|h| h.navigate_next(hwnd));
    let _ = win.paint_and_snapshot();
    let switch_ms = t_sw.elapsed().as_secs_f64() * 1000.0;

    println!(
        "RESULT pid={} decode_ms={decode_ms:.2} visible_ms={visible_ms:.2} first_frame_ms={first_frame_ms:.2} switch_ms={switch_ms:.2}",
        std::process::id()
    );
    let _ = std::io::stdout().flush();

    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    win.destroy();
    Ok(())
}

fn sample_process_memory(pid: u32) -> (f64, f64, f64, u32) {
    let script = format!(
        "$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; \
         $c = Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter \"IDProcess={pid}\" -ErrorAction SilentlyContinue; \
         if ($p) {{ \
           $wsp = if ($c) {{ [int64]$c.WorkingSetPrivate }} else {{ 0 }}; \
           'MEM ' + $wsp + ' ' + $p.WorkingSet64 + ' ' + $p.PrivateMemorySize64 + ' ' + $p.HandleCount \
         }}"
    );
    if let Ok(out) = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("MEM ") {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.len() == 4 {
                    let mb = |s: &str| s.parse::<f64>().unwrap_or(0.0) / (1024.0 * 1024.0);
                    return (
                        mb(parts[0]),
                        mb(parts[1]),
                        mb(parts[2]),
                        parts[3].parse().unwrap_or(0),
                    );
                }
            }
        }
    }
    (0.0, 0.0, 0.0, 0)
}

fn median(vals: &mut [f64]) -> f64 {
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    vals[vals.len() / 2]
}

fn bench(scratch: &Path) -> R<()> {
    let (p1, _p2, _p3) = generate_test_pngs(scratch)?;
    let exe = std::env::current_exe()?;
    let runs = 5usize;

    let mut raw_png = Vec::new();
    File::open(&p1)?.read_to_end(&mut raw_png)?;
    let mut dec_times = Vec::with_capacity(runs);
    for _ in 0..runs {
        let t = Instant::now();
        let img = reforge_win::image_io::decode_png_full(&raw_png)
            .ok_or("fast PNG decode returned None on 2560x1440 test PNG")?;
        std::hint::black_box(img.bgra.len());
        dec_times.push(t.elapsed().as_secs_f64() * 1000.0);
    }

    let mut startup_decode = Vec::new();
    let mut visible = Vec::new();
    let mut first_frame = Vec::new();
    let mut switch = Vec::new();
    let mut wsp = Vec::new();
    let mut ws = Vec::new();
    let mut priv_mb = Vec::new();
    let mut handles = Vec::new();

    for i in 1..=runs {
        let mut child = Command::new(&exe)
            .args(["--bench-one", &p1.to_string_lossy()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;

        let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        stdout.read_line(&mut line)?;
        let line = line.trim();
        let mut kv = HashMap::new();
        for tok in line.split_whitespace().skip(1) {
            if let Some((k, v)) = tok.split_once('=') {
                kv.insert(k, v);
            }
        }
        let pid: u32 = kv
            .get("pid")
            .and_then(|v| v.parse().ok())
            .unwrap_or(child.id());
        let d_ms: f64 = kv
            .get("decode_ms")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        let v_ms: f64 = kv
            .get("visible_ms")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        let f_ms: f64 = kv
            .get("first_frame_ms")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        let s_ms: f64 = kv
            .get("switch_ms")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);

        thread::sleep(Duration::from_millis(250));
        let (m_wsp, m_ws, m_priv, m_h) = sample_process_memory(pid);
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(b"\n");
        }
        let _ = child.wait();

        println!(
            "run {i}/{runs}: decode={d_ms:.2}ms visible={v_ms:.2}ms first_frame={f_ms:.2}ms switch={s_ms:.2}ms ws_priv={m_wsp:.2}MB ws={m_ws:.2}MB priv={m_priv:.2}MB handles={m_h}"
        );
        startup_decode.push(d_ms);
        visible.push(v_ms);
        first_frame.push(f_ms);
        switch.push(s_ms);
        wsp.push(m_wsp);
        ws.push(m_ws);
        priv_mb.push(m_priv);
        handles.push(m_h as f64);
    }

    println!(
        "MEDIAN (n={runs}): fast_png_decode={:.2}ms startup_decode={:.2}ms visible={:.2}ms first_frame={:.2}ms switch={:.2}ms ws_priv={:.2}MB ws={:.2}MB priv={:.2}MB handles={:.0}",
        median(&mut dec_times),
        median(&mut startup_decode),
        median(&mut visible),
        median(&mut first_frame),
        median(&mut switch),
        median(&mut wsp),
        median(&mut ws),
        median(&mut priv_mb),
        median(&mut handles),
    );
    Ok(())
}

fn run_window(target: Option<&Path>, settings_override: Option<&Path>) -> R<()> {
    let path = settings::resolve_path(settings_override, "REFORGE_PHOTOS_SETTINGS", "photos.json");
    let loaded: PhotosSettings = path
        .as_deref()
        .map(settings::load_json_or_default)
        .unwrap_or_default();
    let saver = path.map(|p| AsyncSaver::start_json("photos-save", p));
    let win = AppWindow::create(
        build_config(loaded.window, true, (DEFAULT_W, DEFAULT_H)),
        PhotosHandler::new(target, &loaded, saver, (DEFAULT_W, DEFAULT_H)),
    )?;
    win.run();
    Ok(())
}

pub fn run(args: &[String]) -> R<()> {
    app::init_com();

    if let Some(i) = args.iter().position(|a| a == "--send") {
        let payload = args.get(i + 1).map(String::as_str).unwrap_or("");
        return if single::forward(CLASS_NAME, SINGLE_MAGIC, payload) {
            Ok(())
        } else {
            Err("no running ReforgePhotos window accepted the handoff".into())
        };
    }

    if let Some(i) = args.iter().position(|a| a == "--bench-one") {
        reforge_kit::diagnostic::diagnostic_mode();
        let img = PathBuf::from(args.get(i + 1).ok_or("--bench-one needs an image path")?);
        return bench_one(&img);
    }

    if let Some(i) = args.iter().position(|a| a == "--bench") {
        reforge_kit::diagnostic::diagnostic_mode();
        let scratch = PathBuf::from(args.get(i + 1).ok_or("--bench needs a scratch dir")?);
        return bench(&scratch);
    }

    if let Some(i) = args.iter().position(|a| a == "--selftest") {
        reforge_kit::diagnostic::diagnostic_mode();
        let scratch = PathBuf::from(args.get(i + 1).ok_or("--selftest needs a scratch dir")?);
        return selftest(&scratch);
    }

    if let Some(i) = args.iter().position(|a| a == "--probe-sheet") {
        reforge_kit::diagnostic::diagnostic_mode();
        let spec = PathBuf::from(args.get(i + 1).ok_or("--probe-sheet needs a spec file")?);
        let out = PathBuf::from(
            args.get(i + 2)
                .ok_or("--probe-sheet needs an output path")?,
        );
        return probe_sheet(&spec, &out);
    }

    if let Some(i) = args.iter().position(|a| a == "--render") {
        reforge_kit::diagnostic::diagnostic_mode();
        let img = PathBuf::from(args.get(i + 1).ok_or("--render needs an image path")?);
        let out_idx = args
            .iter()
            .position(|a| a == "--out")
            .ok_or("--render needs --out <out.png>")?;
        let out = PathBuf::from(args.get(out_idx + 1).ok_or("--out needs a path")?);
        let w = args
            .iter()
            .position(|a| a == "--width")
            .and_then(|k| args.get(k + 1))
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(DEFAULT_W)
            .clamp(320, 4096);
        let h = args
            .iter()
            .position(|a| a == "--height")
            .and_then(|k| args.get(k + 1))
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(DEFAULT_H)
            .clamp(240, 2160);
        let show_info = args.iter().any(|a| a == "--info");
        let show_filmstrip = args.iter().any(|a| a == "--filmstrip");
        let crop = args.iter().position(|a| a == "--crop");
        let preset = crop
            .and_then(|k| args.get(k + 1))
            .and_then(|s| {
                AspectPreset::ALL
                    .into_iter()
                    .find(|p| p.label().eq_ignore_ascii_case(s))
            })
            .unwrap_or_default();
        let edit = if crop.is_some() {
            EditMode::Crop
        } else if args.iter().any(|a| a == "--edit") {
            EditMode::Adjust
        } else {
            EditMode::Off
        };
        let zoom_pct = args
            .iter()
            .position(|a| a == "--zoom")
            .and_then(|k| args.get(k + 1))
            .and_then(|s| s.parse::<u32>().ok());
        return render_preview(
            &img,
            &out,
            (w, h),
            show_info,
            show_filmstrip,
            edit,
            preset,
            zoom_pct,
        );
    }

    let settings_override = args
        .iter()
        .position(|a| a == "--settings")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    let target = args
        .iter()
        .skip(1)
        .filter(|a| !a.starts_with("--"))
        .find(|a| {
            settings_override
                .as_deref()
                .is_none_or(|s| Path::new(a.as_str()) != s)
        })
        .map(PathBuf::from);

    let forward_payload = target
        .as_deref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    if single::forward(CLASS_NAME, SINGLE_MAGIC, &forward_payload) {
        return Ok(());
    }

    run_window(target.as_deref(), settings_override.as_deref())
}
