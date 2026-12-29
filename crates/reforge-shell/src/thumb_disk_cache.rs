//! Bounded persistent disk cache for decoded thumbnails.
//!
//! Uses two rotating append-only pack files (`thumbs-a.bin`, `thumbs-b.bin`, capped at 64 MB
//! each = 128 MB total) with an in-memory `HashMap` index populated on a background thread.
//! Writes go through a bounded non-blocking channel so thumbnail workers never stall on disk.
//! Opaque bitmaps are stored as compact 24-bit BGR (25% smaller and faster to read/write).

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender, TrySendError},
    },
    thread,
};

// The last byte is the format: a pack with another one is emptied and filled again. 4: the
// Gallery's thumbnails are the shell's own, not our downscale (2026-12-24).
const FILE_HEADER_MAGIC: [u8; 8] = *b"REFTHMB4";
const RECORD_MAGIC: u32 = 0x5448_4d42;
const DEFAULT_MAX_PACK_BYTES: u64 = 64 * 1024 * 1024;
const HEADER_SIZE: usize = 8;
// [magic: u32, h1: u64, h2: u64, modified: u64, size_px: u16, w: u16, h: u16, flags: u8, payload_len: u32]
const REC_HDR_SIZE: usize = 4 + 8 + 8 + 8 + 2 + 2 + 2 + 1 + 4;
const FLAG_OPAQUE: u8 = 1 << 0;
const FLAG_VIDEO: u8 = 1 << 1;
const MAX_DIM: u16 = 512;
const WRITE_QUEUE_CAP: usize = 256;

const PACK_NAMES: [&str; 2] = ["thumbs-a.bin", "thumbs-b.bin"];

/// Decoded bitmap payload stored in or loaded from the disk cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedThumb {
    pub w: i32,
    pub h: i32,
    pub bgra: Vec<u32>,
    pub opaque: bool,
    pub video: bool,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct DiskKey {
    pub h1: u64,
    pub h2: u64,
    pub modified: u64,
    pub size: u16,
}

impl DiskKey {
    /// Compute a 128-bit hash key from the lowercase path, target size, and file mtime.
    pub fn from_entry(path: &str, size: u16, modified: u64) -> Self {
        let lower = path.to_lowercase();
        let bytes = lower.as_bytes();
        let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
        let mut h2: u64 = 0x9e37_79b9_7f4a_7c15;
        for &b in bytes {
            h1 ^= u64::from(b);
            h1 = h1.wrapping_mul(0x0100_0000_01b3);
            h2 ^= u64::from(b).wrapping_add(0x517c_c1b7_2722_0a95);
            h2 = h2.rotate_left(13).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        }
        // Mix size and modified into both halves as well as storing them explicitly in the key.
        h1 ^= u64::from(size);
        h1 = h1.wrapping_mul(0x0100_0000_01b3);
        h1 ^= modified;
        h1 = splitmix64(h1);
        h2 ^= modified.rotate_left(29) ^ u64::from(size).wrapping_mul(0x94d0_49bb_1331_11eb);
        h2 = splitmix64(h2);
        Self {
            h1,
            h2,
            modified,
            size,
        }
    }
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

#[derive(Clone, Copy, Debug)]
struct DiskLoc {
    slot: u8,
    offset: u64,
    payload_len: u32,
}

enum WriterCmd {
    Put {
        key: DiskKey,
        w: u16,
        h: u16,
        flags: u8,
        payload: Vec<u8>,
    },
    Flush(Arc<(Mutex<bool>, Condvar)>),
    Stop,
}

/// Default cache directory (`%LOCALAPPDATA%\Reforge\cache`), or `None` when disabled via
/// `REFORGE_NO_THUMB_CACHE=1`. Respects `REFORGE_THUMB_CACHE_DIR` when explicitly set.
pub fn default_cache_dir() -> Option<PathBuf> {
    if std::env::var("REFORGE_NO_THUMB_CACHE")
        .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    {
        return None;
    }
    if let Ok(override_dir) = std::env::var("REFORGE_THUMB_CACHE_DIR")
        && !override_dir.is_empty()
    {
        return Some(PathBuf::from(override_dir));
    }
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("Reforge").join("cache"))
}

/// Skip virtual shell paths and temp folders so benchmarks and selftests stay isolated.
pub fn should_cache_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with("pidl:") || path.starts_with("/tmp/") {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    !(lower.contains("\\temp\\") || lower.contains("/temp/"))
}

