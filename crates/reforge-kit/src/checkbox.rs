//! The item check boxes of "Elementkontrollkästchen" (Anzeigen > Einblenden), drawn the way stock
//! draws them, measured on build 26300 in the dark theme: a 13 x 13 box with 3 px corners, the
//! header "select all" box light with a grey ring, a selected row's box accent blue with a white
//! tick. The hover box (an empty outline) was not measurable on the hidden desktop and is a guess.

#[cfg(windows)]
use reforge_ui::Canvas;

/// Outer size of a box.
pub const SIZE: i32 = 13;
/// Where the Name column's content starts to the right of its normal place (icon and text).
pub const CONTENT_SHIFT: i32 = 15;
/// The Name header text moves right by this much.
pub const HEADER_TEXT_SHIFT: i32 = 17;
/// The selection pill reaches this far further left to include the box.
pub const PILL_EXTRA: i32 = 7;
/// The box sits this far inside the selection pill.
pub const PILL_INSET: i32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxKind {
    /// Header "select all": light fill with a grey ring.
    Header,
    /// Empty outline shown on a hovered row.
    Hover,
    /// Selected row: accent fill, white tick.
    Checked,
}

#[cfg(windows)]
const RING: u32 = 0x626262;
#[cfg(windows)]
const LIGHT: u32 = 0xf3f3f3;
#[cfg(windows)]
const HOVER_RING: u32 = 0x9d9d9d;
#[cfg(windows)]
const ACCENT_FILL: u32 = 0x005fb8;
#[cfg(windows)]
const TICK: u32 = 0xffffff;
const SS: i32 = 8;

fn in_rrect(x: f32, y: f32, l: f32, t: f32, r: f32, b: f32, rad: f32) -> bool {
    if x < l || x > r || y < t || y > b {
        return false;
    }
    let cx = x.clamp(l + rad, r - rad);
    let cy = y.clamp(t + rad, b - rad);
    (x - cx).hypot(y - cy) <= rad
}

fn near_tick(x: f32, y: f32) -> bool {
    // Fitted to the stock pixels of a selected row's tick, in box coordinates.
    const PTS: [(f32, f32); 3] = [(3.2, 6.6), (5.2, 8.6), (9.6, 4.0)];
    PTS.windows(2).any(|seg| {
        let ((x0, y0), (x1, y1)) = (seg[0], seg[1]);
        let (dx, dy) = (x1 - x0, y1 - y0);
        let t = (((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        (x - (x0 + t * dx)).hypot(y - (y0 + t * dy)) <= 0.65
    })
}

/// Coverage (0 to 255) of each layer at pixel `(px, py)` of the box: `(ring, fill, tick)`.
fn layers(kind: BoxKind, px: i32, py: i32) -> (u8, u8, u8) {
    let (mut ring, mut fill, mut tick) = (0u32, 0u32, 0u32);
    for sy in 0..SS {
        for sx in 0..SS {
            let x = px as f32 + (sx as f32 + 0.5) / SS as f32;
            let y = py as f32 + (sy as f32 + 0.5) / SS as f32;
            let s = SIZE as f32;
            // The header box's corners are a little tighter than a selected row's.
            let rad = if kind == BoxKind::Checked { 3.0 } else { 2.6 };
            let outer = in_rrect(x, y, 0.0, 0.0, s, s, rad);
            let inner = in_rrect(x, y, 1.0, 1.0, s - 1.0, s - 1.0, rad - 1.0);
            match kind {
                BoxKind::Header => {
                    ring += u32::from(outer && !inner);
                    fill += u32::from(inner);
                }
                BoxKind::Hover => ring += u32::from(outer && !inner),
                BoxKind::Checked => {
                    fill += u32::from(outer);
                    tick += u32::from(near_tick(x, y));
                }
            }
        }
    }
    let norm = |v: u32| ((v * 255 + (SS * SS) as u32 / 2) / (SS * SS) as u32) as u8;
    (norm(ring), norm(fill), norm(tick))
}

/// Draw a box with its top-left corner at drawing coordinate `(x, y)`.
#[cfg(windows)]
pub fn draw(canvas: &mut Canvas, x: i32, y: i32, kind: BoxKind) {
    for py in 0..SIZE {
        for px in 0..SIZE {
            let (ring, fill, tick) = layers(kind, px, py);
            let (ring_color, fill_color) = match kind {
                BoxKind::Header => (RING, LIGHT),
                BoxKind::Hover => (HOVER_RING, 0),
                BoxKind::Checked => (0, ACCENT_FILL),
            };
            canvas.blend_pixel(x + px, y + py, ring_color, ring);
            canvas.blend_pixel(x + px, y + py, fill_color, fill);
            canvas.blend_pixel(x + px, y + py, TICK, tick);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_are_rounded_and_the_middle_is_solid() {
        // Stock: the corner pixel of a selected box is empty, its neighbours half covered.
        assert!(layers(BoxKind::Checked, 0, 0).1 < 12);
        let edge = layers(BoxKind::Checked, 1, 0).1;
        assert!((110..170).contains(&edge), "edge {edge}");
        assert_eq!(layers(BoxKind::Checked, 3, 8).1, 255);
        assert_eq!(layers(BoxKind::Checked, 6, 6).1, 255);
    }

    #[test]
    fn only_a_checked_box_has_a_tick_and_only_the_header_is_light() {
        let ticks = |k| {
            (0..SIZE)
                .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
                .filter(|&(x, y)| layers(k, x, y).2 > 0)
                .count()
        };
        assert!(ticks(BoxKind::Checked) > 8);
        assert_eq!(ticks(BoxKind::Header), 0);
        assert_eq!(ticks(BoxKind::Hover), 0);
        // Header: solid light interior, ring on the edge.
        assert_eq!(layers(BoxKind::Header, 6, 6), (0, 255, 0));
        assert!(layers(BoxKind::Header, 6, 0).0 > 200);
        // Hover: outline only.
        assert_eq!(layers(BoxKind::Hover, 6, 6), (0, 0, 0));
    }
}
