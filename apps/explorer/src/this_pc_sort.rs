//! Sorting the drives of "Dieser PC". Stock enables "Sortieren" there with its own list:
//! Name, Typ, Gesamtgröße, "Mehr" (Freier Speicherplatz, Dateisystem, Kommentare,
//! Netzwerkadresse, Prozent belegt), Aufsteigend, Absteigend, Gruppieren nach (measured
//! 2026-12-25, docs/experiments/chrome-2026-12-25.md).

use crate::flyout_menu::{MenuEntry, MenuSpec};
#[cfg(windows)]
use reforge_shell::Drive;
#[cfg(windows)]
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PcKey {
    #[default]
    Name,
    Type,
    TotalSize,
    FreeSpace,
    FileSystem,
    Comment,
    NetworkAddress,
    PercentUsed,
}

/// The sort of the drive list: what by, and ascending or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PcSort {
    pub key: PcKey,
    pub ascending: bool,
}

impl Default for PcSort {
    fn default() -> Self {
        PcSort {
            key: PcKey::Name,
            ascending: true,
        }
    }
}

#[cfg(windows)]
/// Share of the drive that is used, in thousandths (drives without a size come last).
fn used_permille(d: &Drive) -> Option<u64> {
    let total = d.total.filter(|&t| t > 0)?;
    let free = d.free.unwrap_or(0).min(total);
    Some((total - free) * 1000 / total)
}

#[cfg(windows)]
fn text_order(a: &str, b: &str) -> Ordering {
    a.to_lowercase().cmp(&b.to_lowercase())
}

#[cfg(windows)]
fn compare(key: PcKey, a: &Drive, b: &Drive) -> Ordering {
    let by_name = || text_order(&a.name, &b.name);
    match key {
        PcKey::Name => by_name(),
        PcKey::Type => text_order(&a.kind, &b.kind).then_with(by_name),
        PcKey::TotalSize => a.total.cmp(&b.total).then_with(by_name),
        PcKey::FreeSpace => a.free.cmp(&b.free).then_with(by_name),
        PcKey::FileSystem => text_order(&a.file_system, &b.file_system).then_with(by_name),
        // Windows has nothing to say for these on a local drive: the order stays by name.
        PcKey::Comment | PcKey::NetworkAddress => by_name(),
        PcKey::PercentUsed => used_permille(a).cmp(&used_permille(b)).then_with(by_name),
    }
}

#[cfg(windows)]
/// Order the drives. Descending reverses the whole order, as the folder lists do.
pub fn sort(drives: &mut [Drive], by: PcSort) {
    drives.sort_by(|a, b| {
        let o = compare(by.key, a, b);
        if by.ascending { o } else { o.reverse() }
    });
}

const ID_KEY_BASE: usize = 1;
const ID_ASC: usize = 20;
const ID_DESC: usize = 21;
const ID_MORE: usize = 22;
const ID_GROUP: usize = 23;
const ID_GROUP_BASE: usize = 40;

/// The keys in the menu order: the three on top, then the ones under "Mehr".
const TOP: [(PcKey, &str); 3] = [
    (PcKey::Name, "Name"),
    (PcKey::Type, "Typ"),
    (PcKey::TotalSize, "Gesamtgröße"),
];
const MORE: [(PcKey, &str); 5] = [
    (PcKey::FreeSpace, "Freier Speicherplatz"),
    (PcKey::FileSystem, "Dateisystem"),
    (PcKey::Comment, "Kommentare"),
    (PcKey::NetworkAddress, "Netzwerkadresse"),
    (PcKey::PercentUsed, "Prozent belegt"),
];

fn key_id(key: PcKey) -> usize {
    ID_KEY_BASE
        + TOP
            .iter()
            .chain(MORE.iter())
            .position(|(k, _)| *k == key)
            .unwrap_or(0)
}

/// The Sortieren menu of "Dieser PC".
pub fn menu(current: PcSort) -> MenuSpec {
    let mut entries = sort_entries(current, 0);
    entries.push(MenuEntry::Separator);
    entries.push(MenuEntry::item(ID_GROUP, "Gruppieren nach").submenu(group_entries(0)));
    MenuSpec::new(entries).min_width(196)
}

/// The keys and directions of the sort, with every command id raised by `base` (the context
/// menu of the background lists them as its "Sortieren nach" submenu).
pub fn sort_entries(current: PcSort, base: usize) -> Vec<MenuEntry> {
    // TODO: read the property names from the shell's drive columns.
    let item = |(key, label): &(PcKey, &str)| {
        MenuEntry::item(base + key_id(*key), *label).radio(current.key == *key)
    };
    let mut entries: Vec<MenuEntry> = TOP.iter().map(item).collect();
    entries.push(MenuEntry::item(base + ID_MORE, "Mehr").submenu(MORE.iter().map(item).collect()));
    entries.push(MenuEntry::Separator);
    entries.push(MenuEntry::item(base + ID_ASC, "Aufsteigend").radio(current.ascending));
    entries.push(MenuEntry::item(base + ID_DESC, "Absteigend").radio(!current.ascending));
    entries
}

/// "Sortieren nach" of the background menu of "Dieser PC": four keys (the command bar's
/// "Mehr" keys are not offered there), then the direction. Measured 2026-12-25.
pub fn background_sort_entries(current: PcSort, base: usize) -> Vec<MenuEntry> {
    let mut entries: Vec<MenuEntry> = TOP
        .iter()
        .chain(MORE.iter().take(1))
        .map(|(key, label)| MenuEntry::item(base + key_id(*key), *label).radio(current.key == *key))
        .collect();
    entries.push(MenuEntry::Separator);
    entries.push(MenuEntry::item(base + ID_ASC, "Aufsteigend").radio(current.ascending));
    entries.push(MenuEntry::item(base + ID_DESC, "Absteigend").radio(!current.ascending));
    entries
}

