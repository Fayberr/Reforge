use super::*;

/// Small deterministic generator so failures reproduce.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn byte(&mut self) -> u8 {
        (self.next() >> 24) as u8
    }
}

/// A gradient with noise on top, so every PNG filter has something to predict. `alpha` makes the
/// alpha channel vary (RGBA only).
fn picture(w: usize, h: usize, bpp: usize, alpha: bool, seed: u64) -> Vec<u8> {
    let mut rng = Rng(seed | 1);
    let mut out = Vec::with_capacity(w * h * bpp);
    for y in 0..h {
        for x in 0..w {
            out.push(((x * 255) / w.max(1)) as u8 ^ (rng.byte() & 7));
            out.push(((y * 255) / h.max(1)) as u8 ^ (rng.byte() & 7));
            out.push(((x + y) & 0xff) as u8 ^ (rng.byte() & 15));
            if bpp == 4 {
                out.push(if alpha { rng.byte() } else { 255 });
            }
        }
    }
    out
}

fn encode_png(
    pixels: &[u8],
    w: usize,
    h: usize,
    color: png::ColorType,
    depth: png::BitDepth,
    filter: Option<png::FilterType>,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
    enc.set_color(color);
    enc.set_depth(depth);
    match filter {
        Some(f) => {
            enc.set_filter(f);
            enc.set_adaptive_filter(png::AdaptiveFilterType::NonAdaptive);
        }
        None => {
            enc.set_filter(png::FilterType::Sub);
            enc.set_adaptive_filter(png::AdaptiveFilterType::Adaptive);
        }
    }
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(pixels).unwrap();
    writer.finish().unwrap();
    out
}

/// Straight-line reference: the same box boundaries and rounding, no streaming.
fn reference(px: &[u8], w: usize, h: usize, bpp: usize, size: i32) -> (u32, u32, Vec<u32>, bool) {
    let (dw, dh) = target_size(w as u32, h as u32, size);
    let (dw, dh) = (dw as usize, dh as usize);
    let mut out = Vec::new();
    for y in 0..dh {
        let (y0, y1) = (y * h / dh, (y + 1) * h / dh);
        for x in 0..dw {
            let (x0, x1) = (x * w / dw, (x + 1) * w / dw);
            let n = ((y1 - y0) * (x1 - x0)) as u64;
            let mut sums = [0u64; 4];
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let p = &px[(yy * w + xx) * bpp..][..bpp];
                    let a = if bpp == 4 { u64::from(p[3]) } else { 255 };
                    for k in 0..3 {
                        sums[k] += u64::from(p[k]) * a;
                    }
                    sums[3] += a;
                }
            }
            let c = |s: u64| ((s + 255 * n / 2) / (255 * n)) as u8;
            let a = ((sums[3] + n / 2) / n) as u8;
            out.push(u32::from_le_bytes([c(sums[2]), c(sums[1]), c(sums[0]), a]));
        }
    }
    let opaque = bpp == 3 || px.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
    (dw as u32, dh as u32, out, opaque)
}

fn assert_png_matches(
    w: usize,
    h: usize,
    bpp: usize,
    alpha: bool,
    filter: Option<png::FilterType>,
    size: i32,
) {
    let px = picture(w, h, bpp, alpha, (w * 31 + h) as u64);
    let color = if bpp == 3 {
        png::ColorType::Rgb
    } else {
        png::ColorType::Rgba
    };
    let file = encode_png(&px, w, h, color, png::BitDepth::Eight, filter);
    let mut scratch = DecodeScratch::default();
    let got = decode_png(&mut scratch, &file, size)
        .unwrap_or_else(|| panic!("fast path refused {w}x{h} bpp {bpp} {filter:?}"));
    let (dw, dh, want, opaque) = reference(&px, w, h, bpp, size);
    assert_eq!(
        (got.w, got.h),
        (dw, dh),
        "{w}x{h} bpp {bpp} {filter:?} size {size}"
    );
    assert_eq!(got.opaque, opaque, "{w}x{h} bpp {bpp} {filter:?}");
    assert!(
        got.bgra == want,
        "pixels differ for {w}x{h} bpp {bpp} {filter:?} size {size}"
    );
}

