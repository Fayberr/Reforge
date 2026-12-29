//! The details list: column header and rows, laid out with numbers measured from
//! `references/explorer/dark-de-1919x1079.png` (Windows 11, dark, 100 percent, German).
//!
//! All coordinates are the reference window's. The canvas origin maps them onto whatever part of
//! the real window shows the list.

use crate::selection::Selection;
use reforge_shell::{
    Icon, Listing, ShellInfo, SortKey, draw_icon,
    search::{SearchDir, SearchHit},
};
use reforge_ui::{Canvas, TextRenderer, theme};
use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    sync::Arc,
};

/// Left edge of the list pane in the reference window.
pub const PANE_X: i32 = 277;
/// The line between the command bar and the column header.
pub const HEADER_LINE_Y: i32 = 135;
pub const ROWS_TOP: i32 = 166;
pub const ROW_H: i32 = 28;
const ICON_X: i32 = 295;
const NAME_X: i32 = 315;
const DATE_X: i32 = 555;
const TYPE_X: i32 = 699;
const SIZE_RIGHT: i32 = 885;
const HEADER_TEXT_Y: i32 = 141;
const SELECT_X: i32 = 291;
const SELECT_W: i32 = 598;
/// x of the divider after each column (Name, Date, Type, Size).
const DIVIDERS: [i32; 4] = [548, 692, 812, 892];
/// Left edge of each column's header cell, used to center the sort arrow.
const COLUMN_LEFT: [i32; 4] = [300, 549, 693, 813];
/// Gap kept free between text and the next divider.
const TEXT_PAD: i32 = 7;

/// The ascending sort arrow above the Name column, measured from the reference (grey level on the
/// list background, 0 = untouched). 9 wide, 5 tall.
const CARET: [[u8; 9]; 5] = [
    [0x00, 0x00, 0x00, 0x24, 0x89, 0x24, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x24, 0xab, 0x72, 0xa0, 0x24, 0x00, 0x00],
    [0x00, 0x24, 0xab, 0x5d, 0x00, 0x3a, 0xa0, 0x24, 0x00],
    [0x24, 0xab, 0x5d, 0x00, 0x00, 0x00, 0x3a, 0xa0, 0x24],
    [0x24, 0x51, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3a, 0x3a],
];

/// The rounded corner of the selection outline, measured from the reference (grey levels).
/// Top left shown; the other corners are mirrored.
const CORNER: [[u8; 2]; 2] = [[0xeb, 0xc7], [0xc7, 0x73]];

/// The icon of a place the shell names, asked once: it is needed on the paint path.
pub(crate) fn place_icon(parsing_name: &'static str) -> Option<Icon> {
    thread_local! {
        static ICONS: std::cell::RefCell<std::collections::HashMap<&'static str, Option<Icon>>> =
            Default::default();
    }
    ICONS.with(|icons| {
        *icons
            .borrow_mut()
            .entry(parsing_name)
            .or_insert_with(|| reforge_shell::shell_item_info(parsing_name).and_then(|info| info.1))
    })
}

/// Where a tab's 16 px icon comes from.
pub enum TabIconTarget {
    None,
    /// A well-known shell place cached in `place_icon` (instant, safe for inactive tabs).
    Place(&'static str),
    /// A folder path or namespace ID resolved through the active tab's `ShellInfo`.
    Path(String),
}

/// The tooltip of a `Start` or `Galerie` item and where stock puts it.
pub struct PageTip {
    pub lines: Vec<String>,
    /// The item's highlight or picture in reference coordinates.
    pub item: (i32, i32, i32, i32),
    /// Stock leaves 2 px over a row and none over a tile.
    pub gap: i32,
    /// An item's first tooltip sits over the item, its later ones by the pointer like any other.
    pub first: bool,
}

/// Where the list pane sits, in reference coordinates.
#[derive(Clone, Copy)]
pub struct Layout {
    pub left: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Layout {
    /// The pane in the reference screenshot.
    pub const REFERENCE: Layout = Layout {
        left: PANE_X,
        right: 1910,
        bottom: 1046,
    };

    fn viewport_h(&self) -> i32 {
        self.bottom - ROWS_TOP
    }
}

pub type Column = crate::settings::ColumnId;

fn column_sort_key(col: Column) -> SortKey {
    match col {
        Column::Name => SortKey::Name,
        Column::Modified => SortKey::Modified,
        Column::Type => SortKey::Type,
        Column::Size => SortKey::Size,
        Column::Created => SortKey::Created,
        Column::Accessed => SortKey::Accessed,
        Column::Attributes => SortKey::Attributes,
        Column::Extension => SortKey::Extension,
        Column::RecycleSize => SortKey::Size,
        Column::RecycleDeleted => SortKey::Accessed,
        // Sorted on their own texts (see `sort_namespace`).
        Column::RecycleOrigin | Column::RecycleType => SortKey::Type,
        Column::Date => SortKey::Modified,
        Column::Shell(_)
        | Column::Tags
        | Column::TrackNumber
        | Column::Title
        | Column::Artists
        | Column::Album
        | Column::Dimensions
        | Column::Authors
        | Column::Duration => SortKey::Name,
    }
}

fn default_column_index(col: Column) -> Option<usize> {
    match col {
        Column::Name => Some(0),
        Column::Modified => Some(1),
        Column::Type => Some(2),
        Column::Size => Some(3),
        _ => None,
    }
}

/// What opening the selected item should do.
pub enum Open {
    Folder(String),
    File(String),
}

/// Small position adjustments, used by the parity probe to find exact offsets.
#[derive(Clone, Copy, Default)]
pub struct Tweak {
    pub header: (i32, i32),
    pub size: (i32, i32),
}

/// Path, current name, and the name cell as (x, y, width, height) in reference coordinates.
pub type RenameTarget = (PathBuf, String, (i32, i32, i32, i32));

/// State for a search-results listing: interned directory locations per result row.
pub struct SearchData {
    pub dirs: Vec<Arc<SearchDir>>,
    pub folder_ids: Vec<u32>,
    dir_map: HashMap<usize, u32>,
    pub done: bool,
    pub truncated: bool,
    dirty_sort: bool,
    last_sort: Option<std::time::Instant>,
}

impl SearchData {
    fn new() -> Self {
        Self {
            dirs: Vec::new(),
            folder_ids: Vec::new(),
            dir_map: HashMap::new(),
            done: false,
            truncated: false,
            dirty_sort: false,
            last_sort: None,
        }
    }

