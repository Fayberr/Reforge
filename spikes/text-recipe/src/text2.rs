//! Coverage and composition observations. No fitted reference pixels enter the renderer.
use super::*;
use std::io::Write;
use windows::core::Interface;
pub(super) fn pairs(samples: &[Sample]) -> R<()> {
    // SAFETY: creates owned system interfaces, with no external state changes.
    unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let params = factory.CreateRenderingParams()?;
        println!(
            "render params gamma={} contrast={} grayscale={} cleartype={}",
            params.GetGamma(),
            params.GetEnhancedContrast(),
            params
                .cast::<IDWriteRenderingParams1>()?
                .GetGrayscaleEnhancedContrast(),
            params.GetClearTypeLevel()
        );
    }
    let mut csv = File::create("pairs.csv")?;
    writeln!(csv, "group,x,y,raw,corrected,bg,fg,observed")?;
    for s in samples.iter().filter(|s| s.group != "glyph") {
        let px = if s.group == "command" || s.group == "tab" {
            12.
        } else {
            14.
        };
        let mut layers = Vec::new();
        for corrected in [false, true] {
            let renderer = ModernText::with_options(
                "Segoe UI Variable",
                px,
                ModernTextOptions {
                    optical_size: Some(px * 0.75),
                    weight: if s.group == "tab" { 600 } else { 400 },
                    d2d_alpha: corrected,
                    ..Default::default()
                },
            )?;
            let mut layer = vec![0u8; (s.w * s.h) as usize];
            // verify uses layout (8,6), and samples start 2 pixels before the layout in x,
            // plus 2 pixels above it for the 12 px labels.
            let oy = if px == 12. { 2 } else { 0 };
            renderer.coverage(s.text, 0., 0., |masks| {
                for mask in masks {
                    let b = mask.bounds;
                    for y in b.top..b.bottom {
                        for x in b.left..b.right {
                            let (xx, yy) = (x + 2, y + oy);
                            if (0..s.w).contains(&xx) && (0..s.h).contains(&yy) {
                                layer[(yy * s.w + xx) as usize] = mask.alpha
                                    [((y - b.top) * (b.right - b.left) + x - b.left) as usize];
                            }
                        }
                    }
                }
            })?;
            layers.push(layer);
        }
        for y in 0..s.h {
            for x in 0..s.w {
                let i = (y * s.w + x) as usize;
                writeln!(
                    csv,
                    "{},{},{},{},{},{},{},{}",
                    s.group,
                    s.x + x,
                    s.y + y,
                    layers[0][i],
                    layers[1][i],
                    s.bg & 255,
                    s.fg & 255,
                    s.pixels[i] & 255
                )?;
            }
        }
    }
    Ok(())
}

pub(super) fn composition(samples: &[Sample], hardware: bool) -> R<()> {
    for s in samples.iter().filter(|s| s.group != "glyph") {
        let px = if s.group == "command" || s.group == "tab" {
            12.
        } else {
            14.
        };
        let font = ModernText::with_weight(
            "Segoe UI Variable",
            px,
            if s.group == "tab" { 600 } else { 400 },
        )?;
        let mut canvas = Canvas::new(240, 48)?;
        for gamma in [1., 1.4, 1.8, 2.2] {
            let font = ModernText::with_options(
                "Segoe UI Variable",
                px,
                ModernTextOptions {
                    weight: if s.group == "tab" { 600 } else { 400 },
                    optical_size: Some(px * 0.75),
                    render_gamma: Some(gamma),
                    ..Default::default()
                },
            )?;
            font.probe_warp(
                &mut canvas,
                s.text,
                s.bg,
                if s.group == "search" { 0xffffff } else { s.fg },
                if s.group == "search" { 197 } else { 255 },
                hardware,
            )?;
            let (n, e) = score(s, canvas.pixels(), 240, 6, if px == 12. { 4 } else { 6 });
            println!(
                "composition hardware={hardware} gamma {gamma} {} {:?}: {n} abs {e}",
                s.group, s.text
            );
        }
        let _ = font;
    }
    Ok(())
}

