//! Experiment: which glyph of the installed icon font is each icon of stock Explorer's menus?
//!
//! Usage: `glyph-match <dir of 24x24 png crops> [sheet.png] [Font_Name_With_Underscores]`. Every crop is cut out of a real
//! stock screenshot with the icon centred. The tool renders every code point of the private use
//! area at 14 to 17 px with the same grey scale DirectWrite path Reforge uses, and ranks them by
//! correlation with three masks of the crop: all ink, the white layer (the outline) and the blue
//! layer (the accent part some icons have). Read-only, Windows only.
#![allow(clippy::undocumented_unsafe_blocks)]

#[cfg(not(windows))]
fn main() {
    eprintln!("glyph-match runs on Windows only");
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use reforge_ui::{Canvas, ModernText, TextSurface};
    use std::path::PathBuf;

    const N: usize = 24;
    let args: Vec<String> = std::env::args().collect();
    let dir = PathBuf::from(args.get(1).expect("glyph-match <dir> [font]"));
    let font_name = args
        .get(3)
        .map_or_else(|| "Segoe Fluent Icons".to_string(), |s| s.replace('_', " "));
    let bg = 44.0f32;

    // Candidate glyph coverage maps, one per code point and size.
    struct Glyph {
        cp: u32,
        px: i32,
        map: Vec<f32>,
        ink: f32,
        bbox: (usize, usize, usize, usize),
    }
    let mut glyphs: Vec<Glyph> = Vec::new();
    let mut canvas = Canvas::new(N as i32, N as i32)?;
    let surface = TextSurface {
        premultiplied: 0,
        alpha: 255,
        backdrop: 0,
    };
    for px in [14, 15, 16, 17] {
        let font = ModernText::new(&font_name, px as f32)?;
        for cp in 0xE000u32..=0xF8FF {
            let Some(c) = char::from_u32(cp) else {
                continue;
            };
            canvas.fill_rect(0, 0, N as i32, N as i32, 0);
            let mut s = String::new();
            s.push(c);
            let _ = font.draw_on_surface(&mut canvas, (4.0, 3.0), &s, 0xffffff, 255, surface);
            let map: Vec<f32> = canvas
                .pixels()
                .iter()
                .map(|p| ((p >> 8) & 255) as f32 / 255.0)
                .collect();
            let ink: f32 = map.iter().sum();
            if ink < 3.0 {
                continue;
            }
            let (mut x0, mut y0, mut x1, mut y1) = (N, N, 0, 0);
            for y in 0..N {
                for x in 0..N {
                    if map[y * N + x] > 0.2 {
                        x0 = x0.min(x);
                        y0 = y0.min(y);
                        x1 = x1.max(x);
                        y1 = y1.max(y);
                    }
                }
            }
            glyphs.push(Glyph {
                cp,
                px,
                map,
                ink,
                bbox: (x0, y0, x1, y1),
            });
        }
    }
    println!("{} candidate glyph renders", glyphs.len());

    let mut files: Vec<_> = std::fs::read_dir(&dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "png"))
        .collect();
    files.sort();
    let sheet_cols = 10usize;
    let scale = 4usize;
    let cell = N * scale;
    let mut sheet_rows: Vec<Vec<u8>> = Vec::new();
    for file in files {
        let dec = png::Decoder::new(std::fs::File::open(&file)?);
        let mut reader = dec.read_info()?;
        let mut buf = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf)?;
        let ch = info.color_type.samples();
        assert!(info.width as usize == N && info.height as usize == N);
        let mut all = vec![0f32; N * N];
        let mut white = vec![0f32; N * N];
        let mut blue = vec![0f32; N * N];
        for i in 0..N * N {
            let (r, g, b) = (
                f32::from(buf[i * ch]),
                f32::from(buf[i * ch + 1]),
                f32::from(buf[i * ch + 2]),
            );
            all[i] = ((r.max(g).max(b) - bg) / (230.0 - bg)).clamp(0.0, 1.0);
            white[i] = ((r.min(g).min(b) - bg) / (230.0 - bg)).clamp(0.0, 1.0);
            blue[i] = ((b - r) / 150.0).clamp(0.0, 1.0);
        }
        println!("== {}", file.file_name().unwrap().to_string_lossy());
        for (name, mask) in [("ink", &all), ("white", &white), ("blue", &blue)] {
            let ink: f32 = mask.iter().sum();
            if ink < 3.0 {
                println!("  {name}: (none)");
                continue;
            }
            let mut best: Vec<(f32, u32, i32, i32, i32)> = Vec::new();
            for g in &glyphs {
                if (g.ink / ink) < 0.55 || (g.ink / ink) > 1.8 {
                    continue;
                }
                let _ = g.bbox;
                let norm_m: f32 = mask.iter().map(|v| v * v).sum::<f32>().sqrt();
                let norm_g: f32 = g.map.iter().map(|v| v * v).sum::<f32>().sqrt();
                let mut top = (0f32, 0i32, 0i32);
                for dy in -2i32..=2 {
                    for dx in -2i32..=2 {
                        let mut dot = 0f32;
                        for y in 0..N as i32 {
                            let sy = y + dy;
                            if !(0..N as i32).contains(&sy) {
                                continue;
                            }
                            for x in 0..N as i32 {
                                let sx = x + dx;
                                if !(0..N as i32).contains(&sx) {
                                    continue;
                                }
                                dot += mask[(y as usize) * N + x as usize]
                                    * g.map[(sy as usize) * N + sx as usize];
                            }
                        }
                        let score = dot / (norm_m * norm_g).max(1e-6);
                        if score > top.0 {
                            top = (score, dx, dy);
                        }
                    }
                }
                best.push((top.0, g.cp, g.px, top.1, top.2));
            }
            best.sort_by(|a, b| b.0.total_cmp(&a.0));
            if name == "ink" || name == "blue" {
                // contact sheet row: stock crop, then the 9 best distinct candidates
                let mut row = vec![0u8; cell * cell * 3 * sheet_cols];
                let mut put = |col: usize, f: &dyn Fn(usize, usize) -> [u8; 3]| {
                    for y in 0..cell {
                        for x in 0..cell {
                            let c = f(x / scale, y / scale);
                            let o = (y * cell * sheet_cols + col * cell + x) * 3;
                            row[o..o + 3].copy_from_slice(&c);
                        }
                    }
                };
                put(0, &|x, y| {
                    let i = (y * N + x) * ch;
                    [buf[i], buf[i + 1], buf[i + 2]]
                });
                let mut seen: Vec<Vec<u8>> = Vec::new();
                let mut col = 1;
                for (_, cp, px, dx, dy) in &best {
                    if col >= sheet_cols {
                        break;
                    }
                    let g = glyphs.iter().find(|g| g.cp == *cp && g.px == *px).unwrap();
                    let key: Vec<u8> = g.map.iter().map(|v| (v * 20.0) as u8).collect();
                    if seen.contains(&key) {
                        continue;
                    }
                    seen.push(key);
                    let (dx, dy) = (*dx, *dy);
                    put(col, &|x, y| {
                        let (sx, sy) = (x as i32 + dx, y as i32 + dy);
                        let v = if (0..N as i32).contains(&sx) && (0..N as i32).contains(&sy) {
                            g.map[sy as usize * N + sx as usize]
                        } else {
                            0.0
                        };
                        let c = (44.0 + v * (230.0 - 44.0)) as u8;
                        [c, c, c]
                    });
                    col += 1;
                }
                sheet_rows.push(row);
            }
            let shown: Vec<String> = best
                .iter()
                .take(4)
                .map(|(s, cp, px, dx, dy)| format!("U+{cp:04X} {px}px {s:.3} (shift {dx},{dy})"))
                .collect();
            println!("  {name}: {}", shown.join(" | "));
        }
    }
    if let Some(out) = args.get(2) {
        let rows = sheet_rows.len();
        let mut data = Vec::new();
        for r in &sheet_rows {
            data.extend_from_slice(r);
        }
        let mut enc = png::Encoder::new(
            std::io::BufWriter::new(std::fs::File::create(out)?),
            (cell * sheet_cols) as u32,
            (cell * rows) as u32,
        );
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&data)?;
        println!("sheet written to {out}");
    }
    Ok(())
}
