//! Shell namespace access. COM and PIDL pointers never escape these safe entry points.

use crate::item_id::ItemId;

thread_local! { static TEST_NO_DIALOGS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

/// The standalone selftest logs failures instead of waiting for a modal error dialog.
pub fn suppress_dialogs_for_selftest() {
    TEST_NO_DIALOGS.with(|flag| flag.set(true));
}
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::{E_ABORT, E_INVALIDARG, HWND, LPARAM, PROPERTYKEY},
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
            SystemServices::*,
        },
        UI::{
            Shell::{Common::ITEMIDLIST, PropertiesSystem::PSGetPropertyKeyFromName, *},
            WindowsAndMessaging::*,
        },
    },
    core::{Error, GUID, PCSTR, PCWSTR, Result},
};

#[derive(Clone, Debug)]
pub struct Target {
    pub id: String,
    pub name: String,
    pub filesystem: Option<String>,
}

#[derive(Clone, Debug)]
pub struct NamespaceItem {
    /// The text of the folder's own columns (`NamespaceListing::columns`, same order), from
    /// `IShellFolder2::GetDetailsOf`. In the Recycle Bin: origin, type, size. Empty for ordinary
    /// folders, whose columns are the standard ones.
    pub details: Vec<String>,
    /// The number behind each column in `details`, when the property is one (to sort by).
    pub numbers: Vec<Option<u64>>,
    /// The item has a size of its own (`System.Size`). Libraries, printers and apps have none.
    pub has_size: bool,
    pub id: String,
    pub name: String,
    /// The name the folder itself gives in its first column (`GetDetailsOf`), which it sorts by:
    /// Recent shows a link as its target's name but sorts it by its own, a localized name stays
    /// localized. Empty when the folder says nothing.
    pub sort_name: String,
    pub parsing_name: String,
    pub filesystem: Option<String>,
    pub type_name: String,
    pub attrs: u32,
    pub capabilities: u32,
    pub size: u64,
    pub modified: u64,
    pub created: u64,
    pub accessed: u64,
    /// Windows' own location text of a `Start` item ("Lokal gespeichert", "Volume (X:)"),
    /// empty outside `Start`.
    pub home_location: String,
    /// Pinned to quick access (`Start` items only).
    pub home_pinned: bool,
    /// Picture or video size in pixels (Gallery items only), `(0, 0)` when unknown.
    pub pixels: (u32, u32),
}

#[derive(Clone, Debug)]
pub struct NamespaceListing {
    pub target: Target,
    pub parent: Option<Target>,
    pub breadcrumbs: Vec<Target>,
    pub items: Vec<NamespaceItem>,
    pub first_item_ms: Option<f64>,
    pub complete_ms: f64,
    /// A physical destination is usable only for real directories, never ZIP containers.
    pub writable_path: Option<String>,
    /// The folder's view is drawn by Windows (Control Panel, Fonts, ...): `items` is empty and
    /// the caller hosts the view instead of listing.
    pub hosted: Option<crate::hosted_kind::HostKind>,
    /// The folder's own columns whose text is in each item's `details`: everything the folder
    /// shows besides the standard Name, Date modified and Type (and Size, except in an archive).
    pub columns: Vec<crate::folder_view::FolderColumn>,
    /// What the folder shows under each name in Tiles (`System.PropList.TileInfo`, a property
    /// list such as "prop:System.Printer.QueueSize;System.Printer.Status"). `None` in an ordinary
    /// folder, where the file type decides; empty when the folder asks for the name alone.
    pub tile_info: Option<String>,
}

pub(crate) struct Apartment(bool);
impl Apartment {
    pub(crate) fn enter() -> Result<Self> {
        // SAFETY: initializes this thread only. A successful call is balanced in Drop.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_err() && hr != windows::Win32::Foundation::RPC_E_CHANGED_MODE {
            hr.ok()?;
        }
        Ok(Self(hr.is_ok()))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: exactly balances this guard's successful CoInitializeEx.
            unsafe { CoUninitialize() };
        }
    }
}