const FILTERS: [Option<png::FilterType>; 6] = [
    Some(png::FilterType::NoFilter),
    Some(png::FilterType::Sub),
    Some(png::FilterType::Up),
    Some(png::FilterType::Avg),
    Some(png::FilterType::Paeth),
    None,
];

#[test]
fn png_matches_reference_for_every_filter_and_shape() {
    let shapes = [
        (1, 1),
        (3, 2),
        (17, 5),
        (90, 51),
        (200, 150),
        (333, 7),
        (1000, 40),
    ];
    for filter in FILTERS {
        for bpp in [3, 4] {
            for &(w, h) in &shapes {
                for size in [16, 90] {
                    assert_png_matches(w, h, bpp, bpp == 4, filter, size);
                }
            }
        }
    }
}

#[test]
fn png_rows_longer_than_the_inflate_window_work() {
    // 10,000 RGBA pixels is a 40 KB row, more than the 32 KiB window.
    for filter in FILTERS {
        assert_png_matches(10_000, 3, 4, true, filter, 90);
        assert_png_matches(12_000, 5, 3, false, filter, 64);
    }
}

#[test]
fn png_large_multi_chunk_image_matches() {
    assert_png_matches(2000, 1200, 4, false, None, 90);
    assert_png_matches(1500, 900, 3, false, Some(png::FilterType::Paeth), 244);
}

#[test]
fn png_is_not_upscaled() {
    assert_png_matches(40, 30, 4, true, None, 90);
    assert_png_matches(90, 90, 3, false, None, 90);
}

#[test]
fn fully_opaque_rgba_reports_opaque_and_transparent_does_not() {
    let mut scratch = DecodeScratch::default();
    let opaque = picture(64, 64, 4, false, 7);
    let file = encode_png(
        &opaque,
        64,
        64,
        png::ColorType::Rgba,
        png::BitDepth::Eight,
        None,
    );
    assert!(decode_png(&mut scratch, &file, 32).unwrap().opaque);
    let clear = picture(64, 64, 4, true, 7);
    let file = encode_png(
        &clear,
        64,
        64,
        png::ColorType::Rgba,
        png::BitDepth::Eight,
        None,
    );
    assert!(!decode_png(&mut scratch, &file, 32).unwrap().opaque);
}

#[test]
fn premultiplied_output_never_exceeds_alpha() {
    let px = picture(300, 200, 4, true, 99);
    let file = encode_png(
        &px,
        300,
        200,
        png::ColorType::Rgba,
        png::BitDepth::Eight,
        None,
    );
    let img = decode_png(&mut DecodeScratch::default(), &file, 90).unwrap();
    for p in &img.bgra {
        let [b, g, r, a] = p.to_le_bytes();
        assert!(b <= a && g <= a && r <= a, "{p:#010x}");
    }
}

fn patch(file: &[u8], at: usize, value: &[u8]) -> Vec<u8> {
    let mut v = file.to_vec();
    v[at..at + value.len()].copy_from_slice(value);
    v
}

