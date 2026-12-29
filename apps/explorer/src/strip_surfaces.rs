//! Measured equivalent premultiplied materials for the reference build's modern strips.
//! These constants fit all coverage pairs; they do not establish WinUI's internal brush tree.
//! Same field material for every breadcrumb and the search placeholder. No text-specific table.
use reforge_ui::TextSurface;

pub const FIELD: TextSurface = TextSurface {
    premultiplied: 0x272727,
    alpha: 213,
    backdrop: 0x1f1f1f,
};
pub const ACTIVE_TAB: TextSurface = TextSurface {
    premultiplied: 0x1a1a1a,
    alpha: 211,
    backdrop: 0x1f1f1f,
};
/// The navigation row is the same material as the selected tab that runs into it: background 31.
pub const NAV_ROW: TextSurface = ACTIVE_TAB;
