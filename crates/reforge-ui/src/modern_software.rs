//! One process-wide software target, initialized by background warm-up when available.
//! The lock covers BindDC, all state changes, BeginDraw/EndDraw and the pixel readback.
use super::Software;
use std::sync::{Mutex, MutexGuard};
use windows::core::Result;

pub(super) struct Shared(pub(super) Software);
// SAFETY: Software is created exclusively from a MULTI_THREADED Direct2D factory, whose derived
// resources may be used on any thread. Its interfaces never leave this private mutex guard.
// A complete stateful operation, including the owned DC's lifetime, is serialized by the mutex.
unsafe impl Send for Shared {}
static SOFTWARE: Mutex<Option<Shared>> = Mutex::new(None);

pub(super) fn acquire() -> Result<MutexGuard<'static, Option<Shared>>> {
    let mut slot = SOFTWARE
        .lock()
        .map_err(|_| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
    if slot.is_none() {
        *slot = Some(Shared(Software::new()?));
    }
    Ok(slot)
}

/// Drop the cached target now, while the process is still fully alive (used by the explicit shutdown
/// in `lifetime::release`). The next draw simply creates a fresh one.
pub(super) fn release() {
    if let Ok(mut slot) = SOFTWARE.lock() {
        let old = slot.take();
        drop(old);
    }
}
