//! Windows 11 `Dieser PC` drive-tiles layout and portable capacity/formatting helpers.
//!
//! Pixel dimensions measured from stock Windows 11 26H2 Explorer (`thispc-stock.png`).

pub const HEADER_LINE_Y: i32 = 135;
pub const GROUP_HEADER_KEY: &str = "thispc:drives";
pub const GROUP_HEADER_LABEL: &str = "Geräte und Laufwerke";
pub const GROUP_HEADER_Y: i32 = HEADER_LINE_Y + 13;
pub const GROUP_HEADER_H: i32 = 24;
pub const TILES_TOP: i32 = HEADER_LINE_Y + 29;
pub const TILES_LEFT_PAD: i32 = 10;

pub const TILE_W: i32 = 251;
pub const TILE_H: i32 = 64;
pub const COL_PITCH: i32 = 254;
pub const ROW_PITCH: i32 = 72;

pub const ICON_SIZE: i32 = 48;
pub const ICON_DX: i32 = 8;
pub const ICON_DY: i32 = 8;

pub const TEXT_DX: i32 = 60;
pub const NAME_DY: i32 = 8;
pub const BAR_DY: i32 = 25;
pub const BAR_W: i32 = 189;
pub const BAR_H: i32 = 13;
pub const BAR_INNER_W: i32 = BAR_W - 2;
pub const BAR_INNER_H: i32 = BAR_H - 2;
pub const SUMMARY_DY: i32 = 39;

pub const BAR_BORDER: u32 = 0xbcbcbc;
pub const BAR_TRACK: u32 = 0xe6e6e6;
/// Measured on stock's screen, 2026-12-24.
pub const BAR_FILL_NORMAL: u32 = 0x0070cb;
pub const BAR_FILL_LOW: u32 = 0xc42b1c;
pub const TILE_HOVER_FILL: u32 = 0x4d4d4d;
pub const TEXT_PRIMARY: u32 = 0xffffff;
/// The free space line under the bar.
pub const TEXT_SUMMARY: u32 = 0xdedede;
/// The open group chevron of stock's header, `(dx, dy, grey)` from the chevron's top left
/// (measured on the hidden desktop, 2026-12-20).
#[cfg(windows)]
const HEADER_CHEVRON: [(i32, i32, u32); 22] = [
    (0, 0, 36),
    (10, 0, 36),
    (0, 1, 127),
    (1, 1, 116),
    (9, 1, 116),
    (10, 1, 116),
    (1, 2, 139),
    (2, 2, 116),
    (8, 2, 116),
    (9, 2, 138),
    (2, 3, 139),
    (3, 3, 116),
    (7, 3, 116),
    (8, 3, 138),
    (3, 4, 139),
    (4, 4, 116),
    (6, 4, 116),
    (7, 4, 138),
    (4, 5, 139),
    (5, 5, 161),
    (6, 5, 138),
    (5, 6, 94),
];

#[cfg(windows)]
thread_local! {
    static HEADER_TEXT: reforge_ui::TextRenderer = reforge_ui::TextRenderer::new("Segoe UI", 15);
}

/// Number of drive-tile columns for a pane width.
pub fn columns_for_width(pane_w: i32) -> usize {
    ((pane_w - 24) / COL_PITCH).max(1) as usize
}

/// Document-space tile rectangle `(x0, y0, x1, y1)` for drive index `i`.
pub fn tile_rect(left: i32, cols: usize, i: usize) -> (i32, i32, i32, i32) {
    let cols = cols.max(1);
    let col = (i % cols) as i32;
    let row = (i / cols) as i32;
    let x = left + TILES_LEFT_PAD + col * COL_PITCH;
    let y = TILES_TOP + row * ROW_PITCH;
    (x, y, x + TILE_W, y + TILE_H)
}

/// Header hit rectangle `(x0, y0, x1, y1)` in screen coordinates (adjusted by `scroll_y`).
pub fn header_rect(left: i32, right: i32, scroll_y: i32) -> (i32, i32, i32, i32) {
    let y0 = GROUP_HEADER_Y - 4 - scroll_y;
    (
        left,
        y0,
        right,
        (y0 + GROUP_HEADER_H).min(TILES_TOP - scroll_y),
    )
}

