//! Read-only diagnostic data objects. Their payload is limited to the caller's scratch fixture.
use super::*;
use windows::{
    Win32::Foundation::{DV_E_FORMATETC, E_NOTIMPL, OLE_E_ADVISENOTSUPPORTED, S_OK},
    core::{BOOL, implement},
};

#[implement(IDataObject, Agile = false)]
struct MemoryData {
    formats: Vec<(u16, Vec<u8>)>,
    content: Option<u16>,
}
impl MemoryData_Impl {
    fn offered(&self, f: &FORMATETC) -> Option<&[u8]> {
        if f.dwAspect != DVASPECT_CONTENT.0 || f.lindex != -1 && Some(f.cfFormat) != self.content {
            return None;
        }
        if f.tymed & TYMED_HGLOBAL.0 as u32 == 0
            && !(Some(f.cfFormat) == self.content && f.tymed & TYMED_ISTREAM.0 as u32 != 0)
        {
            return None;
        }
        self.formats
            .iter()
            .find(|(id, _)| *id == f.cfFormat)
            .map(|(_, b)| b.as_slice())
    }
}
#[allow(non_snake_case)]
impl IDataObject_Impl for MemoryData_Impl {
    fn GetData(&self, f: *const FORMATETC) -> Result<STGMEDIUM> {
        // SAFETY: COM supplies a live descriptor for this synchronous query; null is rejected.
        let f = unsafe { f.as_ref() }.ok_or_else(|| Error::from(E_INVALIDARG))?;
        let bytes = self.offered(f).ok_or_else(|| Error::from(DV_E_FORMATETC))?;
        if Some(f.cfFormat) == self.content && f.tymed & TYMED_ISTREAM.0 as u32 != 0 {
            // SAFETY: stream copies the bounded in-memory fixture payload and owns its copy.
            let stream =
                unsafe { SHCreateMemStream(Some(bytes)) }.ok_or_else(|| Error::from(E_FAIL))?;
            return Ok(STGMEDIUM {
                tymed: TYMED_ISTREAM.0 as u32,
                u: STGMEDIUM_0 {
                    pstm: std::mem::ManuallyDrop::new(Some(stream)),
                },
                ..Default::default()
            });
        }
        // SAFETY: owned movable allocation sized for exactly the fixture bytes; ownership is
        // returned to the caller in STGMEDIUM, including proper release on lock failure.
        unsafe {
            let global = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1))?;
            let ptr = GlobalLock(global);
            if ptr.is_null() {
                let _ = GlobalFree(Some(global));
                return Err(E_FAIL.into());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
            let _ = GlobalUnlock(global);
            Ok(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: global },
                ..Default::default()
            })
        }
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
        // SAFETY: synchronous COM descriptor, null checked before reading.
        if unsafe { f.as_ref() }.is_some_and(|f| self.offered(f).is_some()) {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
        E_NOTIMPL
    }
    fn SetData(&self, _: *const FORMATETC, medium: *const STGMEDIUM, release: BOOL) -> Result<()> {
        if release.as_bool() && !medium.is_null() {
            // SAFETY: caller explicitly transfers the medium to us; release our owned shallow
            // copy exactly once. The input structure remains caller-owned, its handles do not.
            unsafe {
                let mut owned = std::ptr::read(medium);
                ReleaseStgMedium(&mut owned);
            }
        }
        Ok(())
    }
    fn EnumFormatEtc(&self, direction: u32) -> Result<IEnumFORMATETC> {
        if direction != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        let formats: Vec<_> = self
            .formats
            .iter()
            .map(|(id, _)| {
                let mut f = format(*id);
                if Some(*id) == self.content {
                    f.lindex = 0;
                    f.tymed |= TYMED_ISTREAM.0 as u32;
                }
                f
            })
            .collect();
        // SAFETY: shell enumerator copies these bounded format descriptors.
        unsafe { SHCreateStdEnumFmtEtc(&formats) }
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn DUnadvise(&self, _: u32) -> Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

/// Copies only a single native shell HGLOBAL format into an independent data object. Used to
/// prove CF_HDROP-only and CIDA-only clients, rather than relying on one format masking another.
pub fn only_format(paths: &[PathBuf], name: Option<PCWSTR>) -> Result<IDataObject> {
    let data = data_object(paths)?;
    // SAFETY: static registered name (or predefined CF_HDROP), live shell data and owned medium.
    unsafe {
        let id = name.map_or(15, |name| RegisterClipboardFormatW(name) as u16);
        let mut medium = data.GetData(&format(id))?;
        let result = if medium.tymed == TYMED_HGLOBAL.0 as u32 {
            let ptr = GlobalLock(medium.u.hGlobal);
            if ptr.is_null() {
                Err(E_FAIL.into())
            } else {
                let bytes =
                    std::slice::from_raw_parts(ptr.cast::<u8>(), GlobalSize(medium.u.hGlobal))
                        .to_vec();
                let _ = GlobalUnlock(medium.u.hGlobal);
                Ok(MemoryData {
                    formats: vec![(id, bytes)],
                    content: None,
                }
                .into())
            }
        } else {
            Err(E_FAIL.into())
        };
        ReleaseStgMedium(&mut medium);
        result
    }
}

pub fn virtual_file(name: &str, payload: &[u8]) -> Result<IDataObject> {
    let mut descriptor = FILEGROUPDESCRIPTORW {
        cItems: 1,
        ..Default::default()
    };
    let encoded = wide(name);
    if encoded.len() > 260 || name.contains(['\\', '/', '\0']) {
        return Err(E_INVALIDARG.into());
    }
    descriptor.fgd[0].dwFlags = (FD_ATTRIBUTES.0 | FD_FILESIZE.0) as u32;
    descriptor.fgd[0].dwFileAttributes = 0x80;
    descriptor.fgd[0].nFileSizeLow = payload.len() as u32;
    // SAFETY: packed descriptor field is accessed via an unaligned raw write, and the complete
    // initialized repr(C) descriptor is copied as bytes for the standard shell HGLOBAL format.
    let bytes = unsafe {
        std::ptr::addr_of_mut!(descriptor.fgd[0].cFileName)
            .cast::<u8>()
            .copy_from_nonoverlapping(encoded.as_ptr().cast::<u8>(), encoded.len() * 2);
        std::slice::from_raw_parts(
            (&descriptor as *const FILEGROUPDESCRIPTORW).cast::<u8>(),
            std::mem::size_of::<FILEGROUPDESCRIPTORW>(),
        )
        .to_vec()
    };
    // SAFETY: static standard format names, registered on the initialized UI STA.
    let (group, content) = unsafe {
        (
            RegisterClipboardFormatW(w!("FileGroupDescriptorW")) as u16,
            RegisterClipboardFormatW(w!("FileContents")) as u16,
        )
    };
    Ok(MemoryData {
        formats: vec![(group, bytes), (content, payload.to_vec())],
        content: Some(content),
    }
    .into())
}
