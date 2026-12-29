//! Group ranges as Windows' property system defines them.
//!
//! Stock Explorer groups on a property by asking its description for the range list
//! (`IPropertyDescription::GetEnumTypeList`): every entry has a label in the language of the
//! install and a lower bound, and `FindMatchingIndex` says which entry a value falls into.
//! Nothing here is typed in by hand, so labels and boundaries follow Windows (and its language).

use windows::{
    Win32::{
        Foundation::{FILETIME, PROPERTYKEY},
        System::Com::{
            COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            StructuredStorage::{
                InitPropVariantFromFileTime, PROPVARIANT, PropVariantToStringAlloc,
            },
        },
        UI::Shell::PropertiesSystem::{
            IPropertyDescription, IPropertyEnumType, IPropertyEnumTypeList,
            PSGetPropertyDescription, PSGetPropertyKeyFromName,
        },
    },
    core::{Interface, PCWSTR, PWSTR},
};

/// A value to place into a range of a grouping property.
#[derive(Clone, Copy, Debug)]
pub enum Value<'a> {
    /// A FILETIME (100 ns ticks since 1601, UTC).
    Time(u64),
    Size(u64),
    Text(&'a str),
}

/// Result of [`classify`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Classified {
    /// Label of every range, in the order of the property's range list.
    pub labels: Vec<String>,
    /// Range index of each value, `None` when Windows has no range for it (empty, invalid).
    pub index: Vec<Option<u32>>,
}

struct Com(bool);
impl Com {
    fn enter() -> Self {
        // SAFETY: initializes this thread only; a successful call is balanced in Drop.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx of this guard.
            unsafe { CoUninitialize() };
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn take_string(p: PWSTR) -> String {
    // SAFETY: a task allocated NUL terminated string from a property system call, freed here.
    unsafe {
        let text = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0.cast()));
        text
    }
}

fn description(property: &str) -> Option<IPropertyDescription> {
    let name = wide(property);
    let mut key = PROPERTYKEY::default();
    // SAFETY: NUL terminated name and a writable out key.
    unsafe { PSGetPropertyKeyFromName(PCWSTR(name.as_ptr()), &mut key) }.ok()?;
    let mut raw = std::ptr::null_mut();
    // SAFETY: a live key and out pointer; on success `raw` is an owned IPropertyDescription.
    unsafe { PSGetPropertyDescription(&key, &IPropertyDescription::IID, &mut raw) }.ok()?;
    // SAFETY: see above, the pointer is owned and valid.
    Some(unsafe { IPropertyDescription::from_raw(raw) })
}

fn range_list(property: &str) -> Option<IPropertyEnumTypeList> {
    let description = description(property)?;
    // SAFETY: a live description.
    unsafe { description.GetEnumTypeList::<IPropertyEnumTypeList>() }.ok()
}

fn labels_of(list: &IPropertyEnumTypeList) -> Vec<String> {
    // SAFETY: plain reads on a live range list; the strings are freed in `take_string`.
    unsafe {
        (0..list.GetCount().unwrap_or(0))
            .map(|i| {
                list.GetAt::<IPropertyEnumType>(i)
                    .and_then(|item| item.GetDisplayText())
                    .map(take_string)
                    .unwrap_or_default()
            })
            .collect()
    }
}

/// A `VT_LPWSTR` variant (the alphanumeric ranges do not match a BSTR).
fn text_variant(text: &str) -> Option<PROPVARIANT> {
    use std::mem::ManuallyDrop;
    use windows::Win32::System::{
        Com::StructuredStorage::{PROPVARIANT_0_0, PROPVARIANT_0_0_0},
        Variant::VT_LPWSTR,
    };
    let wide = wide(text);
    // SAFETY: NUL terminated text; the copy comes from the COM allocator so that the variant's
    // destructor (PropVariantClear) can free it.
    let copy = unsafe { windows::Win32::UI::Shell::SHStrDupW(PCWSTR(wide.as_ptr())) }.ok()?;
    Some(PROPVARIANT {
        Anonymous: windows::Win32::System::Com::StructuredStorage::PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_LPWSTR,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 { pwszVal: copy },
            }),
        },
    })
}

