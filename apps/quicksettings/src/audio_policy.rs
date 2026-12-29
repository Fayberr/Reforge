//! Default audio output switching through the Windows `IPolicyConfig` COM interface.
//!
//! `IPolicyConfig` has no public header. It is the interface the Sound control panel uses, and the
//! vtable layout below is the one every audio switcher relies on: `IUnknown` (3 slots), then
//! `GetMixFormat`, `GetDeviceFormat`, `ResetDeviceFormat`, `SetDeviceFormat`,
//! `GetProcessingPeriod`, `SetProcessingPeriod`, `GetShareMode`, `SetShareMode`,
//! `GetPropertyValue`, `SetPropertyValue`, `SetDefaultEndpoint`, `SetEndpointVisibility`.
//! [`probe`] only checks that Windows still hands out this exact interface and changes nothing.

use std::ffi::c_void;

use windows::{
    Win32::System::Com::{CLSCTX_ALL, CoCreateInstance},
    core::{GUID, HRESULT, IUnknown, Interface, PCWSTR},
};

const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
const SLOT_SET_DEFAULT_ENDPOINT: usize = 13;
/// `eConsole`, `eMultimedia`, `eCommunications`.
const ROLES: [i32; 3] = [0, 1, 2];

type SetDefaultEndpointFn =
    unsafe extern "system" fn(this: *mut c_void, device_id: PCWSTR, role: i32) -> HRESULT;

/// An owned `IPolicyConfig` reference (released through `IUnknown` on drop).
struct PolicyConfig(IUnknown);

impl PolicyConfig {
    fn create() -> Result<Self, String> {
        // SAFETY: creates the in-process PolicyConfig class on this COM-initialized thread.
        let unknown: IUnknown = unsafe { CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL) }
            .map_err(|e| format!("PolicyConfig nicht verfügbar: {e}"))?;
        let mut raw: *mut c_void = std::ptr::null_mut();
        // SAFETY: `raw` is a valid out pointer for one interface pointer.
        unsafe { unknown.query(&IID_IPOLICY_CONFIG, &mut raw) }
            .ok()
            .map_err(|e| format!("IPolicyConfig nicht verfügbar: {e}"))?;
        if raw.is_null() {
            return Err("IPolicyConfig nicht verfügbar".to_string());
        }
        // SAFETY: a successful QueryInterface returned one owned reference in `raw`.
        Ok(Self(unsafe { IUnknown::from_raw(raw) }))
    }

    fn set_default(&self, device_id: &[u16], role: i32) -> Result<(), String> {
        let this = self.0.as_raw();
        // SAFETY: `this` is a live IPolicyConfig pointer, so its first word is the vtable, which
        // holds at least `SLOT_SET_DEFAULT_ENDPOINT + 1` function pointers of this layout.
        let method: SetDefaultEndpointFn = unsafe {
            let vtable = *this.cast::<*const *const c_void>();
            std::mem::transmute::<*const c_void, SetDefaultEndpointFn>(
                *vtable.add(SLOT_SET_DEFAULT_ENDPOINT),
            )
        };
        // SAFETY: `device_id` is NUL-terminated and outlives the synchronous call.
        unsafe { method(this, PCWSTR(device_id.as_ptr()), role) }
            .ok()
            .map_err(|e| format!("Gerätewechsel fehlgeschlagen: {e}"))
    }
}

/// Check that the interface exists on this Windows build. Changes nothing.
pub fn probe() -> Result<(), String> {
    PolicyConfig::create().map(|_| ())
}

/// Make `device_id` (an `IMMDevice` endpoint id) the default output for all three roles.
/// This changes a real system setting: never call it in dry-run mode.
pub fn set_default_endpoint(device_id: &str) -> Result<(), String> {
    let policy = PolicyConfig::create()?;
    let wide: Vec<u16> = device_id.encode_utf16().chain(Some(0)).collect();
    for role in ROLES {
        policy.set_default(&wide, role)?;
    }
    Ok(())
}
