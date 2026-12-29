//! Portable OLE decisions. Coordinates and metadata are supplied by the UI and shell.
pub const COPY: u32 = 1;
pub const MOVE: u32 = 2;
pub const LINK: u32 = 4;
pub const ALL: u32 = COPY | MOVE | LINK;
pub const LEFT: u32 = 1;
pub const SHIFT: u32 = 4;
pub const CTRL: u32 = 8;
pub const ALT: u32 = 32;

pub fn crossed(start: (i32, i32), now: (i32, i32), threshold: (i32, i32)) -> bool {
    (i64::from(now.0) - i64::from(start.0)).abs() > i64::from(threshold.0.max(0))
        || (i64::from(now.1) - i64::from(start.1)).abs() > i64::from(threshold.1.max(0))
}

pub fn effect(keys: u32, same_volume: bool, allowed: u32) -> u32 {
    let explicit = if keys & ALT != 0 || keys & (CTRL | SHIFT) == CTRL | SHIFT {
        LINK
    } else if keys & CTRL != 0 {
        COPY
    } else if keys & SHIFT != 0 {
        MOVE
    } else {
        0
    };
    if explicit != 0 {
        return explicit & allowed;
    }
    let preferred = if same_volume { MOVE } else { COPY };
    [preferred, COPY, MOVE, LINK]
        .into_iter()
        .find(|e| allowed & e != 0)
        .unwrap_or(0)
}

fn normalized(path: &str) -> String {
    path.trim_start_matches(r"\\?\")
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

pub fn same_folder(source: &str, destination: &str) -> bool {
    let source = normalized(source);
    source
        .rsplit_once('\\')
        .is_some_and(|(p, _)| p == normalized(destination))
}

pub fn recursive(source: &str, destination: &str) -> bool {
    let source = normalized(source);
    let destination = normalized(destination);
    destination == source || destination.starts_with(&(source + "\\"))
}

/// Geometry selects a folder row first, otherwise the open folder. Nonfolder regions reject.
pub fn target<T>(folder_row: Option<T>, current: Option<T>, in_list: bool) -> Option<T> {
    if in_list {
        folder_row.or(current)
    } else {
        folder_row
    }
}

pub fn scroll(y: i32, top: i32, bottom: i32) -> i32 {
    if y < top || y >= bottom {
        0
    } else if y < top + 28 {
        -28
    } else if y >= bottom - 28 {
        28
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn threshold_is_axis_based_and_click_does_not_drag() {
        assert!(!crossed((10, 10), (14, 14), (4, 4)));
        assert!(crossed((10, 10), (5, 10), (4, 4)));
        assert!(crossed((10, 10), (10, 15), (4, 4)));
        assert!(crossed((i32::MIN, 0), (i32::MAX, 0), (4, 4)));
    }
    #[test]
    fn keys_and_volumes_choose_effects() {
        assert_eq!(effect(LEFT, true, ALL), MOVE);
        assert_eq!(effect(LEFT, false, ALL), COPY);
        for same in [false, true] {
            assert_eq!(effect(LEFT | CTRL, same, ALL), COPY);
            assert_eq!(effect(LEFT | SHIFT, same, ALL), MOVE);
            assert_eq!(effect(LEFT | ALT, same, ALL), LINK);
            assert_eq!(effect(LEFT | CTRL | SHIFT, same, ALL), LINK);
        }
        assert_eq!(effect(CTRL, true, MOVE), 0);
        assert_eq!(effect(0, true, COPY), COPY);
        assert_eq!(effect(0, false, 0), 0);
    }
    #[test]
    fn same_folder_moves_and_recursive_targets() {
        assert!(same_folder(r"C:\Work\a.txt", r"c:\work\"));
        assert!(same_folder(r"\\?\C:\Work\a.txt", r"C:\WORK"));
        assert!(!same_folder(r"C:\Work\child\a.txt", r"C:\Work"));
        assert!(recursive(r"C:\Work", r"C:\Work\child"));
        assert!(!recursive(r"C:\Work", r"C:\Worker"));
    }
    #[test]
    fn target_rows_background_and_other_regions() {
        assert_eq!(target(Some("child"), Some("current"), true), Some("child"));
        assert_eq!(target(None, Some("current"), true), Some("current"));
        assert_eq!(target(Some("nav or tab"), None, false), Some("nav or tab"));
        assert_eq!(target(None, Some("current"), false), None);
        assert_eq!(target::<&str>(None, None, true), None);
    }
    #[test]
    fn autoscroll_stays_inside_list() {
        assert_eq!(scroll(170, 166, 1000), -28);
        assert_eq!(scroll(990, 166, 1000), 28);
        assert_eq!(scroll(500, 166, 1000), 0);
        assert_eq!(scroll(1001, 166, 1000), 0);
    }
}
