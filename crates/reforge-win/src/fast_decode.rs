//! Direct PNG and JPEG thumbnail decoding with the downscale fused into the decode.
//!
//! WIC needs COM objects, a full decoded frame and a separate scaler for every thumbnail. For the
//! common formats this module reads the file once into a reusable buffer, inflates and unfilters a
//! PNG row by row straight into a box-downscale accumulator (so only the current row, the previous
//! row, a small inflate window and a tiny accumulator exist), and decodes a JPEG with zune-jpeg's
//! reduced IDCT before the same box filter finishes the job.
//!
//! Everything here is portable safe Rust with host unit tests. `None` always means "let WIC do it":
//! interlaced, 16-bit, palette, gray, ICC-tagged or damaged PNGs, JPEGs that need an EXIF rotation
//! or carry an EXIF thumbnail (WIC reads that without decoding), and anything over the size caps.
//!
//! The PNG path does not verify chunk CRCs or the zlib Adler-32: a thumbnail of a damaged file is
//! not worth the time, and every index into the file is bounds checked.

use std::{fs::File, io::Read, path::Path};

use fdeflate::Decompressor;
use zune_jpeg::{
    JpegDecoder,
    zune_core::{
        bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions, options::JpegScale,
    },
};

/// Files above this size go to WIC.
const MAX_FILE_BYTES: u64 = 64 << 20;
/// Largest accepted width or height.
const MAX_DIMENSION: u32 = 16_384;
/// Largest accepted pixel count.
const MAX_PIXELS: u64 = 100_000_000;
/// Deflate back references reach at most this far.
const WINDOW: usize = 32 * 1024;
/// Fresh inflate output room kept beside the window and one row.
const INFLATE_CHUNK: usize = 128 * 1024;
/// The JPEG fast path stays off: measured on 32 real JPEGs it tied WIC at 90 px (1.03x) and lost
/// at 244 px (0.76x), and its colours differ more from WIC than the PNG path does (see
/// `docs/experiments/fast-decode.md`). `decode_jpeg` and its tests stay for a later retry.
pub const JPEG_FAST_PATH: bool = false;

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// Premultiplied BGRA, one pixel per `u32` in `0xAARRGGBB` order (same as `ThumbBitmap`).
pub struct FastImage {
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u32>,
    pub opaque: bool,
}

#[derive(Default)]
struct Work {
    inflate: Vec<u8>,
    cur: Vec<u8>,
    prev: Vec<u8>,
    idat: Vec<(usize, usize)>,
    rgb: Vec<u8>,
}

/// Per-worker buffers reused between images, so a worker allocates once and then only the small
/// result bitmap per thumbnail.
#[derive(Default)]
pub struct DecodeScratch {
    file: Vec<u8>,
    work: Work,
}

/// Decode the PNG or JPEG at `path` to fit `size` x `size` (no upscaling), or `None` to fall back.
pub fn decode_thumbnail(
    scratch: &mut DecodeScratch,
    path: &Path,
    extension: &str,
    size: i32,
) -> Option<FastImage> {
    let jpeg = match extension {
        "png" => false,
        "jpg" | "jpeg" | "jfif" if JPEG_FAST_PATH => true,
        _ => return None,
    };
    if size <= 0 {
        return None;
    }
    let DecodeScratch { file, work } = scratch;
    let mut handle = File::open(path).ok()?;
    let len = handle.metadata().ok()?.len();
    if len == 0 || len > MAX_FILE_BYTES {
        return None;
    }
    file.clear();
    file.reserve(len as usize);
    handle.read_to_end(file).ok()?;
    if jpeg {
        jpeg_impl(file, work, size)
    } else {
        png_impl(file, work, size)
    }
}

pub fn decode_png(scratch: &mut DecodeScratch, bytes: &[u8], size: i32) -> Option<FastImage> {
    png_impl(bytes, &mut scratch.work, size)
}

pub fn decode_jpeg(scratch: &mut DecodeScratch, bytes: &[u8], size: i32) -> Option<FastImage> {
    jpeg_impl(bytes, &mut scratch.work, size)
}

/// Target size for a `src_w` x `src_h` image fitted into `size` x `size`, never upscaled and
/// rounded like the WIC path.
pub fn target_size(src_w: u32, src_h: u32, size: i32) -> (u32, u32) {
    let long = u64::from(src_w.max(src_h));
    let size = size.max(1) as u64;
    if long <= size {
        return (src_w, src_h);
    }
    (
        crate::media_meta::scaled_side(src_w.into(), size as i64, long as i64) as u32,
        crate::media_meta::scaled_side(src_h.into(), size as i64, long as i64) as u32,
    )
}

