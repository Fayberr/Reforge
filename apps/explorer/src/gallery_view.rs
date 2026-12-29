//! Windows 11 `Galerie`: one justified flow of pictures and videos, newest first.
//!
//! The rules come from stock Windows 11 26300 (dark, German, 100 percent), read through UI
//! Automation at window widths of 940, 1280, 1600 and 1920 px on 2026-12-23:
//!
//! - Lines are 160 px high with 12 px between lines and between items.
//! - A picture's natural width is its thumbnail's aspect ratio times 160. A line takes as many
//!   items as bring the factor that fills it exactly closest to 1, then every width is scaled by
//!   that factor.
//! - A tile starts at its exact position rounded and is its exact width rounded, so a gap is now
//!   and then 13 px.
//! - Months do not break lines. A pinned header names the months on screen.

use std::collections::HashMap;

use crate::view_modes::NavDir;

pub const LINE_H: i32 = 160;
pub const SPACING: i32 = 12;
pub const LINE_PITCH: i32 = LINE_H + SPACING;
/// From the pane's left edge to the pictures.
pub const MARGIN_LEFT: i32 = 30;
/// From the pictures to the pane's right edge: the year scrubber lives there.
pub const MARGIN_RIGHT: i32 = 88;
/// Top of the pinned month header text.
pub const HEADER_Y: i32 = 154;
/// Pictures scroll below this line.
pub const LIST_TOP: i32 = 197;
const RADIUS: i32 = 6;

/// Where the pane's content starts (below the command bar).
const PANE_TOP: i32 = 136;
/// Centre of the year scrubber, measured from the pane's right edge.
const SCRUB_FROM_RIGHT: i32 = 35;
const SCRUB_UP_Y: i32 = 203;
const SCRUB_YEAR_Y: i32 = 213;
const SCRUB_THUMB_TOP: i32 = 216;
/// The scrubber's arrow head, pointing up, row by row: where it starts from the centre and the
/// grey of each pixel (measured on stock, 2026-12-24).
const SCRUB_ARROW: [(i32, &[u8]); 6] = [
    (-2, &[0x67, 0xee, 0xee, 0x67]),
    (-2, &[0xe6, 0xff, 0xff, 0xe6]),
    (-3, &[0xb9, 0xff, 0xff, 0xff, 0xff, 0xb9]),
    (-4, &[0x67, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x67]),
    (-4, &[0xe6, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xe6]),
    (-4, &[0xe6, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xe6]),
];
/// The down arrow sits this far above the pane's bottom edge.
const SCRUB_DOWN_FROM_BOTTOM: i32 = 27;
const SCRUB_HALF_W: i32 = 22;

/// The thumbnail stock's Gallery shows: the shell's 768 px one (or the picture itself if it is
/// smaller), sampled two by two into the tile. That keeps small text as crisp as stock's; a
/// thumbnail made at the tile's own size is visibly softer (measured 2026-12-24).
const GALLERY_THUMB: u32 = 768;
#[cfg(windows)]
const _: () = assert!(GALLERY_THUMB as i32 == reforge_win::media_meta::GALLERY_THUMB_SIZE);

/// The size of that thumbnail for a picture of `(w, h)` px.
fn thumbnail_size((w, h): (u32, u32)) -> (u32, u32) {
    let longer = w.max(h);
    if longer <= GALLERY_THUMB {
        return (w, h);
    }
    let fit = |side: u32| {
        let side = f64::from(side) * f64::from(GALLERY_THUMB) / f64::from(longer);
        (side.round() as u32).max(1)
    };
    (fit(w), fit(h))
}

/// Width at line height of a picture of `pixels`; unknown sizes are taken as 4:3. Stock takes the
/// shape from the thumbnail, whose rounded short side can move a tile by a pixel.
pub fn natural_width(pixels: (u32, u32)) -> f64 {
    let (w, h) = thumbnail_size(pixels);
    if w == 0 || h == 0 {
        return f64::from(LINE_H) * 4.0 / 3.0;
    }
    (f64::from(w) / f64::from(h) * f64::from(LINE_H)).clamp(24.0, 4000.0)
}

