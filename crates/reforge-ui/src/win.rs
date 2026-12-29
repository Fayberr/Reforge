//! Windows implementation of the canvas and the text renderer.

use std::{cell::RefCell, collections::HashMap, ffi::c_void};

use windows::{
    Win32::{
        Foundation::{COLORREF, RECT, SIZE},
        Graphics::Gdi::*,
    },
    core::PCWSTR,
};

/// Microseconds spent in `TextRenderer` drawing since start (for start-up profiling).
pub static TEXT_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A top-down 32-bit bitmap with a device context. Pixels are 0x00RRGGBB.
pub struct Canvas {
    pub width: i32,
    pub height: i32,
    hdc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u32,
    /// Added to every drawing coordinate, so callers can keep using one fixed coordinate system
    /// (the reference window's) while the canvas covers only part of it.
    origin: (i32, i32),
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> windows::core::Result<Canvas> {
        // SAFETY: plain GDI object creation; every handle is released in `Drop`.
        unsafe {
            let screen = GetDC(None);
            let hdc = CreateCompatibleDC(Some(screen));
            ReleaseDC(None, screen);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let previous = SelectObject(hdc, bitmap.into());
            Ok(Canvas {
                width,
                height,
                hdc,
                bitmap,
                previous,
                bits: bits.cast(),
                origin: (0, 0),
            })
        }
    }

    /// Make drawing coordinate (0, 0) land at canvas pixel (ox, oy). Applies to `fill_rect`,
    /// `stroke_rect` and to everything drawn through `hdc()` (GDI text, icons).
    pub fn set_origin(&mut self, ox: i32, oy: i32) {
        self.origin = (ox, oy);
        // SAFETY: `hdc` is the live memory device context owned by this canvas.
        unsafe {
            let _ = SetViewportOrgEx(self.hdc, ox, oy, None);
        }
    }

    pub fn hdc(&self) -> HDC {
        self.hdc
    }

    /// The offset added to drawing coordinates. `pixels()` is not offset by it: subtract or add it
    /// when mapping a drawing coordinate to a buffer position.
    pub fn origin(&self) -> (i32, i32) {
        self.origin
    }

    pub fn pixels(&self) -> &[u32] {
        // SAFETY: the DIB section owns `width * height` pixels for as long as `self` lives.
        unsafe { std::slice::from_raw_parts(self.bits, (self.width * self.height) as usize) }
    }

    pub fn pixels_mut(&mut self) -> &mut [u32] {
        // SAFETY: as in `pixels`, and `&mut self` makes the access unique.
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.width * self.height) as usize) }
    }

    pub fn clear(&mut self, rgb: u32) {
        self.pixels_mut().fill(rgb);
    }

    /// Fill a rectangle, clipped to the canvas.
    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgb: u32) {
        let (x, y) = (x + self.origin.0, y + self.origin.1);
        let (x0, y0) = (x.max(0), y.max(0));
        let (x1, y1) = ((x + w).min(self.width), (y + h).min(self.height));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let stride = self.width as usize;
        let px = self.pixels_mut();
        for row in y0..y1 {
            px[row as usize * stride + x0 as usize..row as usize * stride + x1 as usize].fill(rgb);
        }
    }

    /// Blend `rgb` over the pixel at drawing coordinate `(x, y)` with coverage `alpha` (0 to 255),
    /// clipped to the canvas.
    pub fn blend_pixel(&mut self, x: i32, y: i32, rgb: u32, alpha: u8) {
        let (x, y) = (x + self.origin.0, y + self.origin.1);
        if alpha == 0 || x < 0 || y < 0 || x >= self.width || y >= self.height {
            return;
        }
        let a = u32::from(alpha);
        let idx = (y * self.width + x) as usize;
        let p = &mut self.pixels_mut()[idx];
        let mix = |from: u32, to: u32| (from * (255 - a) + to * a + 127) / 255;
        *p = (mix((*p >> 16) & 255, (rgb >> 16) & 255) << 16)
            | (mix((*p >> 8) & 255, (rgb >> 8) & 255) << 8)
            | mix(*p & 255, rgb & 255);
    }

    /// One-pixel outline inside the given rectangle.
    pub fn stroke_rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgb: u32) {
        self.fill_rect(x, y, w, 1, rgb);
        self.fill_rect(x, y + h - 1, w, 1, rgb);
        self.fill_rect(x, y, 1, h, rgb);
        self.fill_rect(x + w - 1, y, 1, h, rgb);
    }

    /// RGBA bytes, for writing a PNG.
    pub fn to_rgba(&self) -> Vec<u8> {
        self.pixels()
            .iter()
            .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255])
            .collect()
    }

    /// Copy the whole canvas to a window's device context.
    pub fn present(&self, dst: HDC) {
        self.present_rect(dst, 0, 0, self.width, self.height);
    }

    /// Copy only the rectangle `(x, y, w, h)` in canvas coordinates to `dst`.
    pub fn present_rect(&self, dst: HDC, x: i32, y: i32, w: i32, h: i32) {
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.width);
        let y1 = (y + h).min(self.height);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        // SAFETY: both device contexts are live; the clamped rect lies within the canvas bitmap.
        let _ = unsafe {
            BitBlt(
                dst,
                x0,
                y0,
                x1 - x0,
                y1 - y0,
                Some(self.hdc),
                x0,
                y0,
                SRCCOPY,
            )
        };
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: releases exactly the objects created in `new`, once.
        unsafe {
            SelectObject(self.hdc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.hdc);
        }
    }
}