/// Place every value into the ranges of `property` (`System.DateModified`, `System.Size`,
/// `System.ItemNameDisplay`). `None` when the property has no range list.
pub fn classify(property: &str, values: &[Value]) -> Option<Classified> {
    let _com = Com::enter();
    let list = range_list(property)?;
    let labels = labels_of(&list);
    // Many values share a day or a first letter: ask once per distinct value.
    let mut cache: std::collections::HashMap<(u8, u64, &str), Option<u32>> = Default::default();
    let mut index = Vec::with_capacity(values.len());
    for value in values {
        let key = match *value {
            Value::Time(t) => (0, t, ""),
            Value::Size(s) => (1, s, ""),
            Value::Text(t) => (2, 0, t),
        };
        if let Some(hit) = cache.get(&key) {
            index.push(*hit);
            continue;
        }
        let variant: Option<PROPVARIANT> = match *value {
            Value::Time(t) => {
                let ft = FILETIME {
                    dwLowDateTime: t as u32,
                    dwHighDateTime: (t >> 32) as u32,
                };
                // SAFETY: a live FILETIME; the result is an owned VT_FILETIME variant.
                unsafe { InitPropVariantFromFileTime(&ft) }.ok()
            }
            Value::Size(s) => Some(PROPVARIANT::from(s)),
            Value::Text(t) => text_variant(t),
        };
        let found = variant
            // SAFETY: a live list and a live variant.
            .and_then(|v| unsafe { list.FindMatchingIndex(&v) }.ok())
            .filter(|&i| (i as usize) < labels.len());
        cache.insert(key, found);
        index.push(found);
    }
    Some(Classified { labels, index })
}

/// Text lines about the grouping of `property` (a probe for `--groups-describe`).
pub fn describe(property: &str) -> Vec<String> {
    let _com = Com::enter();
    let Some(description) = description(property) else {
        return vec!["no description".into()];
    };
    let mut lines = Vec::new();
    // SAFETY: plain reads on a live description.
    unsafe {
        lines.push(format!(
            "grouping range: {:?}",
            description.GetGroupingRange()
        ));
        lines.push(format!(
            "sort description: {:?}",
            description.GetSortDescription()
        ));
    }
    let Some(list) = range_list(property) else {
        lines.push("no range list".into());
        return lines;
    };
    // SAFETY: plain reads on a live range list.
    unsafe {
        for (i, label) in labels_of(&list).into_iter().enumerate() {
            let min = list
                .GetAt::<IPropertyEnumType>(i as u32)
                .and_then(|item| item.GetRangeMinValue())
                .ok()
                .and_then(|v| PropVariantToStringAlloc(&v).ok())
                .map(take_string)
                .unwrap_or_default();
            lines.push(format!("[{i}] min {min} label {label:?}"));
        }
    }
    lines
}

/// One folder of a library: what stock shows in the group header of a library window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryFolder {
    /// Full path of the folder, the key items are matched against (their parent folder).
    pub path: String,
    /// The folder's display name ("Dokumente"), the header's first line.
    pub name: String,
    /// Where the folder lives (its parent's path, "C:\Users\user"), the header's second line.
    pub location: String,
}

/// The folders of the library at `location` (`shell:DocumentsLibrary`, a `.library-ms` path, a
/// `pidl:` ID), in the library's own order; `None` when it is not a library.
pub fn library_folders(location: &str) -> Option<Vec<LibraryFolder>> {
    use windows::Win32::{
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::Shell::{
            IShellItem, IShellItemArray, IShellLibrary, LFF_FORCEFILESYSTEM,
            SHCreateItemFromIDList, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY, ShellLibrary,
        },
    };
    let _com = Com::enter();
    let id = crate::namespace::resolve(location).ok()?;
    let name_of = |item: &IShellItem, kind| -> String {
        // SAFETY: a live item; the returned string is freed in `take_string`.
        unsafe { item.GetDisplayName(kind) }
            .map(take_string)
            .unwrap_or_default()
    };
    // SAFETY: a validated absolute PIDL; every COM object is owned and dropped here.
    unsafe {
        let item: IShellItem = SHCreateItemFromIDList(id.as_ptr()).ok()?;
        let library: IShellLibrary =
            CoCreateInstance(&ShellLibrary, None, CLSCTX_INPROC_SERVER).ok()?;
        library.LoadLibraryFromItem(&item, 0).ok()?;
        let folders: IShellItemArray = library.GetFolders(LFF_FORCEFILESYSTEM).ok()?;
        let mut out = Vec::new();
        for i in 0..folders.GetCount().ok()? {
            let Ok(folder) = folders.GetItemAt(i) else {
                continue;
            };
            let path = name_of(&folder, SIGDN_FILESYSPATH);
            if path.is_empty() {
                continue;
            }
            // The path's parent, not the shell parent: Documents sits under the Desktop there.
            let location = path
                .trim_end_matches('\\')
                .rsplit_once('\\')
                .map(|(parent, _)| parent.to_string())
                .unwrap_or_default();
            out.push(LibraryFolder {
                name: name_of(&folder, SIGDN_NORMALDISPLAY),
                path,
                location,
            });
        }
        Some(out)
    }
}