/// Break `widths` into lines of `avail` px: `(first, end, factor)` per line. The last line is not
/// stretched.
pub fn justify(widths: &[f64], avail: f64) -> Vec<(usize, usize, f64)> {
    let gap = f64::from(SPACING);
    let mut lines = Vec::new();
    let mut first = 0;
    while first < widths.len() {
        let factor = |sum: f64, count: usize| ((avail - gap * (count - 1) as f64) / sum).max(0.0);
        let mut end = first + 1;
        let mut sum = widths[first];
        while end < widths.len() {
            let next = sum + widths[end];
            let with_next = factor(next, end - first + 1);
            if (with_next - 1.0).abs() > (factor(sum, end - first) - 1.0).abs() {
                break;
            }
            sum = next;
            end += 1;
        }
        let mut scale = factor(sum, end - first);
        if end == widths.len() {
            scale = scale.min(1.0);
        }
        lines.push((first, end, scale));
        first = end;
    }
    lines
}

/// One picture or video to lay out, in display order.
#[derive(Clone, Copy, Debug)]
pub struct GalleryItem {
    /// Row in the listing.
    pub index: usize,
    pub pixels: (u32, u32),
    /// `year * 12 + month - 1`, local time.
    pub month: u32,
}

#[derive(Clone, Debug)]
pub struct Tile {
    pub index: usize,
    pub month: u32,
    /// Document coordinates `(left, top, right, bottom)`.
    pub rect: (i32, i32, i32, i32),
}

#[derive(Clone, Debug)]
pub struct GalleryLayout {
    pub left: i32,
    pub right: i32,
    pub tiles: Vec<Tile>,
    /// Ranges into `tiles`, one per line.
    lines: Vec<(usize, usize)>,
    /// Listing row to position in `tiles`.
    position: HashMap<usize, usize>,
    pub total_h: i32,
}

impl GalleryLayout {
    pub fn build(items: &[GalleryItem], left: i32, right: i32) -> Self {
        let x0 = left + MARGIN_LEFT;
        let avail = f64::from((right - left - MARGIN_LEFT - MARGIN_RIGHT).max(120));
        let widths: Vec<f64> = items.iter().map(|i| natural_width(i.pixels)).collect();
        let mut tiles = Vec::with_capacity(items.len());
        let mut lines = Vec::new();
        let mut position = HashMap::with_capacity(items.len());
        for (line, (first, end, scale)) in justify(&widths, avail).into_iter().enumerate() {
            let top = LIST_TOP + line as i32 * LINE_PITCH;
            let mut x = f64::from(x0);
            for i in first..end {
                let width = (widths[i] * scale).min(avail);
                let l = x.round() as i32;
                let r = l + width.round() as i32;
                position.insert(items[i].index, tiles.len());
                tiles.push(Tile {
                    index: items[i].index,
                    month: items[i].month,
                    rect: (l, top, r, top + LINE_H),
                });
                x += width + f64::from(SPACING);
            }
            lines.push((first, end));
        }
        let content = (lines.len() as i32 * LINE_PITCH - SPACING).max(0);
        Self {
            left,
            right,
            tiles,
            lines,
            position,
            total_h: LIST_TOP - PANE_TOP + content + 16,
        }
    }

    pub fn rect_of(&self, index: usize) -> Option<(i32, i32, i32, i32)> {
        self.position.get(&index).map(|&p| self.tiles[p].rect)
    }

    fn line_at(&self, doc_y: i32) -> usize {
        ((doc_y - LIST_TOP).max(0) / LINE_PITCH) as usize
    }

    /// Positions in `tiles` of the lines that show between `LIST_TOP` and `bottom`.
    pub fn visible(&self, scroll_y: i32, bottom: i32) -> std::ops::Range<usize> {
        if self.lines.is_empty() {
            return 0..0;
        }
        let first = self.line_at(LIST_TOP + scroll_y).min(self.lines.len() - 1);
        let last = self
            .line_at((bottom - 1 + scroll_y).max(LIST_TOP))
            .min(self.lines.len() - 1);
        self.lines[first].0..self.lines[last.max(first)].1
    }