/// Total scrollable content height below `HEADER_LINE_Y + 1`.
pub fn content_height(drive_count: usize, cols: usize, collapsed: bool) -> i32 {
    let base = TILES_TOP - (HEADER_LINE_Y + 1);
    if collapsed || drive_count == 0 {
        return base + 8;
    }
    let rows = drive_count.div_ceil(cols.max(1)) as i32;
    base + rows * ROW_PITCH + 8
}

/// Compute `(filled_px, is_low_space)` for a drive capacity bar.
/// Returns `None` when `total == 0` (e.g., empty optical or unmounted drive).
pub fn capacity_bar(total: u64, free: u64) -> Option<(i32, bool)> {
    if total == 0 {
        return None;
    }
    let clamped_free = free.min(total);
    let used = total - clamped_free;
    let ratio = used as f64 / total as f64;
    let filled = (ratio * BAR_INNER_W as f64).round() as i32;
    let is_low = (clamped_free as u128) * 10 <= total as u128;
    Some((filled.clamp(0, BAR_INNER_W), is_low))
}

/// Format a byte count in German Explorer style (comma decimal, binary units, 3 significant digits).
pub fn format_german_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} Bytes");
    }
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    let mut value = bytes as f64;
    let mut unit_idx = 0usize;
    while unit_idx < UNITS.len() {
        value /= 1024.0;
        if value < 1000.0 || unit_idx + 1 == UNITS.len() {
            break;
        }
        unit_idx += 1;
    }
    let unit = UNITS[unit_idx];
    let formatted = if value >= 100.0 {
        format!("{}", value.floor() as u64)
    } else if value >= 10.0 {
        let truncated = (value * 10.0).floor() / 10.0;
        format!("{truncated:.1}").replace('.', ",")
    } else {
        let truncated = (value * 100.0).floor() / 100.0;
        format!("{truncated:.2}").replace('.', ",")
    };
    format!("{formatted} {unit}")
}

/// Format the drive tile summary text, e.g. `"123 GB frei von 930 GB"`.
pub fn format_drive_summary(total: u64, free: u64) -> String {
    format!(
        "{} frei von {}",
        format_german_bytes(free.min(total)),
        format_german_bytes(total)
    )
}

/// Hit test a tile index in reference screen coordinates.
#[allow(clippy::too_many_arguments)]
pub fn tile_at(
    rx: i32,
    ry: i32,
    left: i32,
    right: i32,
    bottom: i32,
    scroll_y: i32,
    drive_count: usize,
    collapsed: bool,
) -> Option<usize> {
    if collapsed
        || drive_count == 0
        || rx < left
        || rx >= right
        || ry <= HEADER_LINE_Y
        || ry >= bottom
    {
        return None;
    }
    let cols = columns_for_width(right - left);
    let doc_y = ry + scroll_y;
    let x0 = left + TILES_LEFT_PAD;
    if rx < x0 || doc_y < TILES_TOP {
        return None;
    }
    let col = ((rx - x0) / COL_PITCH) as usize;
    if col >= cols {
        return None;
    }
    let row = ((doc_y - TILES_TOP) / ROW_PITCH) as usize;
    let i = row * cols + col;
    if i >= drive_count {
        return None;
    }
    let r = tile_rect(left, cols, i);
    (rx >= r.0 && rx < r.2 && doc_y >= r.1 && doc_y < r.3).then_some(i)
}

/// Indices of all tiles intersecting document rectangle `(x0, y0, x1, y1)`.
pub fn tiles_in_doc_rect(
    doc_rect: (i32, i32, i32, i32),
    left: i32,
    right: i32,
    drive_count: usize,
    collapsed: bool,
) -> Vec<usize> {
    if collapsed || drive_count == 0 || doc_rect.2 <= doc_rect.0 || doc_rect.3 <= doc_rect.1 {
        return Vec::new();
    }
    let cols = columns_for_width(right - left);
    let mut out = Vec::new();
    for i in 0..drive_count {
        let r = tile_rect(left, cols, i);
        if doc_rect.0 < r.2 && doc_rect.2 > r.0 && doc_rect.1 < r.3 && doc_rect.3 > r.1 {
            out.push(i);
        }
    }
    out
}