struct OwnedPidl(*mut ITEMIDLIST);
impl Drop for OwnedPidl {
    fn drop(&mut self) {
        // SAFETY: owns a PIDL returned by the shell task allocator, freed exactly once.
        unsafe { CoTaskMemFree(Some(self.0.cast())) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The item ID of a path, a `shell:` name, `::{...}` or an already encoded `pidl:` ID.
pub(crate) fn resolve(s: &str) -> Result<ItemId> {
    if s.starts_with("pidl:") {
        return ItemId::decode(s).ok_or_else(|| E_INVALIDARG.into());
    }
    let s = match s.to_ascii_lowercase().as_str() {
        "shell:recyclebinfolder" => "::{645FF040-5081-101B-9F08-00AA002F954E}",
        "shell:home" => "::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}",
        "shell:quick access" | "shell:quickaccess" => {
            "shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}"
        }
        "shell:gallery" => "::{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}",
        "shell:networkplacesfolder" => "::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}",
        "shell:mycomputerfolder" => "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
        "shell:onedrive" => "::{018D5C66-4533-4307-9B53-224DE2ED1FE6}",
        _ => s,
    };
    if s.eq_ignore_ascii_case("shell:Downloads") {
        // SAFETY: documented Downloads known-folder ID, read-only lookup, no creation flags.
        let pidl = OwnedPidl(unsafe {
            SHGetKnownFolderIDList(
                &GUID::from_u128(0x374de290_123f_4565_9164_39c4925e467b),
                0,
                None,
            )?
        });
        return copy_id(pidl.0);
    }
    let s = s.to_string();
    if s.to_ascii_lowercase().starts_with("shell:") && !s.starts_with("shell:::") {
        let canonical = wide(&s[6..]);
        // SAFETY: this documented COM manager resolves the user's known folders, without
        // creating folders or changing redirection settings. All objects stay on this thread.
        let known = unsafe {
            let manager: IKnownFolderManager = windows::Win32::System::Com::CoCreateInstance(
                &KnownFolderManager,
                None,
                windows::Win32::System::Com::CLSCTX_INPROC_SERVER,
            )?;
            manager
                .GetFolderByName(PCWSTR(canonical.as_ptr()))
                .and_then(|f| f.GetIDList(0))
        };
        if let Ok(raw) = known {
            return copy_id(OwnedPidl(raw).0);
        }
    }
    if s.encode_utf16().count() >= 248 {
        let path: Vec<u16> = s.encode_utf16().collect();
        if crate::namespace_path::components(&path).is_some() {
            return long_path_id(&path);
        }
    }
    let name = wide(&s);
    let mut raw = std::ptr::null_mut();
    // SAFETY: name is NUL terminated; raw receives one owned absolute PIDL.
    let parsed = unsafe { SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut raw, 0, None) };
    if let Err(error) = parsed {
        let alternative = if let Some(tail) = s.strip_prefix("shell:::") {
            format!("::{tail}")
        } else if s.starts_with("::{") {
            format!("shell:{s}")
        } else {
            return Err(error);
        };
        let alternative = wide(&alternative);
        // SAFETY: alternative is NUL terminated; shell parsing forms are tried read-only.
        unsafe { SHParseDisplayName(PCWSTR(alternative.as_ptr()), None, &mut raw, 0, None)? };
    }
    let pidl = OwnedPidl(raw);
    copy_id(pidl.0)
}

fn copy_id(raw: *const ITEMIDLIST) -> Result<ItemId> {
    if raw.is_null() {
        return Err(E_INVALIDARG.into());
    }
    // SAFETY: callers pass a live PIDL allocated by the shell. Its exact byte size includes NUL.
    let bytes =
        unsafe { std::slice::from_raw_parts(raw.cast::<u8>(), ILGetSize(Some(raw)) as usize) };
    ItemId::from_bytes(bytes).ok_or_else(|| E_INVALIDARG.into())
}

fn long_path_id(path: &[u16]) -> Result<ItemId> {
    let components =
        crate::namespace_path::components(path).ok_or_else(|| Error::from(E_INVALIDARG))?;
    let mut root = components[0].clone();
    root.push(0);
    let mut raw = std::ptr::null_mut();
    // SAFETY: parse only the short drive/share root, not the overlong full path.
    unsafe { SHParseDisplayName(PCWSTR(root.as_ptr()), None, &mut raw, 0, None)? };
    let mut absolute = OwnedPidl(raw);
    for component in &components[1..] {
        // SAFETY: current absolute PIDL owns the parent folder and remains live through binding.
        let folder: IShellFolder = unsafe { SHBindToObject(None, absolute.0, None)? };
        let mut part = component.clone();
        part.push(0);
        let mut relative = std::ptr::null_mut();
        let mut attrs = 0;
        // SAFETY: one NUL terminated component, no HWND or UI; child PIDL is task allocated.
        unsafe {
            folder.ParseDisplayName(
                HWND::default(),
                None,
                PCWSTR(part.as_ptr()),
                None,
                &mut relative,
                &mut attrs,
            )?
        };
        let relative = OwnedPidl(relative);
        // SAFETY: two live shell-allocated IDs; new absolute PIDL is independently owned.
        let combined = OwnedPidl(unsafe { ILCombine(Some(absolute.0), Some(relative.0)) });
        if combined.0.is_null() {
            return Err(windows::Win32::Foundation::E_OUTOFMEMORY.into());
        }
        absolute = combined;
    }
    copy_id(absolute.0)
}

pub fn shell_item_from_path(path: &std::path::Path) -> Result<IShellItem> {
    use std::os::windows::ffi::OsStrExt;
    let mut name: Vec<u16> = path.as_os_str().encode_wide().collect();
    if name.contains(&0) {
        return Err(E_INVALIDARG.into());
    }
    if name.len() >= 248 && crate::namespace_path::components(&name).is_some() {
        let id = long_path_id(&name)?;
        // SAFETY: validated absolute ID remains live; result owns its reference.
        return unsafe { SHCreateItemFromIDList(id.as_ptr()) };
    }
    name.push(0);
    // SAFETY: exact UTF-16, NUL terminated, preserving non-Unicode filesystem names.
    unsafe { SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None) }
}

fn name(id: &ItemId, kind: SIGDN) -> Result<String> {
    // SAFETY: validated ID is live for the call. Returned name uses the task allocator.
    let text = unsafe { SHGetNameFromIDList(id.as_ptr(), kind)? };
    // SAFETY: shell returned a NUL-terminated allocation which is freed after copying.
    let result = unsafe { text.to_string() };
    // SAFETY: text is owned and was allocated by SHGetNameFromIDList.
    unsafe { CoTaskMemFree(Some(text.0.cast())) };
    Ok(result?)
}

/// The file system path of an item, when it has one.
pub(crate) fn filesystem_path(id: &ItemId) -> Option<String> {
    name(id, SIGDN_FILESYSPATH).ok()
}

/// `%WINDIR%\Fonts`, looked up once.
fn fonts_dir() -> &'static str {
    static DIR: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        format!("{}\\Fonts", root.trim_end_matches('\\'))
    })
}

/// Whether a file system path is the Fonts folder (a string compare, no disk access).
pub fn is_fonts_path(path: &str) -> bool {
    path.trim_end_matches('\\')
        .rsplit('\\')
        .next()
        .is_some_and(|last| last.eq_ignore_ascii_case("Fonts"))
        && crate::hosted_kind::is_fonts_path(path, fonts_dir())
}

/// Classify a typed path, known shell alias or desktop-absolute parsing name without shell calls.
pub fn hosted_kind(location: &str) -> Option<crate::hosted_kind::HostKind> {
    crate::hosted_kind::classify(location, fonts_dir())
}

fn target(id: &ItemId) -> Result<Target> {
    Ok(Target {
        id: id.encode(),
        name: name(id, SIGDN_NORMALDISPLAY)?,
        // A folder inside an archive has no file system path; its parsing name is the archive's
        // path and the way in.
        filesystem: name(id, SIGDN_FILESYSPATH).ok().or_else(|| {
            name(id, SIGDN_DESKTOPABSOLUTEPARSING)
                .ok()
                .filter(|p| p.to_ascii_lowercase().contains(".zip\\"))
        }),
    })
}

/// Stock's Desktop window lists the folder's own order (system places first, then the files) and
/// leaves out the second, category view Control Panel.
fn order_desktop(folder: &IShellFolder, items: &mut Vec<NamespaceItem>) {
    items.retain(|item| {
        !item
            .parsing_name
            .eq_ignore_ascii_case("::{5399E694-6CE5-4D6C-8FCE-1D8870FDCBA0}")
    });
    // A child of the Desktop has the same absolute and relative ID.
    let mut ordered: Vec<(Option<ItemId>, NamespaceItem)> = std::mem::take(items)
        .into_iter()
        .map(|item| (ItemId::decode(&item.id), item))
        .collect();
    ordered.sort_by(|(a, _), (b, _)| match (a, b) {
        (Some(a), Some(b)) => {
            // SAFETY: both IDs are validated children of `folder`; the low word of the result is
            // the signed order.
            let order = unsafe { folder.CompareIDs(LPARAM(0), a.as_ptr(), b.as_ptr()) };
            (order.0 as i16).cmp(&0)
        }
        _ => std::cmp::Ordering::Equal,
    });
    items.extend(ordered.into_iter().map(|(_, item)| item));
}

