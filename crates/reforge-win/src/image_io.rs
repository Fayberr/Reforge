//! Full-resolution image decoding, pixel transforms, viewport resampling, and Windows shell
//! helpers (clipboard, wallpaper, Open With) for media viewer apps.
//!
//! Portable types and functions (`DecodedImage`, `decode_png_full`, `blit_image_viewport`,
//! `is_viewable_image_ext`) compile and are unit-tested on every host. The Windows section adds
//! WIC full-resolution decoding (with EXIF orientation), `CF_DIB` clipboard copy, wallpaper
//! setting, and the native Open With dialog.

use fdeflate::Decompressor;

/// Largest accepted file size (128 MiB).
pub const MAX_FILE_BYTES: u64 = 128 << 20;
/// Largest accepted image width or height in pixels.
pub const MAX_DIMENSION: u32 = 16_384;
/// Largest accepted total pixel count (100 megapixels).
pub const MAX_PIXELS: u64 = 100_000_000;
/// Largest accepted frame count when decoding animated GIFs.
pub const MAX_GIF_FRAMES: u32 = 240;
/// Largest accepted total decoded pixel memory across animated GIF frames (64 MiB).
pub const MAX_GIF_BYTES: usize = 64 << 20;

/// Deflate sliding window size (32 KiB).
const PNG_WINDOW: usize = 32 * 1024;
/// Extra inflate output room kept beside the window and current row.
const PNG_INFLATE_CHUNK: usize = 128 * 1024;
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// Top-down premultiplied BGRA image, one pixel per `u32` in `0xAARRGGBB` order
/// (matching `reforge_ui::Canvas` and `ThumbBitmap`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u32>,
    pub opaque: bool,
    pub format_label: String,
}

impl DecodedImage {
    /// Allocated byte size of the pixel buffer.
    pub fn byte_len(&self) -> usize {
        self.bgra.capacity() * std::mem::size_of::<u32>()
    }

    /// Exact lossless 90-degree clockwise rotation.
    pub fn rotate_90_cw(&self) -> DecodedImage {
        let w = self.width as usize;
        let h = self.height as usize;
        let mut out = vec![0u32; w * h];
        for y in 0..h {
            let dst_x = h - 1 - y;
            let row = &self.bgra[y * w..(y + 1) * w];
            for (x, &px) in row.iter().enumerate() {
                out[x * h + dst_x] = px;
            }
        }
        DecodedImage {
            width: self.height,
            height: self.width,
            bgra: out,
            opaque: self.opaque,
            format_label: self.format_label.clone(),
        }
    }

    /// Exact lossless 90-degree counterclockwise rotation.
    pub fn rotate_90_ccw(&self) -> DecodedImage {
        let w = self.width as usize;
        let h = self.height as usize;
        let mut out = vec![0u32; w * h];
        for y in 0..h {
            let row = &self.bgra[y * w..(y + 1) * w];
            for (x, &px) in row.iter().enumerate() {
                let dst_y = w - 1 - x;
                out[dst_y * h + y] = px;
            }
        }
        DecodedImage {
            width: self.height,
            height: self.width,
            bgra: out,
            opaque: self.opaque,
            format_label: self.format_label.clone(),
        }
    }

    /// Exact lossless horizontal mirror flip.
    pub fn flip_horizontal(&self) -> DecodedImage {
        let w = self.width as usize;
        let h = self.height as usize;
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            let row = &self.bgra[y * w..(y + 1) * w];
            out.extend(row.iter().rev().copied());
        }
        DecodedImage {
            width: self.width,
            height: self.height,
            bgra: out,
            opaque: self.opaque,
            format_label: self.format_label.clone(),
        }
    }

    /// Non-destructive brightness and contrast adjustment on premultiplied `0xAARRGGBB` pixels.
    /// Both `brightness` and `contrast` are clamped to `-100..=100`.
    pub fn adjust_brightness_contrast(&self, brightness: i32, contrast: i32) -> DecodedImage {
        let b_val = brightness.clamp(-100, 100);
        let c_val = contrast.clamp(-100, 100);
        if b_val == 0 && c_val == 0 {
            return self.clone();
        }
        let b_shift = b_val as f32 * (128.0 / 100.0);
        // Smooth contrast curve mapping -100 -> 0.25x, 0 -> 1.0x, +100 -> 2.5x.
        let c_factor = if c_val >= 0 {
            1.0 + (c_val as f32 / 100.0) * 1.5
        } else {
            1.0 + (c_val as f32 / 100.0) * 0.75
        };

        let mut lut = [0u8; 256];
        for (i, slot) in lut.iter_mut().enumerate() {
            let v = (i as f32 - 128.0) * c_factor + 128.0 + b_shift;
            *slot = v.round().clamp(0.0, 255.0) as u8;
        }

        let mut out = Vec::with_capacity(self.bgra.len());
        if self.opaque {
            for &px in &self.bgra {
                let r = lut[((px >> 16) & 0xff) as usize] as u32;
                let g = lut[((px >> 8) & 0xff) as usize] as u32;
                let b = lut[(px & 0xff) as usize] as u32;
                out.push(0xff00_0000 | (r << 16) | (g << 8) | b);
            }
        } else {
            for &px in &self.bgra {
                let a = (px >> 24) & 0xff;
                if a == 0 {
                    out.push(0);
                } else if a == 255 {
                    let r = lut[((px >> 16) & 0xff) as usize] as u32;
                    let g = lut[((px >> 8) & 0xff) as usize] as u32;
                    let b = lut[(px & 0xff) as usize] as u32;
                    out.push(0xff00_0000 | (r << 16) | (g << 8) | b);
                } else {
                    let unp = |ch: u32| -> usize { ((ch * 255 + a / 2) / a).min(255) as usize };
                    let prem = |ch: u8| -> u32 { (u32::from(ch) * a + 127) / 255 };
                    let r = prem(lut[unp((px >> 16) & 0xff)]);
                    let g = prem(lut[unp((px >> 8) & 0xff)]);
                    let b = prem(lut[unp(px & 0xff)]);
                    out.push((a << 24) | (r << 16) | (g << 8) | b);
                }
            }
        }

        DecodedImage {
            width: self.width,
            height: self.height,
            bgra: out,
            opaque: self.opaque,
            format_label: self.format_label.clone(),
        }
    }
}

/// One decoded frame of an animated GIF with its display duration in milliseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimatedFrame {
    pub image: DecodedImage,
    pub delay_ms: u32,
}

/// Convert a GIF Graphic Control Extension delay (in 10 ms centiseconds) to milliseconds.
/// Zero defaults to 100 ms (matching browsers and Windows Photos), and any nonzero value is
/// clamped to at least 20 ms and at most 10,000 ms.
pub fn clamp_gif_delay_ms(raw_centiseconds: u32) -> u32 {
    if raw_centiseconds == 0 {
        100
    } else {
        raw_centiseconds.saturating_mul(10).clamp(20, 10_000)
    }
}

/// Portable EXIF camera and capture metadata extracted from JPEG/TIFF/HEIF/WebP images.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExifMetadata {
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub date_taken: Option<String>,
    pub iso: Option<u32>,
    pub f_number: Option<(u32, u32)>,
    pub exposure_time: Option<(u32, u32)>,
    pub focal_length: Option<(u32, u32)>,
}

fn fmt_de_decimal(val: f64, decimals: usize) -> String {
    format!("{val:.decimals$}").replace('.', ",")
}

impl ExifMetadata {
    pub fn is_empty(&self) -> bool {
        self.camera_make.is_none()
            && self.camera_model.is_none()
            && self.date_taken.is_none()
            && self.iso.is_none()
            && self.f_number.is_none()
            && self.exposure_time.is_none()
            && self.focal_length.is_none()
    }

    /// Clean combined camera name without repeating the manufacturer prefix.
    pub fn camera_display(&self) -> Option<String> {
        let make = self
            .camera_make
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let model = self
            .camera_model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match (make, model) {
            (Some(mk), Some(md)) => {
                if md
                    .to_ascii_lowercase()
                    .starts_with(&mk.to_ascii_lowercase())
                {
                    Some(md.to_string())
                } else {
                    Some(format!("{mk} {md}"))
                }
            }
            (Some(mk), None) => Some(mk.to_string()),
            (None, Some(md)) => Some(md.to_string()),
            (None, None) => None,
        }
    }

    /// Format `"YYYY:MM:DD HH:MM:SS"` into German `"DD.MM.YYYY HH:MM"`.
    pub fn format_date_taken_de(&self) -> Option<String> {
        let raw = self.date_taken.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        let bytes = raw.as_bytes();
        if bytes.len() >= 16
            && bytes[4] == b':'
            && bytes[7] == b':'
            && (bytes[10] == b' ' || bytes[10] == b'T')
            && bytes[13] == b':'
        {
            let year = &raw[0..4];
            let month = &raw[5..7];
            let day = &raw[8..10];
            let hm = &raw[11..16];
            return Some(format!("{day}.{month}.{year} {hm}"));
        }
        Some(raw.to_string())
    }

    pub fn format_iso(&self) -> Option<String> {
        self.iso.filter(|&v| v > 0).map(|v| format!("ISO {v}"))
    }

    pub fn format_f_number_de(&self) -> Option<String> {
        let (num, den) = self.f_number?;
        if num == 0 || den == 0 {
            return None;
        }
        let val = num as f64 / den as f64;
        if (val - val.round()).abs() < 0.05 {
            Some(format!("f/{:.0}", val.round()))
        } else {
            Some(format!("f/{}", fmt_de_decimal(val, 1)))
        }
    }

