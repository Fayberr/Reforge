//! Row sizes of the list and the navigation pane for normal and compact view.
//!
//! Compact view ("Kompakte Ansicht" in Anzeigen > Einblenden) shrinks the rows to three quarters,
//! as measured on stock Windows 11 build 26300 (list rows 28 to 21 px, navigation rows 32 to
//! 24 px, icon and text keep their place relative to the row centre). The default values are the
//! reference screenshot's, so nothing changes unless the option is switched on.

use std::sync::atomic::{AtomicBool, Ordering};

static COMPACT: AtomicBool = AtomicBool::new(false);
static CHECKBOXES: AtomicBool = AtomicBool::new(false);

pub fn set_checkboxes(on: bool) {
    CHECKBOXES.store(on, Ordering::Relaxed);
}

/// Are the item check boxes shown (Anzeigen > Einblenden > Elementkontrollkästchen)?
pub fn checkboxes() -> bool {
    CHECKBOXES.load(Ordering::Relaxed)
}

/// How far the Name column's icon and text move right when the check boxes are shown.
pub fn name_content_dx() -> i32 {
    if checkboxes() {
        crate::checkbox::CONTENT_SHIFT
    } else {
        0
    }
}

/// Where a row's box sits below the row top.
pub fn checkbox_dy() -> i32 {
    (row_h() - crate::checkbox::SIZE) / 2
}

pub fn set_compact(on: bool) {
    COMPACT.store(on, Ordering::Relaxed);
}

pub fn compact() -> bool {
    COMPACT.load(Ordering::Relaxed)
}

fn pick(normal: i32, compact_value: i32) -> i32 {
    if compact() { compact_value } else { normal }
}

/// Height of a list row.
pub fn row_h() -> i32 {
    pick(28, 21)
}

/// Offsets from a list row's top to its text, icon and selection pill.
pub fn text_dy() -> i32 {
    pick(6, 4)
}

pub fn icon_dy() -> i32 {
    pick(5, 3)
}

pub fn select_dy() -> i32 {
    pick(1, 1)
}

pub fn select_h() -> i32 {
    pick(24, 19)
}

/// Height of a navigation pane row.
pub fn nav_row_h() -> i32 {
    pick(32, 24)
}

/// Where the first navigation row starts.
pub fn nav_rows_top() -> i32 {
    pick(142, 139)
}

/// How far navigation row content (chevron, icon, label) moves left when the rows are compact.
pub fn nav_content_dx() -> i32 {
    pick(0, -8)
}

/// How far navigation row content moves up when the rows are compact (it was laid out for 32 px).
/// Stock lands one pixel lower than half the height difference.
pub fn nav_content_dy() -> i32 {
    pick(0, -3)
}

/// Stock hides the navigation chevrons in compact view.
pub fn nav_chevrons_visible() -> bool {
    !compact()
}

/// The Name column header text moves left by this much (stock, compact view).
pub fn name_header_dx() -> i32 {
    pick(0, -13)
}

/// The sort arrow above the Name column moves left by this much (stock, compact view).
pub fn name_caret_dx() -> i32 {
    pick(0, -6)
}

/// Standard Details wheel travel from the top was 69, 153, 321 and 657 px at
/// 1, 2, 4 and 8 notches. Subsequent steps advance by three complete rows.
pub fn details_wheel_delta(notches: i32, scroll: i32, row: i32) -> i32 {
    let delta = -notches * 3 * row;
    if row == 28 && scroll == 0 && delta > 0 {
        delta - 15
    } else {
        delta
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The density is one flag for the whole program: the tests that read or set it take turns.
    static FLAG: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn wheel_leaves_the_top_once_per_scroll() {
        for (n, d) in [(1, 69), (2, 153), (4, 321), (8, 657)] {
            assert_eq!(details_wheel_delta(-n, 0, 28), d);
        }
        assert_eq!(details_wheel_delta(-1, 69, 28), 84);
        assert_eq!(details_wheel_delta(1, 153, 28), -84);
        assert_eq!(details_wheel_delta(-1, 0, 21), 63);
    }

    #[test]
    fn normal_density_is_the_reference_layout() {
        let _turn = FLAG.lock();
        assert!(!compact());
        assert_eq!(
            (row_h(), text_dy(), icon_dy(), select_dy(), select_h()),
            (28, 6, 5, 1, 24)
        );
        assert_eq!(
            (nav_row_h(), nav_rows_top(), nav_content_dy()),
            (32, 142, 0)
        );
    }

    #[test]
    fn compact_rows_are_three_quarters() {
        // Other tests read the flag, so restore it before any assert can end this test.
        let _turn = FLAG.lock();
        set_compact(true);
        let values = (row_h(), nav_row_h(), nav_content_dy(), nav_content_dx());
        set_compact(false);
        assert_eq!(values, (21, 24, -3, -8));
    }
}