fn parent(id: &ItemId) -> Result<Option<ItemId>> {
    // SAFETY: the shell item owns its own reference to this live absolute PIDL.
    let item: IShellItem = unsafe { SHCreateItemFromIDList(id.as_ptr())? };
    // SAFETY: GetParent returns an owned COM reference, absent for the Desktop root.
    let Ok(parent) = (unsafe { item.GetParent() }) else {
        return Ok(None);
    };
    // SAFETY: parent is live; SHGetIDListFromObject returns one task-allocated PIDL.
    let raw = OwnedPidl(unsafe { SHGetIDListFromObject(&parent)? });
    Ok(Some(copy_id(raw.0)?))
}

fn key(s: &str) -> Result<PROPERTYKEY> {
    let s = wide(s);
    let mut key = PROPERTYKEY::default();
    // SAFETY: NUL terminated property name, writable out parameter.
    unsafe { PSGetPropertyKeyFromName(PCWSTR(s.as_ptr()), &mut key)? };
    Ok(key)
}

/// A property of the item with this parsing name or ID, as the text Windows formats for it.
pub fn property_text(parsing_name: &str, property: &str) -> Option<String> {
    let _com = Apartment::enter().ok()?;
    let id = resolve(parsing_name).ok()?;
    let key = key(property).ok()?;
    // SAFETY: a validated ID and a live key; the allocated string is freed after copying.
    unsafe {
        let item: IShellItem2 = SHCreateItemFromIDList(id.as_ptr()).ok()?;
        let value = item.GetString(&key).ok()?;
        let text = value.to_string().ok();
        CoTaskMemFree(Some(value.0.cast()));
        text.filter(|t| !t.is_empty())
    }
}

/// The name Windows shows for a property, such as "Pfad" for `System.Home.ItemFolderPathDisplay`.
pub fn property_label(property: &str) -> Option<String> {
    use windows::Win32::UI::Shell::PropertiesSystem::{
        IPropertyDescription, PSGetPropertyDescription,
    };
    use windows::core::Interface;
    let _com = Apartment::enter().ok()?;
    let key = key(property).ok()?;
    // SAFETY: a live key; the description and its allocated name are released here.
    unsafe {
        let mut raw = std::ptr::null_mut();
        PSGetPropertyDescription(&key, &IPropertyDescription::IID, &mut raw).ok()?;
        let description = IPropertyDescription::from_raw(raw);
        let name = description.GetDisplayName().ok()?;
        let text = name.to_string().ok();
        CoTaskMemFree(Some(name.0.cast()));
        text.filter(|t| !t.is_empty())
    }
}

fn checked<T>(stage: &str, result: Result<T>) -> Result<T> {
    result.inspect_err(|e| eprintln!("shell {stage}: HRESULT 0x{:08x}", e.code().0 as u32))
}

fn is_gallery_location(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    lower == "shell:gallery" || lower.contains("e88865ea-0e1c-4e20-9aa6-edcd0212c87c")
}

fn is_gallery_media_ext(ext: &str) -> bool {
    matches!(
        ext,
        "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "avif"
            | "bmp"
            | "gif"
            | "heic"
            | "mp4"
            | "mkv"
            | "mov"
            | "webm"
            | "avi"
    )
}

fn gallery_type_name(ext: &str, cache: &mut std::collections::HashMap<String, String>) -> String {
    if let Some(cached) = cache.get(ext) {
        return cached.clone();
    }
    let dummy = wide(&format!("x.{ext}"));
    let mut info = SHFILEINFOW::default();
    // SAFETY: `dummy` is NUL-terminated and `info` is a valid output buffer of the stated size.
    unsafe {
        SHGetFileInfoW(
            PCWSTR(dummy.as_ptr()),
            windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES,
        );
    }
    let len = info
        .szTypeName
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szTypeName.len());
    let name = String::from_utf16_lossy(&info.szTypeName[..len]);
    cache.insert(ext.to_string(), name.clone());
    name
}

fn gallery_roots() -> Vec<std::path::PathBuf> {
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push_root = |path: std::path::PathBuf| {
        if !path.is_dir() {
            return;
        }
        let key = path.to_string_lossy().to_lowercase();
        let key = key.trim_end_matches(['\\', '/']).to_string();
        if seen.insert(key) {
            roots.push(path);
        }
    };
    // SAFETY: documented read-only known-folder lookup; the returned PWSTR is freed once.
    if let Ok(raw) = unsafe { SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None) } {
        // SAFETY: `raw` is a NUL-terminated task-allocated string from SHGetKnownFolderPath.
        let path = unsafe { raw.to_string() }.ok();
        // SAFETY: `raw` was allocated by the COM task allocator and is freed once.
        unsafe { CoTaskMemFree(Some(raw.0.cast())) };
        if let Some(p) = path {
            push_root(std::path::PathBuf::from(p));
        }
    }
    for var in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Some(base) = std::env::var_os(var) {
            let base = std::path::PathBuf::from(base);
            push_root(base.join("Pictures"));
            push_root(base.join("Bilder"));
        }
    }
    roots
}

/// The Gallery's picture folders as `(label, path)`, labelled like stock's `Sammlung` menu: the
/// folder's display name, with the account for folders inside OneDrive.
pub fn gallery_folders() -> Vec<(String, String)> {
    let display = |path: &std::path::Path| {
        let text = path.to_string_lossy();
        resolve(&text)
            .and_then(|id| name(&id, SIGDN_NORMALDISPLAY))
            .unwrap_or_else(|_| text.into_owned())
    };
    let onedrive = std::env::var_os("OneDrive").map(std::path::PathBuf::from);
    gallery_roots()
        .into_iter()
        .map(|root| {
            let folder = display(&root);
            let label = match &onedrive {
                Some(base) if root.starts_with(base) => format!("{folder} ({})", display(base)),
                _ => folder,
            };
            (label, root.to_string_lossy().into_owned())
        })
        .collect()
}

struct GalleryWalk<'a> {
    cancel: &'a AtomicBool,
    seen_files: std::collections::HashSet<String>,
    type_cache: std::collections::HashMap<String, String>,
    items: Vec<NamespaceItem>,
    first_item_ms: Option<f64>,
    start: Instant,
}

