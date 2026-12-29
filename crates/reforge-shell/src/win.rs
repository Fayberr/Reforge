//! Windows implementation: bulk folder reading and system formatting.

use std::{collections::HashMap, io};

use windows::{
    Win32::{
        Foundation::{COLORREF, CloseHandle, FILETIME, SYSTEMTIME},
        Globalization::{DATE_SHORTDATE, GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS},
        Graphics::Gdi::{
            BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS,
            DeleteDC, DeleteObject, GetDIBits, GetObjectW, HDC,
        },
        Storage::FileSystem::*,
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
            Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
        },
        UI::{
            Controls::{
                HIMAGELIST, IImageList, ILD_BLEND50, ILD_TRANSPARENT, IMAGELISTDRAWPARAMS,
                ImageList_DrawIndirect,
            },
            Shell::{
                IDO_SHGIOI_LINK, IShellItem, SHCreateItemFromParsingName, SHFILEINFOW, SHGFI_FLAGS,
                SHGFI_ICON, SHGFI_OVERLAYINDEX, SHGFI_SMALLICON, SHGFI_SYSICONINDEX,
                SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW, SHGetIconOverlayIndexW,
                SHGetImageList, SHIL_EXTRALARGE, SHIL_JUMBO, SHIL_LARGE, SIGDN_NORMALDISPLAY,
                StrFormatByteSizeW,
            },
            WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx, GetIconInfo, ICONINFO},
        },
    },
    core::PCWSTR,
};

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use reforge_win::media_meta::{ImageSource, ThumbBitmap};

use crate::{
    IconService, Listing,
    content_spec::{ContentKind, Prop, parse_prop_list},
    prop_service::PropService,
    thumb_policy,
};

/// Time spent (microseconds) in the shell calls that dominate a first paint, since start.
/// `[icon lookups by extension, type names, date and size formatting]`.
pub static SHELL_US: [AtomicU64; 5] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];

fn timed<T>(slot: usize, f: impl FnOnce() -> T) -> T {
    let t = std::time::Instant::now();
    let r = f();
    SHELL_US[slot].fetch_add(t.elapsed().as_micros() as u64, Ordering::Relaxed);
    r
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Read a whole folder with one big buffer per call. `path` is a plain folder path.
pub fn read_dir(path: &str) -> io::Result<Listing> {
    let p = wide(&crate::namespace_path::extended_path(path));
    // SAFETY: `p` is a NUL-terminated UTF-16 string that outlives the call.
    let h = unsafe {
        CreateFileW(
            PCWSTR(p.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }
    .map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xffff))?;
    let mut listing = Listing::default();
    let mut buf = vec![0u8; 1 << 20];
    let mut class = FileFullDirectoryRestartInfo;
    loop {
        // SAFETY: `buf` is valid for `buf.len()` bytes and `h` is an open directory handle.
        let ok = unsafe {
            GetFileInformationByHandleEx(h, class, buf.as_mut_ptr().cast(), buf.len() as u32)
        };
        if let Err(e) = ok {
            if e.code().0 & 0xffff != 18 {
                // SAFETY: this error path also closes the directory handle exactly once.
                let _ = unsafe { CloseHandle(h) };
                return Err(io::Error::from_raw_os_error(e.code().0 & 0xffff));
            }
            break; // ERROR_NO_MORE_FILES ends the listing.
        }
        class = FileFullDirectoryInfo;
        let mut at = 0usize;
        loop {
            // SAFETY: the system wrote consecutive, 8-byte aligned FILE_FULL_DIR_INFO records
            // into `buf`; `NextEntryOffset` points at the next one and 0 marks the last.
            let info = unsafe { &*(buf.as_ptr().add(at).cast::<FILE_FULL_DIR_INFO>()) };
            let n = info.FileNameLength as usize / 2;
            // SAFETY: `FileNameLength` bytes of UTF-16 follow the fixed part of the record.
            let name = unsafe { std::slice::from_raw_parts(info.FileName.as_ptr(), n) };
            if name != [b'.' as u16] && name != [b'.' as u16, b'.' as u16] {
                listing.push_with_times(
                    name,
                    info.FileAttributes,
                    info.EndOfFile as u64,
                    info.LastWriteTime as u64,
                    info.CreationTime as u64,
                    info.LastAccessTime as u64,
                );
            }
            if info.NextEntryOffset == 0 {
                break;
            }
            at += info.NextEntryOffset as usize;
        }
    }
    // SAFETY: `h` was opened above and is closed once.
    let _ = unsafe { CloseHandle(h) };
    Ok(listing)
}

/// Local calendar date `(year, month, day)` for a Windows FILETIME, or `None` if 0 or invalid.
pub fn local_ymd(filetime: u64) -> Option<(i32, u32, u32)> {
    if filetime == 0 {
        return None;
    }
    let ft = FILETIME {
        dwLowDateTime: filetime as u32,
        dwHighDateTime: (filetime >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: all pointers refer to live local FILETIME and SYSTEMTIME values.
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc).is_err()
            || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err()
        {
            return None;
        }
    }
    Some((local.wYear as i32, local.wMonth as u32, local.wDay as u32))
}

/// Today's local calendar date `(year, month, day)`.
pub fn today_ymd() -> (i32, u32, u32) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let filetime = (secs + 11_644_473_600).saturating_mul(10_000_000);
    local_ymd(filetime).unwrap_or((1970, 1, 1))
}

