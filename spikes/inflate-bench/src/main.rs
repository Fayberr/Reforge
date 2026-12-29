//! `inflate-bench <dir> [count] [offset]`: pull the zlib stream out of real PNG files and time
//! several inflate implementations on it (libdeflate was measured once with libdeflater and
//! removed again: a C dependency breaks plain `cargo clippy --target x86_64-pc-windows-msvc`), one thread, files already in the OS cache. Read-only.

use std::{fs, path::PathBuf, time::Instant};

struct Stream {
    name: String,
    zlib: Vec<u8>,
    raw_len: usize,
}

fn be32(d: &[u8], at: usize) -> usize {
    u32::from_be_bytes(d[at..at + 4].try_into().unwrap()) as usize
}

fn load(path: &PathBuf) -> Option<Stream> {
    let d = fs::read(path).ok()?;
    if d.len() < 33 || d[..8] != [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a] {
        return None;
    }
    let (w, h, depth, color, interlace) = (be32(&d, 16), be32(&d, 20), d[24], d[25], d[28]);
    let bpp = match (depth, color, interlace) {
        (8, 2, 0) => 3,
        (8, 6, 0) => 4,
        _ => return None,
    };
    let mut zlib = Vec::new();
    let mut pos = 33;
    while pos + 12 <= d.len() {
        let len = be32(&d, pos);
        match &d[pos + 4..pos + 8] {
            b"IDAT" => zlib.extend_from_slice(&d[pos + 8..pos + 8 + len]),
            b"IEND" => break,
            _ => {}
        }
        pos += 12 + len;
    }
    Some(Stream {
        name: path.file_name()?.to_string_lossy().into_owned(),
        zlib,
        raw_len: h * (1 + w * bpp),
    })
}

fn checksum(b: &[u8]) -> u64 {
    b.iter()
        .step_by(97)
        .fold(0u64, |a, &x| a.wrapping_mul(31).wrapping_add(u64::from(x)))
}

/// fdeflate the way the thumbnail decoder uses it: small buffer, window compaction, nothing kept.
fn fdeflate_stream(zlib: &[u8], buf: &mut Vec<u8>, raw_len: usize) -> Option<u64> {
    const WINDOW: usize = 32 * 1024;
    let cap = WINDOW + 128 * 1024;
    buf.resize(cap, 0);
    let mut d = fdeflate::Decompressor::new();
    d.ignore_adler32();
    let (mut filled, mut total, mut pos, mut sum) = (0usize, 0usize, 0usize, 0u64);
    while total < raw_len {
        if filled == buf.len() {
            let keep = filled - WINDOW;
            sum = sum.wrapping_add(checksum(&buf[..keep]));
            buf.copy_within(keep..filled, 0);
            filled -= keep;
        }
        let (used, made) = d.read(&zlib[pos..], buf, filled, true).ok()?;
        pos += used;
        filled += made;
        total += made;
        if used == 0 && made == 0 {
            break;
        }
    }
    Some(sum ^ total as u64)
}

fn fdeflate_whole(zlib: &[u8], buf: &mut Vec<u8>, raw_len: usize) -> Option<u64> {
    buf.resize(raw_len + 64, 0);
    let mut d = fdeflate::Decompressor::new();
    d.ignore_adler32();
    let (_, made) = d.read(zlib, buf, 0, true).ok()?;
    Some(checksum(&buf[..made]) ^ made as u64)
}

fn zune(zlib: &[u8], raw_len: usize) -> Option<u64> {
    let opts = zune_inflate::DeflateOptions::default()
        .set_size_hint(raw_len)
        .set_confirm_checksum(false);
    let out = zune_inflate::DeflateDecoder::new_with_options(zlib, opts)
        .decode_zlib()
        .ok()?;
    Some(checksum(&out) ^ out.len() as u64)
}

fn miniz(zlib: &[u8]) -> Option<u64> {
    let out = miniz_oxide::inflate::decompress_to_vec_zlib(zlib).ok()?;
    Some(checksum(&out) ^ out.len() as u64)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = args.get(1).expect("inflate-bench <dir> [count] [offset]");
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(40);
    let offset: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")))
        .collect();
    paths.sort();
    let streams: Vec<Stream> = paths
        .iter()
        .skip(offset)
        .filter_map(load)
        .take(count)
        .collect();
    let raw: usize = streams.iter().map(|s| s.raw_len).sum();
    let packed: usize = streams.iter().map(|s| s.zlib.len()).sum();
    println!(
        "{} streams, {:.1} MB compressed, {:.1} MB raw (ratio {:.1}), avg raw {:.1} MB",
        streams.len(),
        packed as f64 / 1e6,
        raw as f64 / 1e6,
        raw as f64 / packed as f64,
        raw as f64 / 1e6 / streams.len() as f64
    );
    let mut buf = Vec::new();
    type Run<'a> = Box<dyn FnMut(&Stream) -> Option<u64> + 'a>;
    let mut buf2 = Vec::new();
    let runs: Vec<(&str, Run)> = vec![
        (
            "fdeflate stream (128K+32K buf)",
            Box::new(|s| fdeflate_stream(&s.zlib, &mut buf, s.raw_len)),
        ),
        (
            "fdeflate whole frame",
            Box::new(|s| fdeflate_whole(&s.zlib, &mut buf2, s.raw_len)),
        ),
        (
            "zune-inflate whole frame",
            Box::new(|s| zune(&s.zlib, s.raw_len)),
        ),
        ("miniz_oxide", Box::new(|s| miniz(&s.zlib))),
    ];
    for (name, mut run) in runs {
        let mut best = f64::MAX;
        let mut sums = Vec::new();
        for round in 0..4 {
            let t = Instant::now();
            let mut round_sums = Vec::new();
            for s in &streams {
                round_sums.push(run(s));
            }
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            if round > 0 {
                best = best.min(ms);
            }
            sums = round_sums;
        }
        let ok = sums.iter().filter(|x| x.is_some()).count();
        println!(
            "{name:34} {:7.2} ms/img  {:5.2} GB/s raw  ok {ok}/{}",
            best / streams.len() as f64,
            raw as f64 / 1e9 / (best / 1000.0),
            streams.len()
        );
    }
    // Same output from both whole-frame decoders?
    let mut agree = true;
    let mut b1 = Vec::new();
    for s in &streams {
        if fdeflate_whole(&s.zlib, &mut b1, s.raw_len) != zune(&s.zlib, s.raw_len) {
            agree = false;
            println!("MISMATCH {}", s.name);
        }
    }
    println!("whole-frame decoders agree: {agree}");
}