/// What `ThumbDiskCache::try_put` did with a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PutResult {
    /// Handed to the writer thread; carries the payload size in bytes.
    Queued(usize),
    /// The write queue was full, try again shortly.
    Full,
    /// Not cacheable (virtual path, temp folder, bad size) or the cache is shutting down.
    Rejected,
}

/// Thread-safe handle to the bounded rotating thumbnail pack cache.
pub struct ThumbDiskCache {
    index: Arc<RwLock<HashMap<DiskKey, DiskLoc>>>,
    readers: [Option<File>; 2],
    tx: SyncSender<WriterCmd>,
    ready: Arc<(Mutex<bool>, Condvar)>,
    is_ready: Arc<AtomicBool>,
}

impl ThumbDiskCache {
    pub fn open(dir: PathBuf) -> Option<Self> {
        Self::open_with_limit(dir, DEFAULT_MAX_PACK_BYTES)
    }

    pub fn open_with_limit(dir: PathBuf, max_pack_bytes: u64) -> Option<Self> {
        fs::create_dir_all(&dir).ok()?;
        let paths = [dir.join(PACK_NAMES[0]), dir.join(PACK_NAMES[1])];
        // Ensure both pack files exist before opening read handles.
        for p in &paths {
            let f = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(p)
                .ok()?;
            drop(f);
        }
        let readers = [File::open(&paths[0]).ok(), File::open(&paths[1]).ok()];
        let index = Arc::new(RwLock::new(HashMap::new()));
        let ready = Arc::new((Mutex::new(false), Condvar::new()));
        let is_ready = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::sync_channel::<WriterCmd>(WRITE_QUEUE_CAP);

        let w_index = index.clone();
        let w_ready = ready.clone();
        let w_is_ready = is_ready.clone();
        let limit = max_pack_bytes.max(HEADER_SIZE as u64 + REC_HDR_SIZE as u64 + 64);

        thread::Builder::new()
            .name("reforge-thumb-cache".into())
            .spawn(move || {
                writer_thread(paths, w_index, w_ready, w_is_ready, rx, limit);
            })
            .ok()?;

        Some(Self {
            index,
            readers,
            tx,
            ready,
            is_ready,
        })
    }

    /// Look up and decode a cached thumbnail. Non-blocking if the index is still loading.
    pub fn get(&self, path: &str, size: i32, modified: u64) -> Option<CachedThumb> {
        if !self.is_ready.load(Ordering::Acquire)
            || !should_cache_path(path)
            || !(1..=i32::from(MAX_DIM)).contains(&size)
        {
            return None;
        }
        let key = DiskKey::from_entry(path, size as u16, modified);
        let loc = {
            let guard = self.index.read().ok()?;
            *guard.get(&key)?
        };
        let file = self.readers.get(loc.slot as usize)?.as_ref()?;
        let total_len = REC_HDR_SIZE.checked_add(loc.payload_len as usize)?;
        let mut buf = vec![0u8; total_len];
        read_exact_at(file, loc.offset, &mut buf).ok()?;
        let (hdr, payload) = decode_record_header(&buf[..REC_HDR_SIZE])?;
        if hdr.h1 != key.h1
            || hdr.h2 != key.h2
            || hdr.modified != key.modified
            || hdr.size != key.size
            || hdr.payload_len != loc.payload_len
        {
            return None;
        }
        decode_payload(
            hdr.w,
            hdr.h,
            hdr.flags,
            &buf[REC_HDR_SIZE..REC_HDR_SIZE + payload],
        )
    }

    /// Is `(path, size, modified)` already stored? Index lookup only, no file read.
    pub fn contains(&self, path: &str, size: i32, modified: u64) -> bool {
        if !self.is_ready.load(Ordering::Acquire)
            || !should_cache_path(path)
            || !(1..=i32::from(MAX_DIM)).contains(&size)
        {
            return false;
        }
        let key = DiskKey::from_entry(path, size as u16, modified);
        self.index.read().is_ok_and(|g| g.contains_key(&key))
    }

    /// Enqueue a non-blocking write to the disk cache. Silently drops if the write queue is full.
    #[allow(clippy::too_many_arguments)]
    pub fn put(
        &self,
        path: &str,
        size: i32,
        modified: u64,
        w: i32,
        h: i32,
        bgra: &[u32],
        opaque: bool,
        video: bool,
    ) {
        let _ = self.try_put(path, size, modified, w, h, bgra, opaque, video);
    }