/// "10.12.2026 12:12": the user's short date and time without seconds, in local time.
/// The local `(year, month)` of a file time, `(1601, 1)` when it cannot be converted.
pub fn local_month(filetime: u64) -> (u16, u16) {
    let ft = FILETIME {
        dwLowDateTime: filetime as u32,
        dwHighDateTime: (filetime >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: all pointers refer to live local values.
    let ok = unsafe {
        FileTimeToSystemTime(&ft, &mut utc).is_ok()
            && SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_ok()
    };
    if ok {
        (local.wYear, local.wMonth)
    } else {
        (1601, 1)
    }
}

/// "Dezember 2026": month and year in the user's language.
pub fn month_year(year: u16, month: u16) -> String {
    let date = SYSTEMTIME {
        wYear: year,
        wMonth: month,
        wDay: 1,
        ..Default::default()
    };
    let mut out = [0u16; 64];
    // SAFETY: the date and the output buffer are live; the format is NUL terminated.
    let n = unsafe {
        GetDateFormatEx(
            PCWSTR::null(),
            Default::default(),
            Some(&date),
            windows::core::w!("MMMM yyyy"),
            Some(&mut out),
            PCWSTR::null(),
        )
    };
    String::from_utf16_lossy(&out[..(n.max(1) - 1) as usize])
}

pub fn date_time(filetime: u64) -> String {
    timed(2, || date_time_inner(filetime))
}

fn date_time_inner(filetime: u64) -> String {
    let ft = FILETIME {
        dwLowDateTime: filetime as u32,
        dwHighDateTime: (filetime >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    let mut date = [0u16; 64];
    let mut time = [0u16; 64];
    // SAFETY: all pointers refer to live local values and buffers of the stated sizes.
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc).is_err()
            || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err()
        {
            return String::new();
        }
        let d = GetDateFormatEx(
            PCWSTR::null(),
            DATE_SHORTDATE,
            Some(&local),
            PCWSTR::null(),
            Some(&mut date),
            PCWSTR::null(),
        );
        let t = GetTimeFormatEx(
            PCWSTR::null(),
            TIME_NOSECONDS,
            Some(&local),
            PCWSTR::null(),
            Some(&mut time),
        );
        let d = String::from_utf16_lossy(&date[..(d.max(1) - 1) as usize]);
        let t = String::from_utf16_lossy(&time[..(t.max(1) - 1) as usize]);
        format!("{d} {t}")
    }
}

/// "3,72 KB" or "424 Bytes": the system's own byte-size formatting.
pub fn size(bytes: u64) -> String {
    timed(2, || size_inner(bytes))
}

fn size_inner(bytes: u64) -> String {
    let mut buf = [0u16; 32];
    // SAFETY: `buf` is a valid writable buffer of the length passed.
    unsafe {
        StrFormatByteSizeW(bytes as i64, &mut buf);
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// Lazily loaded system image lists for full-size shell icons across all view modes.
struct SystemImageLists {
    large: Option<IImageList>,
    extra_large: Option<IImageList>,
    jumbo: Option<IImageList>,
}

impl SystemImageLists {
    fn load() -> Self {
        let get = |kind: i32| -> Option<IImageList> {
            // SAFETY: SHGetImageList returns a shared system image list with a refcount we own.
            unsafe { SHGetImageList::<IImageList>(kind) }.ok()
        };
        Self {
            large: get(SHIL_LARGE as i32),
            extra_large: get(SHIL_EXTRALARGE as i32),
            jumbo: get(SHIL_JUMBO as i32),
        }
    }

    fn candidates(&self, target_size: i32) -> [(Option<&IImageList>, bool); 3] {
        if target_size <= 32 {
            [
                (self.large.as_ref(), false),
                (self.extra_large.as_ref(), false),
                (self.jumbo.as_ref(), true),
            ]
        } else if target_size <= 48 {
            [
                (self.extra_large.as_ref(), false),
                (self.jumbo.as_ref(), true),
                (self.large.as_ref(), false),
            ]
        } else {
            [
                (self.jumbo.as_ref(), true),
                (self.extra_large.as_ref(), false),
                (self.large.as_ref(), false),
            ]
        }
    }
}

/// Icons and type names from the shell, cached per file extension where that is exact.
pub struct ShellInfo {
    type_names: HashMap<String, String>,
    /// Type names resolved on worker threads by `prefetch_type_names`.
    shared_types: std::sync::Arc<std::sync::Mutex<HashMap<String, String>>>,
    /// What each file type shows in Tiles and Content rows, per `type_key`.
    ext_infos: HashMap<String, Arc<ExtInfo>>,
    /// Property text read on a worker thread (length of a video, size of a picture, ...).
    props: Option<PropService>,
    /// Labels of properties ("Länge"), looked up once.
    prop_labels: HashMap<String, Option<String>>,
    ext_icons: HashMap<String, Option<Icon>>,
    service: Option<IconService>,
    image_lists: Option<SystemImageLists>,
    /// Decoded full-size shell icons keyed by `(sys_icon_index, overlay, target_size)`.
    sized_icons: HashMap<(i32, i32, i32), Option<Arc<ThumbBitmap>>>,
    /// Cached runtime-loaded shortcut overlay arrow icons (`SIID_LINK`), keyed by size bucket.
    link_overlays: HashMap<i32, Option<Arc<ThumbBitmap>>>,
    /// The Tiles lines under each name of a shell folder's rows (display order), when the folder
    /// itself says what they are. `None` for ordinary folders, whose lines come from the file type.
    pub row_tiles: Option<Vec<Vec<String>>>,
}

/// What to draw for one item's icon.
#[derive(Clone, Copy)]
pub struct Icon {
    pub list: HIMAGELIST,
    pub index: i32,
    /// Overlay image index (shortcut arrow, sync badge) or 0.
    pub overlay: i32,
}

/// The cache key of an item's type name: every folder shares one, files go by lower-cased extension.
fn type_key(name: &str, is_dir: bool) -> String {
    if is_dir {
        "\u{1}dir".to_string()
    } else {
        name.rsplit_once('.')
            .map(|(_, e)| e.to_lowercase())
            .unwrap_or_default()
    }
}

/// The shell's type name of an item by its name alone, without a cache (see `ShellInfo::type_name`).
pub fn type_name_of(name: &str, is_dir: bool) -> String {
    lookup_type_name(name, is_dir)
}

/// The natural-number comparison the shell sorts names and type names with (`StrCmpLogicalW`).
pub fn logical_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, b) = (wide(a), wide(b));
    // SAFETY: both are NUL terminated and outlive the call.
    let r = unsafe {
        windows::Win32::UI::Shell::StrCmpLogicalW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr()))
    };
    r.cmp(&0)
}

