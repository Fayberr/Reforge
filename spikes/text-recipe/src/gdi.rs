//! Diagnostic GDI grayscale masks, not used by the shipping renderer.
use reforge_ui::Canvas;
use windows::{Win32::Graphics::Gdi::*, core::PCWSTR};
pub fn draw(
    canvas: &mut Canvas,
    face: &str,
    px: f32,
    text: &str,
    x: f32,
    y: f32,
    rgb: u32,
) -> windows::core::Result<()> {
    let name: Vec<u16> = face.encode_utf16().chain(Some(0)).collect();
    // SAFETY: this diagnostic owns its DC and font, restores the old selection, and bounds-checks pixel writes.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let font = CreateFontW(
            -(px as i32),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            0,
            PCWSTR(name.as_ptr()),
        );
        let old = SelectObject(dc, font.into());
        let mut tm = TEXTMETRICW::default();
        GetTextMetricsW(dc, &mut tm).ok()?;
        let matrix = MAT2 {
            eM11: FIXED { value: 1, fract: 0 },
            eM22: FIXED { value: 1, fract: 0 },
            ..Default::default()
        };
        let mut pen = x.round() as i32;
        for c in text.encode_utf16() {
            let mut gm = GLYPHMETRICS::default();
            let n = GetGlyphOutlineW(dc, c as u32, GGO_GRAY4_BITMAP, &mut gm, 0, None, &matrix);
            if n == u32::MAX {
                continue;
            }
            let mut buf = vec![0u8; n as usize];
            if n != 0 {
                GetGlyphOutlineW(
                    dc,
                    c as u32,
                    GGO_GRAY4_BITMAP,
                    &mut gm,
                    n,
                    Some(buf.as_mut_ptr().cast()),
                    &matrix,
                );
            }
            if n == 0 {
                pen += gm.gmCellIncX as i32;
                continue;
            }
            let stride = gm.gmBlackBoxX.div_ceil(4) * 4;
            let (w, h) = (canvas.width, canvas.height);
            let pixels = canvas.pixels_mut();
            for yy in 0..gm.gmBlackBoxY {
                for xx in 0..gm.gmBlackBoxX {
                    let a = buf[(yy * stride + xx) as usize] as u32 * 255 / 16;
                    let dx = pen + gm.gmptGlyphOrigin.x + xx as i32;
                    let dy = y.round() as i32 + tm.tmAscent - gm.gmptGlyphOrigin.y + yy as i32;
                    if dx >= 0 && dx < w && dy >= 0 && dy < h {
                        let p = &mut pixels[(dy * w + dx) as usize];
                        let mut out = 0;
                        for shift in [0, 8, 16] {
                            out |= ((((rgb >> shift) & 255) * a
                                + ((*p >> shift) & 255) * (255 - a)
                                + 127)
                                / 255)
                                << shift;
                        }
                        *p = out;
                    }
                }
            }
            pen += gm.gmCellIncX as i32;
        }
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(dc);
    }
    Ok(())
}