/// Keyboard navigation step in the drive-tiles grid.
pub fn step_grid(
    cur: Option<usize>,
    dir: crate::view_modes::NavDir,
    cols: usize,
    drive_count: usize,
    collapsed: bool,
) -> Option<usize> {
    use crate::view_modes::NavDir;
    if collapsed || drive_count == 0 {
        return None;
    }
    let cols = cols.max(1);
    let last = drive_count - 1;
    let i = cur.map_or(0, |idx| idx.min(last));
    Some(match dir {
        NavDir::Home => 0,
        NavDir::End => last,
        NavDir::Left => i.saturating_sub(1),
        NavDir::Right => (i + 1).min(last),
        NavDir::Up => {
            if i >= cols {
                i - cols
            } else {
                i
            }
        }
        NavDir::Down => {
            if i + cols < drive_count {
                i + cols
            } else if i / cols < last / cols {
                last
            } else {
                i
            }
        }
        NavDir::PageUp => i.saturating_sub(cols * 4),
        NavDir::PageDown => (i + cols * 4).min(last),
    })
}

/// Render the Windows 11 `Dieser PC` drive tiles view.
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub fn paint(
    canvas: &mut reforge_ui::Canvas,
    text: &reforge_ui::TextRenderer,
    shell: &mut reforge_shell::ShellInfo,
    drives: &[reforge_shell::Drive],
    icons: &mut [Option<Option<reforge_shell::Icon>>],
    selection: &crate::selection::Selection,
    left: i32,
    right: i32,
    bottom: i32,
    scroll_y: i32,
    collapsed: bool,
    origin_x: i32,
    hover: &crate::hover::HoverEngine,
    dirty: Option<crate::hover::DirtyRect>,
) {
    use crate::hover::{HoverTarget, blend_rgb, draw as hdraw, intersect_rect};
    use reforge_ui::theme;

    let pane_rect = (left, HEADER_LINE_Y, right, bottom);
    let clear_rect = match dirty {
        Some(d) => match intersect_rect(d, pane_rect) {
            Some(r) => r,
            None => return,
        },
        None => pane_rect,
    };

    canvas.fill_rect(
        clear_rect.0,
        clear_rect.1,
        clear_rect.2 - clear_rect.0,
        clear_rect.3 - clear_rect.1,
        theme::LIST_BG,
    );
    if clear_rect.1 <= HEADER_LINE_Y {
        canvas.fill_rect(
            clear_rect.0,
            HEADER_LINE_Y,
            clear_rect.2 - clear_rect.0,
            1,
            theme::HEADER_LINE,
        );
    }

    let content_top = HEADER_LINE_Y + 1;
    let hdr_y = GROUP_HEADER_Y - scroll_y;
    if hdr_y + GROUP_HEADER_H > content_top && hdr_y - 4 < bottom {
        let chev_x = left + 6;
        let chev_y = hdr_y + 3;
        let hdr_clip = (
            clear_rect.0.max(left),
            clear_rect.1.max(content_top),
            clear_rect.2.min(right),
            clear_rect.3.min(bottom),
        );
        if chev_y >= hdr_clip.1 && chev_y + 9 <= hdr_clip.3 {
            if collapsed {
                crate::grouping::draw_chevron(
                    canvas,
                    chev_x,
                    chev_y,
                    true,
                    crate::grouping::GROUP_CHEVRON_COLOR,
                );
            } else {
                for &(dx, dy, g) in &HEADER_CHEVRON {
                    let (px, py) = (chev_x + dx, chev_y + dy);
                    if px >= hdr_clip.0 && px < hdr_clip.2 && py >= hdr_clip.1 && py < hdr_clip.3 {
                        canvas.fill_rect(px, py, 1, 1, g << 16 | g << 8 | g);
                    }
                }
            }
        }
        // The group header is 15 px text, 4 px above the 12 px line box (measured on stock,
        // 2026-12-20: it starts 21 px from the list's left edge and has no rule behind it).
        let label_x = left + 21;
        let max_label_w = (right - label_x - 20).max(20);
        HEADER_TEXT.with(|header| {
            let label = header.fit_end_ellipsis(GROUP_HEADER_LABEL, max_label_w);
            header.draw_clipped(
                canvas.hdc(),
                label_x,
                hdr_y - 4,
                &label,
                TEXT_PRIMARY,
                hdr_clip,
            );
        });
    }

    if collapsed {
        return;
    }

    let cols = columns_for_width(right - left);
    for (i, d) in drives.iter().enumerate() {
        let (dx0, dy0, dx1, dy1) = tile_rect(left, cols, i);
        let (tx, ty) = (dx0, dy0 - scroll_y);
        let (tx1, ty1) = (dx1, dy1 - scroll_y);
        if tx1 <= clear_rect.0 || tx >= clear_rect.2 || ty1 <= clear_rect.1 || ty >= clear_rect.3 {
            continue;
        }
        let clip = (
            tx.max(left).max(clear_rect.0),
            ty.max(content_top).max(clear_rect.1),
            tx1.min(right).min(clear_rect.2),
            ty1.min(bottom).min(clear_rect.3),
        );
        if clip.0 >= clip.2 || clip.1 >= clip.3 {
            continue;
        }

        let ha = hover.alpha_for(HoverTarget::ListItem(i));
        let selected = selection.rows.contains(&i);
        let focused = selection.focus == Some(i);
        if selected {
            let fill = blend_rgb(TILE_HOVER_FILL, 0x5c5c5c, ha);
            hdraw::rounded_hover_pill(
                canvas,
                tx,
                ty,
                TILE_W,
                TILE_H,
                clip.0,
                clip.2,
                theme::LIST_BG,
                fill,
                if focused {
                    theme::SELECTION_BORDER
                } else {
                    0x60cdff
                },
            );
        } else if ha > 0.0 {
            let fill = blend_rgb(theme::LIST_BG, TILE_HOVER_FILL, ha);
            hdraw::rounded_hover_pill(
                canvas,
                tx,
                ty,
                TILE_W,
                TILE_H,
                clip.0,
                clip.2,
                theme::LIST_BG,
                fill,
                fill,
            );
        }

        if focused && !selected && !crate::sel_dim::is_dim() && clip == (tx, ty, tx1, ty1) {
            canvas.stroke_rect(tx, ty, TILE_W, TILE_H, theme::SELECTION_BORDER);
        }

        // 48x48 drive icon from SHIL_EXTRALARGE (preserves Windows badge on C:).
        let icon = if let Some(cached) = icons.get(i).copied().flatten() {
            cached
        } else {
            let (ic, is_final) = shell.icon_or_placeholder(&d.root, &d.name, true);
            if is_final && let Some(slot) = icons.get_mut(i) {
                *slot = Some(ic);
            }
            ic
        };
        if let Some(icon) = icon {
            if let Some(bmp) = shell.sized_icon_bitmap(&icon, ICON_SIZE) {
                let bx = tx + ICON_DX + (ICON_SIZE - bmp.w) / 2;
                let by = ty + ICON_DY + (ICON_SIZE - bmp.h) / 2;
                crate::view_modes::render::blit_thumb(canvas, &bmp, bx, by, clip, false, origin_x);
            } else {
                reforge_shell::draw_sized_icon(
                    &icon,
                    canvas.hdc(),
                    tx + ICON_DX,
                    ty + ICON_DY,
                    ICON_SIZE,
                    false,
                );
            }
        }

        let text_x = tx + TEXT_DX;
        let text_max_w = TILE_W - TEXT_DX - 8;
        let name = text.fit_end_ellipsis(&d.name, text_max_w);
        text.draw_clipped(
            canvas.hdc(),
            text_x + 1,
            ty + NAME_DY,
            &name,
            TEXT_PRIMARY,
            clip,
        );

        if let (Some(total), Some(free)) = (d.total, d.free)
            && let Some((filled_w, is_low)) = capacity_bar(total, free)
        {
            let bx = text_x;
            let by = ty + BAR_DY;
            // Clipped bar border + track + fill.
            let fill_rect_clipped =
                |c: &mut reforge_ui::Canvas, x: i32, y: i32, w: i32, h: i32, rgb: u32| {
                    let x0 = x.max(clip.0);
                    let y0 = y.max(clip.1);
                    let x1 = (x + w).min(clip.2);
                    let y1 = (y + h).min(clip.3);
                    if x0 < x1 && y0 < y1 {
                        c.fill_rect(x0, y0, x1 - x0, y1 - y0, rgb);
                    }
                };
            // Border (1 px).
            fill_rect_clipped(canvas, bx, by, BAR_W, 1, BAR_BORDER);
            fill_rect_clipped(canvas, bx, by + BAR_H - 1, BAR_W, 1, BAR_BORDER);
            fill_rect_clipped(canvas, bx, by, 1, BAR_H, BAR_BORDER);
            fill_rect_clipped(canvas, bx + BAR_W - 1, by, 1, BAR_H, BAR_BORDER);
            // Unfilled track.
            fill_rect_clipped(canvas, bx + 1, by + 1, BAR_INNER_W, BAR_INNER_H, BAR_TRACK);
            // Filled portion.
            if filled_w > 0 {
                let fill_color = if is_low {
                    BAR_FILL_LOW
                } else {
                    BAR_FILL_NORMAL
                };
                fill_rect_clipped(canvas, bx + 1, by + 1, filled_w, BAR_INNER_H, fill_color);
            }

            let summary = format_drive_summary(total, free);
            let shown_summary = text.fit_end_ellipsis(&summary, text_max_w);
            text.draw_clipped(
                canvas.hdc(),
                text_x + 1,
                ty + SUMMARY_DY,
                &shown_summary,
                TEXT_SUMMARY,
                clip,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_bar_calculates_ratio_and_low_space_threshold() {
        assert_eq!(capacity_bar(0, 0), None);
        assert_eq!(capacity_bar(1000, 1000), Some((0, false)));
        assert_eq!(capacity_bar(1000, 500), Some((94, false)));
        assert_eq!(capacity_bar(1000, 101), Some((168, false)));
        assert_eq!(capacity_bar(1000, 100), Some((168, true)));
        // Strictly under 10% free is red.
        assert_eq!(capacity_bar(1000, 99), Some((168, true)));
        assert_eq!(capacity_bar(1000, 0), Some((187, true)));
        // Clamps when free > total.
        assert_eq!(capacity_bar(1000, 1500), Some((0, false)));
        // Large disk (> u64::MAX / 10) must not overflow.
        let huge = u64::MAX / 2;
        assert_eq!(capacity_bar(huge, huge / 20), Some((178, true)));
    }

    #[test]
    fn german_byte_formatting_uses_comma_and_units() {
        assert_eq!(format_german_bytes(0), "0 Bytes");
        assert_eq!(format_german_bytes(512), "512 Bytes");
        assert_eq!(format_german_bytes(1024), "1,00 KB");
        assert_eq!(format_german_bytes(123 * 1024 * 1024 * 1024), "123 GB");
        assert_eq!(format_german_bytes(930 * 1024 * 1024 * 1024), "930 GB");
        assert_eq!(
            format_drive_summary(930 * 1024 * 1024 * 1024, 123 * 1024 * 1024 * 1024),
            "123 GB frei von 930 GB"
        );
        // 43.7 GB and 1.81 TB.
        let gb_43_7 = (43.72 * 1024.0 * 1024.0 * 1024.0) as u64;
        let tb_1_81 = (1.815 * 1024.0 * 1024.0 * 1024.0 * 1024.0) as u64;
        assert_eq!(format_german_bytes(gb_43_7), "43,7 GB");
        assert_eq!(format_german_bytes(tb_1_81), "1,81 TB");
    }

    #[test]
    fn grid_hit_test_and_keyboard_navigation() {
        // Tiles are 255 px apart (stock, measured on the hidden desktop 2026-12-20).
        assert_eq!(columns_for_width(1633), 6);
        assert_eq!(columns_for_width(600), 2);
        assert_eq!(columns_for_width(200), 1);

        let r0 = tile_rect(277, 3, 0);
        assert_eq!(r0, (287, TILES_TOP, 287 + TILE_W, TILES_TOP + TILE_H));
        assert_eq!(
            tile_at(300, TILES_TOP + 10, 277, 1200, 900, 0, 5, false),
            Some(0)
        );
        assert_eq!(
            tile_at(300, TILES_TOP + 10, 277, 1200, 900, 0, 5, true),
            None
        );
        assert_eq!(
            step_grid(Some(0), crate::view_modes::NavDir::Right, 3, 5, false),
            Some(1)
        );
        assert_eq!(
            step_grid(Some(0), crate::view_modes::NavDir::Down, 3, 5, false),
            Some(3)
        );
        assert_eq!(
            step_grid(Some(2), crate::view_modes::NavDir::Down, 3, 5, false),
            Some(4)
        );
        assert_eq!(
            step_grid(Some(3), crate::view_modes::NavDir::Up, 3, 5, false),
            Some(0)
        );
    }
}
