//! Main view icons and captions, placed where the stock capture has them.
//!
//! The glyphs come from the installed Segoe Fluent Icons font. Stock renders several of them at
//! fractional sizes and positions and with thinner strokes than our rasterizer, so each icon keeps
//! its measured size, origin and coverage exponent (fitted against
//! `references/quicksettings/dark-de-main.png`, see the parity report).

use std::{cell::RefCell, collections::HashMap};

use reforge_ui::{Canvas, ModernText};

use crate::draw::text_surface;

/// How one glyph is drawn. `at` is the top left of the text box relative to an anchor point.
#[derive(Clone, Copy)]
pub struct Icon {
    pub glyph: &'static str,
    pub size: f32,
    pub at: (f32, f32),
    /// Exponent applied to the glyph coverage, 1.0 leaves the rasterizer output unchanged.
    pub gamma: f32,
}

impl Icon {
    /// A glyph centered in its own box, for icons the stock main view does not show.
    pub const fn centered(glyph: &'static str, size: f32) -> Self {
        Self {
            glyph,
            size,
            at: (-size / 2.0, -size / 2.0),
            gamma: 1.45,
        }
    }

    const fn new(glyph: &'static str, size: f32, x: f32, y: f32, gamma: f32) -> Self {
        Self {
            glyph,
            size,
            at: (x, y),
            gamma,
        }
    }
}

// Tile icons, relative to the center of their zone (main half of a split pill, else the pill).
pub const WIFI: Icon = Icon::new("\u{E701}", 13.75, -7.38, -5.62, 2.45);
pub const BLUETOOTH: Icon = Icon::new("\u{E702}", 14.0, -6.5, -6.0, 2.7);
pub const AIRPLANE: Icon = Icon::new("\u{E709}", 15.0, -7.5, -7.5, 2.2);
pub const ACCESSIBILITY: Icon = Icon::new("\u{E776}", 13.5, -14.75, -6.75, 1.45);
pub const ACCESSIBILITY_CHEVRON: Icon = Icon::new("\u{E76C}", 12.0, 3.75, -6.0, 0.95);
pub const LIVE_CAPTIONS: Icon = Icon::new("\u{ED1E}", 16.0, -8.0, -8.0, 1.0);
pub const NIGHT_LIGHT: Icon = Icon::new("\u{F08C}", 14.25, -7.12, -7.38, 2.95);
pub const SPLIT_CHEVRON: Icon = Icon::new("\u{E76C}", 14.0, -7.0, -7.0, 1.0);

// Slider row and footer, relative to the window origin.
pub const SPEAKER_AT: (f32, f32) = (25.0, 244.0);
pub const MIXER: Icon = Icon::new("\u{F4C3}", 16.0, 311.0, 244.0, 1.0);
#[allow(dead_code)]
pub const MIXER_CHEVRON: Icon = Icon::new("\u{E76C}", 12.0, 327.75, 246.0, 0.95);
#[allow(dead_code)]
pub const GEAR: Icon = Icon::new("\u{E713}", 14.5, 321.75, 302.75, 1.7);

/// Scratch surface the glyph coverage is rendered into.
const SCRATCH: i32 = 32;

#[derive(Default)]
pub struct IconPainter {
    fonts: RefCell<HashMap<u32, Option<ModernText>>>,
    scratch: RefCell<Option<Canvas>>,
}

impl IconPainter {
    /// Draw `icon` with its box anchored at `anchor` in `color`. `under` is the color it sits on:
    /// the rasterizer weighs dark and light text differently, so coverage is taken on that pair.
    pub fn draw(
        &self,
        canvas: &mut Canvas,
        anchor: (f32, f32),
        icon: Icon,
        color: u32,
        under: u32,
    ) {
        let mut fonts = self.fonts.borrow_mut();
        let Some(font) = fonts
            .entry((icon.size * 100.0) as u32)
            .or_insert_with(|| ModernText::new("Segoe Fluent Icons", icon.size).ok())
        else {
            return;
        };
        let mut scratch = self.scratch.borrow_mut();
        if scratch.is_none() {
            *scratch = Canvas::new(SCRATCH, SCRATCH).ok();
        }
        let Some(scratch) = scratch.as_mut() else {
            return;
        };
        // Coverage is read back from the green channel; the position fraction stays in it.
        let green = |rgb: u32| ((rgb >> 8) & 0xff) as f32;
        let span = green(color) - green(under);
        if span == 0.0 {
            return;
        }
        let (x, y) = (anchor.0 + icon.at.0, anchor.1 + icon.at.1);
        let (left, top) = (x.floor() as i32 - 4, y.floor() as i32 - 4);
        scratch.clear(under);
        let origin = (x - left as f32, y - top as f32);
        if font
            .draw_on_surface(scratch, origin, icon.glyph, color, 255, text_surface(under))
            .is_err()
        {
            return;
        }
        for (i, &px) in scratch.pixels().iter().enumerate() {
            let coverage = ((green(px) - green(under)) / span).clamp(0.0, 1.0);
            if coverage <= 0.0 {
                continue;
            }
            let alpha = coverage.powf(icon.gamma);
            canvas.blend_pixel(
                left + i as i32 % SCRATCH,
                top + i as i32 / SCRATCH,
                color,
                (alpha * 255.0).round() as u8,
            );
        }
    }
}

#[derive(Default)]
pub struct CaptionPainter {
    font: RefCell<Option<Option<ModernText>>>,
}

impl CaptionPainter {
    /// Draw one 12 px caption line centered on `center_x` with stock's fractional placement.
    /// Text wider than `room` is cut with an ellipsis.
    pub fn draw(&self, canvas: &mut Canvas, center_x: i32, top: i32, text: &str, room: i32) {
        let mut slot = self.font.borrow_mut();
        let Some(font) = slot
            .get_or_insert_with(|| ModernText::with_weight("Segoe UI Variable", 12.0, 400).ok())
        else {
            return;
        };
        let measure = |s: &str| font.width(s).unwrap_or(0.0);
        let mut line = text.to_string();
        let mut chars = text.chars().count();
        while measure(&line) > room as f32 && chars > 0 {
            chars -= 1;
            line = text.chars().take(chars).chain(Some('\u{2026}')).collect();
        }
        let x = center_x as f32 - measure(&line) / 2.0;
        let _ = font.draw_on_surface(
            canvas,
            (x, top as f32),
            &line,
            0xff_ffff,
            255,
            text_surface(crate::theme::QsTheme::SURFACE_BG),
        );
    }
}