    pub fn item_at(&self, rx: i32, ry: i32, bottom: i32, scroll_y: i32) -> Option<usize> {
        if ry < LIST_TOP || ry >= bottom {
            return None;
        }
        let doc_y = ry + scroll_y;
        let &(first, end) = self.lines.get(self.line_at(doc_y))?;
        self.tiles[first..end]
            .iter()
            .find(|t| rx >= t.rect.0 && rx < t.rect.2 && doc_y >= t.rect.1 && doc_y < t.rect.3)
            .map(|t| t.index)
    }

    pub fn items_in_doc_rect(&self, r: (i32, i32, i32, i32)) -> Vec<usize> {
        self.tiles
            .iter()
            .filter(|t| r.0 < t.rect.2 && r.2 > t.rect.0 && r.1 < t.rect.3 && r.3 > t.rect.1)
            .map(|t| t.index)
            .collect()
    }

    /// The item an arrow key moves to from `current`.
    pub fn step(&self, current: Option<usize>, dir: NavDir) -> Option<usize> {
        if self.tiles.is_empty() {
            return None;
        }
        let at = current
            .and_then(|c| self.position.get(&c).copied())
            .unwrap_or(0);
        let last = self.tiles.len() - 1;
        let line = self
            .lines
            .partition_point(|&(_, end)| end <= at)
            .min(self.lines.len() - 1);
        // The item of another line closest to where this one sits.
        let across = |target: usize| {
            let middle = |t: &Tile| t.rect.0 + t.rect.2;
            let (first, end) = self.lines[target];
            (first..end)
                .min_by_key(|&i| (middle(&self.tiles[i]) - middle(&self.tiles[at])).abs())
                .unwrap_or(at)
        };
        let next = match dir {
            NavDir::Home => 0,
            NavDir::End => last,
            NavDir::Left => at.saturating_sub(1),
            NavDir::Right => (at + 1).min(last),
            NavDir::Up if line > 0 => across(line - 1),
            NavDir::Down if line + 1 < self.lines.len() => across(line + 1),
            NavDir::PageUp => across(line.saturating_sub(3)),
            NavDir::PageDown => across((line + 3).min(self.lines.len() - 1)),
            NavDir::Up | NavDir::Down => at,
        };
        Some(self.tiles[next].index)
    }

    /// The first and last month on screen, newest first.
    pub fn months_on_screen(&self, scroll_y: i32, bottom: i32) -> Option<(u32, u32)> {
        let range = self.visible(scroll_y, bottom);
        let shown = &self.tiles[range];
        Some((shown.first()?.month, shown.last()?.month))
    }

    fn max_scroll(&self, bottom: i32) -> i32 {
        (self.total_h - (bottom - PANE_TOP)).max(0)
    }

    /// The scroll position a click in the year scrubber asks for, if `(rx, ry)` is in it.
    pub fn scrub(&self, rx: i32, ry: i32, bottom: i32, scroll_y: i32) -> Option<i32> {
        let centre = self.right - SCRUB_FROM_RIGHT;
        if (rx - centre).abs() > SCRUB_HALF_W || ry < SCRUB_UP_Y - 10 || ry >= bottom {
            return None;
        }
        let max = self.max_scroll(bottom);
        let page = (bottom - LIST_TOP).max(LINE_PITCH);
        let end = bottom - SCRUB_DOWN_FROM_BOTTOM - 14;
        let target = if ry < SCRUB_YEAR_Y {
            scroll_y - page
        } else if ry >= bottom - SCRUB_DOWN_FROM_BOTTOM - 10 {
            scroll_y + page
        } else {
            let share = f64::from(ry - SCRUB_THUMB_TOP) / f64::from((end - SCRUB_THUMB_TOP).max(1));
            (share.clamp(0.0, 1.0) * f64::from(max)).round() as i32
        };
        Some(target.clamp(0, max))
    }