#[test]
fn png_formats_outside_the_fast_path_fall_back() {
    let mut scratch = DecodeScratch::default();
    let px = picture(32, 32, 4, false, 3);
    let rgba = encode_png(
        &px,
        32,
        32,
        png::ColorType::Rgba,
        png::BitDepth::Eight,
        None,
    );
    assert!(decode_png(&mut scratch, &rgba, 16).is_some());
    // Interlace flag (IHDR byte 12 of the body, file offset 28).
    assert!(decode_png(&mut scratch, &patch(&rgba, 28, &[1]), 16).is_none());
    // Zero and oversized dimensions.
    assert!(decode_png(&mut scratch, &patch(&rgba, 16, &0u32.to_be_bytes()), 16).is_none());
    assert!(decode_png(&mut scratch, &patch(&rgba, 20, &0u32.to_be_bytes()), 16).is_none());
    assert!(
        decode_png(
            &mut scratch,
            &patch(&rgba, 16, &100_000u32.to_be_bytes()),
            16
        )
        .is_none()
    );
    assert!(
        decode_png(
            &mut scratch,
            &patch(&rgba, 16, &16_384u32.to_be_bytes()),
            16
        )
        .is_none()
    );
    // 16 bit, gray, gray alpha, palette.
    let wide = picture(32, 32, 4, false, 3)
        .iter()
        .flat_map(|&b| [b, b])
        .collect::<Vec<u8>>();
    let f16 = encode_png(
        &wide,
        32,
        32,
        png::ColorType::Rgba,
        png::BitDepth::Sixteen,
        None,
    );
    assert!(decode_png(&mut scratch, &f16, 16).is_none());
    let gray = vec![120u8; 32 * 32];
    let f = encode_png(
        &gray,
        32,
        32,
        png::ColorType::Grayscale,
        png::BitDepth::Eight,
        None,
    );
    assert!(decode_png(&mut scratch, &f, 16).is_none());
    let ga = vec![120u8; 32 * 32 * 2];
    let f = encode_png(
        &ga,
        32,
        32,
        png::ColorType::GrayscaleAlpha,
        png::BitDepth::Eight,
        None,
    );
    assert!(decode_png(&mut scratch, &f, 16).is_none());
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, 32, 32);
    enc.set_color(png::ColorType::Indexed);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_palette(vec![0u8; 3 * 256]);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(&vec![1u8; 32 * 32]).unwrap();
    writer.finish().unwrap();
    assert!(decode_png(&mut scratch, &out, 16).is_none());
}

/// Insert a chunk with a dummy CRC right after IHDR.
fn with_chunk(file: &[u8], kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut v = file[..33].to_vec();
    v.extend((body.len() as u32).to_be_bytes());
    v.extend(kind);
    v.extend(body);
    v.extend([0u8; 4]);
    v.extend(&file[33..]);
    v
}

#[test]
fn png_with_color_profile_or_color_key_falls_back() {
    let mut scratch = DecodeScratch::default();
    let px = picture(32, 32, 3, false, 5);
    let rgb = encode_png(&px, 32, 32, png::ColorType::Rgb, png::BitDepth::Eight, None);
    assert!(decode_png(&mut scratch, &rgb, 16).is_some());
    let icc = with_chunk(&rgb, b"iCCP", b"profile\0\0data");
    assert!(decode_png(&mut scratch, &icc, 16).is_none());
    let cicp = with_chunk(&rgb, b"cICP", &[1, 13, 0, 1]);
    assert!(decode_png(&mut scratch, &cicp, 16).is_none());
    let key = with_chunk(&rgb, b"tRNS", &[0, 1, 0, 2, 0, 3]);
    assert!(decode_png(&mut scratch, &key, 16).is_none());
    // Harmless ancillary chunks are fine.
    let gamma = with_chunk(&rgb, b"gAMA", &45455u32.to_be_bytes());
    assert!(decode_png(&mut scratch, &gamma, 16).is_some());
}

#[test]
fn truncated_png_never_panics_and_never_succeeds_early() {
    let px = picture(120, 80, 4, true, 11);
    let file = encode_png(
        &px,
        120,
        80,
        png::ColorType::Rgba,
        png::BitDepth::Eight,
        None,
    );
    let mut scratch = DecodeScratch::default();
    for cut in 0..file.len() - 12 {
        assert!(
            decode_png(&mut scratch, &file[..cut], 32).is_none(),
            "cut at {cut}"
        );
    }
    assert!(decode_png(&mut scratch, &file, 32).is_some());
}

#[test]
fn damaged_png_never_panics() {
    let px = picture(150, 90, 4, true, 21);
    let file = encode_png(
        &px,
        150,
        90,
        png::ColorType::Rgba,
        png::BitDepth::Eight,
        None,
    );
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut scratch = DecodeScratch::default();
    for _ in 0..2000 {
        let mut damaged = file.clone();
        for _ in 0..1 + rng.next() % 4 {
            let at = (rng.next() as usize) % damaged.len();
            damaged[at] ^= 1 << (rng.next() % 8);
        }
        // Any answer is fine, a panic is not.
        let _ = decode_png(&mut scratch, &damaged, 32);
    }
    // Random garbage after a valid signature.
    for _ in 0..500 {
        let mut junk = PNG_SIGNATURE.to_vec();
        junk.extend((0..200).map(|_| rng.byte()));
        let _ = decode_png(&mut scratch, &junk, 32);
    }
}

