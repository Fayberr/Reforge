//! Text in the modern (WinUI style, greyscale) look: the exact renderer when it can be created,
//! plain GDI as a fallback so the window never loses its text.
//!
//! The exact recipe (Segoe UI Variable with its optical size axis set to size x 0.75) was found by
//! the text worker, see docs/experiments/text.md.

use std::cell::OnceCell;

use reforge_ui::{Canvas, TextRenderer, modern_text::ModernText};

pub struct UiText {
    modern: OnceCell<Option<ModernText>>,
    px: i32,
    weight: i32,
    fallback: OnceCell<TextRenderer>,
}

impl UiText {
    /// `px` is the pixel height, `weight` a Windows font weight (400 normal, 600 semibold).
    pub fn new(px: i32, weight: i32) -> UiText {
        UiText {
            modern: OnceCell::new(),
            px,
            weight,
            fallback: OnceCell::new(),
        }
    }

    fn fallback(&self) -> &TextRenderer {
        self.fallback
            .get_or_init(|| TextRenderer::new("Segoe UI Variable Text", self.px))
    }

    fn modern(&self) -> &Option<ModernText> {
        self.modern.get_or_init(|| {
            ModernText::with_weight("Segoe UI Variable", self.px as f32, self.weight).ok()
        })
    }

    /// The width rounded up, as WinUI sizes a control around its label.
    pub fn width_ceil(&self, text: &str) -> i32 {
        match self.modern() {
            Some(m) => m
                .width(text)
                .map_or_else(|_| self.fallback().width(text), |w| w.ceil() as i32),
            None => self.fallback().width(text),
        }
    }

    pub fn width(&self, text: &str) -> i32 {
        match self.modern() {
            Some(m) => m
                .width(text)
                .map_or_else(|_| self.fallback().width(text), |w| w.round() as i32),
            None => self.fallback().width(text),
        }
    }

    /// A breadcrumb name as stock lays it out: `(width, inset of the text)`. The width is the
    /// fractional one cut off and at least 6 pixels, a narrower name is centered in those
    /// (docs/experiments/breadcrumb-parity.md).
    pub fn crumb_width(&self, text: &str) -> (i32, i32) {
        let width = match self.modern() {
            Some(m) => m
                .width(text)
                .map_or_else(|_| self.fallback().width(text), |w| w.floor() as i32),
            None => self.fallback().width(text),
        };
        (width.max(6), (6 - width + 1).max(0) / 2)
    }

    /// The shortest start of `text` that is at least `room` pixels wide (all of it if it is
    /// narrower), so that the caller can cut it off at exactly `room` by painting over the rest.
    pub fn overhang<'a>(&self, text: &'a str, room: i32) -> &'a str {
        if self.width(text) <= room {
            return text;
        }
        let ends: Vec<usize> = text.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
        let first = ends.partition_point(|&end| self.width(&text[..end]) < room);
        ends.get(first).map_or(text, |&end| &text[..end])
    }

    /// The longest start of `text` that is at most `avail` pixels wide, with no ellipsis: stock
    /// trims a tab title at a whole character (measured 2026-12-25 on "Alle
    /// Systemsteuerungselemen").
    pub fn clip_chars(&self, text: &str, avail: i32) -> String {
        if self.width(text) <= avail {
            return text.to_string();
        }
        let ends: Vec<usize> = text.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
        let fit = ends.partition_point(|&end| self.width(&text[..end]) <= avail);
        text[..fit.checked_sub(1).map_or(0, |i| ends[i])].to_string()
    }

    /// Shorten `text` with a trailing ellipsis so it is at most `avail` pixels wide.
    pub fn fit(&self, text: &str, avail: i32) -> String {
        if self.width(text) <= avail {
            return text.to_string();
        }
        let chars: Vec<char> = text.chars().collect();
        for n in (0..chars.len()).rev() {
            let candidate: String = chars[..n].iter().collect::<String>() + "\u{2026}";
            if self.width(&candidate) <= avail {
                return candidate;
            }
        }
        "\u{2026}".to_string()
    }

    pub fn draw_on_surface(
        &self,
        canvas: &mut Canvas,
        position: (i32, i32),
        text: &str,
        rgb: u32,
        opacity: u8,
        surface: reforge_ui::TextSurface,
    ) {
        if self.modern().as_ref().is_some_and(|m| {
            m.draw_on_surface(
                canvas,
                (position.0 as f32, position.1 as f32),
                text,
                rgb,
                opacity,
                surface,
            )
            .is_ok()
        }) {
            return;
        }
        self.draw_with_opacity(canvas, position.0, position.1, text, rgb, opacity);
    }

    /// Draw with the top left of the text box at (x, y), touching only pixels inside `clip`
    /// (left, top, right, bottom).
    pub fn draw_clipped(
        &self,
        canvas: &mut Canvas,
        x: i32,
        y: i32,
        text: &str,
        rgb: u32,
        clip: (i32, i32, i32, i32),
    ) {
        if let Some(m) = self.modern()
            && m.draw_clipped(canvas, (x as f32, y as f32), text, rgb, clip)
                .is_ok()
        {
            return;
        }
        self.fallback()
            .draw_clipped(canvas.hdc(), x + 1, y, text, rgb, clip);
    }

    /// Draw with the top left of the text box at (x, y).
    pub fn draw(&self, canvas: &mut Canvas, x: i32, y: i32, text: &str, rgb: u32) {
        self.draw_with_opacity(canvas, x, y, text, rgb, 255);
    }

    /// Like `draw`, with the color at `opacity` out of 255 (the search placeholder is white at 197).
    pub fn draw_with_opacity(
        &self,
        canvas: &mut Canvas,
        x: i32,
        y: i32,
        text: &str,
        rgb: u32,
        opacity: u8,
    ) {
        if let Some(m) = self.modern() {
            let drawn = if opacity == 255 {
                m.draw(canvas, x as f32, y as f32, text, rgb)
            } else {
                m.draw_with_opacity(canvas, (x as f32, y as f32), text, rgb, opacity)
            };
            if drawn.is_ok() {
                return;
            }
        }
        // Fallback: GDI draws one pixel to the right of the exact renderer's origin.
        self.fallback().draw(canvas.hdc(), x + 1, y, text, rgb);
    }
}

/// Start the font machinery on a background thread. DirectWrite's first use (font collection,
/// glyph caches, software Direct2D) costs tens of milliseconds, and the system keeps most of that
/// work for the whole process, so doing it early on another thread lets it overlap with reading the
/// folder and creating the window. Call as the first thing in the process.
pub fn warm_up() {
    let _ = std::thread::Builder::new()
        .name("reforge-text-warmup".into())
        .spawn(|| {
            let Ok(mut canvas) = Canvas::new(400, 40) else {
                return;
            };
            for (px, weight, text) in [
                (12, 400, "Neu Sortieren Anzeigen Vorschau"),
                (14, 400, "Dieser PC Volume (X:) .Development durchsuchen"),
                (12, 600, ".Development"),
            ] {
                if let Ok(m) = ModernText::with_weight("Segoe UI Variable", px as f32, weight) {
                    let _ = m.draw(&mut canvas, 0.0, 0.0, text, 0xffffff);
                }
            }
        });
}
