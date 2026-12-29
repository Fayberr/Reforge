//! Windows 11 `Start` (Home) grouped layout: `Schnellzugriff` folder tiles and `Neueste` files.
//!
//! Every position comes from stock Windows 11 26300 Explorer (dark, German, 100 percent), read
//! through UI Automation at window widths of 940, 1280, 1600 and 1920 px on 2026-12-23. All x
//! values below are offsets from the left edge of the list pane, `W` is the pane width.
//! Keeps `view.listing` and `view.namespace` untouched so `--shell-selftest` stays intact.

pub const HOME_CLSID: &str = "f874310e-b6b7-47dc-bc84-b9e6b38f5903";
/// Little-endian GUID bytes of `HOME_CLSID` inside an encoded `pidl:<hex>` item ID.
pub const HOME_CLSID_PIDL_HEX: &str = "0e3174f8b7b6dc47bc84b9e6b38f5903";

pub const HEADER_LINE_Y: i32 = 135;
pub const QUICK_HEADER_KEY: &str = "home:quick_access";
pub const RECENT_HEADER_KEY: &str = "home:recent";
pub const FAV_TAB_KEY: &str = "home:tab_favorites";
/// Marks a view that has already taken over stock's collapsed sections.
pub const DEFAULTS_KEY: &str = "home:defaults";

/// Shell attribute flag for real folders (distinct from `SFGAO_BROWSABLE = 0x0800_0000`).
pub const SFGAO_FOLDER: u32 = 0x2000_0000;

pub const QUICK_HEADER_Y: i32 = HEADER_LINE_Y + 4;
pub const QUICK_HEADER_H: i32 = 42;
/// Left edge of section headers, tiles and row highlights; the right edge has the same margin.
pub const MARGIN_X: i32 = 11;
/// Centre of both section chevrons.
pub const CHEVRON_CX: i32 = 32;
/// Right edge (exclusive) of the clickable chevron area in front of the pills.
pub const CHEVRON_HIT_X: i32 = 55;
/// Width of the clickable `Schnellzugriff` header.
pub const QUICK_HEADER_W: i32 = 149;
pub const TITLE_X: i32 = 58;

pub const TILE_W: i32 = 270;
pub const TILE_H: i32 = 60;
pub const TILE_PITCH_X: i32 = 284;
pub const TILE_PITCH_Y: i32 = 60;
pub const TILE_ICON: i32 = 48;
pub const TILE_ICON_X: i32 = 79;
pub const TILE_TEXT_X: i32 = 139;
pub const TILE_TEXT_W: i32 = 116;

pub const PILLS_H: i32 = 48;
pub const PILL_LEFT_X: i32 = 58;
pub const PILL_TOP: i32 = 9;
pub const PILL_H: i32 = 31;
pub const PILL_RADIUS: i32 = 15;
pub const RECENT_PILL_W: i32 = 100;
pub const FAV_PILL_W: i32 = 105;
pub const PILL_GAP: i32 = 8;
pub const PILL_ACTIVE_FILL: u32 = 0x4cc2ff;
pub const PILL_ACTIVE_TEXT: u32 = 0x000000;
pub const PILL_IDLE_FILL: u32 = 0x272727;

/// Column headers start this far below the pills section.
pub const COL_HEADER_OFFSET: i32 = 62;
pub const COL_HEADER_H: i32 = 26;
/// Rows start this far below the column headers.
pub const ROWS_OFFSET: i32 = 43;
pub const RECENT_ROW_H: i32 = 44;
pub const ICON_SIZE: i32 = 32;
pub const ROW_ICON_X: i32 = 90;
pub const ROW_TEXT_X: i32 = 134;

pub const ROW_ACTION_BTN_SIZE: i32 = 28;

pub const HOVER_FILL: u32 = 0x272727;
/// The border a hovered Quick access tile gets.
pub const TILE_HOVER_BORDER: u32 = 0x343434;
pub const SEL_FILL: u32 = 0x272727;
pub const SEL_BORDER: u32 = 0x4cc2ff;
pub const TEXT_PRIMARY: u32 = 0xffffff;
pub const TEXT_SECONDARY: u32 = 0xcbcbcb;
pub const PIN_COLOR: u32 = 0x979797;

/// The entries of stock's `Filter` menu on `Start`, applied to the recent list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RecentFilter {
    #[default]
    All,
    Word,
    Excel,
    PowerPoint,
    Pictures,
    Videos,
    Pdf,
}

impl RecentFilter {
    pub const MENU: [(RecentFilter, &'static str); 7] = [
        (RecentFilter::All, "Alle Dateitypen"),
        (RecentFilter::Word, "Word"),
        (RecentFilter::Excel, "Excel"),
        (RecentFilter::PowerPoint, "PowerPoint"),
        (RecentFilter::Pictures, "Bilder"),
        (RecentFilter::Videos, "Videos"),
        (RecentFilter::Pdf, "PDF"),
    ];

    /// Whether a file with this extension (with or without the dot) stays in the list.
    pub fn matches(self, ext: &str) -> bool {
        let ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        let ext = ext.as_str();
        match self {
            RecentFilter::All => true,
            RecentFilter::Word => matches!(ext, "doc" | "docx" | "docm" | "dotx" | "odt" | "rtf"),
            RecentFilter::Excel => matches!(ext, "xls" | "xlsx" | "xlsm" | "xlsb" | "csv" | "ods"),
            RecentFilter::PowerPoint => {
                matches!(ext, "ppt" | "pptx" | "pptm" | "pps" | "ppsx" | "odp")
            }
            RecentFilter::Pictures => {
                is_recent_thumbnail_ext(ext) && !RecentFilter::Videos.matches(ext)
            }
            RecentFilter::Videos => matches!(
                ext,
                "mp4"
                    | "m4v"
                    | "mkv"
                    | "avi"
                    | "mov"
                    | "wmv"
                    | "webm"
                    | "mpg"
                    | "mpeg"
                    | "ts"
                    | "m2ts"
                    | "flv"
                    | "3gp"
                    | "ogv"
                    | "vob"
            ),
            RecentFilter::Pdf => ext == "pdf",
        }
    }
}

/// Returns true for file extensions that Windows marks as `SFGAO_FOLDER` or `SFGAO_BROWSABLE`
/// (archives, web documents, shortcuts) so they never leak into `Schnellzugriff` folder tiles.
pub fn is_archive_or_web_file_ext(path: &str) -> bool {
    let trimmed = path.trim().trim_end_matches(['\\', '/']);
    let file = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    let Some((_, ext)) = file.rsplit_once('.') else {
        return false;
    };
    if file.starts_with('.') && !file[1..].contains('.') {
        return false;
    }
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "zip"
            | "html"
            | "htm"
            | "mht"
            | "mhtml"
            | "xhtml"
            | "xml"
            | "7z"
            | "rar"
            | "tar"
            | "gz"
            | "bz2"
            | "xz"
            | "cab"
            | "iso"
            | "jar"
            | "whl"
            | "epub"
            | "lnk"
            | "url"
    )
}