impl GalleryWalk<'_> {
    fn walk_dir(&mut self, dir: &std::path::Path, depth: usize) -> Result<()> {
        use std::os::windows::fs::MetadataExt;
        const MAX_DEPTH: usize = 6;
        const HIDDEN_OR_SYSTEM: u32 = windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN.0
            | windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_SYSTEM.0;

        if depth > MAX_DEPTH {
            return Ok(());
        }
        if self.cancel.load(Ordering::Acquire) {
            return Err(E_ABORT.into());
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            if self.cancel.load(Ordering::Acquire) {
                return Err(E_ABORT.into());
            }
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let attrs = meta.file_attributes();
            if attrs & HIDDEN_OR_SYSTEM != 0 {
                continue;
            }
            if meta.is_dir() {
                self.walk_dir(&path, depth + 1)?;
                continue;
            }
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            let ext_lower = ext.to_ascii_lowercase();
            if !is_gallery_media_ext(&ext_lower) {
                continue;
            }
            let full = path.to_string_lossy().to_string();
            if !self.seen_files.insert(full.to_lowercase()) {
                continue;
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| full.clone());
            let id = full.clone();
            self.first_item_ms
                .get_or_insert_with(|| self.start.elapsed().as_secs_f64() * 1000.0);
            self.items.push(NamespaceItem {
                details: Vec::new(),
                numbers: Vec::new(),
                has_size: true,
                id,
                sort_name: name.clone(),
                name,
                parsing_name: full.clone(),
                filesystem: Some(full),
                type_name: gallery_type_name(&ext_lower, &mut self.type_cache),
                attrs,
                capabilities: (SFGAO_FILESYSTEM
                    | SFGAO_CANCOPY
                    | SFGAO_CANMOVE
                    | SFGAO_CANDELETE
                    | SFGAO_CANRENAME)
                    .0,
                size: meta.file_size(),
                modified: meta.last_write_time(),
                created: meta.creation_time(),
                accessed: meta.last_access_time(),
                home_location: String::new(),
                home_pinned: false,
                pixels: (0, 0),
            });
        }
        Ok(())
    }
}

/// Fill in `pixels` for every Gallery item: picture headers are parsed directly, the rest (videos,
/// HEIC, AVIF) asks the property system. Spread over several threads: each file is opened once.
fn read_pixel_sizes(items: &mut [NamespaceItem], cancel: &AtomicBool) {
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let chunk = items.len().div_ceil(workers).max(1);
    std::thread::scope(|scope| {
        for part in items.chunks_mut(chunk) {
            scope.spawn(move || {
                let _com = Apartment::enter();
                for item in part {
                    if cancel.load(Ordering::Acquire) {
                        return;
                    }
                    item.pixels = pixel_size(&item.parsing_name);
                }
            });
        }
    });
}

fn pixel_size(path: &str) -> (u32, u32) {
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let keys = match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" => {
            let size = std::fs::File::open(path).ok().and_then(|file| {
                crate::image_size::image_size(&mut std::io::BufReader::with_capacity(4096, file))
            });
            if let Some(size) = size {
                return size;
            }
            ["System.Image.HorizontalSize", "System.Image.VerticalSize"]
        }
        "heic" | "avif" => ["System.Image.HorizontalSize", "System.Image.VerticalSize"],
        _ => ["System.Video.FrameWidth", "System.Video.FrameHeight"],
    };
    property_size(path, keys).unwrap_or((0, 0))
}

fn property_size(path: &str, keys: [&str; 2]) -> Option<(u32, u32)> {
    let path = wide(path);
    let (width, height) = (key(keys[0]).ok()?, key(keys[1]).ok()?);
    // SAFETY: the path is NUL terminated; the item and both keys are live for the two reads.
    unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None).ok()?;
        Some((item.GetUInt32(&width).ok()?, item.GetUInt32(&height).ok()?))
    }
}

fn synthesize_gallery(
    location: &str,
    cancel: &AtomicBool,
    start: Instant,
) -> Result<NamespaceListing> {
    let title = resolve(location)
        .and_then(|id| name(&id, SIGDN_NORMALDISPLAY))
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Galerie".to_string());
    let folder_target = Target {
        id: "shell:Gallery".to_string(),
        name: title,
        filesystem: None,
    };
    let mut walk = GalleryWalk {
        cancel,
        seen_files: std::collections::HashSet::new(),
        type_cache: std::collections::HashMap::new(),
        items: Vec::new(),
        first_item_ms: None,
        start,
    };
    for root in gallery_roots() {
        walk.walk_dir(&root, 0)?;
    }
    walk.items.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.name.cmp(&b.name))
    });
    read_pixel_sizes(&mut walk.items, cancel);
    // Stock goes up from the Gallery to its shell parent, the Desktop.
    let parent = resolve(location)
        .and_then(|id| parent(&id))
        .ok()
        .flatten()
        .and_then(|id| target(&id).ok());
    Ok(NamespaceListing {
        target: folder_target.clone(),
        parent,
        breadcrumbs: vec![folder_target],
        items: walk.items,
        first_item_ms: walk.first_item_ms,
        complete_ms: start.elapsed().as_secs_f64() * 1000.0,
        writable_path: None,
        hosted: None,
        columns: Vec::new(),
        tile_info: None,
    })
}

/// Whether `id` (a `shell:` name or an encoded ID list) is the Recycle Bin.
pub fn is_recycle_bin_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower.contains("recyclebinfolder")
        || lower.contains("645ff040-5081-101b-9f08-00aa002f954e")
        || lower.contains("40f05f6481501b109f0800aa002f954e")
}

/// Whether `id` (a `shell:` name or an encoded ID list) is the Recent Items folder.
pub fn is_recent_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower == "shell:recent"
        || lower.contains("22877a6d-37a1-461a-91b0-dbda5aaebc99")
        || lower.contains("6d7a8722a1371a4691b0dbda5aaebc99")
}

/// Whether `id` (a `shell:` name or an encoded ID list) is the Applications folder.
pub fn is_apps_folder_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower == "shell:appsfolder"
        || lower.contains("4234d49b-0245-4df3-b780-3893943456e1")
        || lower.contains("9bd434424502f34db7803893943456e1")
}