// ---------------------------------------------------------------------------------------------
// Box downscale accumulator
// ---------------------------------------------------------------------------------------------

/// Integer box filter fed one source row at a time. Colour sums are kept premultiplied by alpha
/// (in units of 255), so an opaque row only adds channel sums scaled by 255.
struct BoxScaler {
    src_w: usize,
    src_h: usize,
    dw: usize,
    dh: usize,
    /// `dw + 1` source column boundaries.
    cols: Vec<usize>,
    acc: Vec<u64>,
    out: Vec<u32>,
    dy: usize,
    row_start: usize,
    src_y: usize,
    opaque: bool,
}

impl BoxScaler {
    fn new(src_w: usize, src_h: usize, dw: usize, dh: usize) -> Self {
        let cols = (0..=dw).map(|x| x * src_w / dw).collect();
        Self {
            src_w,
            src_h,
            dw,
            dh,
            cols,
            acc: vec![0; dw * 4],
            out: Vec::with_capacity(dw * dh),
            dy: 0,
            row_start: 0,
            src_y: 0,
            opaque: true,
        }
    }

    /// Add the next source row of `src_w` pixels with `BPP` bytes each (3 = RGB, 4 = RGBA).
    fn push_row<const BPP: usize>(&mut self, row: &[u8]) {
        debug_assert_eq!(row.len(), self.src_w * BPP);
        for x in 0..self.dw {
            let span = &row[self.cols[x] * BPP..self.cols[x + 1] * BPP];
            let n = (self.cols[x + 1] - self.cols[x]) as u64;
            let slot = &mut self.acc[x * 4..x * 4 + 4];
            let (sums, opaque) = if BPP == 4 {
                let px = span.as_chunks::<4>().0;
                let sums = rgba_sums(px);
                if sums[3] == 255 * n {
                    (sums, true)
                } else {
                    (premultiplied_sums(px), false)
                }
            } else {
                (rgb_sums(span.as_chunks::<3>().0), true)
            };
            if opaque {
                slot[0] += sums[0] * 255;
                slot[1] += sums[1] * 255;
                slot[2] += sums[2] * 255;
                slot[3] += n * 255;
            } else {
                self.opaque = false;
                for (s, v) in slot.iter_mut().zip(sums) {
                    *s += v;
                }
            }
        }
        self.src_y += 1;
        let row_end = (self.dy + 1) * self.src_h / self.dh;
        if self.src_y == row_end {
            self.emit_row(row_end - self.row_start);
            self.row_start = row_end;
            self.dy += 1;
        }
    }

    fn emit_row(&mut self, rows: usize) {
        for x in 0..self.dw {
            let n = (rows * (self.cols[x + 1] - self.cols[x])) as u64;
            let slot = &mut self.acc[x * 4..x * 4 + 4];
            let channel = |sum: u64| ((sum + 255 * n / 2) / (255 * n)) as u8;
            let (r, g, b) = (channel(slot[0]), channel(slot[1]), channel(slot[2]));
            let a = ((slot[3] + n / 2) / n) as u8;
            self.out.push(u32::from_le_bytes([b, g, r, a]));
            slot.fill(0);
        }
    }

    fn finish(self) -> Option<FastImage> {
        (self.dy == self.dh).then_some(FastImage {
            w: self.dw as u32,
            h: self.dh as u32,
            bgra: self.out,
            opaque: self.opaque,
        })
    }
}

/// Per-channel sums of a run of RGBA pixels. Two channels share each 32-bit accumulator in
/// 16-bit lanes, so a pixel costs a mask, a shift and two adds and the loop vectorizes. A lane
/// holds at most 256 values of 255 before it would overflow, hence the groups.
fn rgba_sums(px: &[[u8; 4]]) -> [u64; 4] {
    let mut total = [0u64; 4];
    for group in px.chunks(256) {
        let (mut even, mut odd) = (0u32, 0u32);
        for p in group {
            let w = u32::from_le_bytes(*p);
            even += w & 0x00ff_00ff;
            odd += (w >> 8) & 0x00ff_00ff;
        }
        total[0] += u64::from(even & 0xffff);
        total[2] += u64::from(even >> 16);
        total[1] += u64::from(odd & 0xffff);
        total[3] += u64::from(odd >> 16);
    }
    total
}

/// Sum of `colour * alpha` per colour channel, and of alpha, for pixels that are not all opaque.
fn premultiplied_sums(px: &[[u8; 4]]) -> [u64; 4] {
    let mut sum = [0u64; 4];
    for p in px {
        let a = u64::from(p[3]);
        sum[0] += u64::from(p[0]) * a;
        sum[1] += u64::from(p[1]) * a;
        sum[2] += u64::from(p[2]) * a;
        sum[3] += a;
    }
    sum
}