/// Ask the shell for the type name ("Dateiordner", "PS1-Datei", ...) of an item by name only.
fn lookup_type_name(name: &str, is_dir: bool) -> String {
    let p = wide(name);
    let mut info = SHFILEINFOW::default();
    let attrs = if is_dir {
        FILE_ATTRIBUTE_DIRECTORY
    } else {
        FILE_ATTRIBUTE_NORMAL
    };
    // SAFETY: `p` is NUL-terminated, `info` is a valid out structure of the size passed.
    unsafe {
        SHGetFileInfoW(
            PCWSTR(p.as_ptr()),
            attrs,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES,
        );
    }
    let n = info
        .szTypeName
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szTypeName.len());
    String::from_utf16_lossy(&info.szTypeName[..n])
}

/// What a file type shows in Tiles and Content rows.
#[derive(Debug)]
pub struct ExtInfo {
    /// The lines under the name in a Tiles row: Windows' own `TileInfo` list for the type.
    pub tile: Vec<Prop>,
    /// Which Content layout the type uses.
    pub kind: ContentKind,
}

const DEFAULT_TILE_INFO: &str = "prop:System.ItemTypeText;System.Size;System.DateModified";

/// Resolve the tile lines and Content layout of a file type from Windows' registry data. `key` is a
/// `type_key`: a lower-case extension without the dot, or the folder marker.
fn lookup_ext_info(key: &str) -> ExtInfo {
    if key == "\u{1}dir" {
        return ExtInfo {
            tile: Vec::new(),
            kind: ContentKind::Folder,
        };
    }
    let dotted = format!(".{key}");
    let list = reforge_win::item_props::tile_info(&dotted);
    let tile = parse_prop_list(list.as_deref().unwrap_or(DEFAULT_TILE_INFO));
    // Archives are shell folders: their tile list is just the title (nothing for a plain file).
    let folder_like = tile.iter().all(|p| p.canonical() == "System.Title");
    let kind_map = reforge_win::item_props::kind_of_extension(&dotted);
    let kind = ContentKind::classify(kind_map.as_deref(), folder_like);
    ExtInfo {
        tile: if folder_like { Vec::new() } else { tile },
        kind,
    }
}

impl Default for ShellInfo {
    fn default() -> Self {
        ShellInfo::new()
    }
}