    /// Like `put`, but says what happened so background work can wait for room instead of
    /// dropping its result.
    #[allow(clippy::too_many_arguments)]
    pub fn try_put(
        &self,
        path: &str,
        size: i32,
        modified: u64,
        w: i32,
        h: i32,
        bgra: &[u32],
        opaque: bool,
        video: bool,
    ) -> PutResult {
        if !should_cache_path(path)
            || !(1..=i32::from(MAX_DIM)).contains(&size)
            || !(1..=i32::from(MAX_DIM)).contains(&w)
            || !(1..=i32::from(MAX_DIM)).contains(&h)
        {
            return PutResult::Rejected;
        }
        let (wu, hu) = (w as u16, h as u16);
        let pixels = usize::from(wu) * usize::from(hu);
        if bgra.len() != pixels {
            return PutResult::Rejected;
        }
        let flags = (if opaque { FLAG_OPAQUE } else { 0 }) | (if video { FLAG_VIDEO } else { 0 });
        let payload = encode_payload(bgra, opaque);
        let bytes = payload.len();
        let key = DiskKey::from_entry(path, size as u16, modified);
        match self.tx.try_send(WriterCmd::Put {
            key,
            w: wu,
            h: hu,
            flags,
            payload,
        }) {
            Ok(()) => PutResult::Queued(bytes),
            Err(TrySendError::Full(_)) => PutResult::Full,
            Err(TrySendError::Disconnected(_)) => PutResult::Rejected,
        }
    }