fn rgb_sums(px: &[[u8; 3]]) -> [u64; 4] {
    let mut sum = [0u32; 3];
    for group in px.chunks(1 << 20) {
        for p in group {
            sum[0] += u32::from(p[0]);
            sum[1] += u32::from(p[1]);
            sum[2] += u32::from(p[2]);
        }
    }
    [u64::from(sum[0]), u64::from(sum[1]), u64::from(sum[2]), 0]
}

// ---------------------------------------------------------------------------------------------
// PNG
// ---------------------------------------------------------------------------------------------

fn be32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn png_impl(data: &[u8], work: &mut Work, size: i32) -> Option<FastImage> {
    if size <= 0 || data.get(..8)? != PNG_SIGNATURE || be32(data, 8)? != 13 {
        return None;
    }
    if data.get(12..16)? != b"IHDR" {
        return None;
    }
    let (w, h) = (be32(data, 16)?, be32(data, 20)?);
    let (depth, color, compression, filter, interlace) = (
        *data.get(24)?,
        *data.get(25)?,
        *data.get(26)?,
        *data.get(27)?,
        *data.get(28)?,
    );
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
    // Chunk walk: remember every IDAT payload, refuse colour managed or transparent-key files.
    work.idat.clear();
    let mut pos = 33;
    let mut idat_over = false;
    let mut iend = false;
    while pos + 12 <= data.len() {
        let len = be32(data, pos)? as usize;
        let kind = data.get(pos + 4..pos + 8)?;
        let body = pos + 8;
        let end = body.checked_add(len)?;
        if end.checked_add(4)? > data.len() {
            return None;
        }
        match kind {
            b"IDAT" => {
                if idat_over {
                    return None;
                }
                work.idat.push((body, end));
            }
            b"iCCP" | b"cICP" => return None,
            b"tRNS" if color == 2 => return None,
            b"IEND" => {
                iend = true;
                break;
            }
            _ => idat_over |= !work.idat.is_empty(),
        }
        pos = end + 4;
    }
    if !iend || work.idat.is_empty() {
        return None;
    }
    match color {
        2 => png_rows::<3>(data, work, w, h, size),
        6 => png_rows::<4>(data, work, w, h, size),
        _ => None,
    }
}