    pub fn format_exposure_time_de(&self) -> Option<String> {
        let (num, den) = self.exposure_time?;
        if num == 0 || den == 0 {
            return None;
        }
        let val = num as f64 / den as f64;
        if val < 1.0 {
            let inv = 1.0 / val;
            let recip = inv.round() as u32;
            if recip > 1 && (inv - recip as f64).abs() < 0.1 {
                return Some(format!("1/{recip} s"));
            }
        }
        if (val - val.round()).abs() < 0.05 {
            Some(format!("{:.0} s", val.round()))
        } else {
            Some(format!("{} s", fmt_de_decimal(val, 1)))
        }
    }

    pub fn format_focal_length_de(&self) -> Option<String> {
        let (num, den) = self.focal_length?;
        if num == 0 || den == 0 {
            return None;
        }
        let val = num as f64 / den as f64;
        if (val - val.round()).abs() < 0.05 {
            Some(format!("{:.0} mm", val.round()))
        } else {
            Some(format!("{} mm", fmt_de_decimal(val, 1)))
        }
    }

    /// Return populated German `(label, value)` rows ready for the Photos info pane.
    pub fn rows_de(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        if let Some(v) = self.camera_display() {
            out.push(("Kamera", v));
        }
        if let Some(v) = self.format_date_taken_de() {
            out.push(("Aufnahme", v));
        }
        if let Some(v) = self.format_exposure_time_de() {
            out.push(("Belichtung", v));
        }
        if let Some(v) = self.format_f_number_de() {
            out.push(("Blende", v));
        }
        if let Some(v) = self.format_iso() {
            out.push(("ISO", v));
        }
        if let Some(v) = self.format_focal_length_de() {
            out.push(("Brennweite", v));
        }
        out
    }
}

/// Returns `true` for image file extensions supported by the image viewer.
/// Comparison is ASCII case-insensitive and ignores any leading dot.
pub fn is_viewable_image_ext(ext: &str) -> bool {
    let clean = ext.trim_start_matches('.');
    matches!(
        clean.to_ascii_lowercase().as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "jfif"
            | "bmp"
            | "gif"
            | "webp"
            | "tif"
            | "tiff"
            | "ico"
            | "heic"
            | "heif"
            | "avif"
            | "jxl"
            | "wdp"
            | "hdp"
            | "jxr"
    )
}

/// Clean human-readable format label for an image extension.
pub fn image_format_label(ext: &str) -> String {
    match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
        "png" => "PNG".to_string(),
        "jpg" | "jpeg" | "jfif" => "JPEG".to_string(),
        "webp" => "WebP".to_string(),
        "bmp" => "BMP".to_string(),
        "gif" => "GIF".to_string(),
        "tif" | "tiff" => "TIFF".to_string(),
        "ico" => "ICO".to_string(),
        "heic" | "heif" => "HEIC".to_string(),
        "avif" => "AVIF".to_string(),
        "jxl" => "JPEG XL".to_string(),
        "wdp" | "hdp" | "jxr" => "JPEG XR".to_string(),
        other if !other.is_empty() => other.to_ascii_uppercase(),
        _ => "Image".to_string(),
    }
}

// ---------------------------------------------------------------------------------------------
// Fast portable full-resolution PNG decoder
// ---------------------------------------------------------------------------------------------

fn be32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// Decode a standard 8-bit RGB or RGBA non-interlaced PNG directly into a full-resolution
/// `DecodedImage` without COM/WIC overhead.
///
/// Returns `None` for anything outside the fast path (ICC profiles, `cICP`, `tRNS`, 16-bit,
/// palette, grayscale, interlaced, oversized, or damaged files) so callers can fall back to WIC.
pub fn decode_png_full(bytes: &[u8]) -> Option<DecodedImage> {
    if bytes.is_empty() || bytes.len() as u64 > MAX_FILE_BYTES {
        return None;
    }
    if bytes.get(..8)? != PNG_SIGNATURE || be32(bytes, 8)? != 13 || bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    let w = be32(bytes, 16)?;
    let h = be32(bytes, 20)?;
    let depth = *bytes.get(24)?;
    let color = *bytes.get(25)?;
    let compression = *bytes.get(26)?;
    let filter = *bytes.get(27)?;
    let interlace = *bytes.get(28)?;
    if depth != 8 || compression != 0 || filter != 0 || interlace != 0 {
        return None;
    }
    if w == 0
        || h == 0
        || w > MAX_DIMENSION
        || h > MAX_DIMENSION
        || u64::from(w) * u64::from(h) > MAX_PIXELS
    {
        return None;
    }
    if !matches!(color, 2 | 6) {
        return None;
    }

    let mut idat = Vec::new();
    let mut pos = 33usize;
    let mut idat_over = false;
    let mut iend = false;
    while pos + 12 <= bytes.len() {
        let len = be32(bytes, pos)? as usize;
        let kind = bytes.get(pos + 4..pos + 8)?;
        let body = pos + 8;
        let end = body.checked_add(len)?;
        if end.checked_add(4)? > bytes.len() {
            return None;
        }
        match kind {
            b"IDAT" => {
                if idat_over {
                    return None;
                }
                idat.push((body, end));
            }
            b"iCCP" | b"cICP" | b"tRNS" => return None,
            b"IEND" => {
                iend = true;
                break;
            }
            _ => idat_over |= !idat.is_empty(),
        }
        pos = end + 4;
    }
    if !iend || idat.is_empty() {
        return None;
    }

    match color {
        2 => decode_png_rows::<3>(bytes, &idat, w, h),
        6 => decode_png_rows::<4>(bytes, &idat, w, h),
        _ => None,
    }
}

