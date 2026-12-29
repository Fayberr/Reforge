//! Software DirectWrite text, with cached shaped runs and grayscale coverage masks.
//!
//! Coordinates are the top left of the DirectWrite layout box in pixels at 96 DPI.
//! This path does not create a graphics device. See `docs/experiments/text.md` for parity limits.

use crate::{Canvas, TextSurface};
#[path = "modern_fonts.rs"]
mod fonts;
#[path = "modern_warp.rs"]
mod warp;
use std::{cell::RefCell, collections::HashMap, ffi::c_void, mem::ManuallyDrop};
use windows::{
    Win32::{
        Foundation::{POINT, RECT},
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::*,
            Gdi::{BITMAP, GdiFlush, GetCurrentObject, GetObjectW, GetViewportOrgEx, OBJ_BITMAP},
            Imaging::*,
        },
        System::Com::*,
    },
    core::{BOOL, IUnknown, Interface, PCWSTR, Ref, Result, implement, w},
};

/// Experimental rasterization controls, also used by the repeatable parity spike.
#[derive(Clone, Copy, Debug)]
#[doc(hidden)]
pub struct ModernTextOptions {
    pub weight: i32,
    pub optical_size: Option<f32>,
    pub grid_fit: DWRITE_GRID_FIT_MODE,
    pub rendering: DWRITE_RENDERING_MODE1,
    pub antialias: DWRITE_TEXT_ANTIALIAS_MODE,
    /// Exponent applied to coverage, independent of glyph rasterization.
    pub coverage_power: f32,
    /// Glyph coverage contrast, independent of the text color.
    pub contrast: f32,
    pub native_alpha: bool,
    pub d2d_alpha: bool,
    pub a8_alpha: bool,
    pub advance_quantum: f32,
    pub measuring: DWRITE_MEASURING_MODE,
    pub layout_mode: u8,
    pub render_gamma: Option<f32>,
    pub grayscale_contrast: Option<f32>,
    /// ClearType enhanced contrast and level for `draw_direct` (system defaults when `None`).
    pub enhanced_contrast: Option<f32>,
    pub cleartype_level: Option<f32>,
}

impl Default for ModernTextOptions {
    fn default() -> Self {
        Self {
            weight: 400,
            optical_size: None,
            grid_fit: DWRITE_GRID_FIT_MODE_DEFAULT,
            rendering: DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC,
            antialias: DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE,
            coverage_power: 1.0,
            contrast: 0.0,
            native_alpha: false,
            d2d_alpha: false,
            a8_alpha: false,
            advance_quantum: 0.,
            measuring: DWRITE_MEASURING_MODE_NATURAL,
            layout_mode: 0,
            render_gamma: None,
            grayscale_contrast: None,
            enhanced_contrast: None,
            cleartype_level: None,
        }
    }
}

struct OwnedRun(DWRITE_GLYPH_RUN);
impl Drop for OwnedRun {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns the one cloned font interface in its ABI structure.
        unsafe {
            ManuallyDrop::drop(&mut self.0.fontFace);
        }
    }
}
struct ComScope(bool);
impl Drop for ComScope {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances exactly the successful initialization on this thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}
struct Software {
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
}

#[path = "modern_software.rs"]
mod shared_software;

impl Software {
    fn new() -> Result<Self> {
        Self::new_mode(false)
    }
    fn new_mode(opaque: bool) -> Result<Self> {
        // SAFETY: creates owned software-only interfaces, without a graphics card device.
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)?;
            let rt = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: if opaque {
                        D2D1_ALPHA_MODE_IGNORE
                    } else {
                        D2D1_ALPHA_MODE_PREMULTIPLIED
                    },
                },
                dpiX: 96.,
                dpiY: 96.,
                usage: D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            })?;
            let brush = rt.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.,
                    g: 1.,
                    b: 1.,
                    a: 1.,
                },
                None,
            )?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            Ok(Self { rt, brush })
        }
    }
}

