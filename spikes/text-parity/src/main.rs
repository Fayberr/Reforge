//! Experiment: can DirectWrite reproduce the reference Explorer text pixel for pixel?
//!
//! Usage: `text-parity <reference.png> [out-dir]` (Windows only).
//!
//! It renders the file and folder names found in `references/explorer/dark-de-1919x1079.png`
//! onto the same background, under many font, size, measuring and rendering settings, and counts
//! the pixels that differ from the reference. Zero differing pixels means the toolkit can match
//! Windows text exactly, which is a gate in docs/ARCHITECTURE.md.
//!
//! This is a throw-away spike, so it relaxes the workspace's unsafe rules. Real code must not.
#![allow(clippy::undocumented_unsafe_blocks, unsafe_op_in_unsafe_fn)]

#[cfg(not(windows))]
fn main() {
    eprintln!("text-parity runs on Windows only");
}

#[cfg(windows)]
fn main() {
    if let Err(e) = win::run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

/// One piece of text found in the reference, with the rectangle it sits in.
#[allow(dead_code)]
struct Sample {
    text: &'static str,
    group: &'static str,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

#[allow(dead_code)]
fn samples() -> Vec<Sample> {
    // Row k has its text centered at y = 180 + 28 k in the reference (measured: 28 px pitch).
    let names = [
        ".git",
        "Backups",
        "Learning",
        "Logs-and-Snippets",
        "Playground",
        "",
        "Reverse enginerring",
        "Rust",
        "swr-pc-mouse",
        "swr-pr275",
        "swr-wt",
        "tidy-verify",
        "Tools",
        "Vortex Framework",
        "NOTES.md",
        "np-build-log.txt",
        "ug-crash.ps1",
        "ug-game.ps1",
        "ug-l4.ps1",
        "ug-l5.ps1",
        "ug-log.ps1",
        "ug-log2.ps1",
        "ug-log3.ps1",
    ];
    let dates = [
        "10.12.2026 12:12",
        "15.11.2026 22:41",
        "19.10.2026 18:53",
        "27.04.2026 15:17",
        "19.10.2026 18:53",
        "",
        "19.10.2026 18:53",
        "30.11.2026 13:35",
        "19.11.2026 22:25",
        "19.11.2026 22:25",
        "23.11.2026 03:05",
        "21.11.2026 17:42",
        "08.10.2026 23:58",
        "19.10.2026 18:53",
        "27.04.2026 22:52",
        "09.10.2026 11:39",
        "11.12.2026 19:02",
        "11.12.2026 18:56",
        "11.12.2026 19:02",
        "11.12.2026 19:02",
        "11.12.2026 19:01",
        "11.12.2026 19:01",
        "11.12.2026 19:02",
    ];
    let types = [
        "Dateiordner",
        "Dateiordner",
        "Dateiordner",
        "Dateiordner",
        "Dateiordner",
        "",
        "Dateiordner",
        "Dateiordner",
        "Dateiordner",
        "Dateiordner",
        "Dateiordner",
        "Dateiordner",
        "Dateiordner",
        "Dateiordner",
        "",
        "Textdokument",
        "PS1-Datei",
        "PS1-Datei",
        "PS1-Datei",
        "PS1-Datei",
        "PS1-Datei",
        "PS1-Datei",
        "PS1-Datei",
    ];
    let mut v = Vec::new();
    for k in 0..names.len() {
        let y = 166 + 28 * k as u32;
        if !names[k].is_empty() {
            v.push(Sample {
                text: names[k],
                group: "name",
                x: 311,
                y,
                w: 130,
                h: 28,
            });
        }
        if !dates[k].is_empty() {
            v.push(Sample {
                text: dates[k],
                group: "date",
                x: 551,
                y,
                w: 100,
                h: 28,
            });
        }
        if !types[k].is_empty() {
            v.push(Sample {
                text: types[k],
                group: "type",
                x: 695,
                y,
                w: 100,
                h: 28,
            });
        }
    }
    v
}

#[cfg(windows)]
mod win {
    use super::{Sample, samples};
    use std::{collections::HashMap, fs::File, io::BufReader, mem::ManuallyDrop};
    use windows::{
        Win32::{
            Foundation::{COLORREF, HMODULE},
            Graphics::{
                Direct2D::{Common::*, *},
                Direct3D::*,
                Direct3D11::*,
                DirectWrite::*,
                Dxgi::{Common::*, *},
                Gdi::{
                    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_NATURAL_QUALITY,
                    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection,
                    CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DeleteDC,
                    DeleteObject, ETO_OPTIONS, ExtTextOutW, FONT_QUALITY, FW_NORMAL, GdiFlush,
                    GetCharWidth32W, GetKerningPairsW, KERNINGPAIR, OUT_DEFAULT_PRECIS,
                    SelectObject, SetBkMode, SetTextColor, TRANSPARENT, TextOutW,
                },
            },
        },
        core::{Interface, PCWSTR, w},
    };

    type R<T> = Result<T, Box<dyn std::error::Error>>;

    thread_local! {
        /// Text color used by the renderers, set per column group from the reference.
        static COLOR: std::cell::Cell<(u8, u8, u8)> = const { std::cell::Cell::new((255, 255, 255)) };
        /// Background color the renderers clear to (list background #191919 unless a survey says otherwise).
        /// Fractional origin offset (x, y) added to the text position, for sub-pixel placement tests.
        static FRAC: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((0.0, 0.0)) };
        static BGC: std::cell::Cell<(u8, u8, u8)> = const { std::cell::Cell::new((0x19, 0x19, 0x19)) };
    }

    const M: u32 = 4; // margin around the sample, also the largest shift tried
    const CANVAS_W: u32 = 240 + 2 * M;
    const CANVAS_H: u32 = 28 + 2 * M;

    struct Reference {
        w: u32,
        rgba: Vec<u8>,
    }

    fn load_reference(path: &str) -> R<Reference> {
        let dec = png::Decoder::new(BufReader::new(File::open(path)?));
        let mut reader = dec.read_info()?;
        let mut buf = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf)?;
        if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
            return Err("reference must be 8-bit RGBA".into());
        }
        Ok(Reference {
            w: info.width,
            rgba: buf,
        })
    }

    /// Reference pixels of a sample as RGB, `w * h * 3` bytes.
    fn crop(r: &Reference, s: &Sample) -> Vec<u8> {
        let mut out = Vec::with_capacity((s.w * s.h * 3) as usize);
        for y in 0..s.h {
            for x in 0..s.w {
                let i = (((s.y + y) * r.w + s.x + x) * 4) as usize;
                out.extend_from_slice(&r.rgba[i..i + 3]);
            }
        }
        out
    }

    struct Gfx {
        d3d: ID3D11DeviceContext,
        tex: ID3D11Texture2D,
        staging: ID3D11Texture2D,
        dc: ID2D1DeviceContext,
        dw: IDWriteFactory,
        brush: ID2D1SolidColorBrush,
    }

    unsafe fn setup(text_rgb: (u8, u8, u8)) -> R<Gfx> {
        let mut dev: Option<ID3D11Device> = None;
        let mut ctx: Option<ID3D11DeviceContext> = None;
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )?;
        let (dev, d3d) = (dev.ok_or("no device")?, ctx.ok_or("no context")?);
        let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dxgi: IDXGIDevice = dev.cast()?;
        let dc = factory
            .CreateDevice(&dxgi)?
            .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;

        let mut desc = D3D11_TEXTURE2D_DESC {
            Width: CANVAS_W,
            Height: CANVAS_H,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut tex = None;
        dev.CreateTexture2D(&desc, None, Some(&mut tex))?;
        let tex = tex.ok_or("no texture")?;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        dev.CreateTexture2D(&desc, None, Some(&mut staging))?;
        let staging = staging.ok_or("no staging texture")?;

        let surface: IDXGISurface = tex.cast()?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            colorContext: ManuallyDrop::new(None),
        };
        let bitmap = dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
        dc.SetTarget(&bitmap);
        dc.SetDpi(96.0, 96.0);
        let color = D2D1_COLOR_F {
            r: text_rgb.0 as f32 / 255.0,
            g: text_rgb.1 as f32 / 255.0,
            b: text_rgb.2 as f32 / 255.0,
            a: 1.0,
        };
        let brush = dc.CreateSolidColorBrush(&color, None)?;
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        Ok(Gfx {
            d3d,
            tex,
            staging,
            dc,
            dw,
            brush,
        })
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Combo {
        font: &'static str,
        size: f32,
        measuring: DWRITE_MEASURING_MODE,
        mode: DWRITE_RENDERING_MODE,
        gamma: f32,
        contrast: f32,
        level: f32,
        grayscale: bool,
        gray_contrast: f32,
    }

    impl Combo {
        fn label(&self) -> String {
            format!(
                "{} {}px measure={} render={} gamma={} contrast={} level={} gray_contrast={}",
                self.font,
                self.size,
                match self.measuring {
                    DWRITE_MEASURING_MODE_NATURAL => "natural",
                    DWRITE_MEASURING_MODE_GDI_CLASSIC => "gdi_classic",
                    _ => "gdi_natural",
                },
                match self.mode {
                    DWRITE_RENDERING_MODE_DEFAULT => "default",
                    DWRITE_RENDERING_MODE_ALIASED => "aliased",
                    DWRITE_RENDERING_MODE_GDI_CLASSIC => "gdi_classic",
                    DWRITE_RENDERING_MODE_GDI_NATURAL => "gdi_natural",
                    DWRITE_RENDERING_MODE_NATURAL => "natural",
                    DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC => "natural_symmetric",
                    _ => "other",
                },
                self.gamma,
                self.contrast,
                self.level,
                self.gray_contrast
            )
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct Renderer {
        gfx: Gfx,
        formats: HashMap<(&'static str, u32), IDWriteTextFormat>,
        params: HashMap<(u32, u32, u32, u32, i32), IDWriteRenderingParams>,
    }

    impl Renderer {
        unsafe fn format(&mut self, font: &'static str, size: f32) -> R<IDWriteTextFormat> {
            let key = (font, size.to_bits());
            if let Some(f) = self.formats.get(&key) {
                return Ok(f.clone());
            }
            let name = wide(font);
            let f = self.gfx.dw.CreateTextFormat(
                PCWSTR(name.as_ptr()),
                None::<&IDWriteFontCollection>,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("de-de"),
            )?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            self.formats.insert(key, f.clone());
            Ok(f)
        }

        unsafe fn rendering_params(&mut self, c: &Combo) -> R<IDWriteRenderingParams> {
            let key = (
                c.gamma.to_bits(),
                c.contrast.to_bits(),
                c.gray_contrast.to_bits(),
                c.level.to_bits(),
                c.mode.0,
            );
            if let Some(p) = self.params.get(&key) {
                return Ok(p.clone());
            }
            let dw1: IDWriteFactory1 = self.gfx.dw.cast()?;
            let p: IDWriteRenderingParams = dw1
                .CreateCustomRenderingParams(
                    c.gamma,
                    c.contrast,
                    c.gray_contrast,
                    c.level,
                    DWRITE_PIXEL_GEOMETRY_RGB,
                    c.mode,
                )?
                .cast()?;
            self.params.insert(key, p.clone());
            Ok(p)
        }

        /// Draw `text` on the list background and return the canvas as BGRA bytes.
        unsafe fn render(&mut self, text: &str, c: &Combo) -> R<Vec<u8>> {
            let format = self.format(c.font, c.size)?;
            let params = self.rendering_params(c)?;
            let g = &self.gfx;
            let col = COLOR.with(|c| c.get());
            g.brush.SetColor(&D2D1_COLOR_F {
                r: col.0 as f32 / 255.0,
                g: col.1 as f32 / 255.0,
                b: col.2 as f32 / 255.0,
                a: 1.0,
            });
            let b = BGC.with(|c| c.get());
            let wtext: Vec<u16> = text.encode_utf16().collect();
            let rect = D2D_RECT_F {
                left: (M + 4) as f32 + FRAC.with(|c| c.get()).0,
                top: (M + 6) as f32 + FRAC.with(|c| c.get()).1,
                right: CANVAS_W as f32,
                bottom: CANVAS_H as f32,
            };
            g.dc.SetTextRenderingParams(&params);
            g.dc.SetTextAntialiasMode(if c.grayscale {
                D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE
            } else {
                D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE
            });
            g.dc.BeginDraw();
            g.dc.Clear(Some(&D2D1_COLOR_F {
                r: b.0 as f32 / 255.0,
                g: b.1 as f32 / 255.0,
                b: b.2 as f32 / 255.0,
                a: 1.0,
            }));
            g.dc.DrawText(
                &wtext,
                &format,
                &rect,
                &g.brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                c.measuring,
            );
            g.dc.EndDraw(None, None)?;
            g.d3d.CopyResource(&g.staging, &g.tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            g.d3d
                .Map(&g.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let mut out = Vec::with_capacity((CANVAS_W * CANVAS_H * 4) as usize);
            for y in 0..CANVAS_H {
                let row = (mapped.pData as *const u8).add((y * mapped.RowPitch) as usize);
                out.extend_from_slice(std::slice::from_raw_parts(row, (CANVAS_W * 4) as usize));
            }
            g.d3d.Unmap(&g.staging, 0);
            Ok(out)
        }
    }

    const NS: i32 = M as i32; // shifts tried: -NS..=NS in x and y
    const SHIFTS: usize = ((2 * NS + 1) * (2 * NS + 1)) as usize;

    /// For every shift: (sum of absolute channel differences, number of differing pixels).
    fn score(reference: &[u8], s: &Sample, canvas: &[u8]) -> [(u64, u32); SHIFTS] {
        let mut out = [(0u64, 0u32); SHIFTS];
        let mut idx = 0;
        for dy in -NS..=NS {
            for dx in -NS..=NS {
                let (mut sad, mut bad) = (0u64, 0u32);
                for y in 0..s.h as i32 {
                    for x in 0..s.w as i32 {
                        let r = &reference[((y as u32 * s.w + x as u32) * 3) as usize..][..3];
                        let cx = (x + M as i32 + dx) as u32;
                        let cy = (y + M as i32 + dy) as u32;
                        let c = &canvas[((cy * CANVAS_W + cx) * 4) as usize..][..3];
                        // canvas is BGRA, reference is RGB
                        let d = r[0].abs_diff(c[2]) as u64
                            + r[1].abs_diff(c[1]) as u64
                            + r[2].abs_diff(c[0]) as u64;
                        sad += d;
                        bad += (d > 0) as u32;
                    }
                }
                out[idx] = (sad, bad);
                idx += 1;
            }
        }
        out
    }

    struct Eval {
        shift: (i32, i32),
        sad: u64,
        bad: u32,
        pixels: u32,
    }

    /// Render every sample of a group and pick the single shift that fits the whole group best.
    unsafe fn evaluate(
        render: &mut dyn FnMut(&str) -> R<Vec<u8>>,
        refs: &[(Sample, Vec<u8>)],
        group: &str,
    ) -> R<Eval> {
        let mut total = [(0u64, 0u32); SHIFTS];
        let mut pixels = 0;
        for (s, rgb) in refs.iter().filter(|(s, _)| s.group == group) {
            let canvas = render(s.text)?;
            for (t, v) in total.iter_mut().zip(score(rgb, s, &canvas)) {
                t.0 += v.0;
                t.1 += v.1;
            }
            pixels += s.w * s.h;
        }
        let (i, best) = total.iter().enumerate().min_by_key(|(_, v)| v.0).unwrap();
        let (i, w) = (i as i32, 2 * NS + 1);
        Ok(Eval {
            shift: (i % w - NS, i / w - NS),
            sad: best.0,
            bad: best.1,
            pixels,
        })
    }

    /// Draw with classic GDI (what a Win32 list view uses), return the canvas as BGRA bytes.
    unsafe fn gdi_render(
        text: &str,
        face: &str,
        px: i32,
        quality: FONT_QUALITY,
        rgb: (u8, u8, u8),
    ) -> R<Vec<u8>> {
        gdi_render_ex(text, face, px, quality, rgb, false)
    }

    unsafe fn gdi_render_ex(
        text: &str,
        face: &str,
        px: i32,
        quality: FONT_QUALITY,
        rgb: (u8, u8, u8),
        kern: bool,
    ) -> R<Vec<u8>> {
        let hdc = CreateCompatibleDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: CANVAS_W as i32,
                biHeight: -(CANVAS_H as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbm = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let old_bm = SelectObject(hdc, hbm.into());
        let px_count = (CANVAS_W * CANVAS_H) as usize;
        let b = BGC.with(|c| c.get());
        std::slice::from_raw_parts_mut(bits as *mut u32, px_count)
            .fill((b.0 as u32) << 16 | (b.1 as u32) << 8 | b.2 as u32);
        let face_w = wide(face);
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
            quality,
            DEFAULT_PITCH.0 as u32,
            PCWSTR(face_w.as_ptr()),
        );
        let old_font = SelectObject(hdc, font.into());
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(
            hdc,
            COLORREF(rgb.0 as u32 | (rgb.1 as u32) << 8 | (rgb.2 as u32) << 16),
        );
        let wtext: Vec<u16> = text.encode_utf16().collect();
        if kern {
            let n = GetKerningPairsW(hdc, None) as usize;
            let mut pairs = vec![KERNINGPAIR::default(); n];
            if n > 0 {
                GetKerningPairsW(hdc, Some(&mut pairs));
            }
            let mut dx = Vec::with_capacity(wtext.len());
            for (i, &ch) in wtext.iter().enumerate() {
                let mut w = 0i32;
                let _ = GetCharWidth32W(hdc, ch as u32, ch as u32, &mut w);
                let k = wtext.get(i + 1).map_or(0, |&nx| {
                    pairs
                        .iter()
                        .find(|p| p.wFirst == ch && p.wSecond == nx)
                        .map_or(0, |p| p.iKernAmount)
                });
                dx.push(w + k);
            }
            let _ = ExtTextOutW(
                hdc,
                (M + 4) as i32,
                (M + 6) as i32,
                ETO_OPTIONS(0),
                None,
                PCWSTR(wtext.as_ptr()),
                wtext.len() as u32,
                Some(dx.as_ptr()),
            );
        } else {
            let _ = TextOutW(hdc, (M + 4) as i32, (M + 6) as i32, &wtext);
        }
        let _ = GdiFlush();
        let out = std::slice::from_raw_parts(bits as *const u8, px_count * 4).to_vec();
        SelectObject(hdc, old_font);
        SelectObject(hdc, old_bm);
        let _ = DeleteObject(font.into());
        let _ = DeleteObject(hbm.into());
        let _ = DeleteDC(hdc);
        Ok(out)
    }

    /// How the differing pixels are distributed, and whether ours runs brighter or darker.
    unsafe fn histogram(
        title: &str,
        refs: &[(Sample, Vec<u8>)],
        group: &str,
        shift: (i32, i32),
        render: &mut dyn FnMut(&str) -> R<Vec<u8>>,
    ) -> R<()> {
        let mut buckets = [0u32; 6]; // 0, 1, 2, 3-4, 5-16, 17+ (largest channel difference)
        let mut signed = [0i64; 3];
        let mut ink = 0u32;
        for (s, rgb) in refs.iter().filter(|(s, _)| s.group == group) {
            let canvas = render(s.text)?;
            for y in 0..s.h as i32 {
                for x in 0..s.w as i32 {
                    let r = &rgb[((y as u32 * s.w + x as u32) * 3) as usize..][..3];
                    let cx = (x + M as i32 + shift.0) as u32;
                    let cy = (y + M as i32 + shift.1) as u32;
                    let c = &canvas[((cy * CANVAS_W + cx) * 4) as usize..][..3];
                    let ours = [c[2], c[1], c[0]];
                    let mut worst = 0u8;
                    for k in 0..3 {
                        worst = worst.max(r[k].abs_diff(ours[k]));
                        signed[k] += ours[k] as i64 - r[k] as i64;
                    }
                    let bgc = BGC.with(|c| c.get());
                    ink += (r[0] != bgc.0 || r[1] != bgc.1 || r[2] != bgc.2) as u32;
                    buckets[match worst {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        3..=4 => 3,
                        5..=16 => 4,
                        _ => 5,
                    }] += 1;
                }
            }
        }
        println!(
            "  {title}: pixels by largest channel error  0:{} 1:{} 2:{} 3-4:{} 5-16:{} 17+:{}  | reference ink pixels {ink} | mean (ours - ref) R{:+.4} G{:+.4} B{:+.4}",
            buckets[0],
            buckets[1],
            buckets[2],
            buckets[3],
            buckets[4],
            buckets[5],
            signed[0] as f64 / (buckets.iter().sum::<u32>() as f64),
            signed[1] as f64 / (buckets.iter().sum::<u32>() as f64),
            signed[2] as f64 / (buckets.iter().sum::<u32>() as f64),
        );
        Ok(())
    }

    /// Write reference | ours | difference x4 for the "Backups" sample.
    unsafe fn picture(
        path: &str,
        refs: &[(Sample, Vec<u8>)],
        shift: (i32, i32),
        render: &mut dyn FnMut(&str) -> R<Vec<u8>>,
    ) -> R<()> {
        let (s, rgb) = refs.iter().find(|(s, _)| s.text == "Backups").unwrap();
        let canvas = render(s.text)?;
        let (sw, sh) = (s.w as usize, s.h as usize);
        let mut img = vec![0u8; sw * 3 * sh * 3];
        for y in 0..sh {
            for x in 0..sw {
                let r = &rgb[(y * sw + x) * 3..][..3];
                let cx = (x as i32 + M as i32 + shift.0) as usize;
                let cy = (y as i32 + M as i32 + shift.1) as usize;
                let c = &canvas[(cy * CANVAS_W as usize + cx) * 4..][..3];
                let ours = [c[2], c[1], c[0]];
                for k in 0..3 {
                    img[(y * sw * 3 + x) * 3 + k] = r[k];
                    img[(y * sw * 3 + sw + x) * 3 + k] = ours[k];
                    img[(y * sw * 3 + 2 * sw + x) * 3 + k] =
                        (r[k].abs_diff(ours[k]) as u16 * 4).min(255) as u8;
                }
            }
        }
        let mut enc = png::Encoder::new(File::create(path)?, (sw * 3) as u32, sh as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&img)?;
        println!("  wrote {path} (reference | ours | difference x4)");
        Ok(())
    }

    fn regions() -> Vec<Sample> {
        let mut v = Vec::new();
        let mut add = |group: &'static str, text: &'static str, tx: u32, cy: u32, w: u32| {
            v.push(Sample {
                text,
                group,
                x: tx - 4,
                y: cy - 14,
                w,
                h: 28,
            });
        };
        for (t, cy) in [
            ("Start", 158),
            ("Galerie", 190),
            ("Desktop", 286),
            ("Downloads", 318),
            ("Bilder", 350),
            ("Dokumente", 382),
            ("Videos", 414),
            ("DerOrdner", 478),
            ("Tekforce", 510),
            ("Tekforce Files", 542),
            ("user", 574),
            ("taunahi-reverse", 606),
            ("Projects", 638),
            ("Bildschirmfotos", 670),
            ("icons", 702),
            ("final", 734),
            ("Dieser PC", 798),
            ("Netzwerk", 894),
            ("Linux", 926),
        ] {
            add("nav", t, 63, cy, 130);
        }
        add("nav", "Lokaler Datenträger (C:)", 71, 830, 140);
        add("nav", "Volume (X:)", 71, 862, 100);
        add("header", "Name", 307, 148, 50);
        add("header", "Änderungsdatum", 555, 148, 100);
        add("header", "Typ", 699, 148, 40);
        add("header", "Größe", 819, 148, 50);
        add("status", "23 Elemente", 22, 1057, 75);
        add("status", "1 Element ausgewählt", 107, 1057, 120);
        add("command", "Neu", 50, 113, 36);
        add("command", "Sortieren", 436, 113, 60);
        add("command", "Anzeigen", 551, 113, 60);
        add("command", "Vorschau", 1838, 113, 60);
        add("crumb", "Dieser PC", 282, 64, 70);
        add("crumb", "Volume (X:)", 383, 64, 80);
        add("crumb", ".Development", 495, 64, 90);
        add("search", ".Development durchsuchen", 1417, 64, 180);
        add("tab", ".Development", 50, 24, 90);
        v
    }

    fn colors_of(rgb: &[u8]) -> ((u8, u8, u8), (u8, u8, u8)) {
        let mut counts: HashMap<[u8; 3], u32> = HashMap::new();
        for p in rgb.chunks(3) {
            *counts.entry([p[0], p[1], p[2]]).or_default() += 1;
        }
        let bg = *counts.iter().max_by_key(|(_, n)| **n).unwrap().0;
        let fg = rgb
            .chunks(3)
            .max_by_key(|p| {
                p[0].abs_diff(bg[0]) as u32
                    + p[1].abs_diff(bg[1]) as u32
                    + p[2].abs_diff(bg[2]) as u32
            })
            .unwrap();
        ((bg[0], bg[1], bg[2]), (fg[0], fg[1], fg[2]))
    }

    /// Each sample may sit at its own offset (the coordinates were read by eye), so the best shift is per sample.
    unsafe fn eval_survey(
        render: &mut dyn FnMut(&str) -> R<Vec<u8>>,
        samples: &[(Sample, Vec<u8>)],
        group: &str,
    ) -> R<(u32, u32)> {
        let (mut bad, mut pixels) = (0u32, 0u32);
        for (s, rgb) in samples.iter().filter(|(s, _)| s.group == group) {
            let (bg, fg) = colors_of(rgb);
            BGC.with(|c| c.set(bg));
            COLOR.with(|c| c.set(fg));
            let canvas = render(s.text)?;
            let best = score(rgb, s, &canvas).iter().map(|v| v.1).min().unwrap();
            bad += best;
            pixels += s.w * s.h;
        }
        Ok((bad, pixels))
    }

    fn survey(reference: &Reference) -> R<()> {
        let samples: Vec<(Sample, Vec<u8>)> = regions()
            .into_iter()
            .map(|s| {
                let c = crop(reference, &s);
                (s, c)
            })
            .collect();
        for g in [
            "nav", "header", "status", "command", "crumb", "search", "tab",
        ] {
            let (s, rgb) = samples.iter().find(|(s, _)| s.group == g).unwrap();
            let (bg, fg) = colors_of(rgb);
            println!(
                "{g:8} sample '{}' background #{:02x}{:02x}{:02x} text #{:02x}{:02x}{:02x}",
                s.text, bg.0, bg.1, bg.2, fg.0, fg.1, fg.2
            );
        }
        unsafe {
            let gfx = setup((255, 255, 255))?;
            let def = gfx.dw.CreateRenderingParams()?;
            let (g0, c0, l0) = (
                def.GetGamma(),
                def.GetEnhancedContrast(),
                def.GetClearTypeLevel(),
            );
            let gray0 = def
                .cast::<IDWriteRenderingParams1>()?
                .GetGrayscaleEnhancedContrast();
            let mut rn = Renderer {
                gfx,
                formats: HashMap::new(),
                params: HashMap::new(),
            };
            let faces = [
                "Segoe UI",
                "Segoe UI Variable Text",
                "Segoe UI Variable Small",
                "Segoe UI Variable Display",
            ];
            let sizes = [11.0f32, 12.0, 13.0, 14.0, 14.67, 15.0, 16.0];
            for group in [
                "nav", "header", "status", "command", "crumb", "search", "tab",
            ] {
                let mut results: Vec<(u32, u32, String)> = Vec::new();
                for face in faces {
                    for px in [11, 12, 13, 14, 15, 16] {
                        for (qn, q) in [
                            ("cleartype", CLEARTYPE_QUALITY),
                            (
                                "cleartype_natural",
                                FONT_QUALITY(CLEARTYPE_NATURAL_QUALITY as u8),
                            ),
                            ("grayscale", FONT_QUALITY(4)),
                        ] {
                            for kern in [true, false] {
                                let (bad, px_n) = eval_survey(
                                    &mut |t| {
                                        gdi_render_ex(t, face, px, q, COLOR.with(|c| c.get()), kern)
                                    },
                                    &samples,
                                    group,
                                )?;
                                results.push((
                                    bad,
                                    px_n,
                                    format!("GDI {face} {px}px {qn} kerning={kern}"),
                                ));
                            }
                        }
                    }
                    for size in sizes {
                        for mode in [
                            DWRITE_RENDERING_MODE_DEFAULT,
                            DWRITE_RENDERING_MODE_NATURAL,
                            DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                        ] {
                            for grayscale in [false, true] {
                                let c = Combo {
                                    font: face,
                                    size,
                                    measuring: DWRITE_MEASURING_MODE_NATURAL,
                                    mode,
                                    gamma: g0,
                                    contrast: c0,
                                    level: l0,
                                    grayscale,
                                    gray_contrast: gray0,
                                };
                                let (bad, px_n) =
                                    eval_survey(&mut |t| rn.render(t, &c), &samples, group)?;
                                results.push((
                                    bad,
                                    px_n,
                                    format!("D2D {}", c.label())
                                        + if grayscale {
                                            " grayscale"
                                        } else {
                                            " cleartype"
                                        },
                                ));
                            }
                        }
                    }
                }
                if matches!(
                    group,
                    "command" | "crumb" | "search" | "tab" | "header" | "status"
                ) {
                    for face in [
                        "Segoe UI Variable Text",
                        "Segoe UI Variable Small",
                        "Segoe UI Variable Display",
                        "Segoe UI",
                    ] {
                        for size in [12.0f32, 13.0, 14.0, 15.0, 16.0] {
                            for gamma in [1.0f32, 1.4, 1.8, 2.2] {
                                for gray_contrast in [0.0f32, 0.5, 1.0, 1.5, 2.0] {
                                    let c = Combo {
                                        font: face,
                                        size,
                                        measuring: DWRITE_MEASURING_MODE_NATURAL,
                                        mode: DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                                        gamma,
                                        contrast: c0,
                                        level: l0,
                                        grayscale: true,
                                        gray_contrast,
                                    };
                                    let (bad, px_n) =
                                        eval_survey(&mut |t| rn.render(t, &c), &samples, group)?;
                                    results.push((
                                        bad,
                                        px_n,
                                        format!("D2D grayscale {}", c.label()),
                                    ));
                                }
                            }
                        }
                    }
                }
                results.sort_by_key(|r| r.0);
                println!(
                    "\n[{group}] {} combos, best 4 by differing pixels:",
                    results.len()
                );
                for (bad, px_n, label) in results.iter().take(4) {
                    println!("  differing {bad:6} / {px_n:6}  {label}");
                }
            }
        }
        Ok(())
    }

    /// Like eval_survey, but each sample may also sit at a fractional x and y offset (centered text).
    unsafe fn eval_frac(
        render: &mut dyn FnMut(&str) -> R<Vec<u8>>,
        samples: &[(Sample, Vec<u8>)],
        group: &str,
    ) -> R<(u32, u32, Vec<String>)> {
        let (mut bad, mut pixels, mut notes) = (0u32, 0u32, Vec::new());
        for (s, rgb) in samples.iter().filter(|(s, _)| s.group == group) {
            let (bg, fg) = colors_of(rgb);
            BGC.with(|c| c.set(bg));
            COLOR.with(|c| c.set(fg));
            let mut best = (u32::MAX, 0.0f32, 0.0f32);
            for fx in [0.0f32, 0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875] {
                for fy in [0.0f32, 0.25, 0.5, 0.75] {
                    FRAC.with(|c| c.set((fx, fy)));
                    let canvas = render(s.text)?;
                    let b = score(rgb, s, &canvas).iter().map(|v| v.1).min().unwrap();
                    if b < best.0 {
                        best = (b, fx, fy);
                    }
                }
            }
            FRAC.with(|c| c.set((0.0, 0.0)));
            bad += best.0;
            pixels += s.w * s.h;
            notes.push(format!(
                "{} -> {} differing at fx {} fy {}",
                s.text, best.0, best.1, best.2
            ));
        }
        Ok((bad, pixels, notes))
    }

    fn survey_frac(reference: &Reference) -> R<()> {
        let samples: Vec<(Sample, Vec<u8>)> = regions()
            .into_iter()
            .map(|s| {
                let c = crop(reference, &s);
                (s, c)
            })
            .collect();
        unsafe {
            let gfx = setup((255, 255, 255))?;
            let def = gfx.dw.CreateRenderingParams()?;
            let (g0, c0, l0) = (
                def.GetGamma(),
                def.GetEnhancedContrast(),
                def.GetClearTypeLevel(),
            );
            let gray0 = def
                .cast::<IDWriteRenderingParams1>()?
                .GetGrayscaleEnhancedContrast();
            let mut rn = Renderer {
                gfx,
                formats: HashMap::new(),
                params: HashMap::new(),
            };
            for group in ["command", "crumb", "search", "tab", "status", "header"] {
                let mut results: Vec<(u32, u32, String, Vec<String>)> = Vec::new();
                for face in [
                    "Segoe UI Variable Text",
                    "Segoe UI Variable Small",
                    "Segoe UI Variable Display",
                    "Segoe UI",
                ] {
                    for size in [11.0f32, 12.0, 13.0, 14.0, 15.0, 16.0] {
                        for grayscale in [true, false] {
                            let c = Combo {
                                font: face,
                                size,
                                measuring: DWRITE_MEASURING_MODE_NATURAL,
                                mode: DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                                gamma: g0,
                                contrast: c0,
                                level: l0,
                                grayscale,
                                gray_contrast: gray0,
                            };
                            let (bad, n, notes) =
                                eval_frac(&mut |t| rn.render(t, &c), &samples, group)?;
                            results.push((
                                bad,
                                n,
                                format!(
                                    "{}{}",
                                    c.label(),
                                    if grayscale {
                                        " grayscale"
                                    } else {
                                        " cleartype"
                                    }
                                ),
                                notes,
                            ));
                        }
                    }
                }
                results.sort_by_key(|r| r.0);
                println!("\n[{group}] with fractional placement, best 2:");
                for (bad, n, label, notes) in results.iter().take(2) {
                    println!("  differing {bad:5} / {n:5}  {label}");
                    for note in notes {
                        println!("      {note}");
                    }
                }
            }
        }
        Ok(())
    }

    pub fn run() -> R<()> {
        let mut args = std::env::args().skip(1);
        let ref_path = args
            .next()
            .ok_or("usage: text-parity <reference.png> [out-dir]")?;
        let out_dir = args.next().unwrap_or_else(|| ".".into());
        let mode = args.next();
        let survey_mode = mode.as_deref() == Some("survey");
        if mode.as_deref() == Some("frac") {
            return survey_frac(&load_reference(&ref_path)?);
        }
        let reference = load_reference(&ref_path)?;
        if survey_mode {
            return survey(&reference);
        }
        let refs: Vec<(Sample, Vec<u8>)> = samples()
            .into_iter()
            .map(|s| {
                let c = crop(&reference, &s);
                (s, c)
            })
            .collect();
        println!(
            "reference {}x{}, {} samples",
            reference.w,
            reference.rgba.len() / 4 / reference.w as usize,
            refs.len()
        );

        // Text color per column: the brightest value seen in that column's samples.
        let mut group_color: HashMap<&str, (u8, u8, u8)> = HashMap::new();
        for group in ["name", "date", "type"] {
            let mut max = (0u8, 0u8, 0u8);
            for (_, rgb) in refs.iter().filter(|(s, _)| s.group == group) {
                for p in rgb.chunks(3) {
                    max = (max.0.max(p[0]), max.1.max(p[1]), max.2.max(p[2]));
                }
            }
            println!(
                "brightest reference pixel in {group}: #{:02x}{:02x}{:02x}",
                max.0, max.1, max.2
            );
            group_color.insert(group, max);
        }
        COLOR.with(|c| c.set(group_color["name"]));

        unsafe {
            let gfx = setup((255, 255, 255))?;
            let def = gfx.dw.CreateRenderingParams()?;
            let (g0, c0, l0) = (
                def.GetGamma(),
                def.GetEnhancedContrast(),
                def.GetClearTypeLevel(),
            );
            let gray0 = def
                .cast::<IDWriteRenderingParams1>()?
                .GetGrayscaleEnhancedContrast();
            println!(
                "system default params: gamma {g0} contrast {c0} cleartype {l0} geometry {:?} mode {:?}",
                def.GetPixelGeometry(),
                def.GetRenderingMode()
            );
            let mut rn = Renderer {
                gfx,
                formats: HashMap::new(),
                params: HashMap::new(),
            };

            // Stage A: font x size x measuring x rendering mode, with the system's own gamma and contrast.
            let fonts = [
                "Segoe UI",
                "Segoe UI Variable Text",
                "Segoe UI Variable Small",
                "Segoe UI Variable Display",
            ];
            let sizes = [11.0f32, 12.0, 12.67, 13.0, 13.33, 14.0];
            let measures = [
                DWRITE_MEASURING_MODE_NATURAL,
                DWRITE_MEASURING_MODE_GDI_CLASSIC,
                DWRITE_MEASURING_MODE_GDI_NATURAL,
            ];
            let modes = [
                DWRITE_RENDERING_MODE_DEFAULT,
                DWRITE_RENDERING_MODE_GDI_CLASSIC,
                DWRITE_RENDERING_MODE_GDI_NATURAL,
                DWRITE_RENDERING_MODE_NATURAL,
                DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
            ];
            let mut results: Vec<(Combo, Eval)> = Vec::new();
            for font in fonts {
                for size in sizes {
                    for measuring in measures {
                        for mode in modes {
                            let c = Combo {
                                font,
                                size,
                                measuring,
                                mode,
                                gamma: g0,
                                contrast: c0,
                                level: l0,
                                grayscale: false,
                                gray_contrast: gray0,
                            };
                            let e = evaluate(&mut |t| rn.render(t, &c), &refs, "name")?;
                            results.push((c, e));
                        }
                    }
                }
            }
            results.sort_by_key(|(_, e)| e.bad);
            println!(
                "\nStage A: {} combos, best 8 by differing pixels (names)",
                results.len()
            );
            for (c, e) in results.iter().take(8) {
                println!(
                    "  bad {:6} / {} sad {:8} shift {:?}  {}",
                    e.bad,
                    e.pixels,
                    e.sad,
                    e.shift,
                    c.label()
                );
            }

            // Stage B: sweep gamma, contrast and ClearType level around the best 3.
            let mut refined: Vec<(Combo, Eval)> = Vec::new();
            for (base, _) in results.iter().take(3) {
                for gamma in [1.0f32, 1.4, 1.8, 2.2, 2.6] {
                    for contrast in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                        for level in [0.5f32, 0.75, 1.0] {
                            let c = Combo {
                                gamma,
                                contrast,
                                level,
                                ..*base
                            };
                            let e = evaluate(&mut |t| rn.render(t, &c), &refs, "name")?;
                            refined.push((c, e));
                        }
                    }
                }
            }
            refined.sort_by_key(|(_, e)| e.bad);
            println!("\nStage B: {} combos, best 8", refined.len());
            for (c, e) in refined.iter().take(8) {
                println!(
                    "  bad {:6} / {} sad {:8} shift {:?}  {}",
                    e.bad,
                    e.pixels,
                    e.sad,
                    e.shift,
                    c.label()
                );
            }

            let best_dw = refined
                .first()
                .or(results.first())
                .map(|(c, _)| *c)
                .unwrap();
            println!(
                "\nBest DirectWrite combo, every column: {}",
                best_dw.label()
            );
            for group in ["name", "date", "type"] {
                COLOR.with(|c| c.set(group_color[group]));
                let e = evaluate(&mut |t| rn.render(t, &best_dw), &refs, group)?;
                println!(
                    "  {group:5} differing {:6} / {:6}  sad {:8}  shift {:?}",
                    e.bad, e.pixels, e.sad, e.shift
                );
            }
            COLOR.with(|c| c.set(group_color["name"]));
            let e = evaluate(&mut |t| rn.render(t, &best_dw), &refs, "name")?;
            histogram(
                "DirectWrite best, names",
                &refs,
                "name",
                e.shift,
                &mut |t| rn.render(t, &best_dw),
            )?;
            picture(
                &format!("{out_dir}/text-parity-dw.png"),
                &refs,
                e.shift,
                &mut |t| rn.render(t, &best_dw),
            )?;

            // Stage C: classic GDI text, which a Win32 list view uses.
            println!("\nStage C: GDI text");
            let mut gdi: Vec<(String, Eval, (i32, FONT_QUALITY))> = Vec::new();
            for px in [11, 12, 13] {
                for (qn, q) in [
                    ("cleartype", CLEARTYPE_QUALITY),
                    (
                        "cleartype_natural",
                        FONT_QUALITY(CLEARTYPE_NATURAL_QUALITY as u8),
                    ),
                ] {
                    let e = evaluate(
                        &mut |t| gdi_render(t, "Segoe UI", px, q, COLOR.with(|c| c.get())),
                        &refs,
                        "name",
                    )?;
                    println!(
                        "  bad {:6} / {} sad {:8} shift {:?}  Segoe UI {px}px {qn}",
                        e.bad, e.pixels, e.sad, e.shift
                    );
                    gdi.push((format!("Segoe UI {px}px {qn}"), e, (px, q)));
                }
            }
            gdi.sort_by_key(|(_, e, _)| e.bad);
            let (label, _, (px, q)) = &gdi[0];
            println!("\nBest GDI: {label}");
            for group in ["name", "date", "type"] {
                COLOR.with(|c| c.set(group_color[group]));
                let e = evaluate(
                    &mut |t| gdi_render(t, "Segoe UI", *px, *q, COLOR.with(|c| c.get())),
                    &refs,
                    group,
                )?;
                println!(
                    "  {group:5} differing {:6} / {:6}  sad {:8}  shift {:?}",
                    e.bad, e.pixels, e.sad, e.shift
                );
            }
            let e = evaluate(
                &mut |t| gdi_render(t, "Segoe UI", *px, *q, COLOR.with(|c| c.get())),
                &refs,
                "name",
            )?;
            histogram("GDI best, names", &refs, "name", e.shift, &mut |t| {
                gdi_render(t, "Segoe UI", *px, *q, COLOR.with(|c| c.get()))
            })?;
            println!(
                "  per-sample differing pixels, GDI best (names, shift {:?}):",
                e.shift
            );
            for (s, rgb) in refs.iter().filter(|(s, _)| s.group == "name") {
                let canvas = gdi_render(s.text, "Segoe UI", *px, *q, group_color["name"])?;
                let mut bad = 0;
                for y in 0..s.h as i32 {
                    for x in 0..s.w as i32 {
                        let r = &rgb[((y as u32 * s.w + x as u32) * 3) as usize..][..3];
                        let c = &canvas[(((y + M as i32 + e.shift.1) as u32 * CANVAS_W
                            + (x + M as i32 + e.shift.0) as u32)
                            * 4) as usize..][..3];
                        bad += (r[0] != c[2] || r[1] != c[1] || r[2] != c[0]) as u32;
                    }
                }
                if bad > 0 {
                    println!("    {:22} y={:4} differing {bad}", s.text, s.y);
                }
            }
            {
                let mut rows: Vec<(String, Vec<u8>)> = Vec::new();
                for (s, rgb) in refs.iter() {
                    let canvas = gdi_render(s.text, "Segoe UI", *px, *q, group_color[s.group])?;
                    let (sw, sh) = (s.w as usize, s.h as usize);
                    let mut img = vec![0u8; sw * 3 * sh * 3];
                    let mut bad = 0;
                    for y in 0..sh {
                        for x in 0..sw {
                            let r = &rgb[(y * sw + x) * 3..][..3];
                            let c = &canvas
                                [((y + M as usize) * CANVAS_W as usize + x + M as usize) * 4..]
                                [..3];
                            let ours = [c[2], c[1], c[0]];
                            for k in 0..3 {
                                img[(y * sw * 3 + x) * 3 + k] = r[k];
                                img[(y * sw * 3 + sw + x) * 3 + k] = ours[k];
                                img[(y * sw * 3 + 2 * sw + x) * 3 + k] =
                                    (r[k].abs_diff(ours[k]) as u16 * 4).min(255) as u8;
                            }
                            bad += (r[0] != ours[0] || r[1] != ours[1] || r[2] != ours[2]) as u32;
                        }
                    }
                    if bad > 0 {
                        println!("    [{}] {:22} differing {bad}", s.group, s.text);
                        rows.push((s.text.to_string(), img));
                    }
                }
                if let Some(w3) = refs.iter().map(|(s, _)| s.w as usize * 3).max() {
                    let n = rows.len();
                    let mut stack = vec![0u8; w3 * 28 * n * 3];
                    for (i, (_, img)) in rows.iter().enumerate() {
                        let rw = img.len() / 3 / 28;
                        for y in 0..28 {
                            for x in 0..rw {
                                for k in 0..3 {
                                    stack[((i * 28 + y) * w3 + x) * 3 + k] =
                                        img[(y * rw + x) * 3 + k];
                                }
                            }
                        }
                    }
                    if n > 0 {
                        let mut enc = png::Encoder::new(
                            File::create(format!("{out_dir}/text-parity-gdi-diffs.png"))?,
                            w3 as u32,
                            (28 * n) as u32,
                        );
                        enc.set_color(png::ColorType::Rgb);
                        enc.set_depth(png::BitDepth::Eight);
                        enc.write_header()?.write_image_data(&stack)?;
                    }
                }
            }
            println!("\nStage D: GDI text + the font's kerning pairs");
            for group in ["name", "date", "type"] {
                COLOR.with(|c| c.set(group_color[group]));
                let e = evaluate(
                    &mut |t| gdi_render_ex(t, "Segoe UI", *px, *q, COLOR.with(|c| c.get()), true),
                    &refs,
                    group,
                )?;
                println!(
                    "  {group:5} differing {:6} / {:6}  sad {:8}  shift {:?}",
                    e.bad, e.pixels, e.sad, e.shift
                );
            }
            for (s, rgb) in refs.iter() {
                let canvas =
                    gdi_render_ex(s.text, "Segoe UI", *px, *q, group_color[s.group], true)?;
                let mut bad = 0;
                for y in 0..s.h as usize {
                    for x in 0..s.w as usize {
                        let r = &rgb[(y * s.w as usize + x) * 3..][..3];
                        let c = &canvas
                            [((y + M as usize) * CANVAS_W as usize + x + M as usize) * 4..][..3];
                        bad += (r[0] != c[2] || r[1] != c[1] || r[2] != c[0]) as u32;
                    }
                }
                if bad > 0 {
                    println!("    [{}] {:22} differing {bad}", s.group, s.text);
                }
            }
            picture(
                &format!("{out_dir}/text-parity-gdi.png"),
                &refs,
                e.shift,
                &mut |t| gdi_render(t, "Segoe UI", *px, *q, COLOR.with(|c| c.get())),
            )?;
        }
        Ok(())
    }
}