    /// Top of the scrubber's position bar.
    pub fn thumb_y(&self, scroll_y: i32, bottom: i32) -> i32 {
        let end = bottom - SCRUB_DOWN_FROM_BOTTOM - 14;
        let max = self.max_scroll(bottom);
        if max == 0 {
            return SCRUB_THUMB_TOP;
        }
        SCRUB_THUMB_TOP
            + (i64::from(end - SCRUB_THUMB_TOP) * i64::from(scroll_y.min(max)) / i64::from(max))
                as i32
    }
}

/// A picture to draw: premultiplied BGRA rows.
pub struct Source<'a> {
    pub pixels: &'a [u32],
    pub w: i32,
    pub h: i32,
    pub opaque: bool,
}

/// The canvas buffer a picture is drawn into. `origin_x` and `origin_y` are the drawing coords
/// of buffer position (0, 0).
pub struct Target<'a> {
    pub pixels: &'a mut [u32],
    pub w: i32,
    pub h: i32,
    pub origin_x: i32,
    pub origin_y: i32,
}

/// How much of the pixel at `(x, y)` inside a `w` x `h` rounded rectangle is covered.
fn coverage(x: i32, y: i32, w: i32, h: i32, radius: i32) -> f32 {
    let r = radius.min(w / 2).min(h / 2) as f32;
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let dx = px - px.clamp(r, w as f32 - r);
    let dy = py - py.clamp(r, h as f32 - r);
    if dx == 0.0 || dy == 0.0 {
        return 1.0;
    }
    (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0)
}

fn mix(under: u32, over: u32, share: f32) -> u32 {
    let mut out = 0;
    for shift in [0, 8, 16] {
        let a = ((under >> shift) & 255) as f32;
        let b = ((over >> shift) & 255) as f32;
        out |= ((a + (b - a) * share).round() as u32) << shift;
    }
    out
}

/// Visit the pixels of `rect` that lie inside `clip` and the buffer: `(buffer position, x, y)`.
fn visit(
    target: &mut Target,
    rect: (i32, i32, i32, i32),
    clip: (i32, i32, i32, i32),
    mut paint: impl FnMut(&mut u32, i32, i32),
) {
    let x0 = rect.0.max(clip.0).max(target.origin_x);
    let x1 = rect.2.min(clip.2).min(target.origin_x + target.w);
    let y0 = rect.1.max(clip.1).max(target.origin_y);
    let y1 = rect.3.min(clip.3).min(target.origin_y + target.h);
    for y in y0..y1 {
        for x in x0..x1 {
            let at =
                (y - target.origin_y) as usize * target.w as usize + (x - target.origin_x) as usize;
            paint(&mut target.pixels[at], x - rect.0, y - rect.1);
        }
    }
}

/// Where in the source (in its pixels) the slot begins, for a picture `source` px long scaled by
/// `scale` into `slot` px. Stock centres on whole screen pixels (measured 2026-12-24): half a pixel
/// off is enough to change how small text looks. An exact half cuts the smaller amount.
fn cover_offset(source: i32, slot: i32, scale: f32) -> f32 {
    // The hair above one half keeps float noise in an exact half from rounding up.
    ((source as f32 * scale - slot as f32) / 2.0 - 0.501)
        .ceil()
        .max(0.0)
        / scale
}

