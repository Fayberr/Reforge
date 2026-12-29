//! Thread-local owned DirectWrite interfaces. They never cross a COM apartment boundary.
use std::cell::RefCell;
use windows::{
    Win32::Graphics::DirectWrite::*,
    core::{Interface, Result},
};

thread_local! {
    static FACTORY: RefCell<Option<IDWriteFactory>> = const { RefCell::new(None) };
    static COLLECTION: RefCell<Option<IDWriteFontCollection>> = const { RefCell::new(None) };
}

pub(super) fn factory() -> Result<IDWriteFactory> {
    FACTORY.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            // SAFETY: returns an owned system factory, retained and used on this thread only.
            *slot = Some(unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? });
        }
        Ok(slot.as_ref().expect("initialized factory").clone())
    })
}

pub(super) fn collection() -> Result<IDWriteFontCollection> {
    COLLECTION.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            let factory: IDWriteFactory6 = factory()?.cast()?;
            // SAFETY: an owned system collection is retained and used on this thread only.
            *slot = Some(unsafe {
                factory
                    .GetSystemFontCollection(false, DWRITE_FONT_FAMILY_MODEL_TYPOGRAPHIC)?
                    .cast()?
            });
        }
        Ok(slot.as_ref().expect("initialized collection").clone())
    })
}