    fn intern(&mut self, dir: &Arc<SearchDir>) -> u32 {
        let key = Arc::as_ptr(dir) as usize;
        if let Some(&id) = self.dir_map.get(&key) {
            return id;
        }
        let id = self.dirs.len() as u32;
        self.dirs.push(dir.clone());
        self.dir_map.insert(key, id);
        id
    }
}

struct PropertySort {
    rx: std::sync::mpsc::Receiver<Listing>,
    _token: Arc<()>,
}

pub struct ListView {
    pub dir: String,
    pub listing: Listing,
    pub selection: Selection,
    pub scroll_px: i32,
    pub scroll_x: i32,
    /// Last non-zero scroll direction (`+1` down/right, `-1` up/left) for lookahead prefetching.
    last_scroll_dir: i32,
    pub view_mode: crate::settings::ViewMode,
    pub group_by: crate::grouping::GroupBy,
    /// Cached shell property strings (`System.Author`, `System.Keywords`, `System.Title`) aligned
    /// with `listing` indices while a text-property `GroupBy` is active. Empty when inactive.
    group_prop_values: Vec<String>,
    pub collapsed_groups: std::collections::HashSet<String>,
    /// The group header that has the keyboard focus (or was clicked), and whether it is drawn
    /// selected (a click) rather than only outlined (arrow keys). Cleared by any item click.
    pub group_focus: Option<GroupFocus>,
    /// The `Filter` choice on `Start`.
    pub home_filter: crate::home_view::RecentFilter,
    /// The `Sammlung` choice in the Gallery: a lower-case folder path, or all folders.
    gallery_root: Option<String>,
    pub sort: (Column, bool),
    pub columns: Vec<crate::settings::SavedColumn>,
    /// The columns of a ZIP archive or of a picture, music or video folder, shown instead of
    /// `columns` while it is open (never saved).
    template_columns: Option<Vec<crate::settings::SavedColumn>>,
    pub saved_columns: Option<Vec<crate::settings::SavedColumn>>,
    template_key: Option<(String, crate::folder_template::FolderTemplate)>,
    /// The view mode Windows opens this folder in, when it is not the usual list.
    pub view_default: Option<crate::settings::ViewMode>,
    /// The entries of a shell folder's own "Neu" menu (None: not asked). Empty: no "Neu".
    pub ns_new: Option<Vec<String>>,
    /// `Start` and `Galerie` items that have shown their tooltip since the page was loaded.
    tipped: std::cell::RefCell<std::collections::HashSet<usize>>,
    pending_sort: Option<PropertySort>,
    /// Renames made here or seen by the watcher, for the next live refresh (see `refresh_live`).
    live_renames: Vec<(String, String)>,
    pub header_drag_visual: Option<(Column, i32)>,
    pub tweak: Tweak,
    /// Set while the list shows "This PC": the entries of `listing` are these drives, in order.
    pub this_pc: Option<Vec<reforge_shell::Drive>>,
    /// How the drives of "Dieser PC" are ordered.
    pub this_pc_sort: crate::this_pc_sort::PcSort,
    this_pc_explicit_details: bool,
    /// Set while the list shows recursive search results.
    pub search: Option<SearchData>,
    pub namespace: Option<crate::window::places::NamespaceView>,
    pub shell_pending: Option<crate::window::places::Pending>,
    pub pending_folder: Option<std::sync::mpsc::Receiver<crate::polish::FolderResult>>,
    pub(crate) visibility: crate::polish::Visibility,
    pub(crate) unfiltered_folder: Option<Listing>,
    /// Active column header filter buckets for this folder tab.
    pub(crate) col_filters: crate::col_filter::ColumnFilters,
    /// Full visibility-filtered listing kept while `col_filters` is active.
    col_unfiltered: Option<Listing>,
    /// Column whose filter dropdown popup is currently open.
    pub(crate) filter_open_col: Option<Column>,
    /// Localized folder display names from `desktop.ini` (`real_name -> localized_label`).
    localized_names: HashMap<String, String>,
    icons: Vec<Option<Option<Icon>>>,
    shell: ShellInfo,
    pub(crate) thumbs: Option<std::sync::Arc<reforge_shell::thumbnails::ThumbnailService>>,
    last_layout: Layout,
    text: TextRenderer,
    list_track_hidden: bool,
    /// Item positions of the icon and list modes, rebuilt when the listing or pane changes.
    grid: std::cell::RefCell<Option<std::rc::Rc<crate::view_modes::Grid>>>,
    grouped_details: std::cell::RefCell<Option<std::rc::Rc<crate::grouping::GroupedDetailsLayout>>>,
    grouped_grid: std::cell::RefCell<Option<std::rc::Rc<crate::view_modes::GroupedGrid>>>,
    home_layout: std::cell::RefCell<Option<std::rc::Rc<crate::home_view::HomeLayout>>>,
    gallery_layout: std::cell::RefCell<Option<std::rc::Rc<crate::gallery_view::GalleryLayout>>>,
}

/// A group header of the Details list with the keyboard focus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupFocus {
    pub key: String,
    pub selected: bool,
}

fn draw_selection(canvas: &mut Canvas, x: i32, y: i32, w: i32, h: i32) {
    canvas.fill_rect(x, y, w, h, theme::SELECTION_FILL);
    canvas.stroke_rect(x, y, w, h, theme::SELECTION_BORDER);
    for (r, row) in CORNER.iter().enumerate() {
        for (c, v) in row.iter().enumerate() {
            let g = *v as u32;
            let rgb = g << 16 | g << 8 | g;
            put_corner(canvas, x, y, w, h, (c as i32, r as i32), rgb);
        }
    }
}

fn put_corner(canvas: &mut Canvas, x: i32, y: i32, w: i32, h: i32, (c, r): (i32, i32), rgb: u32) {
    canvas.fill_rect(x + c, y + r, 1, 1, rgb);
    canvas.fill_rect(x + w - 1 - c, y + r, 1, 1, rgb);
    canvas.fill_rect(x + c, y + h - 1 - r, 1, 1, rgb);
    canvas.fill_rect(x + w - 1 - c, y + h - 1 - r, 1, 1, rgb);
}

/// A selected row in a list that has focus but is not the focused row: `#626262` with a `#60cdff`
/// edge and rounded corners, the frame stock draws for the other rows of a multiple selection
/// (the same pixels the icon views use, measured on the hidden desktop in Details too).
fn draw_selected_row(canvas: &mut Canvas, x: i32, y: i32, w: i32, h: i32, fill: u32) {
    canvas.fill_rect(x, y, w, h, fill);
    canvas.stroke_rect(x, y, w, h, 0x60cdff);
    put_corner(canvas, x, y, w, h, (0, 0), 0x315667);
    put_corner(canvas, x, y, w, h, (1, 0), 0x5abfed);
    put_corner(canvas, x, y, w, h, (0, 1), 0x5abfed);
    put_corner(canvas, x, y, w, h, (1, 1), 0x5a5a5a);
}

/// The dim selection of a list without keyboard focus (see `sel_dim`).
fn draw_dim_row(canvas: &mut Canvas, x: i32, y: i32, w: i32, h: i32) {
    canvas.fill_rect(x, y, w, h, crate::sel_dim::FILL);
    canvas.stroke_rect(x, y, w, h, crate::sel_dim::EDGE);
    put_corner(canvas, x, y, w, h, (0, 0), crate::sel_dim::CORNER[0]);
    put_corner(canvas, x, y, w, h, (1, 0), crate::sel_dim::CORNER[1]);
    put_corner(canvas, x, y, w, h, (0, 1), crate::sel_dim::CORNER[1]);
    put_corner(canvas, x, y, w, h, (1, 1), crate::sel_dim::CORNER[2]);
}

#[path = "shell_view.rs"]
mod shell_view;

/// What the list view needs from a page that lays its items out itself: `Start` and `Galerie`.
trait PageLayout {
    /// Top of the scrolling content, in reference coordinates.
    fn content_top(&self) -> i32;
    /// Content height, counted from below the command bar.
    fn content_h(&self) -> i32;
    /// Document rectangle of an item.
    fn page_rect(&self, i: usize) -> Option<(i32, i32, i32, i32)>;
    fn page_item_at(&self, rx: i32, ry: i32, bottom: i32, scroll_y: i32) -> Option<usize>;
    fn page_step(&self, current: Option<usize>, dir: crate::view_modes::NavDir) -> Option<usize>;
    fn page_items_in(&self, r: (i32, i32, i32, i32)) -> Vec<usize>;
}

macro_rules! page_layout {
    ($layout:ty, $top:expr) => {
        impl PageLayout for $layout {
            fn content_top(&self) -> i32 {
                $top
            }
            fn content_h(&self) -> i32 {
                self.total_h
            }
            fn page_rect(&self, i: usize) -> Option<(i32, i32, i32, i32)> {
                self.rect_of(i)
            }
            fn page_item_at(&self, rx: i32, ry: i32, bottom: i32, scroll_y: i32) -> Option<usize> {
                self.item_at(rx, ry, bottom, scroll_y)
            }
            fn page_step(
                &self,
                current: Option<usize>,
                dir: crate::view_modes::NavDir,
            ) -> Option<usize> {
                self.step(current, dir)
            }
            fn page_items_in(&self, r: (i32, i32, i32, i32)) -> Vec<usize> {
                self.items_in_doc_rect(r)
            }
        }
    };
}

page_layout!(crate::home_view::HomeLayout, HEADER_LINE_Y + 1);
page_layout!(
    crate::gallery_view::GalleryLayout,
    crate::gallery_view::LIST_TOP
);

/// A row's 16 px icon, cut at the bottom edge of the list so it never reaches the status bar.
/// The shell draws whole icons, so the status bar pixels under it are put back afterwards.
fn draw_row_icon(
    canvas: &mut Canvas,
    icon: &reforge_shell::Icon,
    x: i32,
    y: i32,
    ghost: bool,
    bottom: i32,
) {
    if y >= bottom {
        return;
    }
    // The pixel buffer is addressed without the canvas origin: `x`, `y` are drawing coordinates.
    let (ox, oy) = canvas.origin();
    let left = x + ox;
    let end = (y + 16).min(canvas.height - oy);
    if end <= bottom || left < 0 || left + 16 > canvas.width || bottom + oy < 0 {
        draw_icon(icon, canvas.hdc(), x, y, ghost);
        return;
    }
    reforge_win::frame::flush();
    let stride = canvas.width as usize;
    let rows: Vec<usize> = (bottom..end)
        .map(|row| (row + oy) as usize * stride + left as usize)
        .collect();
    let kept: Vec<[u32; 16]> = rows
        .iter()
        .map(|&at| std::array::from_fn(|i| canvas.pixels()[at + i]))
        .collect();
    draw_icon(icon, canvas.hdc(), x, y, ghost);
    reforge_win::frame::flush();
    for (&at, row) in rows.iter().zip(kept) {
        canvas.pixels_mut()[at..at + 16].copy_from_slice(&row);
    }
}

impl ListView {
    pub fn open(dir: &str) -> std::io::Result<ListView> {
        let abs = if std::path::Path::new(dir).is_absolute() {
            dir.to_string()
        } else {
            std::fs::canonicalize(dir)
                .map(|p| {
                    p.display()
                        .to_string()
                        .trim_start_matches(r"\\?\")
                        .to_string()
                })
                .unwrap_or_else(|_| dir.to_string())
        };
        let mut view = Self::empty(&abs);
        view.reload()?;
        Ok(view)
    }

    /// Start resolving the shell's type names for the first entries on background threads, so the
    /// first paint finds them ready (see `ShellInfo::prefetch_type_names`).
    pub fn prefetch_type_names(&self) {
        let n = self.listing.len().min(300);
        let items: Vec<(String, bool)> = (0..n)
            .map(|i| (self.listing.name(i), self.listing.entry(i).is_dir()))
            .collect();
        self.shell.prefetch_type_names(&items);
    }

    pub(crate) fn empty(dir: &str) -> Self {
        Self {
            dir: if dir.is_empty() {
                String::new()
            } else {
                dir.trim_end_matches('\\').to_string() + "\\"
            },
            listing: Listing::default(),
            selection: Selection::default(),
            scroll_px: 0,
            scroll_x: 0,
            last_scroll_dir: 1,
            view_mode: crate::settings::ViewMode::Details,
            group_by: crate::grouping::GroupBy::None,
            group_prop_values: Vec::new(),
            collapsed_groups: std::collections::HashSet::new(),
            group_focus: None,
            home_filter: Default::default(),
            gallery_root: None,
            sort: (Column::Name, true),
            columns: crate::settings::default_columns(),
            template_columns: None,
            saved_columns: None,
            template_key: None,
            view_default: None,
            ns_new: None,
            tipped: Default::default(),
            pending_sort: None,
            live_renames: Vec::new(),
            header_drag_visual: None,
            tweak: Tweak::default(),
            this_pc: None,
            this_pc_sort: crate::this_pc_sort::PcSort::default(),
            this_pc_explicit_details: false,
            search: None,
            namespace: None,
            shell_pending: None,
            pending_folder: None,
            visibility: crate::polish::Visibility::default(),
            unfiltered_folder: None,
            col_filters: crate::col_filter::ColumnFilters::new(),
            col_unfiltered: None,
            filter_open_col: None,
            localized_names: HashMap::new(),
            icons: Vec::new(),
            shell: ShellInfo::new(),
            thumbs: None,
            last_layout: Layout::REFERENCE,
            text: TextRenderer::segoe_ui_12(),
            list_track_hidden: false,
            grid: Default::default(),
            grouped_details: Default::default(),
            grouped_grid: Default::default(),
            home_layout: Default::default(),
            gallery_layout: Default::default(),
        }
    }

    pub fn is_home(&self) -> bool {
        self.namespace
            .as_ref()
            .is_some_and(|ns| crate::home_view::is_home_namespace_id(&ns.data.target.id))
    }

    pub fn use_this_pc_tiles(&self) -> bool {
        self.this_pc.is_some()
            && (self.view_mode == crate::settings::ViewMode::Tiles
                || (self.view_mode == crate::settings::ViewMode::Details
                    && !self.this_pc_explicit_details))
    }

    pub fn is_grouped(&self) -> bool {
        self.group_by != crate::grouping::GroupBy::None
            && !self.use_this_pc_tiles()
            && !self.is_page()
    }

    pub fn set_group_by(&mut self, group: crate::grouping::GroupBy) {
        if self.group_by == group {
            return;
        }
        self.group_by = group;
        self.group_prop_values.clear();
        self.collapsed_groups.clear();
        self.invalidate_layout_caches();
        self.scroll_px = 0;
        self.scroll_x = 0;
    }

    /// Refresh cached property strings for `Authors` / `Tags` / `Title` grouping via `PropService`.
    /// Zero work when any other `GroupBy` is active.
    fn ensure_group_props(&mut self) {
        let Some(prop_key) = self.group_by.property_key() else {
            if !self.group_prop_values.is_empty() {
                self.group_prop_values.clear();
            }
            return;
        };
        let n = self.listing.len();
        let mut next = Vec::with_capacity(n);
        let mut changed = self.group_prop_values.len() != n;
        for i in 0..n {
            let e = *self.listing.entry(i);
            let value = if e.is_dir() {
                String::new()
            } else {
                let path = if let Some(ns) = &self.namespace {
                    ns.row(i).filesystem.clone()
                } else if let Some(s) = &self.search {
                    let d = &s.dirs[s.folder_ids[i] as usize].full_dir;
                    Some(format!("{d}{}", self.listing.name(i)))
                } else if self.this_pc.is_some() {
                    None
                } else {
                    Some(self.full_path(i))
                };
                match path {
                    Some(path) => self
                        .shell
                        .prop_texts(&path, e.modified, &[prop_key])
                        .pop()
                        .flatten()
                        .unwrap_or_default(),
                    None => String::new(),
                }
            };
            if !changed && self.group_prop_values[i] != value {
                changed = true;
            }
            next.push(value);
        }
        if changed {
            self.group_prop_values = next;
            self.invalidate_layout_caches();
        }
    }

    /// A mouse press (or double click) on a header of the grouped Details list. Stock selects the
    /// whole group on a click, collapses it on a click on the chevron or a double click.
    /// Returns whether the press hit a header.
    pub fn press_group_header(
        &mut self,
        rx: i32,
        ry: i32,
        layout: Layout,
        double: bool,
        ctrl: bool,
    ) -> bool {
        if !(self.is_grouped() && self.view_mode == crate::settings::ViewMode::Details)
            || rx < layout.left
            || rx >= layout.right
            || ry < ROWS_TOP
            || ry >= layout.bottom
        {
            return false;
        }
        let gl = self.grouped_details_layout();
        let Some(h) = gl.header_at(ry - ROWS_TOP + self.scroll_px) else {
            return false;
        };
        let (key, items) = (h.key.clone(), h.items.clone());
        let on_chevron = rx < layout.left + crate::grouping::CHEVRON_ZONE_W;
        if on_chevron || double {
            if !self.collapsed_groups.remove(&key) {
                self.collapsed_groups.insert(key.clone());
            }
            self.invalidate_layout_caches();
            self.clamp_scroll(layout);
            if on_chevron {
                return true;
            }
        }
        if !ctrl {
            self.selection.rows.clear();
        }
        self.selection.rows.extend(items);
        self.selection.focus = None;
        self.selection.reset_anchor();
        self.group_focus = Some(GroupFocus {
            key,
            selected: true,
        });
        true
    }

    pub fn toggle_group_header_at(&mut self, rx: i32, ry: i32, layout: Layout) -> bool {
        let key: Option<String> = if self.use_this_pc_tiles() {
            let r = crate::this_pc_view::header_rect(layout.left, layout.right, self.scroll_px);
            (rx >= r.0 && rx < r.2 && ry >= r.1 && ry < r.3)
                .then(|| crate::this_pc_view::GROUP_HEADER_KEY.to_string())
        } else if self.is_home() {
            self.home_layout(layout)
                .header_key_at(rx, ry, self.scroll_px)
                .map(str::to_string)
        } else if self.is_grouped() {
            if self.view_mode == crate::settings::ViewMode::Details {
                // Handled by `press_group_header`: a click selects, it does not collapse.
                None
            } else {
                self.grouped_grid(layout)
                    .header_key_at(rx, ry, self.scroll_px)
                    .map(str::to_string)
            }
        } else {
            None
        };
        let Some(key) = key else {
            return false;
        };
        if !self.collapsed_groups.remove(&key) {
            self.collapsed_groups.insert(key);
        }
        self.invalidate_layout_caches();
        self.clamp_scroll(layout);
        true
    }

    /// Return the index of the group header under pane coordinates `(rx, ry)`, if any.
    pub fn group_header_at(&self, rx: i32, ry: i32, layout: Layout) -> Option<usize> {
        if !self.is_grouped() || rx < layout.left || rx >= layout.right || ry >= layout.bottom {
            return None;
        }
        if self.view_mode == crate::settings::ViewMode::Details {
            if ry < ROWS_TOP {
                return None;
            }
            return self
                .grouped_details_layout()
                .header_index_at(ry - ROWS_TOP + self.scroll_px);
        }
        if ry < crate::view_modes::ITEMS_TOP {
            return None;
        }
        let doc_y = ry + self.scroll_px;
        self.grouped_grid(layout).sections.iter().position(|s| {
            doc_y >= s.header_y && doc_y < s.header_y + crate::grouping::GROUP_ICON_HEADER_H
        })
    }

    fn group_key_and_items(&self, gidx: usize) -> Option<(String, Vec<usize>)> {
        if !self.is_grouped() {
            return None;
        }
        if self.view_mode == crate::settings::ViewMode::Details {
            let gl = self.grouped_details_layout();
            let h = gl.headers.get(gidx)?;
            Some((h.key.clone(), h.items.clone()))
        } else {
            let gg = self.grouped_grid(self.last_layout);
            let s = gg.sections.get(gidx)?;
            Some((s.key.clone(), s.indices.clone()))
        }
    }

    fn all_group_keys(&self) -> Vec<String> {
        if !self.is_grouped() {
            return Vec::new();
        }
        if self.view_mode == crate::settings::ViewMode::Details {
            self.grouped_details_layout()
                .headers
                .iter()
                .map(|h| h.key.clone())
                .collect()
        } else {
            self.grouped_grid(self.last_layout)
                .sections
                .iter()
                .map(|s| s.key.clone())
                .collect()
        }
    }

    /// Replace the active selection with every item belonging to group `gidx`.
    pub fn select_group(&mut self, gidx: usize) {
        let Some((key, items)) = self.group_key_and_items(gidx) else {
            return;
        };
        self.selection.rows.clear();
        self.selection.rows.extend(items);
        self.selection.focus = None;
        self.selection.reset_anchor();
        self.group_focus = Some(GroupFocus {
            key,
            selected: true,
        });
    }

    /// Whether group `gidx` is currently collapsed.
    pub fn is_group_collapsed(&self, gidx: usize) -> bool {
        self.group_key_and_items(gidx)
            .is_some_and(|(key, _)| self.collapsed_groups.contains(&key))
    }

    /// Expand or collapse group `gidx` and invalidate cached layouts when state changes.
    pub fn set_group_collapsed(&mut self, gidx: usize, collapsed: bool) {
        let Some((key, _)) = self.group_key_and_items(gidx) else {
            return;
        };
        if crate::grouping::set_collapsed(&mut self.collapsed_groups, &key, collapsed) {
            self.invalidate_layout_caches();
        }
    }

    /// Expand all currently collapsed groups.
    pub fn expand_all_groups(&mut self) {
        if crate::grouping::expand_all(&mut self.collapsed_groups) {
            self.invalidate_layout_caches();
        }
    }

    /// Collapse all groups in the current grouped view.
    pub fn collapse_all_groups(&mut self) {
        let keys = self.all_group_keys();
        if crate::grouping::collapse_all(&mut self.collapsed_groups, keys) {
            self.invalidate_layout_caches();
        }
    }

    fn invalidate_layout_caches(&self) {
        self.grid.take();
        self.grouped_details.take();
        self.grouped_grid.take();
        self.home_layout.take();
        self.gallery_layout.take();
    }

    /// The direction the groups run in: the sort direction when the list is sorted by the
    /// grouping property (as stock's grouping makes it), else the property's default.
    pub fn group_ascending(&self) -> bool {
        use crate::grouping::GroupBy;
        match self.group_by {
            GroupBy::Modified if self.sort.0 == Column::Modified => self.sort.1,
            GroupBy::Created if self.sort.0 == Column::Created => self.sort.1,
            GroupBy::Name if self.sort.0 == Column::Name => self.sort.1,
            GroupBy::Type if self.sort.0 == Column::Type => self.sort.1,
            GroupBy::Size if self.sort.0 == Column::Size => self.sort.1,
            GroupBy::Authors if self.sort.0 == Column::Authors => self.sort.1,
            GroupBy::Tags if self.sort.0 == Column::Tags => self.sort.1,
            GroupBy::Title if self.sort.0 == Column::Title => self.sort.1,
            other => other.default_ascending(),
        }
    }

    fn build_group_sections(&self) -> Vec<crate::grouping::GroupSection> {
        use crate::grouping::GroupBy;
        let asc = self.group_ascending();
        if self.group_by == GroupBy::Folder {
            return self.library_groups();
        }
        if self.group_by.property_key().is_some() {
            let labels: Vec<String> = (0..self.listing.len())
                .map(|i| self.group_prop_values.get(i).cloned().unwrap_or_default())
                .collect();
            let unspecified = reforge_win::groups::unspecified_label()
                .unwrap_or_else(|| "Nicht angegeben".to_string());
            return crate::grouping::build_text_property_groups(
                asc,
                &labels,
                &unspecified,
                reforge_shell::logical_cmp,
            );
        }
        let mut type_names: HashMap<String, String> = HashMap::new();
        let items: Vec<crate::grouping::GroupItem> = (0..self.listing.len())
            .map(|i| {
                let e = *self.listing.entry(i);
                let name = self.listing.name(i);
                let type_name = if self.group_by == GroupBy::Type {
                    if let Some(ns) = &self.namespace {
                        ns.row(i).type_name.clone()
                    } else if let Some(s) = &self.search {
                        s.dirs[s.folder_ids[i] as usize].rel_dir.clone()
                    } else {
                        // The shell's own type name, asked once per extension.
                        let key = if e.is_dir() {
                            "\u{1}dir".to_string()
                        } else {
                            name.rsplit_once('.')
                                .map(|(_, ext)| ext.to_lowercase())
                                .unwrap_or_default()
                        };
                        type_names
                            .entry(key)
                            .or_insert_with(|| reforge_shell::type_name_of(&name, e.is_dir()))
                            .clone()
                    }
                } else {
                    String::new()
                };
                crate::grouping::GroupItem {
                    name,
                    is_dir: e.is_dir(),
                    size: e.size,
                    modified: e.modified,
                    created: e.created,
                    type_name,
                    prop_text: String::new(),
                }
            })
            .collect();
        if self.group_by == GroupBy::Type {
            let labels: Vec<String> = items.iter().map(|i| i.type_name.clone()).collect();
            return crate::grouping::build_type_groups(asc, &labels, reforge_shell::logical_cmp);
        }
        if let Some(ranges) = crate::group_ranges::ranges_for(self.group_by, &items) {
            return crate::grouping::build_range_groups(
                asc,
                &ranges,
                matches!(self.group_by, GroupBy::Modified | GroupBy::Created),
            );
        }
        crate::grouping::build_groups(
            self.group_by,
            asc,
            reforge_shell::today_ymd(),
            &items,
            reforge_shell::local_ymd,
        )
    }

    /// The groups of a library: one per library folder, named and located as stock shows them.
    fn library_groups(&self) -> Vec<crate::grouping::GroupSection> {
        let Some(ns) = &self.namespace else {
            return Vec::new();
        };
        let folders: Vec<crate::grouping::FolderGroup> =
            reforge_win::groups::library_folders(&ns.data.target.id)
                .unwrap_or_default()
                .into_iter()
                .map(|f| crate::grouping::FolderGroup {
                    path: f.path,
                    name: f.name,
                    location: f.location,
                })
                .collect();
        let parents: Vec<String> = (0..self.listing.len())
            .map(|i| {
                let row = ns.row(i);
                let path = row.filesystem.as_deref().unwrap_or("");
                path.trim_end_matches('\\')
                    .rsplit_once('\\')
                    .map(|(parent, _)| parent.to_string())
                    .unwrap_or_default()
            })
            .collect();
        crate::grouping::build_folder_groups(&parents, &folders)
    }

    fn grouped_details_layout(&self) -> std::rc::Rc<crate::grouping::GroupedDetailsLayout> {
        let mut slot = self.grouped_details.borrow_mut();
        if let Some(cached) = slot.as_ref() {
            return cached.clone();
        }
        let sections = self.build_group_sections();
        let built = std::rc::Rc::new(crate::grouping::GroupedDetailsLayout::build(
            &sections,
            &self.collapsed_groups,
            crate::density::row_h(),
        ));
        *slot = Some(built.clone());
        built
    }

    fn grouped_grid(&self, layout: Layout) -> std::rc::Rc<crate::view_modes::GroupedGrid> {
        let mut slot = self.grouped_grid.borrow_mut();
        if let Some(g) = slot.as_ref()
            && (g.mode, g.left, g.right, g.bottom)
                == (self.view_mode, layout.left, layout.right, layout.bottom)
        {
            return g.clone();
        }
        let sections = self.build_group_sections();
        let spec = crate::view_modes::icon_spec(self.view_mode);
        let is_recent = self.is_recent();
        let is_apps_folder = self.is_apps_folder();
        let mut built = crate::view_modes::GroupedGrid::build(
            self.view_mode,
            layout.left,
            layout.right,
            layout.bottom,
            &sections,
            &self.collapsed_groups,
            |i| {
                let name = self.listing.name(i);
                let label = self.display_label(&name, self.listing.entry(i).is_dir());
                let Some(s) = spec else {
                    return self.text.width(label);
                };
                crate::view_modes::wrap_name(label, s.wrap_w, s.max_lines, |t| self.text.width(t))
                    .len() as i32
            },
        );
        if is_recent || is_apps_folder {
            for sec in &mut built.sections {
                if let Some(g) = &mut sec.grid {
                    g.is_recent = is_recent;
                    g.is_apps_folder = is_apps_folder;
                }
            }
        }
        let built = std::rc::Rc::new(built);
        *slot = Some(built.clone());
        built
    }

    fn home_layout(&self, layout: Layout) -> std::rc::Rc<crate::home_view::HomeLayout> {
        let mut slot = self.home_layout.borrow_mut();
        if let Some(h) = slot.as_ref()
            && h.left == layout.left
            && h.right == layout.right
        {
            return h.clone();
        }
        let items: Vec<(bool, u64, u64, u32)> = (0..self.listing.len())
            .map(|i| {
                let e = *self.listing.entry(i);
                let is_folder = if let Some(ns) = &self.namespace {
                    let row = ns.row(i);
                    let fs = row.filesystem.as_deref();
                    let fs_is_dir = fs.and_then(|p| {
                        if crate::home_view::is_archive_or_web_file_ext(p)
                            || (row.capabilities & crate::home_view::SFGAO_FOLDER) == 0
                        {
                            None
                        } else {
                            Some(std::path::Path::new(p).is_dir())
                        }
                    });
                    crate::home_view::is_quick_access_folder(
                        e.is_dir(),
                        row.capabilities,
                        fs,
                        fs_is_dir,
                    )
                } else {
                    e.is_dir()
                };
                // The position in Windows' own listing: pinned folders come in pinned order.
                let order = self.namespace.as_ref().map_or(i as u32, |ns| ns.tags[i]);
                (is_folder, e.accessed, e.modified, order)
            })
            .collect();
        let mut split = crate::home_view::split_items(&items);
        if self.home_filter != crate::home_view::RecentFilter::All {
            split.recent.retain(|&i| {
                let name = self.listing.name(i);
                let path = self
                    .namespace
                    .as_ref()
                    .and_then(|ns| ns.row(i).filesystem.clone())
                    .unwrap_or_else(|| name.clone());
                let ext = crate::view_modes::render::item_extension(&path, &name);
                self.home_filter.matches(&ext)
            });
        }
        let quick_collapsed = self
            .collapsed_groups
            .contains(crate::home_view::QUICK_HEADER_KEY);
        let recent_collapsed = self
            .collapsed_groups
            .contains(crate::home_view::RECENT_HEADER_KEY);
        let show_favorites = self
            .collapsed_groups
            .contains(crate::home_view::FAV_TAB_KEY);
        let built = std::rc::Rc::new(crate::home_view::HomeLayout::build_with_tab(
            &split,
            layout.left,
            layout.right,
            quick_collapsed,
            recent_collapsed,
            show_favorites,
        ));
        *slot = Some(built.clone());
        built
    }

    pub(crate) fn home_action_at(
        &self,
        rx: i32,
        ry: i32,
        layout: Layout,
        hovered: Option<usize>,
    ) -> Option<crate::home_view::HomeAction> {
        if !self.is_home() {
            return None;
        }
        self.home_layout(layout).action_at(
            rx,
            ry,
            layout.bottom,
            self.scroll_px,
            &self.selection.rows,
            hovered,
        )
    }

    pub(crate) fn apply_home_tab_action(
        &mut self,
        action: crate::home_view::HomeAction,
        layout: Layout,
    ) -> bool {
        use crate::home_view::{FAV_TAB_KEY, HomeAction, QUICK_HEADER_KEY, RECENT_HEADER_KEY};
        match action {
            HomeAction::ToggleQuickCollapse => {
                if !self.collapsed_groups.remove(QUICK_HEADER_KEY) {
                    self.collapsed_groups.insert(QUICK_HEADER_KEY.to_string());
                }
            }
            HomeAction::ToggleRecentCollapse => {
                if !self.collapsed_groups.remove(RECENT_HEADER_KEY) {
                    self.collapsed_groups.insert(RECENT_HEADER_KEY.to_string());
                }
            }
            HomeAction::SwitchRecentTab => {
                self.collapsed_groups.remove(FAV_TAB_KEY);
                self.collapsed_groups.remove(RECENT_HEADER_KEY);
            }
            HomeAction::SwitchFavoritesTab => {
                self.collapsed_groups.insert(FAV_TAB_KEY.to_string());
                self.collapsed_groups.remove(RECENT_HEADER_KEY);
            }
            _ => return false,
        }
        self.invalidate_layout_caches();
        self.clamp_scroll(layout);
        true
    }

    pub fn is_gallery(&self) -> bool {
        self.namespace
            .as_ref()
            .is_some_and(|ns| ns.data.target.id == "shell:Gallery")
    }

    /// `Start` or `Galerie`: a page that lays its items out itself.
    pub fn is_page(&self) -> bool {
        self.is_home() || self.is_gallery()
    }

    fn page(&self, layout: Layout) -> Option<std::rc::Rc<dyn PageLayout>> {
        if self.is_home() {
            Some(self.home_layout(layout))
        } else if self.is_gallery() {
            Some(self.gallery_layout(layout))
        } else {
            None
        }
    }

    fn gallery_layout(&self, layout: Layout) -> std::rc::Rc<crate::gallery_view::GalleryLayout> {
        let mut slot = self.gallery_layout.borrow_mut();
        if let Some(g) = slot.as_ref()
            && g.left == layout.left
            && g.right == layout.right
        {
            return g.clone();
        }
        let mut items: Vec<(u64, crate::gallery_view::GalleryItem)> = (0..self.listing.len())
            .filter_map(|index| {
                let row = self.namespace.as_ref()?.row(index);
                // The `Sammlung` choice: one of the picture folders, or all of them.
                if let Some(root) = &self.gallery_root
                    && !row.parsing_name.to_lowercase().starts_with(root.as_str())
                {
                    return None;
                }
                let modified = self.listing.entry(index).modified;
                let (year, month) = reforge_shell::local_month(modified);
                let item = crate::gallery_view::GalleryItem {
                    index,
                    pixels: row.pixels,
                    month: u32::from(year) * 12 + u32::from(month) - 1,
                };
                Some((modified, item))
            })
            .collect();
        // Newest first, whatever the list is sorted by: stock cannot sort the Gallery.
        items.sort_by_key(|&(modified, _)| std::cmp::Reverse(modified));
        let items: Vec<_> = items.into_iter().map(|(_, item)| item).collect();
        let built = std::rc::Rc::new(crate::gallery_view::GalleryLayout::build(
            &items,
            layout.left,
            layout.right,
        ));
        *slot = Some(built.clone());
        built
    }

    /// How many items the status bar counts: all of them, or those of the Gallery's chosen
    /// folder.
    pub(crate) fn status_count(&self, layout: Layout) -> usize {
        if self.is_gallery() && self.gallery_root.is_some() {
            return self.gallery_layout(layout).tiles.len();
        }
        self.listing.len()
    }

    /// Show one picture folder in the Gallery (`None` for all of them).
    pub(crate) fn set_gallery_root(&mut self, root: Option<String>, layout: Layout) {
        self.gallery_root = root.map(|r| r.to_lowercase());
        self.selection.clear();
        self.scroll_px = 0;
        self.invalidate_layout_caches();
        self.clamp_scroll(layout);
    }

    pub(crate) fn gallery_root(&self) -> Option<&str> {
        self.gallery_root.as_deref()
    }

    /// A click on the year scrubber: scroll there. Returns whether it was on the scrubber.
    pub(crate) fn gallery_scrub(&mut self, rx: i32, ry: i32, layout: Layout) -> bool {
        if !self.is_gallery() {
            return false;
        }
        let Some(target) = self
            .gallery_layout(layout)
            .scrub(rx, ry, layout.bottom, self.scroll_px)
        else {
            return false;
        };
        self.scroll_px = target;
        self.note_thumb_scroll();
        self.clamp_scroll(layout);
        true
    }

    pub fn is_recycle_bin(&self) -> bool {
        self.namespace
            .as_ref()
            .is_some_and(|ns| reforge_win::namespace::is_recycle_bin_id(&ns.data.target.id))
    }

    /// Whether the active folder is `shell:Recent` (`Zuletzt verwendet`), which displays sizes in
    /// whole kilobytes and omits shortcut arrow overlays.
    pub fn is_recent(&self) -> bool {
        crate::polish::is_recent_path(&self.dir)
            || self.namespace.as_ref().is_some_and(|ns| {
                reforge_win::namespace::is_recent_id(&ns.data.target.id)
                    || ns
                        .data
                        .target
                        .filesystem
                        .as_deref()
                        .is_some_and(crate::polish::is_recent_path)
            })
    }

    /// Whether the active folder is `shell:AppsFolder` (`Applications`), whose virtual `pidl:`
    /// items carry app icons rather than media thumbnails.
    pub fn is_apps_folder(&self) -> bool {
        self.namespace
            .as_ref()
            .is_some_and(|ns| reforge_win::namespace::is_apps_folder_id(&ns.data.target.id))
    }

    fn format_item_size(&self, bytes: u64) -> String {
        if self.is_recent() {
            crate::polish::format_kb_size(bytes)
        } else {
            reforge_shell::size(bytes)
        }
    }

    /// Apply a `Filter` choice on `Start`.
    pub(crate) fn set_home_filter(
        &mut self,
        filter: crate::home_view::RecentFilter,
        layout: Layout,
    ) {
        self.home_filter = filter;
        self.selection.clear();
        self.invalidate_layout_caches();
        self.clamp_scroll(layout);
    }

    /// `Start` opens with the sections collapsed that are collapsed in Explorer. Applied once per
    /// view, so a section toggled here stays as the user left it.
    pub(crate) fn take_home_defaults(&mut self) {
        use crate::home_view::{DEFAULTS_KEY, QUICK_HEADER_KEY, RECENT_HEADER_KEY};
        if !self.is_home() || !self.collapsed_groups.insert(DEFAULTS_KEY.to_string()) {
            return;
        }
        let bits = reforge_win::explorer_prefs::home_collapsed_groups();
        for (bit, key) in [(2, QUICK_HEADER_KEY), (8, RECENT_HEADER_KEY)] {
            if bits & bit != 0 {
                self.collapsed_groups.insert(key.to_string());
            }
        }
        self.invalidate_layout_caches();
    }

    pub(crate) fn home_item_parent_and_name(&self, idx: usize) -> Option<(String, String)> {
        let ns = self.namespace.as_ref()?;
        let raw = ns.row(idx).filesystem.as_deref()?;
        let p = std::path::Path::new(raw);
        let parent = p.parent()?.to_string_lossy().into_owned();
        let name = p.file_name()?.to_string_lossy().into_owned();
        (!parent.is_empty() && !name.is_empty()).then_some((parent, name))
    }

    fn reload(&mut self) -> std::io::Result<()> {
        let listing = reforge_shell::read_dir(&self.dir)?;
        self.replace_folder_listing(listing);
        Ok(())
    }

    pub(crate) fn replace_folder_listing(&mut self, listing: Listing) {
        self.pending_folder = None;
        self.pending_sort = None;
        let mut listing = crate::polish::prepare_folder_listing(self, listing);
        self.localized_names = collect_localized_names(&self.dir, &listing);
        sort_folder_listing(
            &mut self.shell,
            &mut listing,
            self.sort.0,
            self.sort.1,
            &self.localized_names,
        );
        self.shell.reset_icons();
        if let Some(t) = &self.thumbs {
            t.cancel_pending();
        }
        self.icons = vec![None; listing.len()];
        let template = self.folder_template(&listing);
        let key = (self.dir.clone(), template);
        if self.template_key.as_ref() != Some(&key) {
            self.template_columns = crate::folder_template::columns(template);
            self.template_key = Some(key);
        }
        // A folder of pictures or videos opens as large icons, one of music as details: what the
        // folder type says in the registry.
        self.view_default = template
            .type_name()
            .and_then(reforge_win::folder_types::top_view)
            .map(|t| crate::namespace_view::logical_mode(t.logical_view_mode, t.icon_size));
        self.listing = listing;
        self.col_unfiltered = None;
        self.invalidate_layout_caches();
        self.this_pc = None;
        self.this_pc_explicit_details = false;
        self.search = None;
        self.namespace = None;
        self.selection.clear();
        self.scroll_px = 0;
        self.scroll_x = 0;
        if self.col_filters.is_active() {
            self.rebuild_filtered_listing();
        }
        self.start_property_sort();
    }

    /// The columns of the folder template this listing fits (see `folder_template`): the folder's
    /// `desktop.ini` decides, otherwise what its files are.
    fn folder_template(&mut self, listing: &Listing) -> crate::folder_template::FolderTemplate {
        use crate::folder_template as ft;
        if self.dir.is_empty() {
            return ft::FolderTemplate::General;
        }
        let has_ini = (0..listing.len().min(ft::SAMPLE * 2))
            .any(|i| listing.name(i).eq_ignore_ascii_case("desktop.ini"));
        let named = has_ini
            .then(|| std::fs::read(format!("{}desktop.ini", self.dir)).ok())
            .flatten()
            .and_then(|bytes| ft::from_desktop_ini(&ft::decode_ini(&bytes)));
        named
            .or_else(|| ft::from_name(&self.dir))
            .unwrap_or_else(|| {
                let shell = &mut self.shell;
                let kinds: Vec<_> = (0..listing.len())
                    .filter(|&i| !listing.entry(i).is_dir())
                    .take(ft::SAMPLE)
                    .map(|i| shell.ext_info(&listing.name(i), false).kind)
                    .collect();
                ft::from_kinds(kinds.into_iter())
            })
    }

    pub(crate) fn show_name<'a>(&self, name: &'a str, is_dir: bool) -> &'a str {
        crate::polish::display_name(
            name,
            is_dir,
            self.visibility.extensions || self.namespace.is_some(),
        )
    }