/// Ask a yes/no question before an action that changes many files. "No" is the default.
pub fn confirm(owner: HWND, text: &str, title: &str) -> bool {
    if TEST_NO_DIALOGS.with(std::cell::Cell::get) {
        return false;
    }
    let (text, title) = (wide(text), wide(title));
    // SAFETY: owner is our live window; both strings are NUL terminated and outlive the call.
    let answer = unsafe {
        MessageBoxW(
            Some(owner),
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        )
    };
    answer == IDYES
}

/// Enumerate with no owner window: providers must fail silently if they need UI.
/// Cancellation is checked between provider calls, whose implementations may block.
pub fn enumerate(location: &str, cancel: &AtomicBool) -> Result<NamespaceListing> {
    let start = Instant::now();
    let _com = Apartment::enter()?;
    if is_gallery_location(location) {
        return synthesize_gallery(location, cancel, start);
    }
    enumerate_shell(location, cancel, start, true)
}

/// List items using the regular shell enumeration if the native view could not be opened.
pub fn enumerate_hosted_fallback(location: &str, cancel: &AtomicBool) -> Result<NamespaceListing> {
    let _com = Apartment::enter()?;
    enumerate_shell(location, cancel, Instant::now(), false)
}

/// A size as stock's folders write it where they report sizes in whole kilobytes ("1 KB").
fn kilobytes(bytes: u64) -> String {
    let mut buffer = [0u16; 64];
    // SAFETY: the buffer is writable and outlives the call; the result points into it.
    unsafe {
        StrFormatKBSizeW(bytes as i64, &mut buffer);
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

/// The number behind a column of an item, `None` when the property is not a number.
fn column_number(folder: &IShellFolder2, item: &IShellItem2, column: u32) -> Option<u64> {
    let mut key = PROPERTYKEY::default();
    // SAFETY: valid out parameter; the property is read from the live item.
    unsafe {
        folder
            .MapColumnToSCID(column, &mut key)
            .ok()
            .and_then(|()| item.GetUInt64(&key).ok())
    }
}

/// A numeric column of an item as a folder's own view writes it, `None` for any other column.
fn column_text(folder: &IShellFolder2, item: &IShellItem2, column: u32) -> Option<String> {
    let mut key = PROPERTYKEY::default();
    // SAFETY: valid out parameter.
    unsafe { folder.MapColumnToSCID(column, &mut key).ok()? };
    // SAFETY: the property is read from the live item.
    unsafe { item.GetUInt64(&key).ok()? };
    crate::item_props::format_item_property(item, &key)
}

/// One detail column of an item as text.
pub(crate) fn detail_text(folder: &IShellFolder2, child: *mut ITEMIDLIST, column: u32) -> String {
    let mut details = windows::Win32::UI::Shell::Common::SHELLDETAILS::default();
    // SAFETY: `child` is a live relative PIDL of this folder and `details` a valid out structure;
    // the STRRET is converted (and freed) by StrRetToBufW.
    unsafe {
        if folder
            .GetDetailsOf(child.cast_const(), column, &mut details)
            .is_err()
        {
            return String::new();
        }
        let mut buffer = [0u16; 260];
        // The structure is packed: work on an aligned copy of the STRRET.
        let mut string = std::ptr::addr_of!(details.str).read_unaligned();
        if StrRetToBufW(&mut string, Some(child.cast_const()), &mut buffer).is_err() {
            return String::new();
        }
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..end])
    }
}