impl ShellInfo {
    /// Create the cache. Also puts the calling thread into a COM apartment, which the shell
    /// requires before it can load icon handlers (without it, `.txt` files get a blank page icon).
    pub fn new() -> ShellInfo {
        // SAFETY: plain COM initialisation for this thread; a second call returns S_FALSE, which is fine.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        ShellInfo {
            type_names: HashMap::new(),
            shared_types: Default::default(),
            ext_infos: HashMap::new(),
            props: None,
            prop_labels: HashMap::new(),
            ext_icons: HashMap::new(),
            service: None,
            image_lists: None,
            sized_icons: HashMap::new(),
            link_overlays: HashMap::new(),
            row_tiles: None,
        }
    }

    /// "Dateiordner", "PS1-Datei", ...: the shell's name for the kind of item.
    pub fn type_name(&mut self, name: &str, is_dir: bool) -> String {
        timed(1, || self.type_name_inner(name, is_dir))
    }

    fn type_name_inner(&mut self, name: &str, is_dir: bool) -> String {
        let key = type_key(name, is_dir);
        if let Some(t) = self.type_names.get(&key) {
            return t.clone();
        }
        let ready = self
            .shared_types
            .lock()
            .ok()
            .and_then(|m| m.get(&key).cloned());
        let t = ready.unwrap_or_else(|| lookup_type_name(name, is_dir));
        self.type_names.insert(key, t.clone());
        t
    }

    /// What the item's file type shows in Tiles and Content rows (cached per extension).
    pub fn ext_info(&mut self, name: &str, is_dir: bool) -> Arc<ExtInfo> {
        let key = type_key(name, is_dir);
        if let Some(info) = self.ext_infos.get(&key) {
            return info.clone();
        }
        let info = Arc::new(lookup_ext_info(&key));
        self.ext_infos.insert(key, info.clone());
        info
    }

    /// The label Windows gives a property ("Länge" for `System.Media.Duration`).
    pub fn prop_label(&mut self, canonical: &str) -> Option<String> {
        if let Some(label) = self.prop_labels.get(canonical) {
            return label.clone();
        }
        let label = reforge_win::item_props::property_label(canonical);
        self.prop_labels
            .insert(canonical.to_string(), label.clone());
        label
    }

    /// The text of properties of the file at `path`, in the order asked. A property that is not
    /// read yet comes back `None` and is requested; the window repaints when it arrives. `stamp`
    /// is the file's modification time, so an edited file is read again.
    pub fn prop_texts(&mut self, path: &str, stamp: u64, names: &[&str]) -> Vec<Option<String>> {
        let Some(service) = &mut self.props else {
            return vec![None; names.len()];
        };
        let missing: Vec<&str> = names
            .iter()
            .copied()
            .filter(|name| service.get(path, stamp, name).is_none())
            .collect();
        if !missing.is_empty() {
            service.request(path, stamp, &missing);
        }
        names
            .iter()
            .map(|name| service.get(path, stamp, name).flatten())
            .collect()
    }

    /// Resolve the type names of these `(name, is_dir)` items on a few background threads, one
    /// lookup per distinct kind. A cold lookup costs a couple of milliseconds each (the shell reads
    /// the file association from the registry), which is most of what a first paint spends on the
    /// "Type" column; `type_name` then finds the result ready, or computes it itself if it asks first.
    pub fn prefetch_type_names(&self, items: &[(String, bool)]) {
        let mut seen = std::collections::HashSet::new();
        let todo: Vec<(String, String, bool)> = items
            .iter()
            .filter_map(|(name, is_dir)| {
                let key = type_key(name, *is_dir);
                seen.insert(key.clone())
                    .then(|| (key, name.clone(), *is_dir))
            })
            .collect();
        if todo.is_empty() {
            return;
        }
        let threads = todo.len().clamp(1, 3);
        let per_thread = todo.len().div_ceil(threads);
        for chunk in todo.chunks(per_thread) {
            let chunk = chunk.to_vec();
            let shared = self.shared_types.clone();
            let _ = std::thread::Builder::new()
                .name("reforge-type-names".into())
                .spawn(move || {
                    // SAFETY: plain COM initialisation for this thread; the shell needs it.
                    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                    for (key, name, is_dir) in chunk {
                        let t = lookup_type_name(&name, is_dir);
                        if let Ok(mut m) = shared.lock() {
                            m.insert(key, t);
                        }
                    }
                });
        }
    }

    /// The small system icon for an item, including its overlay (shortcut arrow, badges).
    ///
    /// Plain files get the same icon for every file with the same extension, so those are looked
    /// up once per extension without touching the disk. Folders, programs, shortcuts and anything
    /// else that can carry its own icon or overlay are looked up by real path every time.
    pub fn icon(&mut self, full_path: &str, name: &str, is_dir: bool) -> Option<Icon> {
        self.icon_or_placeholder(full_path, name, is_dir).0
    }

    /// Look icons up on a background thread from now on. `notify` is called (from that thread)
    /// when real icons have arrived.
    pub fn enable_async_icons(&mut self, notify: std::sync::Arc<dyn Fn() + Send + Sync>) {
        self.props = Some(PropService::start(notify.clone()));
        let mut service = IconService::start(notify);
        // Warm the system icon list now, while the window is still being created.
        service.request("\u{1}dir");
        service.request("\u{1}ext:");
        self.service = Some(service);
    }

    /// Return a cached full-size BGRA shell icon for `(icon.index, icon.overlay, target_size)`,
    /// extracting directly from Windows' `SHIL_LARGE` / `SHIL_EXTRALARGE` / `SHIL_JUMBO` lists.
    /// Shared across all files and folders sharing the same system icon index.
    pub fn sized_icon_bitmap(&mut self, icon: &Icon, target_size: i32) -> Option<Arc<ThumbBitmap>> {
        if target_size <= 0 {
            return None;
        }
        let key = (icon.index, icon.overlay, target_size);
        if let Some(cached) = self.sized_icons.get(&key) {
            return cached.clone();
        }
        // The shortcut arrow of the shell lists is drawn at the list's own size. Stock draws it at
        // a size that depends on the view (see `link_overlay_for_icon`), so take the icon without
        // its arrow here and put the stock-sized one on afterwards.
        let split_link = icon.overlay > 0 && icon.overlay == link_overlay_index();
        let base = Icon {
            overlay: if split_link { 0 } else { icon.overlay },
            ..*icon
        };
        let lists = self.image_lists.get_or_insert_with(SystemImageLists::load);
        let mut extracted: Option<(ThumbBitmap, bool)> = None;
        for (list, is_jumbo) in lists.candidates(target_size) {
            let Some(list) = list else { continue };
            let Some(bmp) = extract_icon_from_list(list, &base) else {
                continue;
            };
            if is_jumbo && thumb_policy::is_jumbo_corner_stub(&bmp.bgra, bmp.w, bmp.h) {
                // Keep as last resort only if smaller lists fail.
                if extracted.is_none() {
                    extracted = Some((bmp, true));
                }
                continue;
            }
            extracted = Some((bmp, false));
            break;
        }
        let mut extracted = extracted.map(|(bmp, is_stub)| {
            if is_stub {
                // Extract the legacy icon from the top-left corner instead of shrinking
                // a 256x256 canvas with empty transparent padding down to a tiny speck.
                crop_top_left_stub(bmp).scale_into(target_size)
            } else if target_size == 96 && (bmp.w, bmp.h) == (256, 256) {
                bmp.large_document_icon()
            } else if bmp.w.max(bmp.h) > target_size {
                bmp.scale_into(target_size)
            } else {
                bmp
            }
        });
        if split_link
            && let Some(icon_bmp) = extracted.as_mut()
            && let Some(badge) = self.link_overlay_for_icon(icon_bmp.w)
        {
            composite_bottom_left(icon_bmp, &badge);
        }
        let result = extracted.map(Arc::new);
        self.sized_icons.insert(key, result.clone());
        result
    }

    /// Windows' own shortcut arrow overlay as the system image list `kind` (`SHIL_*`) draws it:
    /// a transparent canvas of that list's icon size with the badge in its bottom-left corner.
    /// Stock Explorer uses the list matching the icon size of the view, so the badge is 13 px in
    /// Medium icons, Tiles and Content, 19 px in Large icons and 37 px in Extra large icons.
    pub fn link_overlay_from_list(&mut self, kind: i32) -> Option<Arc<ThumbBitmap>> {
        let key = 1000 + kind;
        if let Some(cached) = self.link_overlays.get(&key) {
            return cached.clone();
        }
        // SAFETY: SHGetImageList returns a shared system image list with a refcount we own.
        let list = unsafe { SHGetImageList::<IImageList>(kind) }.ok();
        // SAFETY: a null icon path with the documented special index asks for the link overlay.
        let overlay = unsafe { SHGetIconOverlayIndexW(PCWSTR::null(), IDO_SHGIOI_LINK as i32) };
        let result = list.filter(|_| overlay > 0).and_then(|list| {
            // SAFETY: `list` is live and `overlay` is the index the shell just returned.
            let index = unsafe { list.GetOverlayImage(overlay) }.ok()?;
            let icon = Icon {
                list: HIMAGELIST::default(),
                index,
                overlay: 0,
            };
            extract_icon_from_list(&list, &icon)
        });
        let result = result.map(Arc::new);
        self.link_overlays.insert(key, result.clone());
        result
    }

    /// The shortcut badge stock draws on an icon `icon_px` wide: the 32 px list's badge (13 px)
    /// for 32 to 64 px icons (Medium icons, Tiles, Content), the 48 px list's badge scaled to
    /// 19 px for Large icons and the 256 px list's badge scaled to 37 px for Extra large icons
    /// (measured on stock, 2026-12-19). The canvas keeps the badge in its bottom-left corner.
    pub fn link_overlay_for_icon(&mut self, icon_px: i32) -> Option<Arc<ThumbBitmap>> {
        let (kind, canvas) = match icon_px {
            ..=64 => (0, 32),
            65..=128 => (2, 46),
            _ => (4, 95),
        };
        let key = 2000 + canvas;
        if let Some(cached) = self.link_overlays.get(&key) {
            return cached.clone();
        }
        let result = self.link_overlay_from_list(kind).map(|b| {
            if b.w > canvas {
                Arc::new(b.scaled_into(canvas))
            } else {
                b
            }
        });
        self.link_overlays.insert(key, result.clone());
        result
    }

    /// Whether background icon lookups are enabled on this shell instance.
    pub fn has_async_service(&self) -> bool {
        self.service.is_some()
    }

    /// Icons that were asked for and have not arrived yet.
    pub fn pending_icons(&self) -> usize {
        self.service.as_ref().map_or(0, IconService::pending)
    }

    /// Forget per-item icons (the folder changed).
    pub fn reset_icons(&mut self) {
        self.row_tiles = None;
        if let Some(s) = &mut self.service {
            s.clear();
        }
    }

    /// Like `icon`, but with background lookups enabled it never waits: the second value is false
    /// when the icon returned is only a generic stand-in and the real one is still on its way.
    pub fn icon_or_placeholder(
        &mut self,
        full_path: &str,
        name: &str,
        is_dir: bool,
    ) -> (Option<Icon>, bool) {
        self.icon_or_placeholder_attrs(full_path, name, is_dir, 0)
    }

    /// Like `icon_or_placeholder`, knowing the item's file attributes: a compressed or encrypted
    /// file carries an overlay of its own (the blue arrows, the lock), so it is looked up by its
    /// real path like a folder instead of sharing the icon of its extension.
    pub fn icon_or_placeholder_attrs(
        &mut self,
        full_path: &str,
        name: &str,
        is_dir: bool,
        attrs: u32,
    ) -> (Option<Icon>, bool) {
        const COMPRESSED_OR_ENCRYPTED: u32 = 0x0800 | 0x4000;
        let ext = if is_dir {
            String::new()
        } else {
            name.rsplit_once('.')
                .map(|(_, e)| e.to_lowercase())
                .unwrap_or_default()
        };
        let plain = !full_path.starts_with("pidl:")
            && !is_dir
            && !ext.is_empty()
            && attrs & COMPRESSED_OR_ENCRYPTED == 0
            && !PER_FILE_ICON.contains(&ext.as_str());
        let Some(service) = &mut self.service else {
            // No background thread: ask the shell right here (the offscreen parity render).
            if plain {
                if let Some(cached) = self.ext_icons.get(&ext) {
                    return (*cached, true);
                }
                let icon = timed(0, || lookup_icon(&format!("x.{ext}"), true));
                self.ext_icons.insert(ext, icon);
                return (icon, true);
            }
            return (lookup_icon(full_path, false), true);
        };
        // Background thread: never wait. Anything not ready yet is drawn as nothing (plain files
        // and folders) or as the generic icon (items that need their own lookup).
        if plain {
            let key = format!("\u{1}ext:{ext}");
            return match service.get(&key) {
                Some(icon) => (icon, true),
                None => {
                    service.request(&key);
                    (None, false)
                }
            };
        }
        if let Some(found) = service.get(full_path) {
            return (found, true);
        }
        service.request(full_path);
        let stand_in = if is_dir {
            "\u{1}dir".to_string()
        } else {
            format!("\u{1}ext:{ext}")
        };
        let icon = match service.get(&stand_in) {
            Some(i) => i,
            None => {
                service.request(&stand_in);
                None
            }
        };
        (icon, false)
    }
}