/// Returns true only when an item from the Windows `Start` (`Home`) namespace is a real folder
/// (or virtual shell folder without a filesystem path) and belongs in `Schnellzugriff`.
pub fn is_quick_access_folder(
    is_dir_attr: bool,
    capabilities: u32,
    filesystem: Option<&str>,
    fs_is_dir: Option<bool>,
) -> bool {
    if let Some(path) = filesystem {
        if is_archive_or_web_file_ext(path) {
            return false;
        }
        if let Some(actual_dir) = fs_is_dir {
            return actual_dir;
        }
        if capabilities != 0 {
            return (capabilities & SFGAO_FOLDER) != 0;
        }
        return is_dir_attr;
    }
    if capabilities != 0 {
        return (capabilities & SFGAO_FOLDER) != 0;
    }
    is_dir_attr
}

/// Returns true when a `Neueste` row extension should display a real `32x32` media thumbnail
/// (matching Stock Win11 `Start`: images and videos show thumbnails; docs/PDFs/audio keep icons).
pub fn is_recent_thumbnail_ext(ext: &str) -> bool {
    let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "jfif"
            | "bmp"
            | "gif"
            | "webp"
            | "tif"
            | "tiff"
            | "ico"
            | "cur"
            | "heic"
            | "heif"
            | "avif"
            | "jxl"
            | "svg"
            | "psd"
            | "dng"
            | "cr2"
            | "nef"
            | "arw"
            | "orf"
            | "rw2"
            | "mp4"
            | "m4v"
            | "mkv"
            | "avi"
            | "mov"
            | "wmv"
            | "webm"
            | "mpg"
            | "mpeg"
            | "ts"
            | "m2ts"
            | "flv"
            | "3gp"
            | "ogv"
            | "vob"
    )
}

/// Document-space rectangle `(x0, y0, x1, y1)`.
pub type DocRect = (i32, i32, i32, i32);

/// Interactive controls inside the `Start` (`Home`) view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeAction {
    ToggleQuickCollapse,
    ToggleRecentCollapse,
    SwitchRecentTab,
    SwitchFavoritesTab,
    OpenParentFolder(usize),
    OpenRowMenu(usize),
}

/// Returns true when the namespace target ID represents Windows Home (`Start`), matching either
/// the text CLSID or its little-endian bytes inside an encoded `pidl:<hex>` ID.
pub fn is_home_namespace_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower.contains(HOME_CLSID) || lower.contains(HOME_CLSID_PIDL_HEX)
}

/// Where a `Start` item is: Windows' own location text, or a path based hint where it has none.
#[cfg(windows)]
pub fn location_text(row: &reforge_win::namespace::NamespaceItem) -> String {
    if row.home_location.is_empty() {
        format_parent_hint(row.filesystem.as_deref(), false)
    } else {
        row.home_location.clone()
    }
}

/// Format a parent folder hint from a filesystem path for Quick Access tiles and Recent rows.
/// Examples:
/// - `Some("C:\\Users\\User\\Downloads\\report.pdf")` -> `"Downloads"`
/// - `Some("C:\\Users\\User\\Pictures\\Screenshots\\a.png")` -> `"Bilder\\Screenshots"`
/// - `Some("X:\\Projects\\Reforge\\README.md")` -> `"X:\\Projects\\Reforge"`
pub fn format_parent_hint(filesystem: Option<&str>, is_dir: bool) -> String {
    let Some(raw) = filesystem else {
        return String::new();
    };
    let trimmed = raw.trim().trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return String::new();
    }
    let _ = is_dir;
    let Some((parent, _)) = trimmed.rsplit_once(['\\', '/']) else {
        return String::new();
    };
    let parent_clean = parent.trim_end_matches(['\\', '/']);
    if parent_clean.is_empty() {
        return String::new();
    }
    // Keep drive root like "C:\\".
    if parent_clean.len() == 2 && parent_clean.as_bytes()[1] == b':' {
        return format!("{parent_clean}\\");
    }

    // Shorten standard user-profile paths to a readable German relative label.
    let lower = parent_clean.to_ascii_lowercase().replace('/', "\\");
    let parts: Vec<&str> = parent_clean.split(['\\', '/']).collect();
    if parts.len() >= 4 && lower.contains("\\users\\") {
        // Find the segment right after `Users\<username>`.
        if let Some(u_idx) = parts.iter().position(|s| s.eq_ignore_ascii_case("users"))
            && u_idx + 2 < parts.len()
        {
            let first = parts[u_idx + 2];
            let localized = match first.to_ascii_lowercase().as_str() {
                "downloads" => Some("Downloads"),
                "desktop" => Some("Desktop"),
                "documents" => Some("Dokumente"),
                "pictures" => Some("Bilder"),
                "videos" => Some("Videos"),
                "music" => Some("Musik"),
                _ => None,
            };
            if let Some(loc) = localized {
                let tail = &parts[u_idx + 3..];
                if tail.is_empty() {
                    return loc.to_string();
                }
                return format!("{loc}\\{}", tail.join("\\"));
            }
        }
    }

    parent_clean.to_string()
}

/// Split of listing indices into Quick Access directories and Recent files (newest first).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HomeSplit {
    pub quick_access: Vec<usize>,
    pub recent: Vec<usize>,
}

/// Build the Home split without mutating the underlying listing. Each item is
/// `(is_folder, accessed, modified, shell_order)`: folders keep the order Windows lists them in
/// (pinned folders first, in pinned order), files are sorted newest first.
pub fn split_items(items: &[(bool, u64, u64, u32)]) -> HomeSplit {
    let mut quick: Vec<(u32, usize)> = Vec::new();
    let mut recent: Vec<(u64, u32, usize)> = Vec::new();
    for (idx, &(is_folder, accessed, modified, order)) in items.iter().enumerate() {
        if is_folder {
            quick.push((order, idx));
        } else {
            let ts = if accessed != 0 { accessed } else { modified };
            recent.push((ts, order, idx));
        }
    }
    quick.sort_unstable();
    recent.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    HomeSplit {
        quick_access: quick.into_iter().map(|(_, i)| i).collect(),
        recent: recent.into_iter().map(|(_, _, i)| i).collect(),
    }
}

/// Quick access tiles per row for a pane this wide.
pub fn quick_columns(pane_w: i32) -> usize {
    ((pane_w - 8) / TILE_PITCH_X).max(1) as usize
}

/// Precomputed document-space layout for the Home view.
#[derive(Clone, Debug)]
pub struct HomeLayout {
    pub left: i32,
    pub right: i32,
    pub cols: usize,
    pub quick_header_y: i32,
    pub quick_collapsed: bool,
    pub quick_items: Vec<(usize, (i32, i32, i32, i32))>,
    pub recent_header_y: i32,
    pub show_favorites: bool,
    pub recent_collapsed: bool,
    pub recent_col_header_y: i32,
    pub recent_items: Vec<(usize, i32)>,
    pub total_h: i32,
}

impl HomeLayout {
    #[cfg(test)]
    pub fn build(
        split: &HomeSplit,
        left: i32,
        right: i32,
        quick_collapsed: bool,
        recent_collapsed: bool,
    ) -> Self {
        Self::build_with_tab(split, left, right, quick_collapsed, recent_collapsed, false)
    }