struct Run {
    face: IDWriteFontFace,
    size: f32,
    glyphs: Vec<u16>,
    advances: Vec<f32>,
    offsets: Vec<DWRITE_GLYPH_OFFSET>,
    x: f32,
    y: f32,
    sideways: BOOL,
    bidi: u32,
}

/// System rasterizer coverage, optionally alpha-corrected by a software backend.
pub struct CoverageMask {
    pub bounds: RECT,
    pub alpha: Vec<u8>,
}

struct Layout {
    width: f32,
    runs: Vec<Run>,
    masks: HashMap<(u32, u32), Vec<CoverageMask>>,
}

#[implement(IDWriteTextRenderer)]
struct Capture {
    runs: std::sync::Mutex<Vec<Run>>,
}

#[allow(non_snake_case)]
impl IDWritePixelSnapping_Impl for Capture_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const c_void) -> Result<BOOL> {
        Ok(true.into())
    }
    fn GetPixelsPerDip(&self, _: *const c_void) -> Result<f32> {
        Ok(1.0)
    }
    fn GetCurrentTransform(&self, _: *const c_void, transform: *mut DWRITE_MATRIX) -> Result<()> {
        // SAFETY: DirectWrite supplies a writable matrix for the duration of this callback.
        unsafe {
            *transform = DWRITE_MATRIX {
                m11: 1.0,
                m22: 1.0,
                ..Default::default()
            };
        }
        Ok(())
    }
}