    /// Wait until the background index scan has completed.
    pub fn wait_ready(&self) {
        let (lock, cvar) = &*self.ready;
        if let Ok(mut done) = lock.lock() {
            while !*done {
                done = match cvar.wait(done) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
        }
    }

    /// Wait until all previously enqueued writes have been flushed to disk.
    pub fn flush(&self) {
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        if self.tx.send(WriterCmd::Flush(done.clone())).is_err() {
            return;
        }
        let (lock, cvar) = &*done;
        if let Ok(mut flag) = lock.lock() {
            while !*flag {
                flag = match cvar.wait(flag) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
        }
    }

    /// Number of indexed records currently in the disk cache.
    pub fn entry_count(&self) -> usize {
        self.index.read().map_or(0, |g| g.len())
    }
}

impl Drop for ThumbDiskCache {
    fn drop(&mut self) {
        let _ = self.tx.try_send(WriterCmd::Stop);
    }
}

struct RecordHeader {
    h1: u64,
    h2: u64,
    modified: u64,
    size: u16,
    w: u16,
    h: u16,
    flags: u8,
    payload_len: u32,
}

fn encode_record_header(
    out: &mut [u8; REC_HDR_SIZE],
    key: DiskKey,
    w: u16,
    h: u16,
    flags: u8,
    payload_len: u32,
) {
    out[0..4].copy_from_slice(&RECORD_MAGIC.to_le_bytes());
    out[4..12].copy_from_slice(&key.h1.to_le_bytes());
    out[12..20].copy_from_slice(&key.h2.to_le_bytes());
    out[20..28].copy_from_slice(&key.modified.to_le_bytes());
    out[28..30].copy_from_slice(&key.size.to_le_bytes());
    out[30..32].copy_from_slice(&w.to_le_bytes());
    out[32..34].copy_from_slice(&h.to_le_bytes());
    out[34] = flags;
    out[35..39].copy_from_slice(&payload_len.to_le_bytes());
}

fn decode_record_header(buf: &[u8]) -> Option<(RecordHeader, usize)> {
    if buf.len() < REC_HDR_SIZE {
        return None;
    }
    let magic = u32::from_le_bytes(buf[0..4].try_into().ok()?);
    if magic != RECORD_MAGIC {
        return None;
    }
    let h1 = u64::from_le_bytes(buf[4..12].try_into().ok()?);
    let h2 = u64::from_le_bytes(buf[12..20].try_into().ok()?);
    let modified = u64::from_le_bytes(buf[20..28].try_into().ok()?);
    let size = u16::from_le_bytes(buf[28..30].try_into().ok()?);
    let w = u16::from_le_bytes(buf[30..32].try_into().ok()?);
    let h = u16::from_le_bytes(buf[32..34].try_into().ok()?);
    let flags = buf[34];
    let payload_len = u32::from_le_bytes(buf[35..39].try_into().ok()?);
    if !(1..=MAX_DIM).contains(&w) || !(1..=MAX_DIM).contains(&h) || !(1..=MAX_DIM).contains(&size)
    {
        return None;
    }
    let bpp = if flags & FLAG_OPAQUE != 0 {
        3usize
    } else {
        4usize
    };
    let expected = usize::from(w)
        .checked_mul(usize::from(h))?
        .checked_mul(bpp)?;
    if payload_len as usize != expected {
        return None;
    }
    Some((
        RecordHeader {
            h1,
            h2,
            modified,
            size,
            w,
            h,
            flags,
            payload_len,
        },
        expected,
    ))
}

fn encode_payload(bgra: &[u32], opaque: bool) -> Vec<u8> {
    if opaque {
        let mut out = Vec::with_capacity(bgra.len() * 3);
        for &p in bgra {
            let [b, g, r, _] = p.to_le_bytes();
            out.extend_from_slice(&[b, g, r]);
        }
        out
    } else {
        let mut out = Vec::with_capacity(bgra.len() * 4);
        for &p in bgra {
            out.extend_from_slice(&p.to_le_bytes());
        }
        out
    }
}

fn decode_payload(w: u16, h: u16, flags: u8, payload: &[u8]) -> Option<CachedThumb> {
    let pixels = usize::from(w).checked_mul(usize::from(h))?;
    let opaque = flags & FLAG_OPAQUE != 0;
    let video = flags & FLAG_VIDEO != 0;
    let mut bgra = Vec::with_capacity(pixels);
    if opaque {
        if payload.len() != pixels * 3 {
            return None;
        }
        for &[b, g, r] in payload.as_chunks::<3>().0 {
            bgra.push(u32::from_le_bytes([b, g, r, 0xff]));
        }
    } else {
        if payload.len() != pixels * 4 {
            return None;
        }
        for &bytes in payload.as_chunks::<4>().0 {
            bgra.push(u32::from_le_bytes(bytes));
        }
    }
    Some(CachedThumb {
        w: i32::from(w),
        h: i32::from(h),
        bgra,
        opaque,
        video,
    })
}

fn ensure_valid_header(file: &mut File) -> u64 {
    let len = file.metadata().map_or(0, |m| m.len());
    if len >= HEADER_SIZE as u64 {
        let mut magic = [0u8; HEADER_SIZE];
        if file.seek(SeekFrom::Start(0)).is_ok()
            && file.read_exact(&mut magic).is_ok()
            && magic == FILE_HEADER_MAGIC
        {
            return len;
        }
    }
    let _ = file.set_len(0);
    let _ = file.seek(SeekFrom::Start(0));
    let _ = file.write_all(&FILE_HEADER_MAGIC);
    let _ = file.flush();
    HEADER_SIZE as u64
}

fn scan_pack_file(slot: u8, file: &mut File, map: &mut HashMap<DiskKey, DiskLoc>) -> u64 {
    let file_len = ensure_valid_header(file);
    let mut offset = HEADER_SIZE as u64;
    let mut hdr_buf = [0u8; REC_HDR_SIZE];
    while offset + REC_HDR_SIZE as u64 <= file_len {
        if file.seek(SeekFrom::Start(offset)).is_err() || file.read_exact(&mut hdr_buf).is_err() {
            break;
        }
        let Some((hdr, expected)) = decode_record_header(&hdr_buf) else {
            // Stop scanning at the first corrupt/partial record and truncate the tail safely.
            let _ = file.set_len(offset);
            break;
        };
        let next = offset + REC_HDR_SIZE as u64 + expected as u64;
        if next > file_len {
            let _ = file.set_len(offset);
            break;
        }
        map.insert(
            DiskKey {
                h1: hdr.h1,
                h2: hdr.h2,
                modified: hdr.modified,
                size: hdr.size,
            },
            DiskLoc {
                slot,
                offset,
                payload_len: hdr.payload_len,
            },
        );
        offset = next;
    }
    offset
}

fn choose_active_slot(paths: &[PathBuf; 2], lens: [u64; 2], max_pack_bytes: u64) -> u8 {
    // Prefer the file that still has room and was written most recently.
    let mtime = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    let (m0, m1) = (mtime(&paths[0]), mtime(&paths[1]));
    if lens[0] <= HEADER_SIZE as u64 && lens[1] > HEADER_SIZE as u64 {
        return 1;
    }
    if lens[1] <= HEADER_SIZE as u64 && lens[0] > HEADER_SIZE as u64 {
        return 0;
    }
    if m1 > m0 && lens[1] < max_pack_bytes {
        1
    } else if lens[0] < max_pack_bytes {
        0
    } else {
        1
    }
}

fn writer_thread(
    paths: [PathBuf; 2],
    index: Arc<RwLock<HashMap<DiskKey, DiskLoc>>>,
    ready: Arc<(Mutex<bool>, Condvar)>,
    is_ready: Arc<AtomicBool>,
    rx: mpsc::Receiver<WriterCmd>,
    max_pack_bytes: u64,
) {
    let mut files = [
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(&paths[0])
            .ok(),
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(&paths[1])
            .ok(),
    ];
    let mut map = HashMap::new();
    let mut lens = [0u64; 2];
    for (slot, file_opt) in files.iter_mut().enumerate() {
        if let Some(f) = file_opt.as_mut() {
            lens[slot] = scan_pack_file(slot as u8, f, &mut map);
        }
    }
    let mut active_slot = choose_active_slot(&paths, lens, max_pack_bytes);
    if let Ok(mut guard) = index.write() {
        *guard = map;
    }
    is_ready.store(true, Ordering::Release);
    if let Ok(mut done) = ready.0.lock() {
        *done = true;
        ready.1.notify_all();
    }

    while let Ok(cmd) = rx.recv() {
        match cmd {
            WriterCmd::Put {
                key,
                w,
                h,
                flags,
                payload,
            } => {
                let rec_len = REC_HDR_SIZE as u64 + payload.len() as u64;
                if lens[active_slot as usize] + rec_len > max_pack_bytes {
                    active_slot = 1 - active_slot;
                    if let Ok(mut guard) = index.write() {
                        guard.retain(|_, loc| loc.slot != active_slot);
                    }
                    if let Some(f) = files[active_slot as usize].as_mut() {
                        let _ = f.set_len(0);
                        let _ = f.seek(SeekFrom::Start(0));
                        let _ = f.write_all(&FILE_HEADER_MAGIC);
                        let _ = f.flush();
                        lens[active_slot as usize] = HEADER_SIZE as u64;
                    }
                }
                let Some(f) = files[active_slot as usize].as_mut() else {
                    continue;
                };
                let offset = lens[active_slot as usize];
                let mut hdr = [0u8; REC_HDR_SIZE];
                encode_record_header(&mut hdr, key, w, h, flags, payload.len() as u32);
                if f.seek(SeekFrom::Start(offset)).is_ok()
                    && f.write_all(&hdr).is_ok()
                    && f.write_all(&payload).is_ok()
                {
                    lens[active_slot as usize] = offset + rec_len;
                    if let Ok(mut guard) = index.write() {
                        guard.insert(
                            key,
                            DiskLoc {
                                slot: active_slot,
                                offset,
                                payload_len: payload.len() as u32,
                            },
                        );
                    }
                }
            }
            WriterCmd::Flush(done) => {
                for f in files.iter_mut().flatten() {
                    let _ = f.flush();
                }
                if let Ok(mut flag) = done.0.lock() {
                    *flag = true;
                    done.1.notify_all();
                }
            }
            WriterCmd::Stop => {
                for f in files.iter_mut().flatten() {
                    let _ = f.flush();
                }
                break;
            }
        }
    }
}

#[cfg(windows)]
fn read_exact_at(file: &File, mut offset: u64, mut buf: &mut [u8]) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = file.seek_read(buf, offset)?;
        if n == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
        }
        offset += n as u64;
        buf = &mut buf[n..];
    }
    Ok(())
}

