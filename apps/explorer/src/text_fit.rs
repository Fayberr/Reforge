//! `--text-fit`: find which DirectWrite settings reproduce a piece of stock text pixel for pixel.
//!
//! `reforge-explorer --text-fit <reference.png> --crop x,y,w,h --text "alpha.txt" [--bg 25,25,25]
//! [--fg 255,255,255] [--sizes 12,15]` draws the text under many font, size and rendering settings
//! onto the same background and prints the settings with the smallest summed colour error inside
//! the crop. Origins are searched in quarter pixels.

use reforge_ui::{Canvas, modern_text::ModernText};
use windows::Win32::Graphics::DirectWrite::*;

use crate::parity::Reference;

type R<T> = Result<T, Box<dyn std::error::Error>>;

pub fn run(reference: &str, crop: &str, text: &str, bg: u32, fg: u32, sizes: &[f32]) -> R<()> {
    let r = Reference::load(reference)?;
    let nums: Vec<usize> = crop
        .split(',')
        .filter_map(|n| n.trim().parse().ok())
        .collect();
    let [cx, cy, cw, ch] = nums[..] else {
        return Err("--crop needs x,y,w,h".into());
    };
    let modes: [(&str, DWRITE_RENDERING_MODE1); 3] = [
        (
            "natural-symmetric",
            DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC,
        ),
        ("natural", DWRITE_RENDERING_MODE1_NATURAL),
        ("gdi-natural", DWRITE_RENDERING_MODE1_GDI_NATURAL),
    ];
    let mut fonts: Vec<(&str, Option<f32>, f32)> = Vec::new();
    for &px in sizes {
        fonts.push(("Segoe UI", None, px));
        fonts.push(("Segoe UI Variable", Some(0.0), px));
        fonts.push(("Segoe UI Variable", Some(0.75), px));
    }
    let mut results: Vec<(usize, String)> = Vec::new();
    for (face, opsz, px) in &fonts {
        for (mode_name, mode) in &modes {
            for gamma in [1.0f32, 1.8] {
                for contrast in [0.0f32, 0.5] {
                    let options = reforge_ui::modern_text::ModernTextOptions {
                        weight: 400,
                        optical_size: opsz.map(|k| if k == 0.0 { 9.0 } else { px * k }),
                        rendering: *mode,
                        antialias: DWRITE_TEXT_ANTIALIAS_MODE_CLEARTYPE,
                        render_gamma: Some(gamma),
                        enhanced_contrast: Some(contrast),
                        cleartype_level: Some(1.0),
                        ..Default::default()
                    };
                    let Ok(font) = ModernText::with_options(face, *px, options) else {
                        continue;
                    };
                    let mut best: Option<(usize, f32, f32)> = None;
                    for dyi in -8..=16 {
                        let dy = dyi as f32 / 4.0;
                        for dxi in -8..=32 {
                            let dx = dxi as f32 / 4.0;
                            let mut canvas = Canvas::new(cw as i32 + 40, ch as i32 + 40)?;
                            canvas.clear(bg);
                            if font
                                .draw_direct(&mut canvas, 20.0 + dx, 20.0 + dy, text, fg)
                                .is_err()
                            {
                                continue;
                            }
                            let mut diff = 0usize;
                            for y in 0..ch {
                                for x in 0..cw {
                                    let mine = canvas.pixels()[(y + 20) * (cw + 40) + (x + 20)]
                                        & 0xff_ffff;
                                    let theirs = r.rgb(cx + x, cy + y);
                                    for shift in [0, 8, 16] {
                                        let a = (mine >> shift & 255) as i32;
                                        let b = (theirs >> shift & 255) as i32;
                                        diff += (a - b).unsigned_abs() as usize;
                                    }
                                }
                            }
                            if best.is_none_or(|b| diff < b.0) {
                                best = Some((diff, dx, dy));
                            }
                        }
                    }
                    if let Some((diff, dx, dy)) = best {
                        results.push((
                            diff,
                            format!(
                                "{face} opsz={opsz:?} {px}px {mode_name} gamma {gamma} contrast {contrast} origin ({dx},{dy})"
                            ),
                        ));
                    }
                }
            }
        }
    }
    results.sort();
    for (diff, line) in results.iter().take(10) {
        println!("{diff:7} summed channel error: {line}");
    }
    Ok(())
}
