//! Validated, owned PIDL bytes. No shell allocation or COM pointer crosses threads.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemId {
    words: Vec<u16>,
    bytes: usize,
}

impl ItemId {
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 2 || bytes.len() > 1024 * 1024 {
            return None;
        }
        let mut at = 0;
        loop {
            let size = u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?) as usize;
            if size == 0 {
                if at + 2 != bytes.len() {
                    return None;
                }
                break;
            }
            if size < 2 {
                return None;
            }
            at = at.checked_add(size)?;
        }
        let words = bytes
            .chunks(2)
            .map(|p| u16::from_le_bytes([p[0], *p.get(1).unwrap_or(&0)]))
            .collect();
        Some(Self {
            words,
            bytes: bytes.len(),
        })
    }

    pub fn decode(s: &str) -> Option<Self> {
        let hex = s.strip_prefix("pidl:")?;
        if hex.len() % 2 != 0 || hex.len() > 2 * 1024 * 1024 {
            return None;
        }
        let bytes = hex
            .as_bytes()
            .chunks(2)
            .map(|p| {
                Some((p[0] as char).to_digit(16)? as u8 * 16 + (p[1] as char).to_digit(16)? as u8)
            })
            .collect::<Option<Vec<_>>>()?;
        Self::from_bytes(&bytes)
    }

    pub fn encode(&self) -> String {
        use std::fmt::Write;
        let mut s = String::with_capacity(5 + self.bytes * 2);
        s.push_str("pidl:");
        for i in 0..self.bytes {
            let b = (self.words[i / 2] >> ((i % 2) * 8)) as u8;
            let _ = write!(s, "{b:02x}");
        }
        s
    }

    #[cfg(windows)]
    pub(crate) fn as_ptr(&self) -> *const windows::Win32::UI::Shell::Common::ITEMIDLIST {
        self.words.as_ptr().cast()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligned_and_odd_length_ids_round_trip() {
        for bytes in [&[0, 0][..], &[3, 0, 42, 0, 0], &[4, 0, 1, 2, 3, 0, 7, 0, 0]] {
            let id = ItemId::from_bytes(bytes).unwrap();
            assert_eq!(ItemId::decode(&id.encode()), Some(id));
        }
    }

    #[test]
    fn malformed_ids_are_rejected_before_win32() {
        for s in [
            "pidl:",
            "pidl:0",
            "pidl:xx",
            "pidl:01000000",
            "pidl:040001",
            "pidl:00000000",
            "pidl:ffff0000",
        ] {
            assert!(ItemId::decode(s).is_none(), "{s}");
        }
    }
}
