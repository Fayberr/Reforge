//! Glyphs from the installed Fluent icon font, with grayscale coverage (Windows only).
use reforge_ui::{Canvas, ModernText, TextRenderer, TextSurface};
use std::cell::OnceCell;

pub struct Glyphs {
    px: i32,
    modern: OnceCell<Option<ModernText>>,
    fallback: OnceCell<TextRenderer>,
}

impl Glyphs {
    pub fn new(px: i32) -> Self {
        Self {
            px,
            modern: OnceCell::new(),
            fallback: OnceCell::new(),
        }
    }
    /// White or `color` at `opacity` out of 255, on the material behind the glyph. Where the
    /// pixels are not that material (a hover fill) the glyph is blended straight over them.
    pub fn draw(
        &self,
        canvas: &mut Canvas,
        (x, y): (i32, i32),
        text: &str,
        color: u32,
        opacity: u8,
        surface: TextSurface,
    ) {
        if self
            .modern
            .get_or_init(|| ModernText::new("Segoe Fluent Icons", self.px as f32).ok())
            .as_ref()
            .is_some_and(|font| {
                font.draw_on_surface(canvas, (x as f32, y as f32), text, color, opacity, surface)
                    .is_ok()
            })
        {
            return;
        }
        self.fallback
            .get_or_init(|| TextRenderer::new("Segoe Fluent Icons", self.px))
            .draw(
                canvas.hdc(),
                x,
                y,
                text,
                crate::color::mix(surface.background(), color, f32::from(opacity) / 255.0),
            );
    }
}