fn enumerate_shell(
    location: &str,
    cancel: &AtomicBool,
    start: Instant,
    allow_hosted: bool,
) -> Result<NamespaceListing> {
    let id = checked("resolve folder", resolve(location))?;
    // SAFETY: id is a validated absolute PIDL. COM references remain on this thread.
    let folder: IShellFolder = checked("bind folder", unsafe {
        SHBindToObject(None, id.as_ptr(), None)
    })?;
    let folder_target = checked("folder display name", target(&id))?;
    let parent_id = checked("parent", parent(&id))?;
    let parent_target = parent_id.as_ref().map(target).transpose()?;
    let mut breadcrumbs = vec![folder_target.clone()];
    let mut next = parent_id;
    for _ in 0..64 {
        let Some(p) = next else {
            break;
        };
        let part = target(&p)?;
        if breadcrumbs.iter().any(|b| b.id == part.id) {
            break;
        }
        // The Desktop namespace root (`pidl:0000`) is omitted from address breadcrumbs when a
        // more specific location follows it (e.g. `Dieser PC`, `Start`), matching stock Explorer.
        if part.id.eq_ignore_ascii_case("pidl:0000") && !breadcrumbs.is_empty() {
            break;
        }
        breadcrumbs.push(part);
        next = parent(&p)?;
    }
    breadcrumbs.reverse();
    if allow_hosted {
        let kind = name(&id, SIGDN_DESKTOPABSOLUTEPARSING)
            .ok()
            .as_deref()
            .and_then(hosted_kind)
            .or_else(|| folder_target.filesystem.as_deref().and_then(hosted_kind))
            .or_else(|| hosted_kind(location));
        if let Some(kind) = kind {
            return Ok(NamespaceListing {
                target: folder_target,
                parent: parent_target,
                breadcrumbs,
                items: Vec::new(),
                first_item_ms: None,
                complete_ms: start.elapsed().as_secs_f64() * 1000.0,
                writable_path: None,
                hosted: Some(kind),
                columns: Vec::new(),
                tile_info: None,
            });
        }
    }
    let mut flags = SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0;
    let mut state = SHELLFLAGSTATE::default();
    // SAFETY: read-only Explorer visibility query, valid output structure.
    unsafe { SHGetSettings(&mut state, (SSF_SHOWALLOBJECTS | SSF_SHOWSYSFILES).0) };
    if state._bitfield & 1 != 0 {
        flags |= SHCONTF_INCLUDEHIDDEN.0;
    }
    if state._bitfield & 8 != 0 {
        flags |= SHCONTF_INCLUDESUPERHIDDEN.0;
    }
    let mut enumerator = None;
    // SAFETY: no HWND means shell extensions cannot show credential/media dialogs.
    unsafe {
        checked(
            "EnumObjects",
            folder
                .EnumObjects(HWND::default(), flags as u32, &mut enumerator)
                .ok(),
        )?
    };
    let (size_key, date_key, type_key, attrs_key) = (
        key("System.Size")?,
        key("System.DateModified")?,
        key("System.ItemTypeText")?,
        key("System.FileAttributes")?,
    );
    let created_key = key("System.DateCreated").ok();
    let accessed_key = key("System.DateAccessed").ok();
    // `Start` items carry two properties of their own.
    let id_lower = folder_target.id.to_ascii_lowercase();
    let is_home = id_lower.contains("f874310e-b6b7-47dc-bc84-b9e6b38f5903")
        || id_lower.contains("0e3174f8b7b6dc47bc84b9e6b38f5903");
    let home_location_key = key("System.Home.ItemFolderPathDisplay")
        .ok()
        .filter(|_| is_home);
    let home_pinned_key = key("System.Home.IsPinned").ok().filter(|_| is_home);
    // A deleted item is listed under its old name, with where it was and when it went.
    let is_bin = is_recycle_bin_id(&folder_target.id);
    let bin_keys = is_bin
        .then(|| {
            Some((
                key("System.ItemNameDisplay").ok()?,
                key("System.Recycle.DeletedFrom").ok()?,
                key("System.Recycle.DateDeleted").ok()?,
            ))
        })
        .flatten();
    let mut items = Vec::new();
    let mut first_item_ms = None;
    let mut tile_info: Option<String> = None;
    // SFGAO_STREAM distinguishes archive containers from ordinary filesystem folders; a folder
    // inside an archive reports a path that is not a directory on disk.
    // SAFETY: creates a local COM reference and reads its documented attribute flags.
    let plain_fs = unsafe {
        let item: IShellItem = SHCreateItemFromIDList(id.as_ptr())?;
        let attrs = checked(
            "folder capabilities",
            item.GetAttributes(SFGAO_FILESYSTEM | SFGAO_STREAM),
        )?;
        let stream = attrs.contains(SFGAO_STREAM);
        let on_disk = folder_target
            .filesystem
            .as_deref()
            .is_some_and(|p| std::path::Path::new(p).is_dir());
        attrs.contains(SFGAO_FILESYSTEM) && !stream && on_disk
    };
    // Any other folder has columns of its own (an archive: compressed size, password, size in whole
    // kilobytes, ratio; printers: documents, status; the network: workgroup, address). Windows lists
    // them and the folder gives the text of each per item; the name, dates and type are read the
    // usual way.
    let folder2: Option<IShellFolder2> = windows::core::Interface::cast(&folder).ok();
    let columns: Vec<crate::folder_view::FolderColumn> = match (&folder2, plain_fs || is_bin) {
        (Some(folder2), false) => crate::folder_view::folder_columns(folder2)
            .into_iter()
            .filter(|c| {
                !matches!(
                    c.property.as_str(),
                    "System.ItemNameDisplay"
                        | "System.DateModified"
                        | "System.ItemTypeText"
                        | "System.DateCreated"
                        | "System.DateAccessed"
                )
            })
            .collect(),
        _ => Vec::new(),
    };
    if let Some(enumerator) = enumerator {
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(E_ABORT.into());
            }
            let mut raw = [std::ptr::null_mut()];
            let mut fetched = 0;
            // SAFETY: enumerator writes one owned relative PIDL to the one-element array.
            let hr = unsafe { enumerator.Next(&mut raw, Some(&mut fetched)) };
            checked("Next", hr.ok())?;
            if fetched == 0 {
                break;
            }
            let child = OwnedPidl(raw[0]);
            first_item_ms.get_or_insert_with(|| start.elapsed().as_secs_f64() * 1000.0);
            // SAFETY: valid parent and relative child allocated by this folder's enumerator.
            let combined = OwnedPidl(unsafe { ILCombine(Some(id.as_ptr()), Some(child.0)) });
            let child_id = copy_id(combined.0)?;
            let mut capabilities = (SFGAO_FOLDER
                | SFGAO_BROWSABLE
                | SFGAO_HIDDEN
                | SFGAO_FILESYSTEM
                | SFGAO_CANCOPY
                | SFGAO_CANMOVE
                | SFGAO_CANDELETE
                | SFGAO_CANRENAME)
                .0;
            // SAFETY: child is directly from this folder; the mask is a valid in/out DWORD.
            checked("child attributes", unsafe {
                folder.GetAttributesOf(&[child.0.cast_const()], &mut capabilities)
            })?;
            // SAFETY: creates an owned item reference for the combined absolute PIDL.
            let item: IShellItem2 = checked("child item", unsafe {
                SHCreateItemFromIDList(child_id.as_ptr())
            })?;
            // SAFETY: keys are live property keys; getters return owned values and allocations.
            let (size_value, modified, created, accessed, mut attrs, type_name) = unsafe {
                let ft_u64 = |ft: windows::Win32::Foundation::FILETIME| {
                    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
                };
                let date = item.GetFileTime(&date_key).unwrap_or_default();
                let created = created_key
                    .as_ref()
                    .and_then(|k| item.GetFileTime(k).ok())
                    .map_or(0, ft_u64);
                let accessed = accessed_key
                    .as_ref()
                    .and_then(|k| item.GetFileTime(k).ok())
                    .map_or(0, ft_u64);
                let type_name = match item.GetString(&type_key) {
                    Ok(text) => {
                        let s = text.to_string().unwrap_or_default();
                        CoTaskMemFree(Some(text.0.cast()));
                        s
                    }
                    Err(_) => String::new(),
                };
                (
                    item.GetUInt64(&size_key).ok(),
                    ft_u64(date),
                    created,
                    accessed,
                    item.GetUInt32(&attrs_key).unwrap_or(0),
                    type_name,
                )
            };
            // SAFETY: live property keys; the returned string is freed after copying.
            let (home_location, home_pinned) = unsafe {
                let location = home_location_key
                    .as_ref()
                    .and_then(|k| item.GetString(k).ok())
                    .map_or_else(String::new, |text| {
                        let s = text.to_string().unwrap_or_default();
                        CoTaskMemFree(Some(text.0.cast()));
                        s
                    });
                let pinned = home_pinned_key
                    .as_ref()
                    .and_then(|k| item.GetBool(k).ok())
                    .is_some_and(|b| b.as_bool());
                (location, pinned)
            };
            if tile_info.is_none() && !plain_fs && !is_bin {
                // SAFETY: live property key; the string is freed after copying.
                tile_info = Some(unsafe {
                    item.GetString(
                        &windows::Win32::Storage::EnhancedStorage::PKEY_PropList_TileInfo,
                    )
                    .ok()
                    .map(|p| {
                        let s = p.to_string().unwrap_or_default();
                        CoTaskMemFree(Some(p.0.cast()));
                        s
                    })
                    .unwrap_or_default()
                });
            }
            let has_size = size_value.is_some();
            let size = size_value.unwrap_or(0);
            if capabilities & (SFGAO_FOLDER | SFGAO_BROWSABLE).0 != 0 {
                attrs |= 0x10;
            }
            if capabilities & SFGAO_HIDDEN.0 != 0 {
                attrs |= 2;
            }
            // SAFETY: live property keys; returned strings are freed after copying.
            let bin = bin_keys
                .as_ref()
                .map(|(name_key, from_key, when_key)| unsafe {
                    let text = |k: &PROPERTYKEY| {
                        item.GetString(k).ok().map_or_else(String::new, |p| {
                            let s = p.to_string().unwrap_or_default();
                            CoTaskMemFree(Some(p.0.cast()));
                            s
                        })
                    };
                    let deleted = item.GetFileTime(when_key).map_or(0, |ft| {
                        ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
                    });
                    (text(name_key), text(from_key), deleted)
                });
            let mut accessed = accessed;
            let mut bin_name = None;
            let mut bin_details = Vec::new();
            if let Some((file_name, from, deleted)) = bin {
                let is_folder = capabilities & SFGAO_FOLDER.0 != 0;
                // Stock sorts the Recycle Bin by the column alone, folders among the files.
                attrs &= !0x10;
                accessed = deleted;
                bin_details = vec![
                    from,
                    type_name.clone(),
                    if is_folder {
                        String::new()
                    } else {
                        kilobytes(size)
                    },
                ];
                bin_name = Some(file_name).filter(|n| !n.is_empty());
            }
            let (details, numbers) = if is_bin {
                (bin_details, Vec::new())
            } else if let Some(folder2) = folder2.as_ref().filter(|_| !columns.is_empty()) {
                columns
                    .iter()
                    .map(|c| {
                        (
                            // A size is written by the property system (whole kilobytes), the
                            // folder's own text would say "17,0 KB".
                            column_text(folder2, &item, c.index)
                                .unwrap_or_else(|| detail_text(folder2, child.0, c.index)),
                            column_number(folder2, &item, c.index),
                        )
                    })
                    .unzip()
            } else {
                (Vec::new(), Vec::new())
            };
            // Only a file system item: other folders (Applications) answer with something else.
            let filesystem = name(&child_id, SIGDN_FILESYSPATH).ok();
            let sort_name = folder2
                .as_ref()
                .filter(|_| filesystem.is_some())
                .map(|f| detail_text(f, child.0, 0))
                .unwrap_or_default();
            items.push(NamespaceItem {
                details,
                numbers,
                has_size,
                sort_name,
                id: child_id.encode(),
                name: match bin_name {
                    Some(file_name) => file_name,
                    None => checked("child display name", name(&child_id, SIGDN_NORMALDISPLAY))?,
                },
                parsing_name: name(&child_id, SIGDN_DESKTOPABSOLUTEPARSING).unwrap_or_default(),
                filesystem,
                type_name,
                attrs,
                capabilities,
                size,
                modified,
                created,
                accessed,
                home_location,
                home_pinned,
                pixels: (0, 0),
            });
        }
    }
    if cancel.load(Ordering::Acquire) {
        return Err(E_ABORT.into());
    }
    if folder_target.id.eq_ignore_ascii_case("pidl:0000") {
        order_desktop(&folder, &mut items);
    }
    let writable_path = plain_fs.then(|| folder_target.filesystem.clone()).flatten();
    Ok(NamespaceListing {
        target: folder_target,
        parent: parent_target,
        breadcrumbs,
        items,
        first_item_ms,
        complete_ms: start.elapsed().as_secs_f64() * 1000.0,
        writable_path,
        hosted: None,
        columns,
        tile_info,
    })
}

