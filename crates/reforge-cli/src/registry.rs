//! Registry types and a backend trait, so the install and undo logic can be tested on any host
//! with an in-memory registry before it ever touches a real one.

#[cfg(test)]
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Hive {
    /// HKEY_CURRENT_USER: settings for one user, no administrator rights needed.
    CurrentUser,
    /// HKEY_LOCAL_MACHINE: the whole machine, needs administrator rights.
    LocalMachine,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Key {
    pub hive: Hive,
    /// Path below the hive, with backslashes, for example `Software\Classes\Folder\shell\open\command`.
    pub path: String,
}

impl Key {
    pub fn new(hive: Hive, path: &str) -> Key {
        Key {
            hive,
            path: path.to_string(),
        }
    }

    /// Every key from the top down to this one, for creating or cleaning up a path.
    pub fn ancestry(&self) -> Vec<Key> {
        let mut out = Vec::new();
        let mut acc = String::new();
        for part in self.path.split('\\').filter(|p| !p.is_empty()) {
            if !acc.is_empty() {
                acc.push('\\');
            }
            acc.push_str(part);
            out.push(Key {
                hive: self.hive,
                path: acc.clone(),
            });
        }
        out
    }
}

impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hive = match self.hive {
            Hive::CurrentUser => "HKCU",
            Hive::LocalMachine => "HKLM",
        };
        write!(f, "{hive}\\{}", self.path)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Value {
    Str(String),
    ExpandStr(String),
    Dword(u32),
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Str(s) => write!(f, "REG_SZ {s}"),
            Value::ExpandStr(s) => write!(f, "REG_EXPAND_SZ {s}"),
            Value::Dword(d) => write!(f, "REG_DWORD {d:#x}"),
        }
    }
}

pub type Error = String;

/// What the install logic needs from a registry. A value name of `""` is the key's default value.
pub trait Registry {
    fn key_exists(&self, key: &Key) -> Result<bool, Error>;
    #[cfg_attr(not(any(test, windows)), allow(dead_code))]
    fn create_key(&mut self, key: &Key) -> Result<(), Error>;
    /// Delete a key only if it has no values and no subkeys. Returns whether it was deleted.
    fn delete_key_if_empty(&mut self, key: &Key) -> Result<bool, Error>;
    fn get_value(&self, key: &Key, name: &str) -> Result<Option<Value>, Error>;
    fn set_value(&mut self, key: &Key, name: &str, value: &Value) -> Result<(), Error>;
    fn delete_value(&mut self, key: &Key, name: &str) -> Result<(), Error>;
}

/// A registry that lives in memory, for tests.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryRegistry {
    keys: BTreeMap<Key, BTreeMap<String, Value>>,
}

#[cfg(test)]
impl MemoryRegistry {
    pub fn new() -> MemoryRegistry {
        MemoryRegistry::default()
    }

    /// Every key and value, for comparing whole states in tests.
    pub fn snapshot(&self) -> BTreeMap<Key, BTreeMap<String, Value>> {
        self.keys.clone()
    }
}

#[cfg(test)]
impl Registry for MemoryRegistry {
    fn key_exists(&self, key: &Key) -> Result<bool, Error> {
        Ok(self.keys.contains_key(key))
    }

    fn create_key(&mut self, key: &Key) -> Result<(), Error> {
        for k in key.ancestry() {
            self.keys.entry(k).or_default();
        }
        Ok(())
    }

    fn delete_key_if_empty(&mut self, key: &Key) -> Result<bool, Error> {
        let has_values = self.keys.get(key).is_some_and(|v| !v.is_empty());
        let prefix = format!("{}\\", key.path);
        let has_children = self
            .keys
            .keys()
            .any(|k| k.hive == key.hive && k.path.starts_with(&prefix));
        if !self.keys.contains_key(key) || has_values || has_children {
            return Ok(false);
        }
        self.keys.remove(key);
        Ok(true)
    }

    fn get_value(&self, key: &Key, name: &str) -> Result<Option<Value>, Error> {
        Ok(self.keys.get(key).and_then(|v| v.get(name)).cloned())
    }

    fn set_value(&mut self, key: &Key, name: &str, value: &Value) -> Result<(), Error> {
        self.create_key(key)?;
        self.keys
            .get_mut(key)
            .ok_or("key vanished")?
            .insert(name.to_string(), value.clone());
        Ok(())
    }

    fn delete_value(&mut self, key: &Key, name: &str) -> Result<(), Error> {
        if let Some(v) = self.keys.get_mut(key) {
            v.remove(name);
        }
        Ok(())
    }
}
