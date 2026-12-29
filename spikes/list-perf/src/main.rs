//! Experiment: startup, memory and scroll speed of a 1,000,000 row list drawn with exact GDI text.
//!
//! Usage: `list-perf <gdi|d3d|d2dsw> [frames] [WIDTHxHEIGHT]` (Windows only). Prints one JSON-like block of numbers.
//!
//! The text path is the one `text-parity` proved pixel-exact against the Explorer reference:
//! Segoe UI 12 px, GDI ClearType, with the font's kerning pairs. Rows are 28 px high like the
//! reference. `gdi` presents with BitBlt, `d3d` uploads the same pixels to a Direct3D 11 flip swap
//! chain, so the difference between the two is the cost of bringing the GPU path in.
//!
//! Throw-away spike: it relaxes the workspace's unsafe rules. Real code must not.
#![allow(clippy::undocumented_unsafe_blocks, unsafe_op_in_unsafe_fn)]

#[cfg(not(windows))]
fn main() {
    eprintln!("list-perf runs on Windows only");
}

#[cfg(windows)]
fn main() {
    if let Err(e) = app::run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod app {
    use std::{cell::RefCell, collections::HashMap};
    use windows::{
        Win32::{
            Foundation::{COLORREF, FILETIME, HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM},
            Graphics::{
                Direct2D::{Common::*, *},
                Direct3D::D3D_DRIVER_TYPE_HARDWARE,
                Direct3D11::*,
                DirectWrite::*,
                Dxgi::{Common::*, *},
                Gdi::*,
            },
            System::{
                LibraryLoader::GetModuleHandleW,
                Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
                ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
                SystemInformation::GetSystemTimePreciseAsFileTime,
                Threading::{GetCurrentProcess, GetProcessTimes},
            },
            UI::WindowsAndMessaging::*,
        },
        core::{Interface, PCWSTR, w},
    };

    type R<T> = Result<T, Box<dyn std::error::Error>>;

    static WIDTH: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(1280);
    static HEIGHT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(720);
    fn win_w() -> i32 {
        WIDTH.load(std::sync::atomic::Ordering::Relaxed)
    }
    fn win_h() -> i32 {
        HEIGHT.load(std::sync::atomic::Ordering::Relaxed)
    }
    const ROW_H: i32 = 28;
    const ROWS: i64 = 1_000_000;
    const BG: u32 = 0x0019_1919;
    const WHITE: COLORREF = COLORREF(0x00FF_FFFF);
    const GREY: COLORREF = COLORREF(0x00DE_DEDE);

    struct Gdi {
        hdc: HDC,
        bits: *mut u32,
        font: HFONT,
        widths: [i32; 256],
        kern: HashMap<u32, i32>,
    }

    struct Gpu {
        ctx: ID3D11DeviceContext,
        swap: IDXGISwapChain1,
    }

    /// Software Direct2D drawing straight into the GDI bitmap: no graphics card, no swap chain.
    struct Sw {
        rt: ID2D1DCRenderTarget,
        fmt: IDWriteTextFormat,
        brush: ID2D1SolidColorBrush,
    }

    unsafe fn make_sw() -> R<Sw> {
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let rt = factory.CreateDCRenderTarget(&props)?;
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let fmt = dw.CreateTextFormat(
            w!("Segoe UI Variable Text"),
            None::<&IDWriteFontCollection>,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            14.0,
            w!("de-de"),
        )?;
        let brush = rt.CreateSolidColorBrush(
            &D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            },
            None,
        )?;
        Ok(Sw { rt, fmt, brush })
    }

    impl Sw {
        /// Draw a toolbar-like strip of modern-style text on top of the list.
        unsafe fn overlay(&self, hdc: HDC) -> R<()> {
            // Bind only the toolbar strip: binding the whole bitmap copies all of it every frame.
            let rc = RECT {
                left: 0,
                top: 0,
                right: win_w(),
                bottom: 40,
            };
            self.rt.BindDC(hdc, &rc)?;
            self.rt.BeginDraw();
            self.rt
                .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            for (i, t) in [
                "Neu",
                "Sortieren",
                "Anzeigen",
                "Vorschau",
                "Dieser PC",
                ".Development durchsuchen",
            ]
            .iter()
            .enumerate()
            {
                let u: Vec<u16> = t.encode_utf16().collect();
                let r = D2D_RECT_F {
                    left: 20.0 + i as f32 * 150.0,
                    top: 6.0,
                    right: 20.0 + i as f32 * 150.0 + 140.0,
                    bottom: 30.0,
                };
                self.rt.DrawText(
                    &u,
                    &self.fmt,
                    &r,
                    &self.brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            self.rt.EndDraw(None, None)?;
            Ok(())
        }
    }

    thread_local! {
        static GDI: RefCell<Option<Gdi>> = const { RefCell::new(None) };
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                GDI.with(|g| {
                    if let Some(g) = g.borrow().as_ref() {
                        let _ = BitBlt(hdc, 0, 0, win_w(), win_h(), Some(g.hdc), 0, 0, SRCCOPY);
                    }
                });
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }

    fn qpc() -> i64 {
        let mut t = 0i64;
        unsafe { QueryPerformanceCounter(&mut t).ok() };
        t
    }

    fn ft_to_u64(f: FILETIME) -> u64 {
        (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
    }

    /// Milliseconds since this process was created (wall clock).
    unsafe fn ms_since_process_start() -> f64 {
        let (mut c, mut e, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
        let now = ft_to_u64(GetSystemTimePreciseAsFileTime());
        (now - ft_to_u64(c)) as f64 / 10_000.0
    }

    unsafe fn memory() -> (f64, f64) {
        let mut m = PROCESS_MEMORY_COUNTERS_EX {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as *mut _, m.cb);
        (
            m.WorkingSetSize as f64 / 1048576.0,
            m.PrivateUsage as f64 / 1048576.0,
        )
    }

    unsafe fn make_gdi() -> R<Gdi> {
        let screen = GetDC(None);
        let hdc = CreateCompatibleDC(Some(screen));
        ReleaseDC(None, screen);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: win_w(),
                biHeight: -win_h(),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbm = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
        SelectObject(hdc, hbm.into());
        let font = CreateFontW(
            -12,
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
            w!("Segoe UI"),
        );
        SelectObject(hdc, font.into());
        SetBkMode(hdc, TRANSPARENT);
        let mut widths = [7i32; 256];
        for c in 0..256u32 {
            let mut v = 0;
            if GetCharWidth32W(hdc, c, c, &mut v).as_bool() {
                widths[c as usize] = v;
            }
        }
        let n = GetKerningPairsW(hdc, None) as usize;
        let mut pairs = vec![KERNINGPAIR::default(); n];
        GetKerningPairsW(hdc, Some(&mut pairs));
        let kern = pairs
            .iter()
            .map(|p| ((p.wFirst as u32) << 16 | p.wSecond as u32, p.iKernAmount))
            .collect();
        Ok(Gdi {
            hdc,
            bits: bits as *mut u32,
            font,
            widths,
            kern,
        })
    }

    impl Gdi {
        /// Draw `text` at (x, y) with the font's kerning pairs applied, like the reference.
        unsafe fn text(&self, x: i32, y: i32, text: &str, color: COLORREF) {
            let u: Vec<u16> = text.encode_utf16().collect();
            let mut dx = Vec::with_capacity(u.len());
            for (i, &c) in u.iter().enumerate() {
                let w = self.widths.get(c as usize).copied().unwrap_or(7);
                let k = u.get(i + 1).map_or(0, |&n| {
                    self.kern
                        .get(&((c as u32) << 16 | n as u32))
                        .copied()
                        .unwrap_or(0)
                });
                dx.push(w + k);
            }
            SetTextColor(self.hdc, color);
            let _ = ExtTextOutW(
                self.hdc,
                x,
                y,
                ETO_OPTIONS(0),
                None,
                PCWSTR(u.as_ptr()),
                u.len() as u32,
                Some(dx.as_ptr()),
            );
        }

        /// Paint the visible rows for a vertical pixel offset into the backbuffer.
        unsafe fn render(&self, offset_px: i64) {
            std::slice::from_raw_parts_mut(self.bits, (win_w() * win_h()) as usize).fill(BG);
            let first = offset_px / ROW_H as i64;
            let shift = (offset_px % ROW_H as i64) as i32;
            let mut y = -shift;
            let mut row = first;
            while y < win_h() && row < ROWS {
                let words = [
                    "Backups",
                    "Learning",
                    "Playground",
                    "Reverse",
                    "Vortex Framework",
                    "Tools",
                    "swr-wt",
                ];
                let exts = ["txt", "ps1", "md", "rs", "png"];
                let name = format!(
                    "{}-{}.{}",
                    words[(row % 7) as usize],
                    row,
                    exts[(row % 5) as usize]
                );
                let date = format!(
                    "{:02}.{:02}.2026 {:02}:{:02}",
                    row % 28 + 1,
                    row % 12 + 1,
                    row % 24,
                    row % 60
                );
                let typ = if row % 7 == 0 {
                    "Dateiordner"
                } else {
                    "PS1-Datei"
                };
                let size = format!("{},{:02} KB", row % 900, row % 100);
                self.text(20, y + 6, &name, WHITE);
                self.text(300, y + 6, &date, GREY);
                self.text(460, y + 6, typ, GREY);
                self.text(600, y + 6, &size, GREY);
                y += ROW_H;
                row += 1;
            }
        }
    }

    unsafe fn make_gpu(hwnd: HWND) -> R<Gpu> {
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
        let (dev, ctx) = (dev.ok_or("no device")?, ctx.ok_or("no context")?);
        let dxgi: IDXGIDevice = dev.cast()?;
        let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: win_w() as u32,
            Height: win_h() as u32,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };
        let swap = factory.CreateSwapChainForHwnd(&dev, hwnd, &desc, None, None)?;
        Ok(Gpu { ctx, swap })
    }

    unsafe fn pump() {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    fn pct(v: &mut [f64], p: f64) -> f64 {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[((v.len() as f64 - 1.0) * p).round() as usize]
    }

    pub fn run() -> R<()> {
        let mut args = std::env::args().skip(1);
        let mode = args.next().unwrap_or_else(|| "gdi".into());
        let frames: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(600);
        if let Some((a, b)) = args.next().as_deref().and_then(|s| s.split_once('x')) {
            WIDTH.store(a.parse()?, std::sync::atomic::Ordering::Relaxed);
            HEIGHT.store(b.parse()?, std::sync::atomic::Ordering::Relaxed);
        }
        unsafe {
            let to_main = ms_since_process_start();
            let mut freq = 0i64;
            QueryPerformanceFrequency(&mut freq).ok();
            let ms = |a: i64, b: i64| (b - a) as f64 * 1000.0 / freq as f64;

            let t0 = qpc();
            let hinst = GetModuleHandleW(None)?;
            let class = w!("ReforgeListPerf");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                lpszClassName: class,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let mut rc = RECT {
                left: 0,
                top: 0,
                right: win_w(),
                bottom: win_h(),
            };
            AdjustWindowRect(&mut rc, WS_OVERLAPPEDWINDOW, false)?;
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!("Reforge list perf"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                100,
                100,
                rc.right - rc.left,
                rc.bottom - rc.top,
                None,
                None,
                Some(hinst.into()),
                None,
            )?;
            let t_window = qpc();
            GDI.with(|g| -> R<()> {
                *g.borrow_mut() = Some(make_gdi()?);
                Ok(())
            })?;
            let t_gdi = qpc();
            let gpu = if mode == "d3d" {
                Some(make_gpu(hwnd)?)
            } else {
                None
            };
            let sw = if mode == "d2dsw" {
                Some(make_sw()?)
            } else {
                None
            };
            let t_gpu = qpc();
            let overlay = |sw: &Option<Sw>| -> R<()> {
                if let Some(sw) = sw {
                    GDI.with(|g| -> R<()> { sw.overlay(g.borrow().as_ref().unwrap().hdc) })?;
                }
                Ok(())
            };

            let present = |gpu: &Option<Gpu>| -> R<()> {
                GDI.with(|g| -> R<()> {
                    let g = g.borrow();
                    let g = g.as_ref().unwrap();
                    match gpu {
                        None => {
                            let dc = GetDC(Some(hwnd));
                            let _ = BitBlt(dc, 0, 0, win_w(), win_h(), Some(g.hdc), 0, 0, SRCCOPY);
                            ReleaseDC(Some(hwnd), dc);
                        }
                        Some(gpu) => {
                            let back: ID3D11Texture2D = gpu.swap.GetBuffer(0)?;
                            gpu.ctx.UpdateSubresource(
                                &back,
                                0,
                                None,
                                g.bits as *const _,
                                (win_w() * 4) as u32,
                                0,
                            );
                            gpu.swap.Present(0, DXGI_PRESENT(0)).ok()?;
                        }
                    }
                    Ok(())
                })
            };

            // First frame.
            GDI.with(|g| g.borrow().as_ref().unwrap().render(0));
            overlay(&sw)?;
            let t_render0 = qpc();
            present(&gpu)?;
            pump();
            let t_first = qpc();
            let first_frame_ms = ms_since_process_start();
            let (ws_idle, priv_idle) = memory();

            // Scroll benchmark: 7 px per frame, full repaint every frame.
            let (mut render_ms, mut present_ms, mut total_ms) =
                (Vec::new(), Vec::new(), Vec::new());
            let start = qpc();
            for f in 0..frames {
                let a = qpc();
                GDI.with(|g| g.borrow().as_ref().unwrap().render(f as i64 * 7));
                overlay(&sw)?;
                let b = qpc();
                present(&gpu)?;
                let c = qpc();
                pump();
                render_ms.push(ms(a, b));
                present_ms.push(ms(b, c));
                total_ms.push(ms(a, c));
            }
            let wall = ms(start, qpc());
            let (ws_end, priv_end) = memory();
            let _ = DestroyWindow(hwnd);
            pump();

            println!("mode                      {mode}");
            println!(
                "frames                    {frames} at {}x{}",
                win_w(),
                win_h()
            );
            println!("process start -> main     {to_main:.1} ms");
            println!("window creation           {:.1} ms", ms(t0, t_window));
            println!("GDI font + backbuffer     {:.1} ms", ms(t_window, t_gdi));
            println!("extra init (GPU or D2D)   {:.1} ms", ms(t_gdi, t_gpu));
            println!("first frame render        {:.2} ms", ms(t_gpu, t_render0));
            println!("first frame present+pump  {:.2} ms", ms(t_render0, t_first));
            println!("process start -> 1st frame {first_frame_ms:.1} ms");
            println!(
                "memory after 1st frame    working set {ws_idle:.1} MB, private {priv_idle:.1} MB"
            );
            println!(
                "memory after scrolling    working set {ws_end:.1} MB, private {priv_end:.1} MB"
            );
            println!(
                "scroll wall time          {wall:.0} ms for {frames} frames = {:.0} fps if unthrottled",
                frames as f64 * 1000.0 / wall
            );
            for (name, v) in [
                ("render", &mut render_ms),
                ("present", &mut present_ms),
                ("render+present", &mut total_ms),
            ] {
                println!(
                    "{name:15} p50 {:.2}  p95 {:.2}  p99 {:.2}  max {:.2} ms",
                    pct(v, 0.5),
                    pct(v, 0.95),
                    pct(v, 0.99),
                    pct(v, 1.0)
                );
            }
            let over = total_ms.iter().filter(|&&t| t > 1000.0 / 165.0).count();
            println!("frames over the 165 Hz budget (6.06 ms): {over} of {frames}");
            // keep the font alive until here
            GDI.with(|g| {
                if let Some(g) = g.borrow().as_ref() {
                    let _ = DeleteObject(g.font.into());
                }
            });
        }
        Ok(())
    }
}