pub(super) fn surface(samples: &[Sample]) -> R<()> {
    use std::{sync::atomic::Ordering, time::Instant};
    for s in samples.iter().filter(|s| s.group != "glyph") {
        let px = if s.group == "command" || s.group == "tab" {
            12.
        } else {
            14.
        };
        let init = Instant::now();
        let font = ModernText::with_weight(
            "Segoe UI Variable",
            px,
            if s.group == "tab" { 600 } else { 400 },
        )?;
        let init_us = init.elapsed().as_secs_f64() * 1e6;
        let mut canvas = Canvas::new(240, 48)?;
        canvas.clear(s.bg);
        let surface = reforge_ui::TextSurface {
            premultiplied: if s.group == "tab" { 0x1a1a1a } else { 0x272727 },
            alpha: if s.group == "tab" { 211 } else { 213 },
            backdrop: 0x1f1f1f,
        };
        let draw = |canvas: &mut Canvas| {
            if s.group == "command" {
                font.draw(canvas, 8., 6., s.text, s.fg)
            } else {
                font.draw_on_surface(
                    canvas,
                    (8., 6.),
                    s.text,
                    0xffffff,
                    if s.group == "search" { 197 } else { 255 },
                    surface,
                )
            }
        };
        let start = Instant::now();
        draw(&mut canvas)?;
        let first_us = start.elapsed().as_secs_f64() * 1e6;
        let (bad, error) = score(s, canvas.pixels(), 240, 6, if px == 12. { 4 } else { 6 });
        let mut times = Vec::with_capacity(1000);
        let before = crate::ALLOCATIONS.load(Ordering::Relaxed);
        for _ in 0..1000 {
            canvas.clear(s.bg);
            let start = Instant::now();
            draw(&mut canvas)?;
            times.push(start.elapsed().as_nanos());
        }
        let allocations = crate::ALLOCATIONS.load(Ordering::Relaxed) - before;
        times.sort_unstable();
        println!(
            "SURFACE {} {:?}: {bad} differences abs={error}; init {init_us:.1} us, first draw {first_us:.1} us; warm median {:.1} us, p95 {:.1} us; allocations {allocations}",
            s.group,
            s.text,
            times[500] as f64 / 1000.,
            times[950] as f64 / 1000.
        );
        assert_eq!(allocations, 0);
        if s.group != "tab" {
            assert_eq!(bad, 0);
        }
    }
    // Stress the shared software target with concurrent mask creation, not only cached draws.
    let workers: Vec<_> = (0..4)
        .map(|_| {
            std::thread::spawn(|| -> std::result::Result<u64, String> {
                let mut sum = 0u64;
                let mut canvas = Canvas::new(240, 48).map_err(|e| e.to_string())?;
                let font = ModernText::new("Segoe UI Variable", 14.).map_err(|e| e.to_string())?;
                for i in 0..32 {
                    canvas.clear(0x2c2c2c);
                    font.draw(&mut canvas, 8., 6., &format!("{i} Unicode Ω 中"), 0xffffff)
                        .map_err(|e| e.to_string())?;
                    sum = sum.wrapping_add(
                        canvas
                            .pixels()
                            .iter()
                            .map(|p| (*p & 0xffffff) as u64)
                            .sum::<u64>(),
                    );
                }
                Ok(sum)
            })
        })
        .collect();
    let mut hashes = Vec::new();
    for worker in workers {
        hashes.push(
            worker
                .join()
                .expect("text worker panicked")
                .map_err(std::io::Error::other)?,
        );
    }
    assert!(hashes.iter().all(|h| *h == hashes[0]));
    println!("shared software context concurrent masks: PASS (four threads, 32 labels each)");
    Ok(())
}