fn decode_png_rows<const BPP: usize>(
    data: &[u8],
    idat: &[(usize, usize)],
    w: u32,
    h: u32,
) -> Option<DecodedImage> {
    let src_w = w as usize;
    let src_h = h as usize;
    let total_pixels = src_w.checked_mul(src_h)?;
    let row_bytes = src_w.checked_mul(BPP)?;
    let row_len = row_bytes.checked_add(1)?;

    let capacity = PNG_WINDOW
        .checked_add(row_len)?
        .checked_add(PNG_INFLATE_CHUNK)?;
    let mut inflate = vec![0u8; capacity];
    let mut cur = vec![0u8; row_bytes];
    let mut prev = vec![0u8; row_bytes];
    let mut bgra = Vec::with_capacity(total_pixels);
    let mut opaque = true;

    let mut decoder = Decompressor::new();
    decoder.ignore_adler32();
    let mut filled = 0usize;
    let mut row_start = 0usize;
    let mut rows_done = 0usize;
    let mut chunk = 0usize;
    let mut chunk_pos = 0usize;
    let mut stalled = 0u32;

    while rows_done < src_h {
        if filled == inflate.len() {
            let keep_from = row_start.min(filled.saturating_sub(PNG_WINDOW));
            inflate.copy_within(keep_from..filled, 0);
            filled -= keep_from;
            row_start -= keep_from;
            if filled == inflate.len() {
                return None;
            }
        }
        let (input, last) = match idat.get(chunk) {
            Some(&(start, end)) => (data.get(start + chunk_pos..end)?, chunk + 1 == idat.len()),
            None => (&[][..], true),
        };
        let (used, produced) = decoder.read(input, &mut inflate, filled, last).ok()?;
        filled += produced;
        chunk_pos += used;
        if let Some(&(start, end)) = idat.get(chunk)
            && start + chunk_pos >= end
        {
            chunk += 1;
            chunk_pos = 0;
        }
        while rows_done < src_h && filled - row_start >= row_len {
            let line = &inflate[row_start..row_start + row_len];
            if !unfilter_png_row::<BPP>(line[0], &line[1..], &prev, &mut cur) {
                return None;
            }
            if BPP == 3 {
                for px in cur.as_chunks::<3>().0 {
                    bgra.push(u32::from_le_bytes([px[2], px[1], px[0], 255]));
                }
            } else {
                for px in cur.as_chunks::<4>().0 {
                    let a = px[3];
                    if a == 255 {
                        bgra.push(u32::from_le_bytes([px[2], px[1], px[0], 255]));
                    } else if a == 0 {
                        opaque = false;
                        bgra.push(0);
                    } else {
                        opaque = false;
                        let au = u32::from(a);
                        let r = ((u32::from(px[0]) * au + 127) / 255) as u8;
                        let g = ((u32::from(px[1]) * au + 127) / 255) as u8;
                        let b = ((u32::from(px[2]) * au + 127) / 255) as u8;
                        bgra.push(u32::from_le_bytes([b, g, r, a]));
                    }
                }
            }
            std::mem::swap(&mut cur, &mut prev);
            row_start += row_len;
            rows_done += 1;
        }
        if rows_done < src_h {
            if decoder.is_done() {
                return None;
            }
            if used == 0 && produced == 0 {
                stalled += 1;
                if stalled > 2 {
                    return None;
                }
            } else {
                stalled = 0;
            }
        }
    }

    Some(DecodedImage {
        width: w,
        height: h,
        bgra,
        opaque,
        format_label: "PNG".to_string(),
    })
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (i16::from(a), i16::from(b), i16::from(c));
    let p = ia + ib - ic;
    let (pa, pb, pc) = ((p - ia).abs(), (p - ib).abs(), (p - ic).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn unfilter_png_row<const BPP: usize>(kind: u8, src: &[u8], prev: &[u8], cur: &mut [u8]) -> bool {
    debug_assert!(src.len() == cur.len() && prev.len() == cur.len());
    match kind {
        0 => cur.copy_from_slice(src),
        1 => {
            let mut left = [0u8; BPP];
            for (s, c) in src
                .as_chunks::<BPP>()
                .0
                .iter()
                .zip(cur.as_chunks_mut::<BPP>().0)
            {
                for k in 0..BPP {
                    left[k] = s[k].wrapping_add(left[k]);
                    c[k] = left[k];
                }
            }
        }
        2 => {
            for ((c, s), p) in cur.iter_mut().zip(src).zip(prev) {
                *c = s.wrapping_add(*p);
            }
        }
        3 => {
            let mut left = [0u8; BPP];
            for ((s, p), c) in src
                .as_chunks::<BPP>()
                .0
                .iter()
                .zip(prev.as_chunks::<BPP>().0)
                .zip(cur.as_chunks_mut::<BPP>().0)
            {
                for k in 0..BPP {
                    let avg = ((u16::from(left[k]) + u16::from(p[k])) >> 1) as u8;
                    left[k] = s[k].wrapping_add(avg);
                    c[k] = left[k];
                }
            }
        }
        4 => {
            let mut left = [0u8; BPP];
            let mut up_left = [0u8; BPP];
            for ((s, p), c) in src
                .as_chunks::<BPP>()
                .0
                .iter()
                .zip(prev.as_chunks::<BPP>().0)
                .zip(cur.as_chunks_mut::<BPP>().0)
            {
                for k in 0..BPP {
                    left[k] = s[k].wrapping_add(paeth(left[k], p[k], up_left[k]));
                    up_left[k] = p[k];
                    c[k] = left[k];
                }
            }
        }
        _ => return false,
    }
    true
}

// ---------------------------------------------------------------------------------------------
// Viewport blitter and resampling
// ---------------------------------------------------------------------------------------------

const CHECKER_DARK: u32 = 0xff1e_1e1e;
const CHECKER_LIGHT: u32 = 0xff28_2828;

#[inline]
fn background_pixel(x: i32, y: i32, checker_bg: bool, bg_rgb: u32) -> u32 {
    if checker_bg {
        if ((x >> 3) ^ (y >> 3)) & 1 == 0 {
            CHECKER_DARK
        } else {
            CHECKER_LIGHT
        }
    } else {
        bg_rgb | 0xff00_0000
    }
}

#[inline]
fn composite_over(src: u32, bg: u32) -> u32 {
    let sa = (src >> 24) & 0xff;
    if sa == 255 {
        return src;
    }
    if sa == 0 {
        return bg | 0xff00_0000;
    }
    let inv = 255 - sa;
    let blend = |sc: u32, bc: u32| (sc + (bc * inv + 127) / 255).min(255);
    let r = blend((src >> 16) & 0xff, (bg >> 16) & 0xff);
    let g = blend((src >> 8) & 0xff, (bg >> 8) & 0xff);
    let b = blend(src & 0xff, bg & 0xff);
    0xff00_0000 | (r << 16) | (g << 8) | b
}

#[inline]
fn sample_bilinear(src: &[u32], src_w: usize, src_h: usize, sx: f64, sy: f64) -> u32 {
    let max_x = (src_w - 1) as f64;
    let max_y = (src_h - 1) as f64;
    let cx = sx.clamp(0.0, max_x);
    let cy = sy.clamp(0.0, max_y);
    let x0 = cx.floor() as usize;
    let y0 = cy.floor() as usize;
    let x1 = (x0 + 1).min(src_w - 1);
    let y1 = (y0 + 1).min(src_h - 1);
    let fx = cx - x0 as f64;
    let fy = cy - y0 as f64;

    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;

    let p00 = src[y0 * src_w + x0];
    let p10 = src[y0 * src_w + x1];
    let p01 = src[y1 * src_w + x0];
    let p11 = src[y1 * src_w + x1];

    let interp = |shift: u32| -> u32 {
        let c00 = ((p00 >> shift) & 0xff) as f64;
        let c10 = ((p10 >> shift) & 0xff) as f64;
        let c01 = ((p01 >> shift) & 0xff) as f64;
        let c11 = ((p11 >> shift) & 0xff) as f64;
        let val = c00 * w00 + c10 * w10 + c01 * w01 + c11 * w11;
        (val + 0.5).clamp(0.0, 255.0) as u32
    };

    (interp(24) << 24) | (interp(16) << 16) | (interp(8) << 8) | interp(0)
}

#[inline]
fn sample_area_box(
    src: &[u32],
    src_w: usize,
    src_h: usize,
    fx0: f64,
    fy0: f64,
    fx1: f64,
    fy1: f64,
) -> u32 {
    let x_start = (fx0.floor() as usize).min(src_w);
    let x_end = (fx1.ceil() as usize).min(src_w);
    let y_start = (fy0.floor() as usize).min(src_h);
    let y_end = (fy1.ceil() as usize).min(src_h);
    if x_start >= x_end || y_start >= y_end {
        return 0;
    }

    let mut sa = 0.0f64;
    let mut sr = 0.0f64;
    let mut sg = 0.0f64;
    let mut sb = 0.0f64;
    let mut total_w = 0.0f64;

    for sy in y_start..y_end {
        let wy = fy1.min((sy + 1) as f64) - fy0.max(sy as f64);
        if wy <= 0.0 {
            continue;
        }
        let row = &src[sy * src_w..(sy + 1) * src_w];
        for (sx, &px) in row.iter().enumerate().take(x_end).skip(x_start) {
            let wx = fx1.min((sx + 1) as f64) - fx0.max(sx as f64);
            if wx <= 0.0 {
                continue;
            }
            let w = wx * wy;
            total_w += w;
            sa += ((px >> 24) & 0xff) as f64 * w;
            sr += ((px >> 16) & 0xff) as f64 * w;
            sg += ((px >> 8) & 0xff) as f64 * w;
            sb += (px & 0xff) as f64 * w;
        }
    }

    if total_w <= 0.0 {
        return 0;
    }
    let inv = 1.0 / total_w;
    let a = (sa * inv + 0.5).clamp(0.0, 255.0) as u32;
    let r = (sr * inv + 0.5).clamp(0.0, 255.0) as u32;
    let g = (sg * inv + 0.5).clamp(0.0, 255.0) as u32;
    let b = (sb * inv + 0.5).clamp(0.0, 255.0) as u32;
    (a << 24) | (r << 16) | (g << 8) | b
}

/// Blit `img` onto a top-down `0xAARRGGBB` destination buffer `(dst_w, dst_h)` clipped to
/// `(clip_x0, clip_y0, clip_x1, clip_y1)`.
///
/// Quality policy:
/// - `(scale - 1.0).abs() <= 1e-4`: exact 1:1 pixel copy / alpha composite.
/// - `scale >= 2.0`: crisp nearest-neighbor pixel grid.
/// - `0.5 <= scale < 2.0`: smooth bilinear interpolation on premultiplied pixels.
/// - `scale < 0.5`: area-averaged box downscale to prevent aliasing and shimmer.
///
/// When `!img.opaque` and `checker_bg` is `true`, transparent pixels composite over a dark
/// 8x8 checkerboard (`#1e1e1e` / `#282828`); otherwise they composite over `bg_rgb`.
/// Fully bounds-checked against negative offsets, extreme zoom, and empty clip rects.
#[allow(clippy::too_many_arguments)]
pub fn blit_image_viewport(
    dst: &mut [u32],
    dst_w: i32,
    dst_h: i32,
    img: &DecodedImage,
    clip: (i32, i32, i32, i32),
    scale: f64,
    offset_x: f64,
    offset_y: f64,
    checker_bg: bool,
    bg_rgb: u32,
) {
    if dst_w <= 0
        || dst_h <= 0
        || img.width == 0
        || img.height == 0
        || !scale.is_finite()
        || scale <= 0.0
        || !offset_x.is_finite()
        || !offset_y.is_finite()
    {
        return;
    }

    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let Some(dst_pixels) = dw.checked_mul(dh) else {
        return;
    };
    if dst.len() < dst_pixels {
        return;
    }

    let src_w = img.width as usize;
    let src_h = img.height as usize;
    let Some(src_pixels) = src_w.checked_mul(src_h) else {
        return;
    };
    if img.bgra.len() < src_pixels {
        return;
    }

    let (clip_x0, clip_y0, clip_x1, clip_y1) = clip;
    let cx0 = clip_x0.max(0);
    let cy0 = clip_y0.max(0);
    let cx1 = clip_x1.min(dst_w);
    let cy1 = clip_y1.min(dst_h);
    if cx0 >= cx1 || cy0 >= cy1 {
        return;
    }

    let img_right = offset_x + src_w as f64 * scale;
    let img_bottom = offset_y + src_h as f64 * scale;
    if img_right <= cx0 as f64
        || img_bottom <= cy0 as f64
        || offset_x >= cx1 as f64
        || offset_y >= cy1 as f64
    {
        return;
    }

    let x0 = offset_x.floor().clamp(cx0 as f64, cx1 as f64) as i32;
    let y0 = offset_y.floor().clamp(cy0 as f64, cy1 as f64) as i32;
    let x1 = img_right.ceil().clamp(cx0 as f64, cx1 as f64) as i32;
    let y1 = img_bottom.ceil().clamp(cy0 as f64, cy1 as f64) as i32;
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    let opaque = img.opaque;
    let src = &img.bgra[..src_pixels];

    if (scale - 1.0).abs() <= 1e-4 {
        let ox = offset_x.round() as i64;
        let oy = offset_y.round() as i64;
        for dy in y0..y1 {
            let sy = dy as i64 - oy;
            if sy < 0 || sy >= src_h as i64 {
                continue;
            }
            let src_row = &src[sy as usize * src_w..(sy as usize + 1) * src_w];
            let dst_row = &mut dst[dy as usize * dw..(dy as usize + 1) * dw];
            for dx in x0..x1 {
                let sx = dx as i64 - ox;
                if sx < 0 || sx >= src_w as i64 {
                    continue;
                }
                let px = src_row[sx as usize];
                dst_row[dx as usize] = if opaque {
                    px | 0xff00_0000
                } else {
                    composite_over(px, background_pixel(dx, dy, checker_bg, bg_rgb))
                };
            }
        }
        return;
    }

    let inv_scale = 1.0 / scale;
    if scale >= 2.0 {
        for dy in y0..y1 {
            let sy_f = (dy as f64 + 0.5 - offset_y) * inv_scale;
            if sy_f < 0.0 || sy_f >= src_h as f64 {
                continue;
            }
            let sy = sy_f.floor() as usize;
            let src_row = &src[sy * src_w..(sy + 1) * src_w];
            let dst_row = &mut dst[dy as usize * dw..(dy as usize + 1) * dw];
            for dx in x0..x1 {
                let sx_f = (dx as f64 + 0.5 - offset_x) * inv_scale;
                if sx_f < 0.0 || sx_f >= src_w as f64 {
                    continue;
                }
                let px = src_row[sx_f.floor() as usize];
                dst_row[dx as usize] = if opaque {
                    px | 0xff00_0000
                } else {
                    composite_over(px, background_pixel(dx, dy, checker_bg, bg_rgb))
                };
            }
        }
        return;
    }

    if scale < 0.5 {
        let src_w_f = src_w as f64;
        let src_h_f = src_h as f64;
        for dy in y0..y1 {
            let fy0 = ((dy as f64 - offset_y) * inv_scale).clamp(0.0, src_h_f);
            let fy1 = ((dy as f64 + 1.0 - offset_y) * inv_scale).clamp(0.0, src_h_f);
            if fy1 <= fy0 {
                continue;
            }
            let dst_row = &mut dst[dy as usize * dw..(dy as usize + 1) * dw];
            for dx in x0..x1 {
                let fx0 = ((dx as f64 - offset_x) * inv_scale).clamp(0.0, src_w_f);
                let fx1 = ((dx as f64 + 1.0 - offset_x) * inv_scale).clamp(0.0, src_w_f);
                if fx1 <= fx0 {
                    continue;
                }
                let px = sample_area_box(src, src_w, src_h, fx0, fy0, fx1, fy1);
                dst_row[dx as usize] = if opaque {
                    px | 0xff00_0000
                } else {
                    composite_over(px, background_pixel(dx, dy, checker_bg, bg_rgb))
                };
            }
        }
        return;
    }

    // 0.5 <= scale < 2.0 (excluding ~1.0): smooth bilinear interpolation.
    for dy in y0..y1 {
        let edge_y = dy as f64 + 0.5;
        if edge_y < offset_y || edge_y >= img_bottom {
            continue;
        }
        let sy = (edge_y - offset_y) * inv_scale - 0.5;
        let dst_row = &mut dst[dy as usize * dw..(dy as usize + 1) * dw];
        for dx in x0..x1 {
            let edge_x = dx as f64 + 0.5;
            if edge_x < offset_x || edge_x >= img_right {
                continue;
            }
            let sx = (edge_x - offset_x) * inv_scale - 0.5;
            let px = sample_bilinear(src, src_w, src_h, sx, sy);
            dst_row[dx as usize] = if opaque {
                px | 0xff00_0000
            } else {
                composite_over(px, background_pixel(dx, dy, checker_bg, bg_rgb))
            };
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Windows-only decoding, clipboard, wallpaper, and Open With helpers
// ---------------------------------------------------------------------------------------------

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use std::{fs::File, io::Read, os::windows::ffi::OsStrExt, path::Path};

    use windows::{
        Win32::{
            Foundation::{
                ERROR_CANCELLED, GENERIC_READ, GlobalFree, HANDLE, HWND, RPC_E_CHANGED_MODE,
                S_FALSE,
            },
            Graphics::{
                Gdi::{BI_RGB, BITMAPINFOHEADER},
                Imaging::{
                    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource,
                    IWICImagingFactory, IWICMetadataQueryReader, WICBitmapDitherTypeNone,
                    WICBitmapPaletteTypeCustom, WICBitmapTransformFlipHorizontal,
                    WICBitmapTransformFlipVertical, WICBitmapTransformOptions,
                    WICBitmapTransformRotate90, WICBitmapTransformRotate180,
                    WICBitmapTransformRotate270, WICDecodeMetadataCacheOnDemand,
                },
            },
            System::{
                Com::{
                    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance,
                    CoInitializeEx, CoUninitialize,
                    StructuredStorage::{
                        PROPVARIANT, PropVariantClear, PropVariantToString, PropVariantToUInt32,
                        PropVariantToUInt64,
                    },
                },
                DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
                Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
                Ole::CF_DIB,
            },
            UI::{
                Shell::{
                    OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OPENASINFO, SHOpenWithDialog, ShellExecuteW,
                },
                WindowsAndMessaging::{
                    SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SW_SHOWNORMAL,
                    SystemParametersInfoW,
                },
            },
        },
        core::{HRESULT, Interface, PCWSTR, w},
    };

    /// RAII guard that uninitializes COM only if this scope initialized it.
    struct ComGuard(bool);

    impl ComGuard {
        fn init_sta() -> Result<Self, String> {
            // SAFETY: initializes COM on the calling thread; paired with CoUninitialize only when
            // initialization succeeded with S_OK or S_FALSE.
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            if hr == HRESULT(0) || hr == S_FALSE {
                Ok(Self(true))
            } else if hr == RPC_E_CHANGED_MODE {
                Ok(Self(false))
            } else {
                Err(format!("CoInitializeEx failed: {hr:?}"))
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: matches a successful CoInitializeEx on this thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    /// RAII guard ensuring an opened clipboard handle is always closed.
    struct ClipboardGuard;

    impl ClipboardGuard {
        fn open(hwnd: Option<HWND>) -> Result<Self, String> {
            // SAFETY: opening the clipboard for the current thread with an optional valid HWND.
            unsafe { OpenClipboard(hwnd) }.map_err(|e| format!("OpenClipboard failed: {e}"))?;
            Ok(Self)
        }
    }

    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            // SAFETY: matches a successful OpenClipboard on this thread.
            let _ = unsafe { CloseClipboard() };
        }
    }

    fn path_to_wide(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn read_pv_u32(reader: &IWICMetadataQueryReader, query: PCWSTR) -> Option<u32> {
        // SAFETY: `reader` is valid and `query` is a static NUL-terminated UTF-16 literal.
        unsafe {
            let mut pv = PROPVARIANT::default();
            if reader.GetMetadataByName(query, &mut pv).is_err() {
                return None;
            }
            let parsed = PropVariantToUInt32(&pv).ok();
            let _ = PropVariantClear(&mut pv);
            parsed
        }
    }

    fn read_pv_rational(reader: &IWICMetadataQueryReader, query: PCWSTR) -> Option<(u32, u32)> {
        // SAFETY: `reader` is valid and `query` is a static NUL-terminated UTF-16 literal.
        unsafe {
            let mut pv = PROPVARIANT::default();
            if reader.GetMetadataByName(query, &mut pv).is_err() {
                return None;
            }
            let raw = PropVariantToUInt64(&pv).ok();
            let _ = PropVariantClear(&mut pv);
            raw.map(|v| {
                let num = (v & 0xffff_ffff) as u32;
                let den = (v >> 32) as u32;
                (num, den)
            })
            .filter(|&(n, d)| n > 0 && d > 0)
        }
    }

    fn read_pv_string(reader: &IWICMetadataQueryReader, query: PCWSTR) -> Option<String> {
        // SAFETY: `reader` is valid, `query` is a static NUL-terminated UTF-16 literal,
        // and `buf` is a local stack buffer of 256 UTF-16 code units.
        unsafe {
            let mut pv = PROPVARIANT::default();
            if reader.GetMetadataByName(query, &mut pv).is_err() {
                return None;
            }
            let mut buf = [0u16; 256];
            let ok = PropVariantToString(&pv, &mut buf).is_ok();
            let _ = PropVariantClear(&mut pv);
            if !ok {
                return None;
            }
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
            if s.is_empty() { None } else { Some(s) }
        }
    }

    fn read_exif_orientation(reader: &IWICMetadataQueryReader) -> Option<u32> {
        for query in [w!("/app1/ifd/{ushort=274}"), w!("/xmp/tiff:Orientation")] {
            if let Some(n @ 2..=8) = read_pv_u32(reader, query) {
                return Some(n);
            }
        }
        None
    }

    /// Read EXIF camera and capture metadata from `path` via WIC.
    /// Returns `ExifMetadata::default()` gracefully when the format or file has no EXIF tags.
    pub fn read_exif_metadata(path: &Path) -> ExifMetadata {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !matches!(
            ext.as_str(),
            "jpg" | "jpeg" | "jfif" | "tif" | "tiff" | "heic" | "heif" | "webp" | "avif"
        ) {
            return ExifMetadata::default();
        }
        let Ok(_com) = ComGuard::init_sta() else {
            return ExifMetadata::default();
        };
        // SAFETY: COM is initialized on this thread; CLSID_WICImagingFactory uses
        // ThreadingModel=Both.
        let Ok(wic): Result<IWICImagingFactory, _> =
            (unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) })
        else {
            return ExifMetadata::default();
        };
        let wide = path_to_wide(path);
        // SAFETY: `wic` is live on this thread and `wide` is NUL-terminated.
        let Ok(decoder) = (unsafe {
            wic.CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
        }) else {
            return ExifMetadata::default();
        };
        // SAFETY: valid decoder interface.
        let Ok(frame) = (unsafe { decoder.GetFrame(0) }) else {
            return ExifMetadata::default();
        };
        // SAFETY: valid frame interface.
        let Ok(reader) = (unsafe { frame.GetMetadataQueryReader() }) else {
            return ExifMetadata::default();
        };

        ExifMetadata {
            camera_make: read_pv_string(&reader, w!("/app1/ifd/{ushort=271}")),
            camera_model: read_pv_string(&reader, w!("/app1/ifd/{ushort=272}")),
            date_taken: read_pv_string(&reader, w!("/app1/ifd/exif/{ushort=36867}")),
            iso: read_pv_u32(&reader, w!("/app1/ifd/exif/{ushort=34855}")),
            exposure_time: read_pv_rational(&reader, w!("/app1/ifd/exif/{ushort=33434}")),
            f_number: read_pv_rational(&reader, w!("/app1/ifd/exif/{ushort=33437}")),
            focal_length: read_pv_rational(&reader, w!("/app1/ifd/exif/{ushort=37386}")),
        }
    }

    /// Decode all frames of an animated GIF (with disposal compositing and per-frame delays).
    /// Returns `Ok(None)` when the GIF contains 0 or 1 frames or is not an animated GIF.
    pub fn decode_gif_frames(path: &Path) -> Result<Option<Vec<AnimatedFrame>>, String> {
        let meta = std::fs::metadata(path).map_err(|e| format!("Failed to stat GIF: {e}"))?;
        if meta.len() == 0 || meta.len() > MAX_FILE_BYTES {
            return Ok(None);
        }
        let _com = ComGuard::init_sta()?;
        // SAFETY: COM is initialized on this thread.
        let wic: IWICImagingFactory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| format!("Failed to create WIC factory: {e}"))?;

        let wide = path_to_wide(path);
        // SAFETY: `wic` is live and `wide` is NUL-terminated.
        let decoder = unsafe {
            wic.CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
        }
        .map_err(|e| format!("WIC could not open GIF: {e}"))?;

        // SAFETY: valid decoder interface.
        let raw_count = unsafe { decoder.GetFrameCount() }.unwrap_or(1);
        if raw_count <= 1 {
            return Ok(None);
        }

        // SAFETY: valid decoder interface.
        let (canvas_w, canvas_h) = match unsafe { decoder.GetMetadataQueryReader() } {
            Ok(meta_reader) => {
                let cw = read_pv_u32(&meta_reader, w!("/logscrdesc/Width")).unwrap_or(0);
                let ch = read_pv_u32(&meta_reader, w!("/logscrdesc/Height")).unwrap_or(0);
                (cw, ch)
            }
            Err(_) => (0, 0),
        };

        let (mut cw, mut ch) = (canvas_w, canvas_h);
        if cw == 0 || ch == 0 {
            // SAFETY: frame 0 exists because `raw_count > 1`.
            let f0 = unsafe { decoder.GetFrame(0) }
                .map_err(|e| format!("WIC GetFrame(0) failed: {e}"))?;
            // SAFETY: valid frame interface with initialized out parameters.
            unsafe { f0.GetSize(&mut cw, &mut ch) }
                .map_err(|e| format!("WIC GetSize failed: {e}"))?;
        }
        if cw == 0
            || ch == 0
            || cw > MAX_DIMENSION
            || ch > MAX_DIMENSION
            || u64::from(cw) * u64::from(ch) > MAX_PIXELS
        {
            return Err(format!("GIF dimensions {cw}x{ch} exceed safety limits"));
        }

        let frame_bytes = (cw as usize)
            .checked_mul(ch as usize)
            .and_then(|p| p.checked_mul(4))
            .ok_or_else(|| "GIF frame buffer overflow".to_string())?;
        if frame_bytes == 0 || frame_bytes > MAX_GIF_BYTES {
            return Ok(None);
        }
        let max_by_mem = (MAX_GIF_BYTES / frame_bytes).max(1) as u32;
        let count = raw_count.min(MAX_GIF_FRAMES).min(max_by_mem);

        let cw_u = cw as usize;
        let ch_u = ch as usize;
        let mut comp = vec![0u32; cw_u * ch_u];
        let mut frames = Vec::with_capacity(count as usize);

        for i in 0..count {
            // SAFETY: valid decoder interface and `i < count <= raw_count`.
            let frame = unsafe { decoder.GetFrame(i) }
                .map_err(|e| format!("WIC GetFrame({i}) failed: {e}"))?;

            let (mut left, mut top, mut delay_cs, mut disposal) = (0u32, 0u32, 10u32, 0u32);
            // SAFETY: valid frame interface.
            if let Ok(q) = unsafe { frame.GetMetadataQueryReader() } {
                left = read_pv_u32(&q, w!("/imgdesc/Left")).unwrap_or(0);
                top = read_pv_u32(&q, w!("/imgdesc/Top")).unwrap_or(0);
                delay_cs = read_pv_u32(&q, w!("/grctlext/Delay")).unwrap_or(10);
                disposal = read_pv_u32(&q, w!("/grctlext/Disposal")).unwrap_or(0);
            }
            let delay_ms = clamp_gif_delay_ms(delay_cs);

            let prev_snapshot = if disposal == 3 {
                Some(comp.clone())
            } else {
                None
            };

            let src: IWICBitmapSource = frame
                .cast()
                .map_err(|e| format!("IWICBitmapSource cast failed: {e}"))?;
            let conv = convert_to_pbgra(&wic, &src)?;
            let (mut fw, mut fh) = (0u32, 0u32);
            // SAFETY: valid converted bitmap source.
            unsafe { conv.GetSize(&mut fw, &mut fh) }
                .map_err(|e| format!("WIC GetSize failed: {e}"))?;
            if fw == 0 || fh == 0 || fw > MAX_DIMENSION || fh > MAX_DIMENSION {
                continue;
            }
            let fw_u = fw as usize;
            let fh_u = fh as usize;
            let f_pixels = fw_u
                .checked_mul(fh_u)
                .ok_or_else(|| "GIF sub-frame overflow".to_string())?;
            let mut sub = vec![0u32; f_pixels];
            let sub_byte_len = f_pixels
                .checked_mul(4)
                .ok_or_else(|| "GIF sub-frame byte overflow".to_string())?;
            // SAFETY: `sub` holds `fw * fh * 4` contiguous writable bytes.
            let sub_bytes = unsafe {
                std::slice::from_raw_parts_mut(sub.as_mut_ptr().cast::<u8>(), sub_byte_len)
            };
            // SAFETY: `conv` is 32bppPBGRA matching `sub_bytes`.
            unsafe { conv.CopyPixels(std::ptr::null(), fw * 4, sub_bytes) }
                .map_err(|e| format!("WIC CopyPixels failed: {e}"))?;

            let ox = left as usize;
            let oy = top as usize;
            for sy in 0..fh_u {
                let dy = oy + sy;
                if dy >= ch_u {
                    break;
                }
                for sx in 0..fw_u {
                    let dx = ox + sx;
                    if dx >= cw_u {
                        break;
                    }
                    let px = sub[sy * fw_u + sx];
                    let sa = (px >> 24) & 0xff;
                    if sa == 255 {
                        comp[dy * cw_u + dx] = px;
                    } else if sa > 0 {
                        let bg = comp[dy * cw_u + dx];
                        let inv = 255 - sa;
                        let r = ((px >> 16) & 0xff) + (((bg >> 16) & 0xff) * inv + 127) / 255;
                        let g = ((px >> 8) & 0xff) + (((bg >> 8) & 0xff) * inv + 127) / 255;
                        let b = (px & 0xff) + ((bg & 0xff) * inv + 127) / 255;
                        let a = sa + (((bg >> 24) & 0xff) * inv + 127) / 255;
                        comp[dy * cw_u + dx] = (a.min(255) << 24)
                            | (r.min(255) << 16)
                            | (g.min(255) << 8)
                            | b.min(255);
                    }
                }
            }

            let opaque = comp.iter().all(|&px| (px >> 24) == 255);
            frames.push(AnimatedFrame {
                image: DecodedImage {
                    width: cw,
                    height: ch,
                    bgra: comp.clone(),
                    opaque,
                    format_label: "GIF".to_string(),
                },
                delay_ms,
            });

            match disposal {
                2 => {
                    for sy in 0..fh_u {
                        let dy = oy + sy;
                        if dy >= ch_u {
                            break;
                        }
                        for sx in 0..fw_u {
                            let dx = ox + sx;
                            if dx >= cw_u {
                                break;
                            }
                            comp[dy * cw_u + dx] = 0;
                        }
                    }
                }
                3 => {
                    if let Some(prev) = prev_snapshot {
                        comp = prev;
                    }
                }
                _ => {}
            }
        }

        if frames.len() <= 1 {
            Ok(None)
        } else {
            Ok(Some(frames))
        }
    }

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

    fn convert_to_pbgra(
        wic: &IWICImagingFactory,
        source: &IWICBitmapSource,
    ) -> Result<IWICBitmapSource, String> {
        // SAFETY: valid local WIC factory.
        let conv = unsafe { wic.CreateFormatConverter() }
            .map_err(|e| format!("CreateFormatConverter failed: {e}"))?;
        // SAFETY: valid converter and bitmap source on this thread.
        unsafe {
            conv.Initialize(
                source,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
        }
        .map_err(|e| format!("WIC format conversion failed: {e}"))?;
        conv.cast()
            .map_err(|e| format!("IWICBitmapSource cast failed: {e}"))
    }

    /// Decode an image at full resolution into a top-down premultiplied `DecodedImage`.
    ///
    /// Standard 8-bit RGB/RGBA non-interlaced PNGs take the zero-COM fast path via
    /// `decode_png_full`. All other formats (and PNGs outside the fast path) decode via WIC
    /// with EXIF orientation applied.
    pub fn decode_full_image(path: &Path) -> Result<DecodedImage, String> {
        let meta = std::fs::metadata(path).map_err(|e| format!("Failed to stat image: {e}"))?;
        if meta.len() == 0 {
            return Err("Image file is empty".to_string());
        }
        if meta.len() > MAX_FILE_BYTES {
            return Err(format!(
                "Image file exceeds {MAX_FILE_BYTES} byte limit ({} bytes)",
                meta.len()
            ));
        }

        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();

        if ext == "png" {
            let mut file = File::open(path).map_err(|e| format!("Failed to open PNG: {e}"))?;
            let mut buf = Vec::with_capacity(meta.len() as usize);
            file.read_to_end(&mut buf)
                .map_err(|e| format!("Failed to read PNG: {e}"))?;
            if let Some(decoded) = decode_png_full(&buf) {
                return Ok(decoded);
            }
        }

        let _com = ComGuard::init_sta()?;
        // SAFETY: COM is initialized on this thread; CLSID_WICImagingFactory uses
        // ThreadingModel=Both.
        let wic: IWICImagingFactory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| format!("Failed to create WIC factory: {e}"))?;

        let wide = path_to_wide(path);
        // SAFETY: `wic` is live on this thread and `wide` is NUL-terminated.
        let decoder = unsafe {
            wic.CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
        }
        .map_err(|e| format!("WIC could not open image: {e}"))?;

        // For multi-frame ICO files, pick the largest frame instead of a tiny 16x16 icon.
        let frame_index = if ext == "ico" {
            // SAFETY: valid decoder interface.
            let count = unsafe { decoder.GetFrameCount() }.unwrap_or(1);
            let mut best_idx = 0u32;
            let mut best_area = 0u64;
            for i in 0..count {
                // SAFETY: valid decoder interface and `i < count`.
                if let Ok(f) = unsafe { decoder.GetFrame(i) } {
                    let (mut fw, mut fh) = (0u32, 0u32);
                    // SAFETY: valid frame interface with initialized out parameters.
                    if unsafe { f.GetSize(&mut fw, &mut fh) }.is_ok() {
                        let area = u64::from(fw) * u64::from(fh);
                        if area > best_area {
                            best_area = area;
                            best_idx = i;
                        }
                    }
                }
            }
            best_idx
        } else {
            0
        };

        // SAFETY: valid decoder interface.
        let frame = unsafe { decoder.GetFrame(frame_index) }
            .map_err(|e| format!("WIC GetFrame failed: {e}"))?;

        let orientation = if matches!(
            ext.as_str(),
            "jpg" | "jpeg" | "jfif" | "tif" | "tiff" | "heic" | "heif" | "webp" | "avif"
        ) {
            // SAFETY: valid frame interface.
            unsafe { frame.GetMetadataQueryReader() }
                .ok()
                .and_then(|reader| read_exif_orientation(&reader))
        } else {
            None
        };

        let mut source: IWICBitmapSource = frame
            .cast()
            .map_err(|e| format!("IWICBitmapSource cast failed: {e}"))?;

        if let Some(opt) = orientation.and_then(exif_transform_option) {
            // SAFETY: valid local WIC factory.
            let rotator = unsafe { wic.CreateBitmapFlipRotator() }
                .map_err(|e| format!("CreateBitmapFlipRotator failed: {e}"))?;
            // SAFETY: valid rotator and bitmap source.
            unsafe { rotator.Initialize(&source, opt) }
                .map_err(|e| format!("EXIF orientation rotation failed: {e}"))?;
            source = rotator
                .cast()
                .map_err(|e| format!("IWICBitmapSource cast failed: {e}"))?;
        }

        source = convert_to_pbgra(&wic, &source)?;

        let (mut dw, mut dh) = (0u32, 0u32);
        // SAFETY: valid final bitmap source with initialized out parameters.
        unsafe { source.GetSize(&mut dw, &mut dh) }
            .map_err(|e| format!("WIC GetSize failed: {e}"))?;
        if dw == 0
            || dh == 0
            || dw > MAX_DIMENSION
            || dh > MAX_DIMENSION
            || u64::from(dw) * u64::from(dh) > MAX_PIXELS
        {
            return Err(format!("Image dimensions {dw}x{dh} exceed safety limits"));
        }

        let stride = dw
            .checked_mul(4)
            .ok_or_else(|| "Image stride overflow".to_string())?;
        let total = (dw as usize)
            .checked_mul(dh as usize)
            .ok_or_else(|| "Image pixel count overflow".to_string())?;
        let mut bgra = vec![0u32; total];
        let byte_len = total
            .checked_mul(4)
            .ok_or_else(|| "Image buffer size overflow".to_string())?;

        // SAFETY: `bgra` is a contiguous writable buffer of `dw * dh * 4` bytes matching
        // `GUID_WICPixelFormat32bppPBGRA` with `stride = dw * 4`.
        let buf =
            unsafe { std::slice::from_raw_parts_mut(bgra.as_mut_ptr().cast::<u8>(), byte_len) };
        // SAFETY: `source` is 32bppPBGRA and `buf` holds all `dh` scanlines of `stride` bytes.
        unsafe { source.CopyPixels(std::ptr::null(), stride, buf) }
            .map_err(|e| format!("WIC CopyPixels failed: {e}"))?;

        let force_opaque = matches!(ext.as_str(), "jpg" | "jpeg" | "jfif" | "bmp");
        if force_opaque {
            for px in &mut bgra {
                *px |= 0xff00_0000;
            }
        }
        let opaque = force_opaque || bgra.iter().all(|&px| (px >> 24) == 255);

        Ok(DecodedImage {
            width: dw,
            height: dh,
            bgra,
            opaque,
            format_label: image_format_label(&ext),
        })
    }

    /// Copy `img` onto the Windows clipboard as a bottom-up 32-bit `BI_RGB` `CF_DIB`.
    pub fn copy_image_to_clipboard(hwnd: Option<HWND>, img: &DecodedImage) -> Result<(), String> {
        let w = img.width as usize;
        let h = img.height as usize;
        let pixels = w
            .checked_mul(h)
            .ok_or_else(|| "Image dimensions overflow".to_string())?;
        if w == 0 || h == 0 || img.bgra.len() < pixels {
            return Err("Image buffer is empty or truncated".to_string());
        }

        let header_size = std::mem::size_of::<BITMAPINFOHEADER>();
        let pixel_bytes = pixels
            .checked_mul(4)
            .ok_or_else(|| "Clipboard pixel buffer overflow".to_string())?;
        let total_size = header_size
            .checked_add(pixel_bytes)
            .ok_or_else(|| "Clipboard allocation overflow".to_string())?;
        let pixel_bytes_u32 = u32::try_from(pixel_bytes)
            .map_err(|_| "Image is too large for CF_DIB clipboard format".to_string())?;

        let header = BITMAPINFOHEADER {
            biSize: header_size as u32,
            biWidth: img.width as i32,
            biHeight: img.height as i32, // Positive height = bottom-up DIB for widest app support.
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: pixel_bytes_u32,
            ..Default::default()
        };

        let _clip = ClipboardGuard::open(hwnd)?;
        // SAFETY: clipboard is open on this thread.
        unsafe { EmptyClipboard() }.map_err(|e| format!("EmptyClipboard failed: {e}"))?;

        // SAFETY: allocates a movable global block of `total_size` bytes.
        let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE, total_size) }
            .map_err(|e| format!("GlobalAlloc failed: {e}"))?;

        // SAFETY: locks the newly allocated block so we can write the header and bottom-up rows.
        let ptr = unsafe { GlobalLock(hmem) };
        if ptr.is_null() {
            // SAFETY: `hmem` was not transferred to the clipboard, so we must free it.
            let _ = unsafe { GlobalFree(Some(hmem)) };
            return Err("GlobalLock failed".to_string());
        }

        // SAFETY: `ptr` is valid for `total_size` bytes (`header_size + w * h * 4`).
        unsafe {
            std::ptr::copy_nonoverlapping(
                (&header as *const BITMAPINFOHEADER).cast::<u8>(),
                ptr.cast::<u8>(),
                header_size,
            );
            let dst_pixels = ptr.cast::<u8>().add(header_size);
            let row_bytes = w * 4;
            for y in 0..h {
                let src_y = h - 1 - y;
                let src_row = &img.bgra[src_y * w..(src_y + 1) * w];
                let dst_row =
                    std::slice::from_raw_parts_mut(dst_pixels.add(y * row_bytes), row_bytes);
                for (dst_px, &argb) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row) {
                    *dst_px = argb.to_le_bytes();
                }
                if !img.opaque {
                    crate::alpha::unpremultiply(dst_row);
                }
            }
            let _ = GlobalUnlock(hmem);
        }

        // SAFETY: clipboard is open and `hmem` is an unlocked GMEM_MOVEABLE block. On success,
        // Windows takes ownership of `hmem`.
        if let Err(e) = unsafe { SetClipboardData(u32::from(CF_DIB.0), Some(HANDLE(hmem.0))) } {
            // SAFETY: `SetClipboardData` failed, so we still own `hmem` and must free it.
            let _ = unsafe { GlobalFree(Some(hmem)) };
            return Err(format!("SetClipboardData failed: {e}"));
        }
        Ok(())
    }

    /// Set the current user's desktop wallpaper to `path` and persist/broadcast the change.
    pub fn set_desktop_wallpaper(path: &Path) -> Result<(), String> {
        let wide = path_to_wide(path);
        // SAFETY: `wide` is a NUL-terminated UTF-16 path valid for the duration of the call.
        unsafe {
            SystemParametersInfoW(
                SPI_SETDESKWALLPAPER,
                0,
                Some(wide.as_ptr().cast_mut().cast()),
                SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
            )
        }
        .map_err(|e| format!("SystemParametersInfoW failed: {e}"))
    }

    /// Open the native Windows "Open with" dialog for `path`.
    pub fn open_with_dialog(hwnd: HWND, path: &Path) -> Result<(), String> {
        let wide = path_to_wide(path);
        let info = OPENASINFO {
            pcszFile: PCWSTR(wide.as_ptr()),
            pcszClass: PCWSTR::null(),
            oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_EXEC,
        };
        // SAFETY: `hwnd` is a caller-owned window handle and `info.pcszFile` points to a
        // NUL-terminated UTF-16 string alive for the synchronous dialog call.
        match unsafe { SHOpenWithDialog(Some(hwnd), &info) } {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(()),
            Err(e) => Err(format!("SHOpenWithDialog failed: {e}")),
        }
    }

    /// Invoke the Windows shell `"print"` verb on `path`.
    pub fn print_image(hwnd: HWND, path: &Path) -> Result<(), String> {
        let wide = path_to_wide(path);
        // SAFETY: `hwnd` is valid and `wide` is a NUL-terminated UTF-16 path alive during the call.
        let res = unsafe {
            ShellExecuteW(
                Some(hwnd),
                w!("print"),
                PCWSTR(wide.as_ptr()),
                None,
                None,
                SW_SHOWNORMAL,
            )
        };
        if res.0 as isize > 32 {
            Ok(())
        } else {
            Err(format!("ShellExecuteW(print) failed: {}", res.0 as isize))
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Host unit tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_png(
        pixels: &[u8],
        w: usize,
        h: usize,
        color: png::ColorType,
        depth: png::BitDepth,
        filter: png::FilterType,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(color);
        enc.set_depth(depth);
        enc.set_filter(filter);
        enc.set_adaptive_filter(png::AdaptiveFilterType::NonAdaptive);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(pixels).unwrap();
        writer.finish().unwrap();
        out
    }

    fn make_pattern(w: usize, h: usize, bpp: usize, with_alpha: bool) -> Vec<u8> {
        let mut out = Vec::with_capacity(w * h * bpp);
        let mut seed = 0x1234_5678_9abc_def0u64;
        for y in 0..h {
            for x in 0..w {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let noise = (seed >> 24) as u8;
                out.push(((x * 255) / w.max(1)) as u8 ^ (noise & 7));
                out.push(((y * 255) / h.max(1)) as u8 ^ (noise & 15));
                out.push(((x * 7 + y * 13) & 0xff) as u8 ^ (noise & 31));
                if bpp == 4 {
                    let a = if with_alpha {
                        match (x + y) % 5 {
                            0 => 0,
                            1 => 64,
                            2 => 128,
                            3 => 192,
                            _ => 255,
                        }
                    } else {
                        255
                    };
                    out.push(a);
                }
            }
        }
        out
    }

    #[test]
    fn rotate_and_flip_exact_on_non_square() {
        let img = DecodedImage {
            width: 3,
            height: 2,
            bgra: vec![
                0xff00_0000,
                0xff00_0001,
                0xff00_0002,
                0xff00_0003,
                0xff00_0004,
                0xff00_0005,
            ],
            opaque: true,
            format_label: "PNG".to_string(),
        };
        assert_eq!(img.byte_len(), 6 * 4);

        let cw = img.rotate_90_cw();
        assert_eq!((cw.width, cw.height), (2, 3));
        assert_eq!(
            cw.bgra,
            vec![
                0xff00_0003,
                0xff00_0000,
                0xff00_0004,
                0xff00_0001,
                0xff00_0005,
                0xff00_0002,
            ]
        );
        assert_eq!(cw.format_label, "PNG");

        let back = cw.rotate_90_ccw();
        assert_eq!(back, img);

        let four = img
            .rotate_90_cw()
            .rotate_90_cw()
            .rotate_90_cw()
            .rotate_90_cw();
        assert_eq!(four, img);

        let ccw = img.rotate_90_ccw();
        assert_eq!((ccw.width, ccw.height), (2, 3));
        assert_eq!(
            ccw.bgra,
            vec![
                0xff00_0002,
                0xff00_0005,
                0xff00_0001,
                0xff00_0004,
                0xff00_0000,
                0xff00_0003,
            ]
        );

        let flipped = img.flip_horizontal();
        assert_eq!((flipped.width, flipped.height), (3, 2));
        assert_eq!(
            flipped.bgra,
            vec![
                0xff00_0002,
                0xff00_0001,
                0xff00_0000,
                0xff00_0005,
                0xff00_0004,
                0xff00_0003,
            ]
        );
        assert_eq!(flipped.flip_horizontal(), img);
    }

    #[test]
    fn decode_png_full_all_filters_rgb_and_rgba() {
        let filters = [
            png::FilterType::NoFilter,
            png::FilterType::Sub,
            png::FilterType::Up,
            png::FilterType::Avg,
            png::FilterType::Paeth,
        ];
        let (w, h) = (37, 29);

        for filter in filters {
            // RGB round-trip
            let rgb = make_pattern(w, h, 3, false);
            let encoded_rgb = encode_png(
                &rgb,
                w,
                h,
                png::ColorType::Rgb,
                png::BitDepth::Eight,
                filter,
            );
            let decoded_rgb =
                decode_png_full(&encoded_rgb).expect("RGB PNG should decode via fast path");
            assert_eq!(
                (decoded_rgb.width, decoded_rgb.height),
                (w as u32, h as u32)
            );
            assert!(decoded_rgb.opaque);
            assert_eq!(decoded_rgb.format_label, "PNG");
            for (i, px) in rgb.as_chunks::<3>().0.iter().enumerate() {
                let want = u32::from_le_bytes([px[2], px[1], px[0], 255]);
                assert_eq!(decoded_rgb.bgra[i], want, "RGB filter {filter:?} px {i}");
            }

            // RGBA with transparency round-trip (premultiplied alpha)
            let rgba = make_pattern(w, h, 4, true);
            let encoded_rgba = encode_png(
                &rgba,
                w,
                h,
                png::ColorType::Rgba,
                png::BitDepth::Eight,
                filter,
            );
            let decoded_rgba =
                decode_png_full(&encoded_rgba).expect("RGBA PNG should decode via fast path");
            assert_eq!(
                (decoded_rgba.width, decoded_rgba.height),
                (w as u32, h as u32)
            );
            assert!(!decoded_rgba.opaque);
            for (i, px) in rgba.as_chunks::<4>().0.iter().enumerate() {
                let a = u32::from(px[3]);
                let r = ((u32::from(px[0]) * a + 127) / 255) as u8;
                let g = ((u32::from(px[1]) * a + 127) / 255) as u8;
                let b = ((u32::from(px[2]) * a + 127) / 255) as u8;
                let want = u32::from_le_bytes([b, g, r, px[3]]);
                assert_eq!(decoded_rgba.bgra[i], want, "RGBA filter {filter:?} px {i}");
            }
        }
    }

    #[test]
    fn decode_png_full_rejects_outside_fast_path() {
        assert!(decode_png_full(&[]).is_none());
        assert!(decode_png_full(b"not a png file at all").is_none());

        // Truncated valid PNG
        let rgb = make_pattern(4, 4, 3, false);
        let valid = encode_png(
            &rgb,
            4,
            4,
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            png::FilterType::NoFilter,
        );
        assert!(decode_png_full(&valid[..valid.len() - 8]).is_none());

        // 16-bit RGB PNG
        let rgb16 = vec![0u8; 4 * 4 * 6];
        let enc16 = encode_png(
            &rgb16,
            4,
            4,
            png::ColorType::Rgb,
            png::BitDepth::Sixteen,
            png::FilterType::NoFilter,
        );
        assert!(decode_png_full(&enc16).is_none());

        // Grayscale PNG
        let gray = vec![128u8; 4 * 4];
        let enc_gray = encode_png(
            &gray,
            4,
            4,
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
            png::FilterType::NoFilter,
        );
        assert!(decode_png_full(&enc_gray).is_none());

        // Indexed palette PNG
        let mut pal = Vec::new();
        let mut enc = png::Encoder::new(&mut pal, 2, 2);
        enc.set_color(png::ColorType::Indexed);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_palette(vec![255, 0, 0, 0, 255, 0]);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&[0, 1, 1, 0]).unwrap();
        w.finish().unwrap();
        assert!(decode_png_full(&pal).is_none());
    }

    #[test]
    fn blit_1_to_1_exact_copy() {
        let img = DecodedImage {
            width: 2,
            height: 2,
            bgra: vec![0xffff_0000, 0xff00_ff00, 0xff00_00ff, 0xffff_ff00],
            opaque: true,
            format_label: "PNG".to_string(),
        };
        let mut dst = vec![0xff11_1111u32; 4 * 4];
        blit_image_viewport(&mut dst, 4, 4, &img, (0, 0, 4, 4), 1.0, 1.0, 1.0, false, 0);
        assert_eq!(dst[4 + 1], 0xffff_0000);
        assert_eq!(dst[4 + 2], 0xff00_ff00);
        assert_eq!(dst[2 * 4 + 1], 0xff00_00ff);
        assert_eq!(dst[2 * 4 + 2], 0xffff_ff00);
        assert_eq!(dst[0], 0xff11_1111);
    }

    #[test]
    fn blit_4x_nearest_upscale_stays_crisp() {
        let img = DecodedImage {
            width: 2,
            height: 1,
            bgra: vec![0xffff_0000, 0xff00_00ff],
            opaque: true,
            format_label: "PNG".to_string(),
        };
        let mut dst = vec![0u32; 8 * 4];
        blit_image_viewport(&mut dst, 8, 4, &img, (0, 0, 8, 4), 4.0, 0.0, 0.0, false, 0);
        for y in 0..4 {
            for x in 0..4 {
                assert_eq!(dst[y * 8 + x], 0xffff_0000);
            }
            for x in 4..8 {
                assert_eq!(dst[y * 8 + x], 0xff00_00ff);
            }
        }
    }

    #[test]
    fn blit_quarter_scale_area_averages_without_shimmer() {
        // 8x8 white image downscaled 0.25x to 2x2 must stay pure white.
        let white = DecodedImage {
            width: 8,
            height: 8,
            bgra: vec![0xffff_ffff; 64],
            opaque: true,
            format_label: "PNG".to_string(),
        };
        let mut dst = vec![0u32; 2 * 2];
        blit_image_viewport(
            &mut dst,
            2,
            2,
            &white,
            (0, 0, 2, 2),
            0.25,
            0.0,
            0.0,
            false,
            0,
        );
        assert_eq!(dst, vec![0xffff_ffff; 4]);

        // 4x4 checkerboard of black and white downscaled 0.25x to 1x1 averages to mid-gray.
        let mut bgra = Vec::with_capacity(16);
        for y in 0..4 {
            for x in 0..4 {
                bgra.push(if (x + y) % 2 == 0 {
                    0xffff_ffff
                } else {
                    0xff00_0000
                });
            }
        }
        let check = DecodedImage {
            width: 4,
            height: 4,
            bgra,
            opaque: true,
            format_label: "PNG".to_string(),
        };
        let mut out = vec![0u32; 1];
        blit_image_viewport(
            &mut out,
            1,
            1,
            &check,
            (0, 0, 1, 1),
            0.25,
            0.0,
            0.0,
            false,
            0,
        );
        let r = (out[0] >> 16) & 0xff;
        assert!((126..=129).contains(&r), "expected ~128 gray, got {r}");
    }

    #[test]
    fn blit_bounds_safety_and_alpha_checkerboard() {
        // Transparent image composited over checkerboard at (0,0) and (8,0).
        let clear = DecodedImage {
            width: 16,
            height: 16,
            bgra: vec![0u32; 16 * 16],
            opaque: false,
            format_label: "PNG".to_string(),
        };
        let mut dst = vec![0xff00_0000u32; 16 * 16];
        blit_image_viewport(
            &mut dst,
            16,
            16,
            &clear,
            (0, 0, 16, 16),
            1.0,
            0.0,
            0.0,
            true,
            0,
        );
        assert_eq!(dst[0], CHECKER_DARK);
        assert_eq!(dst[8], CHECKER_LIGHT);
        assert_eq!(dst[8 * 16], CHECKER_LIGHT);
        assert_eq!(dst[8 * 16 + 8], CHECKER_DARK);

        // Negative offsets, huge zoom, empty clip, NaN scale must never panic.
        let tiny = DecodedImage {
            width: 2,
            height: 2,
            bgra: vec![0x8080_0000; 4],
            opaque: false,
            format_label: "PNG".to_string(),
        };
        let mut buf = vec![0xff22_2222u32; 4 * 4];
        blit_image_viewport(&mut buf, 4, 4, &tiny, (2, 2, 2, 2), 1.0, 0.0, 0.0, false, 0);
        blit_image_viewport(
            &mut buf,
            4,
            4,
            &tiny,
            (0, 0, 4, 4),
            1e12,
            -1e9,
            -1e9,
            false,
            0,
        );
        blit_image_viewport(
            &mut buf,
            4,
            4,
            &tiny,
            (-5, -5, 10, 10),
            2.0,
            -3.0,
            -1.0,
            false,
            0,
        );
        blit_image_viewport(
            &mut buf,
            4,
            4,
            &tiny,
            (0, 0, 4, 4),
            f64::NAN,
            0.0,
            0.0,
            false,
            0,
        );
        blit_image_viewport(
            &mut buf,
            4,
            4,
            &tiny,
            (0, 0, 4, 4),
            -1.0,
            0.0,
            0.0,
            false,
            0,
        );
        assert!(buf.iter().all(|&p| (p >> 24) == 255));
    }

    #[test]
    fn viewable_extensions_and_format_labels() {
        for ext in [
            "png", "PNG", ".jpg", "jpeg", "jfif", "bmp", "gif", "webp", "tif", "tiff", "ico",
            "heic", "heif", "avif", "jxl", "wdp", "hdp", "jxr",
        ] {
            assert!(is_viewable_image_ext(ext), "{ext}");
        }
        for ext in ["mp4", "pdf", "rs", "txt", "exe", ""] {
            assert!(!is_viewable_image_ext(ext), "{ext}");
        }
        assert_eq!(image_format_label("jpg"), "JPEG");
        assert_eq!(image_format_label(".WEBP"), "WebP");
        assert_eq!(image_format_label("heif"), "HEIC");
    }

    #[test]
    fn exif_metadata_german_formatters() {
        let empty = ExifMetadata::default();
        assert!(empty.is_empty());
        assert!(empty.rows_de().is_empty());

        let meta = ExifMetadata {
            camera_make: Some("Canon".to_string()),
            camera_model: Some("Canon EOS R6".to_string()),
            date_taken: Some("2026:12:22 14:30:05".to_string()),
            iso: Some(400),
            f_number: Some((28, 10)),
            exposure_time: Some((1, 250)),
            focal_length: Some((50, 1)),
        };
        assert!(!meta.is_empty());
        assert_eq!(meta.camera_display().as_deref(), Some("Canon EOS R6"));
        assert_eq!(
            meta.format_date_taken_de().as_deref(),
            Some("22.12.2026 14:30")
        );
        assert_eq!(meta.format_exposure_time_de().as_deref(), Some("1/250 s"));
        assert_eq!(meta.format_f_number_de().as_deref(), Some("f/2,8"));
        assert_eq!(meta.format_iso().as_deref(), Some("ISO 400"));
        assert_eq!(meta.format_focal_length_de().as_deref(), Some("50 mm"));
        assert_eq!(meta.rows_de().len(), 6);

        let nikon = ExifMetadata {
            camera_make: Some("Nikon".to_string()),
            camera_model: Some("Z8".to_string()),
            exposure_time: Some((5, 10)),
            f_number: Some((4, 1)),
            focal_length: Some((245, 10)),
            ..Default::default()
        };
        assert_eq!(nikon.camera_display().as_deref(), Some("Nikon Z8"));
        assert_eq!(nikon.format_exposure_time_de().as_deref(), Some("1/2 s"));
        let odd_exp = ExifMetadata {
            exposure_time: Some((6, 10)),
            ..Default::default()
        };
        assert_eq!(odd_exp.format_exposure_time_de().as_deref(), Some("0,6 s"));
        assert_eq!(nikon.format_f_number_de().as_deref(), Some("f/4"));
        assert_eq!(nikon.format_focal_length_de().as_deref(), Some("24,5 mm"));
    }

    #[test]
    fn gif_delay_clamping() {
        assert_eq!(clamp_gif_delay_ms(0), 100);
        assert_eq!(clamp_gif_delay_ms(1), 20);
        assert_eq!(clamp_gif_delay_ms(2), 20);
        assert_eq!(clamp_gif_delay_ms(8), 80);
        assert_eq!(clamp_gif_delay_ms(5000), 10_000);
    }

    #[test]
    fn adjust_brightness_contrast_roundtrip() {
        let img = DecodedImage {
            width: 2,
            height: 1,
            bgra: vec![0xff40_4040, 0x8040_4040],
            opaque: false,
            format_label: "PNG".to_string(),
        };
        assert_eq!(img.adjust_brightness_contrast(0, 0), img);
        let brighter = img.adjust_brightness_contrast(25, 0);
        let r0 = (brighter.bgra[0] >> 16) & 0xff;
        assert!(r0 > 0x40, "expected brighter pixel, got {r0}");
        // Alpha preserved on translucent pixel.
        assert_eq!((brighter.bgra[1] >> 24) & 0xff, 0x80);
    }

    #[test]
    fn no_em_dash_in_image_io() {
        let src = include_str!("image_io.rs");
        assert!(!src.contains('\u{2014}'), "em-dash found in image_io.rs");
    }
}