/// Extensions whose icon can differ from file to file (or that get overlays), so they are never
/// shared by extension.
const PER_FILE_ICON: [&str; 19] = [
    "exe",
    "lnk",
    "ico",
    "cur",
    "ani",
    "icl",
    "scr",
    "url",
    "cpl",
    "msc",
    "appref-ms",
    "library-ms",
    "search-ms",
    "theme",
    "msi",
    "msix",
    "appx",
    "dll",
    "mun",
];

/// Ask the shell for a small icon. With `by_extension` the name alone decides and the disk is
/// not touched; otherwise `path` must be a real path.
pub(crate) fn lookup_icon(path: &str, by_extension: bool) -> Option<Icon> {
    if path.starts_with("pidl:") || (!by_extension && path.encode_utf16().count() >= 248) {
        return reforge_win::namespace::icon(path).map(|i| Icon {
            list: HIMAGELIST(i.list),
            index: i.index,
            overlay: i.overlay,
        });
    }
    let p = wide(path);
    let mut info = SHFILEINFOW::default();
    let attrs = if by_extension && path == "\u{1}dir" {
        FILE_ATTRIBUTE_DIRECTORY
    } else if by_extension {
        FILE_ATTRIBUTE_NORMAL
    } else {
        FILE_FLAGS_AND_ATTRIBUTES(0)
    };
    let mut flags = SHGFI_ICON | SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_OVERLAYINDEX;
    if by_extension {
        flags |= SHGFI_USEFILEATTRIBUTES;
    }
    // SAFETY: `p` is NUL-terminated, `info` is a valid out structure of the size passed.
    let list = unsafe {
        SHGetFileInfoW(
            PCWSTR(p.as_ptr()),
            attrs,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            flags,
        )
    };
    if list == 0 {
        return None;
    }
    // SHGFI_OVERLAYINDEX only works together with SHGFI_ICON, which hands us an icon to free.
    // SAFETY: `hIcon` was created by the call above and is destroyed once.
    let _ = unsafe { DestroyIcon(info.hIcon) };
    Some(Icon {
        list: HIMAGELIST(list as isize),
        index: info.iIcon & 0x00ff_ffff,
        overlay: (info.iIcon >> 24) & 0xff,
    })
}

