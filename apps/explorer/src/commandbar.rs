//! Explorer command bar: painting, hit-testing, and popup menus for Sort and View.
//!
//! Coordinates and sprites are measured from `references/explorer/dark-de-1919x1079.png`
//! (Windows 11 build 26300, dark, German, 100 percent scale).

use reforge_ui::{Canvas, theme};

use crate::{
    cmdbar_layout, cmdbar_sprites as sprites,
    flyout_menu::{self, MenuEntry, MenuSpec},
    frame::Rect,
    settings::ViewMode,
    uitext::UiText,
    view::Column,
};
use windows::Win32::Foundation::{HWND, POINT};

/// Top border line above the command bar (between navigation row and command bar).
pub const TOP_LINE_Y: i32 = 88;
/// Top y of the command bar strip.
pub const BAR_TOP: i32 = 89;
/// Bottom y of the command bar strip (exclusive; y = 135 is the bottom border line).
pub const BAR_BOTTOM: i32 = 135;
pub const BAR_H: i32 = BAR_BOTTOM - BAR_TOP;
pub const BOTTOM_LINE_Y: i32 = 135;
/// Vertical gap below the command bar for dropdown menus (stock starts at y = 141 vs y = 135).
pub const MENU_GAP_Y: i32 = 6;

const BG: u32 = theme::LIST_BG;
const LINE: u32 = theme::HEADER_LINE;
const SEP_TIP: u32 = 0x272727;
const SEP_BODY: u32 = 0x2c2c2c;
const SEP_TOP: i32 = 97;
const SEP_XS: [i32; 3] = [102, 395, 631];
/// The separator after the Gallery's own buttons.
const GALLERY_SEP_X: i32 = 938;
/// The separator after "Filter" on `Start`.
const HOME_SEP_X: i32 = 723;
/// The separator after "Suche schließen" in search results.
const SEARCH_SEP_X: i32 = 924;
/// The separator after "Alle extrahieren" inside a ZIP archive.
const ARCHIVE_SEP_X: i32 = 777;

const BTN_TOP: i32 = 95;
const BTN_BOTTOM: i32 = 129;

// UNMEASURED GUESS: hover fill color (not present in reference screenshot).
const HOVER_FILL: u32 = crate::hover::CMD_BUTTON_HOVER;

const LABEL_COLOR: u32 = theme::TEXT_PRIMARY;
const LABEL_DISABLED: u32 = 0x6d6d6d;
const LABEL_Y: i32 = 105;

pub use crate::hover::CmdButton;

#[derive(Clone, Copy, Debug)]
pub struct CommandBarState {
    pub shell_capabilities: Option<u32>,
    pub is_this_pc: bool,
    /// The `Start` page: no sorting, a `Filter` button and the details pane on the right.
    pub is_home: bool,
    /// The Recycle Bin: "Papierkorb leeren", the restore button and the details pane.
    pub is_bin: bool,
    pub bin_has_items: bool,
    /// The Gallery: "Sammlung" and "Telefonfotos hinzufügen".
    pub is_gallery: bool,
    pub is_search: bool,
    /// The list shows search results: the bar gets "Suchoptionen" and "Suche schließen".
    pub searching: bool,
    /// The list is the inside of a ZIP archive: the bar gets "Alle extrahieren".
    pub in_archive: bool,
    /// One `.zip` file is selected in a normal folder: "Alle extrahieren" follows the view button
    /// when there is room (measured on stock, 2026-12-25).
    pub zip_selected: bool,
    pub selection_count: usize,
    /// Every selected item is a file on a file system (stock enables "Freigabe" for those and
    /// keeps it dimmed for folders, measured 2026-12-20).
    pub files_only: bool,
    /// Exactly one picture is selected: "Als Hintergrund festlegen".
    pub wallpaper: bool,
    /// Only pictures Windows can rotate are selected: "Nach links drehen".
    pub rotatable: bool,
    pub has_clipboard_files: bool,
    pub sort: (Column, bool),
    pub view_mode: ViewMode,
    #[allow(dead_code)]
    pub hovered: Option<CmdButton>,
    #[allow(dead_code)]
    pub active_menu: Option<CmdButton>,
    pub preview_open: bool,
    /// The preview pane was the last one used in this window. Stock's button at the right names
    /// the pane last used, "Details" when there was none (measured 2026-12-23).
    pub preview_used: bool,
}

impl Default for CommandBarState {
    fn default() -> Self {
        CommandBarState {
            shell_capabilities: None,
            is_this_pc: false,
            is_home: false,
            is_bin: false,
            bin_has_items: false,
            is_gallery: false,
            is_search: false,
            searching: false,
            in_archive: false,
            zip_selected: false,
            selection_count: 0,
            files_only: false,
            wallpaper: false,
            rotatable: false,
            has_clipboard_files: false,
            sort: (Column::Name, true),
            view_mode: ViewMode::Details,
            hovered: None,
            active_menu: None,
            preview_open: false,
            preview_used: true,
        }
    }
}

