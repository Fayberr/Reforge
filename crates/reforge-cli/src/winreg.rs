//! The real Windows registry as a `Registry`, with an optional scratch prefix so tests never
//! touch anything outside their own key.

use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR},
        System::Registry::{
            HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS, KEY_READ, REG_DWORD,
            REG_EXPAND_SZ, REG_OPEN_CREATE_OPTIONS, REG_SZ, REG_VALUE_TYPE, RegCloseKey,
            RegCreateKeyExW, RegDeleteKeyW, RegDeleteValueW, RegOpenKeyExW, RegQueryInfoKeyW,
            RegQueryValueExW, RegSetValueExW,
        },
    },
    core::PCWSTR,
};

use crate::registry::{Error, Hive, Key, Registry, Value};

pub struct WinRegistry {
    /// When set, every key (in either hive) lives under `HKCU\<scratch>\<HKCU|HKLM>\...`.
    scratch: Option<String>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn check(e: WIN32_ERROR, what: &str) -> Result<(), Error> {
    if e.0 == 0 {
        Ok(())
    } else {
        Err(format!("{what} failed with Win32 error {}", e.0))
    }
}

impl WinRegistry {
    pub fn real() -> WinRegistry {
        WinRegistry { scratch: None }
    }

    /// A registry confined to `HKCU\<scratch>`. The scratch key must start with `Software\Reforge`.
    pub fn scratch(scratch: &str) -> Result<WinRegistry, Error> {
        if !scratch.starts_with("Software\\Reforge") || scratch.contains("..") {
            return Err("scratch key must be under Software\\Reforge".into());
        }
        Ok(WinRegistry {
            scratch: Some(scratch.to_string()),
        })
    }

    fn resolve(&self, key: &Key) -> (HKEY, String) {
        match &self.scratch {
            Some(s) => {
                let tag = if key.hive == Hive::CurrentUser {
                    "HKCU"
                } else {
                    "HKLM"
                };
                (HKEY_CURRENT_USER, format!("{s}\\{tag}\\{}", key.path))
            }
            None => (
                if key.hive == Hive::CurrentUser {
                    HKEY_CURRENT_USER
                } else {
                    HKEY_LOCAL_MACHINE
                },
                key.path.clone(),
            ),
        }
    }

    fn open(&self, key: &Key, write: bool) -> Result<Option<HKEY>, Error> {
        let (root, path) = self.resolve(key);
        let p = wide(&path);
        let mut h = HKEY::default();
        let sam = if write { KEY_ALL_ACCESS } else { KEY_READ };
        // SAFETY: `p` is NUL terminated and outlives the call; `h` is a valid out pointer.
        let e = unsafe { RegOpenKeyExW(root, PCWSTR(p.as_ptr()), None, sam, &mut h) };
        if e == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check(e, &format!("open {key}"))?;
        Ok(Some(h))
    }

    /// Delete the scratch root and everything below it (only allowed in scratch mode).
    pub fn delete_scratch_tree(&self) -> Result<(), Error> {
        let Some(s) = &self.scratch else {
            return Err("not a scratch registry".into());
        };
        let tree = s.to_string();
        // delete leaves first by walking the known shape: HKCU / HKLM tags below the root
        let mut keys: Vec<String> = Vec::new();
        collect_subkeys(HKEY_CURRENT_USER, &tree, &mut keys);
        keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
        for k in keys {
            let w = wide(&k);
            // SAFETY: NUL terminated path under the scratch root, deleting only empty keys.
            let _ = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(w.as_ptr())) };
        }
        Ok(())
    }
}