    pub fn build_with_tab(
        split: &HomeSplit,
        left: i32,
        right: i32,
        quick_collapsed: bool,
        recent_collapsed: bool,
        show_favorites: bool,
    ) -> Self {
        let pane_w = (right - left).max(1);
        let cols = quick_columns(pane_w);
        let quick_header_y = QUICK_HEADER_Y;
        let grid_y = quick_header_y + QUICK_HEADER_H;
        let mut quick_items = Vec::new();
        let recent_header_y = if !quick_collapsed && !split.quick_access.is_empty() {
            for (pos, &idx) in split.quick_access.iter().enumerate() {
                let tx = left + MARGIN_X + (pos % cols) as i32 * TILE_PITCH_X;
                let ty = grid_y + (pos / cols) as i32 * TILE_PITCH_Y;
                quick_items.push((idx, (tx, ty, tx + TILE_W, ty + TILE_H)));
            }
            let rows = split.quick_access.len().div_ceil(cols) as i32;
            grid_y + rows * TILE_PITCH_Y + 9
        } else {
            grid_y + 7
        };

        let recent_col_header_y = recent_header_y + COL_HEADER_OFFSET;
        let mut recent_items = Vec::new();
        let mut end_y = recent_header_y + PILLS_H;
        if !recent_collapsed {
            if show_favorites {
                end_y = recent_col_header_y + 120;
            } else {
                let mut ry = recent_col_header_y + ROWS_OFFSET;
                for &idx in &split.recent {
                    recent_items.push((idx, ry));
                    ry += RECENT_ROW_H;
                }
                end_y = ry + 16;
            }
        }

        Self {
            left,
            right,
            cols,
            quick_header_y,
            quick_collapsed,
            quick_items,
            recent_header_y,
            show_favorites,
            recent_collapsed,
            recent_col_header_y,
            recent_items,
            total_h: (end_y - (HEADER_LINE_Y + 1)).max(1),
        }
    }

    /// `(row_left, row_right, date_text_x, activity_text_x)`. Stock lays the list out in three
    /// columns of 32 + 3k, 2k and the rest, with `k = (W - 148) / 7`.
    pub fn column_xs(&self) -> (i32, i32, i32, i32) {
        let row_x0 = self.left + MARGIN_X;
        let row_x1 = self.right - MARGIN_X;
        let k = f64::from((self.right - self.left - 148).max(0)) / 7.0;
        let date_block = f64::from(self.left + ROW_ICON_X + 32) + 3.0 * k;
        let date_x = (date_block.round() as i32 + 12).max(row_x0 + 244);
        let act_x = ((date_block + 2.0 * k).round() as i32 + 12).max(date_x + 120);
        (row_x0, row_x1, date_x, act_x)
    }

    /// Document rectangles for the inline quick-action buttons on recent row `y0`:
    /// `(folder_rect, dots_rect)`. Returns `None` when the pane is too narrow.
    pub fn row_action_rects(&self, y0: i32) -> Option<(DocRect, DocRect)> {
        let (row_x0, _, date_col_x, _) = self.column_xs();
        let text_x = self.left + ROW_TEXT_X;
        let _ = row_x0;
        // Stock's two icons are centred 68 and 28 px before the date column.
        let half = ROW_ACTION_BTN_SIZE / 2;
        let btn_y = y0 + 23 - half;
        let dots_x0 = date_col_x - 28 - half;
        let dots_x1 = dots_x0 + ROW_ACTION_BTN_SIZE;
        let folder_x0 = date_col_x - 68 - half;
        let folder_x1 = folder_x0 + ROW_ACTION_BTN_SIZE;
        if folder_x0 < text_x + 90 {
            return None;
        }
        Some((
            (folder_x0, btn_y, folder_x1, btn_y + ROW_ACTION_BTN_SIZE),
            (dots_x0, btn_y, dots_x1, btn_y + ROW_ACTION_BTN_SIZE),
        ))
    }

    /// Returns the pill and chevron hit-test target inside the `Neueste` / `Favoriten` header bar
    /// or `Schnellzugriff` header.
    pub fn action_at(
        &self,
        rx: i32,
        ry: i32,
        bottom: i32,
        scroll_y: i32,
        selected_rows: &std::collections::BTreeSet<usize>,
        hovered_item: Option<usize>,
    ) -> Option<HomeAction> {
        if rx < self.left || rx >= self.right || ry <= HEADER_LINE_Y || ry >= bottom {
            return None;
        }
        let doc_y = ry + scroll_y;
        let x = rx - self.left;
        if self.in_quick_header(x, doc_y) {
            return Some(HomeAction::ToggleQuickCollapse);
        }
        if doc_y >= self.recent_header_y && doc_y < self.recent_header_y + PILLS_H {
            if (MARGIN_X..CHEVRON_HIT_X).contains(&x) {
                return Some(HomeAction::ToggleRecentCollapse);
            }
            if (PILL_LEFT_X..PILL_LEFT_X + RECENT_PILL_W).contains(&x) {
                return Some(HomeAction::SwitchRecentTab);
            }
            let fav_x = PILL_LEFT_X + RECENT_PILL_W + PILL_GAP;
            if (fav_x..fav_x + FAV_PILL_W).contains(&x) {
                return Some(HomeAction::SwitchFavoritesTab);
            }
        }
        if !self.recent_collapsed && !self.show_favorites {
            for &(idx, y0) in &self.recent_items {
                if doc_y >= y0 && doc_y < y0 + RECENT_ROW_H {
                    let show_btns = selected_rows.contains(&idx) || hovered_item == Some(idx);
                    if show_btns && let Some((folder_r, dots_r)) = self.row_action_rects(y0) {
                        if rx >= folder_r.0
                            && rx < folder_r.2
                            && doc_y >= folder_r.1
                            && doc_y < folder_r.3
                        {
                            return Some(HomeAction::OpenParentFolder(idx));
                        }
                        if rx >= dots_r.0 && rx < dots_r.2 && doc_y >= dots_r.1 && doc_y < dots_r.3
                        {
                            return Some(HomeAction::OpenRowMenu(idx));
                        }
                    }
                    break;
                }
            }
        }
        None
    }

    fn in_quick_header(&self, x: i32, doc_y: i32) -> bool {
        (MARGIN_X..MARGIN_X + QUICK_HEADER_W).contains(&x)
            && (self.quick_header_y..self.quick_header_y + QUICK_HEADER_H).contains(&doc_y)
    }

