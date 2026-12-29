//! The shell's own "New" menu: the entries Explorer offers under "Neu" (folder, shortcut and every
//! file type registered with a `ShellNew` key, such as a text document or a ZIP folder). Names,
//! order and icons come from the NewMenu shell object, so the list follows the system, its
//! language and the programs that are installed. Nothing here is bundled or translated by us.
use std::path::Path;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, WPARAM},
        Graphics::Gdi::{
            BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateCompatibleDC,
            DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDIBits, GetObjectW, HBITMAP, HGDIOBJ,
        },
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::{
            Shell::{
                CLSID_NewMenu, CMF_NORMAL, CMIC_MASK_PTINVOKE, CMINVOKECOMMANDINFOEX, IContextMenu,
                IContextMenu2, IShellExtInit, SEE_MASK_UNICODE, SHParseDisplayName,
            },
            WindowsAndMessaging::{
                CreateIconIndirect, CreatePopupMenu, DestroyMenu, GetMenuItemCount,
                GetMenuItemInfoW, GetSubMenu, HICON, ICONINFO, MENUITEMINFOW, MFT_SEPARATOR,
                MIIM_BITMAP, MIIM_FTYPE, MIIM_ID, MIIM_STATE, MIIM_STRING, SW_SHOWNORMAL,
                WM_INITMENUPOPUP,
            },
        },
    },
    core::{PCSTR, PCWSTR, PWSTR, Result},
};

/// First command id handed to the shell object; entry ids are offsets from it.
const ID_FIRST: u32 = 1;
const ID_LAST: u32 = 0x7fff;

