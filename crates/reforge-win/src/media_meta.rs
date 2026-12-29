//! Shell media classification, pixels and read-only Windows media access.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaKind {
    Image,
    Video,
    Audio,
    Document,
    Other,
}

pub fn media_kind(ext: &str) -> MediaKind {
    use MediaKind::*;
    match ext {
        "png" | "jpg" | "jpeg" | "jfif" | "bmp" | "gif" | "webp" | "tif" | "tiff" | "ico"
        | "cur" | "heic" | "heif" | "avif" | "jxl" | "svg" | "psd" | "dng" | "cr2" | "nef"
        | "arw" | "orf" | "rw2" => Image,
        "mp4" | "m4v" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "mpg" | "mpeg" | "ts" | "m2ts"
        | "flv" | "3gp" | "ogv" | "vob" => Video,
        "mp3" | "flac" | "m4a" | "ogg" => Audio,
        "pdf" | "docx" | "pptx" | "xlsx" | "epub" => Document,
        _ => Other,
    }
}

pub fn is_video_extension(ext: &str) -> bool {
    media_kind(ext) == MediaKind::Video
}

pub fn is_thumbnail_extension(ext: &str) -> bool {
    media_kind(ext) != MediaKind::Other
}

/// The longer side of the thumbnail stock's Gallery shows. At this size the shell's own thumbnail is
/// wanted: our downscale differs from it where a picture has fine detail (measured 2026-12-24).
pub const GALLERY_THUMB_SIZE: i32 = 768;

/// Image formats decoded directly in-process via WIC without touching the shell thumbnail cache.
pub fn is_direct_wic_extension(ext: &str) -> bool {
    matches!(
        ext,
        "png"
            | "jpg"
            | "jpeg"
            | "jfif"
            | "bmp"
            | "gif"
            | "webp"
            | "tif"
            | "tiff"
            | "heic"
            | "heif"
            | "avif"
            | "jxl"
            | "ico"
            | "wdp"
            | "hdp"
            | "jxr"
    )
}

#[cfg(any(windows, test))]
fn has_exif_orientation(ext: &str) -> bool {
    matches!(
        ext,
        "jpg" | "jpeg" | "jfif" | "tif" | "tiff" | "heic" | "heif"
    )
}

