//! Diagnostic WARP/hardware composition pipelines. Never used on the product paint path.
use super::*;
use windows::Win32::Graphics::{Direct3D::*, Direct3D11::*, Dxgi::*};

pub(super) fn draw(
    font: &ModernText,
    canvas: &mut Canvas,
    text: &str,
    bg: u32,
    fg: u32,
    opacity: u8,
    hardware: bool,
) -> Result<()> {
    // SAFETY: all graphics resources are owned locally and dimensions match the live canvas.
    // The adapter choice is diagnostic only. No windows, registry or shell state are touched.
    unsafe {
        let mut dev = None;
        let mut context = None;
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            if hardware {
                D3D_DRIVER_TYPE_HARDWARE
            } else {
                D3D_DRIVER_TYPE_WARP
            },
            windows::Win32::Foundation::HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut context),
        )?;
        let dev = dev.expect("D3D device");
        let context = context.expect("D3D context");
        let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dxgi: IDXGIDevice = dev.cast()?;
        let dc = factory
            .CreateDevice(&dxgi)?
            .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        let mut desc = D3D11_TEXTURE2D_DESC {
            Width: canvas.width as u32,
            Height: canvas.height as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        let mut tex = None;
        dev.CreateTexture2D(&desc, None, Some(&mut tex))?;
        let tex = tex.expect("target");
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        dev.CreateTexture2D(&desc, None, Some(&mut staging))?;
        let staging = staging.expect("staging");
        let surface: IDXGISurface = tex.cast()?;
        let bitmap = dc.CreateBitmapFromDxgiSurface(
            &surface,
            Some(&D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.,
                dpiY: 96.,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: ManuallyDrop::new(None),
            }),
        )?;
        dc.SetTarget(&bitmap);
        dc.SetDpi(96., 96.);
        dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let color = |rgb: u32, a: f32| D2D1_COLOR_F {
            r: ((rgb >> 16) & 255) as f32 / 255.,
            g: ((rgb >> 8) & 255) as f32 / 255.,
            b: (rgb & 255) as f32 / 255.,
            a,
        };
        let brush = dc.CreateSolidColorBrush(&color(fg, opacity as f32 / 255.), None)?;
        let params = font.factory.CreateRenderingParams()?;
        let params = font.factory.CreateCustomRenderingParams(
            font.options.render_gamma.unwrap_or(params.GetGamma()),
            params.GetEnhancedContrast(),
            font.options.grayscale_contrast.unwrap_or(
                params
                    .cast::<IDWriteRenderingParams1>()?
                    .GetGrayscaleEnhancedContrast(),
            ),
            params.GetClearTypeLevel(),
            DWRITE_PIXEL_GEOMETRY_FLAT,
            font.options.rendering,
            font.options.grid_fit,
        )?;
        dc.SetTextRenderingParams(&params);
        let cache = font.cached(text)?;
        dc.BeginDraw();
        dc.Clear(Some(&color(bg, 1.)));
        for r in &cache[text].runs {
            let run = OwnedRun(DWRITE_GLYPH_RUN {
                fontFace: ManuallyDrop::new(Some(r.face.clone())),
                fontEmSize: r.size,
                glyphCount: r.glyphs.len() as u32,
                glyphIndices: r.glyphs.as_ptr(),
                glyphAdvances: r.advances.as_ptr(),
                glyphOffsets: r.offsets.as_ptr(),
                isSideways: r.sideways,
                bidiLevel: r.bidi,
            });
            dc.DrawGlyphRun(
                windows_numerics::Vector2 {
                    x: 8. + r.x,
                    y: 6. + r.y,
                },
                &run.0,
                None,
                &brush,
                font.options.measuring,
            );
        }
        dc.EndDraw(None, None)?;
        context.CopyResource(&staging, &tex);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        for y in 0..canvas.height as usize {
            let src = std::slice::from_raw_parts(
                mapped
                    .pData
                    .cast::<u8>()
                    .add(y * mapped.RowPitch as usize)
                    .cast::<u32>(),
                canvas.width as usize,
            );
            let width = canvas.width as usize;
            canvas.pixels_mut()[y * width..(y + 1) * width].copy_from_slice(src);
        }
        context.Unmap(&staging, 0);
    }
    Ok(())
}