/// One row of the New menu.
#[derive(Clone, Debug)]
pub struct NewMenuItem {
    /// Command offset to pass to [`invoke`]. Meaningless for separators.
    pub offset: u32,
    pub label: String,
    pub separator: bool,
    pub enabled: bool,
    /// The row's icon as straight-alpha BGRA pixels, when the shell supplied one.
    pub icon: Option<IconPixels>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconPixels {
    pub width: i32,
    pub height: i32,
    /// `width * height * 4` bytes, B G R A, top row first, alpha not premultiplied.
    pub bgra: Vec<u8>,
}

impl IconPixels {
    /// An `HICON` made from these pixels. The caller owns it and must `DestroyIcon` it.
    pub fn to_hicon(&self) -> Result<HICON> {
        let color_info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: self.width,
                biHeight: -self.height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        // SAFETY: a 32 bit top-down DIB section of the stated size; `bits` receives its pixels.
        let color = unsafe {
            windows::Win32::Graphics::Gdi::CreateDIBSection(
                None,
                &color_info,
                DIB_RGB_COLORS,
                &mut bits,
                None,
                0,
            )?
        };
        if bits.is_null() {
            // SAFETY: `color` is the bitmap created just above.
            unsafe {
                let _ = DeleteObject(HGDIOBJ(color.0));
            }
            return Err(windows::core::Error::from_hresult(
                windows::Win32::Foundation::E_FAIL,
            ));
        }
        // SAFETY: the section holds width*height*4 bytes and `bgra` has exactly that many.
        unsafe {
            std::ptr::copy_nonoverlapping(self.bgra.as_ptr(), bits.cast::<u8>(), self.bgra.len());
        }
        // SAFETY: a 1 bit mask of the same size; its contents are ignored for alpha icons.
        let mask = unsafe { CreateBitmap(self.width, self.height, 1, 1, None) };
        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        // SAFETY: both bitmaps are live; CreateIconIndirect copies them, so they are freed after.
        let icon = unsafe { CreateIconIndirect(&info) };
        // SAFETY: deleting the two bitmaps created in this function.
        unsafe {
            let _ = DeleteObject(HGDIOBJ(color.0));
            let _ = DeleteObject(HGDIOBJ(mask.0));
        }
        icon
    }
}

/// Reads a menu bitmap (premultiplied alpha, as Explorer's menus use) into straight BGRA pixels.
fn read_bitmap(bitmap: HBITMAP) -> Option<IconPixels> {
    let mut info = BITMAP::default();
    // SAFETY: `info` is a live BITMAP of the stated size.
    let got = unsafe {
        GetObjectW(
            HGDIOBJ(bitmap.0),
            size_of::<BITMAP>() as i32,
            Some((&raw mut info).cast()),
        )
    };
    if got == 0 || info.bmWidth <= 0 || info.bmHeight <= 0 || info.bmWidth > 256 {
        return None;
    }
    let (w, h) = (info.bmWidth, info.bmHeight.abs());
    let mut header = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    // SAFETY: a memory DC is only used to read the bitmap; the buffer has w*h*4 bytes.
    let rows = unsafe {
        let dc = CreateCompatibleDC(None);
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            h as u32,
            Some(bgra.as_mut_ptr().cast()),
            &mut header,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        rows
    };
    if rows == 0 {
        return None;
    }
    let has_alpha = bgra.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
    if !has_alpha {
        // A bitmap without an alpha channel: opaque.
        for p in bgra.as_chunks_mut::<4>().0.iter_mut() {
            p[3] = 255;
        }
    } else {
        crate::alpha::unpremultiply(&mut bgra);
    }
    Some(IconPixels {
        width: w,
        height: h,
        bgra,
    })
}

fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// The NewMenu object initialized for `folder`, plus a popup menu it has filled.
struct Filled {
    menu: IContextMenu,
    hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU,
    /// The menu whose rows are the New items: the object's "Neu" submenu, once it is populated.
    items: windows::Win32::UI::WindowsAndMessaging::HMENU,
}
impl Drop for Filled {
    fn drop(&mut self) {
        // SAFETY: destroys the popup menu created in `fill`, on the thread that made it.
        unsafe {
            let _ = DestroyMenu(self.hmenu);
        }
    }
}

fn fill(folder: &Path) -> Result<Filled> {
    let path = wide(folder);
    let mut pidl = std::ptr::null_mut();
    // SAFETY: `path` is a live null-terminated string; the returned pidl is freed below.
    unsafe { SHParseDisplayName(PCWSTR(path.as_ptr()), None, &mut pidl, 0, None)? };
    let result = (|| -> Result<Filled> {
        // SAFETY: COM is initialized on the calling UI thread; the shell object lives in-process.
        let menu: IContextMenu =
            unsafe { CoCreateInstance(&CLSID_NewMenu, None, CLSCTX_INPROC_SERVER)? };
        let init: IShellExtInit = windows::core::Interface::cast(&menu)?;
        // SAFETY: `pidl` is the folder's absolute item id list, valid for this call.
        unsafe { init.Initialize(Some(pidl), None, None)? };
        // SAFETY: a fresh popup menu the shell object fills with its commands.
        let hmenu = unsafe { CreatePopupMenu()? };
        let filled = Filled {
            menu,
            hmenu,
            items: hmenu,
        };
        // SAFETY: `hmenu` is the live popup menu above; ids stay within [ID_FIRST, ID_LAST].
        unsafe {
            filled
                .menu
                .QueryContextMenu(filled.hmenu, 0, ID_FIRST, ID_LAST, CMF_NORMAL)
                .ok()?
        };
        let mut filled = filled;
        // The object adds one "Neu" row with a submenu that it fills when the menu opens, so
        // tell it the submenu is about to be shown, like a real menu loop would.
        // SAFETY: position 0 of the live popup menu; the handle is owned by that menu.
        let sub = unsafe { GetSubMenu(filled.hmenu, 0) };
        if !sub.is_invalid() {
            if let Ok(menu2) = windows::core::Interface::cast::<IContextMenu2>(&filled.menu) {
                // SAFETY: WM_INITMENUPOPUP carries the submenu handle in wParam.
                let _ = unsafe {
                    menu2.HandleMenuMsg(WM_INITMENUPOPUP, WPARAM(sub.0 as usize), LPARAM(0))
                };
            }
            filled.items = sub;
        }
        Ok(filled)
    })();
    // SAFETY: the pidl was allocated by SHParseDisplayName and is no longer needed.
    unsafe { CoTaskMemFree(Some(pidl.cast())) };
    result
}

/// The rows of the New menu for `folder`, in the order Explorer shows them.
pub fn list(folder: &Path) -> Result<Vec<NewMenuItem>> {
    let filled = fill(folder)?;
    // SAFETY: `hmenu` is the live menu owned by `filled`.
    let count = unsafe { GetMenuItemCount(Some(filled.items)) };
    let mut items = Vec::new();
    for index in 0..count.max(0) as u32 {
        let mut text = [0u16; 260];
        let mut info = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_ID | MIIM_STRING | MIIM_FTYPE | MIIM_STATE | MIIM_BITMAP,
            dwTypeData: PWSTR(text.as_mut_ptr()),
            cch: text.len() as u32 - 1,
            ..Default::default()
        };
        // SAFETY: `info` and the text buffer are live for the call; `index` is a valid position.
        if unsafe { GetMenuItemInfoW(filled.items, index, true, &mut info) }.is_err() {
            continue;
        }
        let separator = info.fType.0 & MFT_SEPARATOR.0 != 0;
        let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        let icon = if info.hbmpItem.is_invalid() || info.hbmpItem.0 as usize <= 16 {
            None
        } else {
            read_bitmap(info.hbmpItem)
        };
        items.push(NewMenuItem {
            offset: info.wID.saturating_sub(ID_FIRST),
            label: String::from_utf16_lossy(&text[..end]),
            separator,
            enabled: info.fState.0 & 0x3 == 0,
            icon,
        });
    }
    Ok(items)
}

/// Creates the New item at `offset` in `folder`, exactly as Explorer's own New menu does.
/// Entries that need a program (the shortcut wizard) show their own window, owned by `owner`.
pub fn invoke(folder: &Path, offset: u32, owner: HWND) -> Result<()> {
    let filled = fill(folder)?;
    let info = CMINVOKECOMMANDINFOEX {
        cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
        fMask: SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE,
        hwnd: owner,
        lpVerb: PCSTR(offset as usize as *const u8),
        lpVerbW: PCWSTR(offset as usize as *const u16),
        nShow: SW_SHOWNORMAL.0,
        ptInvoke: POINT::default(),
        ..Default::default()
    };
    // SAFETY: the verb fields carry a command offset in the low word (MAKEINTRESOURCE style),
    // which is how the shell's own callers address a command by number.
    unsafe {
        filled.menu.InvokeCommand(
            (&raw const info).cast::<windows::Win32::UI::Shell::CMINVOKECOMMANDINFO>(),
        )
    }
}