/// Pairs of Segoe UI's legacy kerning table that DirectWrite does not apply at 12 px, so stock's
/// file names are not kerned there: anything before a full stop, comma or quote, and a few more
/// (compared pair by pair on 26300, 2026-12-24; `r.` was measured on stock before).
#[rustfmt::skip]
const NOT_KERNED: &[(char, char)] = &[
    ('r', '.'), ('*', 'A'), ('*', 'J'), ('*', 'c'), ('*', 'd'), ('*', 'e'), ('*', 'g'),
    ('*', 'o'), ('*', 'q'), ('A', '*'), ('D', ','), ('D', '.'), ('F', ','), ('F', '.'),
    ('J', ','), ('J', '.'), ('K', 'Q'), ('L', '*'), ('L', '?'), ('O', ','), ('O', '.'),
    ('P', ','), ('P', '.'), ('Q', ','), ('Q', '.'), ('T', ','), ('T', '.'), ('T', 'Q'),
    ('T', 'u'), ('T', 'ü'), ('V', ','), ('V', '.'), ('W', ','), ('W', '.'), ('Y', ','),
    ('Y', '.'), ('Y', 'u'), ('Y', 'ü'), ('[', 'j'), ('c', 'T'), ('e', '"'), ('e', '\''),
    ('f', ','), ('f', '.'), ('f', ']'), ('n', '"'), ('n', '\''), ('o', '"'), ('o', '\''),
    ('q', 'j'), ('r', ','), ('v', ','), ('v', '.'), ('w', ','), ('w', '.'), ('y', ','),
    ('y', '.'), ('{', 'j'),
];

/// Classic GDI ClearType text with the font's kerning pairs applied.
pub struct TextRenderer {
    font: HFONT,
    widths: [i32; 256],
    extra_widths: RefCell<HashMap<u16, i32>>,
    kern: HashMap<u32, i32>,
}

