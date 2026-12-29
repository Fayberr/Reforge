//! Single-instance handoff over `WM_COPYDATA`.
//!
//! When a second process starts while a window of the same Win32 class already exists on the
//! caller's desktop, it sends a short UTF-16 payload (such as a path or command) to the running
//! window and exits once the receiver acknowledges it with `LRESULT(1)`.

/// Longest accepted payload in UTF-16 code units.
pub const MAX_UNITS: usize = 4096;

/// Milliseconds a second process waits for the running window before assuming it is hung.
pub const FORWARD_TIMEOUT_MS: u32 = 2000;

/// Encode a UTF-8 string into bounded UTF-16 units, or `None` if it exceeds `MAX_UNITS`.
pub fn encode_payload(payload: &str) -> Option<Vec<u16>> {
    let units: Vec<u16> = payload.encode_utf16().collect();
    (units.len() <= MAX_UNITS).then_some(units)
}

/// Validate raw `COPYDATASTRUCT` byte count and decode a UTF-16 payload.
pub fn decode_payload(units: &[u16]) -> Option<String> {
    if units.len() > MAX_UNITS {
        return None;
    }
    if units.is_empty() {
        return Some(String::new());
    }
    String::from_utf16(units).ok()
}

#[cfg(windows)]
mod native {
    use windows::{
        Win32::{
            Foundation::{LPARAM, WPARAM},
            System::DataExchange::COPYDATASTRUCT,
            UI::WindowsAndMessaging::{
                AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, SMTO_ABORTIFHUNG,
                SMTO_BLOCK, SendMessageTimeoutW, WM_COPYDATA,
            },
        },
        core::PCWSTR,
    };

    use super::{FORWARD_TIMEOUT_MS, MAX_UNITS, decode_payload, encode_payload};

    /// Hand `payload` to a running window of `class_name` on the caller's desktop.
    ///
    /// Returns `true` when the running window accepted the message (replied `1`), in which case
    /// the caller should exit immediately. Returns `false` when no such window exists, the payload
    /// exceeds `MAX_UNITS`, or the window does not answer within `FORWARD_TIMEOUT_MS`.
    pub fn forward(class_name: &str, magic: usize, payload: &str) -> bool {
        let mut class_wide: Vec<u16> = class_name.encode_utf16().collect();
        class_wide.push(0);
        // SAFETY: `class_wide` is null-terminated and lives across the lookup on this desktop.
        let Ok(target) = (unsafe { FindWindowW(PCWSTR(class_wide.as_ptr()), None) }) else {
            return false;
        };
        let Some(text) = encode_payload(payload) else {
            return false;
        };
        let cds = COPYDATASTRUCT {
            dwData: magic,
            cbData: (text.len() * 2) as u32,
            lpData: if text.is_empty() {
                std::ptr::null_mut()
            } else {
                text.as_ptr() as *mut _
            },
        };
        let mut pid = 0u32;
        let mut result = 0usize;
        // SAFETY: `cds` and `text` outlive the synchronous send; `SendMessageTimeoutW` marshals
        // `WM_COPYDATA` across processes and the caller grants foreground focus first.
        unsafe {
            GetWindowThreadProcessId(target, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
            let sent = SendMessageTimeoutW(
                target,
                WM_COPYDATA,
                WPARAM(0),
                LPARAM(&cds as *const _ as isize),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                FORWARD_TIMEOUT_MS,
                Some(&mut result),
            );
            sent.0 != 0 && result == 1
        }
    }

    /// Decode a `WM_COPYDATA` payload stamped with `magic`.
    ///
    /// Returns `Some("")` when the sender passed an empty payload (meaning "just activate"), and
    /// `None` when the message belongs to someone else or carries malformed or oversized data.
    pub fn parse_message(lp: LPARAM, magic: usize) -> Option<String> {
        if lp.0 == 0 {
            return None;
        }
        // SAFETY: for `WM_COPYDATA`, Windows guarantees `lp` points at a valid `COPYDATASTRUCT`
        // for the duration of the message, with `cbData` readable bytes at `lpData`.
        let cds = unsafe { &*(lp.0 as *const COPYDATASTRUCT) };
        if cds.dwData != magic
            || !(cds.cbData as usize).is_multiple_of(2)
            || cds.cbData as usize > MAX_UNITS * 2
        {
            return None;
        }
        if cds.cbData == 0 {
            return Some(String::new());
        }
        if cds.lpData.is_null() {
            return None;
        }
        // SAFETY: length and alignment were checked above.
        let units = unsafe {
            std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2)
        };
        decode_payload(units)
    }
}

#[cfg(windows)]
pub use native::{forward, parse_message};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_round_trip_and_bounds() {
        let empty = encode_payload("").expect("empty");
        assert!(empty.is_empty());
        assert_eq!(decode_payload(&empty).as_deref(), Some(""));

        let text = "C:\\Users\\derfa\\Bildschirmfotos\\test.png";
        let units = encode_payload(text).expect("utf16");
        assert_eq!(decode_payload(&units).as_deref(), Some(text));

        let too_long = "a".repeat(MAX_UNITS + 1);
        assert!(encode_payload(&too_long).is_none());
        let over = vec![b'a' as u16; MAX_UNITS + 1];
        assert!(decode_payload(&over).is_none());
        // Lone surrogate is rejected cleanly.
        assert!(decode_payload(&[0xD800]).is_none());
    }
}
