//! Read-only shell image variants for the isolated icon experiment.
use windows::{
    Win32::{
        Foundation::SIZE,
        Graphics::Gdi::*,
        Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{Interface, PCWSTR},
};

pub fn variants(path: &str, hdc: HDC) -> Vec<(&'static str, Vec<u32>)> {
    let mut result = Vec::new();
    let path: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    // SAFETY: all shell outputs are owned; every returned icon and bitmap is released locally.
    // The UTF-16 input and correctly sized output storage stay live throughout each call.
    unsafe {
        let mut info = SHFILEINFOW::default();
        if SHGetFileInfoW(
            PCWSTR(path.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_SMALLICON,
        ) != 0
        {
            let mut ii = ICONINFO::default();
            if GetIconInfo(info.hIcon, &mut ii).is_ok() {
                if let Some(p) = bitmap(ii.hbmColor, hdc) {
                    result.push(("SHGetFileInfo", p));
                }
                let _ = DeleteObject(ii.hbmColor.into());
                let _ = DeleteObject(ii.hbmMask.into());
            }
            if let Ok(wic) = windows::Win32::System::Com::CoCreateInstance::<
                _,
                windows::Win32::Graphics::Imaging::IWICImagingFactory,
            >(
                &windows::Win32::Graphics::Imaging::CLSID_WICImagingFactory,
                None,
                windows::Win32::System::Com::CLSCTX_INPROC_SERVER,
            ) && let Ok(bitmap) = wic.CreateBitmapFromHICON(info.hIcon)
            {
                let mut pixels = vec![0u8; 1024];
                if bitmap.CopyPixels(std::ptr::null(), 64, &mut pixels).is_ok() {
                    result.push((
                        "WIC-HICON",
                        pixels
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|p| u32::from_le_bytes(*p))
                            .collect(),
                    ));
                }
            }
            let _ = DestroyIcon(info.hIcon);
        }
        if let Ok(item) =
            SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(path.as_ptr()), None)
            && let Ok(factory) = item.cast::<IShellItemImageFactory>()
        {
            for (name, flags) in [
                ("ImageFactory", SIIGBF_ICONONLY),
                ("ImageFactory-bigger", SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK),
            ] {
                if let Ok(handle) = factory.GetImage(SIZE { cx: 16, cy: 16 }, flags) {
                    if let Some(p) = bitmap(handle, hdc) {
                        result.push((name, p));
                    }
                    let _ = DeleteObject(handle.into());
                }
            }
        }
    }
    result
}

unsafe fn bitmap(handle: HBITMAP, hdc: HDC) -> Option<Vec<u32>> {
    let mut info = BITMAPINFO {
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
    let mut pixels = vec![0u32; 256];
    // SAFETY: the live bitmap is read into exactly 16 rows of 16 four-byte pixels.
    let rows = unsafe {
        GetDIBits(
            hdc,
            handle,
            0,
            16,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    (rows == 16).then_some(pixels)
}

/// Draw only into the supplied owned measurement DC, never a desktop window.
pub fn draw_variant(
    list: windows::Win32::UI::Controls::HIMAGELIST,
    index: i32,
    dc: HDC,
    mode: usize,
) {
    use windows::Win32::UI::Controls::*;
    // SAFETY: the caller holds a live shell image list and its own memory DC throughout the call.
    unsafe {
        if mode == 0 {
            let _ = ImageList_Draw(list, index, dc, 24, 16, ILD_TRANSPARENT);
        } else {
            let (style, state, frame) = match mode {
                1 => (ILD_TRANSPARENT, ILS_NORMAL, 0),
                2 => (ILD_TRANSPARENT | ILD_PRESERVEALPHA, ILS_NORMAL, 0),
                3 => (ILD_TRANSPARENT | ILD_BLEND50, ILS_NORMAL, 0),
                _ => (ILD_TRANSPARENT, ILS_ALPHA, 255),
            };
            let params = IMAGELISTDRAWPARAMS {
                cbSize: std::mem::size_of::<IMAGELISTDRAWPARAMS>() as u32,
                himl: list,
                i: index,
                hdcDst: dc,
                x: 24,
                y: 16,
                cx: 16,
                cy: 16,
                rgbBk: windows::Win32::Foundation::COLORREF(0xffffffff),
                rgbFg: windows::Win32::Foundation::COLORREF(0xffffffff),
                fStyle: style.0,
                fState: state,
                Frame: frame,
                ..Default::default()
            };
            let _ = ImageList_DrawIndirect(&params);
        }
        let _ = GdiFlush();
    }
}