pub fn file_ext_lower(path: &str) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    match name.rfind('.') {
        Some(i) if i > 0 => name[i + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

pub fn format_dimensions(width: u32, height: u32) -> String {
    format!("{width} x {height}")
}

pub fn format_duration(ticks: u64) -> String {
    let seconds = ticks / 10_000_000;
    let hours = seconds / 3600;
    let minutes = seconds / 60 % 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageSource {
    OsCache,
    ShellThumbnail,
    Icon,
}

/// Top-down premultiplied BGRA, one pixel per u32 in 0xAARRGGBB order.
pub struct ThumbBitmap {
    pub w: i32,
    pub h: i32,
    pub bgra: Vec<u32>,
    pub source: ImageSource,
    pub opaque: bool,
    pub video: bool,
}

impl ThumbBitmap {
    pub fn byte_len(&self) -> usize {
        self.bgra.capacity() * std::mem::size_of::<u32>()
    }

    /// Downscale to fit a `side` x `side` box with a triangle filter that widens with the scale,
    /// as close to stock's icon view scaling as measured (docs/experiments/views-parity.md).
    pub fn scale_into(self, side: i32) -> Self {
        let long = self.w.max(self.h);
        if long <= side || side <= 0 {
            return self;
        }
        self.scaled_into(side)
    }

    /// Blow a very small picture up the way stock's small thumbnails show it: 2.5 times, with
    /// hard pixel edges, at most `side` on the long edge (a 16 x 16 icon-like PNG is 40 x 40 in
    /// Tiles and Content; measured on stock, 2026-12-20). Larger pictures are left alone.
    pub fn enlarged_when_tiny(self, side: i32) -> Self {
        let long = self.w.max(self.h);
        let target = (long * 5 / 2).min(side);
        if long <= 0 || target <= long {
            return self;
        }
        let (w, h) = (
            (self.w * target / long).max(1),
            (self.h * target / long).max(1),
        );
        let mut bgra = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            let sy = (y * self.h / h) as usize;
            for x in 0..w {
                let sx = (x * self.w / w) as usize;
                bgra.push(self.bgra[sy * self.w as usize + sx]);
            }
        }
        Self { w, h, bgra, ..self }
    }

    /// Borrowed variant of `scale_into` for reusing cached larger thumbnails when zooming down.
    pub fn scaled_into(&self, side: i32) -> Self {
        let long = self.w.max(self.h);
        if long <= side || side <= 0 {
            return Self {
                w: self.w,
                h: self.h,
                bgra: self.bgra.clone(),
                source: self.source,
                opaque: self.opaque,
                video: self.video,
            };
        }
        let short = |v: i32| scaled_side(v.into(), side.into(), long.into()) as i32;
        let (w, h) = (short(self.w), short(self.h));
        let (src_w, src_h) = (self.w as usize, self.h as usize);
        let columns = triangle_taps(src_w, w as usize);
        let rows = triangle_taps(src_h, h as usize);
        // Horizontal pass into floating point channels, then vertical.
        let mut mid = vec![[0f32; 4]; w as usize * src_h];
        for (y, line) in self.bgra.chunks_exact(src_w).enumerate() {
            for (x, (first, weights)) in columns.iter().enumerate() {
                let out = &mut mid[y * w as usize + x];
                for (&pixel, &weight) in line[*first..].iter().zip(weights) {
                    for (sum, channel) in out.iter_mut().zip(pixel.to_le_bytes()) {
                        *sum += f32::from(channel) * weight;
                    }
                }
            }
        }
        let mut bgra = Vec::with_capacity(w as usize * h as usize);
        for (first, weights) in &rows {
            for x in 0..w as usize {
                let mut sums = [0f32; 4];
                for (dy, &weight) in weights.iter().enumerate() {
                    for (sum, value) in sums.iter_mut().zip(mid[(first + dy) * w as usize + x]) {
                        *sum += value * weight;
                    }
                }
                bgra.push(u32::from_le_bytes(
                    sums.map(|v| (v + 0.5).clamp(0.0, 255.0) as u8),
                ));
            }
        }
        Self {
            w,
            h,
            bgra,
            source: self.source,
            opaque: self.opaque,
            video: self.video,
        }
    }

    /// Reduce a jumbo shell icon to Large using exact coverage. Eight input pixels span
    /// three output pixels, so all overlap weights are integral in thirds of a source pixel.
    pub fn large_document_icon(mut self) -> Self {
        if (self.w, self.h) != (256, 256) {
            return self.fit(96, 96);
        }
        let mut pixels = Vec::with_capacity(96 * 96);
        for y in 0..96 {
            for x in 0..96 {
                let mut sums = [0u32; 4];
                for sy in y * 8 / 3..(y * 8 + 10) / 3 {
                    let wy = ((sy + 1) * 3).min(y * 8 + 8) - (sy * 3).max(y * 8);
                    for sx in x * 8 / 3..(x * 8 + 10) / 3 {
                        let wx = ((sx + 1) * 3).min(x * 8 + 8) - (sx * 3).max(x * 8);
                        let weight = (wx * wy) as u32;
                        for (sum, c) in sums.iter_mut().zip(self.bgra[sy * 256 + sx].to_le_bytes())
                        {
                            *sum += u32::from(c) * weight;
                        }
                    }
                }
                pixels.push(u32::from_le_bytes(sums.map(|v| ((v + 32) / 64) as u8)));
            }
        }
        self.w = 96;
        self.h = 96;
        self.bgra = pixels;
        self
    }

    /// Integer box filter on premultiplied channels, preserving aspect ratio without upscaling.
    pub fn fit(mut self, width: i32, height: i32) -> Self {
        let (w, h) = fit_dimensions(self.w, self.h, width, height);
        if (w, h) == (self.w, self.h) {
            return self;
        }
        let (src_w, src_h, w, h) = (self.w as usize, self.h as usize, w as usize, h as usize);
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            let y0 = y * src_h / h;
            let y1 = (y + 1) * src_h / h;
            for x in 0..w {
                let x0 = x * src_w / w;
                let x1 = (x + 1) * src_w / w;
                let count = ((y1 - y0) * (x1 - x0)) as u32;
                let mut sums = [0; 4];
                for row in y0..y1 {
                    for &pixel in &self.bgra[row * src_w + x0..row * src_w + x1] {
                        for (sum, channel) in sums.iter_mut().zip(pixel.to_le_bytes()) {
                            *sum += u32::from(channel);
                        }
                    }
                }
                pixels.push(u32::from_le_bytes(
                    sums.map(|sum| ((sum + count / 2) / count) as u8),
                ));
            }
        }
        self.w = w as i32;
        self.h = h as i32;
        self.bgra = pixels;
        self
    }
}

/// Source taps `(first index, normalised weights)` of each destination pixel for a triangle
/// filter whose support is the scale factor.
fn triangle_taps(src: usize, dst: usize) -> Vec<(usize, Vec<f32>)> {
    let scale = src as f32 / dst as f32;
    let support = scale.max(1.0);
    (0..dst)
        .map(|i| {
            let center = (i as f32 + 0.5) * scale;
            let first = (center - support + 0.5).floor().max(0.0) as usize;
            let end = ((center + support + 0.5).floor() as usize).min(src);
            let mut weights: Vec<f32> = (first..end)
                .map(|j| (1.0 - ((j as f32 + 0.5 - center) / support).abs()).max(0.0))
                .collect();
            let total: f32 = weights.iter().sum();
            if total > 0.0 {
                weights.iter_mut().for_each(|w| *w /= total);
            }
            (first, weights)
        })
        .collect()
}

/// The shell hands out some bitmaps with straight alpha (folder and file icons among them). The
/// drawing code expects premultiplied pixels, where no channel can exceed the alpha value, so a
/// bitmap that breaks that rule is premultiplied here.
#[cfg(any(windows, test))]
fn premultiply_if_straight(pixels: &mut [u32]) {
    let straight = pixels.iter().any(|&p| {
        let [b, g, r, a] = p.to_le_bytes();
        b > a || g > a || r > a
    });
    if !straight {
        return;
    }
    for p in pixels {
        let [b, g, r, a] = p.to_le_bytes();
        let mul = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
        *p = u32::from_le_bytes([mul(b), mul(g), mul(r), a]);
    }
}

/// One side of a picture scaled so that its long side `long` becomes `side`: rounded to the
/// nearest pixel, an exact half down, as stock does (180 x 320 into 90 is 51 wide, 640 x 480 is
/// 67 high; measured 2026-12-24).
pub fn scaled_side(value: i64, side: i64, long: i64) -> i64 {
    ((value * side + (long - 1) / 2) / long).max(1)
}

pub fn fit_dimensions(w: i32, h: i32, width: i32, height: i32) -> (i32, i32) {
    if w <= 0 || h <= 0 || width <= 0 || height <= 0 {
        return (0, 0);
    }
    if w <= width && h <= height {
        return (w, h);
    }
    let (w, h, width, height) = (
        i64::from(w),
        i64::from(h),
        i64::from(width),
        i64::from(height),
    );
    if w * height >= width * h {
        (width as i32, ((h * width + w / 2) / w).max(1) as i32)
    } else {
        (((w * height + h / 2) / h).max(1) as i32, height as i32)
    }
}

#[cfg(any(windows, test))]
fn fix_alpha(pixels: &mut [u32], force_opaque: bool) -> bool {
    if !force_opaque && pixels.iter().any(|&p| p >> 24 != 0) {
        return true;
    }
    if !force_opaque && pixels.iter().all(|&p| p == 0) {
        return false;
    }
    for p in pixels {
        *p |= 0xff00_0000;
    }
    true
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use std::{marker::PhantomData, path::Path, rc::Rc};

    use windows::{
        Win32::{
            Foundation::{GENERIC_READ, PROPERTYKEY, SIZE},
            Graphics::{
                Gdi::{
                    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC,
                    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDIBits, GetObjectW, HBITMAP,
                },
                Imaging::{
                    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource,
                    IWICImagingFactory, IWICMetadataQueryReader, WICBitmapInterpolationModeFant,
                    WICBitmapTransformFlipHorizontal, WICBitmapTransformFlipVertical,
                    WICBitmapTransformOptions, WICBitmapTransformRotate90,
                    WICBitmapTransformRotate180, WICBitmapTransformRotate270,
                    WICDecodeMetadataCacheOnDemand,
                },
            },
            Storage::EnhancedStorage::{
                PKEY_FileExtension, PKEY_Image_Dimensions, PKEY_Image_HorizontalSize,
                PKEY_Image_VerticalSize, PKEY_ItemTypeText, PKEY_Media_Duration,
                PKEY_Music_AlbumTitle, PKEY_Music_Artist, PKEY_Video_FrameHeight,
                PKEY_Video_FrameRate, PKEY_Video_FrameWidth,
            },
            System::{
                Com::{
                    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance,
                    CoInitializeEx, CoTaskMemFree, CoUninitialize,
                    StructuredStorage::{
                        PROPVARIANT, PropVariantClear, PropVariantToString, PropVariantToUInt32,
                        PropVariantToUInt64,
                    },
                },
                Threading::{
                    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
                    THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL,
                },
            },
            UI::Shell::{
                IShellItem, IShellItem2, IShellItemImageFactory,
                PropertiesSystem::{
                    GPS_DEFAULT, GPS_FASTPROPERTIESONLY, IPropertyDescription, IPropertyStore,
                    PSGetPropertyDescription,
                },
                SIGDN_PARENTRELATIVEPARSING, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
                SIIGBF_INCACHEONLY, SIIGBF_RESIZETOFIT, SIIGBF_THUMBNAILONLY,
            },
        },
        core::{Interface, PCWSTR, PWSTR, Result, w},
    };

    /// A COM apartment created and destroyed on a background media thread.
    pub struct MediaWorker {
        wic: Option<IWICImagingFactory>,
        /// Priority this thread currently runs at, so repeated requests skip the syscall.
        foreground: std::cell::Cell<bool>,
        /// Reusable buffers of the in-process PNG and JPEG decoder.
        scratch: std::cell::RefCell<crate::fast_decode::DecodeScratch>,
        _not_send: PhantomData<Rc<()>>,
    }

    impl MediaWorker {
        pub fn start() -> Result<Self> {
            // SAFETY: the pseudo handle refers to this thread and COM is balanced by Drop.
            // BELOW_NORMAL keeps background decoding off the foreground while running at full
            // speed on idle cores.
            unsafe {
                SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL)?;
                CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            }
            // SAFETY: COM is initialized on this thread; CLSID_WICImagingFactory has
            // ThreadingModel=Both so each worker runs WIC in parallel without lock contention.
            let wic = unsafe {
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()
            };
            Ok(Self {
                wic,
                foreground: std::cell::Cell::new(false),
                scratch: std::cell::RefCell::default(),
                _not_send: PhantomData,
            })
        }

        /// Put the calling thread into Windows background mode: lowest CPU priority plus low disk
        /// I/O and memory priority, so idle pre-warming never competes with anything the user does.
        /// Call once per thread and do not mix it with `set_foreground`.
        pub fn enter_background_mode(&self) -> bool {
            // SAFETY: the pseudo handle refers to the calling thread, which owns this worker.
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) }.is_ok()
        }

        /// Run this worker thread at `THREAD_PRIORITY_NORMAL` while it decodes something the user
        /// is looking at, and at `THREAD_PRIORITY_BELOW_NORMAL` for offscreen lookahead and
        /// background work. Visible thumbnails then keep flowing while a game or build uses the
        /// CPU, and lookahead still yields to everything else. Only calls into Windows when the
        /// level changes.
        pub fn set_foreground(&self, foreground: bool) {
            if self.foreground.get() == foreground {
                return;
            }
            let level = if foreground {
                THREAD_PRIORITY_NORMAL
            } else {
                THREAD_PRIORITY_BELOW_NORMAL
            };
            // SAFETY: the pseudo handle refers to the calling thread, which owns this worker.
            if unsafe { SetThreadPriority(GetCurrentThread(), level) }.is_ok() {
                self.foreground.set(foreground);
            }
        }

        pub fn item(&self, path: &str) -> Option<MediaItem<'_>> {
            let item = if path.starts_with("pidl:") {
                crate::namespace::shell_item(path)
            } else {
                crate::namespace::shell_item_from_path(Path::new(path))
            }
            .ok()?;
            Some(MediaItem {
                item,
                _worker: self,
            })
        }

        /// Decode an image thumbnail directly in-process via WIC, bypassing `thumbcache.dll`.
        /// Returns `None` on unsupported extensions, virtual `pidl:` paths, or any decode error
        /// so callers can fall back seamlessly to `IShellItemImageFactory`.
        pub fn decode_wic_thumbnail(
            &self,
            path: &str,
            size: i32,
            extension: &str,
        ) -> Option<ThumbBitmap> {
            self.decode_thumbnail_with(path, size, extension, fast_decode_enabled())
        }

        /// Like `decode_wic_thumbnail`, with the in-process PNG/JPEG decoder switched on or off
        /// explicitly (the comparison bench runs both).
        pub fn decode_thumbnail_with(
            &self,
            path: &str,
            size: i32,
            extension: &str,
            allow_fast: bool,
        ) -> Option<ThumbBitmap> {
            if size <= 0 || path.starts_with("pidl:") || !is_direct_wic_extension(extension) {
                return None;
            }
            // PNG and JPEG without a colour profile, rotation or EXIF thumbnail decode in
            // process with the downscale fused in. Everything else (and any doubt) goes to WIC.
            if allow_fast
                && let Some(img) = crate::fast_decode::decode_thumbnail(
                    &mut self.scratch.borrow_mut(),
                    Path::new(path),
                    extension,
                    size,
                )
            {
                return Some(ThumbBitmap {
                    w: img.w as i32,
                    h: img.h as i32,
                    bgra: img.bgra,
                    source: ImageSource::ShellThumbnail,
                    opaque: img.opaque,
                    video: false,
                });
            }
            let wic = self.wic.as_ref()?;
            let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            // SAFETY: `wic` belongs to this thread's COM apartment and `wide` is NUL-terminated.
            let decoder = unsafe {
                wic.CreateDecoderFromFilename(
                    PCWSTR(wide.as_ptr()),
                    None,
                    GENERIC_READ,
                    WICDecodeMetadataCacheOnDemand,
                )
            }
            .ok()?;
            // SAFETY: valid decoder interface.
            let frame = unsafe { decoder.GetFrame(0) }.ok()?;
            let (mut fw, mut fh) = (0u32, 0u32);
            // SAFETY: valid frame interface with initialized out parameters.
            unsafe { frame.GetSize(&mut fw, &mut fh) }.ok()?;
            if fw == 0 || fh == 0 {
                return None;
            }
            // Multi-resolution .ico files often put 16x16 in frame 0; let the shell pick cleanly.
            if extension == "ico" && fw.max(fh) < size as u32 {
                return None;
            }

            let exif_ext = has_exif_orientation(extension);
            let mut source: IWICBitmapSource = frame.cast().ok()?;
            let (mut src_w, mut src_h) = (fw, fh);

            if exif_ext {
                // Embedded EXIF thumbnail fast-path when large enough and aspect matches within ~10%.
                // SAFETY: valid frame interface.
                if let Ok(thumb) = unsafe { frame.GetThumbnail() } {
                    let (mut tw, mut th) = (0u32, 0u32);
                    // SAFETY: valid thumbnail bitmap source with initialized out parameters.
                    if unsafe { thumb.GetSize(&mut tw, &mut th) }.is_ok()
                        && tw > 0
                        && th > 0
                        && tw.max(th) >= size as u32
                        && (u64::from(tw) * u64::from(fh)).abs_diff(u64::from(fw) * u64::from(th))
                            * 10
                            <= u64::from(fw) * u64::from(th)
                    {
                        source = thumb;
                        src_w = tw;
                        src_h = th;
                    }
                }
            }

            let orientation = if exif_ext {
                // SAFETY: valid frame interface.
                unsafe { frame.GetMetadataQueryReader() }
                    .ok()
                    .and_then(|reader| read_exif_orientation(&reader))
            } else {
                None
            };

            // Compute target dimensions fitting `size x size` without upscaling (matches `scale_into`).
            let long = src_w.max(src_h) as i64;
            let (target_w, target_h) = if long <= i64::from(size) {
                (src_w, src_h)
            } else {
                (
                    scaled_side(src_w.into(), size.into(), long) as u32,
                    scaled_side(src_h.into(), size.into(), long) as u32,
                )
            };

            // Scale first (faster for rotated JPEGs since WIC can use IDCT downscaling).
            let need_scale = target_w < src_w || target_h < src_h;
            let mut converted_early = false;
            if need_scale {
                // SAFETY: valid local WIC factory.
                let scaler = unsafe { wic.CreateBitmapScaler() }.ok()?;
                // SAFETY: valid scaler and source on this thread.
                let scaled_ok = unsafe {
                    scaler.Initialize(&source, target_w, target_h, WICBitmapInterpolationModeFant)
                }
                .is_ok();
                if scaled_ok {
                    source = scaler.cast().ok()?;
                } else {
                    // Exotic pixel formats (indexed/CMYK) may fail direct scaling: convert first.
                    let conv = convert_to_pbgra(wic, &source)?;
                    converted_early = true;
                    // SAFETY: valid local WIC factory.
                    let scaler = unsafe { wic.CreateBitmapScaler() }.ok()?;
                    // SAFETY: valid scaler and converted 32bppPBGRA source.
                    unsafe {
                        scaler.Initialize(&conv, target_w, target_h, WICBitmapInterpolationModeFant)
                    }
                    .ok()?;
                    source = scaler.cast().ok()?;
                }
            }

            // Apply EXIF orientation flip/rotation (WIC applies flip before rotate).
            if let Some(opt) = orientation.and_then(exif_transform_option) {
                // SAFETY: valid local WIC factory.
                let rotator = unsafe { wic.CreateBitmapFlipRotator() }.ok()?;
                // SAFETY: valid rotator and bitmap source.
                unsafe { rotator.Initialize(&source, opt) }.ok()?;
                source = rotator.cast().ok()?;
            }

            if !converted_early {
                source = convert_to_pbgra(wic, &source)?;
            }

            let (mut dw, mut dh) = (0u32, 0u32);
            // SAFETY: valid final bitmap source.
            unsafe { source.GetSize(&mut dw, &mut dh) }.ok()?;
            if dw == 0 || dh == 0 || dw > 4096 || dh > 4096 {
                return None;
            }
            let stride = dw.checked_mul(4)?;
            let mut bgra = vec![0u32; dw.checked_mul(dh)? as usize];
            let byte_len = bgra.len().checked_mul(4)?;
            // SAFETY: `bgra` is a contiguous writable buffer of `dw * dh * 4` bytes matching
            // `GUID_WICPixelFormat32bppPBGRA` with `stride = dw * 4`.
            let buf =
                unsafe { std::slice::from_raw_parts_mut(bgra.as_mut_ptr().cast::<u8>(), byte_len) };
            // SAFETY: `source` is 32bppPBGRA and `buf` holds all `dh` scanlines of `stride` bytes.
            unsafe { source.CopyPixels(std::ptr::null(), stride, buf) }.ok()?;

            let force_opaque = matches!(extension, "jpg" | "jpeg" | "jfif" | "bmp");
            if force_opaque {
                fix_alpha(&mut bgra, true);
            }
            let opaque = force_opaque || bgra.iter().all(|&p| (p >> 24) == 255);
            Some(ThumbBitmap {
                w: dw as i32,
                h: dh as i32,
                bgra,
                source: ImageSource::ShellThumbnail,
                opaque,
                video: false,
            })
        }
    }

    static FAST_DECODE_OFF: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);

    /// Turn the in-process PNG/JPEG decoder off (or back on) for this process, so one exe can be
    /// timed both ways (`--no-fast-decode`).
    pub fn set_fast_decode(enabled: bool) {
        FAST_DECODE_OFF.store(!enabled, std::sync::atomic::Ordering::Relaxed);
    }

    /// `REFORGE_NO_FAST_DECODE=1` or `set_fast_decode(false)` send every image through WIC again.
    fn fast_decode_enabled() -> bool {
        static ENV_OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let env_off = *ENV_OFF.get_or_init(|| {
            std::env::var("REFORGE_NO_FAST_DECODE")
                .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        });
        !env_off && !FAST_DECODE_OFF.load(std::sync::atomic::Ordering::Relaxed)
    }

    impl Drop for MediaWorker {
        fn drop(&mut self) {
            // Release the COM interface before tearing down the apartment.
            self.wic = None;
            // SAFETY: this is the thread that successfully initialized the apartment.
            unsafe { CoUninitialize() };
        }
    }

    fn convert_to_pbgra(
        wic: &IWICImagingFactory,
        source: &IWICBitmapSource,
    ) -> Option<IWICBitmapSource> {
        // SAFETY: valid local WIC factory.
        let conv = unsafe { wic.CreateFormatConverter() }.ok()?;
        // SAFETY: valid converter and source on this thread.
        unsafe {
            conv.Initialize(
                source,
                &GUID_WICPixelFormat32bppPBGRA,
                windows::Win32::Graphics::Imaging::WICBitmapDitherTypeNone,
                None,
                0.0,
                windows::Win32::Graphics::Imaging::WICBitmapPaletteTypeCustom,
            )
        }
        .ok()?;
        conv.cast().ok()
    }

    fn read_exif_orientation(reader: &IWICMetadataQueryReader) -> Option<u32> {
        for query in [w!("/app1/ifd/{ushort=274}"), w!("/xmp/tiff:Orientation")] {
            // SAFETY: `reader` is valid and `query` is a static NUL-terminated UTF-16 literal.
            let value = unsafe {
                let mut pv = PROPVARIANT::default();
                if reader.GetMetadataByName(query, &mut pv).is_err() {
                    continue;
                }
                let parsed = PropVariantToUInt32(&pv).ok();
                let _ = PropVariantClear(&mut pv);
                parsed
            };
            if let Some(n @ 2..=8) = value {
                return Some(n);
            }
        }
        None
    }

    /// Map EXIF Orientation tag (2..=8) to WIC flags. WIC performs flip before rotation.
    fn exif_transform_option(orientation: u32) -> Option<WICBitmapTransformOptions> {
        match orientation {
            2 => Some(WICBitmapTransformFlipHorizontal),
            3 => Some(WICBitmapTransformRotate180),
            4 => Some(WICBitmapTransformFlipVertical),
            5 => Some(WICBitmapTransformOptions(
                WICBitmapTransformFlipHorizontal.0 | WICBitmapTransformRotate270.0,
            )),
            6 => Some(WICBitmapTransformRotate90),
            7 => Some(WICBitmapTransformOptions(
                WICBitmapTransformFlipHorizontal.0 | WICBitmapTransformRotate90.0,
            )),
            8 => Some(WICBitmapTransformRotate270),
            _ => None,
        }
    }

    pub struct MediaItem<'a> {
        item: IShellItem,
        _worker: &'a MediaWorker,
    }

    impl MediaItem<'_> {
        pub fn extension(&self) -> String {
            // SAFETY: the shell item belongs to the calling thread's apartment.
            let name = unsafe { self.item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING) };
            let ext = name
                .ok()
                .and_then(copy_shell_string)
                .map_or_else(String::new, |s| file_ext_lower(&s));
            if is_thumbnail_extension(&ext) {
                return ext;
            }
            self.fast_text(&PKEY_FileExtension)
                .map_or(ext, |s| s.trim_start_matches('.').to_ascii_lowercase())
        }

        pub fn image(
            &self,
            size: i32,
            thumbnail_first: bool,
            extension: &str,
            current: impl Fn() -> bool,
        ) -> Option<ThumbBitmap> {
            self.image_with_fallback(size, thumbnail_first, extension, true, current)
        }

        pub fn image_with_fallback(
            &self,
            size: i32,
            thumbnail_first: bool,
            extension: &str,
            fallback_to_icon: bool,
            current: impl Fn() -> bool,
        ) -> Option<ThumbBitmap> {
            let factory: IShellItemImageFactory = self.item.cast().ok()?;
            let target = SIZE { cx: size, cy: size };
            if thumbnail_first {
                // The icon views ask for the thumbnail cache's own sizes and get exactly those
                // when extracting; on the OS cache-only probe we allow bigger cached images
                // (except 96 px videos, which keep exact film-strip dimensions).
                let exact = matches!(size, 48 | 96 | 256 | GALLERY_THUMB_SIZE);
                let flags = if exact {
                    SIIGBF_THUMBNAILONLY
                } else {
                    SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK
                };
                let video = is_video_extension(extension);
                // A bigger cached picture must not stand in for the Gallery's: it samples coarser.
                let cache_flags = if (video && size == 96) || size == GALLERY_THUMB_SIZE {
                    SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY
                } else {
                    SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK | SIIGBF_INCACHEONLY
                };
                let opaque = video || matches!(extension, "jpg" | "jpeg" | "jfif" | "bmp" | "pdf");
                let mut smaller = None;
                for (flags, source) in [
                    (cache_flags, ImageSource::OsCache),
                    (flags, ImageSource::ShellThumbnail),
                ] {
                    if !current() {
                        return None;
                    }
                    // SAFETY: valid local COM interface. extract_hbitmap owns a successful handle.
                    if let Ok(hbm) = unsafe { factory.GetImage(target, flags) }
                        && let Some(mut bitmap) = extract_hbitmap(hbm, source, opaque)
                    {
                        // Stock styles a portrait video like a portrait picture: no film
                        // strip, a drop shadow (measured 2026-12-24).
                        bitmap.video = video && bitmap.h <= bitmap.w;
                        // The OS cache can return an earlier Small/Medium thumbnail for a
                        // larger request. Ask the extractor for the requested size before reuse.
                        if bitmap.w.max(bitmap.h) >= size {
                            return Some(bitmap);
                        }
                        if smaller.as_ref().is_none_or(|old: &ThumbBitmap| {
                            bitmap.w.max(bitmap.h) > old.w.max(old.h)
                        }) {
                            smaller = Some(bitmap);
                        }
                    }
                }
                if smaller.is_some() {
                    return smaller;
                }
            }
            if !fallback_to_icon || !current() {
                return None;
            }
            // SAFETY: valid local COM interface. extract_hbitmap owns a successful handle.
            let hbm =
                unsafe { factory.GetImage(target, SIIGBF_ICONONLY | SIIGBF_RESIZETOFIT) }.ok()?;
            extract_hbitmap(hbm, ImageSource::Icon, false)
        }

        pub fn type_name(&self) -> Option<String> {
            self.fast_text(&PKEY_ItemTypeText)
        }

        fn fast_text(&self, key: &PROPERTYKEY) -> Option<String> {
            let item = self.item.cast::<IShellItem2>().ok()?;
            // SAFETY: local COM interface; requesting a read-only store for a live property key.
            let store = unsafe {
                item.GetPropertyStoreForKeys::<IPropertyStore>(&[*key], GPS_FASTPROPERTIESONLY)
                    .or_else(|_| item.GetPropertyStore(GPS_FASTPROPERTIESONLY))
            }
            .ok()?;
            property(&store, key, string)
        }

        pub fn metadata(&self, kind: MediaKind, current: impl Fn() -> bool) -> MediaMetadata {
            let Ok(item) = self.item.cast::<IShellItem2>() else {
                return MediaMetadata::default();
            };
            let keys: &[PROPERTYKEY] = match kind {
                MediaKind::Image => &[PKEY_Image_HorizontalSize, PKEY_Image_VerticalSize],
                MediaKind::Video => &[
                    PKEY_Video_FrameWidth,
                    PKEY_Video_FrameHeight,
                    PKEY_Media_Duration,
                    PKEY_Video_FrameRate,
                ],
                MediaKind::Audio => &[
                    PKEY_Media_Duration,
                    PKEY_Music_Artist,
                    PKEY_Music_AlbumTitle,
                ],
                _ => return MediaMetadata::default(),
            };
            let mut rows = MediaMetadata::default();
            for flags in [GPS_FASTPROPERTIESONLY, GPS_DEFAULT] {
                if !current() {
                    break;
                }
                // SAFETY: valid local COM interface and live keys. Both flags create a read-only store.
                let Ok(store) = (unsafe {
                    item.GetPropertyStoreForKeys::<IPropertyStore>(keys, flags)
                        .or_else(|_| item.GetPropertyStore(flags))
                }) else {
                    continue;
                };
                match kind {
                    MediaKind::Image => {
                        rows.dimensions = rows.dimensions.or_else(|| dimensions(&store, keys));
                        if rows.dimensions.is_some() {
                            break;
                        }
                    }
                    MediaKind::Video => {
                        rows.dimensions = rows.dimensions.or_else(|| dimensions(&store, keys));
                        rows.duration =
                            rows.duration.or_else(|| property(&store, &keys[2], uint64));
                        rows.frame_rate = rows
                            .frame_rate
                            .or_else(|| property(&store, &keys[3], uint32));
                        if rows.dimensions.is_some()
                            && rows.duration.is_some()
                            && rows.frame_rate.is_some()
                        {
                            break;
                        }
                    }
                    MediaKind::Audio => {
                        rows.duration =
                            rows.duration.or_else(|| property(&store, &keys[0], uint64));
                        rows.artist = rows.artist.or_else(|| property(&store, &keys[1], string));
                        rows.album = rows.album.or_else(|| property(&store, &keys[2], string));
                        if rows.duration.is_some() && rows.artist.is_some() && rows.album.is_some()
                        {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            rows
        }
    }

    #[derive(Default)]
    pub struct MediaMetadata {
        pub dimensions: Option<(u32, u32)>,
        pub duration: Option<u64>,
        pub frame_rate: Option<u32>,
        pub artist: Option<String>,
        pub album: Option<String>,
    }

    impl MediaMetadata {
        pub fn display_rows(&self) -> Vec<(String, String)> {
            let candidates = [
                (
                    PKEY_Image_Dimensions,
                    self.dimensions.map(|(w, h)| format_dimensions(w, h)),
                ),
                (PKEY_Media_Duration, self.duration.map(format_duration)),
                (
                    PKEY_Video_FrameRate,
                    self.frame_rate.map(|fps| {
                        let fraction = fps % 1000;
                        if fraction == 0 {
                            format!("{} fps", fps / 1000)
                        } else {
                            format!(
                                "{} fps",
                                format!("{}.{fraction:03}", fps / 1000).trim_end_matches('0')
                            )
                        }
                    }),
                ),
                (PKEY_Music_Artist, self.artist.clone()),
                (PKEY_Music_AlbumTitle, self.album.clone()),
            ];
            candidates
                .into_iter()
                .filter_map(|(key, value)| {
                    let value = value?;
                    // SAFETY: valid key, IID and output pointer. The successful COM result
                    // transfers its owned reference, and the display name uses the task allocator.
                    let label = unsafe {
                        let mut raw = std::ptr::null_mut();
                        PSGetPropertyDescription(&key, &IPropertyDescription::IID, &mut raw)
                            .ok()?;
                        if raw.is_null() {
                            return None;
                        }
                        IPropertyDescription::from_raw(raw).GetDisplayName().ok()?
                    };
                    Some((copy_shell_string(label)?, value))
                })
                .collect()
        }
    }

    fn copy_shell_string(value: PWSTR) -> Option<String> {
        // SAFETY: caller provides a shell-allocated NUL-terminated string; copy before freeing.
        unsafe {
            let text = (!value.is_null()).then(|| value.to_string().ok()).flatten();
            CoTaskMemFree(Some(value.0.cast()));
            text
        }
    }

    fn property<T>(
        store: &IPropertyStore,
        key: &PROPERTYKEY,
        read: fn(&PROPVARIANT) -> Option<T>,
    ) -> Option<T> {
        // SAFETY: key and store are live. Clear the owned value after reading.
        unsafe {
            let mut value = store.GetValue(key).ok()?;
            let result = read(&value);
            let _ = PropVariantClear(&mut value);
            result
        }
    }

    fn uint32(value: &PROPVARIANT) -> Option<u32> {
        // SAFETY: initialized PROPVARIANT borrowed for this conversion.
        unsafe { PropVariantToUInt32(value) }
            .ok()
            .filter(|&n| n != 0)
    }

    fn uint64(value: &PROPVARIANT) -> Option<u64> {
        // SAFETY: initialized PROPVARIANT borrowed for this conversion.
        unsafe { PropVariantToUInt64(value) }
            .ok()
            .filter(|&n| n != 0)
    }

    fn string(value: &PROPVARIANT) -> Option<String> {
        let mut text = [0; 512];
        // SAFETY: initialized PROPVARIANT and a writable UTF-16 buffer of the supplied length.
        unsafe { PropVariantToString(value, &mut text) }.ok()?;
        let length = text.iter().position(|&n| n == 0).unwrap_or(text.len());
        (length > 0).then(|| String::from_utf16_lossy(&text[..length]))
    }

    fn dimensions(store: &IPropertyStore, keys: &[PROPERTYKEY]) -> Option<(u32, u32)> {
        Some((
            property(store, &keys[0], uint32)?,
            property(store, &keys[1], uint32)?,
        ))
    }

    fn extract_hbitmap(hbm: HBITMAP, source: ImageSource, opaque: bool) -> Option<ThumbBitmap> {
        let result = read_hbitmap(hbm, source, opaque);
        // SAFETY: hbm is owned and was never selected into a device context.
        unsafe {
            let _ = DeleteObject(hbm.into());
        }
        result
    }

    fn read_hbitmap(hbm: HBITMAP, source: ImageSource, opaque: bool) -> Option<ThumbBitmap> {
        let mut bitmap = BITMAP::default();
        // SAFETY: valid bitmap with sufficient output space for BITMAP.
        let got = unsafe {
            GetObjectW(
                hbm.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some((&mut bitmap as *mut BITMAP).cast()),
            )
        };
        let (w, h) = (bitmap.bmWidth, bitmap.bmHeight);
        if got == 0 || !(1..=4096).contains(&w) || !(1..=4096).contains(&h) {
            return None;
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0; (w * h) as usize];
        // SAFETY: the bitmap is unselected, the new DC is used only here, and the pixel buffer
        // has room for all requested 32-bit scan lines with a stride divisible by four.
        let lines = unsafe {
            let hdc = CreateCompatibleDC(None);
            let lines = GetDIBits(
                hdc,
                hbm,
                0,
                h as u32,
                Some(bgra.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            );
            let _ = DeleteDC(hdc);
            lines
        };
        let usable = lines == h && fix_alpha(&mut bgra, opaque);
        if usable && !opaque {
            premultiply_if_straight(&mut bgra);
        }
        usable.then_some(ThumbBitmap {
            w,
            h,
            bgra,
            source,
            opaque,
            video: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_document_icon_splits_boundary_pixels_by_area() {
        let mut bitmap = ThumbBitmap {
            w: 256,
            h: 256,
            source: ImageSource::Icon,
            opaque: false,
            video: false,
            bgra: vec![0; 256 * 256],
        };
        bitmap.bgra[2] = 0xffffffff;
        let result = bitmap.large_document_icon();
        assert_eq!((result.w, result.h), (96, 96));
        // Source pixel 2 overlaps by two thirds and one third, respectively.
        assert_eq!(result.bgra[0], 0x18181818);
        assert_eq!(result.bgra[1], 0x0c0c0c0c);
        assert_eq!(result.bgra[2], 0);
    }

    #[test]
    fn classification_covers_media_and_keeps_text_separate() {
        for ext in [
            "jfif", "heic", "avif", "svg", "psd", "orf", "rw2", "pdf", "docx", "pptx", "xlsx",
            "epub", "ogg",
        ] {
            assert!(is_thumbnail_extension(ext), "{ext}");
        }
        for ext in ["mp4", "ogv", "vob", "m2ts", "webm"] {
            assert!(is_video_extension(ext), "{ext}");
        }
        assert!(!is_thumbnail_extension("rs"));
        assert!(!is_video_extension("mp3"));
        assert_eq!(file_ext_lower(r"C:\a.b\picture.JFIF"), "jfif");
    }

    #[test]
    fn direct_wic_extensions_exclude_video_and_documents() {
        for ext in [
            "png", "jpg", "jpeg", "jfif", "bmp", "gif", "webp", "tif", "tiff", "heic", "heif",
            "avif", "jxl", "ico", "wdp", "hdp", "jxr",
        ] {
            assert!(is_direct_wic_extension(ext), "{ext}");
        }
        for ext in ["mp4", "mkv", "pdf", "docx", "psd", "svg", "cr2", "rs", ""] {
            assert!(!is_direct_wic_extension(ext), "{ext}");
        }
        assert!(has_exif_orientation("jpg"));
        assert!(has_exif_orientation("heic"));
        assert!(!has_exif_orientation("png"));
        assert!(!has_exif_orientation("bmp"));
        assert!(!has_exif_orientation("gif"));
    }

    #[test]
    fn preserves_real_alpha_and_repairs_opaque_previews() {
        let input = [0, 0x8010_2030, 0x0030_4050];
        let mut transparent = input;
        assert!(fix_alpha(&mut transparent, false));
        assert_eq!(transparent, input);
        let mut opaque = input;
        assert!(fix_alpha(&mut opaque, true));
        assert_eq!(opaque, [0xff00_0000, 0xff10_2030, 0xff30_4050]);
        let mut zero_alpha = [0x0011_2233, 0];
        assert!(fix_alpha(&mut zero_alpha, false));
        assert_eq!(zero_alpha, [0xff11_2233, 0xff00_0000]);
    }

    #[test]
    fn downscales_aspect_and_averages_premultiplied_pixels() {
        let bitmap = ThumbBitmap {
            w: 4,
            h: 2,
            source: ImageSource::ShellThumbnail,
            opaque: false,
            video: false,
            bgra: [0xff00_0000, 0xffff_ffff, 0, 0x8040_2010].repeat(2),
        }
        .fit(2, 2);
        assert_eq!((bitmap.w, bitmap.h), (2, 1));
        assert_eq!(bitmap.bgra, [0xff80_8080, 0x4020_1008]);
        assert_eq!(fit_dimensions(3, 100, 8, 8), (1, 8));
        assert_eq!(fit_dimensions(3, 2, 8, 8), (3, 2));
        assert_eq!(fit_dimensions(0, 0, 8, 8), (0, 0));
    }

    #[test]
    fn scaling_into_a_box_rounds_like_stock() {
        let size = |w: i32, h: i32| {
            let picture = ThumbBitmap {
                w,
                h,
                source: ImageSource::OsCache,
                opaque: true,
                video: false,
                bgra: vec![0; (w * h) as usize],
            };
            let scaled = picture.scaled_into(90);
            (scaled.w, scaled.h)
        };
        assert_eq!(size(54, 96), (51, 90));
        assert_eq!(size(96, 72), (90, 67));
        assert_eq!(size(64, 96), (60, 90));
        assert_eq!(size(96, 32), (90, 30));
    }

    #[test]
    fn straight_alpha_is_premultiplied_and_premultiplied_is_kept() {
        let mut straight = [0x40ff_bf17];
        premultiply_if_straight(&mut straight);
        assert_eq!(straight, [0x4040_3006]);
        let mut premultiplied = [0x8010_2030, 0];
        premultiply_if_straight(&mut premultiplied);
        assert_eq!(premultiplied, [0x8010_2030, 0]);
    }

    #[test]
    fn triangle_downscale_keeps_flat_colour_and_floors_the_short_side() {
        let flat = ThumbBitmap {
            w: 96,
            h: 72,
            source: ImageSource::ShellThumbnail,
            opaque: true,
            video: false,
            bgra: vec![0xff20_4060; 96 * 72],
        }
        .scale_into(90);
        assert_eq!((flat.w, flat.h), (90, 67));
        assert!(flat.bgra.iter().all(|&p| p == 0xff20_4060));
    }

    #[test]
    fn formats_media_values() {
        assert_eq!(format_dimensions(320, 180), "320 x 180");
        assert_eq!(format_duration(10_000_000), "0:01");
        assert_eq!(format_duration(679_000_000), "1:07");
        assert_eq!(format_duration(36_610_000_000), "1:01:01");
    }
}
