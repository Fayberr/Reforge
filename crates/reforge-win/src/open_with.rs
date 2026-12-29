//! Safe wrapper over Windows `SHAssocEnumHandlers` for the dynamic "Öffnen mit" submenu.
//!
//! Portable helpers (extension normalization, label formatting, deduplication, icon location
//! parsing) compile and unit-test on every host. The Win32 COM enumeration and invocation APIs
//! live under `#[cfg(windows)]`.

use std::collections::HashSet;
use std::path::Path;

/// Maximum number of recommended handlers surfaced in the "Öffnen mit" submenu.
pub const MAX_RECOMMENDED_APPS: usize = 12;

/// One application registered to open a file extension.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssocApp {
    /// Internal handler identifier returned by `IAssocHandler::GetName`.
    pub name: String,
    /// Localized display name returned by `IAssocHandler::GetUIName`.
    pub ui_name: String,
    /// Raw icon path returned by `IAssocHandler::GetIconLocation` (may be a resource string).
    pub icon_path: String,
    /// Icon resource index returned by `IAssocHandler::GetIconLocation`.
    pub icon_index: i32,
    /// True when Windows marks this handler as recommended (`S_OK` from `IsRecommended`).
    pub is_recommended: bool,
}

/// Normalize a file extension into lowercase dotted form (e.g. `"TXT"` -> `Some(".txt")`).
pub fn normalize_extension(ext: &str) -> Option<String> {
    if ext.chars().any(char::is_control) {
        return None;
    }
    let trimmed = ext.trim().trim_start_matches('.');
    if trimmed.is_empty() {
        return None;
    }
    if trimmed
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '/' | '\\' | ':' | '.'))
    {
        return None;
    }
    Some(format!(".{}", trimmed.to_ascii_lowercase()))
}

/// Extract and normalize the extension of `path`, if it has one.
pub fn extension_from_path(path: &Path) -> Option<String> {
    normalize_extension(path.extension()?.to_str()?)
}

/// Strip Windows menu mnemonic `&` markers (`&&` becomes a literal `&`).
fn strip_mnemonic(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                out.push('&');
                chars.next();
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Build the visible submenu label from `ui_name`, falling back to the filename stem of `name`.
pub fn format_app_label(ui_name: &str, name: &str) -> String {
    let clean_ui = strip_mnemonic(ui_name.trim());
    if !clean_ui.is_empty() {
        return clean_ui;
    }
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return String::new();
    }
    let file = clean_name.rsplit(['\\', '/']).next().unwrap_or(clean_name);
    let stem = file
        .rsplit_once('.')
        .map(|(s, _)| s)
        .filter(|s| !s.is_empty())
        .unwrap_or(file);
    stem.trim().to_string()
}

/// Split a shell icon location like `"C:\\App\\app.exe,-1"` into `(path, index)`.
pub fn parse_icon_location(raw: &str) -> (String, i32) {
    let trimmed = raw.trim();
    if let Some((left, right)) = trimmed.rsplit_once(',')
        && let Ok(idx) = right.trim().parse::<i32>()
    {
        return (left.trim().trim_matches('"').to_string(), idx);
    }
    (trimmed.trim_matches('"').to_string(), 0)
}

/// Filter blank entries, deduplicate case-insensitively by visible label (preferring recommended
/// handlers), and cap at `limit`.
pub fn deduplicate_apps(apps: Vec<AssocApp>, limit: usize) -> Vec<AssocApp> {
    if limit == 0 {
        return Vec::new();
    }
    // Keep recommended handlers first while preserving shell order within each group.
    let mut ordered: Vec<(usize, AssocApp)> = apps.into_iter().enumerate().collect();
    ordered.sort_by_key(|(pos, app)| (!app.is_recommended, *pos));

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (_, mut app) in ordered {
        let label = format_app_label(&app.ui_name, &app.name);
        if label.is_empty() || app.name.trim().is_empty() {
            continue;
        }
        let key = label.to_ascii_lowercase();
        if !seen.insert(key) {
            continue;
        }
        app.ui_name = label;
        out.push(app);
        if out.len() >= limit {
            break;
        }
    }
    out
}

#[cfg(windows)]
pub use win::{destroy_icon, enumerate_open_with, invoke_open_with, load_app_small_icon};

