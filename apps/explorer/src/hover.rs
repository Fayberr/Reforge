//! Explorer-specific hover targets wired onto `reforge_kit::hover::HoverEngine`.

#[cfg(windows)]
pub use reforge_kit::draw;
#[cfg_attr(not(windows), allow(unused_imports))]
pub use reforge_kit::hover::{
    CMD_BUTTON_HOVER, DirtyRect, HEADER_HOVER, NAV_BUTTON_HOVER, NAV_ROW_HOVER, ROW_HOVER,
    STRIP_BUTTON_HOVER, SetResult, blend_rgb, intersect_rect, rects_intersect, union_rect,
};
#[cfg(test)]
use reforge_kit::hover::{FADE_IN_MS, FADE_OUT_MS, MAX_SLOTS, ease_out_cubic};

/// Navigation row buttons (re-exported as `crate::frame::Button` on Windows).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NavButton {
    Back,
    Forward,
    Up,
    Refresh,
}

/// Command bar buttons (re-exported as `crate::commandbar::CmdButton` on Windows).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CmdButton {
    New,
    Cut,
    Copy,
    Paste,
    Rename,
    Share,
    Delete,
    Sort,
    View,
    More,
    Preview,
    /// "Suchoptionen": only in search results.
    SearchOptions,
    /// "Suche schließen": only in search results.
    CloseSearch,
    /// "Alle extrahieren": only inside a ZIP archive.
    ExtractAll,
    /// "Als Hintergrund festlegen": one image is selected.
    Wallpaper,
    /// "Nach links drehen": pictures that can be rotated are selected.
    RotateLeft,
    /// "Filter": only on `Start`.
    Filter,
    /// "Papierkorb leeren": only in the Recycle Bin.
    EmptyBin,
    /// "Alle Elemente wiederherstellen" (the selected ones when something is selected).
    RestoreBin,
    /// "Sammlung": which picture folders the Gallery shows.
    Collection,
    /// "Telefonfotos hinzufügen": only in the Gallery.
    PhonePhotos,
}

/// Unified identifier for every interactive hoverable element in the Explorer window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HoverTarget {
    /// Details row index or non-Details view mode cell index.
    ListItem(usize),
    /// Visible column header index in Details mode.
    ColumnHeader(usize),
    /// Group header index in the grouped Details list.
    GroupHeader(usize),
    /// Flattened visible row index in the navigation pane.
    NavRow(usize),
    /// Back, Forward, Up, or Refresh button in the navigation row.
    NavButton(NavButton),
    /// Breadcrumb segment index inside the address bar.
    Crumb(usize),
    /// The "..." button in front of a collapsed breadcrumb.
    CrumbOverflow,
    /// The `>` after a breadcrumb segment.
    CrumbChevron(usize),
    /// Address field background (outside individual breadcrumb segments).
    AddressField,
    /// Search box field.
    SearchField,
    /// Enabled command bar button.
    CmdButton(CmdButton),
    /// Tab strip target (inactive tab, tab close, add tab, minimize, maximize, close window).
    Tab(crate::tabs::Hit),
    /// Bottom-right status bar view toggle button (0 = Details, 1 = Large Icons).
    StatusViewBtn(usize),
}

impl HoverTarget {
    /// True for non-client window caption buttons (tracked via `WM_NCMOUSEMOVE`/`WM_NCMOUSELEAVE`).
    pub fn is_nonclient(self) -> bool {
        matches!(
            self,
            HoverTarget::Tab(
                crate::tabs::Hit::Minimize
                    | crate::tabs::Hit::Maximize
                    | crate::tabs::Hit::CloseWindow
            )
        )
    }
}