#[test]
fn scratch_buffers_are_reused_between_images() {
    let mut scratch = DecodeScratch::default();
    let px = picture(400, 300, 4, false, 1);
    let file = encode_png(
        &px,
        400,
        300,
        png::ColorType::Rgba,
        png::BitDepth::Eight,
        None,
    );
    let first = decode_png(&mut scratch, &file, 90).unwrap();
    let capacity = scratch.work.inflate.capacity();
    let second = decode_png(&mut scratch, &file, 90).unwrap();
    assert!(first.bgra == second.bgra);
    assert_eq!(scratch.work.inflate.capacity(), capacity);
}

#[test]
fn target_size_matches_stocks_rounding() {
    // Stock's sizes, measured 2026-12-24.
    assert_eq!(target_size(1920, 1080, 90), (90, 51));
    assert_eq!(target_size(1080, 1920, 90), (51, 90));
    assert_eq!(target_size(1000, 695, 90), (90, 63));
    assert_eq!(target_size(300, 175, 90), (90, 52));
    assert_eq!(target_size(4032, 3024, 90), (90, 67));
    assert_eq!(target_size(50, 40, 90), (50, 40));
    assert_eq!(target_size(10_000, 3, 90), (90, 1));
}

// ---- JPEG ----

fn encode_jpeg(px: &[u8], w: usize, h: usize, gray: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let color = if gray {
        image::ExtendedColorType::L8
    } else {
        image::ExtendedColorType::Rgb8
    };
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92)
        .encode(px, w as u32, h as u32, color)
        .unwrap();
    out
}

fn gradient_rgb(w: usize, h: usize) -> Vec<u8> {
    let mut v = Vec::new();
    for y in 0..h {
        for x in 0..w {
            v.extend([(x * 255 / w) as u8, (y * 255 / h) as u8, 128]);
        }
    }
    v
}

/// Insert an APP segment right after SOI.
fn with_segment(jpeg: &[u8], marker: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![0xff, 0xd8, 0xff, marker];
    v.extend((body.len() as u16 + 2).to_be_bytes());
    v.extend(body);
    v.extend(&jpeg[2..]);
    v
}

fn exif(orientation: u16, thumbnail: bool) -> Vec<u8> {
    let mut v = b"Exif\0\0II".to_vec();
    v.extend([42, 0, 8, 0, 0, 0]);
    v.extend(1u16.to_le_bytes());
    v.extend(0x0112u16.to_le_bytes());
    v.extend(3u16.to_le_bytes());
    v.extend(1u32.to_le_bytes());
    v.extend(orientation.to_le_bytes());
    v.extend([0, 0]);
    // IFD0 is 2 + 12 + 4 bytes at TIFF offset 8, so IFD1 starts at 26.
    v.extend(if thumbnail { 26u32 } else { 0 }.to_le_bytes());
    if thumbnail {
        v.extend(1u16.to_le_bytes());
        v.extend(0x0201u16.to_le_bytes());
        v.extend(4u16.to_le_bytes());
        v.extend(1u32.to_le_bytes());
        v.extend(0x1000u32.to_le_bytes());
        v.extend(0u32.to_le_bytes());
    }
    v
}

