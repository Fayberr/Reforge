//! Experiment: which way of getting a file icon, and which blend formula, matches Explorer's pixels?
//!
//! Usage: `icon-test <reference.png>` (Windows only). Tests three real files from X:\.Development
//! against the 16x16 icon cut out of the reference at the known row positions.
//!
//! Throw-away spike: relaxes the workspace's unsafe rules. Real code must not.
#![allow(
    clippy::undocumented_unsafe_blocks,
    clippy::too_many_arguments,
    clippy::type_complexity,
    unsafe_op_in_unsafe_fn
)]

#[cfg(not(windows))]
fn main() {
    eprintln!("icon-test runs on Windows only");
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
    use std::{fs::File, io::BufReader};
    use windows::{
        Win32::{
            Foundation::{COLORREF, SIZE},
            Graphics::Gdi::*,
            Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES,
            System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
            UI::{
                Controls::{
                    HIMAGELIST, IMAGE_LIST_DRAW_STYLE, IMAGELISTDRAWPARAMS, ImageList_DrawIndirect,
                    ImageList_GetIcon,
                },
                Shell::*,
                WindowsAndMessaging::*,
            },
        },
        core::{Interface, PCWSTR},
    };

    type R<T> = Result<T, Box<dyn std::error::Error>>;
    const BG: [u8; 3] = [0x19, 0x19, 0x19];

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 16x16 BGRA pixels (top-down) of a bitmap, plus whether it carries real alpha.
    unsafe fn bits_of(hbm: HBITMAP) -> R<(i32, i32, Vec<u8>)> {
        let mut bm = BITMAP::default();
        GetObjectW(
            hbm.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut _),
        );
        let (w, h) = (bm.bmWidth, bm.bmHeight);
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut v = vec![0u8; (w * h * 4) as usize];
        let hdc = GetDC(None);
        GetDIBits(
            hdc,
            hbm,
            0,
            h as u32,
            Some(v.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, hdc);
        Ok((w, h, v))
    }

    /// Method 1: system image list, as reforge-shell does today.
    unsafe fn via_imagelist(path: &str) -> R<(i32, i32, Vec<u8>)> {
        let p = wide(path);
        let mut info = SHFILEINFOW::default();
        let list = SHGetFileInfoW(
            PCWSTR(p.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_SYSICONINDEX | SHGFI_SMALLICON,
        );
        let _ = DestroyIcon(info.hIcon);
        let icon = ImageList_GetIcon(
            HIMAGELIST(list as isize),
            info.iIcon & 0xffffff,
            IMAGE_LIST_DRAW_STYLE(1),
        );
        let mut ii = ICONINFO::default();
        GetIconInfo(icon, &mut ii)?;
        let r = bits_of(ii.hbmColor);
        let _ = DeleteObject(ii.hbmColor.into());
        let _ = DeleteObject(ii.hbmMask.into());
        let _ = DestroyIcon(icon);
        r
    }

    /// Method 2: same, but only from the extension (no real file).
    unsafe fn via_extension(name: &str) -> R<(i32, i32, Vec<u8>)> {
        let p = wide(name);
        let mut info = SHFILEINFOW::default();
        let list = SHGetFileInfoW(
            PCWSTR(p.as_ptr()),
            windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES,
        );
        let _ = DestroyIcon(info.hIcon);
        let icon = ImageList_GetIcon(
            HIMAGELIST(list as isize),
            info.iIcon & 0xffffff,
            IMAGE_LIST_DRAW_STYLE(1),
        );
        let mut ii = ICONINFO::default();
        GetIconInfo(icon, &mut ii)?;
        let r = bits_of(ii.hbmColor);
        let _ = DeleteObject(ii.hbmColor.into());
        let _ = DeleteObject(ii.hbmMask.into());
        let _ = DestroyIcon(icon);
        r
    }

    /// Method 3: the shell item image factory, which is what modern shell UI asks for.
    unsafe fn via_factory(path: &str, flags: SIIGBF) -> R<(i32, i32, Vec<u8>)> {
        let p = wide(path);
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(p.as_ptr()), None)?;
        let f: IShellItemImageFactory = item.cast()?;
        let hbm = f.GetImage(SIZE { cx: 16, cy: 16 }, flags)?;
        let r = bits_of(hbm);
        let _ = DeleteObject(hbm.into());
        r
    }

    /// Blend variants of a BGRA icon pixel over BG. Returns RGB.
    fn blend(variant: usize, px: &[u8]) -> [u8; 3] {
        let (b, g, r, a) = (px[0] as u32, px[1] as u32, px[2] as u32, px[3] as u32);
        let src = [r, g, b];
        let mut out = [0u8; 3];
        for k in 0..3 {
            let bg = BG[k] as u32;
            let s = src[k];
            out[k] = match variant {
                // the bitmap is premultiplied
                0 => (s + (bg * (255 - a) + 127) / 255).min(255) as u8,
                1 => (s + bg * (255 - a) / 255).min(255) as u8,
                2 => (s + ((bg * (255 - a) + 255) >> 8)).min(255) as u8,
                3 => (s + ((bg * (255 - a) + 128 + ((bg * (255 - a) + 128) >> 8)) >> 8)).min(255)
                    as u8,
                // the bitmap is straight alpha
                4 => ((s * a + bg * (255 - a) + 127) / 255) as u8,
                5 => ((s * a + bg * (255 - a)) / 255) as u8,
                _ => {
                    ((s * a + bg * (255 - a) + 128 + ((s * a + bg * (255 - a) + 128) >> 8)) >> 8)
                        as u8
                }
            };
        }
        out
    }
    const VARIANTS: [&str; 7] = [
        "premul, round",
        "premul, floor",
        "premul, +255>>8",
        "premul, div255 exact",
        "straight, round",
        "straight, floor",
        "straight, div255 exact",
    ];

    unsafe fn index_probe(path: &str) {
        let p = wide(path);
        for (label, flags) in [
            (
                "ICON|SYSICONINDEX|SMALLICON",
                SHGFI_ICON | SHGFI_SYSICONINDEX | SHGFI_SMALLICON,
            ),
            (
                "ICON|SYSICONINDEX|SMALLICON|OVERLAYINDEX",
                SHGFI_ICON | SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_OVERLAYINDEX,
            ),
            (
                "SYSICONINDEX|SMALLICON",
                SHGFI_SYSICONINDEX | SHGFI_SMALLICON,
            ),
        ] {
            let mut info = SHFILEINFOW::default();
            let list = SHGetFileInfoW(
                PCWSTR(p.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                flags,
            );
            let _ = DestroyIcon(info.hIcon);
            println!(
                "    {label:44} list {list:#x} iIcon {:#010x} (index {}, overlay {})",
                info.iIcon,
                info.iIcon & 0xffffff,
                (info.iIcon >> 24) & 0xff
            );
        }
    }

    /// Draw the system folder icon over BG into a 16x16 DIB with the given parameters and count
    /// differing pixels against the reference ghost icon (hidden `.git` row) at (x0, y0).
    unsafe fn ghost_trial(
        list: HIMAGELIST,
        index: i32,
        label: &str,
        rgb_fg: u32,
        style: u32,
        state: u32,
        frame: i32,
        refpx: &dyn Fn(usize, usize) -> [u8; 3],
        x0: usize,
        y0: usize,
    ) {
        let hdc = CreateCompatibleDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 16,
                biHeight: -16,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbm = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let old = SelectObject(hdc, hbm.into());
        std::slice::from_raw_parts_mut(bits as *mut u32, 256).fill(0x0019_1919);
        let params = IMAGELISTDRAWPARAMS {
            cbSize: std::mem::size_of::<IMAGELISTDRAWPARAMS>() as u32,
            himl: list,
            i: index,
            hdcDst: hdc,
            x: 0,
            y: 0,
            cx: 16,
            cy: 16,
            xBitmap: 0,
            yBitmap: 0,
            rgbBk: COLORREF(0xFFFF_FFFF),
            rgbFg: COLORREF(rgb_fg),
            fStyle: style,
            dwRop: 0,
            fState: state,
            Frame: frame as u32,
            crEffect: COLORREF(0),
        };
        let ok = ImageList_DrawIndirect(&params).as_bool();
        let px = std::slice::from_raw_parts(bits as *const u32, 256);
        let mut bad = 0;
        for y in 0..16 {
            for x in 0..16 {
                let v = px[y * 16 + x];
                if [(v >> 16) as u8, (v >> 8) as u8, v as u8] != refpx(x0 + x, y0 + y) {
                    bad += 1;
                }
            }
        }
        println!("    {label:70} ok={ok} differs in {bad} of 256");
        SelectObject(hdc, old);
        let _ = DeleteObject(hbm.into());
        let _ = DeleteDC(hdc);
    }

    pub fn run() -> R<()> {
        let reference = std::env::args()
            .nth(1)
            .ok_or("usage: icon-test <reference.png>")?;
        let mut reader = png::Decoder::new(BufReader::new(File::open(reference)?)).read_info()?;
        let mut buf = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf)?;
        let rw = info.width as usize;
        let refpx = |x: usize, y: usize| {
            [
                buf[(y * rw + x) * 4],
                buf[(y * rw + x) * 4 + 1],
                buf[(y * rw + x) * 4 + 2],
            ]
        };
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            println!("== ghost trials: folder icon vs reference hidden .git icon at (295,171)");
            {
                let p = wide("X:\\.Development\\Backups");
                let mut info = SHFILEINFOW::default();
                let list = SHGetFileInfoW(
                    PCWSTR(p.as_ptr()),
                    FILE_FLAGS_AND_ATTRIBUTES(0),
                    Some(&mut info),
                    std::mem::size_of::<SHFILEINFOW>() as u32,
                    SHGFI_ICON | SHGFI_SYSICONINDEX | SHGFI_SMALLICON,
                );
                let _ = DestroyIcon(info.hIcon);
                let l = HIMAGELIST(list as isize);
                let idx = info.iIcon & 0xffffff;
                const NONE: u32 = 0xFFFF_FFFF;
                const DEFAULT: u32 = 0xFF00_0000;
                for (fgname, fg) in [
                    ("fg NONE", NONE),
                    ("fg DEFAULT", DEFAULT),
                    ("fg 191919", 0x0019_1919),
                    ("fg black", 0),
                    ("fg white", 0x00FF_FFFF),
                ] {
                    for (stname, st) in [("TRANSPARENT|BLEND50", 1u32 | 4), ("TRANSPARENT", 1)] {
                        for (sname, state, frame) in [
                            ("no alpha", 0u32, 0i32),
                            ("ILS_ALPHA 127", 8, 127),
                            ("ILS_ALPHA 128", 8, 128),
                        ] {
                            ghost_trial(
                                l,
                                idx,
                                &format!("{fgname}, {stname}, {sname}"),
                                fg,
                                st,
                                state,
                                frame,
                                &refpx,
                                295,
                                171,
                            );
                        }
                    }
                }
            }
            let dir = "X:\\.Development\\";
            let files = [
                ("Backups", 295usize, 199usize),
                ("np-build-log.txt", 295, 591),
                ("ug-crash.ps1", 295, 619),
                ("NOTES.md", 295, 563),
            ];
            for (name, x0, y0) in files {
                println!("== {name} (reference icon at {x0},{y0})");
                let path = format!("{dir}{name}");
                index_probe(&path);
                let methods: Vec<(&str, R<(i32, i32, Vec<u8>)>)> = vec![
                    ("system image list, real file", via_imagelist(&path)),
                    ("system image list, extension only", via_extension(name)),
                    ("item factory ICONONLY", via_factory(&path, SIIGBF_ICONONLY)),
                    (
                        "item factory ICONONLY|BIGGERSIZEOK",
                        via_factory(&path, SIIGBF(SIIGBF_ICONONLY.0 | SIIGBF_BIGGERSIZEOK.0)),
                    ),
                    ("item factory default", via_factory(&path, SIIGBF(0))),
                ];
                for (label, res) in methods {
                    match res {
                        Err(e) => println!("  {label:36} error: {e}"),
                        Ok((w, h, bits)) => {
                            let mut line = format!("  {label:36} {w}x{h}:");
                            if w == 16 && h == 16 {
                                let mut best = (usize::MAX, 0);
                                for v in 0..VARIANTS.len() {
                                    let mut bad = 0;
                                    for y in 0..16 {
                                        for x in 0..16 {
                                            if blend(v, &bits[(y * 16 + x) * 4..][..4])
                                                != refpx(x0 + x, y0 + y)
                                            {
                                                bad += 1;
                                            }
                                        }
                                    }
                                    if bad < best.0 {
                                        best = (bad, v);
                                    }
                                }
                                line += &format!(
                                    " best formula '{}' differs in {} of 256",
                                    VARIANTS[best.1], best.0
                                );
                            } else {
                                line += " (not 16x16, skipped)";
                            }
                            println!("{line}");
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
