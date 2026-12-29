//! The access keys of the context menu's rows: the letters stock shows as badges beside the
//! entries when the menu is opened with Shift+F10 or the menu key, and that press them.
//!
//! Measured on the PC (de-DE, build 26300, case `shiftf10` and `shiftf10-empty`, 2026-12-25): the
//! letters are the classic menu's mnemonics, so they differ per language. Only the entries that
//! stock labelled are listed; an entry that is not in the table gets no badge (stock has none on
//! "Komprimieren in"). A letter that two entries share is numbered in menu order (`M1`, `M2`).
//! Still to measure: the letters of "Einfügen", of the drive rows, of the rows of a shortcut or a
//! zip file and of the other languages (they must come from the classic menu's `&` marks).

use crate::context_menu_ui::{
    ID_APP_EXTENSIONS, ID_COPY, ID_COPY_PATH, ID_CUSTOMIZE, ID_CUT, ID_DELETE, ID_GROUP_SUB,
    ID_NEW_SUB, ID_OPEN, ID_OPEN_WITH, ID_PIN_HOME, ID_PROPERTIES, ID_REFRESH, ID_RENAME, ID_SHARE,
    ID_SORT_SUB, ID_UNDO, ID_VIEW_SUB,
};
use crate::flyout_menu::{MenuEntry, MenuSpec};

/// The letter for a command, `None` when stock shows no badge or it was not measured.
pub fn key_for(id: usize) -> Option<char> {
    Some(match id {
        ID_CUT => 'A',
        ID_COPY => 'K',
        ID_RENAME => 'U',
        ID_SHARE => 'F',
        ID_DELETE => 'L',
        ID_OPEN => 'Ö',
        ID_OPEN_WITH => 'M',
        ID_COPY_PATH => 'P',
        ID_PIN_HOME => 'F',
        ID_PROPERTIES => 'I',
        ID_APP_EXTENSIONS => 'E',
        ID_CUSTOMIZE => 'M',
        ID_VIEW_SUB => 'S',
        ID_SORT_SUB => 'O',
        ID_GROUP_SUB => 'U',
        ID_REFRESH => 'K',
        ID_UNDO => 'R',
        ID_NEW_SUB => 'N',
        _ => return None,
    })
}

/// Give the menu the access keys of its entries and quick actions.
pub fn with_access_keys(spec: MenuSpec) -> MenuSpec {
    let entries = spec
        .entries
        .iter()
        .map(|e| match e {
            MenuEntry::Item { id, .. } => key_for(*id),
            MenuEntry::Separator => None,
        })
        .collect();
    let quick = spec.quick_actions.iter().map(|a| key_for(a.id)).collect();
    spec.access_keys(entries, quick)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flyout_menu::QuickAction;

    fn tips(spec: &MenuSpec) -> Vec<String> {
        spec.keytips().into_iter().map(|t| t.2).collect()
    }

    #[test]
    fn file_menu_letters_are_numbered_in_stocks_order() {
        // The rows of the measured menu of a text file, top to bottom.
        let spec = MenuSpec::new(vec![
            MenuEntry::item(ID_OPEN, "Öffnen"),
            MenuEntry::item(ID_OPEN_WITH, "Öffnen mit"),
            MenuEntry::item(ID_COPY_PATH, "Als Pfad kopieren"),
            MenuEntry::item(crate::context_menu_ui::ID_COMPRESS_SUB, "Komprimieren in"),
            MenuEntry::item(ID_PIN_HOME, "Zu Favoriten hinzufügen"),
            MenuEntry::item(ID_PROPERTIES, "Eigenschaften"),
            MenuEntry::Separator,
            MenuEntry::item(ID_APP_EXTENSIONS, "App-Erweiterungen"),
            MenuEntry::Separator,
            MenuEntry::item(ID_CUSTOMIZE, "Menü anpassen"),
        ])
        .quick_actions(vec![
            QuickAction::new(ID_CUT, ' ', "Ausschneiden"),
            QuickAction::new(ID_COPY, ' ', "Kopieren"),
            QuickAction::new(ID_RENAME, ' ', "Umbenennen"),
            QuickAction::new(ID_SHARE, ' ', "Freigabe"),
            QuickAction::new(ID_DELETE, ' ', "Löschen"),
        ]);
        // Stock: A K U F1 L, then Ö M1 P (none) F2 I E M2.
        assert_eq!(
            tips(&with_access_keys(spec)),
            [
                "A", "K", "U", "F1", "L", "Ö", "M1", "P", "F2", "I", "E", "M2"
            ]
        );
    }

    #[test]
    fn folder_background_letters() {
        let spec = MenuSpec::new(vec![
            MenuEntry::item(ID_VIEW_SUB, "Ansicht"),
            MenuEntry::item(ID_SORT_SUB, "Sortieren nach"),
            MenuEntry::item(ID_GROUP_SUB, "Gruppieren nach"),
            MenuEntry::item(ID_REFRESH, "Aktualisieren"),
            MenuEntry::Separator,
            MenuEntry::item(ID_UNDO, "Verschieben rückgängig machen"),
            MenuEntry::item(ID_NEW_SUB, "Neu"),
            MenuEntry::item(ID_PROPERTIES, "Eigenschaften"),
            MenuEntry::item(ID_APP_EXTENSIONS, "App-Erweiterungen"),
            MenuEntry::item(ID_CUSTOMIZE, "Menü anpassen"),
        ]);
        assert_eq!(
            tips(&with_access_keys(spec)),
            ["S", "O", "U", "K", "R", "N", "I", "E", "M"]
        );
    }

    #[test]
    fn a_disabled_entry_gets_no_badge() {
        let spec = MenuSpec::new(vec![
            MenuEntry::item(ID_COPY_PATH, "Als Pfad kopieren").enabled(false),
            MenuEntry::item(ID_PROPERTIES, "Eigenschaften"),
        ]);
        assert_eq!(tips(&with_access_keys(spec)), ["I"]);
    }
}