    /// Display name for painting and measuring, including `desktop.ini` localized folder names.
    pub(crate) fn display_label<'a>(&'a self, name: &'a str, is_dir: bool) -> &'a str {
        if is_dir
            && self.namespace.is_none()
            && let Some(loc) = self.localized_names.get(name)
        {
            return loc.as_str();
        }
        self.show_name(name, is_dir)
    }

    pub(crate) fn selected_bytes(&self) -> Option<u64> {
        crate::polish::selected_bytes(self.selection.rows.iter().copied(), &self.listing)
    }

    /// Switch the list into streaming search-results mode for `root`.
    pub fn enter_search(&mut self, root: &str) {
        self.view_default = None;
        self.pending_sort = None;
        self.template_key = None;
        self.template_columns = None;
        self.pending_folder = None;
        self.unfiltered_folder = None;
        self.clear_column_filters();
        self.localized_names.clear();
        self.shell.reset_icons();
        if let Some(t) = &self.thumbs {
            t.cancel_pending();
        }
        self.icons.clear();
        self.listing = Listing::default();
        self.invalidate_layout_caches();
        self.this_pc = None;
        self.this_pc_explicit_details = false;
        self.dir = root.to_string();
        self.search = Some(SearchData::new());
        self.namespace = None;
        self.shell_pending = None;
        self.selection.clear();
        self.scroll_px = 0;
        self.scroll_x = 0;
    }