#[cfg(windows)]
mod win {
    use super::*;
    use windows::{
        Win32::{
            Foundation::S_OK,
            System::Com::{CoTaskMemFree, IDataObject},
            UI::{
                Shell::{
                    ASSOC_FILTER, ASSOC_FILTER_NONE, ASSOC_FILTER_RECOMMENDED, BHID_DataObject,
                    ExtractIconExW, IAssocHandler, IShellItem, SHAssocEnumHandlers,
                    SHCreateItemFromParsingName, SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON,
                    SHGetFileInfoW, SHLoadIndirectString,
                },
                WindowsAndMessaging::{DestroyIcon, HICON},
            },
        },
        core::{PCWSTR, PWSTR},
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn take_pwstr(ptr: PWSTR) -> String {
        if ptr.is_null() {
            return String::new();
        }
        // SAFETY: the shell allocated this NUL-terminated UTF-16 string with CoTaskMemAlloc.
        // We copy it before freeing with CoTaskMemFree and never touch it again.
        unsafe {
            let text = ptr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(ptr.0.cast()));
            text
        }
    }

    fn enum_handlers(ext: &str, filter: ASSOC_FILTER) -> Vec<IAssocHandler> {
        let wext = wide(ext);
        // SAFETY: `wext` is NUL-terminated UTF-16 and `filter` is a documented ASSOC_FILTER value.
        let Ok(enumerator) = (unsafe { SHAssocEnumHandlers(PCWSTR(wext.as_ptr()), filter) }) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut batch: [Option<IAssocHandler>; 8] = Default::default();
        loop {
            let mut fetched = 0u32;
            // SAFETY: `batch` is a valid writable slice of Option<IAssocHandler> and `fetched` is
            // a valid out parameter initialized to 0.
            let hr = unsafe { enumerator.Next(&mut batch, Some(&mut fetched)) };
            if hr.is_err() || fetched == 0 {
                break;
            }
            for slot in batch.iter_mut().take(fetched as usize) {
                if let Some(h) = slot.take() {
                    out.push(h);
                }
            }
            if out.len() >= MAX_RECOMMENDED_APPS * 4 {
                break;
            }
        }
        out
    }

    /// Enumerate recommended applications registered for `ext` (e.g. `".txt"` or `"png"`).
    /// Returns at most [`MAX_RECOMMENDED_APPS`] deduplicated entries with non-empty names.
    pub fn enumerate_open_with(ext: &str) -> Vec<AssocApp> {
        let Some(norm) = normalize_extension(ext) else {
            return Vec::new();
        };
        let handlers = enum_handlers(&norm, ASSOC_FILTER_RECOMMENDED);
        let mut apps = Vec::with_capacity(handlers.len());
        for handler in handlers {
            // SAFETY: `handler` is a live IAssocHandler COM interface returned by Next().
            let name = unsafe { handler.GetName() }
                .map(take_pwstr)
                .unwrap_or_default();
            // SAFETY: `handler` is a live IAssocHandler COM interface returned by Next().
            let ui_name = unsafe { handler.GetUIName() }
                .map(take_pwstr)
                .unwrap_or_default();
            let mut raw_icon = PWSTR::null();
            let mut icon_index = 0i32;
            // SAFETY: `raw_icon` and `icon_index` are valid initialized out parameters.
            let icon_ok =
                unsafe { handler.GetIconLocation(&mut raw_icon, &mut icon_index) }.is_ok();
            let icon_path = if icon_ok {
                take_pwstr(raw_icon)
            } else {
                String::new()
            };
            // SAFETY: `handler` is a live IAssocHandler COM interface.
            let is_recommended = unsafe { handler.IsRecommended() } == S_OK;
            apps.push(AssocApp {
                name,
                ui_name,
                icon_path,
                icon_index,
                is_recommended,
            });
        }
        deduplicate_apps(apps, MAX_RECOMMENDED_APPS)
    }

