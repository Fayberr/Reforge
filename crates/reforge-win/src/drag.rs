//! Pointer metrics and drag bitmap allocation, with no filesystem or shell queries.
use windows::{
    Win32::{
        Foundation::{COLORREF, E_INVALIDARG, HWND, POINT, SIZE},
        Graphics::Gdi::*,
        UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXDRAG, SM_CYDRAG},
    },
    core::{Error, Result},
};

pub fn threshold() -> (i32, i32) {
    // SAFETY: system metric queries take no pointers and have no preconditions.
    unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) }
}

pub fn client_point(hwnd: HWND, mut p: POINT) -> POINT {
    // SAFETY: local point and live caller-owned window.
    unsafe {
        let _ = ScreenToClient(hwnd, &mut p);
    }
    p
}

/// Separate bitmap owned by the caller until handed to the shell drag-image helper.
pub struct Image(HBITMAP, SIZE, POINT, COLORREF);
impl Image {
    pub fn new(width: i32, height: i32, pixels: &[u32], hotspot: POINT) -> Result<Self> {
        if width <= 0 || height <= 0 || width as usize * height as usize != pixels.len() {
            return Err(E_INVALIDARG.into());
        }
        let info = BITMAPINFO {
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
        let mut bits = std::ptr::null_mut();
        // SAFETY: initialized bitmap header, writable out pointer; DIB owns exactly the supplied
        // dimensions. Copy length is validated above. The bitmap is released exactly once.
        unsafe {
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            if bits.is_null() {
                let _ = DeleteObject(bitmap.into());
                return Err(Error::from_thread());
            }
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u32>(), pixels.len());
            Ok(Self(
                bitmap,
                SIZE {
                    cx: width,
                    cy: height,
                },
                hotspot,
                COLORREF(0x00ff00ff),
            ))
        }
    }
}
impl Drop for Image {
    fn drop(&mut self) {
        // SAFETY: releases the unselected DIB allocated by Image::new, if not transferred.
        unsafe {
            if !self.0.is_invalid() {
                let _ = DeleteObject(self.0.into());
            }
        }
    }
}

impl Image {
    /// Attaches cached, unpremultiplied pixels to a shell data object. On success the drag
    /// manager owns the DIB; failure leaves this RAII object responsible for releasing it.
    pub fn attach(mut self, data: &windows::Win32::System::Com::IDataObject) -> Result<()> {
        use windows::{
            Win32::{System::Com::*, UI::Shell::*},
            core::Interface,
        };
        // SAFETY: shell helper is created on the caller's OLE STA. Bitmap is live, unselected,
        // and transferred only after successful initialization. No reference text is bundled.
        unsafe {
            let helper: IDragSourceHelper = CoCreateInstance(
                &windows::core::GUID::from_u128(0x4657278a_411b_11d2_839a_00c04fd918d0),
                None,
                CLSCTX_INPROC_SERVER,
            )?;
            if let Ok(helper2) = helper.cast::<IDragSourceHelper2>() {
                let _ = helper2.SetFlags(DSH_ALLOWDROPDESCRIPTIONTEXT.0 as u32);
            }
            helper.InitializeFromBitmap(
                &SHDRAGIMAGE {
                    sizeDragImage: self.1,
                    ptOffset: self.2,
                    hbmpDragImage: self.0,
                    crColorKey: self.3,
                },
                data,
            )?;
            self.0 = HBITMAP::default();
        }
        Ok(())
    }
}

pub fn screen_point(hwnd: HWND, mut p: POINT) -> POINT {
    // SAFETY: local point and live caller-owned window.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut p);
    }
    p
}