    /// Append a batch of streamed search hits.
    pub fn append_search_hits(&mut self, hits: &[SearchHit]) {
        let should_sort = {
            let Some(search) = &mut self.search else {
                return;
            };
            for hit in hits {
                let folder_id = search.intern(&hit.dir);
                search.folder_ids.push(folder_id);
                self.listing
                    .push(&hit.name_utf16, hit.attrs, hit.size, hit.modified);
                self.icons.push(None);
            }
            if !hits.is_empty() {
                search.dirty_sort = true;
            }
            search.dirty_sort
                && (search
                    .last_sort
                    .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(120)))
        };
        if !hits.is_empty() {
            self.invalidate_layout_caches();
        }
        if should_sort {
            let (col, asc) = self.sort;
            self.sort_search(col, asc);
        }
    }

    pub fn finish_search(&mut self, truncated: bool) {
        let dirty = if let Some(search) = &mut self.search {
            search.done = true;
            search.truncated = truncated;
            search.dirty_sort
        } else {
            false
        };
        if dirty {
            let (col, asc) = self.sort;
            self.sort_search(col, asc);
        }
    }

    /// Show the list of drives instead of a folder.
    pub fn show_this_pc(&mut self) {
        self.view_default = None;
        self.pending_sort = None;
        self.template_key = None;
        self.template_columns = None;
        self.pending_folder = None;
        self.unfiltered_folder = None;
        self.clear_column_filters();
        self.localized_names.clear();
        let mut drives = reforge_shell::drives();
        crate::this_pc_sort::sort(&mut drives, self.this_pc_sort);
        let mut listing = Listing::default();
        for d in &drives {
            let name: Vec<u16> = d.name.encode_utf16().collect();
            listing.push(
                &name,
                reforge_shell::ATTR_DIRECTORY,
                d.total.unwrap_or(0),
                0,
            );
        }
        self.shell.reset_icons();
        if let Some(t) = &self.thumbs {
            t.cancel_pending();
        }
        self.icons = vec![None; listing.len()];
        self.listing = listing;
        self.invalidate_layout_caches();
        self.this_pc = Some(drives);
        self.this_pc_explicit_details = false;
        self.search = None;
        self.namespace = None;
        self.dir = String::new();
        self.selection.clear();
        self.scroll_px = 0;
        self.scroll_x = 0;
    }

    /// Go into `dir` (a full path). Keeps the old folder if it cannot be read.
    pub fn navigate(&mut self, dir: &str) -> std::io::Result<()> {
        let old = std::mem::replace(&mut self.dir, dir.trim_end_matches('\\').to_string() + "\\");
        let old_filters = std::mem::take(&mut self.col_filters);
        let old_unfiltered = self.col_unfiltered.take();
        let old_open = self.filter_open_col.take();
        match self.reload() {
            Ok(()) => Ok(()),
            Err(e) => {
                self.dir = old;
                self.col_filters = old_filters;
                self.col_unfiltered = old_unfiltered;
                self.filter_open_col = old_open;
                Err(e)
            }
        }
    }

    pub fn select_by_name(&mut self, name: &str, layout: Layout) {
        let want: Vec<u16> = name.encode_utf16().collect();
        let found =
            (0..self.listing.len()).find(|&i| self.listing.name_utf16(i) == want.as_slice());
        if let Some(i) = found {
            self.select(i, layout);
        }
    }

    /// The tooltip `Start` and `Galerie` give item `i`, both XAML pages: `None` elsewhere.
    pub fn page_tip(&self, i: usize, layout: Layout) -> Option<PageTip> {
        let row = self.namespace.as_ref()?.row(i);
        let label = reforge_win::namespace::property_label;
        let line = |name: &str, value: String| Some(format!("{}: {value}", label(name)?));
        let (lines, rect, gap) = if self.is_home() {
            // "Angeheftet" for a pinned item, then where it is.
            let mut lines: Vec<String> = row
                .home_pinned
                .then(|| label("System.Home.IsPinned"))
                .flatten()
                .into_iter()
                .collect();
            lines.push(line(
                "System.Home.ItemFolderPathDisplay",
                crate::home_view::location_text(row),
            )?);
            let (rect, tile) = self.home_layout(layout).highlight_of(i)?;
            (lines, rect, if tile { 0 } else { 2 })
        } else if self.is_gallery() {
            let path =
                reforge_win::namespace::property_text(&row.id, "System.ItemPathDisplayNarrow")?;
            let mut lines = vec![line("System.ItemPathDisplayNarrow", path)?];
            lines.extend(line("System.ItemType", row.type_name.clone()));
            if row.modified != 0 {
                lines.extend(line(
                    "System.ItemDate",
                    reforge_shell::date_time(row.modified),
                ));
            }
            lines.extend(line("System.Size", reforge_shell::size(row.size)));
            (lines, self.gallery_layout(layout).rect_of(i)?, 0)
        } else {
            return None;
        };
        let scroll = self.scroll_px;
        Some(PageTip {
            lines,
            item: (rect.0, rect.1 - scroll, rect.2, rect.3 - scroll),
            gap,
            first: self.tipped.borrow_mut().insert(i),
        })
    }

    pub fn full_path(&self, i: usize) -> String {
        if let Some(shell) = &self.namespace {
            return shell.row(i).id.clone();
        }
        if let Some(s) = &self.search {
            let dir = &s.dirs[s.folder_ids[i] as usize].full_dir;
            return format!("{dir}{}", self.listing.name(i));
        }
        match &self.this_pc {
            Some(drives) => drives[i].root.clone(),
            None => format!("{}{}", self.dir, self.listing.name(i)),
        }
    }

    /// The real folder containing row `i` (used for shell context menus and file operations).
    pub fn parent_dir(&self, i: usize) -> String {
        if let Some(s) = &self.search {
            return s.dirs[s.folder_ids[i] as usize].full_dir.clone();
        }
        self.dir.clone()
    }

    // ---- input ------------------------------------------------------------------------------

    fn max_scroll(&self, layout: Layout) -> i32 {
        self.scroll_bounds(layout).1
    }

    /// Returns `(max_scroll_x, max_scroll_y, view_w, view_h)` for the active view mode.
    pub fn scroll_bounds(&self, layout: Layout) -> (i32, i32, i32, i32) {
        if self.use_this_pc_tiles() {
            let view_w = (layout.right - layout.left).max(1);
            let view_h = (layout.bottom - (HEADER_LINE_Y + 1)).max(1);
            let cols = crate::this_pc_view::columns_for_width(view_w);
            let collapsed = self
                .collapsed_groups
                .contains(crate::this_pc_view::GROUP_HEADER_KEY);
            let count = self.this_pc.as_ref().map_or(0, Vec::len);
            let content_h = crate::this_pc_view::content_height(count, cols, collapsed);
            return (0, (content_h - view_h).max(0), view_w, view_h);
        }
        if let Some(page) = self.page(layout) {
            let view_w = (layout.right - layout.left).max(1);
            let view_h = (layout.bottom - (HEADER_LINE_Y + 1)).max(1);
            let content_h = page.content_h();
            return (0, (content_h - view_h).max(0), view_w, view_h);
        }
        if self.view_mode == crate::settings::ViewMode::Details {
            let base_w = (layout.right - layout.left).max(1);
            let base_h = layout.viewport_h().max(1);
            // Stock scrolls 10 px past the last column (measured from its thumb at three widths).
            let content_w = 10
                + if self.this_pc.is_some() {
                    615
                } else {
                    crate::columns::content_width(self.cols())
                };
            let content_h = if self.is_grouped() {
                self.grouped_details_layout().total_h
            } else {
                self.listing.len() as i32 * crate::density::row_h()
            };
            let sb = crate::scrollbar::TRACK_SIZE;
            let mut has_v = content_h > base_h;
            let has_h = content_w > base_w - if has_v { sb } else { 0 };
            if has_h {
                has_v = content_h > base_h - sb;
            }
            let view_w = (base_w - if has_v { sb } else { 0 }).max(1);
            let view_h = (base_h - if has_h { sb } else { 0 }).max(1);
            let max_x = (content_w - view_w).max(0);
            let max_y = (content_h - view_h).max(0);
            return (max_x, max_y, view_w, view_h);
        }
        if self.is_grouped() {
            let (mx, my) = self.grouped_grid(layout).max_scroll();
            let view_w = (layout.right - layout.left).max(1);
            let view_h = (layout.bottom - crate::view_modes::ITEMS_TOP).max(1);
            return (mx, my, view_w, view_h);
        }
        let (mx, my) = self.grid(layout).max_scroll();
        let view_w = (layout.right - layout.left).max(1);
        let view_h = (layout.bottom - crate::view_modes::ITEMS_TOP).max(1);
        (mx, my, view_w, view_h)
    }

    pub(crate) fn set_track_hidden(&mut self, hidden: bool) {
        if self.list_track_hidden != hidden {
            self.list_track_hidden = hidden;
            if self.view_mode == crate::settings::ViewMode::List {
                self.grid.get_mut().take();
            }
        }
    }

    /// The item grid of the current non-Details mode for `layout`.
    pub(crate) fn grid(&self, layout: Layout) -> std::rc::Rc<crate::view_modes::Grid> {
        let mut slot = self.grid.borrow_mut();
        if let Some(g) = slot.as_ref()
            && (g.mode, g.left, g.right, g.bottom)
                == (self.view_mode, layout.left, layout.right, layout.bottom)
        {
            return g.clone();
        }
        let spec = crate::view_modes::icon_spec(self.view_mode);
        let mut built = crate::view_modes::Grid::new(
            self.view_mode,
            layout.left,
            layout.right,
            layout.bottom,
            self.listing.len(),
            |i| {
                let name = self.listing.name(i);
                let label = self.display_label(&name, self.listing.entry(i).is_dir());
                let Some(s) = spec else {
                    return self.text.width(label);
                };
                crate::view_modes::wrap_name(label, s.wrap_w, s.max_lines, |t| self.text.width(t))
                    .len() as i32
            },
        );
        if self.list_track_hidden {
            built.hide_list_track();
        }
        built.search = self.search.is_some();
        built.is_recent = self.is_recent();
        built.is_apps_folder = self.is_apps_folder();
        let grid = std::rc::Rc::new(built);
        *slot = Some(grid.clone());
        grid
    }

    /// Shorten the rows in view that hold only pictures, as their sizes arrive. Looks at visible
    /// items only; `None` when nothing new is known.
    fn fit_picture_rows(
        &self,
        grid: &crate::view_modes::Grid,
    ) -> Option<std::rc::Rc<crate::view_modes::Grid>> {
        use crate::view_modes::render::{item_extension, picture_text_top, request_item_bitmap};
        let spec = crate::view_modes::icon_spec(grid.mode)?;
        if !matches!(
            grid.mode,
            crate::settings::ViewMode::MediumIcons | crate::settings::ViewMode::ExtraLargeIcons
        ) || self.namespace.is_some()
        {
            return None;
        }
        let thumbs = self.thumbs.as_deref()?;
        let visible = (
            grid.left + self.scroll_x,
            crate::view_modes::ITEMS_TOP + self.scroll_px,
            grid.right + self.scroll_x,
            grid.bottom + self.scroll_px,
        );
        let mut found = Vec::new();
        for i in grid.items_in_doc_rect(visible) {
            let entry = *self.listing.entry(i);
            if entry.is_dir() || grid.knows_picture(i) {
                continue;
            }
            let name = self.listing.name(i);
            let path = self.full_path(i);
            if !reforge_shell::thumbnails::is_thumbnail_extension(&item_extension(&path, &name)) {
                continue;
            }
            let bmp = request_item_bitmap(Some(thumbs), &path, &name, &entry, spec.thumb);
            if let Some(bmp) = bmp
                && bmp.source != reforge_shell::thumbnails::ImageSource::Icon
                && let Some(top) = picture_text_top(grid.mode, &bmp)
            {
                found.push((i, top));
            }
        }
        if found.is_empty() {
            return None;
        }
        let fitted = std::rc::Rc::new(grid.with_picture_rows(&found));
        *self.grid.borrow_mut() = Some(fitted.clone());
        Some(fitted)
    }

    /// Shorten picture-only rows inside grouped icon views (Medium, Large, Extra Large), shifting
    /// subsequent group headers upward as thumbnail sizes arrive.
    fn fit_grouped_picture_rows(
        &self,
        grouped: &crate::view_modes::GroupedGrid,
    ) -> Option<std::rc::Rc<crate::view_modes::GroupedGrid>> {
        use crate::view_modes::render::{
            grouped_picture_text_top, item_extension, request_item_bitmap,
        };
        let eff_mode = if grouped.mode == crate::settings::ViewMode::List {
            crate::settings::ViewMode::SmallIcons
        } else {
            grouped.mode
        };
        let spec = crate::view_modes::icon_spec(eff_mode)?;
        if !matches!(
            eff_mode,
            crate::settings::ViewMode::MediumIcons
                | crate::settings::ViewMode::LargeIcons
                | crate::settings::ViewMode::ExtraLargeIcons
        ) || self.namespace.is_some()
        {
            return None;
        }
        let thumbs = self.thumbs.as_deref()?;
        let visible = (
            grouped.left + self.scroll_x,
            crate::view_modes::ITEMS_TOP + self.scroll_px,
            grouped.right + self.scroll_x,
            grouped.bottom + self.scroll_px,
        );
        let mut found = Vec::new();
        for i in grouped.items_in_doc_rect(visible) {
            let entry = *self.listing.entry(i);
            if entry.is_dir() || grouped.knows_picture(i) {
                continue;
            }
            let name = self.listing.name(i);
            let path = self.full_path(i);
            if !reforge_shell::thumbnails::is_thumbnail_extension(&item_extension(&path, &name)) {
                continue;
            }
            let bmp = request_item_bitmap(Some(thumbs), &path, &name, &entry, spec.thumb);
            if let Some(bmp) = bmp
                && bmp.source != reforge_shell::thumbnails::ImageSource::Icon
                && let Some(top) = grouped_picture_text_top(eff_mode, &bmp)
            {
                found.push((i, top));
            }
        }
        if found.is_empty() {
            return None;
        }
        let fitted = std::rc::Rc::new(grouped.with_picture_rows(&found));
        *self.grouped_grid.borrow_mut() = Some(fitted.clone());
        Some(fitted)
    }

    /// Compute vertical and horizontal scrollbar geometries for the list pane.
    /// Returns `(None, None)` when content fits, so nothing is drawn on the reference capture.
    pub fn scrollbar_geoms(
        &self,
        layout: Layout,
        sb_state: &crate::scrollbar::ScrollBarsState,
    ) -> (
        Option<crate::scrollbar::ThumbGeometry>,
        Option<crate::scrollbar::ThumbGeometry>,
    ) {
        use crate::scrollbar::{BarId, Orientation, compute_pane_tracks, compute_thumb_with};
        let (max_x, max_y, view_w, view_h) = self.scroll_bounds(layout);
        // The Gallery has its year scrubber instead of a scrollbar.
        if (max_x <= 0 && max_y <= 0) || self.is_gallery() {
            return (None, None);
        }
        // Stock's track runs from the top of the pane (beside the column headers) to the status bar.
        let top = HEADER_LINE_Y + 1;
        let (v_track, h_track) = compute_pane_tracks(
            layout.left,
            top,
            layout.right,
            layout.bottom,
            max_y > 0,
            max_x > 0
                && !(self.list_track_hidden && self.view_mode == crate::settings::ViewMode::List),
        );
        // Measured on stock (40 to 1000 rows): the thumb is `(track - 36) * V / (28 * rows + 6)`
        // long with V = 810 for a 832 px track (V is the track minus 22 px), within 1 px.
        let rows_basis = (self.view_mode == crate::settings::ViewMode::Details
            && !self.use_this_pc_tiles()
            && !self.is_home()
            && !self.is_grouped())
        .then(|| {
            let track_h = v_track.map_or(0, |t| t.h);
            (
                track_h - 22,
                self.listing.len() as i32 * crate::density::row_h() + 6,
            )
        });
        let v = v_track.and_then(|t| {
            compute_thumb_with(
                t,
                Orientation::Vertical,
                self.scroll_px,
                max_y,
                view_h,
                sb_state.is_expanded(BarId::ListV),
                rows_basis,
            )
        });
        let h = h_track.and_then(|t| {
            compute_thumb_with(
                t,
                Orientation::Horizontal,
                self.scroll_x,
                max_x,
                view_w,
                sb_state.is_expanded(BarId::ListH),
                None,
            )
        });
        (v, h)
    }

    pub fn set_scroll_y(&mut self, scroll_px: i32, layout: Layout) {
        self.last_layout = layout;
        let (_, my, _, _) = self.scroll_bounds(layout);
        let new_y = scroll_px.clamp(0, my);
        if new_y != self.scroll_px {
            self.last_scroll_dir = if new_y > self.scroll_px { 1 } else { -1 };
            self.scroll_px = new_y;
            self.note_thumb_scroll();
        }
    }

    pub fn set_scroll_x(&mut self, scroll_x: i32, layout: Layout) {
        self.last_layout = layout;
        let (mx, _, _, _) = self.scroll_bounds(layout);
        let new_x = scroll_x.clamp(0, mx);
        if new_x != self.scroll_x {
            self.last_scroll_dir = if new_x > self.scroll_x { 1 } else { -1 };
            self.scroll_x = new_x;
            self.note_thumb_scroll();
        }
    }

    fn note_thumb_scroll(&self) {
        if self.view_mode != crate::settings::ViewMode::Details
            && let Some(t) = &self.thumbs
        {
            t.prioritize_frame();
        }
    }

    pub fn set_view_mode(&mut self, mode: crate::settings::ViewMode, layout: Layout) {
        self.last_layout = layout;
        if self.this_pc.is_some() {
            self.this_pc_explicit_details = mode == crate::settings::ViewMode::Details;
        }
        if self.view_mode == mode {
            return;
        }
        self.view_mode = mode;
        self.invalidate_layout_caches();
        if let Some(t) = &self.thumbs {
            t.cancel_pending();
        }
        self.scroll_px = 0;
        self.scroll_x = 0;
        if let Some(i) = self.selection.focus {
            self.ensure_visible(i, layout);
        }
    }

    pub fn scroll_by(&mut self, delta_px: i32, layout: Layout) {
        self.last_layout = layout;
        if self.use_this_pc_tiles() || self.is_page() || self.is_grouped() {
            let max_y = self.max_scroll(layout);
            let new_y = (self.scroll_px + delta_px).clamp(0, max_y);
            if new_y != self.scroll_px {
                self.last_scroll_dir = if new_y > self.scroll_px { 1 } else { -1 };
                self.scroll_px = new_y;
                self.note_thumb_scroll();
            }
            return;
        }
        match self.view_mode {
            crate::settings::ViewMode::Details => {
                self.scroll_px = (self.scroll_px + delta_px).clamp(0, self.max_scroll(layout));
            }
            crate::settings::ViewMode::List => {
                let (mx, _) = self.grid(layout).max_scroll();
                let new_x = (self.scroll_x + delta_px).clamp(0, mx);
                if new_x != self.scroll_x {
                    self.last_scroll_dir = if new_x > self.scroll_x { 1 } else { -1 };
                    self.scroll_x = new_x;
                    self.note_thumb_scroll();
                }
            }
            _ => {
                let (_, my) = self.grid(layout).max_scroll();
                let new_y = (self.scroll_px + delta_px).clamp(0, my);
                if new_y != self.scroll_px {
                    self.last_scroll_dir = if new_y > self.scroll_px { 1 } else { -1 };
                    self.scroll_px = new_y;
                    self.note_thumb_scroll();
                }
            }
        }
    }

    pub fn clamp_scroll(&mut self, layout: Layout) {
        self.last_layout = layout;
        let (mx, my, _, _) = self.scroll_bounds(layout);
        self.scroll_x = self.scroll_x.clamp(0, mx);
        self.scroll_px = self.scroll_px.clamp(0, my);
    }

    /// Select row `i` and scroll just enough to show it.
    pub fn select(&mut self, i: usize, layout: Layout) {
        if self.listing.is_empty() {
            return;
        }
        let i = i.min(self.listing.len() - 1);
        self.selection.click(i, false, false);
        self.ensure_visible(i, layout);
    }

    fn ensure_visible(&mut self, i: usize, layout: Layout) {
        self.last_layout = layout;
        if self.use_this_pc_tiles() {
            let cols = crate::this_pc_view::columns_for_width(layout.right - layout.left);
            let (_, y0, _, y1) = crate::this_pc_view::tile_rect(layout.left, cols, i);
            let top = HEADER_LINE_Y + 1;
            if y0 - top < self.scroll_px {
                self.scroll_px = (y0 - top).max(0);
            } else if y1 - layout.bottom > self.scroll_px {
                self.scroll_px = y1 - layout.bottom;
            }
            self.clamp_scroll(layout);
            return;
        }
        if let Some(page) = self.page(layout) {
            if let Some((_, y0, _, y1)) = page.page_rect(i) {
                let top = page.content_top();
                if y0 - top < self.scroll_px {
                    self.scroll_px = (y0 - top).max(0);
                } else if y1 - layout.bottom > self.scroll_px {
                    self.scroll_px = y1 - layout.bottom;
                }
                self.clamp_scroll(layout);
            }
            return;
        }
        if self.view_mode == crate::settings::ViewMode::Details {
            let (_, _, _, view_h) = self.scroll_bounds(layout);
            let top = if self.is_grouped() {
                let Some(y) = self.grouped_details_layout().y_of_item(i) else {
                    return;
                };
                y
            } else {
                i as i32 * crate::density::row_h()
            };
            if top < self.scroll_px {
                self.scroll_px = top;
            } else if top + crate::density::row_h() > self.scroll_px + view_h {
                self.scroll_px = top + crate::density::row_h() - view_h;
            }
            self.clamp_scroll(layout);
            return;
        }
        if self.is_grouped() {
            let sy = self.grouped_grid(layout).ensure_visible(i, self.scroll_px);
            if sy != self.scroll_px {
                self.scroll_px = sy;
                self.note_thumb_scroll();
            }
            return;
        }
        let (sx, sy) = self
            .grid(layout)
            .ensure_visible(i, (self.scroll_x, self.scroll_px));
        if (sx, sy) != (self.scroll_x, self.scroll_px) {
            self.scroll_x = sx;
            self.scroll_px = sy;
            self.note_thumb_scroll();
        }
    }

    pub fn move_selection_with(&mut self, delta: i64, layout: Layout, ctrl: bool, shift: bool) {
        self.selection.step(delta, self.listing.len(), ctrl, shift);
        if let Some(i) = self.selection.focus {
            self.ensure_visible(i, layout);
        }
    }

    /// The items in the order a grouped list shows them (collapsed groups left out), `None` when
    /// the list shows them by row number.
    fn shown_order(&self, layout: Layout) -> Option<Vec<usize>> {
        if !self.is_grouped() || self.use_this_pc_tiles() || self.page(layout).is_some() {
            return None;
        }
        Some(if self.view_mode == crate::settings::ViewMode::Details {
            self.grouped_details_layout().visible_items()
        } else {
            self.grouped_grid(layout)
                .sections
                .iter()
                .filter(|s| !s.collapsed)
                .flat_map(|s| s.indices.iter().copied())
                .collect()
        })
    }

    /// `selection.click`, with a shift range taken in the order the list shows.
    fn click_as_shown(&mut self, row: usize, ctrl: bool, shift: bool, layout: Layout) {
        match shift.then(|| self.shown_order(layout)).flatten() {
            Some(order) => self.selection.click_shown(row, ctrl, &order),
            None => self.selection.click(row, ctrl, shift),
        }
    }

    pub fn move_selection_dir(
        &mut self,
        dir: crate::view_modes::NavDir,
        layout: Layout,
        ctrl: bool,
        shift: bool,
    ) {
        if self.use_this_pc_tiles() {
            let cols = crate::this_pc_view::columns_for_width(layout.right - layout.left);
            let collapsed = self
                .collapsed_groups
                .contains(crate::this_pc_view::GROUP_HEADER_KEY);
            let count = self.this_pc.as_ref().map_or(0, Vec::len);
            let Some(target) =
                crate::this_pc_view::step_grid(self.selection.focus, dir, cols, count, collapsed)
            else {
                self.selection.clear();
                return;
            };
            if ctrl && !shift {
                self.selection.focus = Some(target);
            } else {
                self.selection.click(target, ctrl, shift);
            }
            self.ensure_visible(target, layout);
            return;
        }
        if let Some(page) = self.page(layout) {
            let Some(target) = page.page_step(self.selection.focus, dir) else {
                self.selection.clear();
                return;
            };
            if ctrl && !shift {
                self.selection.focus = Some(target);
            } else {
                self.selection.click(target, ctrl, shift);
            }
            self.ensure_visible(target, layout);
            return;
        }
        if self.view_mode == crate::settings::ViewMode::Details {
            use crate::view_modes::NavDir;
            if self.is_grouped() {
                let order = self.grouped_details_layout().visible_items();
                if order.is_empty() {
                    self.selection.clear();
                    return;
                }
                let pos = self
                    .selection
                    .focus
                    .and_then(|c| order.iter().position(|&i| i == c))
                    .unwrap_or(0) as i64;
                let delta = match dir {
                    NavDir::Down => 1,
                    NavDir::Up => -1,
                    NavDir::PageDown => self.page_rows(layout),
                    NavDir::PageUp => -self.page_rows(layout),
                    NavDir::Home => i64::MIN + 1,
                    NavDir::End => i64::MAX,
                    NavDir::Left | NavDir::Right => return,
                };
                let next_pos = pos.saturating_add(delta).clamp(0, order.len() as i64 - 1) as usize;
                let target = order[next_pos];
                if ctrl && !shift {
                    self.selection.focus = Some(target);
                } else if shift {
                    self.selection.click_shown(target, ctrl, &order);
                } else {
                    self.selection.click(target, ctrl, false);
                }
                self.ensure_visible(target, layout);
                return;
            }
            let delta = match dir {
                NavDir::Down => 1,
                NavDir::Up => -1,
                NavDir::PageDown => self.page_rows(layout),
                NavDir::PageUp => -self.page_rows(layout),
                NavDir::Home => i64::MIN + 1,
                NavDir::End => i64::MAX,
                NavDir::Left | NavDir::Right => return,
            };
            self.move_selection_with(delta, layout, ctrl, shift);
            return;
        }
        if self.is_grouped() {
            let Some(target) = self.grouped_grid(layout).step(self.selection.focus, dir) else {
                self.selection.clear();
                return;
            };
            if ctrl && !shift {
                self.selection.focus = Some(target);
            } else {
                self.click_as_shown(target, ctrl, shift, layout);
            }
            self.ensure_visible(target, layout);
            return;
        }
        let Some(target) = self.grid(layout).step(self.selection.focus, dir) else {
            self.selection.clear();
            return;
        };
        if ctrl && !shift {
            self.selection.focus = Some(target);
        } else {
            self.selection.click(target, ctrl, shift);
        }
        self.ensure_visible(target, layout);
    }

    /// Is `(rx, ry)` on the check box of a row or on the header "select all" box? Returns the row
    /// for a row box and `Some(None)` for the header box.
    pub fn checkbox_at(&self, rx: i32, ry: i32, layout: Layout) -> Option<Option<usize>> {
        if !crate::density::checkboxes()
            || self.this_pc.is_some()
            || self.view_mode != crate::settings::ViewMode::Details
        {
            return None;
        }
        let vis = self.visible_columns_for(layout);
        let first = vis.first()?;
        let (sel_x, _) = crate::columns::selection_bounds_at(&vis, layout.left, self.scroll_x);
        let in_x = |left: i32| (left..left + crate::checkbox::SIZE + 6).contains(&rx);
        if (HEADER_LINE_Y + 1..ROWS_TOP - 5).contains(&ry) {
            return in_x(first.cell_left).then_some(None);
        }
        in_x(sel_x + crate::checkbox::PILL_INSET - 3)
            .then(|| self.item_at(rx.max(sel_x), ry, layout))
            .flatten()
            .map(Some)
    }

    /// Select every row, or clear the selection when everything is already selected.
    pub fn toggle_select_all(&mut self) {
        let len = self.listing.len();
        if len > 0 && self.selection.rows.len() == len {
            self.selection.clear();
        } else {
            self.selection.all(len);
        }
    }

    pub fn click_selection(&mut self, i: usize, layout: Layout, ctrl: bool, shift: bool) {
        self.group_focus = None;
        self.click_as_shown(i, ctrl, shift, layout);
        self.ensure_visible(i, layout);
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.selection
            .rows
            .iter()
            .map(|&i| PathBuf::from(self.full_path(i)))
            .collect()
    }

    fn selected_names(&self) -> BTreeSet<Vec<u16>> {
        self.selection
            .rows
            .iter()
            .map(|&i| self.listing.name_utf16(i).to_vec())
            .collect()
    }

    pub(crate) fn restore_selection(&mut self, names: BTreeSet<Vec<u16>>, focus: Option<Vec<u16>>) {
        self.selection.clear();
        for i in 0..self.listing.len() {
            if names.contains(self.listing.name_utf16(i)) {
                self.selection.rows.insert(i);
            }
            if focus.as_deref() == Some(self.listing.name_utf16(i)) {
                self.selection.focus = Some(i);
            }
        }
        self.selection.focus = self
            .selection
            .focus
            .or_else(|| self.selection.rows.first().copied());
        self.selection.reset_anchor();
    }

    /// Refresh preserves selected names, focus and scroll, even when indices move.
    pub fn refresh(&mut self, layout: Layout) -> std::io::Result<()> {
        let names = self.selected_names();
        let focus = self
            .selection
            .focus
            .map(|i| self.listing.name_utf16(i).to_vec());
        let scroll = (self.scroll_x, self.scroll_px);
        self.reload()?;
        self.restore_selection(names, focus);
        (self.scroll_x, self.scroll_px) = scroll;
        self.clamp_scroll(layout);
        Ok(())
    }

    /// Remember that `old` was renamed to `new` in this folder, so the next live refresh leaves the
    /// item in its row (stock does).
    pub fn note_rename(&mut self, old: &str, new: &str) {
        self.live_renames.push((old.to_owned(), new.to_owned()));
    }

    /// Keep a live folder in its displayed order unless the watcher lost events or reported
    /// a large change. Selection follows item identities in either path.
    pub fn refresh_live(
        &mut self,
        layout: Layout,
        changes: Option<Vec<reforge_shell::live::Change>>,
    ) -> std::io::Result<()> {
        use reforge_shell::live::{Change, MAX_INCREMENTAL, reconcile};
        if self.dir.is_empty()
            || self.search.is_some()
            || self.namespace.is_some()
            || self.col_filters.is_active()
        {
            return self.refresh(layout);
        }
        let fresh = reforge_shell::read_dir(&self.dir)?;
        let force_sort = changes.is_none();
        let mut changes = changes.unwrap_or_default();
        for (old, new) in std::mem::take(&mut self.live_renames) {
            let rename = Change::Renamed(old, new);
            if !changes.contains(&rename) {
                changes.push(rename);
            }
        }
        let fresh = crate::polish::prepare_folder_listing(self, fresh);
        let update = reconcile(&self.listing, &fresh, &changes);
        let resort = force_sort
            || self.pending_sort.is_some()
            || update.structural_changes > MAX_INCREMENTAL;
        let scroll = (self.scroll_x, self.scroll_px);
        self.selection
            .remap_live(&update.old_rows, update.listing.len());
        self.listing = update.listing;
        if resort {
            let names = self.selected_names();
            let focus = self
                .selection
                .focus
                .map(|i| self.listing.name_utf16(i).to_vec());
            let full = self.unfiltered_folder.take().unwrap_or(fresh);
            self.replace_folder_listing(full);
            self.restore_selection(names, focus);
        } else {
            self.pending_folder = None;
            self.pending_sort = None;
            self.localized_names = collect_localized_names(&self.dir, &self.listing);
            self.shell.reset_icons();
            if let Some(t) = &self.thumbs {
                t.cancel_pending();
            }
            self.icons = vec![None; self.listing.len()];
            self.invalidate_layout_caches();
        }
        (self.scroll_x, self.scroll_px) = scroll;
        self.clamp_scroll(layout);
        Ok(())
    }

    /// Clear cached entries when the watched folder no longer exists on disk so the view shows
    /// the empty-folder state cleanly. Returns true if any displayed state changed.
    pub fn clear_missing_folder(&mut self) -> bool {
        let had_content = !self.listing.is_empty()
            || self.unfiltered_folder.is_some()
            || self.col_unfiltered.is_some()
            || !self.selection.rows.is_empty()
            || self.selection.focus.is_some()
            || self.pending_sort.is_some()
            || !self.icons.is_empty()
            || !self.localized_names.is_empty();
        if !had_content {
            return false;
        }
        self.pending_sort = None;
        self.live_renames.clear();
        self.listing = Listing::default();
        self.unfiltered_folder = None;
        self.col_unfiltered = None;
        self.localized_names.clear();
        self.shell.reset_icons();
        if let Some(t) = &self.thumbs {
            t.cancel_pending();
        }
        self.icons.clear();
        self.selection.clear();
        self.scroll_px = 0;
        self.scroll_x = 0;
        self.invalidate_layout_caches();
        true
    }

    /// Select what an operation made here (pasted, created, renamed or restored items), focus the
    /// last of them and scroll to it. Items outside this folder are ignored.
    pub fn select_new(&mut self, paths: &[PathBuf], layout: Layout) {
        let dir = self.dir.trim_end_matches('\\').to_lowercase();
        let names: Vec<String> = paths
            .iter()
            .filter(|p| {
                p.parent().is_some_and(|d| {
                    d.to_string_lossy().trim_end_matches('\\').to_lowercase() == dir
                })
            })
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        if names.is_empty() {
            return;
        }
        let wide = |n: &str| -> Vec<u16> { n.encode_utf16().collect() };
        let set: BTreeSet<Vec<u16>> = names.iter().map(|n| wide(n)).collect();
        let focus = names.last().map(|n| wide(n));
        self.restore_selection(set, focus);
        if let Some(i) = self.selection.focus {
            self.ensure_visible(i, layout);
        }
    }

    pub fn select_paths(&mut self, paths: &[PathBuf], layout: Layout) {
        let names = paths
            .iter()
            .filter_map(|p| p.file_name())
            .map(|n| {
                use std::os::windows::ffi::OsStrExt;
                n.encode_wide().collect()
            })
            .collect();
        self.restore_selection(names, None);
        if let Some(i) = self.selection.focus {
            self.ensure_visible(i, layout);
        }
    }

    /// The columns in effect: a ZIP archive's own, or the user's.
    pub fn cols(&self) -> &[crate::settings::SavedColumn] {
        self.saved_columns
            .as_deref()
            .or(self.template_columns.as_deref())
            .unwrap_or(&self.columns)
    }

    pub fn cols_mut(&mut self) -> &mut Vec<crate::settings::SavedColumn> {
        // A folder without columns of its own gets a copy to edit. The defaults in `columns` stay
        // as they are, or the widths set in one folder would show up in every folder that has
        // no saved columns yet.
        if self.saved_columns.is_none() && self.template_columns.is_none() {
            self.saved_columns = Some(self.columns.clone());
        }
        match (&mut self.saved_columns, &mut self.template_columns) {
            (Some(own), _) => own,
            (None, Some(template)) => template,
            (None, None) => &mut self.columns,
        }
    }

    pub fn visible_columns(&self) -> Vec<crate::columns::VisibleColumn> {
        crate::columns::compute_visible_columns_at(
            self.cols(),
            self.last_layout.left,
            self.scroll_x,
        )
    }

    pub fn visible_columns_for(&self, layout: Layout) -> Vec<crate::columns::VisibleColumn> {
        crate::columns::compute_visible_columns_at(self.cols(), layout.left, self.scroll_x)
    }

    /// Build a lightweight in-memory preview target for the current selection. Never blocks on I/O.
    pub fn preview_target(&self, folder_name: String) -> crate::preview::win::PreviewTarget {
        use crate::preview::win::{PreviewTarget, SingleMeta};
        let count = self.selection.rows.len();
        if count == 0 {
            return PreviewTarget::Empty {
                folder_name,
                total_items: self.listing.len(),
            };
        }
        if count > 1 {
            let total_file_bytes: u64 = self
                .selection
                .rows
                .iter()
                .filter_map(|&i| {
                    let e = self.listing.entry(i);
                    (!e.is_dir()).then_some(e.size)
                })
                .sum();
            return PreviewTarget::Multi {
                count,
                total_file_bytes,
            };
        }
        let i = *self.selection.rows.first().unwrap();
        let e = *self.listing.entry(i);
        let name = self.listing.name(i);
        let path = self
            .namespace
            .as_ref()
            .and_then(|shell| shell.row(i).filesystem.clone())
            .unwrap_or_else(|| self.full_path(i));
        let icon = self.icons[i].flatten();
        let type_name = if let Some(drives) = &self.this_pc {
            drives.get(i).map(|d| d.kind.clone()).unwrap_or_default()
        } else if let Some(shell) = &self.namespace {
            shell.row(i).type_name.clone()
        } else {
            String::new()
        };
        PreviewTarget::Single(SingleMeta {
            path,
            name,
            is_dir: e.is_dir(),
            size: e.size,
            modified: e.modified,
            created: e.created,
            type_name,
            icon,
        })
    }

    /// Name cell in client coordinates for a native EDIT control.
    /// Names are one line in rows (Details, with the columns of a folder, This PC excluded): they
    /// are renamed in stock's bordered box that follows the text.
    pub fn is_row_list(&self) -> bool {
        self.view_mode == crate::settings::ViewMode::Details
            && self.this_pc.is_none()
            && !self.use_this_pc_tiles()
            && !self.is_home()
    }

    /// Where item `i` is drawn, in window coordinates `(left, top, right, bottom)`, when any part of
    /// it is inside the list area (for UI Automation and anything else that needs an item's place).
    pub fn item_window_rect(&self, i: usize, layout: Layout) -> Option<(i32, i32, i32, i32)> {
        if i >= self.listing.len() {
            return None;
        }
        let rect = if self.use_this_pc_tiles() {
            let cols = crate::this_pc_view::columns_for_width(layout.right - layout.left);
            let (x0, y0, x1, y1) = crate::this_pc_view::tile_rect(layout.left, cols, i);
            (x0, y0 - self.scroll_px, x1, y1 - self.scroll_px)
        } else if let Some(page) = self.page(layout) {
            let (x0, y0, x1, y1) = page.page_rect(i)?;
            (x0, y0 - self.scroll_px, x1, y1 - self.scroll_px)
        } else if self.view_mode != crate::settings::ViewMode::Details {
            if self.is_grouped() {
                let (x0, y0, x1, y1) = self.grouped_grid(layout).item_rect(i)?;
                (x0, y0 - self.scroll_px, x1, y1 - self.scroll_px)
            } else {
                let (x, y, w, h) = self
                    .grid(layout)
                    .rename_rect(i, (self.scroll_x, self.scroll_px));
                (x, y, x + w, y + h)
            }
        } else {
            let y = if self.is_grouped() {
                ROWS_TOP + self.grouped_details_layout().y_of_item(i)? - self.scroll_px
            } else {
                ROWS_TOP + i as i32 * crate::density::row_h() - self.scroll_px
            };
            (layout.left, y, layout.right, y + crate::density::row_h())
        };
        let top = crate::chrome::NAV_TOP_Y;
        (rect.2 > layout.left && rect.0 < layout.right && rect.3 > top && rect.1 < layout.bottom)
            .then_some(rect)
    }

    pub fn rename_target(&self) -> Option<RenameTarget> {
        if self.selection.rows.len() != 1 {
            return None;
        }
        self.rename_target_of(*self.selection.rows.first()?)
    }

    /// Move the focus (not the selection) to `row` and scroll to it, as Tab does in the rename box.
    pub fn focus_row(&mut self, row: usize, layout: Layout) {
        if row < self.listing.len() {
            self.selection.focus = Some(row);
            self.ensure_visible(row, layout);
        }
    }

    pub fn row_for_path(&self, path: &std::path::Path) -> Option<usize> {
        (0..self.listing.len()).find(|&i| self.full_path(i).as_str() == path.as_os_str())
    }

    /// The adjacent displayed item before committing, so a refresh cannot change its identity.
    pub fn rename_neighbor(&self, path: &std::path::Path, backwards: bool) -> Option<PathBuf> {
        let row = self.row_for_path(path)?;
        let order: Vec<_> = if self.is_grouped() {
            self.build_group_sections()
                .into_iter()
                .filter(|section| !self.collapsed_groups.contains(&section.key))
                .flat_map(|section| section.indices)
                .collect()
        } else {
            (0..self.listing.len()).collect()
        };
        let pos = order.iter().position(|&i| i == row)?;
        if order.len() < 2 {
            return None;
        }
        let offset = if backwards { order.len() - 1 } else { 1 };
        let next = order[(pos + offset) % order.len()];
        Some(PathBuf::from(self.full_path(next)))
    }

    /// Where the rename box of item `i` goes.
    pub fn rename_target_of(&self, i: usize) -> Option<RenameTarget> {
        if i >= self.listing.len() {
            return None;
        }
        if self.use_this_pc_tiles() {
            let cols = crate::this_pc_view::columns_for_width(
                self.last_layout.right - self.last_layout.left,
            );
            let (dx0, dy0, dx1, _dy1) =
                crate::this_pc_view::tile_rect(self.last_layout.left, cols, i);
            return Some((
                PathBuf::from(self.full_path(i)),
                self.listing.name(i),
                (
                    dx0 + crate::this_pc_view::TEXT_DX,
                    dy0 - self.scroll_px + crate::this_pc_view::NAME_DY,
                    (dx1 - dx0 - crate::this_pc_view::TEXT_DX - 8).max(40),
                    20,
                ),
            ));
        }
        if self.is_gallery() {
            // The name box sits along the bottom of the picture.
            let (dx0, _, dx1, dy1) = self.gallery_layout(self.last_layout).rect_of(i)?;
            return Some((
                PathBuf::from(self.full_path(i)),
                self.listing.name(i),
                (
                    dx0 + 4,
                    dy1 - self.scroll_px - 28,
                    (dx1 - dx0 - 8).max(40),
                    22,
                ),
            ));
        }
        if self.is_home() {
            let (dx0, dy0, dx1, _dy1) = self.home_layout(self.last_layout).rect_of(i)?;
            return Some((
                PathBuf::from(self.full_path(i)),
                self.listing.name(i),
                (
                    dx0 + 50,
                    dy0 - self.scroll_px + 6,
                    (dx1 - dx0 - 58).max(40),
                    22,
                ),
            ));
        }
        if self.view_mode != crate::settings::ViewMode::Details {
            let rect = if self.is_grouped() {
                self.grouped_grid(self.last_layout)
                    .rename_rect(i, self.scroll_px)?
            } else {
                self.grid(self.last_layout)
                    .rename_rect(i, (self.scroll_x, self.scroll_px))
            };
            return Some((PathBuf::from(self.full_path(i)), self.listing.name(i), rect));
        }
        let y = if self.is_grouped() {
            ROWS_TOP + self.grouped_details_layout().y_of_item(i)? - self.scroll_px
        } else {
            ROWS_TOP + i as i32 * crate::density::row_h() - self.scroll_px
        };
        let vis = self.visible_columns();
        let (rx, rw) =
            vis.iter()
                .find(|c| c.id == Column::Name)
                .map_or((NAME_X, DIVIDERS[0] - NAME_X), |c| {
                    (
                        c.text_x,
                        // Stock's box may grow past the Name column, up to the pane's edge.
                        (self.last_layout.right - c.text_x).max(1),
                    )
                });
        // The rectangle of the name text's own cell; `filework` builds stock's box around it
        // (a bordered box 4 px left of the text, 19 px tall, 3 px below the row's top).
        Some((
            PathBuf::from(self.full_path(i)),
            self.listing.name(i),
            (
                rx,
                y + crate::density::select_dy(),
                rw,
                crate::density::select_h(),
            ),
        ))
    }

    pub fn page_rows(&self, layout: Layout) -> i64 {
        ((layout.viewport_h() / crate::density::row_h()) - 1).max(1) as i64
    }

    /// The row under a point in reference coordinates (ignoring horizontal column bounds).
    #[allow(dead_code)]
    pub fn row_at(&self, y: i32) -> Option<usize> {
        if y < ROWS_TOP {
            return None;
        }
        let i = ((y - ROWS_TOP + self.scroll_px) / crate::density::row_h()) as usize;
        (i < self.listing.len()).then_some(i)
    }

    /// Item hit-test in reference coordinates, respecting mode geometry and column bounds.
    pub fn item_at(&self, rx: i32, ry: i32, layout: Layout) -> Option<usize> {
        if self.use_this_pc_tiles() {
            let collapsed = self
                .collapsed_groups
                .contains(crate::this_pc_view::GROUP_HEADER_KEY);
            let count = self.this_pc.as_ref().map_or(0, Vec::len);
            return crate::this_pc_view::tile_at(
                rx,
                ry,
                layout.left,
                layout.right,
                layout.bottom,
                self.scroll_px,
                count,
                collapsed,
            );
        }
        if let Some(page) = self.page(layout) {
            return page.page_item_at(rx, ry, layout.bottom, self.scroll_px);
        }
        if self.view_mode != crate::settings::ViewMode::Details {
            if self.is_grouped() {
                return self.grouped_grid(layout).item_at(rx, ry, self.scroll_px);
            }
            return self
                .grid(layout)
                .item_at(rx, ry, (self.scroll_x, self.scroll_px));
        }
        if ry < ROWS_TOP || rx < layout.left || rx >= layout.right || ry >= layout.bottom {
            return None;
        }
        let (sel_x, sel_w) = if self.this_pc.is_some() {
            let shift = layout.left - PANE_X - self.scroll_x;
            (SELECT_X + shift, SELECT_W)
        } else {
            crate::columns::selection_bounds_at(
                &self.visible_columns_for(layout),
                layout.left,
                self.scroll_x,
            )
        };
        if rx < sel_x || rx >= sel_x + sel_w {
            return None;
        }
        if self.is_grouped() {
            return self
                .grouped_details_layout()
                .row_at(ry - ROWS_TOP + self.scroll_px, crate::density::row_h());
        }
        let i = ((ry - ROWS_TOP + self.scroll_px) / crate::density::row_h()) as usize;
        (i < self.listing.len()).then_some(i)
    }

    /// The row whose Name column is under the point, but beside its icon and name. Stock treats
    /// that strip as empty space for a right click or a drag, while a left click still selects the
    /// row (measured 2026-12-24, docs/experiments/popup-frame-2026-12-24.md).
    pub fn name_blank_at(&self, rx: i32, ry: i32, layout: Layout) -> Option<usize> {
        if self.view_mode != crate::settings::ViewMode::Details
            || self.this_pc.is_some()
            || self.page(layout).is_some()
            || self.checkbox_at(rx, ry, layout).is_some()
        {
            return None;
        }
        let i = self.item_at(rx, ry, layout)?;
        let columns = self.visible_columns_for(layout);
        let at = columns.iter().position(|c| c.id == Column::Name)?;
        let column = &columns[at];
        // A row starts a little left of its first column.
        if (at > 0 && rx < column.cell_left) || rx >= column.divider_x {
            return None;
        }
        let name = self.listing.name(i);
        let label = self.text.fit_end_ellipsis(
            self.row_label(&name, self.listing.entry(i).is_dir()),
            column.divider_x - column.text_x - TEXT_PAD,
        );
        let left = column.icon_x.unwrap_or(column.text_x) - 1;
        let right = column.text_x + self.text.width(&label) + 2;
        (rx < left || rx >= right).then_some(i)
    }

    /// The text a Details row shows for the file or folder called `name`.
    fn row_label<'a>(&'a self, name: &'a str, is_dir: bool) -> &'a str {
        if is_dir && self.namespace.is_none() {
            self.localized_names.get(name).map_or_else(
                || crate::polish::display_name(name, true, self.visibility.extensions),
                String::as_str,
            )
        } else {
            crate::polish::display_name(
                name,
                is_dir,
                self.visibility.extensions || self.namespace.is_some(),
            )
        }
    }

    /// O(1), zero-allocation hover hit-test for the list pane (rows, icon cells, and column headers).
    pub fn hover_at(
        &self,
        rx: i32,
        ry: i32,
        layout: Layout,
    ) -> Option<(crate::hover::HoverTarget, crate::hover::DirtyRect)> {
        use crate::hover::HoverTarget;
        if rx < layout.left || rx >= layout.right || ry < HEADER_LINE_Y || ry >= layout.bottom {
            return None;
        }
        if self.use_this_pc_tiles() {
            let collapsed = self
                .collapsed_groups
                .contains(crate::this_pc_view::GROUP_HEADER_KEY);
            let count = self.this_pc.as_ref().map_or(0, Vec::len);
            let i = crate::this_pc_view::tile_at(
                rx,
                ry,
                layout.left,
                layout.right,
                layout.bottom,
                self.scroll_px,
                count,
                collapsed,
            )?;
            let cols = crate::this_pc_view::columns_for_width(layout.right - layout.left);
            let (dx0, dy0, dx1, dy1) = crate::this_pc_view::tile_rect(layout.left, cols, i);
            let r = (
                dx0.max(layout.left),
                (dy0 - self.scroll_px).max(HEADER_LINE_Y + 1),
                dx1.min(layout.right),
                (dy1 - self.scroll_px).min(layout.bottom),
            );
            return (r.0 < r.2 && r.1 < r.3).then_some((HoverTarget::ListItem(i), r));
        }
        if let Some(page) = self.page(layout) {
            let i = page.page_item_at(rx, ry, layout.bottom, self.scroll_px)?;
            let (dx0, dy0, dx1, dy1) = page.page_rect(i)?;
            let r = (
                dx0.max(layout.left),
                (dy0 - self.scroll_px).max(page.content_top()),
                dx1.min(layout.right),
                (dy1 - self.scroll_px).min(layout.bottom),
            );
            return (r.0 < r.2 && r.1 < r.3).then_some((HoverTarget::ListItem(i), r));
        }
        if self.view_mode != crate::settings::ViewMode::Details {
            if self.is_grouped() {
                let gg = self.grouped_grid(layout);
                let i = gg.item_at(rx, ry, self.scroll_px)?;
                let (dx0, dy0, dx1, dy1) = gg.item_rect(i)?;
                let r = if self.view_mode == crate::settings::ViewMode::Content {
                    crate::view_modes::content_hover_dirty_rect(
                        (dx0, dy0 - self.scroll_px, dx1, dy1 - self.scroll_px),
                        layout.left,
                        layout.right,
                        layout.bottom,
                        crate::view_modes::ITEMS_TOP,
                    )
                } else {
                    (
                        dx0.max(layout.left),
                        (dy0 - self.scroll_px).max(crate::view_modes::ITEMS_TOP),
                        dx1.min(layout.right),
                        (dy1 - self.scroll_px).min(layout.bottom),
                    )
                };
                return (r.0 < r.2 && r.1 < r.3).then_some((HoverTarget::ListItem(i), r));
            }
            let grid = self.grid(layout);
            let i = grid.item_at(rx, ry, (self.scroll_x, self.scroll_px))?;
            let (dx0, dy0, dx1, dy1) = grid.item_rect(i);
            let r = if self.view_mode == crate::settings::ViewMode::Content {
                crate::view_modes::content_hover_dirty_rect(
                    (
                        dx0 - self.scroll_x,
                        dy0 - self.scroll_px,
                        dx1 - self.scroll_x,
                        dy1 - self.scroll_px,
                    ),
                    layout.left,
                    layout.right,
                    layout.bottom,
                    crate::view_modes::ITEMS_TOP - 1,
                )
            } else {
                (
                    (dx0 - self.scroll_x).max(layout.left),
                    (dy0 - self.scroll_px).max(crate::view_modes::ITEMS_TOP),
                    (dx1 - self.scroll_x).min(layout.right),
                    (dy1 - self.scroll_px).min(layout.bottom),
                )
            };
            return (r.0 < r.2 && r.1 < r.3).then_some((HoverTarget::ListItem(i), r));
        }

        // Column headers in Details mode.
        if (HEADER_LINE_Y + 1..HEADER_LINE_Y + 26).contains(&ry) {
            if self.this_pc.is_some() {
                let shift = layout.left - PANE_X - self.scroll_x;
                for idx in 0..4usize {
                    let left = if idx == 0 {
                        layout.left
                    } else {
                        (DIVIDERS[idx - 1] + 1 + shift).max(layout.left)
                    };
                    let right = (DIVIDERS[idx] + shift).min(layout.right);
                    if left < right && rx >= left && rx <= right {
                        return Some((
                            HoverTarget::ColumnHeader(idx),
                            (left, HEADER_LINE_Y + 1, right, HEADER_LINE_Y + 26),
                        ));
                    }
                }
                return None;
            }
            let first_cell_left = layout.left + (COLUMN_LEFT[0] - PANE_X) - self.scroll_x;
            let mut prev_divider: Option<i32> = None;
            let mut vis_idx = 0usize;
            for spec in self.cols() {
                if !spec.visible {
                    continue;
                }
                let width = spec.width.max(crate::settings::MIN_COLUMN_WIDTH);
                let (cell_left, divider_x) = match prev_divider {
                    None => (layout.left, first_cell_left + width),
                    Some(prev) => ((prev + 1).max(layout.left), prev + width),
                };
                let cell_right = divider_x.min(layout.right);
                if cell_left < cell_right && rx >= cell_left && rx <= divider_x {
                    return Some((
                        HoverTarget::ColumnHeader(vis_idx),
                        (cell_left, HEADER_LINE_Y + 1, cell_right, HEADER_LINE_Y + 26),
                    ));
                }
                prev_divider = Some(divider_x);
                vis_idx += 1;
            }
            return None;
        }

        // Details rows.
        if ry < ROWS_TOP || self.listing.is_empty() {
            return None;
        }
        if self.is_grouped() {
            let gl = self.grouped_details_layout();
            if let Some(hi) = gl.header_index_at(ry - ROWS_TOP + self.scroll_px) {
                let top = ROWS_TOP + gl.headers[hi].y - self.scroll_px;
                let r = (
                    layout.left,
                    top.max(ROWS_TOP),
                    layout.right,
                    (top + gl.headers[hi].h).min(layout.bottom),
                );
                return (r.0 < r.2 && r.1 < r.3).then_some((HoverTarget::GroupHeader(hi), r));
            }
        }
        let (sel_x, sel_w) = self.details_selection_bounds_fast(layout);
        if rx < sel_x || rx >= sel_x + sel_w {
            return None;
        }
        let (i, y) = if self.is_grouped() {
            let gl = self.grouped_details_layout();
            let doc_y = ry - ROWS_TOP + self.scroll_px;
            let idx = gl.row_at(doc_y, crate::density::row_h())?;
            let row_y = ROWS_TOP + gl.y_of_item(idx)? - self.scroll_px;
            (idx, row_y)
        } else {
            let i = ((ry - ROWS_TOP + self.scroll_px) / crate::density::row_h()) as usize;
            if i >= self.listing.len() {
                return None;
            }
            (
                i,
                ROWS_TOP + i as i32 * crate::density::row_h() - self.scroll_px,
            )
        };
        let r = (
            sel_x.max(layout.left),
            y.max(ROWS_TOP),
            (sel_x + sel_w).min(layout.right),
            (y + crate::density::row_h()).min(layout.bottom),
        );
        (r.0 < r.2 && r.1 < r.3).then_some((HoverTarget::ListItem(i), r))
    }

    /// Zero-allocation computation of Details row `(sel_x, sel_w)` matching `columns::selection_bounds_at`.
    fn details_selection_bounds_fast(&self, layout: Layout) -> (i32, i32) {
        if self.this_pc.is_some() {
            let shift = layout.left - PANE_X - self.scroll_x;
            return (SELECT_X + shift, SELECT_W);
        }
        let select_left = layout.left + (SELECT_X - PANE_X) - self.scroll_x;
        let first_cell_left = layout.left + (COLUMN_LEFT[0] - PANE_X) - self.scroll_x;
        let mut prev_divider: Option<i32> = None;
        for spec in self.cols() {
            if !spec.visible {
                continue;
            }
            let width = spec.width.max(crate::settings::MIN_COLUMN_WIDTH);
            prev_divider = Some(match prev_divider {
                None => first_cell_left + width,
                Some(prev) => prev + width,
            });
        }
        let right = prev_divider
            .map_or(select_left + 598, |d| d - 3)
            .max(select_left + 40);
        (select_left, right - select_left)
    }

    pub fn scroll_offset(&self) -> (i32, i32) {
        (self.scroll_x, self.scroll_px)
    }

    pub fn pane_content_clip(&self, layout: Layout) -> (i32, i32, i32, i32) {
        let top = if self.is_gallery() {
            crate::gallery_view::LIST_TOP
        } else if self.use_this_pc_tiles() || self.is_home() {
            HEADER_LINE_Y + 1
        } else if self.view_mode == crate::settings::ViewMode::Details {
            ROWS_TOP
        } else {
            crate::view_modes::ITEMS_TOP
        };
        (layout.left, top, layout.right, layout.bottom)
    }

    /// Indices of all items whose hit rectangle intersects `doc_rect` `(x0, y0, x1, y1)`.
    pub fn items_in_doc_rect(&self, doc_rect: (i32, i32, i32, i32), layout: Layout) -> Vec<usize> {
        if self.use_this_pc_tiles() {
            let collapsed = self
                .collapsed_groups
                .contains(crate::this_pc_view::GROUP_HEADER_KEY);
            let count = self.this_pc.as_ref().map_or(0, Vec::len);
            return crate::this_pc_view::tiles_in_doc_rect(
                doc_rect,
                layout.left,
                layout.right,
                count,
                collapsed,
            );
        }
        if let Some(page) = self.page(layout) {
            return page.page_items_in(doc_rect);
        }
        if self.view_mode != crate::settings::ViewMode::Details {
            if self.is_grouped() {
                return self.grouped_grid(layout).items_in_doc_rect(doc_rect);
            }
            return self.grid(layout).items_in_doc_rect(doc_rect);
        }
        if self.listing.is_empty() {
            return Vec::new();
        }
        let (sel_x, sel_w) = if self.this_pc.is_some() {
            let shift = layout.left - PANE_X;
            (SELECT_X + shift, SELECT_W)
        } else {
            crate::columns::selection_bounds_at(
                &crate::columns::compute_visible_columns_at(self.cols(), layout.left, 0),
                layout.left,
                0,
            )
        };
        if doc_rect.2 <= sel_x || doc_rect.0 >= sel_x + sel_w || doc_rect.3 <= ROWS_TOP {
            return Vec::new();
        }
        if self.is_grouped() {
            let gl = self.grouped_details_layout();
            let d0 = doc_rect.1 - ROWS_TOP;
            let d1 = doc_rect.3 - ROWS_TOP;
            return gl
                .rows
                .iter()
                .filter(|r| r.y < d1 && r.y + crate::density::row_h() > d0)
                .map(|r| r.item_idx)
                .collect();
        }
        let first = ((doc_rect.1 - ROWS_TOP).max(0) / crate::density::row_h()) as usize;
        let last = ((doc_rect.3 - 1 - ROWS_TOP).max(0) / crate::density::row_h()) as usize;
        if first >= self.listing.len() {
            return Vec::new();
        }
        (first..=last.min(self.listing.len() - 1)).collect()
    }

    pub fn apply_marquee(&mut self, rb: &crate::selection_ui::RubberBand, layout: Layout) {
        let hits = self.items_in_doc_rect(rb.doc_rect(), layout);
        // Keep the existing focus row (or default to row 0 like stock's initial focus outline).
        if !self.listing.is_empty() && !self.selection.focus.is_some_and(|i| i < self.listing.len())
        {
            self.selection.focus = Some(0);
        }
        self.selection.rows = rb.pre_rows().clone();
        self.selection.rows.extend(hits);
        self.selection.reset_anchor();
    }

    /// The column header under a point in reference coordinates.
    pub fn column_at(&self, x: i32, y: i32) -> Option<Column> {
        if self.use_this_pc_tiles()
            || self.is_home()
            || self.view_mode != crate::settings::ViewMode::Details
        {
            return None;
        }
        if x < self.last_layout.left || x >= self.last_layout.right {
            return None;
        }
        if self.this_pc.is_some() {
            if !(HEADER_LINE_Y..ROWS_TOP - 5).contains(&y) {
                return None;
            }
            let shift = self.last_layout.left - PANE_X - self.scroll_x;
            return [Column::Name, Column::Modified, Column::Type, Column::Size]
                .into_iter()
                .find(|c| {
                    let idx = default_column_index(*c).unwrap_or(0);
                    x > COLUMN_LEFT[idx] + shift - 24 && x <= DIVIDERS[idx] + shift
                });
        }
        let vis = self.visible_columns();
        crate::columns::column_at_pane(&vis, self.last_layout.left, x, y)
    }

    pub fn divider_at(&self, x: i32, y: i32) -> Option<Column> {
        if self.use_this_pc_tiles()
            || self.is_home()
            || self.view_mode != crate::settings::ViewMode::Details
            || self.this_pc.is_some()
        {
            return None;
        }
        if x < self.last_layout.left || x >= self.last_layout.right {
            return None;
        }
        let vis = self.visible_columns();
        crate::columns::divider_at(&vis, x, y).map(|idx| vis[idx].id)
    }

    pub fn supports_column_filter(&self) -> bool {
        self.view_mode == crate::settings::ViewMode::Details
            && self.this_pc.is_none()
            && self.search.is_none()
            && self.namespace.is_none()
    }

    pub fn filter_arrow_at(&self, x: i32, y: i32) -> Option<Column> {
        if !self.supports_column_filter() {
            return None;
        }
        if x < self.last_layout.left || x >= self.last_layout.right {
            return None;
        }
        let vis = self.visible_columns();
        crate::columns::filter_arrow_at(&vis, self.last_layout.left, x, y)
    }

    pub fn clear_column_filters(&mut self) {
        self.col_filters.clear();
        self.col_unfiltered = None;
        self.filter_open_col = None;
    }

    /// Build non-empty filter buckets for `col` from the folder's unfiltered entries.
    pub fn filter_buckets_for(&mut self, col: Column) -> Vec<crate::col_filter::FilterBucket> {
        let items = if let Some(src) = self.col_unfiltered.take() {
            let items = self.build_filter_items(&src, &[col]);
            self.col_unfiltered = Some(src);
            items
        } else {
            let src = std::mem::take(&mut self.listing);
            let items = self.build_filter_items(&src, &[col]);
            self.listing = src;
            items
        };
        let today = reforge_shell::today_ymd();
        crate::col_filter::build_buckets(col, &items, today, reforge_shell::local_ymd)
    }

    /// Toggle one bucket key on `col` and immediately re-filter without re-reading disk.
    pub fn toggle_column_filter(&mut self, col: Column, key: &str, layout: Layout) {
        let names = self.selected_names();
        let focus = self
            .selection
            .focus
            .map(|i| self.listing.name_utf16(i).to_vec());
        self.col_filters.toggle(col, key);
        self.rebuild_filtered_listing();
        self.restore_selection(names, focus);
        if !self.listing.is_empty() && !self.selection.focus.is_some_and(|i| i < self.listing.len())
        {
            self.selection.focus = Some(0);
            self.selection.reset_anchor();
        }
        self.clamp_scroll(layout);
    }

    fn rebuild_filtered_listing(&mut self) {
        if !self.col_filters.is_active() {
            if let Some(full) = self.col_unfiltered.take() {
                self.listing = full;
            }
        } else {
            let full = self
                .col_unfiltered
                .take()
                .unwrap_or_else(|| std::mem::take(&mut self.listing));
            let active_cols = self.col_filters.active_columns();
            let items = self.build_filter_items(&full, &active_cols);
            let col_filters = std::mem::take(&mut self.col_filters);
            let today = reforge_shell::today_ymd();
            let mut filtered = Listing::default();
            for (i, item) in items.iter().enumerate() {
                let keep = col_filters.matches(|col| {
                    let mut col_item = item.clone();
                    if active_cols.len() > 1
                        && !matches!(
                            col,
                            Column::Name
                                | Column::Modified
                                | Column::Created
                                | Column::Accessed
                                | Column::Type
                                | Column::Size
                        )
                    {
                        col_item.text = self.fallback_filter_text(&full, i, col);
                    }
                    crate::col_filter::item_bucket_key(
                        col,
                        &col_item,
                        today,
                        reforge_shell::local_ymd,
                    )
                });
                if keep {
                    let e = full.entry(i);
                    filtered.push_with_times(
                        full.name_utf16(i),
                        e.attrs,
                        e.size,
                        e.modified,
                        e.created,
                        e.accessed,
                    );
                }
            }
            self.col_filters = col_filters;
            self.col_unfiltered = Some(full);
            self.listing = filtered;
        }
        self.icons = vec![None; self.listing.len()];
        if self.col_filters.is_active()
            && !self.listing.is_empty()
            && !self.selection.focus.is_some_and(|i| i < self.listing.len())
        {
            self.selection.focus = Some(0);
            self.selection.reset_anchor();
        }
        self.invalidate_layout_caches();
    }

    fn build_filter_items(
        &mut self,
        listing: &Listing,
        cols: &[Column],
    ) -> Vec<crate::col_filter::FilterItem> {
        let need_type = cols.contains(&Column::Type);
        let fallback_col = cols.iter().copied().find(|&c| {
            !matches!(
                c,
                Column::Name
                    | Column::Modified
                    | Column::Created
                    | Column::Accessed
                    | Column::Type
                    | Column::Size
            )
        });
        let mut type_cache: HashMap<String, String> = HashMap::new();
        let mut out = Vec::with_capacity(listing.len());
        for i in 0..listing.len() {
            let e = *listing.entry(i);
            let is_dir = e.is_dir();
            let name = listing.name(i);
            let type_name = if need_type {
                let cache_key = if is_dir {
                    "\u{1}dir".to_string()
                } else {
                    name.rsplit_once('.')
                        .map(|(_, ext)| ext.to_lowercase())
                        .unwrap_or_default()
                };
                if let Some(cached) = type_cache.get(&cache_key) {
                    cached.clone()
                } else {
                    let label = self.shell.type_name(&name, is_dir);
                    type_cache.insert(cache_key, label.clone());
                    label
                }
            } else {
                String::new()
            };
            let text = fallback_col
                .map(|c| self.fallback_filter_text(listing, i, c))
                .unwrap_or_default();
            out.push(crate::col_filter::FilterItem {
                name,
                is_dir,
                has_size: !is_dir,
                size: e.size,
                modified: e.modified,
                created: e.created,
                accessed: e.accessed,
                type_name,
                text,
            });
        }
        out
    }

    fn fallback_filter_text(&mut self, listing: &Listing, i: usize, col: Column) -> String {
        let e = *listing.entry(i);
        let name = listing.name(i);
        match col {
            Column::Attributes => crate::columns::format_attributes(e.attrs),
            Column::Extension => crate::columns::format_extension(&name, e.is_dir()),
            Column::Date => reforge_shell::date_time(e.modified),
            _ => {
                let Some(property) = col.property() else {
                    return String::new();
                };
                if e.is_dir() || self.dir.is_empty() {
                    return String::new();
                }
                let path = format!("{}{}", self.dir, name);
                self.shell
                    .prop_texts(&path, e.modified, &[property])
                    .pop()
                    .flatten()
                    .unwrap_or_default()
            }
        }
    }

    /// Auto-fit `col` width to its header label and widest visible row text.
    pub fn auto_fit_column(&mut self, col: Column, layout: Layout) {
        if self.this_pc.is_some() {
            return;
        }
        let header_label = if col == Column::Type && self.search.is_some() {
            "Ordner"
        } else {
            col.label()
        };
        let mut needed = self.text.width(header_label) + 18;
        let first = (self.scroll_px / crate::density::row_h()).max(0) as usize;
        let mut y = ROWS_TOP - self.scroll_px % crate::density::row_h();
        let mut i = first;
        let vis = self.visible_columns();
        let is_first_name =
            col == Column::Name && vis.first().is_some_and(|c| c.id == Column::Name);
        while y < layout.bottom && i < self.listing.len() {
            let cell_text = self.column_cell_text(i, col);
            let w = self.text.width(&cell_text);
            let pad = if col == Column::Name {
                if is_first_name {
                    15 + TEXT_PAD
                } else {
                    27 + TEXT_PAD
                }
            } else {
                7 + TEXT_PAD + 4
            };
            needed = needed.max(w + pad);
            y += crate::density::row_h();
            i += 1;
        }
        crate::columns::set_column_width(self.cols_mut(), col, needed);
    }

    fn column_cell_text(&mut self, i: usize, col: Column) -> String {
        let e = *self.listing.entry(i);
        let name = self.listing.name(i);
        match col {
            Column::Name => self.display_label(&name, e.is_dir()).to_owned(),
            Column::Modified => reforge_shell::date_time(e.modified),
            Column::Type => {
                if let Some(s) = &self.search {
                    let rel = s.dirs[s.folder_ids[i] as usize].rel_dir.as_str();
                    if rel.is_empty() {
                        ".".to_string()
                    } else {
                        rel.to_string()
                    }
                } else {
                    self.shell.type_name(&name, e.is_dir())
                }
            }
            Column::Size => {
                if e.is_dir() || !self.has_size(i) {
                    String::new()
                } else {
                    self.format_item_size(e.size)
                }
            }
            Column::Created => reforge_shell::date_time(e.created),
            Column::Accessed => reforge_shell::date_time(e.accessed),
            Column::Attributes => crate::columns::format_attributes(e.attrs),
            Column::Extension => crate::columns::format_extension(&name, e.is_dir()),
            Column::Shell(_) => self.shell_detail(i, col),
            Column::RecycleOrigin | Column::RecycleSize | Column::RecycleType => {
                self.archive_detail(i, col)
            }
            Column::RecycleDeleted => reforge_shell::date_time(e.accessed),
            Column::Date
            | Column::Tags
            | Column::TrackNumber
            | Column::Title
            | Column::Artists
            | Column::Album
            | Column::Dimensions
            | Column::Authors
            | Column::Duration => self.property_cell(i, col),
        }
    }

    /// The text of a template column of row `i`: the shell's own property text, read in the
    /// background (empty until it arrives; the date falls back to the modification time).
    fn property_cell(&mut self, i: usize, col: Column) -> String {
        let Some(property) = col.property() else {
            return String::new();
        };
        let e = *self.listing.entry(i);
        let modified = || reforge_shell::date_time(e.modified);
        if e.is_dir() || self.namespace.is_some() || self.search.is_some() {
            return if col == Column::Date {
                modified()
            } else {
                String::new()
            };
        }
        let path = self.full_path(i);
        let text = self
            .shell
            .prop_texts(&path, e.modified, &[property])
            .pop()
            .flatten();
        match (text, col) {
            (Some(text), _) => text,
            (None, Column::Date) => modified(),
            (None, _) => String::new(),
        }
    }

    /// Whether row `i` has a size to show. A namespace item without one (a library, a printer, an
    /// app) leaves the cell empty instead of "0 Bytes".
    fn has_size(&self, i: usize) -> bool {
        self.namespace.as_ref().is_none_or(|ns| ns.row(i).has_size)
    }

    /// The text of one of the shell folder's own columns for row `i`, as the folder reports it.
    fn shell_detail(&self, i: usize, col: Column) -> String {
        let Some(property) = col.shell_info().map(|c| c.property) else {
            return String::new();
        };
        let Some(ns) = &self.namespace else {
            return String::new();
        };
        ns.data
            .columns
            .iter()
            .position(|c| c.property == property)
            .and_then(|index| ns.row(i).details.get(index).cloned())
            .unwrap_or_default()
    }

    /// The text of a Recycle Bin column of row `i`.
    fn archive_detail(&self, i: usize, col: Column) -> String {
        let index = match col {
            Column::RecycleOrigin => 0,
            Column::RecycleType => 1,
            _ => 2,
        };
        self.namespace
            .as_ref()
            .and_then(|ns| ns.row(i).details.get(index).cloned())
            .unwrap_or_default()
    }

    /// Default direction when clicking a new column header or choosing it from Sort.
    pub fn default_sort_ascending(column: Column) -> bool {
        column_sort_key(column).default_ascending()
    }

    pub fn sort_by(&mut self, column: Column) {
        let ascending = if self.sort.0 == column {
            !self.sort.1
        } else {
            Self::default_sort_ascending(column)
        };
        self.set_sort(column, ascending);
    }

    pub fn set_sort(&mut self, column: Column, ascending: bool) {
        self.pending_sort = None;
        if self.sort_namespace(column, ascending) {
            return;
        }
        if self.this_pc.is_some() {
            return;
        }
        self.sort = (column, ascending);
        if self.search.is_some() {
            self.sort_search(column, ascending);
            return;
        }
        if self.start_property_sort() {
            return;
        }
        let keep = self.selected_names();
        let focus = self
            .selection
            .focus
            .map(|i| self.listing.name_utf16(i).to_vec());
        if let Some(mut full) = self.col_unfiltered.take() {
            sort_folder_listing(
                &mut self.shell,
                &mut full,
                column,
                ascending,
                &self.localized_names,
            );
            self.col_unfiltered = Some(full);
            self.rebuild_filtered_listing();
        } else {
            sort_folder_listing(
                &mut self.shell,
                &mut self.listing,
                column,
                ascending,
                &self.localized_names,
            );
            self.icons = vec![None; self.listing.len()];
            self.invalidate_layout_caches();
        }
        self.restore_selection(keep, focus);
    }

    /// Read all rows, including those outside the viewport. The worker sorts a private
    /// snapshot. Replacing its receiver cancels it on navigation, refresh or another sort.
    fn start_property_sort(&mut self) -> bool {
        let (col, ascending) = self.sort;
        let Some(key) = col.property().filter(|_| col != Column::Date) else {
            return false;
        };
        if self.listing.is_empty() && self.col_unfiltered.as_ref().is_none_or(|l| l.is_empty())
            || !self.cols().iter().any(|c| c.id == col)
        {
            return false;
        }
        let mut listing = self
            .col_unfiltered
            .as_ref()
            .unwrap_or(&self.listing)
            .clone();
        let dir = self.dir.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let token = Arc::new(());
        let live = Arc::downgrade(&token);
        let notify = crate::window::icon_notifier();
        let worker = std::thread::Builder::new()
            .name("explorer-property-sort".into())
            .spawn(move || {
                let Ok(_com) = reforge_shell::ops::Apartment::new() else {
                    return;
                };
                // Both sorts are stable. Establish the natural name tie order first, then
                // sort by property using the shell's numeric-aware label comparator.
                listing.sort(SortKey::Name, ascending);
                let mut labels = Vec::with_capacity(listing.len());
                for i in 0..listing.len() {
                    if live.upgrade().is_none() {
                        return;
                    }
                    let value = if listing.entry(i).is_dir() {
                        None
                    } else {
                        reforge_win::item_props::property_texts(
                            &format!("{dir}{}", listing.name(i)),
                            &[key],
                        )
                        .pop()
                        .flatten()
                    };
                    labels.push(value.unwrap_or_default());
                }
                let mut tags: Vec<_> = (0..listing.len() as u32).collect();
                listing.sort_with_tags(SortKey::Name, ascending, &mut tags, Some(&labels));
                if tx.send(listing).is_ok() {
                    notify();
                }
            });
        if worker.is_err() {
            return false;
        }
        self.pending_sort = Some(PropertySort { rx, _token: token });
        true
    }

    pub(crate) fn poll_property_sort(&mut self) {
        let Some(pending) = &self.pending_sort else {
            return;
        };
        let listing = match pending.rx.try_recv() {
            Ok(listing) => listing,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => {
                self.pending_sort = None;
                return;
            }
        };
        self.pending_sort = None;
        let keep = self.selected_names();
        let focus = self
            .selection
            .focus
            .map(|i| self.listing.name_utf16(i).to_vec());
        if self.col_filters.is_active() {
            self.col_unfiltered = Some(listing);
            self.rebuild_filtered_listing();
        } else {
            self.listing = listing;
            self.icons.fill(None);
            self.invalidate_layout_caches();
        }
        self.restore_selection(keep, focus);
    }

    fn sort_search(&mut self, column: Column, ascending: bool) {
        let Some(s) = &mut self.search else {
            return;
        };
        let selected_paths: BTreeSet<String> = self
            .selection
            .rows
            .iter()
            .map(|&i| {
                let dir = &s.dirs[s.folder_ids[i] as usize].full_dir;
                format!("{dir}{}", self.listing.name(i))
            })
            .collect();
        let focus_path = self.selection.focus.map(|i| {
            let dir = &s.dirs[s.folder_ids[i] as usize].full_dir;
            format!("{dir}{}", self.listing.name(i))
        });
        let rel_dirs: Vec<String> = if column == Column::Type {
            s.dirs.iter().map(|d| d.rel_dir.clone()).collect()
        } else {
            Vec::new()
        };
        self.listing.sort_search(
            column_sort_key(column),
            ascending,
            &mut s.folder_ids,
            (column == Column::Type).then_some(rel_dirs.as_slice()),
        );
        s.dirty_sort = false;
        s.last_sort = Some(std::time::Instant::now());
        self.icons = vec![None; self.listing.len()];
        self.grid.take();
        self.grouped_details.take();
        self.grouped_grid.take();
        self.home_layout.take();
        self.gallery_layout.take();
        self.selection.clear();
        if selected_paths.is_empty() && focus_path.is_none() {
            return;
        }
        for i in 0..self.listing.len() {
            let dir = &s.dirs[s.folder_ids[i] as usize].full_dir;
            let fp = format!("{dir}{}", self.listing.name(i));
            if selected_paths.contains(&fp) {
                self.selection.rows.insert(i);
            }
            if focus_path.as_deref() == Some(fp.as_str()) {
                self.selection.focus = Some(i);
            }
        }
        self.selection.focus = self
            .selection
            .focus
            .or_else(|| self.selection.rows.first().copied());
        self.selection.reset_anchor();
    }

    pub fn open_selected(&self) -> Option<Open> {
        // The focused item if it is selected, else the first selected one (after a marquee).
        let rows = &self.selection.rows;
        let i = self
            .selection
            .focus
            .filter(|i| rows.contains(i))
            .or_else(|| rows.first().copied())?;
        let path = self.full_path(i);
        Some(if self.listing.entry(i).is_dir() {
            Open::Folder(path)
        } else {
            Open::File(path)
        })
    }

    // ---- painting ---------------------------------------------------------------------------

    /// Paint the list pane (header and rows in Details mode, or grid/list in icon modes).
    pub fn paint(&mut self, canvas: &mut Canvas, layout: Layout) {
        let idle = crate::hover::HoverEngine::new();
        self.paint_dirty(canvas, layout, &idle, None);
    }

    /// Paint the list pane, optionally culling to `dirty` (in reference coordinates).
    pub fn paint_dirty(
        &mut self,
        canvas: &mut Canvas,
        layout: Layout,
        hover: &crate::hover::HoverEngine,
        dirty: Option<crate::hover::DirtyRect>,
    ) {
        self.last_layout = layout;
        if self.is_grouped() {
            self.ensure_group_props();
        }
        if self.use_this_pc_tiles() {
            let collapsed = self
                .collapsed_groups
                .contains(crate::this_pc_view::GROUP_HEADER_KEY);
            let drives = self.this_pc.as_deref().unwrap_or(&[]);
            crate::this_pc_view::paint(
                canvas,
                &self.text,
                &mut self.shell,
                drives,
                &mut self.icons,
                &self.selection,
                layout.left,
                layout.right,
                layout.bottom,
                self.scroll_px,
                collapsed,
                crate::frame::CONTENT_X,
                hover,
                dirty,
            );
            return;
        }
        if self.is_gallery() {
            let gl = self.gallery_layout(layout);
            let Some(ns) = self.namespace.as_ref() else {
                return;
            };
            crate::gallery_view::paint(
                canvas,
                self.thumbs.as_deref(),
                &self.listing,
                ns,
                &self.selection,
                &gl,
                layout.bottom,
                self.scroll_px,
                hover,
                dirty,
            );
            return;
        }
        if self.is_home() {
            let hl = self.home_layout(layout);
            let Some(ns) = self.namespace.as_ref() else {
                return;
            };
            let thumbs = self.thumbs.as_deref();
            crate::home_view::paint(
                canvas,
                &mut self.shell,
                thumbs,
                &self.listing,
                ns,
                &mut self.icons,
                &self.selection,
                &hl,
                layout.bottom,
                self.scroll_px,
                crate::frame::CONTENT_X,
                hover,
                dirty,
            );
            return;
        }
        if self.view_mode != crate::settings::ViewMode::Details {
            let scroll = (self.scroll_x, self.scroll_px);
            let grouped = self.is_grouped();
            let grouped_grid = if grouped {
                let mut g = self.grouped_grid(layout);
                for _ in 0..4 {
                    match self.fit_grouped_picture_rows(&g) {
                        Some(fitted) => g = fitted,
                        None => break,
                    }
                }
                Some(g)
            } else {
                None
            };
            let grid = if !grouped {
                let mut g = self.grid(layout);
                // Shorter picture rows bring more rows into view, so look again a few times.
                for _ in 0..4 {
                    match self.fit_picture_rows(&g) {
                        Some(fitted) => g = fitted,
                        None => break,
                    }
                }
                Some(g)
            } else {
                None
            };
            let is_recent = self.is_recent();
            let thumbs = self.thumbs.as_deref();
            let namespace = self.namespace.as_ref();
            let this_pc = self.this_pc.as_ref();
            let search = self.search.as_ref();
            let dir = self.dir.as_str();
            let listing = &self.listing;
            let selection = &self.selection;
            let icons = &mut self.icons;
            let full_path_for = |i: usize| -> String {
                if let Some(shell) = namespace {
                    let row = shell.row(i);
                    row.filesystem.as_ref().unwrap_or(&row.id).clone()
                } else if let Some(s) = search {
                    let d = &s.dirs[s.folder_ids[i] as usize].full_dir;
                    format!("{d}{}", listing.name(i))
                } else if let Some(drives) = this_pc {
                    drives[i].root.clone()
                } else {
                    format!("{dir}{}", listing.name(i))
                }
            };
            let small_icon_for = |shell: &mut ShellInfo, i: usize| -> Option<Icon> {
                if let Some(cached) = icons[i] {
                    return cached;
                }
                let path = full_path_for(i);
                let name = listing.name(i);
                let is_dir = listing.entry(i).is_dir();
                let attrs = listing.entry(i).attrs;
                let (mut icon, is_final) =
                    shell.icon_or_placeholder_attrs(&path, &name, is_dir, attrs);
                if is_recent && let Some(ic) = &mut icon {
                    ic.overlay = 0;
                }
                if is_final {
                    icons[i] = Some(icon);
                }
                icon
            };
            if let Some(gg) = grouped_grid {
                crate::view_modes::render::paint_grouped_non_details(
                    canvas,
                    &gg,
                    listing,
                    selection,
                    self.scroll_px,
                    self.last_scroll_dir,
                    &self.text,
                    &mut self.shell,
                    thumbs,
                    small_icon_for,
                    full_path_for,
                    &self.localized_names,
                    self.visibility.extensions || self.namespace.is_some(),
                    crate::frame::CONTENT_X,
                    hover,
                    dirty,
                );
                return;
            }
            let grid = grid.expect("ungrouped non-Details view has a grid");
            crate::view_modes::render::paint_non_details(
                canvas,
                &grid,
                listing,
                selection,
                scroll,
                self.last_scroll_dir,
                &self.text,
                &mut self.shell,
                thumbs,
                small_icon_for,
                full_path_for,
                &self.localized_names,
                self.visibility.extensions || self.namespace.is_some(),
                crate::frame::CONTENT_X,
                hover,
                dirty,
            );
            crate::search::highlight_grid(canvas, &grid, &self.text, self, dirty);
            return;
        }
        let vis = self.visible_columns_for(layout);
        if self.is_grouped() {
            let gl = self.grouped_details_layout();
            let pane_rect = (layout.left, HEADER_LINE_Y, layout.right, layout.bottom);
            let clear_rect = match dirty {
                Some(d) => match crate::hover::intersect_rect(d, pane_rect) {
                    Some(r) => r,
                    None => return,
                },
                None => pane_rect,
            };
            let rows_y0 = clear_rect.1.max(ROWS_TOP);
            let rows_y1 = clear_rect.3.min(layout.bottom);
            if rows_y0 < rows_y1 {
                canvas.fill_rect(
                    clear_rect.0,
                    rows_y0,
                    clear_rect.2 - clear_rect.0,
                    rows_y1 - rows_y0,
                    theme::LIST_BG,
                );
                let clip = (clear_rect.0, rows_y0, clear_rect.2, rows_y1);
                for (hi, h) in gl.headers.iter().enumerate() {
                    let hy = ROWS_TOP + h.y - self.scroll_px;
                    if hy + h.h > rows_y0 && hy < rows_y1 {
                        let focus = self
                            .group_focus
                            .as_ref()
                            .filter(|g| g.key == h.key && self.selection.focus.is_none());
                        let (bx, bw, bh) = (layout.left, layout.right - layout.left, h.h);
                        let ha = hover.alpha_for(crate::hover::HoverTarget::GroupHeader(hi));
                        if let Some(f) = focus {
                            if f.selected {
                                draw_selection(canvas, bx, hy, bw, bh);
                            } else {
                                crate::view_modes::render::draw_focus_outline(
                                    canvas,
                                    (bx, hy, bw, bh),
                                    clip,
                                    ha == 0.0,
                                );
                            }
                        } else if ha > 0.0 {
                            let fill = crate::hover::blend_rgb(
                                theme::LIST_BG,
                                crate::hover::ROW_HOVER,
                                ha,
                            );
                            crate::hover::draw::rounded_hover_pill(
                                canvas,
                                bx,
                                hy,
                                bw,
                                bh,
                                layout.left,
                                layout.right,
                                theme::LIST_BG,
                                fill,
                                fill,
                            );
                        }
                        crate::grouping::draw_details_group_header(
                            canvas,
                            &self.text,
                            layout.left,
                            layout.right,
                            hy,
                            &h.label,
                            h.subtitle.as_deref(),
                            h.collapsed,
                            clip,
                        );
                    }
                }
                for r in &gl.rows {
                    let ry = ROWS_TOP + r.y - self.scroll_px;
                    if ry + crate::density::row_h() > rows_y0 && ry < rows_y1 {
                        self.paint_row(canvas, r.item_idx, ry, layout, &vis, hover);
                    }
                }
            }
            // Draw column header strip last over a fresh background strip.
            if clear_rect.1 < ROWS_TOP {
                canvas.fill_rect(
                    layout.left,
                    HEADER_LINE_Y,
                    layout.right - layout.left,
                    ROWS_TOP - HEADER_LINE_Y,
                    theme::LIST_BG,
                );
                self.paint_header_with_hover(canvas, layout, &vis, hover);
                if self.shell_pending.is_some() || self.pending_folder.is_some() {
                    canvas.fill_rect(
                        layout.left,
                        HEADER_LINE_Y + 1,
                        (layout.right - layout.left) / 3,
                        2,
                        0x0078d4,
                    );
                }
            }
            return;
        }
        if let Some(d) = dirty {
            let Some(pane_d) = crate::hover::intersect_rect(
                d,
                (layout.left, HEADER_LINE_Y, layout.right, layout.bottom),
            ) else {
                return;
            };
            let mut need_header = pane_d.1 < ROWS_TOP;
            if pane_d.3 > ROWS_TOP {
                let rows_y0 = pane_d.1.max(ROWS_TOP);
                let rows_y1 = pane_d.3.min(layout.bottom);
                if self.listing.is_empty() {
                    canvas.fill_rect(
                        layout.left,
                        rows_y0,
                        layout.right - layout.left,
                        rows_y1 - rows_y0,
                        theme::LIST_BG,
                    );
                } else {
                    let rel_top = (rows_y0 - ROWS_TOP + self.scroll_px).max(0);
                    let rel_bot = (rows_y1 - 1 - ROWS_TOP + self.scroll_px).max(0);
                    let first_row = (rel_top / crate::density::row_h()) as usize;
                    let last_row =
                        ((rel_bot / crate::density::row_h()) as usize).min(self.listing.len() - 1);
                    let first_y =
                        ROWS_TOP + first_row as i32 * crate::density::row_h() - self.scroll_px;
                    let last_end_y =
                        ROWS_TOP + (last_row as i32 + 1) * crate::density::row_h() - self.scroll_px;
                    let strip_top = first_y.min(rows_y0).max(ROWS_TOP);
                    let strip_bot = last_end_y.max(rows_y1).min(layout.bottom);
                    if strip_top < strip_bot {
                        canvas.fill_rect(
                            layout.left,
                            strip_top,
                            layout.right - layout.left,
                            strip_bot - strip_top,
                            theme::LIST_BG,
                        );
                    }
                    if first_row < self.listing.len() {
                        for i in first_row..=last_row {
                            let y = ROWS_TOP + i as i32 * crate::density::row_h() - self.scroll_px;
                            if y >= layout.bottom {
                                break;
                            }
                            if y < ROWS_TOP {
                                need_header = true;
                            }
                            self.paint_row(canvas, i, y, layout, &vis, hover);
                        }
                    }
                }
            }
            if need_header {
                canvas.fill_rect(
                    layout.left,
                    HEADER_LINE_Y,
                    layout.right - layout.left,
                    ROWS_TOP - HEADER_LINE_Y,
                    theme::LIST_BG,
                );
                self.paint_header_with_hover(canvas, layout, &vis, hover);
                if self.shell_pending.is_some() || self.pending_folder.is_some() {
                    canvas.fill_rect(
                        layout.left,
                        HEADER_LINE_Y + 1,
                        (layout.right - layout.left) / 3,
                        2,
                        0x0078d4,
                    );
                }
            }
            return;
        }
        canvas.fill_rect(
            layout.left,
            HEADER_LINE_Y,
            layout.right - layout.left,
            layout.bottom - HEADER_LINE_Y,
            theme::LIST_BG,
        );
        let first = (self.scroll_px / crate::density::row_h()).max(0) as usize;
        let mut y = ROWS_TOP - self.scroll_px % crate::density::row_h();
        let mut i = first;
        while y < layout.bottom && i < self.listing.len() {
            self.paint_row(canvas, i, y, layout, &vis, hover);
            y += crate::density::row_h();
            i += 1;
        }
        // The rows scroll under the header, so draw it last over a fresh background strip.
        canvas.fill_rect(
            layout.left,
            HEADER_LINE_Y,
            layout.right - layout.left,
            ROWS_TOP - HEADER_LINE_Y,
            theme::LIST_BG,
        );
        self.paint_header_with_hover(canvas, layout, &vis, hover);
        if self.shell_pending.is_some() || self.pending_folder.is_some() {
            // Unmeasured loading indicator, confined to pending navigations only.
            canvas.fill_rect(
                layout.left,
                HEADER_LINE_Y + 1,
                (layout.right - layout.left) / 3,
                2,
                0x0078d4,
            );
        }
    }

    pub fn paint_header_with_hover(
        &mut self,
        canvas: &mut Canvas,
        layout: Layout,
        vis: &[crate::columns::VisibleColumn],
        hover: &crate::hover::HoverEngine,
    ) {
        use crate::hover::{HoverTarget, blend_rgb};
        canvas.fill_rect(
            layout.left,
            HEADER_LINE_Y,
            layout.right - layout.left,
            26,
            theme::LIST_BG,
        );
        canvas.fill_rect(
            layout.left,
            HEADER_LINE_Y,
            layout.right - layout.left,
            1,
            theme::HEADER_LINE,
        );
        let (dx, dy) = self.tweak.header;
        if self.this_pc.is_some() {
            let shift = layout.left - PANE_X - self.scroll_x;
            for idx in 0..4usize {
                let ha = hover.alpha_for(HoverTarget::ColumnHeader(idx));
                if ha > 0.0 {
                    let cl = if idx == 0 {
                        layout.left
                    } else {
                        (DIVIDERS[idx - 1] + 1 + shift).max(layout.left)
                    };
                    let cr = (DIVIDERS[idx] + shift).min(layout.right);
                    if cl < cr {
                        let fill = blend_rgb(theme::LIST_BG, crate::hover::HEADER_HOVER, ha);
                        canvas.fill_rect(cl, HEADER_LINE_Y + 1, cr - cl + 1, 25, fill);
                    }
                }
            }
            for x in DIVIDERS {
                let sx = x + shift;
                if sx >= layout.left && sx < layout.right {
                    canvas.fill_rect(sx, HEADER_LINE_Y + 1, 1, 25, theme::HEADER_DIVIDER);
                }
            }
            let hdc = canvas.hdc();
            let labels = [
                (307, "Name", 300, 548),
                (555, "Typ", 549, 692),
                (699, "Gesamtgröße", 693, 812),
                (819, "Frei", 813, 892),
            ];
            for (x, label, cl, cr) in labels {
                let c0 = (cl + shift).max(layout.left);
                let c1 = (cr + shift).min(layout.right);
                if c0 < c1 {
                    self.text.draw_clipped(
                        hdc,
                        x + shift + dx,
                        HEADER_TEXT_Y + dy,
                        label,
                        theme::TEXT_SECONDARY,
                        (c0, HEADER_LINE_Y + 1, c1, HEADER_LINE_Y + 26),
                    );
                }
            }
            // This PC keeps drives in drive-letter order, so do not draw a fake sort caret.
            return;
        }
        for (idx, col) in vis.iter().enumerate() {
            let ha = hover.alpha_for(HoverTarget::ColumnHeader(idx));
            let can_filter = self.supports_column_filter();
            let filter_open = can_filter
                && (self.filter_open_col == Some(col.id)
                    || crate::col_filter_ui::open_column() == Some(col.id));
            let cell_bg = if filter_open || ha > 0.0 {
                let cl = if idx == 0 {
                    layout.left
                } else {
                    (vis[idx - 1].divider_x + 1).max(layout.left)
                };
                let cr = col.divider_x.min(layout.right);
                let fill = if filter_open {
                    0x2c2c2c
                } else {
                    blend_rgb(theme::LIST_BG, crate::hover::HEADER_HOVER, ha)
                };
                if cl < cr {
                    canvas.fill_rect(cl, HEADER_LINE_Y + 1, cr - cl + 1, 25, fill);
                }
                fill
            } else {
                theme::LIST_BG
            };
            if col.divider_x >= layout.left && col.divider_x < layout.right {
                canvas.fill_rect(
                    col.divider_x,
                    HEADER_LINE_Y + 1,
                    1,
                    25,
                    theme::HEADER_DIVIDER,
                );
            }
            let label = if col.id == Column::Type && self.search.is_some() {
                "Ordner"
            } else {
                col.id.label()
            };
            let show_filter_chrome = can_filter && (ha > 0.0 || filter_open);
            let right_reserve = if show_filter_chrome { 18 } else { 4 };
            let avail = (col.divider_x - col.header_x - right_reserve).max(8);
            let shown = if self.text.width(label) <= avail {
                label.to_string()
            } else {
                self.text.fit_end_ellipsis(label, avail)
            };
            let clip_l = col.cell_left.max(layout.left);
            let clip_r = col.divider_x.min(layout.right);
            if clip_l < clip_r {
                let hdc = canvas.hdc();
                // Compact view moves the Name header 13 px left (measured on stock, other headers stay).
                let compact_dx = if col.id == Column::Name {
                    crate::density::name_header_dx()
                } else {
                    0
                };
                self.text.draw_clipped(
                    hdc,
                    col.header_x + dx + compact_dx,
                    HEADER_TEXT_Y + dy,
                    &shown,
                    theme::TEXT_SECONDARY,
                    (clip_l, HEADER_LINE_Y + 1, clip_r, HEADER_LINE_Y + 26),
                );
            }
            if show_filter_chrome {
                self.paint_header_filter_indicator(
                    canvas,
                    col.divider_x,
                    (clip_l, clip_r),
                    filter_open,
                );
            }
            if col.id == self.sort.0 {
                let center = (col.cell_left + col.divider_x) / 2
                    + if col.id == Column::Name {
                        crate::density::name_caret_dx()
                    } else {
                        0
                    };
                if center - 4 >= layout.left && center + 5 <= layout.right {
                    self.paint_sort_caret(canvas, center, cell_bg & 0xff);
                }
            }
        }
        if crate::density::checkboxes()
            && self.this_pc.is_none()
            && let Some(first) = vis.first()
        {
            let all = !self.listing.is_empty() && self.selection.rows.len() == self.listing.len();
            let kind = if all {
                crate::checkbox::BoxKind::Checked
            } else {
                crate::checkbox::BoxKind::Header
            };
            let bx = first.cell_left + 1;
            if bx >= layout.left && bx + crate::checkbox::SIZE <= layout.right {
                crate::checkbox::draw(canvas, bx, HEADER_LINE_Y + 7, kind);
            }
        }
        if let Some((drag_id, line_x)) = self.header_drag_visual {
            if let Some(col) = vis.iter().find(|c| c.id == drag_id) {
                let cl = col.cell_left.max(layout.left);
                let cr = col.divider_x.min(layout.right);
                if cr > cl + 2 {
                    canvas.stroke_rect(cl, HEADER_LINE_Y + 1, cr - cl, 25, 0x4c4c4c);
                }
            }
            if line_x > layout.left && line_x < layout.right {
                canvas.fill_rect(line_x - 1, HEADER_LINE_Y + 1, 2, 25, 0x0078_d4ff);
            }
        }
    }

    fn paint_header_filter_indicator(
        &self,
        canvas: &mut Canvas,
        divider_x: i32,
        clip_x: (i32, i32),
        open: bool,
    ) {
        let (clip_l, clip_r) = clip_x;
        let put = |c: &mut Canvas, px: i32, py: i32, rgb: u32| {
            if px >= clip_l && px < clip_r {
                c.fill_rect(px, py, 1, 1, rgb);
            }
        };
        let chev_rgb = if open { 0xffffff } else { 0xb8b8b8 };
        let cx = divider_x - 8;
        let cy = HEADER_LINE_Y + 12;
        for (dx, dy) in [(-3, -1), (3, -1), (-2, 0), (2, 0), (-1, 1), (1, 1), (0, 2)] {
            put(canvas, cx + dx, cy + dy, chev_rgb);
        }
    }

    fn paint_sort_caret(&self, canvas: &mut Canvas, center: i32, bg_grey: u32) {
        // Sort arrow, centered above the sorted column. Descending is the same arrow upside down
        // (not measured, the reference only shows ascending).
        for (r, row) in CARET.iter().enumerate() {
            let r = if self.sort.1 { r } else { CARET.len() - 1 - r };
            for (col, v) in row.iter().enumerate() {
                if *v != 0 {
                    let g = (*v as u32).max(bg_grey);
                    canvas.fill_rect(
                        center - 4 + col as i32,
                        HEADER_LINE_Y + 1 + r as i32,
                        1,
                        1,
                        g << 16 | g << 8 | g,
                    );
                }
            }
        }
    }

    fn icon_for(&mut self, i: usize) -> Option<Icon> {
        if let Some(cached) = self.icons[i] {
            return cached;
        }
        let (path, name) = (self.full_path(i), self.listing.name(i));
        let is_dir = self.listing.entry(i).is_dir();
        let attrs = self.listing.entry(i).attrs;
        let is_recent = self.is_recent();
        let (mut icon, is_final) = self
            .shell
            .icon_or_placeholder_attrs(&path, &name, is_dir, attrs);
        if is_recent && let Some(ic) = &mut icon {
            ic.overlay = 0;
        }
        if is_final {
            self.icons[i] = Some(icon);
        }
        icon
    }

    /// Move the window icon service to the newly active tab.
    pub fn swap_shell(&mut self, other: &mut Self) {
        std::mem::swap(&mut self.shell, &mut other.shell);
    }

    /// Identify where this view's tab icon should be loaded from without blocking.
    pub fn tab_icon_target(&self) -> TabIconTarget {
        // The Start, Gallery and This PC listings are put together by Reforge: ask for the real
        // folder's icon (cached per place, works for active and inactive tabs alike).
        if self.is_home() {
            return TabIconTarget::Place(crate::chrome::HOME_PARSING);
        }
        if self.is_gallery() {
            return TabIconTarget::Place("shell:::{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}");
        }
        if self.this_pc.is_some() {
            return TabIconTarget::Place("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}");
        }
        if let Some(shell) = &self.namespace {
            // The tab of a folder inside an archive has no icon in stock.
            if crate::window::places::in_archive_folder(&shell.data) {
                return TabIconTarget::None;
            }
            return TabIconTarget::Path(shell.data.target.id.clone());
        }
        if self.dir.is_empty() {
            return TabIconTarget::None;
        }
        TabIconTarget::Path(self.dir.clone())
    }

    /// Whether this view currently owns the window's background icon lookup service.
    pub fn has_async_icon_service(&self) -> bool {
        self.shell.has_async_service()
    }

    /// Look up a folder or namespace icon using this view's shell icon service.
    pub fn resolve_shell_icon(&mut self, path: &str) -> Option<Icon> {
        self.shell.icon(path, "", true)
    }

    /// The active folder's tab icon, using the same shell service as the list.
    #[allow(dead_code)]
    pub fn tab_icon(&mut self) -> Option<Icon> {
        match self.tab_icon_target() {
            TabIconTarget::None => None,
            TabIconTarget::Place(p) => place_icon(p),
            TabIconTarget::Path(path) => self.shell.icon(&path, "", true),
        }
    }

    /// Look up per-item icons on a background thread. `notify` is called when some have arrived.
    pub fn enable_async_icons(&mut self, notify: std::sync::Arc<dyn Fn() + Send + Sync>) {
        self.shell.enable_async_icons(notify);
    }

    /// Icons the background thread has not delivered yet.
    pub fn pending_icons(&self) -> usize {
        self.shell.pending_icons()
    }

    pub fn pending_thumbs(&self) -> usize {
        self.thumbs.as_ref().map_or(0, |t| t.pending())
    }

    pub fn thumb_cache_stats(&self) -> (usize, usize) {
        self.thumbs.as_ref().map_or((0, 0), |t| t.cache_stats())
    }

    fn paint_row(
        &mut self,
        canvas: &mut Canvas,
        i: usize,
        y: i32,
        layout: Layout,
        vis: &[crate::columns::VisibleColumn],
        hover: &crate::hover::HoverEngine,
    ) {
        use crate::hover::{HoverTarget, blend_rgb, draw as hdraw};
        let e = *self.listing.entry(i);
        let ghost = e.is_hidden()
            || (crate::cut_state::any() && crate::cut_state::is_cut(&self.full_path(i)));
        let shift = layout.left - PANE_X - self.scroll_x;
        let (sel_x, sel_w) = if self.this_pc.is_some() {
            (SELECT_X + shift, SELECT_W)
        } else {
            crate::columns::selection_bounds_at(vis, layout.left, self.scroll_x)
        };
        let ha = hover.alpha_for(HoverTarget::ListItem(i));
        let edited = crate::filework::edited_row();
        if self.selection.rows.contains(&i) || edited == Some(i) {
            let sx0 = sel_x.max(layout.left);
            let sx1 = (sel_x + sel_w).min(layout.right);
            if sx0 < sx1 {
                let (ry, rh) = (y + crate::density::select_dy(), crate::density::select_h());
                let dim = crate::sel_dim::is_dim();
                let (fill, edge) = if dim {
                    (crate::sel_dim::FILL, crate::sel_dim::EDGE)
                } else if edited == Some(i) {
                    (0x626262, 0x60cdff)
                } else if edited.is_some() {
                    (0x4d4d4d, 0x4d4d4d)
                } else if self.selection.focus == Some(i) || ha > 0.0 {
                    (theme::SELECTION_FILL, theme::SELECTION_BORDER)
                } else {
                    (0x626262, 0x60cdff)
                };
                if sx0 != sel_x || sx1 != sel_x + sel_w {
                    canvas.fill_rect(sx0, ry, sx1 - sx0, rh, fill);
                    canvas.stroke_rect(sx0, ry, sx1 - sx0, rh, edge);
                } else if dim {
                    draw_dim_row(canvas, sel_x, ry, sel_w, rh);
                } else if edge == 0x60cdff {
                    draw_selected_row(canvas, sel_x, ry, sel_w, rh, fill);
                } else if edge == theme::SELECTION_BORDER {
                    draw_selection(canvas, sel_x, ry, sel_w, rh);
                } else {
                    canvas.fill_rect(sel_x, ry, sel_w, rh, fill);
                }
            }
        } else if ha > 0.0 {
            let fill = blend_rgb(theme::LIST_BG, crate::hover::ROW_HOVER, ha);
            let border = fill;
            hdraw::rounded_hover_pill(
                canvas,
                sel_x,
                y + crate::density::select_dy(),
                sel_w,
                crate::density::select_h(),
                layout.left,
                layout.right,
                theme::LIST_BG,
                fill,
                border,
            );
        }
        if self.selection.focus == Some(i)
            && !self.selection.rows.contains(&i)
            && edited != Some(i)
            && !crate::sel_dim::is_dim()
        {
            let (top, height) = (y + crate::density::select_dy(), crate::density::select_h());
            let clip = (layout.left, y.max(ROWS_TOP), layout.right, layout.bottom);
            crate::view_modes::render::draw_focus_outline(
                canvas,
                (sel_x, top, sel_w, height),
                clip,
                ha == 0.0,
            );
        }
        if crate::density::checkboxes() && self.this_pc.is_none() {
            let kind = if self.selection.rows.contains(&i) {
                Some(crate::checkbox::BoxKind::Checked)
            } else if ha > 0.0 {
                Some(crate::checkbox::BoxKind::Hover)
            } else {
                None
            };
            let bx = sel_x + crate::checkbox::PILL_INSET;
            if let Some(kind) = kind
                && bx >= layout.left
                && bx + crate::checkbox::SIZE <= layout.right
            {
                crate::checkbox::draw(canvas, bx, y + crate::density::checkbox_dy(), kind);
            }
        }
        let name = self.listing.name(i);
        if self.this_pc.is_some() {
            let icon = self.icon_for(i);
            let hdc = canvas.hdc();
            let ix = ICON_X + shift;
            if let Some(icon) = icon
                && ix >= layout.left
                && ix + 16 <= layout.right
            {
                let iy = y + crate::density::icon_dy();
                draw_row_icon(canvas, &icon, ix, iy, ghost, layout.bottom);
            }
            let t = &self.text;
            let ty = y + crate::density::text_dy();
            let cell = |left: i32, right: i32| {
                (
                    left.max(layout.left),
                    y,
                    right.min(layout.right),
                    (y + crate::density::row_h()).min(layout.bottom),
                )
            };
            let drives = self.this_pc.as_ref().unwrap();
            let d = &drives[i];
            let n = t.fit_end_ellipsis(&d.name, DIVIDERS[0] - NAME_X - TEXT_PAD);
            let c0 = cell(NAME_X + shift, DIVIDERS[0] + shift);
            if c0.0 < c0.2 {
                t.draw_clipped(hdc, NAME_X + shift, ty, &n, theme::TEXT_PRIMARY, c0);
            }
            let k = t.fit_end_ellipsis(&d.kind, DIVIDERS[1] - DATE_X - TEXT_PAD);
            let c1 = cell(DATE_X + shift, DIVIDERS[1] + shift);
            if c1.0 < c1.2 {
                t.draw_clipped(hdc, DATE_X + shift, ty, &k, theme::TEXT_SECONDARY, c1);
            }
            if let (Some(total), Some(free)) = (d.total, d.free) {
                let total = reforge_shell::size(total);
                let c2 = cell(TYPE_X + shift, DIVIDERS[2] + shift);
                if c2.0 < c2.2 {
                    t.draw_clipped(hdc, TYPE_X + shift, ty, &total, theme::TEXT_SECONDARY, c2);
                }
                let free = reforge_shell::size(free);
                let fx = SIZE_RIGHT + shift - t.width(&free);
                let c3 = cell(COLUMN_LEFT[3] + shift, DIVIDERS[3] + shift);
                if c3.0 < c3.2 {
                    t.draw_clipped(hdc, fx, ty, &free, theme::TEXT_SECONDARY, c3);
                }
            }
            return;
        }
        let need_icon = vis.iter().any(|c| c.icon_x.is_some());
        let icon = if need_icon { self.icon_for(i) } else { None };
        let need_type = vis.iter().any(|c| c.id == Column::Type);
        let kind = if need_type {
            if let Some(s) = &self.search {
                let rel = s.dirs[s.folder_ids[i] as usize].rel_dir.as_str();
                if rel.is_empty() {
                    ".".to_string()
                } else {
                    rel.to_string()
                }
            } else if let Some(shell) = &self.namespace {
                shell.row(i).type_name.clone()
            } else {
                self.shell.type_name(&name, e.is_dir())
            }
        } else {
            String::new()
        };
        // Template columns read their text from the shell's property store first: that needs the
        // shell state mutably, which the painting below only borrows.
        let property_cells: Vec<(Column, String)> = vis
            .iter()
            .filter(|c| c.id.property().is_some())
            .map(|c| (c.id, self.property_cell(i, c.id)))
            .collect();
        let hdc = canvas.hdc();
        let t = &self.text;
        let ty = y + crate::density::text_dy();
        let cell = |left: i32, right: i32| {
            (
                left.max(layout.left),
                y,
                right.min(layout.right),
                (y + crate::density::row_h()).min(layout.bottom),
            )
        };
        for col in vis {
            if col.divider_x <= layout.left || col.cell_left >= layout.right {
                continue;
            }
            match col.id {
                Column::Name => {
                    if let (Some(icon), Some(ix)) = (icon, col.icon_x)
                        && ix >= layout.left
                        && ix + 16 <= layout.right
                    {
                        let iy = y + crate::density::icon_dy();
                        draw_row_icon(canvas, &icon, ix, iy, ghost, layout.bottom);
                    }
                    let c = cell(col.text_x, col.divider_x);
                    if c.0 < c.2 {
                        let shown_label = self.row_label(&name, e.is_dir());
                        let n =
                            t.fit_end_ellipsis(shown_label, col.divider_x - col.text_x - TEXT_PAD);
                        t.draw_clipped(hdc, col.text_x, ty, &n, theme::TEXT_PRIMARY, c);
                        let names = (n.as_str(), name.as_str());
                        crate::search::highlight_name(canvas, t, (col.text_x, ty), names, c);
                    }
                }
                Column::Modified => {
                    let c = cell(col.text_x, col.divider_x);
                    if c.0 < c.2 {
                        let date = if self.namespace.is_some() && e.modified == 0 {
                            String::new()
                        } else {
                            reforge_shell::date_time(e.modified)
                        };
                        let d = t.fit_end_ellipsis(&date, col.divider_x - col.text_x - TEXT_PAD);
                        t.draw_clipped(hdc, col.text_x, ty, &d, theme::TEXT_SECONDARY, c);
                    }
                }
                Column::Type => {
                    let c = cell(col.text_x, col.divider_x);
                    if c.0 < c.2 {
                        let k = t.fit_end_ellipsis(&kind, col.divider_x - col.text_x - TEXT_PAD);
                        t.draw_clipped(hdc, col.text_x, ty, &k, theme::TEXT_SECONDARY, c);
                    }
                }
                Column::Size => {
                    if !e.is_dir() && self.has_size(i) {
                        let s = self.format_item_size(e.size);
                        let (dx, dy) = self.tweak.size;
                        let right = col.divider_x - TEXT_PAD + dx;
                        let w = t.width(&s);
                        if right - w >= col.cell_left + 4 {
                            if right - w >= layout.left && right <= layout.right {
                                t.draw(hdc, right - w, ty + dy, &s, theme::TEXT_SECONDARY);
                            } else {
                                let c = cell(col.cell_left, col.divider_x);
                                if c.0 < c.2 {
                                    t.draw_clipped(
                                        hdc,
                                        right - w,
                                        ty + dy,
                                        &s,
                                        theme::TEXT_SECONDARY,
                                        c,
                                    );
                                }
                            }
                        } else {
                            let c = cell(col.text_x, col.divider_x);
                            if c.0 < c.2 {
                                let fitted = t.fit_end_ellipsis(
                                    &s,
                                    (col.divider_x - col.text_x - TEXT_PAD).max(8),
                                );
                                t.draw_clipped(
                                    hdc,
                                    col.text_x,
                                    ty + dy,
                                    &fitted,
                                    theme::TEXT_SECONDARY,
                                    c,
                                );
                            }
                        }
                    }
                }
                Column::Shell(_)
                | Column::RecycleOrigin
                | Column::RecycleDeleted
                | Column::RecycleSize
                | Column::RecycleType => {
                    let text = match col.id {
                        Column::RecycleDeleted => {
                            reforge_shell::date_time(self.listing.entry(i).accessed)
                        }
                        Column::Shell(_) => self.shell_detail(i, col.id),
                        _ => self.archive_detail(i, col.id),
                    };
                    // The folder's header says which of its columns are right aligned.
                    let right_aligned = col.id == Column::RecycleSize
                        || col.id.shell_info().is_some_and(|c| c.right);
                    let c = cell(col.cell_left, col.divider_x);
                    if c.0 < c.2 && !text.is_empty() {
                        let avail = (col.divider_x - col.text_x - TEXT_PAD).max(8);
                        let shown = t.fit_end_ellipsis(&text, avail);
                        let x = if right_aligned {
                            (col.divider_x - TEXT_PAD - t.width(&shown)).max(col.text_x)
                        } else {
                            col.text_x
                        };
                        t.draw_clipped(hdc, x, ty, &shown, theme::TEXT_SECONDARY, c);
                    }
                }
                Column::Date
                | Column::Tags
                | Column::TrackNumber
                | Column::Title
                | Column::Artists
                | Column::Album
                | Column::Dimensions
                | Column::Authors
                | Column::Duration => {
                    let text = property_cells
                        .iter()
                        .find(|(id, _)| *id == col.id)
                        .map_or("", |(_, text)| text.as_str());
                    let c = cell(col.text_x, col.divider_x);
                    if c.0 < c.2 && !text.is_empty() {
                        let shown = t
                            .fit_end_ellipsis(text, (col.divider_x - col.text_x - TEXT_PAD).max(8));
                        t.draw_clipped(hdc, col.text_x, ty, &shown, theme::TEXT_SECONDARY, c);
                    }
                }
                Column::Created => {
                    let c = cell(col.text_x, col.divider_x);
                    if c.0 < c.2 {
                        let date = if self.namespace.is_some() && e.created == 0 {
                            String::new()
                        } else {
                            reforge_shell::date_time(e.created)
                        };
                        let d = t.fit_end_ellipsis(&date, col.divider_x - col.text_x - TEXT_PAD);
                        t.draw_clipped(hdc, col.text_x, ty, &d, theme::TEXT_SECONDARY, c);
                    }
                }
                Column::Accessed => {
                    let c = cell(col.text_x, col.divider_x);
                    if c.0 < c.2 {
                        let date = if self.namespace.is_some() && e.accessed == 0 {
                            String::new()
                        } else {
                            reforge_shell::date_time(e.accessed)
                        };
                        let d = t.fit_end_ellipsis(&date, col.divider_x - col.text_x - TEXT_PAD);
                        t.draw_clipped(hdc, col.text_x, ty, &d, theme::TEXT_SECONDARY, c);
                    }
                }
                Column::Attributes => {
                    let c = cell(col.text_x, col.divider_x);
                    if c.0 < c.2 {
                        let attrs = crate::columns::format_attributes(e.attrs);
                        let a = t.fit_end_ellipsis(&attrs, col.divider_x - col.text_x - TEXT_PAD);
                        t.draw_clipped(hdc, col.text_x, ty, &a, theme::TEXT_SECONDARY, c);
                    }
                }
                Column::Extension => {
                    let c = cell(col.text_x, col.divider_x);
                    if c.0 < c.2 {
                        let ext = crate::columns::format_extension(&name, e.is_dir());
                        let ex = t.fit_end_ellipsis(&ext, col.divider_x - col.text_x - TEXT_PAD);
                        t.draw_clipped(hdc, col.text_x, ty, &ex, theme::TEXT_SECONDARY, c);
                    }
                }
            }
        }
    }
}

