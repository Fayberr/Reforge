//! `diff a.png b.png [--out diff.png] [--rect x,y,w,h] [--threshold N]`: compare two screenshots pixel by pixel.
//!
//! Prints how many pixels differ (any colour channel), where (bounding box and the busiest 64 px
//! blocks) and the largest channel difference. With `--out` it writes a picture in which equal
//! pixels are dimmed and differing pixels are red. Runs on any host, so a capture fetched from the
//! PC can be compared on the build server.

use std::{fs::File, io::BufReader};

type R<T> = Result<T, Box<dyn std::error::Error>>;

pub struct Image {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

pub fn load(path: &str) -> R<Image> {
    let mut reader = png::Decoder::new(BufReader::new(File::open(path)?)).read_info()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf)?;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => buf[..info.buffer_size()]
            .chunks(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        other => return Err(format!("unsupported PNG colour type {other:?}").into()),
    };
    Ok(Image {
        w: info.width as usize,
        h: info.height as usize,
        rgba,
    })
}

#[derive(Debug, PartialEq)]
pub struct Stats {
    pub compared: usize,
    pub differing: usize,
    /// left, top, right (exclusive), bottom (exclusive) of all differing pixels.
    pub bbox: Option<(usize, usize, usize, usize)>,
    pub max_delta: u8,
    /// `(block x, block y, differing pixels)` of the busiest 64 px blocks, busiest first.
    pub blocks: Vec<(usize, usize, usize)>,
}

/// Compare the overlap of two images inside `rect` (x, y, w, h); `mark` receives every pixel
/// position and whether it differs.
pub fn compare(
    a: &Image,
    b: &Image,
    rect: Option<(usize, usize, usize, usize)>,
    threshold: u8,
    mut mark: impl FnMut(usize, usize, bool),
) -> Stats {
    let (w, h) = (a.w.min(b.w), a.h.min(b.h));
    let (x0, y0, x1, y1) = match rect {
        Some((x, y, rw, rh)) => (x.min(w), y.min(h), (x + rw).min(w), (y + rh).min(h)),
        None => (0, 0, w, h),
    };
    let mut stats = Stats {
        compared: 0,
        differing: 0,
        bbox: None,
        max_delta: 0,
        blocks: Vec::new(),
    };
    let mut blocks = std::collections::HashMap::<(usize, usize), usize>::new();
    for y in y0..y1 {
        for x in x0..x1 {
            stats.compared += 1;
            let pa = &a.rgba[(y * a.w + x) * 4..][..3];
            let pb = &b.rgba[(y * b.w + x) * 4..][..3];
            let delta = (0..3)
                .map(|i| pa[i].abs_diff(pb[i]))
                .max()
                .unwrap_or_default();
            let differs = delta > threshold;
            mark(x, y, differs);
            if differs {
                stats.differing += 1;
                stats.max_delta = stats.max_delta.max(delta);
                stats.bbox = Some(match stats.bbox {
                    None => (x, y, x + 1, y + 1),
                    Some((l, t, r, bm)) => (l.min(x), t.min(y), r.max(x + 1), bm.max(y + 1)),
                });
                *blocks.entry((x / 64, y / 64)).or_default() += 1;
            }
        }
    }
    let mut v: Vec<_> = blocks
        .into_iter()
        .map(|((bx, by), n)| (bx, by, n))
        .collect();
    v.sort_by(|p, q| q.2.cmp(&p.2).then(p.1.cmp(&q.1)).then(p.0.cmp(&q.0)));
    v.truncate(12);
    stats.blocks = v;
    stats
}