fn collect_subkeys(root: HKEY, path: &str, out: &mut Vec<String>) {
    use windows::Win32::System::Registry::RegEnumKeyExW;
    out.push(path.to_string());
    let p = wide(path);
    let mut h = HKEY::default();
    // SAFETY: `p` is NUL terminated; `h` is a valid out pointer.
    if unsafe { RegOpenKeyExW(root, PCWSTR(p.as_ptr()), None, KEY_READ, &mut h) }.0 != 0 {
        return;
    }
    let mut names = Vec::new();
    let mut i = 0;
    loop {
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        // SAFETY: `buf` and `len` are valid for the call.
        let e = unsafe {
            RegEnumKeyExW(
                h,
                i,
                Some(windows::core::PWSTR(buf.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if e.0 != 0 {
            break;
        }
        names.push(String::from_utf16_lossy(&buf[..len as usize]));
        i += 1;
    }
    // SAFETY: `h` was opened above.
    let _ = unsafe { RegCloseKey(h) };
    for n in names {
        collect_subkeys(root, &format!("{path}\\{n}"), out);
    }
}

impl Registry for WinRegistry {
    fn key_exists(&self, key: &Key) -> Result<bool, Error> {
        match self.open(key, false)? {
            Some(h) => {
                // SAFETY: `h` was opened by `open`.
                let _ = unsafe { RegCloseKey(h) };
                Ok(true)
            }
            None => Ok(false),
        }
    }

    fn create_key(&mut self, key: &Key) -> Result<(), Error> {
        let (root, path) = self.resolve(key);
        let p = wide(&path);
        let mut h = HKEY::default();
        // SAFETY: `p` is NUL terminated; `h` is a valid out pointer.
        let e = unsafe {
            RegCreateKeyExW(
                root,
                PCWSTR(p.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPEN_CREATE_OPTIONS(0),
                KEY_ALL_ACCESS,
                None,
                &mut h,
                None,
            )
        };
        check(e, &format!("create {key}"))?;
        // SAFETY: `h` was created above.
        let _ = unsafe { RegCloseKey(h) };
        Ok(())
    }

    fn delete_key_if_empty(&mut self, key: &Key) -> Result<bool, Error> {
        let Some(h) = self.open(key, false)? else {
            return Ok(false);
        };
        let (mut subkeys, mut values) = (0u32, 0u32);
        // SAFETY: `h` is open; only the two counters are requested.
        let e = unsafe {
            RegQueryInfoKeyW(
                h,
                None,
                None,
                None,
                Some(&mut subkeys),
                None,
                None,
                Some(&mut values),
                None,
                None,
                None,
                None,
            )
        };
        // SAFETY: `h` was opened above.
        let _ = unsafe { RegCloseKey(h) };
        check(e, &format!("query {key}"))?;
        if subkeys > 0 || values > 0 {
            return Ok(false);
        }
        let (root, path) = self.resolve(key);
        let p = wide(&path);
        // SAFETY: `p` is NUL terminated; the key is empty so only it is removed.
        let e = unsafe { RegDeleteKeyW(root, PCWSTR(p.as_ptr())) };
        check(e, &format!("delete {key}"))?;
        Ok(true)
    }

    fn get_value(&self, key: &Key, name: &str) -> Result<Option<Value>, Error> {
        let Some(h) = self.open(key, false)? else {
            return Ok(None);
        };
        let n = wide(name);
        let (mut ty, mut size) = (REG_VALUE_TYPE(0), 0u32);
        // SAFETY: first call only asks for the type and size.
        let e = unsafe {
            RegQueryValueExW(
                h,
                PCWSTR(n.as_ptr()),
                None,
                Some(&mut ty),
                None,
                Some(&mut size),
            )
        };
        if e == ERROR_FILE_NOT_FOUND {
            // SAFETY: `h` was opened above.
            let _ = unsafe { RegCloseKey(h) };
            return Ok(None);
        }
        let mut buf = vec![0u8; size as usize];
        // SAFETY: `buf` has `size` bytes.
        let e2 = unsafe {
            RegQueryValueExW(
                h,
                PCWSTR(n.as_ptr()),
                None,
                Some(&mut ty),
                Some(buf.as_mut_ptr()),
                Some(&mut size),
            )
        };
        // SAFETY: `h` was opened above.
        let _ = unsafe { RegCloseKey(h) };
        check(e, "query value size")?;
        check(e2, "query value")?;
        buf.truncate(size as usize);
        let text = |b: &[u8]| {
            let u: Vec<u16> = b
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            let end = u.iter().position(|&c| c == 0).unwrap_or(u.len());
            String::from_utf16_lossy(&u[..end])
        };
        Ok(Some(match ty {
            t if t == REG_SZ => Value::Str(text(&buf)),
            t if t == REG_EXPAND_SZ => Value::ExpandStr(text(&buf)),
            t if t == REG_DWORD && buf.len() >= 4 => {
                Value::Dword(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]))
            }
            other => return Err(format!("{key}\\{name} has unsupported type {}", other.0)),
        }))
    }

    fn set_value(&mut self, key: &Key, name: &str, value: &Value) -> Result<(), Error> {
        self.create_key(key)?;
        let h = self.open(key, true)?.ok_or("key vanished after create")?;
        let n = wide(name);
        let (ty, data): (REG_VALUE_TYPE, Vec<u8>) = match value {
            Value::Str(s) | Value::ExpandStr(s) => (
                if matches!(value, Value::Str(_)) {
                    REG_SZ
                } else {
                    REG_EXPAND_SZ
                },
                wide(s).iter().flat_map(|c| c.to_le_bytes()).collect(),
            ),
            Value::Dword(d) => (REG_DWORD, d.to_le_bytes().to_vec()),
        };
        // SAFETY: `n` is NUL terminated and `data` is a valid byte slice of the stated type.
        let e = unsafe { RegSetValueExW(h, PCWSTR(n.as_ptr()), None, ty, Some(&data)) };
        // SAFETY: `h` was opened above.
        let _ = unsafe { RegCloseKey(h) };
        check(e, &format!("set {key}\\{name}"))
    }

    fn delete_value(&mut self, key: &Key, name: &str) -> Result<(), Error> {
        let Some(h) = self.open(key, true)? else {
            return Ok(());
        };
        let n = wide(name);
        // SAFETY: `n` is NUL terminated; `h` is open for writing.
        let e = unsafe { RegDeleteValueW(h, PCWSTR(n.as_ptr())) };
        // SAFETY: `h` was opened above.
        let _ = unsafe { RegCloseKey(h) };
        if e == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            check(e, &format!("delete value {key}\\{name}"))
        }
    }
}