/// Draw `source` scaled to cover `rect`, centred and cut to it, with rounded corners.
pub fn draw_cover(
    target: &mut Target,
    source: &Source,
    rect: (i32, i32, i32, i32),
    clip: (i32, i32, i32, i32),
) {
    let (w, h) = (rect.2 - rect.0, rect.3 - rect.1);
    if w <= 0 || h <= 0 || source.w <= 0 || source.h <= 0 {
        return;
    }
    let mut scale = (w as f32 / source.w as f32).max(h as f32 / source.h as f32);
    // A thumbnail made for this slot is copied pixel for pixel.
    let exact = (scale - 1.0).abs() < 0.02 && source.w >= w - 1 && source.h >= h - 1;
    if exact {
        scale = 1.0;
    }
    let (off_x, off_y) = if exact {
        (
            ((source.w - w) as f32 / 2.0).floor(),
            ((source.h - h) as f32 / 2.0).floor(),
        )
    } else {
        (
            cover_offset(source.w, w, scale),
            cover_offset(source.h, h, scale),
        )
    };
    let sample = |x: i32, y: i32| {
        source.pixels[(y.clamp(0, source.h - 1) * source.w + x.clamp(0, source.w - 1)) as usize]
    };
    visit(target, rect, clip, |dst, x, y| {
        let covered = coverage(x, y, w, h, RADIUS);
        if covered <= 0.0 {
            return;
        }
        let u = off_x + (x as f32 + 0.5) / scale - 0.5;
        let v = off_y + (y as f32 + 0.5) / scale - 0.5;
        let (ix, iy) = (u.floor() as i32, v.floor() as i32);
        let (fx, fy) = (u - ix as f32, v - iy as f32);
        let corners = [
            (sample(ix, iy), (1.0 - fx) * (1.0 - fy)),
            (sample(ix + 1, iy), fx * (1.0 - fy)),
            (sample(ix, iy + 1), (1.0 - fx) * fy),
            (sample(ix + 1, iy + 1), fx * fy),
        ];
        let channel = |shift: u32| {
            corners
                .iter()
                .map(|&(p, k)| ((p >> shift) & 255) as f32 * k)
                .sum::<f32>()
        };
        let alpha = if source.opaque {
            1.0
        } else {
            channel(24) / 255.0
        };
        let mut out = 0;
        for shift in [0, 8, 16] {
            let under = ((*dst >> shift) & 255) as f32;
            let value = channel(shift) + under * (1.0 - alpha);
            let value = under + (value.clamp(0.0, 255.0) - under) * covered;
            out |= (value.round() as u32) << shift;
        }
        *dst = out;
    });
}

/// A filled rounded rectangle: the placeholder before a thumbnail arrives.
pub fn draw_fill(
    target: &mut Target,
    rect: (i32, i32, i32, i32),
    color: u32,
    clip: (i32, i32, i32, i32),
) {
    let (w, h) = (rect.2 - rect.0, rect.3 - rect.1);
    visit(target, rect, clip, |dst, x, y| {
        *dst = mix(*dst, color, coverage(x, y, w, h, RADIUS));
    });
}

/// Lay `share` of `color` over the rounded rectangle `rect`.
pub fn draw_wash(
    target: &mut Target,
    rect: (i32, i32, i32, i32),
    color: u32,
    share: f32,
    clip: (i32, i32, i32, i32),
) {
    let (w, h) = (rect.2 - rect.0, rect.3 - rect.1);
    visit(target, rect, clip, |dst, x, y| {
        *dst = mix(*dst, color, coverage(x, y, w, h, RADIUS) * share);
    });
}

/// A rounded outline `thickness` px wide along the inside of `rect`.
pub fn draw_ring(
    target: &mut Target,
    rect: (i32, i32, i32, i32),
    thickness: i32,
    color: u32,
    opacity: f32,
    clip: (i32, i32, i32, i32),
) {
    let (w, h) = (rect.2 - rect.0, rect.3 - rect.1);
    let t = thickness;
    visit(target, rect, clip, |dst, x, y| {
        let outer = coverage(x, y, w, h, RADIUS);
        let inner = if x >= t && y >= t && x < w - t && y < h - t {
            coverage(x - t, y - t, w - 2 * t, h - 2 * t, RADIUS - t)
        } else {
            0.0
        };
        let share = (outer - inner).clamp(0.0, 1.0) * opacity;
        if share > 0.0 {
            *dst = mix(*dst, color, share);
        }
    });
}

#[cfg(windows)]
thread_local! {
    static HEADER: crate::uitext::UiText = crate::uitext::UiText::new(14, 600);
    static YEAR: crate::uitext::UiText = crate::uitext::UiText::new(14, 400);
}