#[allow(non_snake_case)]
impl IDWriteTextRenderer_Impl for Capture_Impl {
    fn DrawGlyphRun(
        &self,
        _: *const c_void,
        x: f32,
        y: f32,
        _: DWRITE_MEASURING_MODE,
        run: *const DWRITE_GLYPH_RUN,
        _: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        // SAFETY: DirectWrite owns these arrays during the callback; copy them before returning.
        unsafe {
            let run = &*run;
            let n = run.glyphCount as usize;
            if n == 0 {
                return Ok(());
            }
            let face = run
                .fontFace
                .as_ref()
                .expect("DirectWrite glyph run font")
                .clone();
            let advances = if run.glyphAdvances.is_null() {
                let mut metrics = DWRITE_FONT_METRICS::default();
                face.GetMetrics(&mut metrics);
                let mut glyph_metrics = vec![DWRITE_GLYPH_METRICS::default(); n];
                face.GetDesignGlyphMetrics(
                    run.glyphIndices,
                    run.glyphCount,
                    glyph_metrics.as_mut_ptr(),
                    run.isSideways.as_bool(),
                )?;
                glyph_metrics.iter().map(|m|if run.isSideways.as_bool() {m.advanceHeight}else{m.advanceWidth} as f32 * run.fontEmSize/metrics.designUnitsPerEm as f32).collect()
            } else {
                std::slice::from_raw_parts(run.glyphAdvances, n).to_vec()
            };
            self.runs.lock().expect("capture lock").push(Run {
                face,
                size: run.fontEmSize,
                glyphs: std::slice::from_raw_parts(run.glyphIndices, n).to_vec(),
                advances,
                offsets: if run.glyphOffsets.is_null() {
                    vec![DWRITE_GLYPH_OFFSET::default(); n]
                } else {
                    std::slice::from_raw_parts(run.glyphOffsets, n).to_vec()
                },
                x,
                y,
                sideways: run.isSideways,
                bidi: run.bidiLevel,
            });
        }
        Ok(())
    }
    fn DrawUnderline(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_UNDERLINE,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
    fn DrawStrikethrough(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_STRIKETHROUGH,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
    fn DrawInlineObject(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: Ref<IDWriteInlineObject>,
        _: BOOL,
        _: BOOL,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
}

/// Thread-local, reusable text renderer. Repeated labels and fractional origins reuse masks.
/// The cache holds at most 256 labels and 256 fractional positions per label.
pub struct ModernText {
    factory: IDWriteFactory3,
    format: IDWriteTextFormat,
    options: ModernTextOptions,
    cache: RefCell<HashMap<String, Layout>>,
    lut: [u8; 256],
    direct: RefCell<Option<Software>>,
}

impl ModernText {
    /// Diagnostic WARP/hardware composition, not used by the product renderer.
    #[doc(hidden)]
    pub fn probe_warp(
        &self,
        canvas: &mut Canvas,
        text: &str,
        bg: u32,
        fg: u32,
        opacity: u8,
        hardware: bool,
    ) -> Result<()> {
        warp::draw(self, canvas, text, bg, fg, opacity, hardware)
    }

    pub fn new(face: &str, px: f32) -> Result<Self> {
        Self::with_options(
            face,
            px,
            ModernTextOptions {
                optical_size: if face.starts_with("Segoe UI Variable") {
                    Some(px * 0.75)
                } else {
                    None
                },
                d2d_alpha: true,
                ..Default::default()
            },
        )
    }

    /// Select a Windows font weight, for example 600 for the selected tab title.
    pub fn with_weight(face: &str, px: f32, weight: i32) -> Result<Self> {
        Self::with_options(
            face,
            px,
            ModernTextOptions {
                weight,
                optical_size: if face.starts_with("Segoe UI Variable") {
                    Some(px * 0.75)
                } else {
                    None
                },
                d2d_alpha: true,
                ..Default::default()
            },
        )
    }

    pub fn with_options(face: &str, px: f32, options: ModernTextOptions) -> Result<Self> {
        if face.contains('\0')
            || !px.is_finite()
            || !(0.0..=4096.0).contains(&px)
            || px == 0.
            || !options.coverage_power.is_finite()
            || options.coverage_power <= 0.
            || !options.contrast.is_finite()
            || options.contrast < 0.
            || options
                .render_gamma
                .is_some_and(|v| !v.is_finite() || v <= 0. || v > 256.)
            || options
                .grayscale_contrast
                .is_some_and(|v| !v.is_finite() || v < 0.)
            || options
                .optical_size
                .is_some_and(|v| !v.is_finite() || v <= 0.)
        {
            return Err(windows::core::Error::from_hresult(
                windows::Win32::Foundation::E_INVALIDARG,
            ));
        }
        let name: Vec<u16> = face.encode_utf16().chain(Some(0)).collect();
        // SAFETY: font names are terminated, COM outputs are owned by the returned interfaces.
        unsafe {
            let base = fonts::factory()?;
            let format = if let Some(opsz) = options.optical_size {
                let factory6: IDWriteFactory6 = base.cast()?;
                let collection = fonts::collection()?;
                let name: Vec<u16> = face
                    .trim_end_matches(" Small")
                    .trim_end_matches(" Text")
                    .trim_end_matches(" Display")
                    .encode_utf16()
                    .chain(Some(0))
                    .collect();
                let format3 = factory6.CreateTextFormat(
                    PCWSTR(name.as_ptr()),
                    &collection,
                    &[
                        DWRITE_FONT_AXIS_VALUE {
                            axisTag: DWRITE_FONT_AXIS_TAG_OPTICAL_SIZE,
                            value: opsz,
                        },
                        DWRITE_FONT_AXIS_VALUE {
                            axisTag: DWRITE_FONT_AXIS_TAG_WEIGHT,
                            value: options.weight as f32,
                        },
                    ],
                    px,
                    w!(""),
                )?;
                format3.SetAutomaticFontAxes(DWRITE_AUTOMATIC_FONT_AXES_NONE)?;
                format3.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                format3.cast()?
            } else {
                let format = base.CreateTextFormat(
                    PCWSTR(name.as_ptr()),
                    None::<&IDWriteFontCollection>,
                    DWRITE_FONT_WEIGHT(options.weight),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    px,
                    w!(""),
                )?;
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                format
            };
            let mut lut = [0; 256];
            for (i, out) in lut.iter_mut().enumerate() {
                let a = i as f32 / 255.0;
                let a = ((a * (1.0 + options.contrast)) / (1.0 + a * options.contrast))
                    .powf(options.coverage_power);
                *out = (a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
            Ok(Self {
                factory: base.cast()?,
                format,
                options,
                cache: RefCell::new(HashMap::new()),
                lut,
                direct: RefCell::new(None),
            })
        }
    }

    fn layout(&self, text: &str) -> Result<Layout> {
        let text: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: layout owns its text; capture copies all callback-owned glyph data.
        unsafe {
            let layout = if self.options.layout_mode == 0 {
                self.factory
                    .CreateTextLayout(&text, &self.format, 1_000_000.0, 4096.0)?
            } else {
                self.factory.CreateGdiCompatibleTextLayout(
                    &text,
                    &self.format,
                    1_000_000.,
                    4096.,
                    1.,
                    None,
                    self.options.layout_mode == 2,
                )?
            };
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            let capture: IDWriteTextRenderer = Capture {
                runs: std::sync::Mutex::new(Vec::new()),
            }
            .into();
            layout.Draw(None, &capture, 0.0, 0.0)?;
            let capture = capture.cast_object::<Capture>()?;
            let mut runs = std::mem::take(&mut *capture.runs.lock().expect("capture lock"));
            if self.options.advance_quantum > 0. {
                for r in &mut runs {
                    for a in &mut r.advances {
                        *a = (*a / self.options.advance_quantum).round()
                            * self.options.advance_quantum;
                    }
                }
            }
            Ok(Layout {
                width: metrics.widthIncludingTrailingWhitespace,
                runs,
                masks: HashMap::new(),
            })
        }
    }

    fn cached(&self, text: &str) -> Result<std::cell::RefMut<'_, HashMap<String, Layout>>> {
        let mut cache = self.cache.borrow_mut();
        if !cache.contains_key(text) {
            if cache.len() >= 256 {
                cache.clear();
            }
            cache.insert(text.to_owned(), self.layout(text)?);
        }
        Ok(cache)
    }

    pub fn width(&self, text: &str) -> Result<f32> {
        Ok(self.cached(text)?[text].width)
    }

    pub fn font_axes(&self, text: &str) -> Result<Vec<Vec<(u32, f32)>>> {
        let cache = self.cached(text)?;
        let mut result = Vec::new();
        for r in &cache[text].runs {
            // SAFETY: DirectWrite owns the face, and the axis buffer matches its reported size.
            unsafe {
                let face: IDWriteFontFace5 = r.face.cast()?;
                let mut axes =
                    vec![DWRITE_FONT_AXIS_VALUE::default(); face.GetFontAxisValueCount() as usize];
                face.GetFontAxisValues(&mut axes)?;
                result.push(axes.iter().map(|a| (a.axisTag.0, a.value)).collect());
            }
        }
        Ok(result)
    }

    fn masks(&self, runs: &[Run], x: f32, y: f32) -> Result<Vec<CoverageMask>> {
        let mut masks = Vec::with_capacity(runs.len());
        for r in runs {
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
            // SAFETY: all run arrays remain live through analysis; texture storage matches its bounds.
            let mask = unsafe {
                let analysis = self.factory.CreateGlyphRunAnalysis(
                    &run.0,
                    None,
                    if self.options.rendering == DWRITE_RENDERING_MODE1_OUTLINE {
                        DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC
                    } else {
                        self.options.rendering
                    },
                    self.options.measuring,
                    self.options.grid_fit,
                    self.options.antialias,
                    r.x + x,
                    r.y + y,
                )?;
                if self.options.a8_alpha {
                    let _com = ComScope(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
                    let wic: IWICImagingFactory =
                        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
                    let bitmap = wic.CreateBitmap(
                        1024,
                        128,
                        &GUID_WICPixelFormat8bppAlpha,
                        WICBitmapCacheOnLoad,
                    )?;
                    let factory: ID2D1Factory =
                        D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
                    let rt = factory.CreateWicBitmapRenderTarget(
                        &bitmap,
                        &D2D1_RENDER_TARGET_PROPERTIES {
                            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                            pixelFormat: D2D1_PIXEL_FORMAT {
                                format: DXGI_FORMAT_A8_UNORM,
                                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                            },
                            dpiX: 96.,
                            dpiY: 96.,
                            usage: D2D1_RENDER_TARGET_USAGE_NONE,
                            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
                        },
                    )?;
                    let brush = rt.CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: 1.,
                            g: 1.,
                            b: 1.,
                            a: 1.,
                        },
                        None,
                    )?;
                    rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                    rt.BeginDraw();
                    rt.Clear(Some(&D2D1_COLOR_F::default()));
                    rt.DrawGlyphRun(
                        windows_numerics::Vector2 {
                            x: r.x + x + 8.,
                            y: r.y + y + 8.,
                        },
                        &run.0,
                        &brush,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                    rt.EndDraw(None, None)?;
                    let mut alpha = vec![0; 1024 * 128];
                    bitmap.CopyPixels(std::ptr::null(), 1024, &mut alpha)?;

                    masks.push(CoverageMask {
                        bounds: RECT {
                            left: -8,
                            top: -8,
                            right: 1016,
                            bottom: 120,
                        },
                        alpha,
                    });
                    continue;
                }
                if self.options.d2d_alpha {
                    let mut bounds = analysis.GetAlphaTextureBounds(DWRITE_TEXTURE_ALIASED_1x1)?;
                    if bounds.left == bounds.right || bounds.top == bounds.bottom {
                        continue;
                    }
                    bounds.left -= 2;
                    bounds.top -= 2;
                    bounds.right += 2;
                    bounds.bottom += 2;
                    let (width, height) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
                    if width > 16384 || height > 8192 {
                        return Err(windows::core::Error::from_hresult(
                            windows::Win32::Foundation::E_INVALIDARG,
                        ));
                    }
                    let mut software = shared_software::acquire()?;
                    let sw = &mut software.as_mut().expect("software renderer").0;
                    let mut canvas = Canvas::new(width, height)?;
                    canvas.clear(0);
                    sw.rt.BindDC(
                        canvas.hdc(),
                        &RECT {
                            left: 0,
                            top: 0,
                            right: width,
                            bottom: height,
                        },
                    )?;
                    let params = self.factory.CreateRenderingParams()?;
                    let params3 = self.factory.CreateCustomRenderingParams(
                        self.options.render_gamma.unwrap_or(params.GetGamma()),
                        params.GetEnhancedContrast(),
                        self.options.grayscale_contrast.unwrap_or(
                            params
                                .cast::<IDWriteRenderingParams1>()?
                                .GetGrayscaleEnhancedContrast(),
                        ),
                        params.GetClearTypeLevel(),
                        DWRITE_PIXEL_GEOMETRY_FLAT,
                        self.options.rendering,
                        self.options.grid_fit,
                    )?;
                    sw.rt.SetTextRenderingParams(&params3);
                    sw.rt.BeginDraw();
                    sw.rt.Clear(Some(&D2D1_COLOR_F::default()));
                    sw.rt.DrawGlyphRun(
                        windows_numerics::Vector2 {
                            x: r.x + x - bounds.left as f32,
                            y: r.y + y - bounds.top as f32,
                        },
                        &run.0,
                        &sw.brush,
                        self.options.measuring,
                    );
                    sw.rt.EndDraw(None, None)?;
                    masks.push(CoverageMask {
                        bounds,
                        alpha: canvas.pixels().iter().map(|p| (*p >> 24) as u8).collect(),
                    });
                    continue;
                }
                if self.options.native_alpha {
                    let target: IDWriteBitmapRenderTarget1 = self
                        .factory
                        .GetGdiInterop()?
                        .CreateBitmapRenderTarget(None, 1024, 128)?
                        .cast()?;
                    target.SetPixelsPerDip(1.0)?;
                    target.SetTextAntialiasMode(DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE)?;
                    let dc = target.GetMemoryDC();
                    let bitmap = GetCurrentObject(dc, OBJ_BITMAP);
                    let mut info = BITMAP::default();
                    if GetObjectW(
                        bitmap,
                        std::mem::size_of::<BITMAP>() as i32,
                        Some((&mut info as *mut BITMAP).cast()),
                    ) == 0
                        || info.bmBits.is_null()
                    {
                        return Err(windows::core::Error::from_hresult(
                            windows::Win32::Foundation::E_FAIL,
                        ));
                    }
                    let count = (info.bmWidth * info.bmHeight) as usize;
                    std::ptr::write_bytes(info.bmBits.cast::<u32>(), 0, count);
                    let params = self.factory.CreateRenderingParams()?;
                    target.DrawGlyphRun(
                        r.x + x + 8.,
                        r.y + y + 8.,
                        DWRITE_MEASURING_MODE_NATURAL,
                        &run.0,
                        &params,
                        windows::Win32::Foundation::COLORREF(0xffffff),
                        None,
                    )?;
                    let _ = GdiFlush();

                    masks.push(CoverageMask {
                        bounds: RECT {
                            left: -8,
                            top: -8,
                            right: 1016,
                            bottom: 120,
                        },
                        alpha: std::slice::from_raw_parts(info.bmBits.cast::<u32>(), count)
                            .iter()
                            .map(|p| (*p >> 24) as u8)
                            .collect(),
                    });
                    continue;
                }

                let texture = if self.options.antialias == DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE {
                    DWRITE_TEXTURE_ALIASED_1x1
                } else {
                    DWRITE_TEXTURE_CLEARTYPE_3x1
                };
                let bounds = analysis.GetAlphaTextureBounds(texture)?;
                let n = ((bounds.right - bounds.left) * (bounds.bottom - bounds.top)) as usize;
                let mut alpha = vec![
                    0;
                    n * if texture == DWRITE_TEXTURE_CLEARTYPE_3x1 {
                        3
                    } else {
                        1
                    }
                ];
                if n != 0 {
                    analysis.CreateAlphaTexture(texture, &bounds, &mut alpha)?;
                }
                if texture == DWRITE_TEXTURE_CLEARTYPE_3x1 {
                    alpha = alpha
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .map(|p| ((p[0] as u16 + p[1] as u16 + p[2] as u16 + 1) / 3) as u8)
                        .collect();
                }
                CoverageMask { bounds, alpha }
            };
            masks.push(mask);
        }
        Ok(masks)
    }

    /// Run an observer against uncorrected glyph coverage, for measurement without copying masks.
    pub fn coverage<T>(
        &self,
        text: &str,
        fx: f32,
        fy: f32,
        observe: impl FnOnce(&[CoverageMask]) -> T,
    ) -> Result<T> {
        if !fx.is_finite() || !fy.is_finite() {
            return Err(windows::core::Error::from_hresult(
                windows::Win32::Foundation::E_INVALIDARG,
            ));
        }
        let mut cache = self.cached(text)?;
        let layout = cache.get_mut(text).expect("cached layout");
        let phase = (fx.to_bits(), fy.to_bits());
        if !layout.masks.contains_key(&phase) {
            if layout.masks.len() >= 256 {
                layout.masks.clear();
            }
            layout
                .masks
                .insert(phase, self.masks(&layout.runs, fx, fy)?);
        }
        Ok(observe(&layout.masks[&phase]))
    }

    /// Measurement alternative that blends directly in software Direct2D at full precision.
    #[doc(hidden)]
    pub fn draw_direct(
        &self,
        canvas: &mut Canvas,
        x: f32,
        y: f32,
        text: &str,
        rgb: u32,
    ) -> Result<()> {
        if !x.is_finite() || !y.is_finite() || x.abs() > 1_000_000. || y.abs() > 1_000_000. {
            return Ok(());
        }
        let cache = self.cached(text)?;
        let layout = &cache[text];
        let rc = RECT {
            left: (x.floor() as i32 - 4).max(0),
            top: (y.floor() as i32 - 4).max(0),
            right: (x.ceil() as i32 + layout.width.ceil() as i32 + 8).min(canvas.width),
            bottom: (y.ceil() as i32 + 128).min(canvas.height),
        };
        if rc.left >= rc.right || rc.top >= rc.bottom {
            return Ok(());
        }
        let mut direct = self.direct.borrow_mut();
        if direct.is_none() {
            *direct = Some(Software::new_mode(true)?);
        }
        let sw = direct.as_mut().expect("direct renderer");
        // SAFETY: binds a live canvas DC within its bitmap and uses owned DirectWrite run arrays.
        unsafe {
            let _ = GdiFlush();
            // ClearType needs the opaque target this renderer binds, so it is exact only for text
            // drawn onto a solid background.
            sw.rt.SetTextAntialiasMode(
                if self.options.antialias == DWRITE_TEXT_ANTIALIAS_MODE_CLEARTYPE {
                    D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE
                } else {
                    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE
                },
            );
            sw.rt.BindDC(canvas.hdc(), &rc)?;
            if self.options.render_gamma.is_some()
                || self.options.enhanced_contrast.is_some()
                || self.options.cleartype_level.is_some()
            {
                let params = self.factory.CreateRenderingParams()?;
                let custom = self.factory.CreateCustomRenderingParams(
                    self.options.render_gamma.unwrap_or(params.GetGamma()),
                    self.options
                        .enhanced_contrast
                        .unwrap_or(params.GetEnhancedContrast()),
                    self.options.grayscale_contrast.unwrap_or(
                        params
                            .cast::<IDWriteRenderingParams1>()?
                            .GetGrayscaleEnhancedContrast(),
                    ),
                    self.options
                        .cleartype_level
                        .unwrap_or(params.GetClearTypeLevel()),
                    DWRITE_PIXEL_GEOMETRY_RGB,
                    self.options.rendering,
                    self.options.grid_fit,
                )?;
                sw.rt.SetTextRenderingParams(&custom);
            }
            sw.brush.SetColor(&D2D1_COLOR_F {
                r: ((rgb >> 16) & 255) as f32 / 255.,
                g: ((rgb >> 8) & 255) as f32 / 255.,
                b: (rgb & 255) as f32 / 255.,
                a: 1.,
            });
            sw.rt.BeginDraw();
            for r in &layout.runs {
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
                sw.rt.DrawGlyphRun(
                    windows_numerics::Vector2 {
                        x: x + r.x - rc.left as f32,
                        y: y + r.y - rc.top as f32,
                    },
                    &run.0,
                    &sw.brush,
                    self.options.measuring,
                );
            }
            sw.rt.EndDraw(None, None)?;
        }
        Ok(())
    }

    /// Paint glyph coverage onto the canvas, honoring its origin and clipping at every edge.
    /// Warm calls allocate nothing. Text colors are opaque 0x00RRGGBB.
    pub fn draw(&self, canvas: &mut Canvas, x: f32, y: f32, text: &str, rgb: u32) -> Result<()> {
        self.draw_impl(canvas, (x, y), text, rgb, 255, None, None)
    }

    /// Like `draw`, but only pixels inside `clip` (left, top, right, bottom in canvas
    /// coordinates) are touched.
    pub fn draw_clipped(
        &self,
        canvas: &mut Canvas,
        position: (f32, f32),
        text: &str,
        rgb: u32,
        clip: (i32, i32, i32, i32),
    ) -> Result<()> {
        self.draw_impl(canvas, position, text, rgb, 255, None, Some(clip))
    }

    /// Composite a premultiplied text color, for example white at 197/255 opacity in a search field.
    pub fn draw_with_opacity(
        &self,
        canvas: &mut Canvas,
        position: (f32, f32),
        text: &str,
        rgb: u32,
        opacity: u8,
    ) -> Result<()> {
        self.draw_impl(canvas, position, text, rgb, opacity, None, None)
    }

    /// Draw into a translucent intermediate surface before its final backdrop composition.
    /// The caller supplies material colors, not label-specific corrections. Pixels outside that
    /// material use ordinary source-over. See docs/experiments/text2.md for the measured fit.
    pub fn draw_on_surface(
        &self,
        canvas: &mut Canvas,
        position: (f32, f32),
        text: &str,
        rgb: u32,
        opacity: u8,
        surface: TextSurface,
    ) -> Result<()> {
        self.draw_impl(canvas, position, text, rgb, opacity, Some(surface), None)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_impl(
        &self,
        canvas: &mut Canvas,
        position: (f32, f32),
        text: &str,
        rgb: u32,
        opacity: u8,
        surface: Option<TextSurface>,
        clip: Option<(i32, i32, i32, i32)>,
    ) -> Result<()> {
        let (x, y) = position;
        if !x.is_finite() || !y.is_finite() {
            return Ok(());
        }
        let mut origin = POINT::default();
        // SAFETY: the live canvas DC has a writable origin output; flush before direct DIB access.
        unsafe {
            let _ = GetViewportOrgEx(canvas.hdc(), &mut origin);
            let _ = GdiFlush();
        }
        let (ix, iy) = (
            x.floor() as f64 + origin.x as f64,
            y.floor() as f64 + origin.y as f64,
        );
        if ix.abs() > i32::MAX as f64 / 4. || iy.abs() > i32::MAX as f64 / 4. {
            return Ok(());
        }
        let (ix, iy) = (ix as i32, iy as i32);
        let (w, h) = (canvas.width, canvas.height);
        // The clip rectangle is in canvas coordinates: move it by the viewport origin too.
        let (cl, ct, cr, cb) = clip.map_or((0, 0, w, h), |c| {
            (
                (c.0 + origin.x).max(0),
                (c.1 + origin.y).max(0),
                (c.2 + origin.x).min(w),
                (c.3 + origin.y).min(h),
            )
        });
        let surface = surface.map(|s| (s, s.background()));
        self.coverage(text, x - x.floor(), y - y.floor(), |masks| {
            let pixels = canvas.pixels_mut();
            for mask in masks {
                let b = mask.bounds;
                let stride = (b.right - b.left) as usize;
                for yy in b.top.max(ct - iy)..b.bottom.min(cb - iy) {
                    for xx in b.left.max(cl - ix)..b.right.min(cr - ix) {
                        let a = self.lut[mask.alpha
                            [(yy - b.top) as usize * stride + (xx - b.left) as usize]
                            as usize] as u32;
                        if a == 0 {
                            continue;
                        }
                        let p = &mut pixels[((yy + iy) * w + xx + ix) as usize];
                        if let Some((surface, _)) = surface.filter(|(_, bg)| *p & 0xffffff == *bg) {
                            *p = surface.blend(a as u8, rgb, opacity);
                            continue;
                        }
                        let mut out = 0;
                        for shift in [0, 8, 16] {
                            let bg = (*p >> shift) & 255;
                            let fg = (rgb >> shift) & 255;
                            let value = if opacity == 255 {
                                (fg * a + bg * (255 - a) + 127) / 255
                            } else {
                                let alpha = (a * opacity as u32 + 127) / 255;
                                ((fg * alpha + 127) / 255 + (bg * (255 - alpha) + 127) / 255)
                                    .min(255)
                            };
                            out |= value << shift;
                        }
                        *p = out;
                    }
                }
            }
        })
    }
}

#[path = "modern_lifetime.rs"]
pub mod lifetime;