/// Id of "Mehr..." at the end of the background menu's "Gruppieren nach" (`base` raised).
pub const fn group_more_id(base: usize) -> usize {
    base + ID_GROUP_BASE + 20
}

/// "Gruppieren nach" of the background menu of "Dieser PC": the four keys with "Typ" marked (the
/// drives sit under "Geräte und Laufwerke"), "(Keine)", the direction, and "Mehr...".
pub fn background_group_entries(current: PcSort, base: usize) -> Vec<MenuEntry> {
    let keys = ["Name", "Typ", "Gesamtgröße", "Freier Speicherplatz"];
    let mut entries: Vec<MenuEntry> = keys
        .iter()
        .enumerate()
        .map(|(i, label)| MenuEntry::item(base + ID_GROUP_BASE + i, *label).radio(i == 1))
        .collect();
    entries.push(MenuEntry::item(
        base + ID_GROUP_BASE + MORE.len() + TOP.len(),
        "(Keine)",
    ));
    entries.push(MenuEntry::Separator);
    entries.push(MenuEntry::item(base + ID_ASC, "Aufsteigend").radio(current.ascending));
    entries.push(MenuEntry::item(base + ID_DESC, "Absteigend").radio(!current.ascending));
    entries.push(MenuEntry::Separator);
    entries.push(MenuEntry::item(group_more_id(base), "Mehr..."));
    entries
}

/// "Gruppieren nach" on "Dieser PC": the same keys as the sort and (Keine). Stock groups the
/// drives by Typ, which is the "Geräte und Laufwerke" header; regrouping by the other keys is
/// not done yet, so only the entry for Typ is marked.
pub fn group_entries(base: usize) -> Vec<MenuEntry> {
    let keys = [
        (PcKey::Name, "Name"),
        (PcKey::Type, "Typ"),
        (PcKey::TotalSize, "Gesamtgröße"),
        (PcKey::FreeSpace, "Freier Speicherplatz"),
        (PcKey::FileSystem, "Dateisystem"),
        (PcKey::Comment, "Kommentare"),
        (PcKey::NetworkAddress, "Netzwerkadresse"),
        (PcKey::PercentUsed, "Prozent belegt"),
    ];
    let mut entries: Vec<MenuEntry> = keys
        .iter()
        .enumerate()
        .map(|(i, (key, label))| {
            MenuEntry::item(base + ID_GROUP_BASE + i, *label).radio(*key == PcKey::Type)
        })
        .collect();
    entries.push(MenuEntry::item(
        base + ID_GROUP_BASE + keys.len(),
        "(Keine)",
    ));
    entries
}

/// What a command of `menu` changes in the sort.
pub fn choose(cmd: usize, current: PcSort) -> Option<PcSort> {
    match cmd {
        ID_ASC => Some(PcSort {
            ascending: true,
            ..current
        }),
        ID_DESC => Some(PcSort {
            ascending: false,
            ..current
        }),
        _ => TOP
            .iter()
            .chain(MORE.iter())
            .find(|(k, _)| key_id(*k) == cmd)
            .map(|(key, _)| PcSort {
                key: *key,
                ascending: current.ascending,
            }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn drive(name: &str, kind: &str, total: u64, free: u64, fs: &str) -> Drive {
        Drive {
            root: format!("{}:\\", &name[..1]),
            name: name.to_string(),
            kind: kind.to_string(),
            total: Some(total),
            free: Some(free),
            file_system: fs.to_string(),
        }
    }

    #[cfg(windows)]
    fn names(drives: &[Drive]) -> Vec<&str> {
        drives.iter().map(|d| d.name.as_str()).collect()
    }

    #[cfg(windows)]
    fn sample() -> Vec<Drive> {
        vec![
            drive("C", "Lokaler Datenträger", 930, 106, "NTFS"),
            drive("D", "CD-Laufwerk", 0, 0, ""),
            drive("X", "Lokaler Datenträger", 2000, 31, "exFAT"),
        ]
    }

    #[cfg(windows)]
    fn order(key: PcKey, ascending: bool) -> Vec<String> {
        let mut d = sample();
        sort(&mut d, PcSort { key, ascending });
        names(&d).iter().map(|s| s.to_string()).collect()
    }

    #[cfg(windows)]
    #[test]
    fn name_type_and_size() {
        assert_eq!(order(PcKey::Name, true), ["C", "D", "X"]);
        assert_eq!(order(PcKey::Name, false), ["X", "D", "C"]);
        assert_eq!(order(PcKey::Type, true), ["D", "C", "X"]);
        assert_eq!(order(PcKey::TotalSize, true), ["D", "C", "X"]);
        assert_eq!(order(PcKey::TotalSize, false), ["X", "C", "D"]);
    }

    #[test]
    fn menu_ids_round_trip() {
        let now = PcSort::default();
        for (key, _) in TOP.iter().chain(MORE.iter()) {
            assert_eq!(choose(key_id(*key), now).unwrap().key, *key);
        }
        assert!(!choose(ID_DESC, now).unwrap().ascending);
        assert_eq!(choose(ID_MORE, now), None);
    }

    #[cfg(windows)]
    #[test]
    fn free_space_file_system_and_percent() {
        assert_eq!(order(PcKey::FreeSpace, true), ["D", "X", "C"]);
        assert_eq!(order(PcKey::FileSystem, true), ["D", "X", "C"]);
        // No size sorts before everything; X is 98.5 percent full, C 88.6.
        assert_eq!(order(PcKey::PercentUsed, true), ["D", "C", "X"]);
    }
}
