//! Runtime Fluent-font alignment probe, used only with --nav-probe.
use crate::parity::Reference;
use reforge_ui::{Canvas, ModernText};
pub fn run(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let r = Reference::load(path)?;
    let canvas = Canvas::new(r.w as i32, r.h as i32)?;
    for (name, pixels) in reforge_win::icon_probe::variants("X:\\.Development", canvas.hdc()) {
        std::fs::write(
            format!("icon-{name}.bgra"),
            pixels
                .iter()
                .flat_map(|p| p.to_le_bytes())
                .collect::<Vec<_>>(),
        )?;
    }
    let mut shell = reforge_shell::ShellInfo::new();
    if let Some(icon) = shell.icon("X:\\.Development", "", true) {
        let mut sample = Canvas::new(r.w as i32, r.h as i32)?;
        for (mode, label) in [
            "ImageList_Draw",
            "DrawIndirect",
            "preserve alpha",
            "ghost 50%",
            "alpha 255",
        ]
        .iter()
        .enumerate()
        {
            sample.clear(0x1f1f1f);
            reforge_win::icon_probe::draw_variant(icon.list, icon.index, sample.hdc(), mode);
            println!(
                "tab icon {label}: {} differences",
                r.count(&sample, 24, 16, 40, 32)
            );
        }
    }
    for (name, glyph, rect, expected) in [
        ("monitor", "\u{e7f4}", (218, 52, 242, 76), (222, 55)),
        ("chevron", "\u{e76c}", (252, 54, 270, 74), (255, 58)),
        ("search", "\u{e721}", (1858, 52, 1888, 76), (1868, 55)),
    ] {
        let mut best = (usize::MAX, String::new(), 0., 0., 0.);
        for face in ["Segoe Fluent Icons", "Segoe MDL2 Assets"] {
            for size in 20..=40 {
                let size = size as f32 / 2.;
                let font = ModernText::new(face, size)?;
                let mut sample = Canvas::new(48, 48)?;
                sample.clear(0x2c2c2c);
                font.draw(
                    &mut sample,
                    12.,
                    12.,
                    glyph,
                    if name == "search" { 0xcfcfcf } else { 0xffffff },
                )?;
                let mut canvas = Canvas::new(r.w as i32, r.h as i32)?;
                for dy in -4..=4 {
                    for dx in -4..=4 {
                        canvas.fill_rect(
                            rect.0,
                            rect.1,
                            rect.2 - rect.0,
                            rect.3 - rect.1,
                            0x2c2c2c,
                        );
                        for y in rect.1..rect.3 {
                            for x in rect.0..rect.2 {
                                let (sx, sy) = (x - expected.0 - dx + 12, y - expected.1 - dy + 12);
                                if (0..48).contains(&sx) && (0..48).contains(&sy) {
                                    canvas.pixels_mut()[(y * r.w as i32 + x) as usize] =
                                        sample.pixels()[(sy * 48 + sx) as usize];
                                }
                            }
                        }
                        let n = r.count(
                            &canvas,
                            rect.0 as usize,
                            rect.1 as usize,
                            rect.2 as usize,
                            rect.3 as usize,
                        );
                        if n < best.0 {
                            best = (
                                n,
                                face.to_owned(),
                                size,
                                (expected.0 + dx) as f32,
                                (expected.1 + dy) as f32,
                            );
                        }
                    }
                }
            }
        }
        println!("nav glyph {name}: {best:?}");
    }
    Ok(())
}