const PLACEHOLDER: u32 = 0x212121;
const ACCENT: u32 = 0x4cc2ff;
/// Stock lightens a hovered picture with this share of white (measured 2026-12-24).
const HOVER_WASH: f32 = 0.06;
/// The thin line stock draws inside the selection ring.
const SELECTION_INNER: u32 = 0x454545;

/// Paint the Gallery: the pinned month header, the pictures and the year scrubber.
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub fn paint(
    canvas: &mut reforge_ui::Canvas,
    thumbs: Option<&reforge_shell::thumbnails::ThumbnailService>,
    listing: &reforge_shell::Listing,
    namespace: &crate::window::places::NamespaceView,
    selection: &crate::selection::Selection,
    layout: &GalleryLayout,
    bottom: i32,
    scroll_y: i32,
    hover: &crate::hover::HoverEngine,
    dirty: Option<crate::hover::DirtyRect>,
) {
    use crate::hover::{HoverTarget, intersect_rect};
    use reforge_ui::theme;

    let header_line = PANE_TOP - 1;
    let pane = (layout.left, header_line, layout.right, bottom);
    let area = match dirty {
        Some(d) => match intersect_rect(d, pane) {
            Some(r) => r,
            None => return,
        },
        None => pane,
    };
    canvas.fill_rect(
        area.0,
        area.1,
        area.2 - area.0,
        area.3 - area.1,
        theme::LIST_BG,
    );
    if area.1 <= header_line {
        canvas.fill_rect(area.0, header_line, area.2 - area.0, 1, theme::HEADER_LINE);
    }
    let clip = (
        area.0.max(layout.left),
        area.1.max(LIST_TOP),
        area.2.min(layout.right),
        area.3.min(bottom),
    );

    // Pictures. Direct pixel access below needs GDI's queued drawing to be done.
    reforge_win::frame::flush();
    let (origin_x, origin_y) = (-canvas.origin().0, -canvas.origin().1);
    for tile in &layout.tiles[layout.visible(scroll_y, bottom)] {
        let i = tile.index;
        let rect = (
            tile.rect.0,
            tile.rect.1 - scroll_y,
            tile.rect.2,
            tile.rect.3 - scroll_y,
        );
        if clip.0 >= clip.2 || intersect_rect(rect, clip).is_none() {
            continue;
        }
        let row = namespace.row(i);
        let path = row.filesystem.as_ref().unwrap_or(&row.id);
        let name = listing.name(i);
        let bitmap = thumbs.and_then(|service| {
            let ext = crate::view_modes::render::item_extension(path, &name);
            let size = GALLERY_THUMB as i32;
            let (exact, fallback) = service.get_or_request_with_fallback(
                path,
                path,
                size,
                listing.entry(i).modified,
                &ext,
                true,
                false,
            );
            exact.flatten().or(fallback)
        });
        let (w, h) = (canvas.width, canvas.height);
        let mut target = Target {
            pixels: canvas.pixels_mut(),
            w,
            h,
            origin_x,
            origin_y,
        };
        match bitmap {
            Some(b) => draw_cover(
                &mut target,
                &Source {
                    pixels: &b.bgra,
                    w: b.w,
                    h: b.h,
                    opaque: b.opaque,
                },
                rect,
                clip,
            ),
            None => draw_fill(&mut target, rect, PLACEHOLDER, clip),
        }
        let alpha = hover.alpha_for(HoverTarget::ListItem(i));
        if alpha > 0.0 {
            draw_wash(&mut target, rect, 0x00ff_ffff, HOVER_WASH * alpha, clip);
        }
        if selection.rows.contains(&i) {
            // The ring covers the outer three pixels; its innermost one is the dim line.
            draw_ring(&mut target, rect, 3, SELECTION_INNER, 1.0, clip);
            draw_ring(&mut target, rect, 2, ACCENT, 1.0, clip);
        }
    }

    if layout.tiles.is_empty() {
        let message = "Dieser Ordner ist leer.";
        YEAR.with(|f| {
            let x = (layout.left + layout.right - f.width(message)) / 2;
            f.draw(canvas, x, HEADER_Y + 24, message, theme::TEXT_PRIMARY);
        });
    }

    // Month header.
    if let Some((newest, oldest)) = layout.months_on_screen(scroll_y, bottom) {
        let name =
            |month: u32| reforge_shell::month_year((month / 12) as u16, (month % 12) as u16 + 1);
        let label = if newest == oldest {
            name(newest)
        } else {
            format!("{} - {}", name(newest), name(oldest))
        };
        HEADER.with(|f| {
            f.draw(
                canvas,
                layout.left + MARGIN_LEFT - 1,
                HEADER_Y,
                &label,
                theme::TEXT_PRIMARY,
            );
        });
    }

    // Year scrubber.
    let centre = layout.right - SCRUB_FROM_RIGHT;
    // Stock's arrow heads, the down one mirrored.
    for (row, (start, greys)) in (0..).zip(SCRUB_ARROW) {
        for (x, &grey) in (centre + start..).zip(greys) {
            let color = u32::from(grey) * 0x0001_0101;
            canvas.fill_rect(x, SCRUB_UP_Y + row, 1, 1, color);
            canvas.fill_rect(x, bottom - SCRUB_DOWN_FROM_BOTTOM + 5 - row, 1, 1, color);
        }
    }
    if let Some(tile) = layout.tiles.first() {
        let year = (tile.month / 12).to_string();
        YEAR.with(|f| {
            let width = f.width(&year);
            f.draw(
                canvas,
                centre - width / 2,
                // Its top sits behind the position bar, as in stock.
                SCRUB_YEAR_Y - 2,
                &year,
                theme::TEXT_PRIMARY,
            );
        });
    }
    // The position bar, its ends rounded like stock's.
    let top = layout.thumb_y(scroll_y, bottom);
    canvas.fill_rect(centre - 15, top, 30, 3, ACCENT);
    for (row, ends) in (0..).zip([[0.5, 0.45], [0.95, 0.9], [0.45, 0.45]]) {
        for (x, share) in [centre - 15, centre + 14].into_iter().zip(ends) {
            canvas.fill_rect(x, top + row, 1, 1, mix(theme::LIST_BG, ACCENT, share));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_centred_on_whole_screen_pixels_like_stocks() {
        // Stock's tiles: picture width and height, slot width and height, pixels cut left.
        for (w, h, slot, height, cut) in [
            (709, 630, 167, 160, 7.0),
            (677, 394, 260, 160, 7.0),
            (761, 529, 213, 160, 9.0),
            (768, 432, 269, 160, 8.0),
            (768, 384, 303, 160, 8.0),
        ] {
            let scale = (slot as f32 / w as f32).max(height as f32 / h as f32);
            assert!(
                (cover_offset(w, slot, scale) * scale - cut).abs() < 0.001,
                "{w}x{h}"
            );
        }
    }

    /// The pictures at the top of the Gallery on the reference PC.
    const SIZES: [(u32, u32); 18] = [
        (177, 178),
        (709, 630),
        (1022, 1338),
        (761, 529),
        (807, 710),
        (677, 394),
        (2559, 1439),
        (935, 468),
        (2556, 1439),
        (2553, 1439),
        (360, 160),
        (1081, 686),
        (238, 252),
        (1243, 923),
        (364, 497),
        (531, 707),
        (1082, 457),
        (1377, 577),
    ];

    fn layout(window_w: i32) -> GalleryLayout {
        let items: Vec<GalleryItem> = SIZES
            .iter()
            .enumerate()
            .map(|(index, &pixels)| GalleryItem {
                index,
                pixels,
                month: 2026 * 12 + 11,
            })
            .collect();
        GalleryLayout::build(&items, 277, window_w - 8)
    }

    fn line_widths(layout: &GalleryLayout, line: usize) -> Vec<i32> {
        let top = LIST_TOP + line as i32 * LINE_PITCH;
        layout
            .tiles
            .iter()
            .filter(|t| t.rect.1 == top)
            .map(|t| t.rect.2 - t.rect.0)
            .collect()
    }

    #[test]
    fn lines_break_and_scale_like_stock() {
        let cases: [(i32, usize, &[i32]); 9] = [
            (1280, 0, &[151, 171, 116, 218, 173]),
            (1280, 1, &[267, 276, 310]),
            (1280, 2, &[261, 261, 331]),
            (1280, 3, &[244, 146, 209, 113, 116]),
            (940, 0, &[177, 200, 136]),
            (940, 1, &[172, 136, 205]),
            (1600, 0, &[158, 178, 121, 228, 180, 272]),
            (1600, 1, &[282, 317, 282, 281]),
            (1920, 0, &[160, 182, 123, 232, 183, 277, 287]),
        ];
        for (window, line, stock) in cases {
            assert_eq!(
                line_widths(&layout(window), line),
                stock,
                "{window} line {line}"
            );
        }
    }

    #[test]
    fn tiles_sit_where_stocks_do() {
        // Left and right edges of stock's tiles in a 1260 px window (screen, 2026-12-24).
        let stock: [&[(i32, i32)]; 3] = [
            &[(307, 454), (466, 633), (645, 758), (770, 983), (996, 1164)],
            &[(307, 567), (579, 848), (861, 1164)],
            &[(307, 562), (574, 829), (841, 1164)],
        ];
        let layout = layout(1260);
        for (line, edges) in stock.into_iter().enumerate() {
            let top = LIST_TOP + line as i32 * LINE_PITCH;
            let got: Vec<(i32, i32)> = layout
                .tiles
                .iter()
                .filter(|t| t.rect.1 == top)
                .map(|t| (t.rect.0, t.rect.2))
                .collect();
            assert_eq!(got, edges, "line {line}");
        }
    }

    #[test]
    fn a_line_fills_the_pane_and_the_last_one_is_not_stretched() {
        let built = layout(1280);
        let first = &built.tiles[0..5];
        assert_eq!(first[0].rect.0, 307);
        assert_eq!(first[4].rect.2, 1184);
        let lines = justify(&[100.0, 100.0], 877.0);
        assert_eq!(lines, vec![(0, 2, 1.0)]);
    }

    #[test]
    fn hit_test_keys_and_months() {
        let built = layout(1280);
        assert_eq!(built.item_at(310, 200, 768, 0), Some(0));
        assert_eq!(built.item_at(310, 190, 768, 0), None);
        assert_eq!(built.item_at(310, 200, 768, LINE_PITCH), Some(5));
        assert_eq!(built.step(Some(0), NavDir::Right), Some(1));
        assert_eq!(built.step(Some(0), NavDir::Down), Some(5));
        assert_eq!(built.step(Some(5), NavDir::Up), Some(0));
        assert_eq!(built.step(Some(0), NavDir::End), Some(17));
        assert_eq!(
            built.months_on_screen(0, 768),
            Some((2026 * 12 + 11, 2026 * 12 + 11))
        );
        assert_eq!(built.thumb_y(0, 768), 216);
        assert!(built.scrub(1237, 400, 768, 0).is_some());
        assert_eq!(built.scrub(900, 400, 768, 0), None);
    }

    #[test]
    fn pictures_cover_their_slot_with_round_corners() {
        let mut pixels = vec![0u32; 20 * 20];
        let mut target = Target {
            pixels: &mut pixels,
            w: 20,
            h: 20,
            origin_x: 0,
            origin_y: 0,
        };
        let white = [0xffff_ffffu32; 4];
        let source = Source {
            pixels: &white,
            w: 2,
            h: 2,
            opaque: true,
        };
        draw_cover(&mut target, &source, (0, 0, 20, 20), (0, 0, 20, 20));
        assert_eq!(pixels[10 * 20 + 10], 0x00ff_ffff);
        assert_eq!(pixels[0], 0, "the corner is cut");
        assert_eq!(pixels[10 * 20], 0x00ff_ffff);
    }

    #[test]
    fn no_em_dash_in_gallery_view() {
        assert!(!include_str!("gallery_view.rs").contains('\u{2014}'));
    }
}