/// Resolve `desktop.ini` localized display names only for folders carrying read-only or system
/// attributes (matching Windows Explorer's exact gate; zero Win32 overhead for ordinary folders).
fn collect_localized_names(dir: &str, listing: &Listing) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if dir.is_empty() {
        return map;
    }
    const GATE: u32 = reforge_shell::ATTR_READONLY | reforge_shell::ATTR_SYSTEM;
    for i in 0..listing.len() {
        let e = listing.entry(i);
        if !e.is_dir() || (e.attrs & GATE) == 0 {
            continue;
        }
        let name = listing.name(i);
        let full = format!("{dir}{name}");
        if let Some(loc) = reforge_shell::localized_folder_name(&full, e.attrs) {
            map.insert(name, loc);
        }
    }
    map
}

/// Sort a regular folder listing, resolving localized shell type names once per unique extension
/// when sorting by `Column::Type`, and using localized folder names when sorting by `Column::Name`.
fn sort_folder_listing(
    shell: &mut ShellInfo,
    listing: &mut Listing,
    column: Column,
    ascending: bool,
    localized_names: &HashMap<String, String>,
) {
    if column == Column::Name && !localized_names.is_empty() {
        let mut labels: Vec<String> = Vec::with_capacity(listing.len());
        let mut tags: Vec<u32> = Vec::with_capacity(listing.len());
        for i in 0..listing.len() {
            let name = listing.name(i);
            let label = if listing.entry(i).is_dir() {
                localized_names.get(&name).cloned().unwrap_or(name)
            } else {
                name
            };
            tags.push(i as u32);
            labels.push(label);
        }
        listing.sort_with_tags(SortKey::Name, ascending, &mut tags, Some(&labels));
        return;
    }
    if column != Column::Type {
        listing.sort(column_sort_key(column), ascending);
        return;
    }
    let mut key_to_id: HashMap<String, u32> = HashMap::new();
    let mut labels: Vec<String> = Vec::new();
    let mut tags: Vec<u32> = Vec::with_capacity(listing.len());
    for i in 0..listing.len() {
        let is_dir = listing.entry(i).is_dir();
        let name = listing.name(i);
        let key = if is_dir {
            "\u{1}dir".to_string()
        } else {
            name.rsplit_once('.')
                .map(|(_, e)| e.to_lowercase())
                .unwrap_or_default()
        };
        let id = if let Some(&id) = key_to_id.get(&key) {
            id
        } else {
            let label = shell.type_name(&name, is_dir);
            let id = labels.len() as u32;
            labels.push(label);
            key_to_id.insert(key, id);
            id
        };
        tags.push(id);
    }
    listing.sort_with_tags(SortKey::Type, ascending, &mut tags, Some(&labels));
}
