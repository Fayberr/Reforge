//! Anti-aliased rounded corners and hover surfaces, measured on stock Windows 11 (Windows only).

use reforge_ui::Canvas;

use crate::color::{DirtyRect, blend_rgb};

/// Coverage of the 4x4 pixels at each corner of a radius 4 rounded rectangle, from the outer
/// corner inwards (stock's buttons, tabs and the like; measured on its refresh button).
pub const R4: [[f32; 4]; 4] = [
    [0.0, 0.16, 0.69, 0.96],
    [0.16, 0.94, 1.0, 1.0],
    [0.69, 1.0, 1.0, 1.0],
    [0.96, 1.0, 1.0, 1.0],
];
/// Same for the radius 2 corners of list rows and navigation rows (measured).
pub const R2: [[f32; 2]; 2] = [[0.33, 0.92], [0.92, 1.0]];

/// A filled rectangle with anti-aliased rounded corners (`corner` is the coverage of the pixels
/// at one corner), blended over `behind`, clipped horizontally to `[clip_x0, clip_x1)`.
#[allow(clippy::too_many_arguments)]
pub fn aa_rounded_rect_clipped<const N: usize>(
    canvas: &mut Canvas,
    r: DirtyRect,
    fill: u32,
    behind: u32,
    corner: &[[f32; N]; N],
    clip_x0: i32,
    clip_x1: i32,
) {
    let (x, y, w, h) = (r.0, r.1, r.2 - r.0, r.3 - r.1);
    if w <= 0 || h <= 0 {
        return;
    }
    let x0 = x.max(clip_x0);
    let x1 = (x + w).min(clip_x1);
    if x0 >= x1 {
        return;
    }
    canvas.fill_rect(x0, y, x1 - x0, h, fill);
    if w < 2 * N as i32 || h < 2 * N as i32 {
        return;
    }
    for (j, row) in corner.iter().enumerate() {
        for (i, &cov) in row.iter().enumerate() {
            if cov >= 1.0 {
                continue;
            }
            let c = blend_rgb(behind, fill, cov);
            let (i, j) = (i as i32, j as i32);
            for (px, py) in [
                (x + i, y + j),
                (x + w - 1 - i, y + j),
                (x + i, y + h - 1 - j),
                (x + w - 1 - i, y + h - 1 - j),
            ] {
                if px >= clip_x0 && px < clip_x1 {
                    canvas.fill_rect(px, py, 1, 1, c);
                }
            }
        }
    }
}

/// `aa_rounded_rect_clipped` without clipping.
pub fn aa_rounded_rect<const N: usize>(
    canvas: &mut Canvas,
    r: DirtyRect,
    fill: u32,
    behind: u32,
    corner: &[[f32; N]; N],
) {
    aa_rounded_rect_clipped(canvas, r, fill, behind, corner, i32::MIN, i32::MAX);
}

/// Draw a smooth rounded-corner hover pill (`fill` over `bg`, radius 2 like stock's rows),
/// clipped horizontally to `[clip_x0, clip_x1)`. `_border` is kept for the callers: stock draws
/// no border on a hovered row.
#[allow(clippy::too_many_arguments)]
pub fn rounded_hover_pill(
    canvas: &mut Canvas,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    clip_x0: i32,
    clip_x1: i32,
    bg: u32,
    fill: u32,
    _border: u32,
) {
    aa_rounded_rect_clipped(
        canvas,
        (x, y, x + w, y + h),
        fill,
        bg,
        &R2,
        clip_x0,
        clip_x1,
    );
}

/// Draw a radius 4 rounded rectangle (stock's hover shape for buttons and tabs).
pub fn rounded_rect(canvas: &mut Canvas, r: DirtyRect, fill: u32, behind: u32) {
    aa_rounded_rect(canvas, r, fill, behind, &R4);
}