/// The alphabetic ranges of `System.ItemNameDisplay` ("0 – 9", "A – G" ... "Weitere").
///
/// Windows has no call that places a name into them (`FindMatchingIndex` refuses strings), but
/// the range list carries what is needed: a label per range and the first letter of each letter
/// range as the first four bytes of its lower bound. A name goes by its first significant
/// character, compared the way the shell sorts names (`StrCmpLogicalW`).
#[derive(Clone, Debug)]
pub struct NameRanges {
    pub labels: Vec<String>,
    /// Lower bound of each range as a UTF-16 unit, 0 for ranges that are not letters.
    bounds: Vec<u16>,
}

fn hex_bytes(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .filter_map(|i| u8::from_str_radix(text.get(i * 2..i * 2 + 2)?, 16).ok())
        .collect()
}

pub fn name_ranges() -> Option<NameRanges> {
    let _com = Com::enter();
    let list = range_list("System.ItemNameDisplay")?;
    let labels = labels_of(&list);
    if labels.len() < 4 {
        return None;
    }
    let mut bounds = Vec::new();
    for i in 0..labels.len() as u32 {
        // SAFETY: plain reads on a live range list.
        let text = unsafe {
            list.GetAt::<IPropertyEnumType>(i)
                .and_then(|item| item.GetRangeMinValue())
                .ok()
                .and_then(|v| PropVariantToStringAlloc(&v).ok())
                .map(take_string)
                .unwrap_or_default()
        };
        let bytes = hex_bytes(&text);
        let unit = match bytes.as_slice() {
            [lo, 0, 0, 0, ..] if lo.is_ascii_alphabetic() => u16::from(*lo),
            _ => 0,
        };
        bounds.push(unit);
    }
    Some(NameRanges { labels, bounds })
}

impl NameRanges {
    /// Index into `labels` for a name: 0 and the last are the two "Weitere" ranges (before the
    /// digits and after the last letter), 1 the digits, the others letter ranges.
    pub fn index(&self, name: &str) -> usize {
        use windows::Win32::UI::Shell::StrCmpLogicalW;
        let cmp = |a: &str, b: &str| -> i32 {
            let (a, b) = (wide(a), wide(b));
            // SAFETY: both are NUL terminated and outlive the call.
            unsafe { StrCmpLogicalW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr())) }
        };
        let last = self.labels.len() - 1;
        // The first character that takes part in sorting: word sort skips hyphens and apostrophes.
        let Some(first) = name
            .chars()
            .map(|c| c.to_string())
            .find(|c| !matches!(c.as_str(), "-" | "'" | "\u{ad}" | "\u{2010}" | "\u{2019}"))
        else {
            return 0;
        };
        if first.chars().all(|c| c.is_ascii_digit()) {
            return 1;
        }
        let letters: Vec<(usize, u16)> = self
            .bounds
            .iter()
            .copied()
            .enumerate()
            .filter(|&(i, b)| b != 0 && i < last)
            .collect();
        let (Some(&(_, lowest)), Some(&(top, _))) = (letters.first(), letters.last()) else {
            return 0;
        };
        let letter = |b: u16| char::from_u32(u32::from(b)).unwrap_or('A').to_string();
        if cmp(&first, &letter(lowest)) < 0 {
            return 0;
        }
        // The upper end of the last letter range is the Weitere range's own first letter ('Z').
        let end = self
            .bounds
            .get(last)
            .copied()
            .filter(|&b| b != 0)
            .unwrap_or(0x5A);
        if cmp(&first, &letter(end)) > 0 && !first.eq_ignore_ascii_case(&letter(end)) {
            // Past Z unless it is a Z variant (Ž, Ź ...), which sorts equal at the letter level.
            return last;
        }
        let mut found = top;
        for &(i, b) in letters.iter().rev() {
            if cmp(&first, &letter(b)) >= 0 {
                found = i;
                break;
            }
        }
        found
    }
}

/// Windows' own word for "no value" in a group header ("Nicht angegeben"), string 12327 of
/// shell32. `None` when the string cannot be loaded.
pub fn unspecified_label() -> Option<String> {
    use windows::Win32::{
        System::LibraryLoader::{GetModuleHandleW, LoadLibraryW},
        UI::WindowsAndMessaging::LoadStringW,
    };
    let name = wide("shell32.dll");
    // SAFETY: NUL terminated module name; shell32 stays loaded for the life of the process.
    let module = unsafe {
        GetModuleHandleW(PCWSTR(name.as_ptr()))
            .or_else(|_| LoadLibraryW(PCWSTR(name.as_ptr())))
            .ok()?
    };
    let mut buffer = [0u16; 128];
    // SAFETY: a loaded module and a writable buffer whose length is passed.
    let n = unsafe {
        LoadStringW(
            Some(module.into()),
            12327,
            PWSTR(buffer.as_mut_ptr()),
            buffer.len() as i32,
        )
    };
    (n > 0).then(|| String::from_utf16_lossy(&buffer[..n as usize]))
}