fn colorref(rgb: u32) -> COLORREF {
    COLORREF(((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff))
}

impl TextRenderer {
    /// Segoe UI at 12 px (9 pt at 100 percent), the face and size the Explorer list uses.
    pub fn segoe_ui_12() -> TextRenderer {
        TextRenderer::new("Segoe UI", 12)
    }

    /// Classic GDI ClearType text of `face` at `px` pixels high, with the font's kerning pairs.
    pub fn new(face: &str, px: i32) -> TextRenderer {
        let face: Vec<u16> = face.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: GDI calls on objects created here; the temporary device context is deleted.
        unsafe {
            let hdc = CreateCompatibleDC(None);
            let font = CreateFontW(
                -px,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                DEFAULT_PITCH.0 as u32,
                PCWSTR(face.as_ptr()),
            );
            let old = SelectObject(hdc, font.into());
            let mut widths = [7i32; 256];
            for c in 0..256u32 {
                let mut v = 0;
                if GetCharWidth32W(hdc, c, c, &mut v).as_bool() {
                    widths[c as usize] = v;
                }
            }
            let n = GetKerningPairsW(hdc, None) as usize;
            let mut pairs = vec![KERNINGPAIR::default(); n];
            if n > 0 {
                GetKerningPairsW(hdc, Some(&mut pairs));
            }
            // Explorer lays names out with DirectWrite, which does not apply every pair of this
            // legacy table (see `NOT_KERNED`).
            let kern = pairs
                .iter()
                .filter(|p| {
                    !NOT_KERNED.iter().any(|&(first, second)| {
                        p.wFirst == first as u16 && p.wSecond == second as u16
                    })
                })
                .map(|p| (((p.wFirst as u32) << 16 | p.wSecond as u32), p.iKernAmount))
                .collect();
            SelectObject(hdc, old);
            let _ = DeleteDC(hdc);
            TextRenderer {
                font,
                widths,
                extra_widths: RefCell::new(HashMap::new()),
                kern,
            }
        }
    }

    fn char_width(&self, c: u16) -> i32 {
        if let Some(&w) = self.widths.get(c as usize) {
            return w;
        }
        if let Some(&w) = self.extra_widths.borrow().get(&c) {
            return w;
        }
        let mut w = 12;
        // SAFETY: temporary compatible DC using live `self.font`, released before return.
        unsafe {
            let hdc = CreateCompatibleDC(None);
            let old = SelectObject(hdc, self.font.into());
            let mut v = 0;
            if GetCharWidth32W(hdc, c as u32, c as u32, &mut v).as_bool() {
                w = v;
            }
            SelectObject(hdc, old);
            let _ = DeleteDC(hdc);
        }
        self.extra_widths.borrow_mut().insert(c, w);
        w
    }

    fn advances(&self, u: &[u16]) -> Vec<i32> {
        u.iter()
            .enumerate()
            .map(|(i, &c)| {
                let w = self.char_width(c);
                let k = u.get(i + 1).map_or(0, |&n| {
                    self.kern
                        .get(&((c as u32) << 16 | n as u32))
                        .copied()
                        .unwrap_or(0)
                });
                w + k
            })
            .collect()
    }

    /// Width in pixels the text will take.
    pub fn width(&self, text: &str) -> i32 {
        let u: Vec<u16> = text.encode_utf16().collect();
        if needs_shaping(&u) {
            return self.shaped_width(&u);
        }
        self.advances(&u).iter().sum()
    }

    /// Width of text GDI has to shape itself (Arabic, Hebrew, Thai and the Indic scripts).
    fn shaped_width(&self, u: &[u16]) -> i32 {
        let mut size = SIZE::default();
        // SAFETY: temporary compatible DC using the live font, released before return; `u` and
        // `size` outlive the call.
        unsafe {
            let hdc = CreateCompatibleDC(None);
            let old = SelectObject(hdc, self.font.into());
            let _ = GetTextExtentPoint32W(hdc, u, &mut size);
            SelectObject(hdc, old);
            let _ = DeleteDC(hdc);
        }
        size.cx
    }

    /// Shorten `text` so it fits `avail` pixels, ending in "..." like GDI's end ellipsis.
    pub fn fit_end_ellipsis(&self, text: &str, avail: i32) -> String {
        if self.width(text) <= avail {
            return text.to_string();
        }
        let chars: Vec<char> = text.chars().collect();
        for n in (0..chars.len()).rev() {
            let candidate: String = chars[..n].iter().collect::<String>() + "...";
            if self.width(&candidate) <= avail {
                return candidate;
            }
        }
        "...".to_string()
    }

    /// Draw `text` with its top left at (x, y).
    pub fn draw(&self, hdc: HDC, x: i32, y: i32, text: &str, rgb: u32) {
        self.draw_in(hdc, x, y, text, rgb, None);
    }

    /// Draw `text` clipped to `clip` (left, top, right, bottom). ClearType spreads a glyph one
    /// sub-pixel past its cell; Explorer clips that away at the cell edge, so we must too.
    pub fn draw_clipped(
        &self,
        hdc: HDC,
        x: i32,
        y: i32,
        text: &str,
        rgb: u32,
        clip: (i32, i32, i32, i32),
    ) {
        self.draw_in(hdc, x, y, text, rgb, Some(clip));
    }

    fn draw_in(
        &self,
        hdc: HDC,
        x: i32,
        y: i32,
        text: &str,
        rgb: u32,
        clip: Option<(i32, i32, i32, i32)>,
    ) {
        let started = std::time::Instant::now();
        let u: Vec<u16> = text.encode_utf16().collect();
        if u.is_empty() {
            return;
        }
        // Complex scripts are shaped and reordered by GDI itself, which it only does without
        // per-character advances (letters would otherwise stay unjoined and stretched).
        let dx = (!needs_shaping(&u)).then(|| self.advances(&u));
        let rect = clip.map(|(left, top, right, bottom)| RECT {
            left,
            top,
            right,
            bottom,
        });
        let options = if rect.is_some() {
            ETO_CLIPPED
        } else {
            ETO_OPTIONS(0)
        };
        // SAFETY: `hdc` is live; the font is selected only for this call and then restored.
        // `rect` and `dx` outlive the call.
        unsafe {
            let old = SelectObject(hdc, self.font.into());
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, colorref(rgb));
            let _ = ExtTextOutW(
                hdc,
                x,
                y,
                options,
                rect.as_ref().map(|r| r as *const RECT),
                PCWSTR(u.as_ptr()),
                u.len() as u32,
                dx.as_ref().map(|d| d.as_ptr()),
            );
            SelectObject(hdc, old);
        }
        TEXT_US.fetch_add(
            started.elapsed().as_micros() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

/// Does the text contain a script that needs shaping (joining letters, reordering): Hebrew,
/// Arabic, Syriac, Thaana, the Indic scripts, Thai, Lao, Tibetan, Myanmar, Khmer, supplementary characters (UTF-16 pairs), and the Arabic
/// presentation forms?
pub fn needs_shaping(text: &[u16]) -> bool {
    text.iter().any(
        |&c| matches!(c, 0x0590..=0x08FF | 0x0900..=0x1DFF | 0xD800..=0xDFFF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF),
    )
}

impl Drop for TextRenderer {
    fn drop(&mut self) {
        // SAFETY: the font was created in `segoe_ui_12` and is deleted once.
        let _ = unsafe { DeleteObject(self.font.into()) };
    }
}