fn png_rows<const BPP: usize>(
    data: &[u8],
    work: &mut Work,
    w: u32,
    h: u32,
    size: i32,
) -> Option<FastImage> {
    let (src_w, src_h) = (w as usize, h as usize);
    let (dw, dh) = target_size(w, h, size);
    let mut scaler = BoxScaler::new(src_w, src_h, dw as usize, dh as usize);
    let row_bytes = src_w * BPP;
    let row_len = row_bytes + 1;
    let Work {
        inflate,
        cur,
        prev,
        idat,
        ..
    } = work;
    let capacity = WINDOW + row_len + INFLATE_CHUNK;
    if inflate.len() < capacity {
        inflate.resize(capacity, 0);
    }
    cur.clear();
    cur.resize(row_bytes, 0);
    prev.clear();
    prev.resize(row_bytes, 0);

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
            // Drop everything the decoder can no longer reference: keep the window and the
            // unfinished row.
            let keep_from = row_start.min(filled.saturating_sub(WINDOW));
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
        let (used, produced) = decoder.read(input, inflate, filled, last).ok()?;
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
            if !unfilter::<BPP>(line[0], &line[1..], prev, cur) {
                return None;
            }
            scaler.push_row::<BPP>(cur);
            std::mem::swap(cur, prev);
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
    scaler.finish()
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

/// Undo PNG filter `kind` for one row: `src` is the filtered bytes, `prev` the previous
/// unfiltered row (zeros for the first), `cur` receives the result.
fn unfilter<const BPP: usize>(kind: u8, src: &[u8], prev: &[u8], cur: &mut [u8]) -> bool {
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
// JPEG
// ---------------------------------------------------------------------------------------------

/// What the marker walk learned before any pixel is decoded.
#[derive(Default, Debug, PartialEq, Eq)]
struct JpegFacts {
    orientation: Option<u16>,
    icc: bool,
    exif_thumbnail: bool,
}

fn rd16(data: &[u8], at: usize, little: bool) -> Option<u16> {
    let b: [u8; 2] = data.get(at..at + 2)?.try_into().ok()?;
    Some(if little {
        u16::from_le_bytes(b)
    } else {
        u16::from_be_bytes(b)
    })
}

fn rd32(data: &[u8], at: usize, little: bool) -> Option<u32> {
    let b: [u8; 4] = data.get(at..at + 4)?.try_into().ok()?;
    Some(if little {
        u32::from_le_bytes(b)
    } else {
        u32::from_be_bytes(b)
    })
}

/// Read orientation (IFD0) and the presence of a thumbnail (IFD1) from a TIFF block.
fn exif_facts(tiff: &[u8], facts: &mut JpegFacts) -> Option<()> {
    let little = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    if rd16(tiff, 2, little)? != 42 {
        return None;
    }
    let ifd0 = rd32(tiff, 4, little)? as usize;
    let count = rd16(tiff, ifd0, little)? as usize;
    for i in 0..count {
        let entry = ifd0 + 2 + i * 12;
        if rd16(tiff, entry, little)? == 0x0112 {
            facts.orientation = rd16(tiff, entry + 8, little);
        }
    }
    let next = rd32(tiff, ifd0 + 2 + count * 12, little)? as usize;
    if next != 0 {
        let count = rd16(tiff, next, little)? as usize;
        for i in 0..count {
            let entry = next + 2 + i * 12;
            if rd16(tiff, entry, little)? == 0x0201 {
                facts.exif_thumbnail = true;
            }
        }
    }
    Some(())
}

fn jpeg_facts(data: &[u8]) -> Option<JpegFacts> {
    if data.get(..2)? != [0xff, 0xd8] {
        return None;
    }
    let mut facts = JpegFacts::default();
    let mut pos = 2;
    loop {
        if *data.get(pos)? != 0xff {
            return None;
        }
        let marker = *data.get(pos + 1)?;
        match marker {
            0xff => {
                pos += 1;
                continue;
            }
            0x01 | 0xd0..=0xd8 => {
                pos += 2;
                continue;
            }
            // Start of scan or end of image: the headers are over.
            0xda | 0xd9 => return Some(facts),
            _ => {}
        }
        let len = rd16(data, pos + 2, false)? as usize;
        if len < 2 {
            return None;
        }
        let body = data.get(pos + 4..pos + 2 + len)?;
        match marker {
            0xe1 if body.starts_with(b"Exif\0\0") => {
                // A malformed EXIF block just means no orientation or thumbnail is known.
                let _ = exif_facts(&body[6..], &mut facts);
            }
            0xe2 if body.starts_with(b"ICC_PROFILE\0") => facts.icc = true,
            _ => {}
        }
        pos += 2 + len;
    }
}

/// Smallest reduced IDCT whose long side is still at least twice `target_long`.
fn pick_scale(long: usize, target_long: usize) -> Option<JpegScale> {
    const SCALES: [JpegScale; 7] = [
        JpegScale::Eighth,
        JpegScale::Quarter,
        JpegScale::ThreeEighths,
        JpegScale::Half,
        JpegScale::FiveEighths,
        JpegScale::ThreeQuarters,
        JpegScale::SevenEighths,
    ];
    SCALES
        .into_iter()
        .find(|s| (long * s.numerator()).div_ceil(s.denominator()) >= target_long.saturating_mul(2))
}

fn jpeg_impl(data: &[u8], work: &mut Work, size: i32) -> Option<FastImage> {
    if size <= 0 {
        return None;
    }
    let facts = jpeg_facts(data)?;
    if facts.icc || facts.exif_thumbnail || facts.orientation.is_some_and(|o| o != 1) {
        return None;
    }
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGB)
        .set_max_width(MAX_DIMENSION as usize)
        .set_max_height(MAX_DIMENSION as usize);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data), options);
    decoder.decode_headers().ok()?;
    if !matches!(
        decoder.input_colorspace()?,
        ColorSpace::YCbCr | ColorSpace::RGB | ColorSpace::Luma
    ) {
        return None;
    }
    let info = decoder.info()?;
    let (w, h) = (u32::from(info.width), u32::from(info.height));
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return None;
    }
    let (tw, th) = target_size(w, h, size);
    let scale = if (tw, th) == (w, h) {
        None
    } else {
        pick_scale(w.max(h) as usize, tw.max(th) as usize)
    };
    let (sw, sh) = match scale {
        Some(s) => decoder.scaled_dimensions(s)?,
        None => (w as usize, h as usize),
    };
    if tw as usize > sw || th as usize > sh {
        return None;
    }
    let bytes = sw.checked_mul(sh)?.checked_mul(3)?;
    work.rgb.clear();
    work.rgb.resize(bytes, 0);
    match scale {
        Some(s) => decoder.decode_scaled_into(s, &mut work.rgb).ok()?,
        None => decoder.decode_into(&mut work.rgb).ok()?,
    }
    let mut scaler = BoxScaler::new(sw, sh, tw as usize, th as usize);
    for row in work.rgb.chunks_exact(sw * 3) {
        scaler.push_row::<3>(row);
    }
    scaler.finish()
}

#[cfg(test)]
mod tests;
