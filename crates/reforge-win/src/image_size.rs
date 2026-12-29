//! Pixel size of a picture from its file header, without decoding it.
//!
//! The Gallery lays thousands of pictures out by aspect ratio before any thumbnail exists, so only
//! the few header bytes of each file are read. PNG, JPEG (with the EXIF orientation applied), GIF,
//! BMP and WebP are covered; anything else is left to the caller.

use std::io::{Read, Seek, SeekFrom};

/// Width and height as the picture is shown, or `None` when the format is unknown or damaged.
pub fn image_size<R: Read + Seek>(reader: &mut R) -> Option<(u32, u32)> {
    let mut head = [0u8; 32];
    let mut got = 0;
    while got < head.len() {
        match reader.read(&mut head[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(_) => return None,
        }
    }
    let head = &head[..got];
    let size = if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        (head.get(12..16)? == b"IHDR").then(|| (be32(head, 16), be32(head, 20)))?
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        (le16(head, 6), le16(head, 8))
    } else if head.starts_with(b"BM") {
        bmp(head)?
    } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        webp(head)?
    } else if head.starts_with(&[0xff, 0xd8]) {
        reader.seek(SeekFrom::Start(2)).ok()?;
        jpeg(reader)?
    } else {
        return None;
    };
    match size {
        (Some(w), Some(h)) if w > 0 && h > 0 => Some((w, h)),
        _ => None,
    }
}

type Size = (Option<u32>, Option<u32>);

fn be32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn le16(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes(
        data.get(at..at + 2)?.try_into().ok()?,
    )))
}

fn le24(data: &[u8], at: usize) -> Option<u32> {
    let b = data.get(at..at + 3)?;
    Some(u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16)
}

fn bmp(head: &[u8]) -> Option<Size> {
    let header = u32::from_le_bytes(head.get(14..18)?.try_into().ok()?);
    if header == 12 {
        return Some((le16(head, 18), le16(head, 20)));
    }
    let signed = |at: usize| {
        head.get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .map(|b| i32::from_le_bytes(b).unsigned_abs())
    };
    Some((signed(18), signed(22)))
}

fn webp(head: &[u8]) -> Option<Size> {
    match head.get(12..16)? {
        // Lossy: a 14 bit width and height after the frame start code.
        b"VP8 " => Some((
            le16(head, 26).map(|v| v & 0x3fff),
            le16(head, 28).map(|v| v & 0x3fff),
        )),
        // Lossless: two 14 bit fields, each stored as size minus one.
        b"VP8L" => {
            let bits = u32::from_le_bytes(head.get(21..25)?.try_into().ok()?);
            Some((Some((bits & 0x3fff) + 1), Some((bits >> 14 & 0x3fff) + 1)))
        }
        // Extended: the canvas size, 24 bits each, minus one.
        b"VP8X" => Some((le24(head, 24).map(|v| v + 1), le24(head, 27).map(|v| v + 1))),
        _ => None,
    }
}

/// Walk the JPEG segments to the frame header, noting the EXIF orientation on the way.
fn jpeg<R: Read + Seek>(reader: &mut R) -> Option<Size> {
    let mut byte = [0u8; 1];
    let mut next = |reader: &mut R| reader.read_exact(&mut byte).ok().map(|()| byte[0]);
    let mut sideways = false;
    for _ in 0..512 {
        if next(reader)? != 0xff {
            return None;
        }
        let mut marker = next(reader)?;
        while marker == 0xff {
            marker = next(reader)?;
        }
        // Markers without a length.
        if marker == 0x01 || (0xd0..=0xd8).contains(&marker) {
            continue;
        }
        if marker == 0xd9 || marker == 0xda {
            return None;
        }
        let mut len = [0u8; 2];
        reader.read_exact(&mut len).ok()?;
        let body = usize::from(u16::from_be_bytes(len)).checked_sub(2)?;
        let frame = (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc);
        if frame {
            let mut sof = [0u8; 5];
            reader.read_exact(&mut sof).ok()?;
            let h = u32::from(u16::from_be_bytes([sof[1], sof[2]]));
            let w = u32::from(u16::from_be_bytes([sof[3], sof[4]]));
            let (w, h) = if sideways { (h, w) } else { (w, h) };
            return Some((Some(w), Some(h)));
        }
        if marker == 0xe1 {
            let mut exif = vec![0u8; body];
            reader.read_exact(&mut exif).ok()?;
            if let Some(orientation) = exif_orientation(&exif) {
                sideways = (5..=8).contains(&orientation);
            }
        } else {
            reader.seek(SeekFrom::Current(body as i64)).ok()?;
        }
    }
    None
}