/// Draw an icon into a device context at (x, y), with its overlay (shortcut arrow, badges).
/// `ghost` draws it half transparent, as Explorer does for hidden items. That needs
/// `ImageList_DrawIndirect` with no tint color: plain `ImageList_Draw` would tint the icon with
/// the system highlight color (measured against the reference, docs/EXPERIMENTS.md).
pub fn draw_icon(icon: &Icon, hdc: HDC, x: i32, y: i32, ghost: bool) {
    const ILD_TRANSPARENT: u32 = 0x1;
    const ILD_BLEND50: u32 = 0x4;
    const CLR_NONE: u32 = 0xFFFF_FFFF;
    let mut style = ILD_TRANSPARENT;
    if ghost {
        style |= ILD_BLEND50;
    }
    if icon.overlay > 0 {
        style |= (icon.overlay as u32) << 8; // INDEXTOOVERLAYMASK
    }
    let params = IMAGELISTDRAWPARAMS {
        cbSize: std::mem::size_of::<IMAGELISTDRAWPARAMS>() as u32,
        himl: icon.list,
        i: icon.index,
        hdcDst: hdc,
        x,
        y,
        cx: 16,
        cy: 16,
        rgbBk: COLORREF(CLR_NONE),
        rgbFg: COLORREF(CLR_NONE),
        fStyle: style,
        ..Default::default()
    };
    // SAFETY: the image list handle came from the shell, `hdc` is a live device context and
    // `params` is fully initialised with the right size.
    let _ = timed(3, || unsafe { ImageList_DrawIndirect(&params) });
}