/// Fixed-size, zero-allocation hover transition state machine for Explorer targets.
pub type HoverEngine = reforge_kit::hover::HoverEngine<HoverTarget>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_out_cubic_endpoints_and_monotonic() {
        assert_eq!(ease_out_cubic(-0.5), 0.0);
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert!((ease_out_cubic(0.5) - 0.875).abs() < 1e-6);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_cubic(2.0), 1.0);

        let mut prev = 0.0;
        for step in 1..=20 {
            let v = ease_out_cubic(step as f32 / 20.0);
            assert!(v >= prev, "ease_out_cubic must be monotonic");
            prev = v;
        }
    }

    #[test]
    fn blend_rgb_exact_endpoints_and_midpoint() {
        assert_eq!(blend_rgb(0x191919, 0x2b2b2b, 0.0), 0x191919);
        assert_eq!(blend_rgb(0x191919, 0x2b2b2b, -1.0), 0x191919);
        assert_eq!(blend_rgb(0x191919, 0x2b2b2b, 1.0), 0x2b2b2b);
        assert_eq!(blend_rgb(0x191919, 0x2b2b2b, 2.0), 0x2b2b2b);
        assert_eq!(blend_rgb(0x0a0a0a, 0xc42b1c, 0.0), 0x0a0a0a);
        assert_eq!(blend_rgb(0x0a0a0a, 0xc42b1c, 1.0), 0xc42b1c);
        assert_eq!(blend_rgb(0x191919, 0x2b2b2b, 0.5), 0x222222);
    }

    #[test]
    fn zero_change_deduplication() {
        let mut engine = HoverEngine::new();
        let rect = (291, 166, 889, 194);
        let first = engine.set_target(Some((HoverTarget::ListItem(2), rect)));
        assert!(first.changed);
        assert!(first.needs_timer);

        for _ in 0..50 {
            let dup = engine.set_target(Some((HoverTarget::ListItem(2), rect)));
            assert!(!dup.changed);
            assert_eq!(dup.dirty, None);
        }

        let done = engine.tick(FADE_IN_MS);
        assert!(!done.keep_running);
        assert_eq!(engine.alpha_for(HoverTarget::ListItem(2)), 1.0);
        let dup_idle = engine.set_target(Some((HoverTarget::ListItem(2), rect)));
        assert!(!dup_idle.changed);
        assert!(!dup_idle.needs_timer);
    }

    #[test]
    fn fade_in_and_fade_out_settle_to_idle() {
        let mut engine = HoverEngine::new();
        let rect = (10, 142, 273, 174);
        let target = HoverTarget::NavRow(0);
        assert!(!engine.is_active());
        assert!(!engine.needs_timer());

        let set = engine.set_target(Some((target, rect)));
        assert!(set.changed);
        assert!(set.needs_timer);
        assert_eq!(engine.alpha_for(target), 0.0);

        let mid = engine.tick(FADE_IN_MS * 0.5);
        assert_eq!(mid.dirty, Some(rect));
        assert!(mid.keep_running);
        assert!((engine.alpha_for(target) - 0.875).abs() < 1e-4);

        let fin = engine.tick(FADE_IN_MS * 0.5);
        assert_eq!(fin.dirty, Some(rect));
        assert!(!fin.keep_running);
        assert!(!engine.needs_timer());
        assert_eq!(engine.alpha_for(target), 1.0);

        let leave = engine.set_target(None);
        assert!(leave.changed);
        assert!(leave.needs_timer);

        let mid_out = engine.tick(FADE_OUT_MS * 0.5);
        assert_eq!(mid_out.dirty, Some(rect));
        assert!(mid_out.keep_running);
        assert!((engine.alpha_for(target) - 0.125).abs() < 1e-4);

        let done_out = engine.tick(FADE_OUT_MS * 0.5);
        assert_eq!(done_out.dirty, Some(rect));
        assert!(!done_out.keep_running);
        assert!(!engine.needs_timer());
        assert!(!engine.is_active());
        assert_eq!(engine.active_slot_count(), 0);
        assert_eq!(engine.alpha_for(target), 0.0);
    }

    #[test]
    fn mid_fade_reversal_is_continuous() {
        let mut engine = HoverEngine::new();
        let rect = (16, 95, 95, 129);
        let btn = HoverTarget::CmdButton(CmdButton::New);

        engine.set_target(Some((btn, rect)));
        engine.tick(20.0);
        let a1 = engine.alpha_for(btn);
        assert!(a1 > 0.0 && a1 < 1.0);

        engine.set_target(None);
        assert!((engine.alpha_for(btn) - a1).abs() < 1e-6);

        engine.tick(30.0);
        let a2 = engine.alpha_for(btn);
        assert!(a2 < a1 && a2 > 0.0);

        engine.set_target(Some((btn, rect)));
        assert!((engine.alpha_for(btn) - a2).abs() < 1e-6);

        engine.tick(FADE_IN_MS);
        assert_eq!(engine.alpha_for(btn), 1.0);
        assert!(!engine.needs_timer());
    }

    #[test]
    fn fixed_slot_eviction_preserves_current_and_reports_dirty() {
        let mut engine = HoverEngine::new();
        let mut saw_eviction_dirty = false;
        for i in 0..20usize {
            let rect = (291, 166 + i as i32 * 28, 889, 194 + i as i32 * 28);
            let res = engine.set_target(Some((HoverTarget::ListItem(i), rect)));
            assert!(res.changed);
            if i >= MAX_SLOTS && res.dirty.is_some() {
                saw_eviction_dirty = true;
            }
            engine.tick(2.0);
            assert!(engine.active_slot_count() <= MAX_SLOTS);
        }
        assert!(saw_eviction_dirty);
        assert_eq!(engine.current(), Some(HoverTarget::ListItem(19)));
        assert!(engine.alpha_for(HoverTarget::ListItem(19)) > 0.0);

        engine.set_target(None);
        for _ in 0..20 {
            let t = engine.tick(16.0);
            if !t.keep_running {
                break;
            }
        }
        assert!(!engine.is_active());
        assert!(!engine.needs_timer());
    }

    #[test]
    fn dirty_rect_union_and_intersection() {
        assert_eq!(union_rect(None, (10, 10, 10, 20)), None);
        let a = union_rect(None, (10, 20, 50, 40));
        let b = union_rect(a, (30, 10, 80, 30));
        assert_eq!(b, Some((10, 10, 80, 40)));

        assert!(rects_intersect((0, 0, 10, 10), (9, 9, 20, 20)));
        assert!(!rects_intersect((0, 0, 10, 10), (10, 0, 20, 10)));
        assert!(!rects_intersect((0, 0, 10, 10), (0, 10, 10, 20)));

        assert_eq!(
            intersect_rect((10, 10, 50, 50), (30, 0, 40, 25)),
            Some((30, 10, 40, 25))
        );
        assert_eq!(intersect_rect((0, 0, 10, 10), (20, 20, 30, 30)), None);
    }

    #[test]
    fn leave_if_separates_client_and_nonclient() {
        let mut engine = HoverEngine::new();
        let close_rect = (1864, 1, 1910, 31);
        engine.set_target(Some((
            HoverTarget::Tab(crate::tabs::Hit::CloseWindow),
            close_rect,
        )));
        engine.tick(FADE_IN_MS);

        let client_leave = engine.leave_if(|t| !t.is_nonclient());
        assert!(!client_leave.changed);
        assert_eq!(
            engine.alpha_for(HoverTarget::Tab(crate::tabs::Hit::CloseWindow)),
            1.0
        );

        let nc_leave = engine.leave_if(HoverTarget::is_nonclient);
        assert!(nc_leave.changed);
        assert!(nc_leave.needs_timer);
    }

    #[test]
    fn clear_returns_dirty_union_and_resets() {
        let mut engine = HoverEngine::new();
        engine.set_target(Some((HoverTarget::AddressField, (209, 48, 1398, 80))));
        engine.tick(30.0);
        engine.set_target(Some((HoverTarget::SearchField, (1406, 48, 1898, 80))));
        engine.tick(30.0);

        let dirty = engine.clear();
        assert_eq!(dirty, Some((209, 48, 1898, 80)));
        assert!(!engine.is_active());
        assert!(!engine.needs_timer());
        assert_eq!(engine.current(), None);
    }

    #[test]
    fn no_em_dash_in_sources() {
        for src in [include_str!("hover.rs"), include_str!("hover_test.rs")] {
            assert!(!src.contains('\u{2014}'), "em-dash found in hover sources");
        }
    }
}
