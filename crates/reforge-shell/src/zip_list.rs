//! Listing a .zip file without decompressing anything.
//!
//! The end record points at the central directory, which holds every name, size and DOS
//! timestamp. Zip64 and encrypted archives list what the 32 bit fields hold; a damaged archive
//! lists nothing. Portable so the parser is unit tested on the host.

use std::io::{Read, Seek, SeekFrom};

/// One entry of a .zip file's central directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZipEntry {
    /// Path inside the archive with `\\` separators, no trailing separator.
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    /// Last write time as a FILETIME (the DOS timestamp is local time and is taken as stored).
    pub modified: u64,
}

/// All entries of the archive `file` holds.
pub fn list(file: &mut (impl Read + Seek)) -> Vec<ZipEntry> {
    let Ok(len) = file.seek(SeekFrom::End(0)) else {
        return Vec::new();
    };
    let tail_len = len.min(66_000);
    let mut tail = vec![0u8; tail_len as usize];
    if file.seek(SeekFrom::Start(len - tail_len)).is_err() || file.read_exact(&mut tail).is_err() {
        return Vec::new();
    }
    let Some(eocd) = tail.windows(4).rposition(|w| w == [0x50, 0x4b, 0x05, 0x06]) else {
        return Vec::new();
    };
    let rec = &tail[eocd..];
    if rec.len() < 22 {
        return Vec::new();
    }
    let count = u16::from_le_bytes([rec[10], rec[11]]) as usize;
    let dir_size = u64::from(u32::from_le_bytes([rec[12], rec[13], rec[14], rec[15]]));
    let dir_at = u64::from(u32::from_le_bytes([rec[16], rec[17], rec[18], rec[19]]));
    if dir_size > 64 * 1024 * 1024 || dir_at + dir_size > len {
        return Vec::new();
    }
    let mut dir = vec![0u8; dir_size as usize];
    if file.seek(SeekFrom::Start(dir_at)).is_err() || file.read_exact(&mut dir).is_err() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(count);
    let mut at = 0usize;
    while at + 46 <= dir.len() && dir[at..at + 4] == [0x50, 0x4b, 0x01, 0x02] {
        let u16_at = |o: usize| u16::from_le_bytes([dir[at + o], dir[at + o + 1]]);
        let flags = u16_at(8);
        let (time, date) = (u16_at(12), u16_at(14));
        let size = u32::from_le_bytes([dir[at + 24], dir[at + 25], dir[at + 26], dir[at + 27]]);
        let (name_len, extra_len, comment_len) = (
            usize::from(u16_at(28)),
            usize::from(u16_at(30)),
            usize::from(u16_at(32)),
        );
        let name_end = at + 46 + name_len;
        if name_end > dir.len() {
            break;
        }
        let raw = &dir[at + 46..name_end];
        // Bit 11 marks UTF-8 names; older archives use the OEM code page, Latin-1 here.
        let name = if flags & 0x800 != 0 {
            String::from_utf8_lossy(raw).into_owned()
        } else {
            raw.iter().map(|&b| char::from(b)).collect()
        };
        let is_dir = name.ends_with('/');
        let path = name.trim_end_matches('/').replace('/', "\\");
        if !path.is_empty() {
            out.push(ZipEntry {
                path,
                is_dir,
                size: u64::from(size),
                modified: dos_to_filetime(date, time),
            });
        }
        at = name_end + extra_len + comment_len;
    }
    out
}

/// A DOS date and time as a FILETIME.
pub fn dos_to_filetime(date: u16, time: u16) -> u64 {
    let (year, month, day) = (
        1980 + i64::from(date >> 9),
        i64::from((date >> 5) & 15),
        i64::from(date & 31),
    );
    let (hour, minute, second) = (
        i64::from(time >> 11),
        i64::from((time >> 5) & 63),
        i64::from(time & 31) * 2,
    );
    let days = crate::search_query::days_since_1601(year, month.max(1), day.max(1));
    (((days * 24 + hour) * 60 + minute) * 60 + second) as u64 * 10_000_000
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zip with a stored folder entry and two stored files, written by hand.
    fn sample() -> Vec<u8> {
        let mut out = Vec::new();
        let mut dir = Vec::new();
        for (name, size, flags) in [
            ("docs/", 0u32, 0u16),
            ("docs/Bericht \u{fc}ber.txt", 12, 0x800),
            ("top.csv", 3, 0),
        ] {
            let offset = out.len() as u32;
            // Local header: name only, no data (the lister never reads it).
            out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
            out.extend_from_slice(&[0; 26]);
            out.extend_from_slice(name.as_bytes());
            dir.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0]);
            dir.extend_from_slice(&flags.to_le_bytes());
            dir.extend_from_slice(&[0, 0]); // method
            dir.extend_from_slice(&(10u16 << 11 | 30 << 5 | 5).to_le_bytes()); // 10:30:10
            dir.extend_from_slice(&((2026u16 - 1980) << 9 | 12 << 5 | 19).to_le_bytes());
            dir.extend_from_slice(&[0; 4]); // crc
            dir.extend_from_slice(&size.to_le_bytes()); // compressed
            dir.extend_from_slice(&size.to_le_bytes());
            dir.extend_from_slice(&(name.len() as u16).to_le_bytes());
            dir.extend_from_slice(&[0; 12]); // extra, comment, disk, internal and external attrs
            dir.extend_from_slice(&offset.to_le_bytes());
            dir.extend_from_slice(name.as_bytes());
        }
        let dir_at = out.len() as u32;
        out.extend_from_slice(&dir);
        out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
        out.extend_from_slice(&3u16.to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes());
        out.extend_from_slice(&(dir.len() as u32).to_le_bytes());
        out.extend_from_slice(&dir_at.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out
    }

    #[test]
    fn lists_names_sizes_and_dates_from_the_central_directory() {
        let entries = list(&mut std::io::Cursor::new(sample()));
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].path, "docs");
        assert!(entries[0].is_dir);
        assert_eq!(entries[1].path, "docs\\Bericht \u{fc}ber.txt");
        assert_eq!(entries[1].size, 12);
        assert_eq!(entries[2].path, "top.csv");
        assert!(!entries[2].is_dir);
        // 2026-12-19 10:30:10 local, as a FILETIME.
        let days = crate::search_query::days_since_1601(2026, 12, 19) as u64;
        assert_eq!(
            entries[2].modified,
            (days * 86_400 + 10 * 3600 + 30 * 60 + 10) * 10_000_000
        );
    }

    #[test]
    fn damaged_or_empty_input_lists_nothing() {
        assert!(list(&mut std::io::Cursor::new(Vec::new())).is_empty());
        assert!(list(&mut std::io::Cursor::new(vec![1u8; 100])).is_empty());
        let mut broken = sample();
        broken.truncate(broken.len() - 10);
        assert!(list(&mut std::io::Cursor::new(broken)).is_empty());
    }
}
