//! Only complete rows are selectable. The drawer never changes video layout.
use crate::state::{Layout, rect_contains};
use reforge_kit::color::DirtyRect;

const ROW_HEIGHT: i32 = 42;
const HEADER: i32 = 52;

#[derive(Clone, Copy)]
pub struct Drawer {
    pub bounds: DirtyRect,
    pub first: usize,
    pub count: usize,
}

impl Drawer {
    pub fn new(layout: &Layout, total: usize, first: usize) -> Option<Self> {
        let top = layout.top_bar?.3 + 8;
        let bottom = layout.bottom_bar?.1 - 8;
        let right = (layout.stage_rect.2 - 8).min(368);
        let capacity = (bottom - top - HEADER - 8) / ROW_HEIGHT;
        if capacity < 1 || right < 180 {
            return None;
        }
        let count = total.min(capacity as usize);
        Some(Self {
            bounds: (8, top, right, bottom),
            first: first.min(total - count),
            count,
        })
    }

    pub fn row(&self, slot: usize) -> DirtyRect {
        let y = self.bounds.1 + HEADER + slot as i32 * ROW_HEIGHT;
        (self.bounds.0 + 6, y, self.bounds.2 - 6, y + ROW_HEIGHT - 2)
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<usize> {
        (0..self.count)
            .find(|&slot| rect_contains(self.row(slot), x, y))
            .map(|slot| self.first + slot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scroll_reaches_last_track_and_skips_gaps() {
        let l = Layout::compute(800, 480, false, false, false, true, false);
        let d = Drawer::new(&l, 100, 999).unwrap();
        let r = d.row(d.count - 1);
        assert_eq!(d.hit(r.0, r.1), Some(99));
        assert_eq!(d.hit(r.0, r.3), None);
        assert_eq!(d.hit(r.0, d.bounds.1 + 10), None);
        assert!(r.3 < l.bottom_bar.unwrap().1);
        assert_eq!(Drawer::new(&l, 0, 10).unwrap().hit(r.0, r.1), None);
    }
}