impl CommandBarState {
    pub fn is_enabled(&self, btn: CmdButton) -> bool {
        if let Some(caps) = self.shell_capabilities {
            match btn {
                CmdButton::Copy => return caps & 1 != 0,
                CmdButton::Cut => return caps & 2 != 0,
                CmdButton::Delete => return caps & 0x20 != 0,
                CmdButton::Rename => return caps & 0x10 != 0 && self.selection_count > 0,
                _ => {}
            }
        }
        if (self.is_home || self.is_gallery)
            && matches!(btn, CmdButton::New | CmdButton::Sort | CmdButton::Paste)
        {
            return false;
        }
        if self.is_bin && matches!(btn, CmdButton::New | CmdButton::Paste | CmdButton::Share) {
            return false;
        }
        match btn {
            CmdButton::New => !self.is_this_pc && !self.is_search,
            CmdButton::Sort => true,
            CmdButton::Cut | CmdButton::Copy | CmdButton::Delete => {
                !self.is_this_pc && self.selection_count > 0
            }
            CmdButton::Paste => !self.is_this_pc && !self.is_search && self.has_clipboard_files,
            CmdButton::Rename => !self.is_this_pc && self.selection_count > 0,
            CmdButton::Share => self.files_only && !self.is_this_pc,
            CmdButton::View
            | CmdButton::More
            | CmdButton::Preview
            | CmdButton::SearchOptions
            | CmdButton::CloseSearch
            | CmdButton::ExtractAll
            | CmdButton::Wallpaper
            | CmdButton::RotateLeft
            | CmdButton::Filter => true,
            CmdButton::EmptyBin | CmdButton::RestoreBin => self.bin_has_items,
            CmdButton::Collection | CmdButton::PhonePhotos => true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SpriteMode {
    Exact,
    Dimmed,
    FaintChevron,
    Brightened,
}

pub struct CommandBar {
    text: UiText,
    /// Stock's `Filter` funnel is larger than the other command bar glyphs.
    filter_glyph: crate::nav_glyphs::Glyphs,
}

/// "Alle Elemente wiederherstellen" or the longer "Ausgewählte ..." label.
fn restore_width(state: &CommandBarState) -> i32 {
    if state.selection_count > 0 { 262 } else { 208 }
}

/// Where "..." sits when `n` buttons of the middle group are shown.
fn more_x_for(state: &CommandBarState, n: usize) -> i32 {
    match n {
        0 => 402,
        1 => 517,
        2 => 638,
        3 if state.is_home => 730,
        3 if state.is_bin => 786,
        3 if state.is_gallery => 758,
        4 if state.is_gallery => 947,
        _ if state.is_bin => 810 + restore_width(state),
        3 if state.in_archive => 784,
        3 => 781,
        _ => 931,
    }
}

/// Which buttons the command bar shows at a width. Stock keeps "..." behind the last command
/// that is shown and drops the commands from the right, one at a time, while the window gets
/// narrower (`cmdbar_layout`): in an ordinary folder first Anzeigen, Sortieren, then delete,
/// share, rename, and so on (in search results, archives, `Start`, the Gallery and the Recycle
/// Bin their own buttons go before the icons).
#[derive(Clone, Copy, Debug)]
pub struct BarLayout {
    /// Buttons of the middle group when it is all there: 2 in a folder, 3 or 4 on special pages.
    pub group_len: usize,
    pub restore_w: i32,
    /// "Neu" (and the separator behind it) are shown.
    pub neu: bool,
    pub sep_neu: bool,
    /// How many of cut, copy, paste, rename, share, delete are shown.
    pub icons: usize,
    /// Buttons of the middle group shown.
    pub shown: usize,
    pub sep_icons: bool,
    pub sep_view: bool,
    /// Where "..." sits in an ordinary folder, or behind the icons when the group is gone.
    pub std_more_x: Option<i32>,
    /// "Als Hintergrund festlegen", "Nach links drehen" and "Alle extrahieren" are in the bar.
    pub wallpaper: bool,
    pub rotate: bool,
    pub extract: bool,
}

impl BarLayout {
    pub fn compute(state: &CommandBarState, right: i32) -> BarLayout {
        let group_len = if state.searching || state.is_bin || state.is_gallery {
            4
        } else if state.in_archive || state.is_home {
            3
        } else {
            2
        };
        let stages = cmdbar_layout::standard_stages();
        let (neu, sep_neu, icons, shown, mut sep_icons, mut sep_view, std_more_x) =
            if group_len == 2 {
                let s = cmdbar_layout::pick(&stages, right).unwrap_or(stages[0]);
                (
                    s.neu,
                    s.sep_neu,
                    s.icons,
                    s.mid,
                    s.sep_icons,
                    s.sep_mid,
                    Some(s.more_x),
                )
            } else if let Some(n) = (0..=group_len)
                .rev()
                .find(|&n| cmdbar_layout::fits(more_x_for(state, n), right))
            {
                (true, true, 6, n, true, n >= 2, None)
            } else {
                let s = cmdbar_layout::pick(&stages, right).unwrap_or(stages[0]);
                (
                    s.neu,
                    s.sep_neu,
                    s.icons,
                    0,
                    s.sep_icons,
                    false,
                    Some(s.more_x),
                )
            };
        // `Start` and the Gallery have no line between "Anzeigen" and their own buttons.
        if state.is_home || state.is_gallery {
            sep_view = false;
        }
        sep_icons &= icons == 6;
        // Picture commands take the slot after "Anzeigen" (measured on stock with PNG, JPG, BMP
        // and GIF): each one is shown while the "..." behind it still fits.
        let contextual = !state.searching
            && !state.in_archive
            && !state.is_home
            && !state.is_bin
            && (!state.is_gallery || state.wallpaper || state.rotatable)
            && shown >= if state.is_gallery { 3 } else { group_len };
        let first_x = if state.is_gallery { 761 } else { 638 };
        let wallpaper = contextual
            && state.wallpaper
            && cmdbar_layout::fits(first_x + 182 + if state.rotatable { 13 } else { 18 }, right);
        let rotate_x = if wallpaper {
            first_x + 182 + 14
        } else {
            first_x
        };
        let rotate = contextual
            && state.rotatable
            && (!state.wallpaper || wallpaper)
            && cmdbar_layout::fits(rotate_x + 140 + 13, right);
        // One selected .zip file: "Alle extrahieren" follows the view button, "..." 9 px behind.
        let extract = state.zip_selected
            && !state.searching
            && !state.is_home
            && !state.is_bin
            && shown >= 2
            && cmdbar_layout::fits(640 + 130 + 9, right);
        BarLayout {
            group_len,
            restore_w: restore_width(state),
            neu,
            sep_neu,
            icons,
            shown,
            sep_icons,
            sep_view,
            std_more_x,
            wallpaper,
            rotate,
            extract,
        }
    }

    /// The commands that went into "..." instead of the bar, in the menu's order.
    pub fn dropped(&self, state: &CommandBarState) -> Vec<CmdButton> {
        let mut out: Vec<CmdButton> = [
            CmdButton::Cut,
            CmdButton::Copy,
            CmdButton::Paste,
            CmdButton::Rename,
            CmdButton::Share,
            CmdButton::Delete,
        ]
        .into_iter()
        .skip(self.icons)
        .collect();
        if state.is_home || state.is_gallery || state.is_bin || state.searching || state.in_archive
        {
            return out;
        }
        if self.shown < 1 {
            out.push(CmdButton::Sort);
        }
        if self.shown < 2 {
            out.push(CmdButton::View);
        }
        out
    }
}

impl CommandBar {
    pub fn new() -> CommandBar {
        CommandBar {
            text: UiText::new(12, 400),
            filter_glyph: crate::nav_glyphs::Glyphs::new(16),
        }
    }

    /// Paint the command bar strip from `left` (8) to `right` and return the button hit rects.
    pub fn paint(
        &self,
        canvas: &mut Canvas,
        left: i32,
        right: i32,
        state: CommandBarState,
        hover: &crate::hover::HoverEngine,
    ) -> Vec<(Rect, CmdButton)> {
        let w = (right - left).max(0);
        canvas.fill_rect(left, TOP_LINE_Y, w, 1, LINE);
        canvas.fill_rect(left, BAR_TOP, w, BAR_H, BG);
        canvas.fill_rect(left, BOTTOM_LINE_Y, w, 1, LINE);

        let BarLayout {
            group_len,
            restore_w,
            neu,
            sep_neu,
            icons,
            shown,
            sep_icons,
            sep_view,
            std_more_x,
            wallpaper: show_wallpaper,
            rotate: show_rotate,
            extract: show_extract,
        } = BarLayout::compute(&state, right);
        let more_x_for = |n: usize| more_x_for(&state, n);
        let group_sep = if state.is_gallery {
            GALLERY_SEP_X
        } else if state.is_bin {
            803 + restore_w
        } else if group_len == 4 {
            SEARCH_SEP_X
        } else if state.is_home {
            HOME_SEP_X
        } else {
            ARCHIVE_SEP_X
        };
        for (sx, on) in [
            (SEP_XS[0], sep_neu),
            (SEP_XS[1], sep_icons),
            (SEP_XS[2], sep_view),
            (group_sep, group_len >= 3 && shown == group_len),
        ] {
            if on && sx < right - 4 {
                canvas.fill_rect(sx, SEP_TOP, 1, 1, SEP_TIP);
                canvas.fill_rect(sx, SEP_TOP + 1, 1, 30, SEP_BODY);
                canvas.fill_rect(sx, SEP_TOP + 31, 1, 1, SEP_TIP);
            }
        }

        let raw_pane_mode = RIGHT_PANE_MODE.with(std::cell::Cell::get);
        let pane_mode =
            if raw_pane_mode == crate::details_pane::RightPaneMode::None && state.preview_open {
                crate::details_pane::RightPaneMode::Preview
            } else {
                raw_pane_mode
            };

        let mut hits = Vec::with_capacity(11);

        let button_bg = |btn: CmdButton| -> u32 {
            if !state.is_enabled(btn) {
                return BG;
            }
            let ha = hover.alpha_for(crate::hover::HoverTarget::CmdButton(btn));
            if ha > 0.0 {
                crate::hover::blend_rgb(BG, HOVER_FILL, ha)
            } else {
                BG
            }
        };

        let paint_bg = |canvas: &mut Canvas, r: Rect, btn: CmdButton| -> u32 {
            let bg = button_bg(btn);
            if bg != BG {
                rounded_btn_fill(canvas, r, bg);
            }
            bg
        };

        // TODO: read localized command bar and menu strings from Windows shell/MUI resources.
        // "Neu"
        let r_new = (16, BTN_TOP, 95, BTN_BOTTOM);
        if neu && r_new.2 <= right - 4 {
            let en = state.is_enabled(CmdButton::New);
            let bg = paint_bg(canvas, r_new, CmdButton::New);
            let mode = if en {
                SpriteMode::Exact
            } else {
                SpriteMode::Dimmed
            };
            draw_sprite(canvas, 26, 105, &sprites::ICON_NEW, mode, bg);
            draw_label(
                &self.text,
                canvas,
                50,
                LABEL_Y,
                "Neu",
                if en { LABEL_COLOR } else { LABEL_DISABLED },
            );
            draw_chevron(canvas, 79, 111, en, bg);
            hits.push((r_new, CmdButton::New));
        }

        // Icon-only file action buttons (48 px center-to-center spacing).
        let icon_buttons: [(CmdButton, Rect, i32, i32); 6] = [
            (CmdButton::Cut, (109, BTN_TOP, 149, BTN_BOTTOM), 122, 105),
            (CmdButton::Copy, (157, BTN_TOP, 197, BTN_BOTTOM), 170, 106),
            (CmdButton::Paste, (205, BTN_TOP, 245, BTN_BOTTOM), 218, 105),
            (CmdButton::Rename, (253, BTN_TOP, 293, BTN_BOTTOM), 265, 105),
            (CmdButton::Share, (301, BTN_TOP, 341, BTN_BOTTOM), 314, 106),
            (CmdButton::Delete, (349, BTN_TOP, 389, BTN_BOTTOM), 361, 105),
        ];
        for (n, (btn, rect, ix, iy)) in icon_buttons.into_iter().enumerate() {
            if n >= icons || rect.2 > right - 4 {
                continue;
            }
            let en = state.is_enabled(btn);
            let bg = paint_bg(canvas, rect, btn);
            match btn {
                CmdButton::Cut => {
                    let mode = if en {
                        SpriteMode::Exact
                    } else {
                        SpriteMode::Dimmed
                    };
                    draw_sprite(canvas, ix, iy, &sprites::ICON_CUT, mode, bg);
                }
                CmdButton::Copy => {
                    let mode = if en {
                        SpriteMode::Exact
                    } else {
                        SpriteMode::Dimmed
                    };
                    draw_sprite(canvas, ix, iy, &sprites::ICON_COPY, mode, bg);
                }
                CmdButton::Paste => {
                    let mode = if en {
                        SpriteMode::Brightened
                    } else {
                        SpriteMode::Exact
                    };
                    draw_sprite(canvas, ix, iy, &sprites::ICON_PASTE_DISABLED, mode, bg);
                }
                CmdButton::Rename => {
                    let mode = if en {
                        SpriteMode::Exact
                    } else {
                        SpriteMode::Dimmed
                    };
                    draw_sprite(canvas, ix, iy, &sprites::ICON_RENAME, mode, bg);
                }
                CmdButton::Share => {
                    let mode = if en {
                        SpriteMode::Brightened
                    } else {
                        SpriteMode::Exact
                    };
                    draw_sprite(canvas, ix, iy, &sprites::ICON_SHARE_DISABLED, mode, bg);
                }
                CmdButton::Delete => {
                    let mode = if en {
                        SpriteMode::Exact
                    } else {
                        SpriteMode::Dimmed
                    };
                    draw_sprite(canvas, ix, iy, &sprites::ICON_DELETE, mode, bg);
                }
                _ => {}
            }
            hits.push((rect, btn));
        }

        // "Sortieren"
        let r_sort = (402, BTN_TOP, 508, BTN_BOTTOM);
        if shown >= 1 && r_sort.2 <= right - 4 {
            let en = state.is_enabled(CmdButton::Sort);
            let bg = paint_bg(canvas, r_sort, CmdButton::Sort);
            let mode = if en {
                SpriteMode::Exact
            } else {
                SpriteMode::Dimmed
            };
            draw_sprite(canvas, 412, 107, &sprites::ICON_SORT, mode, bg);
            draw_label(
                &self.text,
                canvas,
                436,
                LABEL_Y,
                "Sortieren",
                if en { LABEL_COLOR } else { LABEL_DISABLED },
            );
            draw_chevron(canvas, 492, 111, en, bg);
            hits.push((r_sort, CmdButton::Sort));
        }

        // "Anzeigen"
        let r_view = (517, BTN_TOP, 624, BTN_BOTTOM);
        if shown >= 2 && r_view.2 <= right - 4 {
            let bg = paint_bg(canvas, r_view, CmdButton::View);
            // `Start` and the Gallery have their own view icon.
            if state.is_home || state.is_gallery {
                draw_sprite(
                    canvas,
                    527,
                    107,
                    &sprites::ICON_PAGE_VIEW,
                    SpriteMode::Exact,
                    bg,
                );
            }
            // The icon of the current view mode, baked from stock captures of each mode.
            match state.view_mode {
                _ if state.is_home || state.is_gallery => {}
                ViewMode::Details => {
                    draw_sprite(canvas, 527, 108, &sprites::ICON_VIEW, SpriteMode::Exact, bg);
                }
                ViewMode::ExtraLargeIcons => {
                    draw_sprite(
                        canvas,
                        527,
                        106,
                        &sprites::ICON_VIEW_XL,
                        SpriteMode::Exact,
                        bg,
                    );
                }
                ViewMode::LargeIcons => {
                    draw_sprite(
                        canvas,
                        527,
                        106,
                        &sprites::ICON_VIEW_LARGE,
                        SpriteMode::Exact,
                        bg,
                    );
                }
                ViewMode::MediumIcons => {
                    draw_sprite(
                        canvas,
                        527,
                        106,
                        &sprites::ICON_VIEW_MEDIUM,
                        SpriteMode::Exact,
                        bg,
                    );
                }
                ViewMode::SmallIcons => {
                    draw_sprite(
                        canvas,
                        527,
                        106,
                        &sprites::ICON_VIEW_SMALL,
                        SpriteMode::Exact,
                        bg,
                    );
                }
                ViewMode::List => {
                    draw_sprite(
                        canvas,
                        527,
                        106,
                        &sprites::ICON_VIEW_LIST,
                        SpriteMode::Exact,
                        bg,
                    );
                }
                ViewMode::Tiles => {
                    draw_sprite(
                        canvas,
                        527,
                        106,
                        &sprites::ICON_VIEW_TILES,
                        SpriteMode::Exact,
                        bg,
                    );
                }
                ViewMode::Content => {
                    draw_sprite(
                        canvas,
                        527,
                        106,
                        &sprites::ICON_VIEW_CONTENT,
                        SpriteMode::Exact,
                        bg,
                    );
                }
            }
            draw_label(&self.text, canvas, 551, LABEL_Y, "Anzeigen", LABEL_COLOR);
            draw_chevron(canvas, 608, 111, true, bg);
            hits.push((r_view, CmdButton::View));
        }

        // Search results: "Suchoptionen" and "Suche schließen" follow the view button, then a
        // separator (positions measured on a stock search window).
        if state.searching && shown >= 3 {
            let r_options = (640, BTN_TOP, 772, BTN_BOTTOM);
            if r_options.2 <= right - 4 {
                let bg = paint_bg(canvas, r_options, CmdButton::SearchOptions);
                draw_sprite(
                    canvas,
                    650,
                    106,
                    &sprites::ICON_SEARCH_OPTIONS,
                    SpriteMode::Exact,
                    bg,
                );
                draw_label(
                    &self.text,
                    canvas,
                    674,
                    LABEL_Y,
                    "Suchoptionen",
                    LABEL_COLOR,
                );
                draw_chevron(canvas, 756, 111, true, bg);
                hits.push((r_options, CmdButton::SearchOptions));
            }
            let r_close = (786, BTN_TOP, 917, BTN_BOTTOM);
            if shown >= 4 && r_close.2 <= right - 4 {
                let bg = paint_bg(canvas, r_close, CmdButton::CloseSearch);
                draw_sprite(
                    canvas,
                    796,
                    106,
                    &sprites::ICON_CLOSE_SEARCH,
                    SpriteMode::Exact,
                    bg,
                );
                draw_label(
                    &self.text,
                    canvas,
                    819,
                    LABEL_Y,
                    "Suche schließen",
                    LABEL_COLOR,
                );
                hits.push((r_close, CmdButton::CloseSearch));
            }
        }

        // Inside a ZIP archive "Alle extrahieren" takes the same slot (measured on stock).
        if state.in_archive && !state.searching && shown >= 3 {
            let r_extract = (640, BTN_TOP, 770, BTN_BOTTOM);
            if r_extract.2 <= right - 4 {
                let bg = paint_bg(canvas, r_extract, CmdButton::ExtractAll);
                draw_sprite(
                    canvas,
                    650,
                    106,
                    &sprites::ICON_EXTRACT_ALL,
                    SpriteMode::Exact,
                    bg,
                );
                draw_label(
                    &self.text,
                    canvas,
                    674,
                    LABEL_Y,
                    "Alle extrahieren",
                    LABEL_COLOR,
                );
                hits.push((r_extract, CmdButton::ExtractAll));
            }
        }

        // `Start`: "Filter" takes the third slot (measured on stock).
        if state.is_home && !state.searching && shown >= 3 {
            let r_filter = (631, BTN_TOP, 719, BTN_BOTTOM);
            if r_filter.2 <= right - 4 {
                let bg = paint_bg(canvas, r_filter, CmdButton::Filter);
                draw_sprite(
                    canvas,
                    643,
                    106,
                    &sprites::ICON_FILTER,
                    SpriteMode::Exact,
                    bg,
                );
                draw_label(&self.text, canvas, 667, LABEL_Y, "Filter", LABEL_COLOR);
                draw_chevron(canvas, 700, 111, true, bg);
                hits.push((r_filter, CmdButton::Filter));
            }
        }

        // The Gallery: "Sammlung", then the phone button or the picture commands.
        if state.is_gallery && shown >= 3 {
            let r = (631, BTN_TOP, 750, BTN_BOTTOM);
            if r.2 <= right - 4 {
                let bg = paint_bg(canvas, r, CmdButton::Collection);
                draw_collection_icon(canvas, 643, 107);
                draw_label(&self.text, canvas, 667, LABEL_Y, "Sammlung", LABEL_COLOR);
                draw_chevron(canvas, 731, 111, true, bg);
                hits.push((r, CmdButton::Collection));
            }
            let r = (754, BTN_TOP, 934, BTN_BOTTOM);
            if !state.wallpaper && !state.rotatable && shown >= 4 && r.2 <= right - 4 {
                let _bg = paint_bg(canvas, r, CmdButton::PhonePhotos);
                draw_phone_add_icon(canvas, 769, 105);
                draw_label(
                    &self.text,
                    canvas,
                    790,
                    LABEL_Y,
                    "Telefonfotos hinzufügen",
                    LABEL_COLOR,
                );
                hits.push((r, CmdButton::PhonePhotos));
            }
        }

        // The Recycle Bin's two commands (positions measured on stock).
        if state.is_bin {
            let restore_label = if state.selection_count > 0 {
                "Ausgewählte Elemente wiederherstellen"
            } else {
                "Alle Elemente wiederherstellen"
            };
            let buttons = [
                (
                    3,
                    (640, BTN_TOP, 778, BTN_BOTTOM),
                    CmdButton::EmptyBin,
                    "\u{E74D}",
                    "Papierkorb leeren",
                ),
                (
                    4,
                    (792, BTN_TOP, 792 + restore_w, BTN_BOTTOM),
                    CmdButton::RestoreBin,
                    "\u{E777}",
                    restore_label,
                ),
            ];
            for (rank, r, btn, glyph, label) in buttons {
                if shown < rank || r.2 > right - 4 {
                    continue;
                }
                let bg = paint_bg(canvas, r, btn);
                let color = if state.is_enabled(btn) {
                    LABEL_COLOR
                } else {
                    LABEL_DISABLED
                };
                let surface = reforge_ui::TextSurface {
                    premultiplied: bg,
                    alpha: 255,
                    backdrop: bg,
                };
                if btn == CmdButton::RestoreBin {
                    draw_restore_icon(canvas, r.0 + 10, 105, color);
                } else {
                    self.filter_glyph
                        .draw(canvas, (r.0 + 10, 105), glyph, color, 255, surface);
                }
                draw_label(&self.text, canvas, r.0 + 34, LABEL_Y, label, color);
                hits.push((r, btn));
            }
        }

        // Picture commands take the slot after "Anzeigen" (measured on stock with PNG, JPG, BMP and
        // GIF, 2026-12-20): "Als Hintergrund festlegen" for one picture, "Nach links drehen" for
        // pictures Windows can rotate. A GIF gets a separator after its only button; "..." sits
        // 13 px after the rotate button or 18 px after the wallpaper button.
        let mut contextual_right = None;
        let mut zip_more = false;
        if !state.searching
            && !state.in_archive
            && !state.is_home
            && !state.is_bin
            && (!state.is_gallery || state.wallpaper || state.rotatable)
            && shown >= if state.is_gallery { 3 } else { group_len }
        {
            let mut x = if state.is_gallery { 761 } else { 638 };
            if state.wallpaper {
                let r = (x, BTN_TOP, x + 182, BTN_BOTTOM);
                // The room test is on the "..." behind the button: 13 px after it when the
                // rotate button may follow, 18 px otherwise.
                if show_wallpaper {
                    let bg = paint_bg(canvas, r, CmdButton::Wallpaper);
                    draw_sprite(
                        canvas,
                        r.0 + 12,
                        105,
                        &sprites::ICON_WALLPAPER,
                        SpriteMode::Exact,
                        bg,
                    );
                    draw_label(
                        &self.text,
                        canvas,
                        r.0 + 36,
                        LABEL_Y,
                        "Als Hintergrund festlegen",
                        LABEL_COLOR,
                    );
                    hits.push((r, CmdButton::Wallpaper));
                    contextual_right = Some(r.2);
                    x = r.2 + 14;
                }
            }
            if show_rotate {
                let r = (x, BTN_TOP, x + 140, BTN_BOTTOM);
                {
                    let bg = paint_bg(canvas, r, CmdButton::RotateLeft);
                    draw_sprite(
                        canvas,
                        r.0 + 12,
                        106,
                        &sprites::ICON_ROTATE_LEFT,
                        SpriteMode::Exact,
                        bg,
                    );
                    draw_label(
                        &self.text,
                        canvas,
                        r.0 + 35,
                        LABEL_Y,
                        "Nach links drehen",
                        LABEL_COLOR,
                    );
                    hits.push((r, CmdButton::RotateLeft));
                    contextual_right = Some(r.2);
                }
            }
            if state.wallpaper
                && !state.rotatable
                && let Some(end) = contextual_right
            {
                let sx = end + 11;
                canvas.fill_rect(sx, SEP_TOP, 1, 1, SEP_TIP);
                canvas.fill_rect(sx, SEP_TOP + 1, 1, 30, SEP_BODY);
                canvas.fill_rect(sx, SEP_TOP + 31, 1, 1, SEP_TIP);
            }
        }
        // One selected .zip file: "Alle extrahieren" follows the view button, "..." 9 px behind it.
        if show_extract {
            let r_extract = (640, BTN_TOP, 770, BTN_BOTTOM);
            {
                let bg = paint_bg(canvas, r_extract, CmdButton::ExtractAll);
                draw_sprite(
                    canvas,
                    650,
                    106,
                    &sprites::ICON_EXTRACT_ALL,
                    SpriteMode::Exact,
                    bg,
                );
                draw_label(
                    &self.text,
                    canvas,
                    674,
                    LABEL_Y,
                    "Alle extrahieren",
                    LABEL_COLOR,
                );
                hits.push((r_extract, CmdButton::ExtractAll));
                contextual_right = Some(r_extract.2);
                zip_more = true;
            }
        }
        // "..." follows the last button that is shown (or the contextual command when it fits).
        let more_x = match contextual_right {
            Some(end) if zip_more => end + cmdbar_layout::extract_more_gap(right),
            Some(end) if state.rotatable => end + 13,
            Some(end) => end + 18,
            None => std_more_x.unwrap_or_else(|| more_x_for(shown)),
        };
        let r_more = (more_x - 2, BTN_TOP, more_x + 37, BTN_BOTTOM);
        if r_more.2 <= right - 4 {
            let bg = paint_bg(canvas, r_more, CmdButton::More);
            draw_sprite(
                canvas,
                more_x + 10,
                112,
                &sprites::ICON_MORE,
                SpriteMode::Exact,
                bg,
            );
            hits.push((r_more, CmdButton::More));
        }

        // "Vorschau" / "Details" (anchored to right edge)
        // `Start`, the Gallery and the Recycle Bin always offer the details pane.
        let details_button = reads_details(&state, pane_mode);
        let r_preview = if details_button {
            (right - 93, BTN_TOP, right - 13, BTN_BOTTOM)
        } else {
            (right - 106, BTN_TOP, right - 13, BTN_BOTTOM)
        };
        let bg = paint_bg(canvas, r_preview, CmdButton::Preview);
        if details_button {
            draw_sprite(
                canvas,
                right - 83,
                107,
                &sprites::ICON_DETAILS,
                SpriteMode::Exact,
                bg,
            );
            draw_label(
                &self.text,
                canvas,
                right - 59,
                LABEL_Y,
                "Details",
                LABEL_COLOR,
            );
        } else {
            draw_sprite(
                canvas,
                right - 96,
                107,
                &sprites::ICON_PREVIEW,
                SpriteMode::Exact,
                bg,
            );
            draw_label(
                &self.text,
                canvas,
                right - 72,
                LABEL_Y,
                "Vorschau",
                LABEL_COLOR,
            );
        }
        hits.push((r_preview, CmdButton::Preview));

        hits
    }
}

/// Stock's restore icon: two stacked pages with an arrow turning back, in the accent colour.
fn draw_restore_icon(canvas: &mut Canvas, x: i32, y: i32, ink: u32) {
    const ACCENT: u32 = 0x4cc2ff;
    let arrow = if ink == LABEL_DISABLED { ink } else { ACCENT };
    // Front page.
    canvas.fill_rect(x + 3, y, 8, 1, ink);
    canvas.fill_rect(x + 11, y + 1, 1, 12, ink);
    canvas.fill_rect(x + 3, y + 13, 8, 1, ink);
    canvas.fill_rect(x + 2, y + 11, 1, 2, ink);
    // The page behind it shows on the right and below.
    canvas.fill_rect(x + 13, y + 3, 1, 12, ink);
    canvas.fill_rect(x + 5, y + 15, 8, 1, ink);
    // Arrow: a ring with its head at the upper left.
    for (dx, dy) in [
        (3, 3),
        (4, 3),
        (5, 3),
        (6, 3),
        (7, 4),
        (8, 5),
        (8, 6),
        (8, 7),
        (8, 8),
        (7, 9),
        (6, 10),
        (5, 10),
        (4, 10),
        (3, 9),
        (2, 8),
        (2, 7),
        (0, 3),
        (1, 3),
        (2, 3),
        (1, 2),
        (2, 1),
        (1, 4),
        (2, 5),
    ] {
        canvas.fill_rect(x + dx, y + dy, 1, 1, arrow);
    }
}

/// Stock's `Sammlung` icon: an album page with a label in the accent colour.
fn draw_collection_icon(canvas: &mut Canvas, x: i32, y: i32) {
    const INK: u32 = 0xe0e0e0;
    const ACCENT: u32 = 0x4cc2ff;
    canvas.fill_rect(x + 1, y, 14, 1, INK);
    canvas.fill_rect(x + 1, y + 11, 14, 1, INK);
    canvas.fill_rect(x, y + 1, 1, 10, INK);
    canvas.fill_rect(x + 15, y + 1, 1, 10, INK);
    canvas.fill_rect(x + 3, y + 1, 1, 10, INK);
    canvas.fill_rect(x + 6, y + 2, 7, 1, ACCENT);
    canvas.fill_rect(x + 6, y + 4, 7, 1, ACCENT);
    canvas.fill_rect(x + 6, y + 3, 1, 1, ACCENT);
    canvas.fill_rect(x + 12, y + 3, 1, 1, ACCENT);
}

/// Stock's "Telefonfotos hinzufügen" icon: a phone with a plus in a disc of the accent colour.
fn draw_phone_add_icon(canvas: &mut Canvas, x: i32, y: i32) {
    const INK: u32 = 0xe0e0e0;
    const ACCENT: u32 = 0x4cc2ff;
    canvas.fill_rect(x + 1, y, 8, 1, INK);
    canvas.fill_rect(x, y + 1, 1, 14, INK);
    canvas.fill_rect(x + 9, y + 1, 1, 5, INK);
    canvas.fill_rect(x + 1, y + 15, 4, 1, INK);
    // Disc of radius 4.5 around (x + 8, y + 11) with a dark plus.
    for (dy, half) in [1, 3, 3, 4, 4, 4, 3, 3, 1].into_iter().enumerate() {
        canvas.fill_rect(x + 8 - half, y + 7 + dy as i32, 2 * half + 1, 1, ACCENT);
    }
    canvas.fill_rect(x + 6, y + 11, 5, 1, BG);
    canvas.fill_rect(x + 8, y + 9, 1, 5, BG);
}

/// Whether the pane button reads "Details" rather than "Vorschau". `Start`, the Gallery and the
/// Recycle Bin always offer the details pane, elsewhere it is the pane last used.
pub fn reads_details(
    state: &CommandBarState,
    pane_mode: crate::details_pane::RightPaneMode,
) -> bool {
    state.is_home
        || state.is_bin
        || state.is_gallery
        || pane_mode == crate::details_pane::RightPaneMode::Details
        || (pane_mode == crate::details_pane::RightPaneMode::None && !state.preview_used)
}

/// All command bar text labels go through this helper so swapping in
/// `reforge_ui::modern_text::ModernText` later is a one-line change.
fn draw_label(text: &UiText, canvas: &mut Canvas, x: i32, y: i32, label: &str, color: u32) {
    text.draw(canvas, x, y, label, color);
}

/// The button's fill: stock's hover shape is the hit rectangle plus one column on the right and two
/// rows at the bottom (measured), with radius 4 corners.
fn rounded_btn_fill(canvas: &mut Canvas, r: Rect, color: u32) {
    crate::hover::draw::aa_rounded_rect(
        canvas,
        (r.0, r.1, r.2 + 1, r.3 + 2),
        color,
        BG,
        &crate::hover::draw::R4,
    );
}

fn scale_channel(c: u8, num: i32, den: i32) -> u8 {
    (0x19 + ((c as i32 - 0x19) * num + den / 2) / den).clamp(0, 255) as u8
}

fn transform_rgb(rgb: u32, mode: SpriteMode, bg: u32) -> u32 {
    let (mut r, mut g, mut b) = (
        ((rgb >> 16) & 0xff) as u8,
        ((rgb >> 8) & 0xff) as u8,
        (rgb & 0xff) as u8,
    );
    match mode {
        SpriteMode::Exact => {}
        SpriteMode::Dimmed => {
            r = scale_channel(r, 92, 255);
            g = scale_channel(g, 92, 255);
            b = scale_channel(b, 92, 255);
        }
        SpriteMode::FaintChevron => {
            // A disabled drop down arrow is less faint than a disabled icon (measured).
            r = scale_channel(r, 121, 255);
            g = scale_channel(g, 121, 255);
            b = scale_channel(b, 121, 255);
        }
        SpriteMode::Brightened => {
            r = scale_channel(r, 255, 92);
            g = scale_channel(g, 255, 92);
            b = scale_channel(b, 255, 92);
        }
    }
    if bg != BG {
        r = r.max(((bg >> 16) & 0xff) as u8);
        g = g.max(((bg >> 8) & 0xff) as u8);
        b = b.max((bg & 0xff) as u8);
    }
    ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

fn draw_sprite<const W: usize, const H: usize>(
    canvas: &mut Canvas,
    x: i32,
    y: i32,
    sprite: &[[u32; W]; H],
    mode: SpriteMode,
    bg: u32,
) {
    for (r, row) in sprite.iter().enumerate() {
        for (c, &rgb) in row.iter().enumerate() {
            if rgb != 0 {
                let out = transform_rgb(rgb, mode, bg);
                canvas.fill_rect(x + c as i32, y + r as i32, 1, 1, out);
            }
        }
    }
}

fn draw_chevron(canvas: &mut Canvas, x: i32, y: i32, enabled: bool, bg: u32) {
    let mode = if enabled {
        SpriteMode::Exact
    } else {
        SpriteMode::FaintChevron
    };
    for (r, row) in sprites::CHEVRON.iter().enumerate() {
        for (c, &v) in row.iter().enumerate() {
            if v != 0x19 {
                let v = v as u32;
                let out = transform_rgb((v << 16) | (v << 8) | v, mode, bg);
                canvas.fill_rect(x + c as i32, y + r as i32, 1, 1, out);
            }
        }
    }
}

// ---- "Suchoptionen" (search results only) ------------------------------------------------------

const ID_SEARCH_ALL: usize = 200;
const ID_SEARCH_CURRENT: usize = 201;
const ID_SEARCH_DATE_SUB: usize = 202;
const ID_SEARCH_KIND_SUB: usize = 203;
const ID_SEARCH_SIZE_SUB: usize = 204;
const ID_SEARCH_SYSTEM: usize = 205;
const ID_SEARCH_ZIP: usize = 206;
const ID_SEARCH_CONTENTS: usize = 207;
const ID_SEARCH_INDEXED: usize = 208;
const ID_SEARCH_DATE_BASE: usize = 220;
const ID_SEARCH_KIND_BASE: usize = 240;
const ID_SEARCH_SIZE_BASE: usize = 280;

use crate::search::{SEARCH_DATES, SEARCH_KINDS, SEARCH_SIZES};

/// What the user picked in the search options menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchChoice {
    Subfolders(bool),
    /// Put `key:value` into the search box.
    Filter {
        key: &'static str,
        value: &'static str,
    },
    SystemFiles,
    ZipFiles,
    Contents,
    IndexedLocations,
}

/// Paired label and help resources in shell32, checked on build 26300.
pub fn search_resource(icon: crate::menu_icons::MenuIcon) -> Option<u32> {
    use crate::menu_icons::MenuIcon::*;
    Some(match icon {
        SearchAllFolders => 37539,
        SearchCurrentFolder => 37541,
        SearchDate => 37545,
        SearchKind => 37547,
        SearchSize => 37549,
        SearchSystemFiles => 37559,
        SearchZip => 37561,
        SearchContents => 37557,
        SearchIndexed => 37535,
        _ => return None,
    })
}

/// Build the "Suchoptionen" menu (measured on a stock search window, 2026-12-19).
pub fn build_search_options_menu(options: reforge_shell::search_query::SearchOptions) -> PopupMenu {
    use crate::menu_icons::MenuIcon;
    let item = |id, icon, label: &str| {
        let text = search_resource(icon)
            .and_then(reforge_win::search::shell_text)
            .unwrap_or_else(|| label.to_owned());
        // The hover help of a search option is the shell's text one resource after its label.
        MenuEntry::item(id, text)
            .vector_icon(icon)
            .help_id(search_resource(icon))
    };
    let sub = |base: usize, items: &[(&str, &str)]| -> Vec<MenuEntry> {
        items
            .iter()
            .enumerate()
            .map(|(i, (label, _))| MenuEntry::item(base + i, *label))
            .collect()
    };
    MenuSpec::new(vec![
        item(
            ID_SEARCH_ALL,
            MenuIcon::SearchAllFolders,
            "Alle Unterordner",
        )
        .radio(options.subfolders),
        item(
            ID_SEARCH_CURRENT,
            MenuIcon::SearchCurrentFolder,
            "Aktueller Ordner",
        )
        .radio(!options.subfolders),
        MenuEntry::Separator,
        item(
            ID_SEARCH_DATE_SUB,
            MenuIcon::SearchDate,
            "\u{c4}nderungsdatum",
        )
        .submenu(sub(ID_SEARCH_DATE_BASE, &SEARCH_DATES)),
        item(ID_SEARCH_KIND_SUB, MenuIcon::SearchKind, "Art")
            .submenu(sub(ID_SEARCH_KIND_BASE, &SEARCH_KINDS)),
        item(ID_SEARCH_SIZE_SUB, MenuIcon::SearchSize, "Gr\u{f6}\u{df}e")
            .submenu(sub(ID_SEARCH_SIZE_BASE, &SEARCH_SIZES)),
        MenuEntry::Separator,
        item(
            ID_SEARCH_SYSTEM,
            MenuIcon::SearchSystemFiles,
            "Systemdateien",
        )
        .check(options.system_files),
        item(
            ID_SEARCH_ZIP,
            MenuIcon::SearchZip,
            "Gezippte (komprimierte) Ordner",
        )
        .check(options.zip_files),
        item(ID_SEARCH_CONTENTS, MenuIcon::SearchContents, "Dateiinhalte").check(options.contents),
        MenuEntry::Separator,
        item(
            ID_SEARCH_INDEXED,
            MenuIcon::SearchIndexed,
            "Indizierte Orte \u{e4}ndern",
        ),
    ])
    .min_width(260)
}

fn search_choice_for(cmd: usize) -> Option<SearchChoice> {
    let leaf = |base: usize, items: &'static [(&'static str, &'static str)], key| {
        cmd.checked_sub(base)
            .and_then(|i| items.get(i))
            .map(|(_, value)| SearchChoice::Filter { key, value })
    };
    match cmd {
        ID_SEARCH_ALL => Some(SearchChoice::Subfolders(true)),
        ID_SEARCH_CURRENT => Some(SearchChoice::Subfolders(false)),
        ID_SEARCH_SYSTEM => Some(SearchChoice::SystemFiles),
        ID_SEARCH_ZIP => Some(SearchChoice::ZipFiles),
        ID_SEARCH_CONTENTS => Some(SearchChoice::Contents),
        ID_SEARCH_INDEXED => Some(SearchChoice::IndexedLocations),
        c if (ID_SEARCH_DATE_BASE..ID_SEARCH_KIND_BASE).contains(&c) => {
            leaf(ID_SEARCH_DATE_BASE, &SEARCH_DATES, "\u{e4}nderungsdatum")
        }
        c if (ID_SEARCH_KIND_BASE..ID_SEARCH_SIZE_BASE).contains(&c) => {
            leaf(ID_SEARCH_KIND_BASE, &SEARCH_KINDS, "art")
        }
        c if c >= ID_SEARCH_SIZE_BASE => {
            leaf(ID_SEARCH_SIZE_BASE, &SEARCH_SIZES, "gr\u{f6}\u{df}e")
        }
        _ => None,
    }
}

pub fn show_search_options_menu(
    owner: HWND,
    screen_pos: POINT,
    options: reforge_shell::search_query::SearchOptions,
) -> windows::core::Result<Option<SearchChoice>> {
    let menu = build_search_options_menu(options);
    let pos = POINT {
        x: screen_pos.x,
        y: screen_pos.y + MENU_GAP_Y,
    };
    Ok(flyout_menu::show(owner, pos, true, menu)?.and_then(search_choice_for))
}

// ---- Popup menus for Sortieren and Anzeigen ----------------------------------------------------

const ID_SORT_NAME: usize = 1;
const ID_SORT_MODIFIED: usize = 2;
const ID_SORT_TYPE: usize = 3;
const ID_SORT_SIZE: usize = 4;
const ID_SORT_ASC: usize = 5;
const ID_SORT_DESC: usize = 6;
const ID_SORT_CREATED: usize = 7;
const ID_SORT_MORE_SUB: usize = 8;
const ID_SORT_AUTHORS: usize = 9;
const ID_SORT_TAGS: usize = 10;
const ID_SORT_TITLE: usize = 11;
const ID_SORT_CHOOSE_DETAILS: usize = 12;
const ID_GROUP_SUB: usize = 19;
const ID_GROUP_BASE: usize = 20;
const ID_VIEW_BASE: usize = 100;
const ID_VIEW_DETAILS_PANE: usize = 112;
const ID_VIEW_PREVIEW: usize = 108;
const ID_VIEW_SHOW_SUB: usize = 109;
const ID_VIEW_EXTENSIONS: usize = 110;
const ID_VIEW_HIDDEN: usize = 111;
const ID_VIEW_NAV_PANE: usize = 113;
const ID_VIEW_COMPACT: usize = 114;
const ID_VIEW_CHECKBOXES: usize = 115;

pub type PopupMenu = MenuSpec;

/// Build the Sortieren popup menu without displaying it.
pub fn build_sort_menu(
    sort: (Column, bool),
    group_by: crate::grouping::GroupBy,
) -> windows::core::Result<PopupMenu> {
    Ok(MenuSpec::new(sort_entries(sort, group_by, 0)).min_width(196))
}

/// The entries of the Sortieren menu with every id moved up by `base`, so the same entries can
/// sit in a submenu of "..." next to the ids of that menu.
pub fn sort_entries(
    sort: (Column, bool),
    group_by: crate::grouping::GroupBy,
    base: usize,
) -> Vec<MenuEntry> {
    // TODO: read localized menu strings from Windows shell/MUI resources.
    vec![
        MenuEntry::item(base + ID_SORT_NAME, "Name").radio(sort.0 == Column::Name),
        MenuEntry::item(base + ID_SORT_MODIFIED, "Änderungsdatum")
            .radio(sort.0 == Column::Modified),
        MenuEntry::item(base + ID_SORT_TYPE, "Typ").radio(sort.0 == Column::Type),
        // Stock keeps the other columns under "Mehr" (its list also has Autoren, Markierungen and
        // Titel, which Reforge cannot sort by in every folder).
        MenuEntry::item(base + ID_SORT_MORE_SUB, "Mehr").submenu(vec![
            MenuEntry::item(base + ID_SORT_SIZE, "Größe").radio(sort.0 == Column::Size),
            MenuEntry::item(base + ID_SORT_CREATED, "Erstelldatum")
                .radio(sort.0 == Column::Created),
            MenuEntry::item(base + ID_SORT_AUTHORS, "Autoren").radio(sort.0 == Column::Authors),
            MenuEntry::item(base + ID_SORT_TAGS, "Markierungen").radio(sort.0 == Column::Tags),
            MenuEntry::item(base + ID_SORT_TITLE, "Titel").radio(sort.0 == Column::Title),
            MenuEntry::Separator,
            MenuEntry::item(base + ID_SORT_CHOOSE_DETAILS, "Details auswählen..."),
        ]),
        MenuEntry::Separator,
        MenuEntry::item(base + ID_SORT_ASC, "Aufsteigend").radio(sort.1),
        MenuEntry::item(base + ID_SORT_DESC, "Absteigend").radio(!sort.1),
        MenuEntry::Separator,
        MenuEntry::item(base + ID_GROUP_SUB, "Gruppieren nach").submenu(
            crate::grouping::group_submenu_entries(group_by, base + ID_GROUP_BASE),
        ),
    ]
}

// TODO: read localized menu strings from Windows shell/MUI resources.
const VIEW_MENU_ITEMS: [(ViewMode, &str, char); 8] = [
    (ViewMode::ExtraLargeIcons, "Extra große Symbole", '\u{E7F4}'),
    (ViewMode::LargeIcons, "Große Symbole", '\u{E91B}'),
    (ViewMode::MediumIcons, "Mittelgroße Symbole", '\u{E8B9}'),
    (ViewMode::SmallIcons, "Kleine Symbole", '\u{E80A}'),
    (ViewMode::List, "Liste", '\u{E8FD}'),
    (ViewMode::Details, "Details", '\u{EA37}'),
    (ViewMode::Tiles, "Kacheln", '\u{ECA5}'),
    (ViewMode::Content, "Inhalt", '\u{E90B}'),
];

/// Build the Anzeigen popup menu without displaying it.
pub fn build_view_menu(
    active: ViewMode,
    prefs: crate::polish::Visibility,
    right_pane: crate::details_pane::RightPaneMode,
) -> windows::core::Result<PopupMenu> {
    Ok(MenuSpec::new(view_entries(active, prefs, right_pane, 0)).min_width(216))
}

/// The entries of the Anzeigen menu with every id moved up by `base` (see `sort_entries`).
pub fn view_entries(
    active: ViewMode,
    prefs: crate::polish::Visibility,
    right_pane: crate::details_pane::RightPaneMode,
    base: usize,
) -> Vec<MenuEntry> {
    use crate::menu_icons::MenuIcon;
    let mut entries = Vec::with_capacity(13);
    for (i, (mode, label, _)) in VIEW_MENU_ITEMS.iter().enumerate() {
        entries.push(
            MenuEntry::item(base + ID_VIEW_BASE + i, *label)
                .vector_icon(crate::context_menu_ui::view_mode_icon(*mode))
                .radio(*mode == active),
        );
    }
    entries.push(MenuEntry::Separator);
    entries.push(
        MenuEntry::item(base + ID_VIEW_DETAILS_PANE, "Detailbereich")
            .vector_icon(MenuIcon::DetailsPane)
            .radio(right_pane == crate::details_pane::RightPaneMode::Details),
    );
    entries.push(
        MenuEntry::item(base + ID_VIEW_PREVIEW, "Vorschaufenster")
            .vector_icon(MenuIcon::PreviewPane)
            .radio(right_pane == crate::details_pane::RightPaneMode::Preview),
    );
    entries.push(MenuEntry::Separator);
    entries.push(
        MenuEntry::item(base + ID_VIEW_SHOW_SUB, "Einblenden").submenu(vec![
            MenuEntry::item(base + ID_VIEW_NAV_PANE, "Navigationsbereich")
                .vector_icon(MenuIcon::NavigationPane)
                .check(prefs.nav_pane),
            MenuEntry::Separator,
            MenuEntry::item(base + ID_VIEW_COMPACT, "Kompakte Ansicht")
                .vector_icon(MenuIcon::CompactView)
                .check(prefs.compact),
            MenuEntry::Separator,
            MenuEntry::item(base + ID_VIEW_CHECKBOXES, "Elementkontrollkästchen")
                .vector_icon(MenuIcon::ItemCheckBoxes)
                .check(prefs.checkboxes),
            MenuEntry::item(base + ID_VIEW_EXTENSIONS, "Dateinamenerweiterungen")
                .vector_icon(MenuIcon::FileExtensions)
                .check(prefs.extensions),
            MenuEntry::item(base + ID_VIEW_HIDDEN, "Ausgeblendete Elemente")
                .vector_icon(MenuIcon::HiddenItems)
                .check(prefs.hidden),
        ]),
    );
    entries
}

pub enum SortChoice {
    Column(Column),
    Ascending(bool),
    Group(crate::grouping::GroupBy),
    ChooseDetails,
}

pub fn show_sort_menu(
    owner: HWND,
    screen_pos: POINT,
    sort: (Column, bool),
    group_by: crate::grouping::GroupBy,
) -> windows::core::Result<Option<SortChoice>> {
    let menu = build_sort_menu(sort, group_by)?;
    let pos = POINT {
        x: screen_pos.x,
        y: screen_pos.y + MENU_GAP_Y,
    };
    let Some(cmd) = flyout_menu::show(owner, pos, true, menu)? else {
        return Ok(None);
    };
    Ok(sort_choice_from_id(cmd, 0))
}

/// What a command of the Sortieren menu (ids moved up by `base`) stands for.
pub fn sort_choice_from_id(cmd: usize, base: usize) -> Option<SortChoice> {
    if let Some(group) = crate::grouping::group_by_from_submenu_id(base + ID_GROUP_BASE, cmd) {
        return Some(SortChoice::Group(group));
    }
    match cmd.checked_sub(base)? {
        ID_SORT_NAME => Some(SortChoice::Column(Column::Name)),
        ID_SORT_MODIFIED => Some(SortChoice::Column(Column::Modified)),
        ID_SORT_TYPE => Some(SortChoice::Column(Column::Type)),
        ID_SORT_SIZE => Some(SortChoice::Column(Column::Size)),
        ID_SORT_CREATED => Some(SortChoice::Column(Column::Created)),
        ID_SORT_AUTHORS => Some(SortChoice::Column(Column::Authors)),
        ID_SORT_TAGS => Some(SortChoice::Column(Column::Tags)),
        ID_SORT_TITLE => Some(SortChoice::Column(Column::Title)),
        ID_SORT_CHOOSE_DETAILS => Some(SortChoice::ChooseDetails),
        ID_SORT_ASC => Some(SortChoice::Ascending(true)),
        ID_SORT_DESC => Some(SortChoice::Ascending(false)),
        _ => None,
    }
}

/// The Gallery's `Sammlung` menu. `Ok(Some(None))` means all folders again.
pub fn show_collection_menu(
    owner: HWND,
    screen_pos: POINT,
    folders: &[(String, String)],
    current: Option<&str>,
) -> windows::core::Result<Option<Option<String>>> {
    let mut entries = vec![
        MenuEntry::item(1, "Alle anzeigen").radio(current.is_none()),
        MenuEntry::Separator,
    ];
    for (i, (label, path)) in folders.iter().enumerate() {
        entries.push(
            MenuEntry::item(i + 2, label.as_str())
                .radio(current.is_some_and(|c| c.eq_ignore_ascii_case(path))),
        );
    }
    entries.push(MenuEntry::Separator);
    // Adding and removing folders is done by Windows' own dialog, which Reforge does not have.
    entries.push(MenuEntry::item(folders.len() + 2, "Sammlung verwalten").enabled(false));
    let chosen = flyout_menu::show(
        owner,
        screen_pos,
        true,
        MenuSpec::new(entries).min_width(257),
    )?;
    Ok(chosen.and_then(|id| match id {
        1 => Some(None),
        _ => folders.get(id - 2).map(|(_, path)| Some(path.clone())),
    }))
}

/// Stock's `Filter` menu on `Start`.
pub fn show_filter_menu(
    owner: HWND,
    screen_pos: POINT,
    active: crate::home_view::RecentFilter,
) -> windows::core::Result<Option<crate::home_view::RecentFilter>> {
    let entries = crate::home_view::RecentFilter::MENU
        .iter()
        .enumerate()
        .map(|(i, &(filter, label))| MenuEntry::item(i + 1, label).radio(filter == active))
        .collect();
    let chosen = flyout_menu::show(
        owner,
        screen_pos,
        true,
        MenuSpec::new(entries).min_width(153),
    )?;
    Ok(chosen.and_then(|id| {
        crate::home_view::RecentFilter::MENU
            .get(id.checked_sub(1)?)
            .map(|&(filter, _)| filter)
    }))
}

pub fn show_view_menu(
    owner: HWND,
    screen_pos: POINT,
    active: ViewMode,
    prefs: crate::polish::Visibility,
    right_pane: crate::details_pane::RightPaneMode,
    is_home: bool,
) -> windows::core::Result<Option<crate::polish::ViewChoice>> {
    let mut menu = build_view_menu(active, prefs, right_pane)?;
    if is_home {
        // The folder view modes (and the line after them) do not apply to `Start`.
        menu.entries.drain(..=VIEW_MENU_ITEMS.len());
    }
    let pos = POINT {
        x: screen_pos.x,
        y: screen_pos.y + MENU_GAP_Y,
    };
    let Some(cmd) = flyout_menu::show(owner, pos, true, menu)? else {
        return Ok(None);
    };
    Ok(view_choice_from_id(cmd, 0))
}

/// What a command of the Anzeigen menu (ids moved up by `base`) stands for.
pub fn view_choice_from_id(cmd: usize, base: usize) -> Option<crate::polish::ViewChoice> {
    use crate::polish::ViewChoice;
    match cmd.checked_sub(base)? {
        ID_VIEW_DETAILS_PANE => Some(ViewChoice::DetailsPane),
        ID_VIEW_PREVIEW => Some(ViewChoice::Preview),
        ID_VIEW_EXTENSIONS => Some(ViewChoice::Extensions),
        ID_VIEW_HIDDEN => Some(ViewChoice::Hidden),
        ID_VIEW_NAV_PANE => Some(ViewChoice::NavPane),
        ID_VIEW_COMPACT => Some(ViewChoice::Compact),
        ID_VIEW_CHECKBOXES => Some(ViewChoice::CheckBoxes),
        rel => rel
            .checked_sub(ID_VIEW_BASE)
            .and_then(|i| VIEW_MENU_ITEMS.get(i).map(|(m, _, _)| ViewChoice::Mode(*m))),
    }
}

/// Build the Neu dropdown menu without displaying it.
pub fn build_new_menu(rows: &[crate::context_menu_ui::NewRow]) -> PopupMenu {
    crate::context_menu_ui::build_new_menu(rows)
}

pub fn show_new_menu(owner: HWND, screen_pos: POINT) {
    let pos = POINT {
        x: screen_pos.x,
        y: screen_pos.y + MENU_GAP_Y,
    };
    crate::context_menu_ui::show_new_menu(owner, pos);
}

pub fn menu_item_count(menu: &PopupMenu) -> i32 {
    menu.item_count() as i32
}

pub fn menu_item_checked(menu: &PopupMenu, pos: u32) -> bool {
    menu.is_checked(pos as usize)
}

pub fn submenu_item_checked(menu: &PopupMenu, pos: u32, sub_pos: u32) -> bool {
    match menu.entries.get(pos as usize) {
        Some(MenuEntry::Item {
            submenu: Some(sub), ..
        }) => sub.get(sub_pos as usize).is_some_and(MenuEntry::is_checked),
        _ => false,
    }
}

/// Exactly the image extensions supported by the contextual wallpaper action.
pub fn is_wallpaper_image(name: &str) -> bool {
    matches!(
        name.rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp")
    )
}

/// Pictures Windows offers "Nach links drehen" for (measured on stock: PNG, JPG and BMP yes,
/// GIF no).
pub fn is_rotatable_image(name: &str) -> bool {
    matches!(
        name.rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "bmp")
    )
}

// Scoped to one owner paint, keeping offscreen callers and the shared state shape unchanged.
thread_local! {
    static RIGHT_PANE_MODE: std::cell::Cell<crate::details_pane::RightPaneMode> =
        const { std::cell::Cell::new(crate::details_pane::RightPaneMode::None) };
}
pub struct RightPaneContext(crate::details_pane::RightPaneMode);
pub fn right_pane_context(mode: crate::details_pane::RightPaneMode) -> RightPaneContext {
    RightPaneContext(RIGHT_PANE_MODE.with(|value| value.replace(mode)))
}
impl Drop for RightPaneContext {
    fn drop(&mut self) {
        RIGHT_PANE_MODE.with(|value| value.set(self.0));
    }
}