/// Draw a rounded rectangle with a subtle 1 px border (for hovered address & search fields).
pub fn rounded_field_bordered(
    canvas: &mut Canvas,
    r: DirtyRect,
    fill: u32,
    border: u32,
    behind: u32,
) {
    rounded_rect(canvas, r, fill, behind);
    let (x, y, w, h) = (r.0, r.1, r.2 - r.0, r.3 - r.1);
    if w < 10 || h < 10 {
        return;
    }
    canvas.fill_rect(x + 3, y, w - 6, 1, border);
    canvas.fill_rect(x + 3, y + h - 1, w - 6, 1, border);
    canvas.fill_rect(x, y + 3, 1, h - 6, border);
    canvas.fill_rect(x + w - 1, y + 3, 1, h - 6, border);
    let soft = blend_rgb(behind, border, 0.75);
    for (px, py) in [
        (x + 1, y + 1),
        (x + 2, y + 1),
        (x + 1, y + 2),
        (x + w - 2, y + 1),
        (x + w - 3, y + 1),
        (x + w - 2, y + 2),
        (x + 1, y + h - 2),
        (x + 2, y + h - 2),
        (x + 1, y + h - 3),
        (x + w - 2, y + h - 2),
        (x + w - 3, y + h - 2),
        (x + w - 2, y + h - 3),
    ] {
        canvas.fill_rect(px, py, 1, 1, soft);
    }
}

/// Draw a navigation pane pill matching `draw_nav_selection` 263x32 antialiased geometry.
pub fn nav_pill(canvas: &mut Canvas, x: i32, y: i32, w: i32, h: i32, bg: u32, fill: u32) {
    if w < 6 || h < 6 {
        canvas.fill_rect(x, y, w, h, fill);
        return;
    }
    let edge = blend_rgb(bg, fill, 0.65);
    let c0 = blend_rgb(bg, fill, 0.19);
    let c1 = blend_rgb(bg, fill, 0.58);
    let c2 = blend_rgb(bg, fill, 0.92);
    canvas.fill_rect(x + 1, y + 1, w - 2, h - 2, fill);
    canvas.fill_rect(x + 2, y, w - 4, 1, edge);
    canvas.fill_rect(x + 2, y + h - 1, w - 4, 1, edge);
    canvas.fill_rect(x, y + 2, 1, h - 4, edge);
    canvas.fill_rect(x + w - 1, y + 2, 1, h - 4, edge);
    for (cx, cy, c) in [
        (x, y, c0),
        (x + 1, y, c1),
        (x, y + 1, c1),
        (x + 1, y + 1, c2),
        (x + w - 1, y, c0),
        (x + w - 2, y, c1),
        (x + w - 1, y + 1, c1),
        (x + w - 2, y + 1, c2),
        (x, y + h - 1, c0),
        (x + 1, y + h - 1, c1),
        (x, y + h - 2, c1),
        (x + 1, y + h - 2, c2),
        (x + w - 1, y + h - 1, c0),
        (x + w - 2, y + h - 1, c1),
        (x + w - 1, y + h - 2, c1),
        (x + w - 2, y + h - 2, c2),
    ] {
        canvas.fill_rect(cx, cy, 1, 1, c);
    }
}

/// Re-blend a greyscale-on-`src_bg_grey` sprite onto `dst_bg` (preserves crisp AA on hover).
pub fn sprite_on_bg(
    canvas: &mut Canvas,
    x: i32,
    y: i32,
    width: usize,
    pixels: &[u32],
    src_bg_grey: u32,
    dst_bg: u32,
) {
    let span = (255 - src_bg_grey).max(1) as f32;
    for (i, &rgb) in pixels.iter().enumerate() {
        let g = (rgb >> 16) & 0xff;
        if g <= src_bg_grey {
            continue;
        }
        let cov = ((g - src_bg_grey) as f32 / span).clamp(0.0, 1.0);
        let out = blend_rgb(dst_bg, 0xffffff, cov);
        canvas.fill_rect(x + (i % width) as i32, y + (i / width) as i32, 1, 1, out);
    }
}

/// Re-blend an 11x11 navigation pin sprite from `src_bg` onto `dst_bg`.
pub fn pin_on_bg(
    canvas: &mut Canvas,
    x: i32,
    y: i32,
    sprite: &[[u32; 11]; 11],
    src_bg: u32,
    dst_bg: u32,
) {
    let sb = (src_bg & 0xff) as f32;
    let span = (0xa6u32 as f32 - sb).max(1.0);
    for (r, row) in sprite.iter().enumerate() {
        for (c, &rgb) in row.iter().enumerate() {
            let out = if rgb == src_bg {
                dst_bg
            } else {
                let b = (rgb & 0xff) as f32;
                let cov = ((b - sb) / span).clamp(0.0, 1.0);
                blend_rgb(dst_bg, 0x95a0a6, cov)
            };
            canvas.fill_rect(x + c as i32, y + r as i32, 1, 1, out);
        }
    }
}