    /// Returns the collapse-state key if `(rx, ry)` hits either section header chevron.
    pub fn header_key_at(&self, rx: i32, ry: i32, scroll_y: i32) -> Option<&'static str> {
        if rx < self.left || rx >= self.right || ry <= HEADER_LINE_Y {
            return None;
        }
        let doc_y = ry + scroll_y;
        let x = rx - self.left;
        if self.in_quick_header(x, doc_y) {
            return Some(QUICK_HEADER_KEY);
        }
        if (self.recent_header_y..self.recent_header_y + PILLS_H).contains(&doc_y)
            && (MARGIN_X..CHEVRON_HIT_X).contains(&x)
        {
            return Some(RECENT_HEADER_KEY);
        }
        None
    }

    /// Item hit-test in reference screen coordinates.
    pub fn item_at(&self, rx: i32, ry: i32, bottom: i32, scroll_y: i32) -> Option<usize> {
        if rx < self.left || rx >= self.right || ry <= HEADER_LINE_Y || ry >= bottom {
            return None;
        }
        let doc_y = ry + scroll_y;
        for &(idx, r) in &self.quick_items {
            if rx >= r.0 && rx < r.2 && doc_y >= r.1 && doc_y < r.3 {
                return Some(idx);
            }
        }
        let row_x0 = self.left + MARGIN_X;
        let row_x1 = self.right - MARGIN_X;
        if rx >= row_x0 && rx < row_x1 {
            for &(idx, y0) in &self.recent_items {
                if doc_y >= y0 && doc_y < y0 + RECENT_ROW_H {
                    return Some(idx);
                }
            }
        }
        None
    }

    /// The highlight stock draws for an item, inside its cell, and whether it is a tile.
    pub fn highlight_of(&self, idx: usize) -> Option<(DocRect, bool)> {
        let tile = self.quick_items.iter().any(|&(i, _)| i == idx);
        self.rect_of(idx)
            .map(|cell| (highlight_rect(cell, tile), tile))
    }

    /// Document rectangle `(x0, y0, x1, y1)` for item `idx`.
    pub fn rect_of(&self, idx: usize) -> Option<(i32, i32, i32, i32)> {
        if let Some(&(_, r)) = self.quick_items.iter().find(|&&(i, _)| i == idx) {
            return Some(r);
        }
        self.recent_items
            .iter()
            .find(|&&(i, _)| i == idx)
            .map(|&(_, y0)| {
                (
                    self.left + MARGIN_X,
                    y0,
                    self.right - MARGIN_X,
                    y0 + RECENT_ROW_H,
                )
            })
    }

    /// All items whose document rectangle intersects `doc_rect`.
    pub fn items_in_doc_rect(&self, doc_rect: (i32, i32, i32, i32)) -> Vec<usize> {
        let mut out = Vec::new();
        for &(idx, r) in &self.quick_items {
            if doc_rect.0 < r.2 && doc_rect.2 > r.0 && doc_rect.1 < r.3 && doc_rect.3 > r.1 {
                out.push(idx);
            }
        }
        let row_x0 = self.left + MARGIN_X;
        let row_x1 = self.right - MARGIN_X;
        if doc_rect.0 < row_x1 && doc_rect.2 > row_x0 {
            for &(idx, y0) in &self.recent_items {
                if doc_rect.1 < y0 + RECENT_ROW_H && doc_rect.3 > y0 {
                    out.push(idx);
                }
            }
        }
        out
    }

    /// Keyboard navigation step across Quick Access tiles and Recent rows.
    pub fn step(&self, cur: Option<usize>, dir: crate::view_modes::NavDir) -> Option<usize> {
        use crate::view_modes::NavDir;
        let mut order = Vec::with_capacity(self.quick_items.len() + self.recent_items.len());
        for &(i, _) in &self.quick_items {
            order.push(i);
        }
        for &(i, _) in &self.recent_items {
            order.push(i);
        }
        if order.is_empty() {
            return None;
        }
        let pos = cur
            .and_then(|c| order.iter().position(|&i| i == c))
            .unwrap_or(0);
        let qlen = self.quick_items.len();
        let next_pos = match dir {
            NavDir::Home => 0,
            NavDir::End => order.len() - 1,
            NavDir::Left => pos.saturating_sub(1),
            NavDir::Right => (pos + 1).min(order.len() - 1),
            NavDir::Up => {
                if pos < qlen {
                    pos.saturating_sub(self.cols)
                } else if pos == qlen && qlen > 0 {
                    qlen - 1
                } else {
                    pos.saturating_sub(1)
                }
            }
            NavDir::Down => {
                if pos < qlen {
                    if pos + self.cols < qlen {
                        pos + self.cols
                    } else if qlen < order.len() {
                        qlen
                    } else {
                        pos
                    }
                } else {
                    (pos + 1).min(order.len() - 1)
                }
            }
            NavDir::PageUp => pos.saturating_sub(8),
            NavDir::PageDown => (pos + 8).min(order.len() - 1),
        };
        Some(order[next_pos])
    }
}

/// Stock's highlight inside a Quick access tile's cell (264 by 58 of 270 by 60) or a recent
/// file's row (40 of 44 high), 3 px in from both sides (measured 2026-12-24).
pub fn highlight_rect((x0, y0, x1, y1): DocRect, tile: bool) -> DocRect {
    (x0 + 3, y0 + 3, x1 - 3, if tile { y1 + 1 } else { y1 - 1 })
}

/// Coverage of the six by six pixels at a corner of stock's highlights: a tile, a recent row, and
/// the fill inside their 2 px borders (measured 2026-12-24).
const TILE_CORNER: [[f32; 6]; 6] = [
    [0.0, 0.0, 0.31, 0.75, 0.95, 1.0],
    [0.0, 0.67, 1.0, 1.0, 1.0, 1.0],
    [0.31, 1.0, 1.0, 1.0, 1.0, 1.0],
    [0.75, 1.0, 1.0, 1.0, 1.0, 1.0],
    [0.95, 1.0, 1.0, 1.0, 1.0, 1.0],
    [1.0, 1.0, 1.0, 1.0, 1.0, 1.0],
];
const ROW_CORNER: [[f32; 6]; 6] = [
    [0.0, 0.0, 0.13, 0.57, 0.93, 1.0],
    [0.0, 0.36, 1.0, 1.0, 1.0, 1.0],
    [0.13, 1.0, 1.0, 1.0, 1.0, 1.0],
    [0.52, 1.0, 1.0, 1.0, 1.0, 1.0],
    [0.9, 1.0, 1.0, 1.0, 1.0, 1.0],
    [1.0, 1.0, 1.0, 1.0, 1.0, 1.0],
];
const TILE_INNER: [[f32; 4]; 4] = [
    [0.08, 0.55, 0.92, 1.0],
    [0.55, 1.0, 1.0, 1.0],
    [0.9, 1.0, 1.0, 1.0],
    [1.0, 1.0, 1.0, 1.0],
];
const ROW_INNER: [[f32; 4]; 4] = [
    [0.08, 0.68, 0.97, 1.0],
    [0.6, 1.0, 1.0, 1.0],
    [0.95, 1.0, 1.0, 1.0],
    [1.0, 1.0, 1.0, 1.0],
];

/// A rectangle with the corner pixels covered as `corner` says, blended over `behind` and clipped
/// to `clip`.
#[cfg(windows)]
fn fill_shape<const N: usize>(
    canvas: &mut reforge_ui::Canvas,
    (x0, y0, x1, y1): DocRect,
    corner: &[[f32; N]; N],
    rgb: u32,
    behind: u32,
    clip: (i32, i32, i32, i32),
) {
    let mut put = |x: i32, y: i32, w: i32, color: u32| {
        let (left, right) = (x.max(clip.0), (x + w).min(clip.2));
        if y >= clip.1 && y < clip.3 && left < right {
            canvas.fill_rect(left, y, right - left, 1, color);
        }
    };
    let n = N as i32;
    for y in y0..y1 {
        let from_edge = (y - y0).min(y1 - 1 - y);
        match usize::try_from(from_edge).ok().and_then(|i| corner.get(i)) {
            Some(row) if x1 - x0 >= 2 * n => {
                put(x0 + n, y, x1 - x0 - 2 * n, rgb);
                for (i, &covered) in (0..).zip(row) {
                    let color = crate::hover::blend_rgb(behind, rgb, covered);
                    put(x0 + i, y, 1, color);
                    put(x1 - 1 - i, y, 1, color);
                }
            }
            _ => put(x0, y, x1 - x0, rgb),
        }
    }
}