/// Draw a shell icon at `target_size` using the matching Windows system image list
/// (`SHIL_LARGE` / `SHIL_EXTRALARGE` / `SHIL_JUMBO`), falling back down the chain if unavailable.
pub fn draw_sized_icon(icon: &Icon, hdc: HDC, x: i32, y: i32, target_size: i32, ghost: bool) {
    if target_size <= 16 {
        draw_icon(icon, hdc, x, y, ghost);
        return;
    }
    let lists = SystemImageLists::load();
    let style = ILD_TRANSPARENT.0
        | if ghost { ILD_BLEND50.0 } else { 0 }
        | if icon.overlay > 0 {
            (icon.overlay as u32) << 8
        } else {
            0
        };
    for (list, _) in lists.candidates(target_size) {
        let Some(list) = list else { continue };
        // SAFETY: `list` is a live system image list returned by SHGetImageList; the HICON is
        // destroyed once after drawing.
        let hicon = unsafe { list.GetIcon(icon.index, style) };
        if let Ok(hicon) = hicon {
            // SAFETY: `hdc` is live, `hicon` is valid and destroyed right after.
            let _ = unsafe {
                DrawIconEx(
                    hdc,
                    x,
                    y,
                    hicon,
                    target_size,
                    target_size,
                    0,
                    None,
                    DI_NORMAL,
                )
            };
            // SAFETY: `hicon` was created by `GetIcon` above and is destroyed exactly once.
            let _ = unsafe { DestroyIcon(hicon) };
            return;
        }
    }
    draw_icon(icon, hdc, x, y, ghost);
}

fn premultiply_if_straight(pixels: &mut [u32]) {
    let straight = pixels.iter().any(|&p| {
        let [b, g, r, a] = p.to_le_bytes();
        b > a || g > a || r > a
    });
    if !straight {
        return;
    }
    for p in pixels {
        let [b, g, r, a] = p.to_le_bytes();
        let mul = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
        *p = u32::from_le_bytes([mul(b), mul(g), mul(r), a]);
    }
}

/// Overlay image index of the shortcut arrow in the shell's overlay table.
fn link_overlay_index() -> i32 {
    static INDEX: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
    *INDEX.get_or_init(|| {
        // SAFETY: a null icon path with the documented special index asks for the link overlay.
        unsafe { SHGetIconOverlayIndexW(PCWSTR::null(), IDO_SHGIOI_LINK as i32) }
    })
}

/// Draw `top` over the bottom-left corner of `base` (premultiplied BGRA, source over).
fn composite_bottom_left(base: &mut ThumbBitmap, top: &ThumbBitmap) {
    let (bw, bh) = (base.w, base.h);
    for y in 0..top.h.min(bh) {
        for x in 0..top.w.min(bw) {
            let src = top.bgra[(y * top.w + x) as usize];
            let alpha = src >> 24;
            if alpha == 0 {
                continue;
            }
            let dst = &mut base.bgra[((bh - top.h + y) * bw + x) as usize];
            let [sb, sg, sr, sa] = src.to_le_bytes();
            let [db, dg, dr, da] = dst.to_le_bytes();
            let over =
                |s: u8, d: u8| (u32::from(s) + u32::from(d) * (255 - alpha) / 255).min(255) as u8;
            *dst = u32::from_le_bytes([over(sb, db), over(sg, dg), over(sr, dr), over(sa, da)]);
        }
    }
    base.opaque = false;
}