#[test]
fn jpeg_decodes_to_the_right_size_and_colors() {
    let px = gradient_rgb(800, 600);
    let file = encode_jpeg(&px, 800, 600, false);
    let mut scratch = DecodeScratch::default();
    let img = decode_jpeg(&mut scratch, &file, 90).expect("fast path");
    assert_eq!((img.w, img.h), (90, 67));
    assert!(img.opaque);
    for (i, p) in img.bgra.iter().enumerate() {
        let (x, y) = ((i % 90) as i32, (i / 90) as i32);
        let [b, g, r, a] = p.to_le_bytes();
        assert_eq!(a, 255);
        let want_r = (x * 800 / 90 + 4) * 255 / 800;
        let want_g = (y * 600 / 67 + 4) * 255 / 600;
        assert!(
            (i32::from(r) - want_r).abs() <= 8,
            "r {r} vs {want_r} at {x},{y}"
        );
        assert!(
            (i32::from(g) - want_g).abs() <= 8,
            "g {g} vs {want_g} at {x},{y}"
        );
        assert!((i32::from(b) - 128).abs() <= 8, "b {b} at {x},{y}");
    }
}

#[test]
fn small_jpeg_is_not_upscaled() {
    let file = encode_jpeg(&gradient_rgb(60, 40), 60, 40, false);
    let img = decode_jpeg(&mut DecodeScratch::default(), &file, 90).unwrap();
    assert_eq!((img.w, img.h), (60, 40));
}

#[test]
fn gray_jpeg_becomes_gray_pixels() {
    let px: Vec<u8> = (0..300 * 200)
        .map(|i| (i % 300 * 255 / 300) as u8)
        .collect();
    let file = encode_jpeg(&px, 300, 200, true);
    let img = decode_jpeg(&mut DecodeScratch::default(), &file, 90).expect("gray fast path");
    assert_eq!((img.w, img.h), (90, 60));
    for p in &img.bgra {
        let [b, g, r, _] = p.to_le_bytes();
        assert!(b == g && g == r, "{p:#010x}");
    }
}

#[test]
fn jpeg_needing_wic_falls_back() {
    let file = encode_jpeg(&gradient_rgb(400, 300), 400, 300, false);
    let mut scratch = DecodeScratch::default();
    assert!(decode_jpeg(&mut scratch, &file, 90).is_some());
    let upright = with_segment(&file, 0xe1, &exif(1, false));
    assert!(decode_jpeg(&mut scratch, &upright, 90).is_some());
    let rotated = with_segment(&file, 0xe1, &exif(6, false));
    assert!(decode_jpeg(&mut scratch, &rotated, 90).is_none());
    let thumb = with_segment(&file, 0xe1, &exif(1, true));
    assert!(decode_jpeg(&mut scratch, &thumb, 90).is_none());
    let icc = with_segment(&file, 0xe2, b"ICC_PROFILE\0\x01\x01abcdef");
    assert!(decode_jpeg(&mut scratch, &icc, 90).is_none());
}

#[test]
fn exif_parser_reads_both_byte_orders() {
    let mut big = b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x08\0\0\0\0\0\0".to_vec();
    let mut facts = JpegFacts::default();
    assert!(exif_facts(&big, &mut facts).is_some());
    assert_eq!(facts.orientation, Some(8));
    big.truncate(12);
    assert!(exif_facts(&big, &mut JpegFacts::default()).is_none());
}

#[test]
fn damaged_jpeg_never_panics() {
    let file = encode_jpeg(&gradient_rgb(200, 150), 200, 150, false);
    let mut rng = Rng(0xfeed_beef_1234_5678);
    let mut scratch = DecodeScratch::default();
    for cut in (0..file.len()).step_by(7) {
        let _ = decode_jpeg(&mut scratch, &file[..cut], 64);
    }
    for _ in 0..600 {
        let mut damaged = file.clone();
        for _ in 0..1 + rng.next() % 3 {
            let at = (rng.next() as usize) % damaged.len();
            damaged[at] ^= 1 << (rng.next() % 8);
        }
        let _ = decode_jpeg(&mut scratch, &damaged, 64);
    }
}

#[test]
fn pick_scale_keeps_twice_the_target() {
    assert_eq!(pick_scale(4000, 90), Some(JpegScale::Eighth));
    assert_eq!(pick_scale(800, 90), Some(JpegScale::Quarter));
    assert_eq!(pick_scale(300, 90), Some(JpegScale::FiveEighths));
    assert_eq!(pick_scale(150, 90), None);
}