/// Stock's highlight of a `Start` item: `fill`, with a 2 px `border` if it has one.
#[cfg(windows)]
fn draw_highlight(
    canvas: &mut reforge_ui::Canvas,
    rect: DocRect,
    tile: bool,
    fill: u32,
    border: Option<u32>,
    clip: (i32, i32, i32, i32),
) {
    use reforge_ui::theme;
    let (outer, inner) = if tile {
        (&TILE_CORNER, &TILE_INNER)
    } else {
        (&ROW_CORNER, &ROW_INNER)
    };
    match border {
        Some(border) => {
            fill_shape(canvas, rect, outer, border, theme::LIST_BG, clip);
            let within = (rect.0 + 2, rect.1 + 2, rect.2 - 2, rect.3 - 2);
            fill_shape(canvas, within, inner, fill, border, clip);
        }
        None => fill_shape(canvas, rect, outer, fill, theme::LIST_BG, clip),
    }
}

/// Draw a filled rounded pill (used for the signature Win11 `Neueste` `#4cc2ff` button).
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn draw_rounded_pill(
    canvas: &mut reforge_ui::Canvas,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    radius: i32,
    rgb: u32,
    behind: u32,
    clip: (i32, i32, i32, i32),
) {
    let r = radius.min(h / 2).min(w / 2).max(0);
    let mut put = |x: i32, y: i32, width: i32, color: u32| {
        let (left, right) = (x.max(clip.0), (x + width).min(clip.2));
        if y >= clip.1 && y < clip.3 && left < right {
            canvas.fill_rect(left, y, right - left, 1, color);
        }
    };
    for row in 0..h {
        let py = y + row;
        // How far this row sits from the end circles' centre line, in pixels.
        let off = if row < r {
            r - row
        } else if row >= h - r {
            row - (h - r) + 1
        } else {
            put(x, py, w, rgb);
            continue;
        };
        // Smooth ends: each pixel is covered as much as the circle covers its four sub rows.
        let edge = |step: i32| {
            let dy = f64::from(off) - 1.0 + (f64::from(step) + 0.5) / 4.0;
            let rf = f64::from(r);
            rf - (rf * rf - dy * dy).max(0.0).sqrt()
        };
        let edges = [edge(0), edge(1), edge(2), edge(3)];
        for i in 0..r {
            let covered: f64 = edges
                .iter()
                .map(|e| (f64::from(i + 1) - e).clamp(0.0, 1.0))
                .sum::<f64>()
                / 4.0;
            let color = crate::hover::blend_rgb(behind, rgb, covered as f32);
            put(x + i, py, 1, color);
            put(x + w - 1 - i, py, 1, color);
        }
        put(x + r, py, w - 2 * r, rgb);
    }
}

/// The open section arrow, 12 by 7, measured on stock on 2026-12-24. The collapsed one is its
/// mirror image across the diagonal.
#[cfg(windows)]
const SECTION_CHEVRON: [(i32, i32, u32); 34] = [
    (0, 0, 0xe6e6e6),
    (1, 0, 0x676767),
    (10, 0, 0x676767),
    (11, 0, 0xe6e6e6),
    (0, 1, 0x676767),
    (1, 1, 0xeeeeee),
    (2, 1, 0x676767),
    (9, 1, 0x676767),
    (10, 1, 0xeeeeee),
    (11, 1, 0x676767),
    (1, 2, 0x676767),
    (2, 2, 0xeeeeee),
    (3, 2, 0x676767),
    (8, 2, 0x676767),
    (9, 2, 0xeeeeee),
    (10, 2, 0x676767),
    (2, 3, 0x676767),
    (3, 3, 0xeeeeee),
    (4, 3, 0x676767),
    (7, 3, 0x676767),
    (8, 3, 0xeeeeee),
    (9, 3, 0x676767),
    (3, 4, 0x676767),
    (4, 4, 0xeeeeee),
    (5, 4, 0x676767),
    (6, 4, 0x676767),
    (7, 4, 0xeeeeee),
    (8, 4, 0x676767),
    (4, 5, 0x676767),
    (5, 5, 0xeeeeee),
    (6, 5, 0xeeeeee),
    (7, 5, 0x676767),
    (5, 6, 0x676767),
    (6, 6, 0x676767),
];

#[cfg(windows)]
thread_local! {
    static HOME_GLYPHS: reforge_kit::glyphs::Glyphs = reforge_kit::glyphs::Glyphs::new(14);
    static PILL_GLYPHS: reforge_kit::glyphs::Glyphs = reforge_kit::glyphs::Glyphs::new(16);
    static PIN_GLYPHS: reforge_kit::glyphs::Glyphs = reforge_kit::glyphs::Glyphs::new(11);
    static BODY: crate::uitext::UiText = crate::uitext::UiText::new(12, 400);
    static COLUMN: crate::uitext::UiText = crate::uitext::UiText::new(14, 400);
    static TITLE: crate::uitext::UiText = crate::uitext::UiText::new(14, 600);
}

/// Section chevron centred on `(cx, cy)`: pointing down when open, right when collapsed.
#[cfg(windows)]
fn draw_section_chevron(
    canvas: &mut reforge_ui::Canvas,
    cx: i32,
    cy: i32,
    collapsed: bool,
    clip: (i32, i32, i32, i32),
) {
    for &(dx, dy, rgb) in &SECTION_CHEVRON {
        let (px, py) = if collapsed {
            (cx - 3 + dy, cy - 6 + dx)
        } else {
            (cx - 6 + dx, cy - 3 + dy)
        };
        if px >= clip.0 && px < clip.2 && py >= clip.1 && py < clip.3 {
            canvas.fill_rect(px, py, 1, 1, rgb);
        }
    }
}