#[cfg(unix)]
fn read_exact_at(file: &File, mut offset: u64, mut buf: &mut [u8]) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    while !buf.is_empty() {
        let n = file.read_at(buf, offset)?;
        if n == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
        }
        offset += n as u64;
        buf = &mut buf[n..];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_test_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        std::env::temp_dir().join(format!(
            "reforge-thumb-cache-{tag}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn roundtrip_opaque_and_alpha_and_reload_from_disk() {
        let dir = unique_test_dir("roundtrip");
        let opaque_path = r"C:\Users\demo\Pictures\shot1.PNG";
        let alpha_path = r"C:\Users\demo\Pictures\icon.png";
        let opaque_px = vec![0xff11_2233u32, 0xff44_5566, 0xff77_8899, 0xffaa_bbcc];
        let alpha_px = vec![0x8010_2030u32, 0x0000_0000, 0xff12_3456, 0x4005_0a0f];

        {
            let cache = ThumbDiskCache::open(dir.clone()).expect("open cache");
            cache.wait_ready();
            cache.put(opaque_path, 90, 12345, 2, 2, &opaque_px, true, false);
            cache.put(alpha_path, 90, 67890, 2, 2, &alpha_px, false, true);
            cache.flush();

            // Case-insensitive path lookup works.
            let got_op = cache
                .get(&opaque_path.to_lowercase(), 90, 12345)
                .expect("hit opaque");
            assert_eq!(got_op.w, 2);
            assert_eq!(got_op.h, 2);
            assert!(got_op.opaque);
            assert!(!got_op.video);
            assert_eq!(got_op.bgra, opaque_px);

            let got_al = cache.get(alpha_path, 90, 67890).expect("hit alpha");
            assert!(!got_al.opaque);
            assert!(got_al.video);
            assert_eq!(got_al.bgra, alpha_px);

            // Different mtime or size misses cleanly.
            assert!(cache.get(opaque_path, 90, 99999).is_none());
            assert!(cache.get(opaque_path, 45, 12345).is_none());
        }

        // Reopen and confirm persisted index reloads both entries.
        let reloaded = ThumbDiskCache::open(dir.clone()).expect("reopen cache");
        reloaded.wait_ready();
        assert_eq!(reloaded.entry_count(), 2);
        assert_eq!(
            reloaded.get(opaque_path, 90, 12345).unwrap().bgra,
            opaque_px
        );
        assert_eq!(reloaded.get(alpha_path, 90, 67890).unwrap().bgra, alpha_px);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rotates_pack_files_and_prunes_old_slot() {
        let dir = unique_test_dir("rotate");
        // Small limit so a few 10x10 opaque records (300 + 39 = 339 B each) trigger rotation.
        let cache = ThumbDiskCache::open_with_limit(dir.clone(), 900).expect("open cache");
        cache.wait_ready();
        let px = vec![0xff22_3344u32; 10 * 10];
        for i in 0..6 {
            let p = format!(r"C:\Photos\img_{i}.jpg");
            cache.put(&p, 90, i as u64, 10, 10, &px, true, false);
        }
        cache.flush();
        // Oldest entries from the truncated slot should have been pruned; newest entries survive.
        assert!(cache.get(r"C:\Photos\img_0.jpg", 90, 0).is_none());
        assert!(cache.get(r"C:\Photos\img_5.jpg", 90, 5).is_some());
        assert!(cache.entry_count() < 6);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn ignores_corrupt_tail_and_rejects_excluded_paths() {
        let dir = unique_test_dir("corrupt");
        let px = vec![0xffaa_bbccu32; 4];
        {
            let cache = ThumbDiskCache::open(dir.clone()).expect("open");
            cache.wait_ready();
            cache.put(r"C:\Photos\good.png", 90, 1, 2, 2, &px, true, false);
            cache.flush();
        }
        // Append corrupt trailing bytes to thumbs-a.bin.
        let pack_a = dir.join(PACK_NAMES[0]);
        let mut f = OpenOptions::new().append(true).open(&pack_a).unwrap();
        f.write_all(b"GARBAGE_BYTES_NOT_A_RECORD").unwrap();
        drop(f);

        let cache = ThumbDiskCache::open(dir.clone()).expect("reopen");
        cache.wait_ready();
        assert_eq!(cache.entry_count(), 1);
        assert!(cache.get(r"C:\Photos\good.png", 90, 1).is_some());
        // Temp and pidl paths are never cached.
        assert!(!should_cache_path(r"C:\Users\x\AppData\Local\Temp\a.png"));
        assert!(!should_cache_path("/tmp/a.png"));
        assert!(!should_cache_path("pidl:010203"));
        assert!(should_cache_path(
            r"C:\Users\user\Pictures\Screenshots\a.png"
        ));
        // Invalid dimensions rejected cleanly.
        cache.put(r"C:\Photos\huge.png", 90, 1, 600, 10, &[], true, false);
        cache.flush();
        assert!(cache.get(r"C:\Photos\huge.png", 90, 1).is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn opaque_encoding_is_25_percent_smaller_than_bgra() {
        let px = vec![0xff11_2233u32; 100];
        let enc_op = encode_payload(&px, true);
        let enc_al = encode_payload(&px, false);
        assert_eq!(enc_op.len(), 300);
        assert_eq!(enc_al.len(), 400);
    }
}
