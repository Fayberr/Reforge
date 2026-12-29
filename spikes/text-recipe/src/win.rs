#[path = "text2.rs"]
mod text2;
use reforge_ui::{Canvas, ModernText, modern_text::ModernTextOptions};
use std::{fs::File, io::BufReader};
use windows::Win32::Graphics::DirectWrite::*;
type R<T> = Result<T, Box<dyn std::error::Error>>;
pub(crate) struct Sample {
    text: &'static str,
    group: &'static str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    bg: u32,
    fg: u32,
    pixels: Vec<u32>,
}
fn samples(path: &str) -> R<Vec<Sample>> {
    let mut dec = png::Decoder::new(BufReader::new(File::open(path)?)).read_info()?;
    let mut buf = vec![0; dec.output_buffer_size()];
    let info = dec.next_frame(&mut buf)?;
    let mut samples = Vec::new();
    for (group, text, x, y, w, h) in [
        ("glyph", "N", 49, 103, 11, 19),
        ("glyph", "e", 59, 103, 8, 19),
        ("glyph", "u", 66, 103, 8, 19),
        ("command", "Neu", 48, 103, 27, 19),
        ("command", "Sortieren", 434, 103, 50, 19),
        ("command", "Anzeigen", 549, 103, 52, 19),
        ("command", "Vorschau", 1836, 103, 55, 19),
        ("crumb", "Dieser PC", 280, 54, 62, 20),
        ("crumb", "Volume (X:)", 381, 54, 72, 20),
        ("crumb", ".Development", 493, 54, 90, 20),
        ("search", ".Development durchsuchen", 1415, 54, 180, 20),
        ("tab", ".Development", 48, 14, 86, 20),
    ] {
        let mut pixels = Vec::new();
        for yy in y..y + h {
            for xx in x..x + w {
                let i = ((yy as u32 * info.width + xx as u32) * 4) as usize;
                pixels.push((buf[i] as u32) << 16 | (buf[i + 1] as u32) << 8 | buf[i + 2] as u32);
            }
        }
        let mut counts = std::collections::HashMap::new();
        for p in &pixels {
            *counts.entry(*p).or_insert(0) += 1;
        }
        let bg = *counts.iter().max_by_key(|(_, n)| **n).unwrap().0;
        let fg = *pixels.iter().max().unwrap();
        let nongray = pixels
            .iter()
            .filter(|p| (*p & 255) != ((*p >> 8) & 255) || (*p & 255) != ((*p >> 16) & 255))
            .count();
        println!(
            "sample {group} {text:?} ({x},{y},{w},{h}) bg={bg:06x} fg={fg:06x} nongray={nongray}"
        );
        samples.push(Sample {
            text,
            group,
            x,
            y,
            w,
            h,
            bg,
            fg,
            pixels,
        });
    }
    Ok(samples)
}
fn score(s: &Sample, pixels: &[u32], stride: i32, ox: i32, oy: i32) -> (u32, u64) {
    let mut bad = 0;
    let mut error = 0;
    for yy in 0..s.h {
        for xx in 0..s.w {
            let a = s.pixels[(yy * s.w + xx) as usize] & 255;
            let b = pixels[((yy + oy) * stride + xx + ox) as usize] & 255;
            bad += u32::from(a != b);
            error += a.abs_diff(b) as u64;
        }
    }
    (bad, error)
}
pub fn run() -> R<()> {
    let args: Vec<_> = std::env::args().collect();
    let mut samples = samples(args.get(1).ok_or("reference path required")?)?;
    let mode = args.get(2).map(String::as_str).unwrap_or("base");
    if mode == "warp" || mode == "hardware" {
        return text2::composition(&samples, mode == "hardware");
    }
    if mode == "surface" {
        return text2::surface(&samples);
    }
    if mode == "pairs" {
        return text2::pairs(&samples);
    }
    if mode == "verify" {
        return verify(&samples);
    }
    let glyphs = mode.contains("glyph");
    samples.retain(|s| (s.group == "glyph") == glyphs);
    let masks = mode.starts_with("mask");
    let mode = mode.strip_prefix("mask-").unwrap_or(mode);
    let mode = mode.strip_prefix("glyph").unwrap_or(mode);
    let samples = if masks {
        samples
            .into_iter()
            .map(|mut s| {
                let mut palette: Vec<_> = s.pixels.iter().map(|p| p & 255).collect();
                palette.sort_unstable();
                palette.dedup();
                if s.group == "glyph" {
                    palette = vec![
                        25, 53, 80, 103, 124, 142, 158, 172, 185, 195, 204, 214, 222, 230, 238,
                        246, 255,
                    ];
                }
                let mut levels = Vec::new();
                for p in palette {
                    if levels.last().is_none_or(|v| p > v + 1) {
                        levels.push(p);
                    }
                }
                println!("coverage palette {:?}: {:?}", s.text, levels);
                for p in &mut s.pixels {
                    let v = *p & 255;
                    let i = levels
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, p)| p.abs_diff(v))
                        .unwrap()
                        .0;
                    let a = ((i * 255 + 8) / 16) as u32;
                    *p = a * 0x010101;
                }
                s.bg = 0;
                s.fg = 0xffffff;
                s
            })
            .collect()
    } else {
        samples
    };
    let mut canvas = Canvas::new(240, 48)?;
    for s in &samples {
        let sizes: Vec<f32> = if mode == "wide" {
            vec![11., 12., 13., 14.]
        } else if mode == "font" {
            vec![10., 11., 11.5, 12., 12.5, 13., 13.5, 14., 14.5, 15., 16.]
        } else {
            vec![
                if s.group == "command" || s.group == "tab" || s.group == "glyph" {
                    12.
                } else {
                    14.
                },
            ]
        };
        let faces = if mode == "font" || mode == "wide" || mode == "gdi" {
            vec![
                "Segoe UI Variable Small",
                "Segoe UI Variable Text",
                "Segoe UI Variable Display",
                "Segoe UI",
            ]
        } else {
            vec![
                if s.group == "command" || s.group == "tab" || s.group == "glyph" {
                    "Segoe UI Variable Small"
                } else {
                    "Segoe UI Variable Text"
                },
            ]
        };
        let mut results = Vec::new();
        if mode == "tabaxes" && s.group != "tab" {
            continue;
        }
        for face in faces {
            for px in &sizes {
                let mut opts = Vec::new();
                if mode == "wide" {
                    for weight in [300, 325, 350, 375, 400, 425, 450, 475, 500] {
                        for rendering in [
                            DWRITE_RENDERING_MODE1_NATURAL,
                            DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC,
                        ] {
                            opts.push(ModernTextOptions {
                                weight,
                                rendering,
                                ..Default::default()
                            });
                        }
                    }
                } else if mode == "recipe" || mode == "direct" || mode == "outline" {
                    opts.push(ModernTextOptions {
                        optical_size: Some(px * 0.75),
                        weight: if s.group == "tab" { 600 } else { 400 },
                        d2d_alpha: !masks || mode == "outline",
                        rendering: if mode == "outline" {
                            DWRITE_RENDERING_MODE1_OUTLINE
                        } else {
                            DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC
                        },
                        ..Default::default()
                    });
                } else if mode == "tabaxes" {
                    for i in 0..=16 {
                        for weight in (500..=700).step_by(5) {
                            opts.push(ModernTextOptions {
                                weight,
                                optical_size: Some(8. + i as f32 / 4.),
                                ..Default::default()
                            });
                        }
                    }
                } else if mode == "axesfine" {
                    for i in 0..=16 {
                        for weight in (400..=500).step_by(5) {
                            opts.push(ModernTextOptions {
                                weight,
                                optical_size: Some(8. + i as f32 / 4.),
                                ..Default::default()
                            });
                        }
                    }
                } else if mode == "axes" {
                    for opsz in [8., 10., 12., 14., 16., 18., 20., 24., 32., 36.] {
                        for weight in [350, 400, 450] {
                            opts.push(ModernTextOptions {
                                weight,
                                optical_size: Some(opsz),
                                ..Default::default()
                            });
                        }
                    }
                } else if mode == "a8" {
                    opts.push(ModernTextOptions {
                        a8_alpha: true,
                        ..Default::default()
                    });
                } else if mode == "d2d" {
                    opts.push(ModernTextOptions {
                        d2d_alpha: true,
                        ..Default::default()
                    });
                } else if mode == "native" {
                    opts.push(ModernTextOptions {
                        native_alpha: true,
                        ..Default::default()
                    });
                } else if mode == "layout" {
                    for layout_mode in [0, 1, 2] {
                        opts.push(ModernTextOptions {
                            layout_mode,
                            ..Default::default()
                        });
                    }
                } else if mode == "advance" {
                    for advance_quantum in [0., 1., 0.5, 0.25, 1. / 64.] {
                        for measuring in [
                            DWRITE_MEASURING_MODE_NATURAL,
                            DWRITE_MEASURING_MODE_GDI_CLASSIC,
                            DWRITE_MEASURING_MODE_GDI_NATURAL,
                        ] {
                            opts.push(ModernTextOptions {
                                advance_quantum,
                                measuring,
                                ..Default::default()
                            });
                        }
                    }
                } else if mode == "grid" {
                    for grid_fit in [
                        DWRITE_GRID_FIT_MODE_DEFAULT,
                        DWRITE_GRID_FIT_MODE_DISABLED,
                        DWRITE_GRID_FIT_MODE_ENABLED,
                    ] {
                        for rendering in [
                            DWRITE_RENDERING_MODE1_NATURAL,
                            DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC,
                            DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC_DOWNSAMPLED,
                        ] {
                            for antialias in [
                                DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE,
                                DWRITE_TEXT_ANTIALIAS_MODE_CLEARTYPE,
                            ] {
                                opts.push(ModernTextOptions {
                                    grid_fit,
                                    rendering,
                                    antialias,
                                    ..Default::default()
                                });
                            }
                        }
                    }
                } else if mode == "blend" {
                    for power in [
                        0.5, 0.6, 0.7, 0.8, 0.9, 1., 1.1, 1.2, 1.4, 1.6, 1.8, 2., 2.2,
                    ] {
                        for contrast in [0., 0.5, 1.] {
                            opts.push(ModernTextOptions {
                                coverage_power: power,
                                contrast,
                                ..Default::default()
                            });
                        }
                    }
                } else {
                    opts.push(ModernTextOptions::default());
                }
                for opt in opts {
                    let renderer = ModernText::with_options(face, *px, opt)?;
                    if mode == "axes" {
                        println!(
                            "axes opsz={:?} weight={} width={} actual={:?}",
                            opt.optical_size,
                            opt.weight,
                            renderer.width(s.text)?,
                            renderer.font_axes(s.text)?
                        );
                    }
                    if mode == "base" {
                        renderer.coverage(s.text, 0., 0., |masks| {
                            let mut a: Vec<_> =
                                masks.iter().flat_map(|m| m.alpha.iter().copied()).collect();
                            a.sort_unstable();
                            a.dedup();
                            println!("raw palette {:?}: {:?}", s.text, a);
                        })?;
                    }
                    let mut best = (u32::MAX, u64::MAX, 0., 0., 0, 0);
                    let steps = if mode == "frac" || mode == "axesfine" || mode == "tabaxes" {
                        16
                    } else {
                        4
                    };
                    for fy in 0..if mode == "axesfine" || mode == "tabaxes" {
                        1
                    } else {
                        steps
                    } {
                        for fx in 0..steps {
                            canvas.clear(s.bg);
                            if mode == "direct" {
                                renderer.draw_direct(
                                    &mut canvas,
                                    8. + fx as f32 / steps as f32,
                                    6. + fy as f32 / steps as f32,
                                    s.text,
                                    s.fg,
                                )?;
                            } else if mode == "gdi" {
                                crate::gdi::draw(
                                    &mut canvas,
                                    face,
                                    *px,
                                    s.text,
                                    8. + fx as f32 / steps as f32,
                                    6. + fy as f32 / steps as f32,
                                    s.fg,
                                )?;
                            } else {
                                renderer.draw(
                                    &mut canvas,
                                    8. + fx as f32 / steps as f32,
                                    6. + fy as f32 / steps as f32,
                                    s.text,
                                    s.fg,
                                )?;
                            }
                            if masks {
                                for p in canvas.pixels_mut() {
                                    let v = *p & 255;
                                    let a = ((v * 16 + 127) / 255 * 255 + 8) / 16;
                                    *p = a * 0x010101;
                                }
                            }
                            for oy in 0..12 {
                                for ox in 3..12 {
                                    let (bad, err) = score(s, canvas.pixels(), 240, ox, oy);
                                    if (bad, err) < (best.0, best.1) {
                                        best = (
                                            bad,
                                            err,
                                            fx as f32 / steps as f32,
                                            fy as f32 / steps as f32,
                                            ox,
                                            oy,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    results.push((best, face, *px, opt));
                }
            }
        }
        results.sort_by_key(|r| (r.0.0, r.0.1));
        let (best, face, px, opt) = &results[0];
        let renderer = ModernText::with_options(face, *px, *opt)?;
        canvas.clear(s.bg);
        if mode == "gdi" {
            crate::gdi::draw(
                &mut canvas,
                face,
                *px,
                s.text,
                8. + best.2,
                6. + best.3,
                s.fg,
            )?;
        } else if mode == "direct" {
            renderer.draw_direct(&mut canvas, 8. + best.2, 6. + best.3, s.text, s.fg)?;
        } else {
            renderer.draw(&mut canvas, 8. + best.2, 6. + best.3, s.text, s.fg)?;
        }
        let mut out = Vec::new();
        for yy in 0..s.h {
            for side in 0..2 {
                for xx in 0..s.w {
                    let p = if side == 0 {
                        s.pixels[(yy * s.w + xx) as usize]
                    } else {
                        canvas.pixels()[((yy + best.5) * 240 + xx + best.4) as usize]
                    };
                    out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
                }
            }
        }
        let mut enc = png::Encoder::new(
            File::create(format!(
                "{}-{}.png",
                s.group,
                s.text.replace([' ', ':', '(', ')'], "")
            ))?,
            s.w as u32 * 2,
            s.h as u32,
        );
        enc.set_color(png::ColorType::Rgb);
        enc.write_header()?.write_image_data(&out)?;
        for (best, face, px, opt) in results.iter().take(3) {
            println!(
                "BEST {} {:?}: bad={} abs={} face={face} px={px} phase=({}, {}) origin=({}, {}) opt={opt:?}",
                s.group,
                s.text,
                best.0,
                best.1,
                best.2,
                best.3,
                s.x + 8 - best.4,
                s.y + 6 - best.5
            );
        }
    }
    Ok(())
}

fn verify(samples: &[Sample]) -> R<()> {
    use std::{io::Write, sync::atomic::Ordering, time::Instant};
    let mut totals: std::collections::BTreeMap<&str, (u32, u32, u64)> =
        std::collections::BTreeMap::new();
    for s in samples.iter().filter(|s| s.group != "glyph") {
        let (face, px) = if s.group == "command" || s.group == "tab" {
            ("Segoe UI Variable Small", 12.)
        } else {
            ("Segoe UI Variable Text", 14.)
        };
        for scale in [2, 3] {
            let renderer = ModernText::with_options(
                face,
                px * scale as f32,
                ModernTextOptions {
                    optical_size: Some(px * 0.75),
                    weight: if s.group == "tab" { 600 } else { 400 },
                    d2d_alpha: true,
                    ..Default::default()
                },
            )?;
            let mut large = Canvas::new(240 * scale, 48 * scale)?;
            large.clear(s.bg);
            renderer.draw(
                &mut large,
                8. * scale as f32,
                6. * scale as f32,
                s.text,
                s.fg,
            )?;
            let mut down = Canvas::new(240, 48)?;
            for yy in 0..48 {
                for xx in 0..240 {
                    let mut sum = [0u32; 3];
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let p = large.pixels()
                                [((yy * scale + sy) * 240 * scale + xx * scale + sx) as usize];
                            for (i, shift) in [0, 8, 16].iter().enumerate() {
                                sum[i] += (p >> shift) & 255;
                            }
                        }
                    }
                    let mut rgb = 0;
                    for (i, shift) in [0, 8, 16].iter().enumerate() {
                        rgb |= ((sum[i] + (scale * scale / 2) as u32) / (scale * scale) as u32)
                            << shift;
                    }
                    down.pixels_mut()[(yy * 240 + xx) as usize] = rgb;
                }
            }
            let (n, e) = score(
                s,
                down.pixels(),
                240,
                6,
                if s.group == "command" || s.group == "tab" {
                    4
                } else {
                    6
                },
            );
            println!(
                "SCALE{scale} {} {:?}: {n} differing abs={e}",
                s.group, s.text
            );
        }
        let init = Instant::now();
        let renderer = if s.group == "tab" {
            ModernText::with_weight(face, px, 600)?
        } else {
            ModernText::new(face, px)?
        };
        let init_us = init.elapsed().as_secs_f64() * 1e6;
        let mut canvas = Canvas::new(240, 48)?;
        canvas.clear(s.bg);
        let first = Instant::now();
        renderer.draw(&mut canvas, 8., 6., s.text, s.fg)?;
        let first_us = first.elapsed().as_secs_f64() * 1e6;
        let (ox, oy) = (
            6,
            if s.group == "command" || s.group == "tab" {
                4
            } else {
                6
            },
        );
        let (bad, error) = score(s, canvas.pixels(), 240, ox, oy);
        if s.group == "search" {
            let mut opacity_canvas = Canvas::new(240, 48)?;
            opacity_canvas.clear(s.bg);
            renderer.draw_with_opacity(&mut opacity_canvas, (8., 6.), s.text, 0xffffff, 197)?;
            let (n, e) = score(s, opacity_canvas.pixels(), 240, ox, oy);
            println!("OPACITY white at 197/255: {n} differing abs={e}");
        }
        let mut csv = File::create(format!(
            "{}-{}.csv",
            s.group,
            s.text.replace([' ', ':', '(', ')'], "")
        ))?;
        writeln!(csv, "x,y,reference_rgb,rendered_rgb")?;
        let mut max_delta = 0;
        let mut rgba = Vec::new();
        for yy in 0..s.h {
            for side in 0..3 {
                for xx in 0..s.w {
                    let a = s.pixels[(yy * s.w + xx) as usize];
                    let b = canvas.pixels()[((yy + oy) * 240 + xx + ox) as usize];
                    if side == 0 && a != b {
                        writeln!(csv, "{},{},{a:06x},{b:06x}", s.x + xx, s.y + yy)?;
                        max_delta = max_delta.max((a & 255).abs_diff(b & 255));
                    }
                    let p = match side {
                        0 => a,
                        1 => b,
                        _ => {
                            if a != b {
                                0xff0000
                            } else {
                                s.bg
                            }
                        }
                    };
                    rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
                }
            }
        }
        let mut enc = png::Encoder::new(
            File::create(format!(
                "verify-{}-{}.png",
                s.group,
                s.text.replace([' ', ':', '(', ')'], "")
            ))?,
            s.w as u32 * 3,
            s.h as u32,
        );
        enc.set_color(png::ColorType::Rgb);
        enc.write_header()?.write_image_data(&rgba)?;
        let mut times = Vec::with_capacity(1000);
        let before = crate::ALLOCATIONS.load(Ordering::Relaxed);
        for _ in 0..1000 {
            canvas.clear(s.bg);
            let start = Instant::now();
            renderer.draw(&mut canvas, 8., 6., s.text, s.fg)?;
            times.push(start.elapsed().as_secs_f64() * 1e6);
        }
        let allocations = crate::ALLOCATIONS.load(Ordering::Relaxed) - before;
        times.sort_by(f64::total_cmp);
        println!(
            "VERIFY {} {:?}: {bad}/{} abs={error} max_delta={max_delta} init_us={init_us:.1} first_us={first_us:.1} warm_p50_us={:.2} warm_p99_us={:.2} rust_allocations={allocations}",
            s.group,
            s.text,
            s.w * s.h,
            times[500],
            times[990]
        );
        if allocations != 0 {
            return Err("warm draw allocated".into());
        }
        let total = totals.entry(s.group).or_default();
        total.0 += bad;
        total.1 += (s.w * s.h) as u32;
        total.2 += error;
    }
    for (group, (bad, pixels, error)) in totals {
        println!("TOTAL {group}: {bad}/{pixels} abs={error}");
    }
    let renderer = ModernText::new("Segoe UI Variable Small", 12.)?;
    let mut full = Canvas::new(160, 80)?;
    full.clear(0x2c2c2c);
    renderer.draw(&mut full, 8.375, 6.125, "Äfi العربية 中文", 0xcfcfcf)?;
    let mut crop = Canvas::new(80, 20)?;
    crop.clear(0x2c2c2c);
    crop.set_origin(-5, -3);
    renderer.draw(&mut crop, 8.375, 6.125, "Äfi العربية 中文", 0xcfcfcf)?;
    for y in 0..20 {
        for x in 0..80 {
            if crop.pixels()[(y * 80 + x) as usize]
                != full.pixels()[((y + 3) * 160 + x + 5) as usize]
            {
                return Err("origin or clipping mismatch".into());
            }
        }
    }
    let mut edge = Canvas::new(40, 10)?;
    edge.clear(0x2c2c2c);
    edge.set_origin(-13, -13);
    renderer.draw(&mut edge, 8.375, 6.125, "Äfi العربية 中文", 0xcfcfcf)?;
    for y in 0..10 {
        for x in 0..40 {
            if edge.pixels()[(y * 40 + x) as usize]
                != full.pixels()[((y + 13) * 160 + x + 13) as usize]
            {
                return Err("corner clipping mismatch".into());
            }
        }
    }
    assert!(renderer.width("A ")? > renderer.width("A")?);
    assert_eq!(renderer.width("")?, 0.);
    assert!(ModernText::new("bad\0name", 12.).is_err());
    assert!(ModernText::new("Segoe UI", f32::NAN).is_err());
    renderer.draw(&mut crop, f32::INFINITY, 0., "A", 0xffffff)?;
    renderer.draw(&mut crop, 1e30, -1e30, "A", 0xffffff)?;
    let mut shared_canvas = Canvas::new(240, 48)?;
    shared_canvas.clear(0x191919);
    renderer.draw(&mut shared_canvas, 8., 6., "Neu", 0xffffff)?;
    for label in ["Sortieren", "Anzeigen", "Vorschau"] {
        shared_canvas.clear(0x191919);
        let t = Instant::now();
        renderer.draw(&mut shared_canvas, 8., 6., label, 0xffffff)?;
        println!(
            "REUSED FONT uncached {label:?}: {:.1} us",
            t.elapsed().as_secs_f64() * 1e6
        );
    }
    println!(
        "SELFTEST origin, clipping on four edges, fractional position, Unicode fallback, trailing space, empty text, invalid arguments: PASS"
    );
    Ok(())
}