/// Crop a legacy top-left icon stub (32x32, 48x48, or up to 56x56) out of a 256x256 jumbo canvas.
fn crop_top_left_stub(bmp: ThumbBitmap) -> ThumbBitmap {
    let (uw, uh) = (bmp.w as usize, bmp.h as usize);
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    for y in 0..uh.min(56) {
        for x in 0..uw.min(56) {
            let p = bmp.bgra[y * uw + x];
            if (p >> 24) != 0 {
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    let side = if max_x < 32 && max_y < 32 {
        32
    } else if max_x < 48 && max_y < 48 {
        48
    } else {
        56
    }
    .min(uw.min(uh));
    let mut bgra = Vec::with_capacity(side * side);
    for y in 0..side {
        let row = y * uw;
        bgra.extend_from_slice(&bmp.bgra[row..row + side]);
    }
    ThumbBitmap {
        w: side as i32,
        h: side as i32,
        bgra,
        source: bmp.source,
        opaque: bmp.opaque,
        video: bmp.video,
    }
}

fn extract_icon_from_list(list: &IImageList, icon: &Icon) -> Option<ThumbBitmap> {
    let style = ILD_TRANSPARENT.0
        | if icon.overlay > 0 {
            (icon.overlay as u32) << 8
        } else {
            0
        };
    // SAFETY: `list` is a live system image list; the returned HICON is owned locally.
    let hicon = unsafe { list.GetIcon(icon.index, style) }.ok()?;
    let mut ii = ICONINFO::default();
    // SAFETY: `hicon` is valid and `ii` is a writable out struct.
    let got_info = unsafe { GetIconInfo(hicon, &mut ii) }.is_ok();
    // SAFETY: `hicon` is no longer needed once we have its bitmaps; destroy it exactly once.
    let _ = unsafe { DestroyIcon(hicon) };
    if !got_info {
        return None;
    }
    let result = if !ii.hbmColor.is_invalid() {
        read_icon_bitmaps(ii.hbmColor, ii.hbmMask)
    } else {
        None
    };
    // SAFETY: `GetIconInfo` creates owned bitmap copies that must each be deleted once.
    unsafe {
        if !ii.hbmColor.is_invalid() {
            let _ = DeleteObject(ii.hbmColor.into());
        }
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(ii.hbmMask.into());
        }
    }
    result
}

fn read_icon_bitmaps(
    hbm_color: windows::Win32::Graphics::Gdi::HBITMAP,
    hbm_mask: windows::Win32::Graphics::Gdi::HBITMAP,
) -> Option<ThumbBitmap> {
    let mut bm = BITMAP::default();
    // SAFETY: `hbm_color` is live and `bm` has room for `BITMAP`.
    let got = unsafe {
        GetObjectW(
            hbm_color.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut bm as *mut BITMAP).cast()),
        )
    };
    let (w, h) = (bm.bmWidth, bm.bmHeight);
    if got == 0 || !(1..=512).contains(&w) || !(1..=512).contains(&h) {
        return None;
    }
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0u32; (w * h) as usize];
    // SAFETY: temporary memory DC used only here; `hbm_color` is unselected; buffer matches size.
    let (lines, mask_bits, mask_stride) = unsafe {
        let hdc = CreateCompatibleDC(None);
        let lines = GetDIBits(
            hdc,
            hbm_color,
            0,
            h as u32,
            Some(bgra.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let has_alpha = bgra.iter().any(|&p| (p >> 24) != 0);
        let mut mask_bits = Vec::new();
        let stride = (w as usize).div_ceil(32) * 4;
        if lines == h && !has_alpha && !hbm_mask.is_invalid() {
            mask_bits.resize(stride * h as usize, 0xffu8);
            let mut mask_info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 1,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let _ = GetDIBits(
                hdc,
                hbm_mask,
                0,
                h as u32,
                Some(mask_bits.as_mut_ptr().cast()),
                &mut mask_info,
                DIB_RGB_COLORS,
            );
        }
        let _ = DeleteDC(hdc);
        (lines, mask_bits, stride)
    };
    if lines != h {
        return None;
    }
    if !mask_bits.is_empty() {
        thumb_policy::apply_icon_mask(&mut bgra, w as usize, h as usize, &mask_bits, mask_stride);
    } else if bgra.iter().any(|&p| (p >> 24) != 0) {
        premultiply_if_straight(&mut bgra);
    } else {
        for p in &mut bgra {
            *p |= 0xff00_0000;
        }
    }
    Some(ThumbBitmap {
        w,
        h,
        bgra,
        source: ImageSource::Icon,
        opaque: false,
        video: false,
    })
}

/// Resolve a folder's localized display name (from `desktop.ini` `LocalizedResourceName`, e.g.
/// `Screenshots` -> `Bildschirmfotos`). Fast-path gated to folders marked read-only or system,
/// matching Windows Explorer's exact rule so ordinary folders pay zero overhead.
pub fn localized_folder_name(full_path: &str, attrs: u32) -> Option<String> {
    if attrs & FILE_ATTRIBUTE_DIRECTORY.0 == 0
        || (attrs & (FILE_ATTRIBUTE_READONLY.0 | FILE_ATTRIBUTE_SYSTEM.0)) == 0
    {
        return None;
    }
    if full_path.is_empty() || full_path.starts_with("pidl:") {
        return None;
    }
    let wide_path = wide(full_path);
    // SAFETY: `wide_path` is NUL-terminated; the returned IShellItem owns its COM reference.
    let item: IShellItem =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide_path.as_ptr()), None) }.ok()?;
    // SAFETY: returns a task-allocated NUL-terminated UTF-16 string freed below.
    let raw = unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }.ok()?;
    // SAFETY: `raw` points to a valid NUL-terminated string allocated by GetDisplayName.
    let localized = unsafe { raw.to_string() }.ok();
    // SAFETY: `raw` was allocated by the COM task allocator and is freed exactly once.
    unsafe { windows::Win32::System::Com::CoTaskMemFree(Some(raw.0.cast())) };
    let localized = localized?;
    if localized.is_empty() {
        return None;
    }
    let leaf = full_path
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(full_path);
    (localized != leaf).then_some(localized)
}

#[allow(dead_code)]
const _: SHGFI_FLAGS = SHGFI_SMALLICON;