#[derive(Clone, Copy)]
pub struct SystemIcon {
    pub list: isize,
    pub index: i32,
    pub overlay: i32,
}

pub fn icon(encoded_id: &str) -> Option<SystemIcon> {
    let _com = Apartment::enter().ok()?;
    let id = resolve(encoded_id).ok()?;
    let mut info = SHFILEINFOW::default();
    // SAFETY: SHGFI_PIDL interprets the validated ID as a PIDL, not as text.
    let list = unsafe {
        SHGetFileInfoW(
            PCWSTR(id.as_ptr().cast()),
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_PIDL | SHGFI_ICON | SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_OVERLAYINDEX,
        )
    };
    if list == 0 {
        return None;
    }
    // SAFETY: this HICON is owned; the shared system image list remains owned by Windows.
    let _ = unsafe { DestroyIcon(info.hIcon) };
    Some(SystemIcon {
        list: list as isize,
        index: info.iIcon & 0x00ff_ffff,
        overlay: (info.iIcon >> 24) & 0xff,
    })
}

/// The real menu for a namespace folder background or its direct children.
pub fn context_menu(owner: HWND, folder_id: &str, ids: &[String]) -> Result<IContextMenu> {
    let folder_id = resolve(folder_id)?;
    // SAFETY: folder ID is validated and live, resulting COM reference remains on this STA.
    let folder: IShellFolder = unsafe { SHBindToObject(None, folder_id.as_ptr(), None)? };
    if ids.is_empty() {
        // SAFETY: owner is caller's live window. The folder supplies its background menu.
        return unsafe { folder.CreateViewObject(owner) };
    }
    let ids = ids.iter().map(|s| resolve(s)).collect::<Result<Vec<_>>>()?;
    // SAFETY: all IDs have validated structure and live allocations. Direct-parent validation
    // prevents passing arbitrary child IDs to a provider for a different folder.
    unsafe {
        if ids
            .iter()
            .any(|id| !ILIsParent(folder_id.as_ptr(), id.as_ptr(), true).as_bool())
        {
            return Err(E_INVALIDARG.into());
        }
        let children: Vec<_> = ids
            .iter()
            .map(|id| ILFindLastID(id.as_ptr()).cast_const())
            .collect();
        folder.GetUIObjectOf(owner, &children, None)
    }
}

/// A provider's own clipboard object, including virtual ZIP entries.
pub fn data_object(
    owner: HWND,
    folder_id: &str,
    ids: &[String],
) -> Result<windows::Win32::System::Com::IDataObject> {
    if ids.is_empty() {
        return Err(E_INVALIDARG.into());
    }
    let parent = resolve(folder_id)?;
    let ids = ids.iter().map(|s| resolve(s)).collect::<Result<Vec<_>>>()?;
    // SAFETY: validated live IDs; each relative child is checked against its owning folder.
    unsafe {
        let folder: IShellFolder = SHBindToObject(None, parent.as_ptr(), None)?;
        if ids
            .iter()
            .any(|id| !ILIsParent(parent.as_ptr(), id.as_ptr(), true).as_bool())
        {
            return Err(E_INVALIDARG.into());
        }
        let children: Vec<_> = ids
            .iter()
            .map(|id| ILFindLastID(id.as_ptr()).cast_const())
            .collect();
        folder.GetUIObjectOf(owner, &children, None)
    }
}

