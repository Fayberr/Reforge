//! Which command bar buttons fit at a given window width (measured on stock Explorer, Windows 11
//! build 26300, German, dark, 100 percent, 2026-12-25; see docs/experiments/chrome-2026-12-25.md).
//!
//! Stock keeps the "..." button after the last command that is shown and shows a command only
//! while the "..." behind it still fits in front of the button at the right edge. That is one
//! rule for every command: a command is shown when the window is at least `ROOM` pixels wider
//! than the x position its trailing "..." would take. Commands drop from the right, one at a
//! time, as the window gets narrower. The same thresholds came out when the window grew and when
//! it shrank. Pure arithmetic, no Windows calls.

/// Window width minus the x of the "..." button (the same x as `more_x` in the command bar) at
/// which a command is still shown (1 px scans: 156).
pub const ROOM: i32 = 156;
/// The window is this much wider than the content width the command bar is painted with.
pub const WINDOW_EXTRA: i32 = 8;

/// Window width from which the "..." behind "Alle extrahieren" (one .zip selected) sits 14 px
/// instead of 9 px behind it (stock, 1 px scan on 2026-12-25: 9 px up to 1000, 14 px from 1001).
pub const EXTRACT_WIDE_WINDOW: i32 = 1001;

/// Gap between "Alle extrahieren" and the "..." button at a command bar painted up to `right`.
pub fn extract_more_gap(right: i32) -> i32 {
    if right + WINDOW_EXTRA >= EXTRACT_WIDE_WINDOW {
        14
    } else {
        9
    }
}

/// First x of the "..." button after the paste button, which is where it sits with `k` icon
/// buttons (cut, copy, paste, rename, share, delete) shown: 253 + 48 * (k - 3).
pub const fn icon_more_x(k: usize) -> i32 {
    109 + 48 * k as i32
}

/// Where the command bar's trailing "..." is and which commands precede it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stage {
    /// "Neu" is shown.
    pub neu: bool,
    /// The separator after "Neu" (x 102) is drawn.
    pub sep_neu: bool,
    /// Icon buttons shown after "Neu": cut, copy, paste, rename, share, delete.
    pub icons: usize,
    /// Buttons of the middle group shown (Sortieren, Anzeigen, ...).
    pub mid: usize,
    /// Left edge of the "..." button's slot.
    pub more_x: i32,
    /// The separator after the icon buttons (x 395) is drawn.
    pub sep_icons: bool,
    /// The separator after the middle group is drawn.
    pub sep_mid: bool,
}

/// The stages of an ordinary folder, narrowest first.
pub fn standard_stages() -> Vec<Stage> {
    let plain = |icons, mid, more_x, sep_icons, sep_mid| Stage {
        neu: true,
        sep_neu: true,
        icons,
        mid,
        more_x,
        sep_icons,
        sep_mid,
    };
    let mut stages = vec![
        // Narrowest: not even "Neu" (down to the minimum window width, "..." sits at x 16).
        Stage {
            neu: false,
            sep_neu: false,
            ..plain(0, 0, 16, false, false)
        },
        // "Neu" first comes without the separator behind it ("..." at 104, 5 px closer).
        Stage {
            sep_neu: false,
            ..plain(0, 0, 104, false, false)
        },
    ];
    stages.extend((0..=5).map(|k| plain(k, 0, icon_more_x(k), false, false)));
    // With all six icons the "..." first sits right behind the delete button, 5 px later (with
    // the separator that follows it) once there is room for that.
    stages.push(plain(6, 0, 397, false, false));
    stages.push(plain(6, 0, 402, true, false));
    stages.push(plain(6, 1, 517, true, false));
    stages.push(plain(6, 2, 633, true, false));
    stages.push(plain(6, 2, 638, true, true));
    stages
}

/// Whether a "..." at `more_x` fits in a command bar painted up to `right`.
pub fn fits(more_x: i32, right: i32) -> bool {
    right + WINDOW_EXTRA >= more_x + ROOM
}

/// The widest stage that fits, or `None` when not even the narrowest does.
pub fn pick(stages: &[Stage], right: i32) -> Option<Stage> {
    stages.iter().rev().copied().find(|s| fits(s.more_x, right))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (window width, icons, mid, "..." x) read from the stock captures every 5 px, `none` case.
    const MEASURED: [(i32, usize, usize, i32); 11] = [
        (260, 0, 0, 104),
        (270, 0, 0, 109),
        (430, 3, 0, 253),
        (460, 4, 0, 301),
        (505, 5, 0, 349),
        (555, 6, 0, 397),
        (560, 6, 0, 402),
        (675, 6, 1, 517),
        (790, 6, 2, 633),
        (795, 6, 2, 638),
        (1000, 6, 2, 638),
    ];

    #[test]
    fn thresholds_match_stock() {
        let stages = standard_stages();
        for (w, icons, mid, more_x) in MEASURED {
            let s = pick(&stages, w - WINDOW_EXTRA).unwrap();
            assert_eq!(
                (s.icons, s.mid, s.more_x),
                (icons, mid, more_x),
                "width {w}"
            );
        }
    }

    #[test]
    fn extract_gap_widens_at_1001() {
        assert_eq!(extract_more_gap(1000 - WINDOW_EXTRA), 9);
        assert_eq!(extract_more_gap(1001 - WINDOW_EXTRA), 14);
    }

    #[test]
    fn a_stage_needs_its_whole_room() {
        let stages = standard_stages();
        for s in stages.iter().skip(1) {
            let right = s.more_x + ROOM - WINDOW_EXTRA;
            assert_eq!(pick(&stages, right), Some(*s), "at {right}");
            assert_ne!(pick(&stages, right - 1), Some(*s), "at {}", right - 1);
        }
    }
}