/// Tag 0x0112 of the first image directory of an `Exif` segment.
fn exif_orientation(segment: &[u8]) -> Option<u16> {
    let tiff = segment.strip_prefix(b"Exif\0\0")?;
    let little = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let short = |at: usize| {
        let b: [u8; 2] = tiff.get(at..at + 2)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let long = |at: usize| {
        let b: [u8; 4] = tiff.get(at..at + 4)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let directory = long(4)? as usize;
    let count = usize::from(short(directory)?);
    (0..count.min(256))
        .map(|i| directory + 2 + i * 12)
        .find(|&at| short(at) == Some(0x0112))
        .and_then(|at| short(at + 8))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn size(bytes: &[u8]) -> Option<(u32, u32)> {
        image_size(&mut Cursor::new(bytes))
    }

    #[test]
    fn reads_png_gif_and_bmp_headers() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend_from_slice(&2559u32.to_be_bytes());
        png.extend_from_slice(&1439u32.to_be_bytes());
        assert_eq!(size(&png), Some((2559, 1439)));

        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&[0x40, 0x01, 0xf0, 0x00]);
        assert_eq!(size(&gif), Some((320, 240)));

        let mut bmp = b"BM".to_vec();
        bmp.resize(14, 0);
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&800i32.to_le_bytes());
        bmp.extend_from_slice(&(-600i32).to_le_bytes());
        assert_eq!(size(&bmp), Some((800, 600)));
    }

    #[test]
    fn reads_the_three_webp_variants() {
        let riff = |kind: &[u8], body: &[u8]| {
            let mut out = b"RIFF\0\0\0\0WEBP".to_vec();
            out.extend_from_slice(kind);
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(body);
            out
        };
        let lossy = riff(
            b"VP8 ",
            &[0, 0, 0, 0x9d, 0x01, 0x2a, 0x80, 0x02, 0xe0, 0x01],
        );
        assert_eq!(size(&lossy), Some((640, 480)));
        let bits: u32 = (100 - 1) | (50 - 1) << 14;
        let mut body = vec![0x2f];
        body.extend_from_slice(&bits.to_le_bytes());
        assert_eq!(size(&riff(b"VP8L", &body)), Some((100, 50)));
        let extended = riff(b"VP8X", &[0, 0, 0, 0, 0x7f, 0x07, 0x00, 0x37, 0x04, 0x00]);
        assert_eq!(size(&extended), Some((1920, 1080)));
    }

    fn jpeg_with(orientation: Option<u16>) -> Vec<u8> {
        let mut out = vec![0xff, 0xd8];
        if let Some(value) = orientation {
            let mut exif = b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0".to_vec();
            exif.extend_from_slice(&0x0112u16.to_le_bytes());
            exif.extend_from_slice(&3u16.to_le_bytes());
            exif.extend_from_slice(&1u32.to_le_bytes());
            exif.extend_from_slice(&value.to_le_bytes());
            exif.extend_from_slice(&[0, 0]);
            out.extend_from_slice(&[0xff, 0xe1]);
            out.extend_from_slice(&(exif.len() as u16 + 2).to_be_bytes());
            out.extend_from_slice(&exif);
        }
        // A segment to skip, then the frame header: precision, height 3000, width 4000.
        out.extend_from_slice(&[0xff, 0xdb, 0x00, 0x04, 0x00, 0x00]);
        out.extend_from_slice(&[0xff, 0xc0, 0x00, 0x0b, 0x08, 0x0b, 0xb8, 0x0f, 0xa0]);
        out.extend_from_slice(&[0x01, 0x01, 0x11, 0x00]);
        out
    }

    #[test]
    fn reads_jpeg_frames_and_applies_the_exif_orientation() {
        assert_eq!(size(&jpeg_with(None)), Some((4000, 3000)));
        assert_eq!(size(&jpeg_with(Some(1))), Some((4000, 3000)));
        assert_eq!(size(&jpeg_with(Some(6))), Some((3000, 4000)));
        assert_eq!(size(&jpeg_with(Some(8))), Some((3000, 4000)));
    }

    #[test]
    fn rejects_unknown_and_cut_off_files() {
        assert_eq!(size(b""), None);
        assert_eq!(size(b"not a picture at all, just text"), None);
        assert_eq!(size(&[0xff, 0xd8, 0xff]), None);
        assert_eq!(size(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0"), None);
    }
}