/// Paint the Windows 11 `Start` (Home) view.
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub fn paint(
    canvas: &mut reforge_ui::Canvas,
    shell: &mut reforge_shell::ShellInfo,
    thumbs: Option<&reforge_shell::thumbnails::ThumbnailService>,
    listing: &reforge_shell::Listing,
    namespace: &crate::window::places::NamespaceView,
    icons: &mut [Option<Option<reforge_shell::Icon>>],
    selection: &crate::selection::Selection,
    layout: &HomeLayout,
    bottom: i32,
    scroll_y: i32,
    origin_x: i32,
    hover: &crate::hover::HoverEngine,
    dirty: Option<crate::hover::DirtyRect>,
) {
    use crate::hover::{HoverTarget, blend_rgb, intersect_rect};
    use reforge_ui::theme;

    let pane_rect = (layout.left, HEADER_LINE_Y, layout.right, bottom);
    let clear_rect = match dirty {
        Some(d) => match intersect_rect(d, pane_rect) {
            Some(r) => r,
            None => return,
        },
        None => pane_rect,
    };

    canvas.fill_rect(
        clear_rect.0,
        clear_rect.1,
        clear_rect.2 - clear_rect.0,
        clear_rect.3 - clear_rect.1,
        theme::LIST_BG,
    );
    if clear_rect.1 <= HEADER_LINE_Y {
        canvas.fill_rect(
            clear_rect.0,
            HEADER_LINE_Y,
            clear_rect.2 - clear_rect.0,
            1,
            theme::HEADER_LINE,
        );
    }

    let content_top = HEADER_LINE_Y + 1;
    let pane_clip = (
        clear_rect.0.max(layout.left),
        clear_rect.1.max(content_top),
        clear_rect.2.min(layout.right),
        clear_rect.3.min(bottom),
    );
    if pane_clip.0 >= pane_clip.2 || pane_clip.1 >= pane_clip.3 {
        return;
    }
    let left = layout.left;
    let text = |canvas: &mut reforge_ui::Canvas,
                font: &'static std::thread::LocalKey<crate::uitext::UiText>,
                x: i32,
                y: i32,
                label: &str,
                color: u32,
                clip: (i32, i32, i32, i32)| {
        font.with(|f| f.draw_clipped(canvas, x, y, label, color, clip));
    };
    let fit = |label: &str, width: i32| BODY.with(|f| f.fit(label, width.max(20)));
    let glyph = |canvas: &mut reforge_ui::Canvas,
                 set: &'static std::thread::LocalKey<reforge_kit::glyphs::Glyphs>,
                 at: (i32, i32),
                 code: &str,
                 color: u32,
                 bg: u32,
                 height: i32| {
        // Glyphs draw unclipped, so they are only drawn when wholly inside the pane.
        if at.1 < content_top || at.1 + height > pane_clip.3 {
            return;
        }
        set.with(|g| {
            g.draw(
                canvas,
                at,
                code,
                color,
                255,
                reforge_ui::TextSurface {
                    premultiplied: bg,
                    alpha: 255,
                    backdrop: bg,
                },
            );
        });
    };

    // 1. Schnellzugriff header.
    let qhy = layout.quick_header_y - scroll_y;
    if qhy + QUICK_HEADER_H > pane_clip.1 && qhy < pane_clip.3 {
        draw_section_chevron(
            canvas,
            left + CHEVRON_CX,
            qhy + 21,
            layout.quick_collapsed,
            pane_clip,
        );
        text(
            canvas,
            &TITLE,
            left + TITLE_X,
            qhy + 12,
            "Schnellzugriff",
            TEXT_PRIMARY,
            pane_clip,
        );
    }

    let draw_item_icon = |c: &mut reforge_ui::Canvas,
                          sh: &mut reforge_shell::ShellInfo,
                          ic_cache: &mut [Option<Option<reforge_shell::Icon>>],
                          i: usize,
                          is_folder_tile: bool,
                          size: i32,
                          ix: i32,
                          iy: i32,
                          clip: (i32, i32, i32, i32)| {
        let entry = *listing.entry(i);
        let row = namespace.row(i);
        let path = row.filesystem.as_ref().unwrap_or(&row.id);
        let name = listing.name(i);
        if !is_folder_tile
            && let Some(t) = thumbs
            && row.filesystem.is_some()
        {
            let ext = crate::view_modes::render::item_extension(path, &name);
            if is_recent_thumbnail_ext(&ext) {
                let (exact, _) = t.get_or_request_with_fallback(
                    path,
                    path,
                    size,
                    entry.modified,
                    &ext,
                    true,
                    false,
                );
                if let Some(bmp) = exact.flatten() {
                    let bx = ix + (size - bmp.w) / 2;
                    let by = iy + (size - bmp.h) / 2;
                    crate::view_modes::render::blit_thumb(
                        c,
                        &bmp,
                        bx,
                        by,
                        clip,
                        entry.is_hidden(),
                        origin_x,
                    );
                    return;
                }
            }
        }
        let icon = if let Some(cached) = ic_cache.get(i).copied().flatten() {
            cached
        } else {
            let (ic, is_final) = sh.icon_or_placeholder(path, &name, is_folder_tile);
            if is_final && let Some(slot) = ic_cache.get_mut(i) {
                *slot = Some(ic);
            }
            ic
        };
        if let Some(icon) = icon {
            if let Some(bmp) = sh.sized_icon_bitmap(&icon, size) {
                let bx = ix + (size - bmp.w) / 2;
                let by = iy + (size - bmp.h) / 2;
                crate::view_modes::render::blit_thumb(
                    c,
                    &bmp,
                    bx,
                    by,
                    clip,
                    entry.is_hidden(),
                    origin_x,
                );
            } else {
                reforge_shell::draw_sized_icon(&icon, c.hdc(), ix, iy, size, entry.is_hidden());
            }
        }
    };
    let location = |i: usize| -> String { location_text(namespace.row(i)) };

    // 2. Quick access tiles.
    for &(i, r) in &layout.quick_items {
        let (tx, ty) = (r.0, r.1 - scroll_y);
        let (tx1, ty1) = (r.2, r.3 - scroll_y);
        let clip = (
            tx.max(pane_clip.0),
            ty.max(pane_clip.1),
            tx1.min(pane_clip.2),
            ty1.min(pane_clip.3),
        );
        if clip.0 >= clip.2 || clip.1 >= clip.3 {
            continue;
        }
        let ha = hover.alpha_for(HoverTarget::ListItem(i));
        let shape = highlight_rect((tx, ty, tx1, ty1), true);
        let shape_clip = (
            shape.0.max(pane_clip.0),
            shape.1.max(pane_clip.1),
            shape.2.min(pane_clip.2),
            shape.3.min(pane_clip.3),
        );
        let tile_bg = if selection.rows.contains(&i) {
            draw_highlight(canvas, shape, true, SEL_FILL, Some(SEL_BORDER), shape_clip);
            SEL_FILL
        } else if ha > 0.0 {
            let fill = blend_rgb(theme::LIST_BG, HOVER_FILL, ha);
            let border = blend_rgb(theme::LIST_BG, TILE_HOVER_BORDER, ha);
            draw_highlight(canvas, shape, true, fill, Some(border), shape_clip);
            fill
        } else {
            theme::LIST_BG
        };

        draw_item_icon(
            canvas,
            shell,
            icons,
            i,
            true,
            TILE_ICON,
            tx + TILE_ICON_X,
            ty + 8,
            clip,
        );
        let name = fit(&listing.name(i), TILE_TEXT_W);
        text(
            canvas,
            &BODY,
            tx + TILE_TEXT_X,
            ty + 8,
            &name,
            TEXT_PRIMARY,
            clip,
        );
        let hint = fit(&location(i), TILE_TEXT_W);
        text(
            canvas,
            &BODY,
            tx + TILE_TEXT_X,
            ty + 24,
            &hint,
            TEXT_SECONDARY,
            clip,
        );
        if namespace.row(i).home_pinned {
            glyph(
                canvas,
                &PIN_GLYPHS,
                (tx + TILE_TEXT_X + 3, ty + 43),
                "\u{E841}",
                // Stock's pin turns white on a highlighted tile.
                if ha > 0.0 || selection.rows.contains(&i) {
                    TEXT_PRIMARY
                } else {
                    PIN_COLOR
                },
                tile_bg,
                11,
            );
        }
    }

    // 3. Collapse chevron and the "Neueste" / "Favoriten" pills.
    let section_y = layout.recent_header_y - scroll_y;
    if section_y + PILLS_H > pane_clip.1 && section_y < pane_clip.3 {
        draw_section_chevron(
            canvas,
            left + CHEVRON_CX,
            section_y + 24,
            layout.recent_collapsed,
            pane_clip,
        );
        let recent_x = left + PILL_LEFT_X;
        let pills = [
            (
                recent_x,
                RECENT_PILL_W,
                !layout.show_favorites,
                "\u{E823}",
                "Neueste",
            ),
            (
                recent_x + RECENT_PILL_W + PILL_GAP,
                FAV_PILL_W,
                layout.show_favorites,
                "\u{E734}",
                "Favoriten",
            ),
        ];
        for (px, width, active, code, label) in pills {
            if px + width >= layout.right {
                continue;
            }
            let (fill, fg) = if active {
                (PILL_ACTIVE_FILL, PILL_ACTIVE_TEXT)
            } else {
                (PILL_IDLE_FILL, TEXT_PRIMARY)
            };
            draw_rounded_pill(
                canvas,
                px,
                section_y + PILL_TOP,
                width,
                PILL_H,
                PILL_RADIUS,
                fill,
                theme::LIST_BG,
                pane_clip,
            );
            glyph(
                canvas,
                &PILL_GLYPHS,
                (px + 12, section_y + PILL_TOP + 8),
                code,
                fg,
                fill,
                16,
            );
            text(
                canvas,
                &COLUMN,
                px + 36,
                section_y + PILL_TOP + 5,
                label,
                fg,
                pane_clip,
            );
        }
    }

    if layout.recent_collapsed {
        return;
    }

    // Empty state for the `Favoriten` tab.
    if layout.show_favorites {
        let ey = layout.recent_col_header_y - scroll_y + 24;
        if ey < pane_clip.3 {
            let lines = [
                (ey, "Keine Favoriten vorhanden", TEXT_PRIMARY),
                (
                    ey + 24,
                    "Klicken Sie mit der rechten Maustaste auf eine Datei und wählen Sie \"Zu Favoriten hinzufügen\".",
                    TEXT_SECONDARY,
                ),
            ];
            let center_x = (layout.left + layout.right) / 2;
            for (y, line, color) in lines {
                let x = (center_x - BODY.with(|f| f.width(line)) / 2).max(left + 12);
                text(canvas, &BODY, x, y, line, color, pane_clip);
            }
        }
        return;
    }

    // Column headers.
    let (row_x0, row_x1, date_x, act_x) = layout.column_xs();
    let chy = layout.recent_col_header_y - scroll_y;
    if chy + COL_HEADER_H > pane_clip.1 && chy < pane_clip.3 {
        for (x, label) in [
            (left + ROW_ICON_X, "Name"),
            (date_x, "Letzter Zugriff"),
            (act_x, "Aktivität"),
        ] {
            if x + 40 < row_x1 {
                text(canvas, &COLUMN, x, chy + 3, label, TEXT_PRIMARY, pane_clip);
            }
        }
    }

    // 4. Recent two-line rows.
    for &(i, y0) in &layout.recent_items {
        let ry = y0 - scroll_y;
        let clip = (
            row_x0.max(pane_clip.0),
            ry.max(pane_clip.1),
            row_x1.min(pane_clip.2),
            (ry + RECENT_ROW_H).min(pane_clip.3),
        );
        if clip.0 >= clip.2 || clip.1 >= clip.3 {
            continue;
        }
        let ha = hover.alpha_for(HoverTarget::ListItem(i));
        let selected = selection.rows.contains(&i);
        let hovered = ha > 0.0;
        let shape = highlight_rect((row_x0, ry, row_x1, ry + RECENT_ROW_H), false);
        let shape_clip = (
            shape.0.max(pane_clip.0),
            shape.1.max(pane_clip.1),
            shape.2.min(pane_clip.2),
            shape.3.min(pane_clip.3),
        );
        let row_bg = if selected {
            draw_highlight(canvas, shape, false, SEL_FILL, Some(SEL_BORDER), shape_clip);
            SEL_FILL
        } else if hovered {
            let fill = blend_rgb(theme::LIST_BG, HOVER_FILL, ha);
            draw_highlight(canvas, shape, false, fill, None, shape_clip);
            fill
        } else {
            theme::LIST_BG
        };

        draw_item_icon(
            canvas,
            shell,
            icons,
            i,
            false,
            ICON_SIZE,
            left + ROW_ICON_X,
            ry + 7,
            clip,
        );
        let entry = *listing.entry(i);
        let text_x = left + ROW_TEXT_X;
        let action_rects = if selected || hovered {
            layout.row_action_rects(y0)
        } else {
            None
        };
        let text_right = action_rects.map(|(fr, _)| fr.0 - 10).unwrap_or(date_x - 24);
        let name = fit(&listing.name(i), text_right - text_x);
        let hint = fit(&location(i), text_right - text_x);
        let name_y = if hint.is_empty() { ry + 15 } else { ry + 7 };
        text(canvas, &BODY, text_x, name_y, &name, TEXT_PRIMARY, clip);
        if !hint.is_empty() {
            text(canvas, &BODY, text_x, ry + 23, &hint, TEXT_SECONDARY, clip);
        }

        if let Some((folder_r, dots_r)) = action_rects {
            for (r, code) in [(folder_r, "\u{E838}"), (dots_r, "\u{E712}")] {
                let at = (
                    r.0 + (ROW_ACTION_BTN_SIZE - 16) / 2,
                    r.1 - scroll_y + (ROW_ACTION_BTN_SIZE - 16) / 2,
                );
                glyph(canvas, &PILL_GLYPHS, at, code, TEXT_PRIMARY, row_bg, 16);
            }
        }

        let ts = if entry.accessed != 0 {
            entry.accessed
        } else {
            entry.modified
        };
        if ts != 0 {
            let date = reforge_shell::date_time(ts);
            text(canvas, &BODY, date_x, ry + 15, &date, TEXT_SECONDARY, clip);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_match_stocks_measured_rectangles() {
        // A 1260 px window: the pane from 277 to 1252.
        assert_eq!(
            highlight_rect((288, 293, 1241, 337), false),
            (291, 296, 1238, 336)
        );
        assert_eq!(
            highlight_rect((288, 181, 558, 241), true),
            (291, 184, 555, 242)
        );
    }

    #[test]
    fn recognizes_home_clsid_case_insensitively() {
        assert!(is_home_namespace_id(
            "::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}"
        ));
        assert!(is_home_namespace_id(
            "shell:::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}"
        ));
        assert!(is_home_namespace_id(
            "pidl:14001f500e3174f8b7b6dc47bc84b9e6b38f59030000"
        ));
        assert!(!is_home_namespace_id(
            "::{374de290-123f-4565-9164-39c4925e467b}"
        ));
    }

    #[test]
    fn splits_folders_and_sorts_recent_newest_first() {
        // (is_folder, accessed, modified, shell_order)
        let items = vec![
            (false, 100, 500, 0),
            (true, 0, 0, 4),
            (false, 0, 400, 1),
            (false, 900, 10, 2),
            (true, 0, 0, 3),
        ];
        let split = split_items(&items);
        // Folders keep the shell's order, not the listing's.
        assert_eq!(split.quick_access, vec![4, 1]);
        // Item 3 (accessed 900), Item 2 (fallback modified 400), Item 0 (accessed 100).
        assert_eq!(split.recent, vec![3, 2, 0]);
    }

    #[test]
    fn formats_parent_hints_cleanly() {
        assert_eq!(
            format_parent_hint(Some("C:\\Users\\User\\Downloads\\file.pdf"), false),
            "Downloads"
        );
        assert_eq!(
            format_parent_hint(
                Some("C:\\Users\\User\\Pictures\\Screenshots\\shot.png"),
                false
            ),
            "Bilder\\Screenshots"
        );
        assert_eq!(
            format_parent_hint(Some("X:\\.Development\\Projects"), true),
            "X:\\.Development"
        );
        assert_eq!(format_parent_hint(Some("X:\\Projects"), true), "X:\\");
        assert_eq!(format_parent_hint(None, false), "");
    }

    #[test]
    fn home_layout_handles_collapse_hit_test_and_keyboard_nav() {
        use crate::view_modes::NavDir;
        let split = HomeSplit {
            quick_access: vec![0, 1, 2, 3, 4],
            recent: vec![5, 6],
        };
        let layout = HomeLayout::build(&split, 277, 1592, false, false);
        assert_eq!(layout.cols, 4);
        assert_eq!(layout.quick_items.len(), 5);
        assert_eq!(layout.recent_items.len(), 2);

        let pill_x = 277 + PILL_LEFT_X;
        assert_eq!(
            layout.header_key_at(320, layout.quick_header_y + 10, 0),
            Some(QUICK_HEADER_KEY)
        );
        assert_eq!(
            layout.header_key_at(277 + CHEVRON_CX, layout.recent_header_y + 10, 0),
            Some(RECENT_HEADER_KEY)
        );
        let sel = std::collections::BTreeSet::from([5usize]);
        assert_eq!(
            layout.action_at(
                pill_x + 20,
                layout.recent_header_y + 10,
                1000,
                0,
                &sel,
                None
            ),
            Some(HomeAction::SwitchRecentTab)
        );
        assert_eq!(
            layout.action_at(
                pill_x + RECENT_PILL_W + PILL_GAP + 20,
                layout.recent_header_y + 10,
                1000,
                0,
                &sel,
                None
            ),
            Some(HomeAction::SwitchFavoritesTab)
        );
        let r5_y0 = layout.recent_items[0].1;
        let (fr, dr) = layout.row_action_rects(r5_y0).expect("row action rects");
        assert_eq!(
            layout.action_at(fr.0 + 4, fr.1 + 4, 1000, 0, &sel, None),
            Some(HomeAction::OpenParentFolder(5))
        );
        assert_eq!(
            layout.action_at(dr.0 + 4, dr.1 + 4, 1000, 0, &sel, None),
            Some(HomeAction::OpenRowMenu(5))
        );

        let r0 = layout.quick_items[0].1;
        assert_eq!(layout.item_at(r0.0 + 10, r0.1 + 10, 1000, 0), Some(0));
        assert_eq!(layout.step(Some(0), NavDir::Down), Some(4));
        assert_eq!(layout.step(Some(4), NavDir::Down), Some(5));
        assert_eq!(layout.step(Some(5), NavDir::Down), Some(6));
        assert_eq!(layout.step(Some(5), NavDir::Up), Some(4));

        let collapsed = HomeLayout::build(&split, 277, 1592, true, true);
        assert!(collapsed.quick_items.is_empty());
        assert!(collapsed.recent_items.is_empty());

        let favs = HomeLayout::build_with_tab(&split, 277, 1592, false, false, true);
        assert!(favs.show_favorites);
        assert!(favs.recent_items.is_empty());
    }

    #[test]
    fn layout_matches_stock_positions() {
        // Stock at a 1280 px window: pane 277..1272, five rows of three tiles.
        let split = HomeSplit {
            quick_access: (0..15).collect(),
            recent: vec![15, 16],
        };
        let open = HomeLayout::build(&split, 277, 1272, false, false);
        assert_eq!(open.cols, 3);
        assert_eq!(open.quick_items[0].1.0, 288);
        assert_eq!(open.quick_items[0].1.1, 181);
        assert_eq!(open.quick_items[4].1.0, 572);
        assert_eq!(open.quick_items[4].1.1, 241);
        assert_eq!(open.recent_header_y, 490);
        assert_eq!(open.recent_col_header_y, 552);
        assert_eq!(open.recent_items[0].1, 595);
        let shut = HomeLayout::build(&split, 277, 1272, true, false);
        assert_eq!(shut.recent_header_y, 188);
        assert_eq!(shut.recent_items[0].1, 293);
        assert_eq!(shut.column_xs(), (288, 1261, 774, 1016));
        // 1600 and 1920 px windows.
        let wide = HomeLayout::build(&split, 277, 1592, true, false);
        assert_eq!((wide.column_xs().2, wide.column_xs().3), (911, 1245));
        let full = HomeLayout::build(&split, 277, 1912, false, false);
        assert_eq!(full.cols, 5);
        assert_eq!(full.column_xs().2, 1048);
    }

    #[test]
    fn filter_entries_select_by_extension() {
        assert_eq!(RecentFilter::MENU.len(), 7);
        assert!(RecentFilter::All.matches("anything"));
        assert!(RecentFilter::Word.matches(".DOCX"));
        assert!(RecentFilter::Pictures.matches("png"));
        assert!(!RecentFilter::Pictures.matches("mp4"));
        assert!(RecentFilter::Videos.matches("mp4"));
        assert!(RecentFilter::Pdf.matches("pdf") && !RecentFilter::Pdf.matches("docx"));
    }

    #[test]
    fn quick_access_filter_rejects_files_and_archives() {
        const SFGAO_BROWSABLE: u32 = 0x0800_0000;
        assert!(is_archive_or_web_file_ext("C:\\Users\\a\\hello.html"));
        assert!(is_archive_or_web_file_ext("C:\\Users\\a\\pack.ZIP"));
        assert!(!is_archive_or_web_file_ext("X:\\.Development"));
        assert!(!is_archive_or_web_file_ext("C:\\Users\\a\\Downloads"));

        assert!(!is_quick_access_folder(
            true,
            SFGAO_BROWSABLE,
            Some("X:\\Projects\\hello.html"),
            Some(false)
        ));
        assert!(!is_quick_access_folder(
            true,
            SFGAO_FOLDER,
            Some("C:\\Users\\a\\Downloads\\NRW-Datenstrukturen.zip"),
            Some(false)
        ));
        assert!(is_quick_access_folder(
            true,
            SFGAO_FOLDER,
            Some("X:\\.Development"),
            Some(true)
        ));
        assert!(is_quick_access_folder(true, SFGAO_FOLDER, None, None));
        assert!(!is_quick_access_folder(true, SFGAO_BROWSABLE, None, None));
    }

    #[test]
    fn recent_thumbnail_ext_matches_images_and_videos_only() {
        for ext in ["png", ".JPG", "avif", "webp", "mp4", "mkv", "mov"] {
            assert!(is_recent_thumbnail_ext(ext), "{ext}");
        }
        for ext in ["docx", "pdf", "txt", "json", "m4a", "zip", "html", ""] {
            assert!(!is_recent_thumbnail_ext(ext), "{ext}");
        }
    }

    #[test]
    fn no_em_dash_in_home_view() {
        assert!(!include_str!("home_view.rs").contains('\u{2014}'));
    }
}