pub fn copy_to_clipboard(owner: HWND, folder: &str, ids: &[String], cut: bool) -> Result<()> {
    let data = data_object(owner, folder, ids)?;
    if cut {
        return invoke_verb(owner, folder, ids, "cut");
    }
    // SAFETY: caller has an initialized OLE STA. OLE retains the live provider's data object.
    unsafe { windows::Win32::System::Ole::OleSetClipboard(Some(&data)) }
}

pub fn queue_data_transfer(
    op: &IFileOperation,
    data: &windows::Win32::System::Com::IDataObject,
    destination: &IShellItem,
    cut: bool,
) -> Result<()> {
    // SAFETY: shell converts its own data object into a retained shell item array. ZIP entries
    // remain virtual items; no nonexistent filesystem paths are invented for them.
    unsafe {
        let items: IShellItemArray = SHCreateShellItemArrayFromDataObject(data)?;
        if cut {
            op.MoveItems(&items, destination)
        } else {
            op.CopyItems(&items, destination)
        }
    }
}

pub fn shell_item(id: &str) -> Result<IShellItem> {
    let id = resolve(id)?;
    // SAFETY: validated ID is live; the returned COM interface owns its reference.
    unsafe { SHCreateItemFromIDList(id.as_ptr()) }
}

pub fn queue_delete(op: &IFileOperation, source: &IShellItem) -> Result<()> {
    // SAFETY: owned item remains live and the operation retains its arguments.
    unsafe { op.DeleteItem(source, None) }
}

pub fn queue_rename(op: &IFileOperation, source: &IShellItem, new_name: &str) -> Result<()> {
    if new_name.is_empty()
        || new_name.contains(['\\', '/', '\0'])
        || [".", ".."].contains(&new_name)
    {
        return Err(E_INVALIDARG.into());
    }
    let name = wide(new_name);
    // SAFETY: item and NUL terminated name are live, and op retains queued arguments.
    unsafe { op.RenameItem(source, PCWSTR(name.as_ptr()), None) }
}

pub fn invoke_verb(owner: HWND, folder: &str, ids: &[String], verb: &str) -> Result<()> {
    let menu = context_menu(owner, folder, ids)?;
    let verb: Vec<u8> = verb.bytes().chain(Some(0)).collect();
    // SAFETY: menu is live on this STA; menu initialization precedes invocation, and the
    // canonical ASCII verb and command structure remain live through the synchronous call.
    unsafe {
        let popup = CreatePopupMenu()?;
        let result = menu.QueryContextMenu(popup, 0, 1, 0x7fff, CMF_NORMAL).ok();
        let _ = DestroyMenu(popup);
        result?;
        menu.InvokeCommand(&CMINVOKECOMMANDINFO {
            cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
            hwnd: owner,
            lpVerb: PCSTR(verb.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        })
    }
}

pub fn menu_verbs(owner: HWND, folder: &str, ids: &[String]) -> Result<Vec<String>> {
    let menu = context_menu(owner, folder, ids)?;
    // SAFETY: own temporary menu, buffers match their declared size; no display or invocation.
    unsafe {
        let popup = CreatePopupMenu()?;
        let hr = menu.QueryContextMenu(popup, 0, 1, 0x7fff, CMF_NORMAL);
        let _ = DestroyMenu(popup);
        hr.ok()?;
        let mut verbs = Vec::new();
        for offset in 0..(hr.0 as u32 & 0xffff) {
            let mut buf = [0u8; 256];
            if menu
                .GetCommandString(
                    offset as usize,
                    GCS_VERBA,
                    None,
                    windows::core::PSTR(buf.as_mut_ptr()),
                    buf.len() as u32,
                )
                .is_ok()
            {
                let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                verbs.push(String::from_utf8_lossy(&buf[..end]).to_string());
            }
        }
        Ok(verbs)
    }
}

pub fn open_item(owner: HWND, encoded_id: &str) -> Result<()> {
    let id = resolve(encoded_id)?;
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_IDLIST | SEE_MASK_NOASYNC,
        hwnd: owner,
        lpIDList: id.as_ptr().cast_mut().cast(),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: shell executes the live ID list. The struct and ID outlive this synchronous call.
    unsafe { ShellExecuteExW(&mut info) }
}

/// Show a native error dialog with an explicit title and message.
pub fn show_error_dialog(owner: HWND, title: &str, message: &str) {
    if TEST_NO_DIALOGS.with(std::cell::Cell::get) {
        eprintln!("navigation error: {title}: {message}");
        return;
    }
    let (title, text) = (wide(title), wide(message));
    // SAFETY: owner is our live window; both strings are NUL terminated and outlive the call.
    unsafe {
        MessageBoxW(
            Some(owner),
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// Show the localized system HRESULT message only for explicit user navigation failures.
pub fn show_error(owner: HWND, code: i32) {
    if TEST_NO_DIALOGS.with(std::cell::Cell::get) {
        eprintln!("navigation error: 0x{:08x}", code as u32);
        return;
    }
    let text = wide(&Error::from_hresult(windows::core::HRESULT(code)).message());
    // SAFETY: owner is our live window; system text is NUL terminated and lives through the dialog.
    unsafe {
        MessageBoxW(
            Some(owner),
            PCWSTR(text.as_ptr()),
            PCWSTR::null(),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub fn screen_point(
    owner: HWND,
    mut point: windows::Win32::Foundation::POINT,
) -> windows::Win32::Foundation::POINT {
    // SAFETY: owner is caller's live window, point is a writable local structure.
    let _ = unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(owner, &mut point) };
    point
}

pub fn clipboard_supported(data: &windows::Win32::System::Com::IDataObject) -> bool {
    // SAFETY: read-only format query on the caller's initialized OLE STA.
    unsafe {
        let id = windows::Win32::System::DataExchange::RegisterClipboardFormatW(windows::core::w!(
            "Shell IDList Array"
        ));
        data.QueryGetData(&windows::Win32::System::Com::FORMATETC {
            cfFormat: id as u16,
            dwAspect: windows::Win32::System::Com::DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: windows::Win32::System::Com::TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        })
        .is_ok()
    }
}