    fn resolve_indirect(raw: &str) -> Option<String> {
        let wraw = wide(raw);
        let mut buf = [0u16; 1024];
        // SAFETY: `wraw` is NUL-terminated and `buf` is a writable UTF-16 output buffer.
        let ok = unsafe { SHLoadIndirectString(PCWSTR(wraw.as_ptr()), &mut buf, None) }.is_ok();
        if !ok {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let resolved = String::from_utf16_lossy(&buf[..end]);
        (!resolved.is_empty()).then_some(resolved)
    }

    fn load_icon_from_png(path: &str) -> Option<isize> {
        let mut scratch = crate::fast_decode::DecodeScratch::default();
        let fast = crate::fast_decode::decode_thumbnail(&mut scratch, Path::new(path), "png", 16)?;
        let (w, h) = (fast.w as i32, fast.h as i32);
        if w <= 0 || h <= 0 {
            return None;
        }
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for px in fast.bgra {
            bgra.push((px & 0xff) as u8);
            bgra.push(((px >> 8) & 0xff) as u8);
            bgra.push(((px >> 16) & 0xff) as u8);
            bgra.push(((px >> 24) & 0xff) as u8);
        }
        crate::alpha::unpremultiply(&mut bgra);
        let pixels = crate::new_menu::IconPixels {
            width: w,
            height: h,
            bgra,
        };
        pixels.to_hicon().ok().map(|h| h.0 as isize)
    }

    fn extract_small_icon(path: &str, index: i32) -> Option<isize> {
        let wpath = wide(path);
        let mut small = HICON::default();
        // SAFETY: `wpath` is NUL-terminated UTF-16 and `small` is a valid out slot for 1 icon.
        let count =
            unsafe { ExtractIconExW(PCWSTR(wpath.as_ptr()), index, None, Some(&mut small), 1) };
        if count > 0 && !small.is_invalid() {
            return Some(small.0 as isize);
        }
        if !small.is_invalid() {
            // SAFETY: `small` is an icon handle returned by ExtractIconExW that we are discarding.
            unsafe {
                let _ = DestroyIcon(small);
            }
        }
        None
    }

    fn shget_small_icon(path: &str) -> Option<isize> {
        let wpath = wide(path);
        let mut info = SHFILEINFOW::default();
        // SAFETY: `wpath` is NUL-terminated UTF-16 and `info` has the exact struct size passed.
        let res = unsafe {
            SHGetFileInfoW(
                PCWSTR(wpath.as_ptr()),
                Default::default(),
                Some(&mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_SMALLICON,
            )
        };
        (res != 0 && !info.hIcon.is_invalid()).then_some(info.hIcon.0 as isize)
    }

    /// Load a 16x16 `HICON` for `app`. The caller owns the returned handle and must free it with
    /// [`destroy_icon`].
    pub fn load_app_small_icon(app: &AssocApp) -> Option<isize> {
        let raw_path = app.icon_path.trim();
        let resolved = if raw_path.starts_with('@') {
            resolve_indirect(raw_path).unwrap_or_default()
        } else {
            raw_path.to_string()
        };
        let (path, idx) = if !resolved.is_empty() && resolved.contains(',') && app.icon_index == 0 {
            parse_icon_location(&resolved)
        } else {
            (resolved.trim_matches('"').to_string(), app.icon_index)
        };
        if !path.is_empty() {
            let lower = path.to_ascii_lowercase();
            if lower.ends_with(".png") {
                if let Some(h) = load_icon_from_png(&path) {
                    return Some(h);
                }
            } else if let Some(h) = extract_small_icon(&path, idx) {
                return Some(h);
            } else if let Some(h) = shget_small_icon(&path) {
                return Some(h);
            }
        }
        let name = app.name.trim().trim_matches('"');
        if !name.is_empty() && Path::new(name).exists() {
            return shget_small_icon(name);
        }
        None
    }

    /// Free an `HICON` returned by [`load_app_small_icon`].
    pub fn destroy_icon(handle: isize) {
        crate::item_props::destroy_icon(handle);
    }

    fn find_handler(ext: &str, handler_name: &str) -> Option<IAssocHandler> {
        let target = handler_name.trim();
        for filter in [ASSOC_FILTER_RECOMMENDED, ASSOC_FILTER_NONE] {
            for handler in enum_handlers(ext, filter) {
                // SAFETY: `handler` is a live IAssocHandler returned by SHAssocEnumHandlers.
                let name = unsafe { handler.GetName() }
                    .map(take_pwstr)
                    .unwrap_or_default();
                if name.eq_ignore_ascii_case(target) {
                    return Some(handler);
                }
            }
        }
        None
    }

    /// Invoke the registered `IAssocHandler` matching `handler_name` on `path`.
    pub fn invoke_open_with(path: &Path, handler_name: &str) -> Result<(), String> {
        if handler_name.trim().is_empty() {
            return Err("empty handler name".to_string());
        }
        let ext = extension_from_path(path)
            .ok_or_else(|| format!("file has no extension: {}", path.display()))?;
        let handler = find_handler(&ext, handler_name)
            .ok_or_else(|| format!("open-with handler not found: {handler_name}"))?;
        let wpath = wide(&path.to_string_lossy());
        // SAFETY: `wpath` is NUL-terminated UTF-16 and creates an owned IShellItem reference.
        let item: IShellItem = unsafe { SHCreateItemFromParsingName(PCWSTR(wpath.as_ptr()), None) }
            .map_err(|e| format!("SHCreateItemFromParsingName: {e}"))?;
        // SAFETY: binds the shell item to its standard IDataObject representation for Invoke.
        let data_obj: IDataObject = unsafe { item.BindToHandler(None, &BHID_DataObject) }
            .map_err(|e| format!("BindToHandler(BHID_DataObject): {e}"))?;
        // SAFETY: `data_obj` is a valid live IDataObject for `path`.
        unsafe { handler.Invoke(&data_obj) }.map_err(|e| format!("IAssocHandler::Invoke: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, ui_name: &str, is_recommended: bool) -> AssocApp {
        AssocApp {
            name: name.to_string(),
            ui_name: ui_name.to_string(),
            icon_path: String::new(),
            icon_index: 0,
            is_recommended,
        }
    }

    #[test]
    fn normalizes_extensions_safely() {
        assert_eq!(normalize_extension("txt"), Some(".txt".to_string()));
        assert_eq!(normalize_extension(".PNG"), Some(".png".to_string()));
        assert_eq!(normalize_extension("  ..Json "), Some(".json".to_string()));
        assert_eq!(normalize_extension(""), None);
        assert_eq!(normalize_extension("..."), None);
        assert_eq!(normalize_extension("a/b"), None);
        assert_eq!(normalize_extension("txt\n"), None);
        assert_eq!(
            extension_from_path(Path::new("C:\\temp\\notes.MD")),
            Some(".md".to_string())
        );
        assert_eq!(extension_from_path(Path::new("README")), None);
    }

    #[test]
    fn formats_labels_and_parses_icon_locations() {
        assert_eq!(format_app_label("&Editor", "notepad.exe"), "Editor");
        assert_eq!(format_app_label("A && B", "ab.exe"), "A & B");
        assert_eq!(
            format_app_label("  ", "C:\\Program Files\\App\\Code.exe"),
            "Code"
        );
        assert_eq!(format_app_label("", ""), "");
        assert_eq!(
            parse_icon_location("\"C:\\Windows\\notepad.exe\",-1"),
            ("C:\\Windows\\notepad.exe".to_string(), -1)
        );
        assert_eq!(
            parse_icon_location("shell32.dll, 3"),
            ("shell32.dll".to_string(), 3)
        );
        assert_eq!(
            parse_icon_location("C:\\app\\icon.png"),
            ("C:\\app\\icon.png".to_string(), 0)
        );
    }

    #[test]
    fn deduplicates_skips_blanks_prefers_recommended_and_caps() {
        let raw = vec![
            app("other.exe", "Other App", false),
            app(" ", "Blank Name", true),
            app("a.exe", "", false),
            app("editor.exe", "Editor", true),
            app("editor2.exe", "editor", false),
            app("code.exe", "Visual Studio Code", true),
            app("app4.exe", "App 4", true),
        ];
        let deduped = deduplicate_apps(raw, 3);
        assert_eq!(deduped.len(), 3);
        assert_eq!(deduped[0].ui_name, "Editor");
        assert_eq!(deduped[0].name, "editor.exe");
        assert_eq!(deduped[1].ui_name, "Visual Studio Code");
        assert_eq!(deduped[2].ui_name, "App 4");
    }

    #[cfg(windows)]
    #[test]
    fn enumerates_real_windows_open_with_apps() {
        for ext in [".txt", ".png", ".json"] {
            let apps = enumerate_open_with(ext);
            println!("open_with({ext}): {} app(s)", apps.len());
            for a in &apps {
                println!(
                    "  - ui={:?} name={:?} icon=({:?}, {}) rec={}",
                    a.ui_name, a.name, a.icon_path, a.icon_index, a.is_recommended
                );
            }
            assert!(
                !apps.is_empty(),
                "expected at least one recommended handler for {ext}"
            );
            assert!(apps.len() <= MAX_RECOMMENDED_APPS);
            assert!(apps.iter().all(|a| !a.ui_name.trim().is_empty()));
        }
    }

    #[test]
    fn no_em_dash_in_open_with() {
        assert!(!include_str!("open_with.rs").contains('\u{2014}'));
    }
}