fn threshold_arg(args: &[String]) -> u8 {
    args.iter()
        .position(|a| a == "--threshold")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

fn rect_arg(args: &[String]) -> Option<(usize, usize, usize, usize)> {
    let i = args.iter().position(|a| a == "--rect")?;
    let v: Vec<usize> = args
        .get(i + 1)?
        .split(',')
        .filter_map(|x| x.parse().ok())
        .collect();
    match v[..] {
        [x, y, w, h] => Some((x, y, w, h)),
        _ => None,
    }
}

pub fn run(args: &[String]) -> R<()> {
    let files: Vec<&String> = args
        .iter()
        .enumerate()
        .filter(|(i, a)| {
            !a.starts_with("--")
                && (*i == 0 || !matches!(args[i - 1].as_str(), "--out" | "--rect" | "--threshold"))
        })
        .map(|(_, a)| a)
        .collect();
    let [pa, pb] = files[..] else {
        return Err("usage: diff <a.png> <b.png> [--out diff.png] [--rect x,y,w,h]".into());
    };
    let (a, b) = (load(pa)?, load(pb)?);
    if (a.w, a.h) != (b.w, b.h) {
        println!(
            "sizes differ: {}x{} against {}x{}, comparing the overlap",
            a.w, a.h, b.w, b.h
        );
    }
    let out = args
        .iter()
        .position(|x| x == "--out")
        .and_then(|i| args.get(i + 1));
    let (w, h) = (a.w.min(b.w), a.h.min(b.h));
    let mut picture = vec![0u8; w * h * 4];
    let stats = compare(
        &a,
        &b,
        rect_arg(args),
        threshold_arg(args),
        |x, y, differs| {
            let o = (y * w + x) * 4;
            let src = &a.rgba[(y * a.w + x) * 4..][..3];
            if differs {
                picture[o..o + 4].copy_from_slice(&[255, 0, 0, 255]);
            } else {
                picture[o..o + 4].copy_from_slice(&[src[0] / 4, src[1] / 4, src[2] / 4, 255]);
            }
        },
    );
    println!(
        "{} of {} pixels differ ({:.3} percent), largest channel difference {}",
        stats.differing,
        stats.compared,
        100.0 * stats.differing as f64 / stats.compared.max(1) as f64,
        stats.max_delta
    );
    if let Some((l, t, r, bm)) = stats.bbox {
        println!("bounding box of the differences: x {l}..{r}, y {t}..{bm}");
    }
    for (bx, by, n) in &stats.blocks {
        println!(
            "  block x {}..{} y {}..{}: {n} pixels",
            bx * 64,
            bx * 64 + 64,
            by * 64,
            by * 64 + 64
        );
    }
    if let Some(path) = out {
        let mut enc = png::Encoder::new(File::create(path)?, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&picture)?;
        println!("wrote {path}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: usize, h: usize, v: u8) -> Image {
        Image {
            w,
            h,
            rgba: vec![v; w * h * 4],
        }
    }

    #[test]
    fn equal_images_have_no_differences() {
        let s = compare(&flat(4, 4, 9), &flat(4, 4, 9), None, 0, |_, _, _| {});
        assert_eq!((s.compared, s.differing, s.bbox), (16, 0, None));
    }

    #[test]
    fn one_changed_pixel_is_found_with_its_box_and_delta() {
        let a = flat(8, 8, 10);
        let mut b = flat(8, 8, 10);
        b.rgba[(3 * 8 + 5) * 4 + 1] = 17;
        let s = compare(&a, &b, None, 0, |_, _, _| {});
        assert_eq!(s.differing, 1);
        assert_eq!(s.bbox, Some((5, 3, 6, 4)));
        assert_eq!(s.max_delta, 7);
        assert_eq!(s.blocks, vec![(0, 0, 1)]);
    }

    #[test]
    fn rect_limits_the_comparison() {
        let a = flat(8, 8, 10);
        let mut b = flat(8, 8, 10);
        b.rgba[0] = 99;
        let s = compare(&a, &b, Some((4, 4, 4, 4)), 0, |_, _, _| {});
        assert_eq!((s.compared, s.differing), (16, 0));
    }

    #[test]
    fn threshold_ignores_small_differences() {
        let a = flat(4, 4, 10);
        let mut b = flat(4, 4, 11);
        b.rgba[0] = 40;
        let s = compare(&a, &b, None, 1, |_, _, _| {});
        assert_eq!((s.differing, s.max_delta), (1, 30));
    }

    #[test]
    fn no_em_dash_in_this_file() {
        assert!(!include_str!("diff.rs").contains('\u{2014}'));
    }
}
