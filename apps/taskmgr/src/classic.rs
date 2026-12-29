//! Classic GDI ClearType Segoe UI, the text stock Task Manager draws in its page content
//! (measured against `references/taskmgr/dark-de-performance.png`: 28 px heading, 16 px header
//! and card titles, 20 px values, 12 px labels, 11 px graph labels).
//!
//! Stock applies no kerning, while `reforge_ui::TextRenderer` applies the font's kerning pairs, so
//! the string is drawn glyph by glyph on whole-pixel advances. Single glyphs carry no pair.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;

use reforge_ui::{Canvas, TextRenderer};

pub struct Classic {
    px: i32,
    font: OnceCell<TextRenderer>,
    widths: RefCell<HashMap<char, i32>>,
}

impl Classic {
    pub fn new(px: i32) -> Self {
        Self {
            px,
            font: OnceCell::new(),
            widths: RefCell::new(HashMap::new()),
        }
    }

    fn font(&self) -> &TextRenderer {
        self.font
            .get_or_init(|| TextRenderer::new("Segoe UI", self.px))
    }

    fn char_width(&self, c: char) -> i32 {
        if let Some(&w) = self.widths.borrow().get(&c) {
            return w;
        }
        let mut buf = [0u8; 4];
        let w = self.font().width(c.encode_utf8(&mut buf));
        self.widths.borrow_mut().insert(c, w);
        w
    }

    pub fn width(&self, text: &str) -> i32 {
        text.chars().map(|c| self.char_width(c)).sum()
    }

    /// `text`, or its longest start plus `...` that is at most `avail` pixels wide.
    pub fn fit(&self, text: &str, avail: i32) -> String {
        if self.width(text) <= avail {
            return text.to_string();
        }
        let room = avail - self.width("...");
        let mut used = 0;
        let mut out: String = text
            .chars()
            .take_while(|&c| {
                used += self.char_width(c);
                used <= room
            })
            .collect();
        out.push_str("...");
        out
    }

    /// Draw with the cell's top left at `(x, y)`.
    pub fn draw(&self, canvas: &mut Canvas, x: i32, y: i32, text: &str, rgb: u32) {
        let font = self.font();
        let mut pen = x;
        let mut buf = [0u8; 4];
        for c in text.chars() {
            if c != ' ' {
                font.draw(canvas.hdc(), pen, y, c.encode_utf8(&mut buf), rgb);
            }
            pen += self.char_width(c);
        }
    }

    /// Draw so that the text ends at `right`.
    pub fn draw_right(&self, canvas: &mut Canvas, right: i32, y: i32, text: &str, rgb: u32) {
        self.draw(canvas, right - self.width(text), y, text, rgb);
    }
}
