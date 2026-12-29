use super::*;

/// Path to the optional local reference sprite sheet (kept untracked).
const CELL: usize = 24;
const BG: f32 = 44.0;

fn decode_sheet() -> Option<(usize, Vec<u8>)> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../references/explorer/stock-menu-icons-dark-de.png");
    let bytes = std::fs::read(path).ok()?;
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.height as usize, CELL);
    assert_eq!(info.color_type, png::ColorType::Rgb);
    Some((info.width as usize, buf))
}

/// `(outline, accent)` masks of an RGB cell, the same way the icons were fitted: the outline is
/// how far the weakest channel rose above the surface, the accent how much bluer than red.
fn masks(rgb: &[[f32; 3]]) -> (Vec<f32>, Vec<f32>) {
    // The stock menu is slightly translucent, its surface is a touch bluer than `#2c2c2c`.
    let tint = rgb[0][2] - rgb[0][0];
    let white = rgb
        .iter()
        .map(|p| ((p[0].min(p[1]).min(p[2]) - BG) / (224.0 - BG)).clamp(0.0, 1.0))
        .collect();
    let blue = rgb
        .iter()
        .map(|p| ((p[2] - p[0] - tint) / 179.0).clamp(0.0, 1.0))
        .collect();
    (white, blue)
}

fn stock_cell(width: usize, data: &[u8], index: usize) -> Vec<[f32; 3]> {
    let mut out = Vec::with_capacity(CELL * CELL);
    for y in 0..CELL {
        for x in 0..CELL {
            let o = (y * width + index * CELL + x) * 3;
            out.push([
                f32::from(data[o]),
                f32::from(data[o + 1]),
                f32::from(data[o + 2]),
            ]);
        }
    }
    out
}

/// Our icon composited over the menu surface into a 24 x 24 cell, box at (4, 4).
fn our_cell(icon: MenuIcon) -> Vec<[f32; 3]> {
    let mut px = vec![[BG; 3]; CELL * CELL];
    for l in &rendered(icon).layers {
        let color = [
            ((l.color >> 16) & 255) as f32,
            ((l.color >> 8) & 255) as f32,
            (l.color & 255) as f32,
        ];
        for y in 0..DIM {
            for x in 0..DIM {
                let c = f32::from(l.coverage[y * DIM + x]) / 255.0;
                let (cx, cy) = (x as i32 - PAD as i32 + 4, y as i32 - PAD as i32 + 4);
                if c > 0.0 && (0..CELL as i32).contains(&cx) && (0..CELL as i32).contains(&cy) {
                    let p = &mut px[cy as usize * CELL + cx as usize];
                    for k in 0..3 {
                        p[k] += c * (color[k] - p[k]);
                    }
                }
            }
        }
    }
    px
}

fn diff(a: &[f32], b: &[f32]) -> (f32, f32) {
    let mut sum = 0.0;
    let mut max = 0.0f32;
    for (x, y) in a.iter().zip(b) {
        let d = (x - y).abs();
        sum += d;
        max = max.max(d);
    }
    (sum / a.len() as f32, max)
}

#[test]
fn every_icon_matches_the_stock_pixels() {
    let Some((width, data)) = decode_sheet() else {
        eprintln!("skipping stock icon comparison: local reference sheet not present");
        return;
    };
    assert_eq!(width, CELL * ALL.len());
    for (i, &icon) in ALL.iter().enumerate() {
        let stock = stock_cell(width, &data, i);
        let (stock_white, stock_blue) = masks(&stock);
        let ours = our_cell(icon);
        let (our_white, our_blue) = masks(&ours);
        let has_font_outline = rendered(icon).glyph.is_some();
        // The outline of the three font based icons comes from the font, not from this module.
        let (wm, wx) = if has_font_outline {
            (0.0, 0.0)
        } else {
            diff(&our_white, &stock_white)
        };
        let (bm, bx) = if icon == MenuIcon::HiddenItems {
            (0.0, 0.0)
        } else {
            diff(&our_blue, &stock_blue)
        };
        eprintln!("{icon:?}: outline mean {wm:.4} max {wx:.2} | accent mean {bm:.4} max {bx:.2}");
        assert!(
            wm < 0.012 && wx < 0.40,
            "{icon:?} outline off: mean {wm} max {wx}"
        );
        assert!(
            bm < 0.012 && bx < 0.40,
            "{icon:?} accent off: mean {bm} max {bx}"
        );
    }
}

#[test]
fn layers_stay_inside_the_padded_box_and_carry_ink() {
    for &icon in &ALL {
        let r = rendered(icon);
        assert!(
            r.glyph.is_some() || r.layers.iter().any(|l| l.coverage.iter().any(|&c| c > 0)),
            "{icon:?} draws nothing"
        );
        for l in &r.layers {
            // The outermost ring of the padded grid is only for anti-aliasing spill, never ink.
            let edge: u32 = (0..DIM)
                .flat_map(|i| [i, (DIM - 1) * DIM + i, i * DIM, i * DIM + DIM - 1])
                .map(|i| u32::from(l.coverage[i]))
                .sum();
            assert_eq!(edge, 0, "{icon:?} reaches the edge of the padded box");
        }
    }
}

#[test]
fn only_pane_and_option_icons_use_the_accent_colour() {
    for &icon in &ALL {
        let accent = rendered(icon).layers.iter().any(|l| l.color == ACCENT);
        let expected = matches!(
            icon,
            MenuIcon::DetailsPane
                | MenuIcon::PreviewPane
                | MenuIcon::NavigationPane
                | MenuIcon::CompactView
                | MenuIcon::ItemCheckBoxes
                | MenuIcon::FileExtensions
        );
        assert_eq!(accent, expected, "{icon:?}");
    }
}
