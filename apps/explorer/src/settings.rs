//! Versioned JSON settings persistence for Reforge Explorer.
//!
//! Loaded and saved on background threads so disk I/O never delays the first frame.
//! Writes are atomic (write temp file in the same directory, then rename).

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

pub use reforge_kit::settings::WindowRect;
#[cfg(test)]
use reforge_kit::settings::clamp_rect_to_work_area;
#[cfg(windows)]
pub use reforge_kit::settings::clamp_to_monitors;

use crate::nav::Location;

// The UI module is Windows-only in main.rs; include its pure validation tests on the host.
#[cfg(all(test, not(windows)))]
#[path = "filework.rs"]
mod filename_validation;

pub const CURRENT_VERSION: u32 = 3;
pub const MAX_FOLDER_PREFS: usize = 500;
pub const MIN_COLUMN_WIDTH: i32 = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ViewMode {
    ExtraLargeIcons,
    LargeIcons,
    MediumIcons,
    SmallIcons,
    List,
    #[default]
    Details,
    Tiles,
    Content,
}

impl ViewMode {
    pub const ALL: [ViewMode; 8] = [
        ViewMode::ExtraLargeIcons,
        ViewMode::LargeIcons,
        ViewMode::MediumIcons,
        ViewMode::SmallIcons,
        ViewMode::List,
        ViewMode::Details,
        ViewMode::Tiles,
        ViewMode::Content,
    ];

    /// Zoom-in/zoom-out order for Ctrl+mouse wheel (largest icons to smallest/content).
    pub fn step_zoom(self, zoom_in: bool) -> ViewMode {
        let idx = Self::ALL.iter().position(|&m| m == self).unwrap_or(5);
        if zoom_in {
            Self::ALL[idx.saturating_sub(1)]
        } else {
            Self::ALL[(idx + 1).min(Self::ALL.len() - 1)]
        }
    }
}

/// What a shell folder says about one of its own columns.
#[derive(Clone, Copy, Debug)]
pub struct ShellColumnInfo {
    pub title: &'static str,
    pub property: &'static str,
    /// The header asks for right aligned text.
    pub right: bool,
}

static SHELL_COLUMNS: std::sync::Mutex<Vec<ShellColumnInfo>> = std::sync::Mutex::new(Vec::new());

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ColumnId {
    Name,
    Modified,
    Type,
    Size,
    Created,
    Accessed,
    Attributes,
    Extension,
    /// A column a shell folder brings itself (an archive's compressed size, a printer's status):
    /// the number indexes `ColumnId::shell_info`. Shown only in that folder, never saved.
    Shell(u16),
    /// The columns of the Recycle Bin: shown only there, never saved.
    RecycleOrigin,
    RecycleDeleted,
    RecycleSize,
    RecycleType,
    /// The columns of the picture, music and video folder templates (see `folder_template`):
    /// shown only in such a folder, never saved.
    Date,
    Tags,
    TrackNumber,
    Title,
    Artists,
    Album,
    Duration,
    Dimensions,
    Authors,
}

impl ColumnId {
    pub const MEDIA: [Self; 9] = [
        Self::Date,
        Self::Tags,
        Self::TrackNumber,
        Self::Title,
        Self::Artists,
        Self::Album,
        Self::Duration,
        Self::Dimensions,
        Self::Authors,
    ];

    pub const ALL: [ColumnId; 11] = [
        ColumnId::Name,
        ColumnId::Modified,
        ColumnId::Type,
        ColumnId::Size,
        ColumnId::Created,
        ColumnId::Authors,
        ColumnId::Tags,
        ColumnId::Title,
        ColumnId::Accessed,
        ColumnId::Attributes,
        ColumnId::Extension,
    ];

    pub fn default_width(self) -> i32 {
        match self {
            ColumnId::Name => 248,
            ColumnId::Modified => 144,
            ColumnId::Type => 120,
            ColumnId::Size => 80,
            ColumnId::Created => 144,
            ColumnId::Accessed => 144,
            ColumnId::Attributes => 80,
            ColumnId::Extension => 90,
            ColumnId::Shell(_) => 120,
            ColumnId::RecycleOrigin => 240,
            ColumnId::RecycleDeleted => 160,
            ColumnId::RecycleSize => 80,
            ColumnId::RecycleType => 120,
            ColumnId::Date => 160,
            ColumnId::Tags => 140,
            ColumnId::TrackNumber => 40,
            ColumnId::Title => 140,
            ColumnId::Artists => 120,
            ColumnId::Album => 136,
            ColumnId::Duration | ColumnId::Dimensions => 120,
            ColumnId::Authors => 140,
        }
    }

    /// The Recycle Bin's columns in stock's order and widths (measured 2026-12-23).
    pub fn recycle_columns() -> Vec<SavedColumn> {
        [
            (ColumnId::Name, 216),
            (ColumnId::RecycleOrigin, 240),
            (ColumnId::RecycleDeleted, 160),
            (ColumnId::RecycleSize, 80),
            (ColumnId::RecycleType, 120),
            (ColumnId::Modified, 144),
        ]
        .into_iter()
        .map(|(id, width)| SavedColumn {
            id,
            width,
            visible: true,
        })
        .collect()
    }

    /// The id of a shell folder's own column. The same title and property always give the same id.
    pub fn shell(title: &str, property: &str, right: bool) -> ColumnId {
        let mut all = SHELL_COLUMNS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = all
            .iter()
            .position(|c| c.title == title && c.property == property && c.right == right)
        {
            return ColumnId::Shell(n as u16);
        }
        // A handful of distinct titles ever exist, so keeping them for the process is fine.
        all.push(ShellColumnInfo {
            title: Box::leak(title.to_string().into_boxed_str()),
            property: Box::leak(property.to_string().into_boxed_str()),
            right,
        });
        ColumnId::Shell((all.len() - 1) as u16)
    }

    fn shell_info_of(n: u16) -> Option<ShellColumnInfo> {
        SHELL_COLUMNS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(n as usize)
            .copied()
    }

    /// Title, property and alignment of a shell folder's own column.
    pub fn shell_info(self) -> Option<ShellColumnInfo> {
        match self {
            ColumnId::Shell(n) => Self::shell_info_of(n),
            _ => None,
        }
    }

    pub fn default_visible(self) -> bool {
        matches!(
            self,
            ColumnId::Name | ColumnId::Modified | ColumnId::Type | ColumnId::Size
        )
    }

    /// The shell property a template column shows, `None` for the file system columns.
    pub fn property(self) -> Option<&'static str> {
        match self {
            ColumnId::Date => Some("System.ItemDate"),
            ColumnId::Tags => Some("System.Keywords"),
            ColumnId::TrackNumber => Some("System.Music.TrackNumber"),
            ColumnId::Title => Some("System.Title"),
            ColumnId::Artists => Some("System.Music.Artist"),
            ColumnId::Album => Some("System.Music.AlbumTitle"),
            ColumnId::Duration => Some("System.Media.Duration"),
            ColumnId::Dimensions => Some("System.Image.Dimensions"),
            ColumnId::Authors => Some("System.Author"),
            _ => None,
        }
    }

    // Cache the Windows captions. Fixed fallbacks also support host layout tests.
    pub fn label(self) -> &'static str {
        #[cfg(windows)]
        // The narrow track column uses the compact caption from the stock header.
        if let Some(key) = self.property().filter(|_| self != Self::TrackNumber) {
            static LABELS: std::sync::OnceLock<std::collections::HashMap<&'static str, String>> =
                std::sync::OnceLock::new();
            if let Some(label) = LABELS
                .get_or_init(|| {
                    Self::MEDIA
                        .into_iter()
                        .filter_map(Self::property)
                        .filter_map(|k| reforge_win::item_props::property_label(k).map(|v| (k, v)))
                        .collect()
                })
                .get(key)
            {
                return label;
            }
        }
        match self {
            ColumnId::Name => "Name",
            ColumnId::Modified => "Änderungsdatum",
            ColumnId::Type => "Typ",
            ColumnId::Size => "Größe",
            ColumnId::Created => "Erstelldatum",
            ColumnId::Accessed => "Zugriffsdatum",
            ColumnId::Attributes => "Attribute",
            ColumnId::Extension => "Dateiendung",
            ColumnId::Shell(n) => Self::shell_info_of(n).map_or("", |c| c.title),
            ColumnId::RecycleOrigin => "Ursprung",
            ColumnId::RecycleDeleted => "Gelöscht am",
            ColumnId::RecycleSize => "Größe",
            ColumnId::RecycleType => "Elementtyp",
            ColumnId::Date => "Datum",
            ColumnId::Tags => "Markierungen",
            ColumnId::TrackNumber => "Nr.",
            ColumnId::Title => "Titel",
            ColumnId::Artists => "Mitwirkende Interpreten",
            ColumnId::Album => "Album",
            ColumnId::Duration => "Länge",
            ColumnId::Dimensions => "Abmessungen",
            ColumnId::Authors => "Autoren",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedColumn {
    pub id: ColumnId,
    pub width: i32,
    #[serde(default = "default_true")]
    pub visible: bool,
}

pub fn default_columns() -> Vec<SavedColumn> {
    ColumnId::ALL
        .iter()
        .map(|&id| SavedColumn {
            id,
            width: id.default_width(),
            visible: id.default_visible(),
        })
        .collect()
}

pub fn normalize_columns(cols: &mut Vec<SavedColumn>) {
    let mut seen = HashSet::new();
    let mut normalized = Vec::with_capacity(ColumnId::ALL.len());
    for col in cols.drain(..) {
        if seen.insert(col.id) {
            normalized.push(SavedColumn {
                id: col.id,
                width: col.width.max(MIN_COLUMN_WIDTH),
                visible: if col.id == ColumnId::Name {
                    true
                } else {
                    col.visible
                },
            });
        }
    }
    for id in ColumnId::ALL {
        if seen.insert(id) {
            normalized.push(SavedColumn {
                id,
                width: id.default_width(),
                visible: id.default_visible(),
            });
        }
    }
    *cols = normalized;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SavedLocation {
    ThisPc,
    Folder { path: String },
    Shell { parsing: String },
    Search { root: String, query: String },
}

impl From<&Location> for SavedLocation {
    fn from(loc: &Location) -> Self {
        match loc {
            Location::ThisPc => SavedLocation::ThisPc,
            Location::Folder(p) => SavedLocation::Folder { path: p.clone() },
            Location::Shell(s) => SavedLocation::Shell { parsing: s.clone() },
            Location::Search { root, query } => SavedLocation::Search {
                root: root.clone(),
                query: query.clone(),
            },
        }
    }
}

impl SavedLocation {
    pub fn to_location(&self) -> Location {
        match self {
            SavedLocation::ThisPc => Location::ThisPc,
            SavedLocation::Folder { path } => Location::folder(path),
            SavedLocation::Shell { parsing } => Location::Shell(parsing.clone()),
            SavedLocation::Search { root, query } => Location::search(root, query),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSort {
    #[serde(default = "default_sort_col")]
    pub column: ColumnId,
    #[serde(default = "default_true")]
    pub ascending: bool,
}

impl Default for SavedSort {
    fn default() -> Self {
        Self {
            column: ColumnId::Name,
            ascending: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderPrefs {
    pub view_mode: Option<ViewMode>,
    pub sort: Option<SavedSort>,
    pub group_by: Option<crate::grouping::GroupBy>,
    /// The folder's own columns (order, widths, which are shown); none: the default ones.
    pub columns: Option<Vec<SavedColumn>>,
    /// When the folder's view was last set (nanoseconds since 1970): the oldest go first when the
    /// list is full.
    pub stamp: u64,
}

/// True for the Windows Downloads known folder or any directory named `Downloads`.
pub fn is_downloads_location(location: &Location) -> bool {
    let key = location_key(location);
    key == "shell:downloads"
        || key == "::{374de290-123f-4565-9164-39c4925e467b}"
        || key == "shell:::{374de290-123f-4565-9164-39c4925e467b}"
        || matches!(location, Location::Folder(_)) && key.rsplit('\\').next() == Some("downloads")
}

/// True for a library (`shell:DocumentsLibrary`, a `.library-ms` file): stock groups it by folder.
pub fn is_library_location(location: &Location) -> bool {
    let key = location_key(location);
    key.ends_with("library") || key.contains(".library-ms")
}

/// True for the Windows 11 Gallery namespace location (`shell:Gallery` or its CLSID).
pub fn is_gallery_location(location: &Location) -> bool {
    let key = location_key(location);
    key == "shell:gallery"
        || key == "::{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}"
        || key == "shell:::{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}"
}

/// True for known Picture, Video, or Gallery locations that default to Large Icons.
pub fn is_media_location(location: &Location) -> bool {
    if is_gallery_location(location) {
        return true;
    }
    let key = location_key(location);
    if matches!(
        key.as_str(),
        "shell:my pictures"
            | "shell:mypictures"
            | "shell:pictures"
            | "shell:my video"
            | "shell:myvideo"
            | "shell:videos"
            | "shell:screenshots"
            | "::{33e28130-4e1e-4676-835a-98395c3bc3bb}"
            | "shell:::{33e28130-4e1e-4676-835a-98395c3bc3bb}"
            | "::{18989b1d-99b5-455b-841c-ab7c74e4ddfc}"
            | "shell:::{18989b1d-99b5-455b-841c-ab7c74e4ddfc}"
            | "::{b7bede81-df94-4682-a7d8-57a52620b86f}"
            | "shell:::{b7bede81-df94-4682-a7d8-57a52620b86f}"
    ) {
        return true;
    }
    matches!(location, Location::Folder(_))
        && matches!(
            key.rsplit('\\').next(),
            Some("pictures" | "bilder" | "screenshots" | "bildschirmfotos" | "videos")
        )
}

/// A stable key without filesystem I/O, including shell parsing names and drive roots.
pub fn location_key(location: &Location) -> String {
    match location {
        Location::ThisPc => "thispc".into(),
        Location::Folder(path) => path
            .trim()
            .replace('/', "\\")
            .trim_end_matches(['\\', ' '])
            .to_lowercase(),
        Location::Shell(parsing) => parsing.trim().trim_end_matches('\\').to_lowercase(),
        // Search results keep their own view and sort apart from the folder they search.
        Location::Search { .. } => {
            format!("search:{}", location_key(&location.search_root_location()))
        }
    }
}

fn normalize_folder_prefs(prefs: &mut BTreeMap<String, FolderPrefs>) {
    *prefs = std::mem::take(prefs)
        .into_iter()
        .map(|(key, value)| (key.trim().trim_end_matches('\\').to_lowercase(), value))
        .collect();
    for folder in prefs.values_mut() {
        if let Some(columns) = &mut folder.columns {
            columns.retain(|c| ColumnId::ALL.contains(&c.id) || ColumnId::MEDIA.contains(&c.id));
            normalize_columns(columns);
        }
    }
    while prefs.len() > MAX_FOLDER_PREFS {
        evict_oldest(prefs);
    }
}

/// Forget the folder whose view was set the longest ago.
fn evict_oldest(prefs: &mut BTreeMap<String, FolderPrefs>) {
    if let Some(key) = prefs
        .iter()
        .min_by_key(|(_, p)| p.stamp)
        .map(|(k, _)| k.clone())
    {
        prefs.remove(&key);
    }
}

/// Explorer settings, with global defaults and independent folder overrides.
#[derive(Clone, Debug, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub window: Option<WindowRect>,
    pub tabs: Vec<SavedLocation>,
    pub active_tab: usize,
    pub sort: SavedSort,
    pub columns: Vec<SavedColumn>,
    pub view_mode: ViewMode,
    pub nav_width: Option<i32>,
    pub preview_open: bool,
    pub preview_width: Option<i32>,
    pub show_hidden: Option<bool>,
    pub show_extensions: Option<bool>,
    /// `None` follows the default (shown). The Einblenden options below follow Explorer's own
    /// settings until the user changes them here.
    pub show_nav_pane: Option<bool>,
    pub compact_view: Option<bool>,
    pub item_checkboxes: Option<bool>,
    pub folder_prefs: BTreeMap<String, FolderPrefs>,
    /// Loaded values distinguish this window's edits from stale, unchanged overrides.
    #[serde(skip)]
    pub(crate) folder_baseline: BTreeMap<String, FolderPrefs>,
}

impl PartialEq for Settings {
    fn eq(&self, other: &Self) -> bool {
        // The merge baseline is session bookkeeping, not a persisted preference.
        self.version == other.version
            && self.window == other.window
            && self.tabs == other.tabs
            && self.active_tab == other.active_tab
            && self.sort == other.sort
            && self.columns == other.columns
            && self.view_mode == other.view_mode
            && self.nav_width == other.nav_width
            && self.preview_open == other.preview_open
            && self.preview_width == other.preview_width
            && self.show_hidden == other.show_hidden
            && self.show_extensions == other.show_extensions
            && self.show_nav_pane == other.show_nav_pane
            && self.compact_view == other.compact_view
            && self.item_checkboxes == other.item_checkboxes
            && self.folder_prefs == other.folder_prefs
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            window: None,
            tabs: Vec::new(),
            active_tab: 0,
            sort: SavedSort::default(),
            columns: default_columns(),
            view_mode: ViewMode::Details,
            nav_width: None,
            preview_open: false,
            preview_width: None,
            show_hidden: None,
            show_extensions: None,
            show_nav_pane: None,
            compact_view: None,
            item_checkboxes: None,
            folder_prefs: BTreeMap::new(),
            folder_baseline: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn prefs_for(&self, location: &Location) -> (ViewMode, SavedSort) {
        let key = location_key(location);
        let prefs = self.folder_prefs.get(&key);
        let downloads = is_downloads_location(location);
        let gallery = is_gallery_location(location);
        let searching = matches!(location, Location::Search { .. });
        // Stock lists search results as Content, newest first (measured 2026-12-19).
        let sort = if downloads || gallery || searching {
            SavedSort {
                column: ColumnId::Modified,
                ascending: false,
            }
        } else {
            // A folder seen for the first time starts with the default order, whatever the
            // last folder was sorted by (stock keeps sort, view and columns per folder).
            SavedSort::default()
        };
        let default_mode = if searching {
            ViewMode::Content
        } else if matches!(location, Location::ThisPc)
            || matches!(location, Location::Shell(id) if crate::nav::is_desktop_root(id))
        {
            ViewMode::Tiles
        } else if is_media_location(location) {
            ViewMode::LargeIcons
        } else {
            ViewMode::Details
        };
        (
            prefs.and_then(|p| p.view_mode).unwrap_or(default_mode),
            prefs.and_then(|p| p.sort).unwrap_or(sort),
        )
    }

    /// The user chose a view for this folder (it then wins over the view Windows opens it in).
    pub fn has_explicit_mode(&self, location: &Location) -> bool {
        self.folder_prefs
            .get(&location_key(location))
            .is_some_and(|p| p.view_mode.is_some())
    }

    pub fn columns_for(&self, location: &Location) -> Option<Vec<SavedColumn>> {
        self.folder_prefs
            .get(&location_key(location))?
            .columns
            .clone()
    }

    pub fn group_by_for(&self, location: &Location) -> crate::grouping::GroupBy {
        let key = location_key(location);
        if let Some(explicit) = self.folder_prefs.get(&key).and_then(|p| p.group_by) {
            return explicit;
        }
        if is_downloads_location(location) || is_gallery_location(location) {
            crate::grouping::GroupBy::Modified
        } else if is_library_location(location) {
            crate::grouping::GroupBy::Folder
        } else {
            crate::grouping::GroupBy::None
        }
    }

    pub fn update_folder(&mut self, location: &Location, update: impl FnOnce(&mut FolderPrefs)) {
        let key = location_key(location);
        if !self.folder_prefs.contains_key(&key) && self.folder_prefs.len() >= MAX_FOLDER_PREFS {
            evict_oldest(&mut self.folder_prefs);
        }
        let entry = self.folder_prefs.entry(key).or_default();
        update(entry);
        entry.stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    }

    /// Serialize the read/merge/write transaction across processes with a stable sidecar lock.
    pub fn save_merged(path: &Path, settings: &Settings) -> std::io::Result<()> {
        reforge_kit::settings::with_lock(path, || {
            let disk = load_from(path);
            let mut merged = settings.clone();
            merged.folder_prefs = disk.folder_prefs;
            // Merge each changed field separately, preserving another window's sort when this
            // window changed only the view (and preserving untouched entries loaded long ago).
            for (key, local) in &settings.folder_prefs {
                let baseline = settings.folder_baseline.get(key);
                if baseline == Some(local) {
                    continue;
                }
                let dest = merged.folder_prefs.entry(key.clone()).or_default();
                if baseline.map_or(local.view_mode.is_some(), |b| {
                    b.view_mode != local.view_mode
                }) {
                    dest.view_mode = local.view_mode;
                }
                if baseline.map_or(local.sort.is_some(), |b| b.sort != local.sort) {
                    dest.sort = local.sort;
                }
                if baseline.map_or(local.group_by.is_some(), |b| b.group_by != local.group_by) {
                    dest.group_by = local.group_by;
                }
                if baseline.map_or(local.columns.is_some(), |b| b.columns != local.columns) {
                    dest.columns.clone_from(&local.columns);
                }
                dest.stamp = dest.stamp.max(local.stamp);
            }
            save_atomic(path, &merged)
        })
    }
}

fn default_true() -> bool {
    true
}

fn default_sort_col() -> ColumnId {
    ColumnId::Name
}

/// Resolve the settings file location: explicit override, then `REFORGE_SETTINGS_FILE`,
/// then `%LOCALAPPDATA%\Reforge\settings.json`.
pub fn resolve_settings_path(cli_override: Option<&Path>) -> Option<PathBuf> {
    reforge_kit::settings::resolve_path(cli_override, "REFORGE_SETTINGS_FILE", "settings.json")
}

/// Load settings from `path`. Missing, empty, corrupt, or unsupported-version files fall back to defaults.
pub fn load_from(path: &Path) -> Settings {
    let Ok(bytes) = std::fs::read(path) else {
        return Settings::default();
    };
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Settings::default();
    }
    let Ok(mut settings) = serde_json::from_slice::<Settings>(&bytes) else {
        return Settings::default();
    };
    if settings.version == 0 || settings.version > CURRENT_VERSION {
        return Settings::default();
    }
    normalize_columns(&mut settings.columns);
    if !settings.tabs.is_empty() {
        settings.active_tab = settings.active_tab.min(settings.tabs.len() - 1);
    } else {
        settings.active_tab = 0;
    }
    // Older versions saved global columns from the last active tab. Keep those edits with
    // that folder on upgrade, when the session identifies it.
    if settings.version < 3
        && settings.columns != default_columns()
        && let Some(SavedLocation::Folder { path }) = settings.tabs.get(settings.active_tab)
    {
        let location = Location::folder(path);
        let columns = settings.columns.clone();
        settings.update_folder(&location, |p| {
            p.columns.get_or_insert(columns);
        });
    }
    settings.version = CURRENT_VERSION;
    normalize_folder_prefs(&mut settings.folder_prefs);
    settings.folder_baseline = settings.folder_prefs.clone();
    settings
}

/// Write `settings` atomically to `path` via a temp file in the same directory and `rename`.
pub fn save_atomic(path: &Path, settings: &Settings) -> std::io::Result<()> {
    let mut normalized = settings.clone();
    normalized.version = CURRENT_VERSION;
    normalize_columns(&mut normalized.columns);
    normalize_folder_prefs(&mut normalized.folder_prefs);
    reforge_kit::settings::save_json_atomic(path, &normalized)
}

/// Saved overrides and the Explorer defaults read by the same worker.
pub struct LoadedSettings {
    pub settings: Settings,
    #[cfg(windows)]
    pub explorer_preferences: reforge_win::explorer_prefs::ExplorerPreferences,
}

/// Non-blocking background settings loader.
pub struct SettingsLoader {
    inner: reforge_kit::settings::AsyncLoader<LoadedSettings>,
}

impl SettingsLoader {
    pub fn start(
        path: Option<PathBuf>,
        notify: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> SettingsLoader {
        SettingsLoader {
            inner: reforge_kit::settings::AsyncLoader::start(
                "reforge-settings-load",
                move || LoadedSettings {
                    settings: path.as_deref().map(load_from).unwrap_or_default(),
                    #[cfg(windows)]
                    explorer_preferences: reforge_win::explorer_prefs::read(),
                },
                notify,
            ),
        }
    }

    pub fn try_take(&mut self) -> Option<LoadedSettings> {
        self.inner.try_take()
    }
}

/// Coalescing background writer for settings.
pub struct SettingsSaver {
    inner: reforge_kit::settings::AsyncSaver<Settings>,
}

impl SettingsSaver {
    pub fn start(path: PathBuf) -> SettingsSaver {
        let mut last_saved: Option<BTreeMap<String, FolderPrefs>> = None;
        SettingsSaver {
            inner: reforge_kit::settings::AsyncSaver::start(
                "reforge-settings-save",
                move |mut latest: Settings| {
                    if let Some(baseline) = &last_saved {
                        latest.folder_baseline = baseline.clone();
                    }
                    if let Err(e) = Settings::save_merged(&path, &latest) {
                        eprintln!("settings save: {e}");
                    } else {
                        last_saved = Some(latest.folder_prefs);
                    }
                },
            ),
        }
    }

    pub fn save_async(&self, settings: Settings) {
        self.inner.save_async(settings);
    }

    /// Enqueue `settings` and wait until it is durably written to disk.
    pub fn flush_save(&self, settings: Settings) {
        self.inner.flush_save(settings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::mpsc,
        thread,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "reforge-settings-test-{name}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn v1_preserves_shell_tabs_and_starts_unknown_folders_with_defaults() {
        let dir = temp_dir("migration");
        let path = dir.join("settings.json");
        std::fs::write(&path, br#"{"version":1,"view_mode":"LargeIcons","sort":{"column":"Size","ascending":false},"tabs":[{"kind":"shell","parsing":"shell:Downloads"},{"kind":"this_pc"}],"active_tab":1}"#).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.version, CURRENT_VERSION);
        assert!(loaded.folder_prefs.is_empty());
        assert_eq!(loaded.view_mode, ViewMode::LargeIcons);
        assert_eq!(loaded.sort.column, ColumnId::Size);
        assert_eq!(
            loaded.prefs_for(&Location::folder("C:\\Code")),
            (ViewMode::Details, SavedSort::default())
        );
        assert_eq!(
            loaded.tabs[0].to_location(),
            Location::Shell("shell:Downloads".into())
        );
        assert_eq!(loaded.tabs[1].to_location(), Location::ThisPc);
        assert_eq!(loaded.active_tab, 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn folder_overrides_normalize_keys_fall_back_and_stay_capped() {
        let mut settings = Settings::default();
        let pictures = Location::folder("C:\\Pictures");
        settings.update_folder(&pictures, |p| p.view_mode = Some(ViewMode::LargeIcons));
        settings.update_folder(&pictures, |p| {
            p.sort = Some(SavedSort {
                column: ColumnId::Modified,
                ascending: false,
            })
        });
        assert_eq!(
            settings.prefs_for(&Location::folder(" c:\\PICTURES\\ ")),
            (
                ViewMode::LargeIcons,
                SavedSort {
                    column: ColumnId::Modified,
                    ascending: false
                }
            )
        );
        assert_eq!(
            settings.prefs_for(&Location::folder("C:\\Code")).0,
            ViewMode::Details
        );
        assert_eq!(location_key(&Location::ThisPc), "thispc");
        // Search results are Content, newest first, whatever the searched folder uses.
        let search = Location::search("C:\\Code", "report");
        assert_eq!(settings.prefs_for(&search).0, ViewMode::Content);
        assert_eq!(
            settings.prefs_for(&search).1,
            SavedSort {
                column: ColumnId::Modified,
                ascending: false
            }
        );
        assert_eq!(location_key(&search), "search:c:\\code");
        assert_eq!(
            location_key(&Location::Shell(" Shell:Downloads ".into())),
            "shell:downloads"
        );
        for loc in [
            Location::Shell("shell:Downloads".into()),
            Location::folder("C:\\Users\\Me\\Downloads"),
        ] {
            assert_eq!(
                settings.prefs_for(&loc).1,
                SavedSort {
                    column: ColumnId::Modified,
                    ascending: false
                }
            );
            settings.update_folder(&loc, |p| p.sort = Some(SavedSort::default()));
            assert_eq!(settings.prefs_for(&loc).1, SavedSort::default());
        }
        for i in 0..MAX_FOLDER_PREFS + 50 {
            settings.update_folder(&Location::folder(&format!("C:\\{i}")), |p| {
                p.view_mode = Some(ViewMode::Tiles)
            });
            assert!(settings.folder_prefs.len() <= MAX_FOLDER_PREFS);
        }
        let newest = Location::folder("A:\\first");
        settings.update_folder(&newest, |p| p.view_mode = Some(ViewMode::Content));
        assert_eq!(settings.folder_prefs.len(), MAX_FOLDER_PREFS);
        assert_eq!(settings.prefs_for(&newest).0, ViewMode::Content);
    }

    #[test]
    fn downloads_defaults_to_modified_grouping_and_this_pc_to_tiles() {
        use crate::grouping::GroupBy;
        let mut settings = Settings::default();
        let downloads = Location::Shell("shell:Downloads".into());
        let downloads_dir = Location::folder("C:\\Users\\User\\Downloads");
        let code = Location::folder("X:\\.Development");

        assert_eq!(settings.group_by_for(&downloads), GroupBy::Modified);
        assert_eq!(settings.group_by_for(&downloads_dir), GroupBy::Modified);
        assert_eq!(settings.group_by_for(&code), GroupBy::None);
        assert_eq!(settings.prefs_for(&Location::ThisPc).0, ViewMode::Tiles);

        // Explicit override beats Downloads default and round-trips through JSON.
        settings.update_folder(&downloads, |p| p.group_by = Some(GroupBy::None));
        settings.update_folder(&code, |p| p.group_by = Some(GroupBy::Name));
        assert_eq!(settings.group_by_for(&downloads), GroupBy::None);
        assert_eq!(settings.group_by_for(&code), GroupBy::Name);

        let dir = temp_dir("group-by");
        let path = dir.join("settings.json");
        save_atomic(&path, &settings).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.group_by_for(&downloads), GroupBy::None);
        assert_eq!(loaded.group_by_for(&code), GroupBy::Name);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn persisted_folder_map_is_normalized_capped_and_round_trips() {
        let dir = temp_dir("folder-map");
        let path = dir.join("settings.json");
        let mut settings = Settings::default();
        for i in 0..MAX_FOLDER_PREFS + 50 {
            settings.folder_prefs.insert(
                format!(" C:\\Folder{i}\\ "),
                FolderPrefs {
                    view_mode: Some(ViewMode::Tiles),
                    ..FolderPrefs::default()
                },
            );
        }
        // Loading external JSON must enforce the same cap as edits and atomic writes.
        std::fs::write(&path, serde_json::to_vec(&settings).unwrap()).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.folder_prefs.len(), MAX_FOLDER_PREFS);
        assert!(
            loaded
                .folder_prefs
                .keys()
                .all(|key| key == &key.to_lowercase() && !key.ends_with('\\'))
        );
        save_atomic(&path, &loaded).unwrap();
        assert_eq!(load_from(&path), loaded);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn new_folder_fields_merge_independently_and_view_keeps_download_sort() {
        let dir = temp_dir("new-fields");
        let path = dir.join("settings.json");
        let downloads = Location::Shell("shell:Downloads".into());
        let mut first = Settings::default();
        let mut second = Settings::default();
        first.update_folder(&downloads, |p| {
            p.sort = Some(SavedSort {
                column: ColumnId::Size,
                ascending: true,
            })
        });
        second.update_folder(&downloads, |p| p.view_mode = Some(ViewMode::LargeIcons));
        assert_eq!(
            second.prefs_for(&downloads).1,
            SavedSort {
                column: ColumnId::Modified,
                ascending: false
            }
        );
        Settings::save_merged(&path, &first).unwrap();
        Settings::save_merged(&path, &second).unwrap();
        let merged = load_from(&path);
        assert_eq!(
            merged.prefs_for(&downloads),
            (
                ViewMode::LargeIcons,
                SavedSort {
                    column: ColumnId::Size,
                    ascending: true
                }
            )
        );
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("folder_baseline")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn merge_preserves_other_windows_entries_and_independent_fields() {
        let dir = temp_dir("merge");
        let path = dir.join("settings.json");
        let pictures = Location::folder("C:\\Pictures");
        let code = Location::folder("C:\\Code");
        let mut seed = Settings::default();
        seed.update_folder(&pictures, |p| p.view_mode = Some(ViewMode::LargeIcons));
        save_atomic(&path, &seed).unwrap();
        let mut first = load_from(&path);
        let mut second = load_from(&path);
        first.update_folder(&pictures, |p| {
            p.sort = Some(SavedSort {
                column: ColumnId::Size,
                ascending: false,
            })
        });
        first.update_folder(&code, |p| p.view_mode = Some(ViewMode::Details));
        Settings::save_merged(&path, &first).unwrap();
        second.update_folder(&pictures, |p| p.view_mode = Some(ViewMode::Tiles));
        Settings::save_merged(&path, &second).unwrap();
        let loaded = load_from(&path);
        assert_eq!(
            loaded.prefs_for(&pictures),
            (
                ViewMode::Tiles,
                SavedSort {
                    column: ColumnId::Size,
                    ascending: false
                }
            )
        );
        assert!(loaded.folder_prefs.contains_key(&location_key(&code)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn folder_columns_persist_and_merge_with_independent_edits() {
        let dir = temp_dir("folder-columns");
        let path = dir.join("settings.json");
        let folder = Location::folder("C:\\Demo");
        let child = Location::folder("C:\\Demo\\Child");
        let mut cols =
            crate::folder_template::columns(crate::folder_template::FolderTemplate::Music).unwrap();
        cols[0].width += 20;

        let mut first = Settings::default();
        first.update_folder(&folder, |prefs| prefs.columns = Some(cols.clone()));
        let mut second = Settings::default();
        second.update_folder(&folder, |prefs| {
            prefs.view_mode = Some(ViewMode::LargeIcons);
            prefs.group_by = Some(crate::grouping::GroupBy::Size);
            prefs.sort = Some(SavedSort {
                column: ColumnId::Size,
                ascending: false,
            });
        });
        Settings::save_merged(&path, &first).unwrap();
        Settings::save_merged(&path, &second).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.columns_for(&folder), Some(cols));
        assert_eq!(loaded.prefs_for(&folder), second.prefs_for(&folder));
        assert_eq!(loaded.group_by_for(&folder), second.group_by_for(&folder));
        assert_eq!(
            loaded.prefs_for(&child),
            (ViewMode::Details, SavedSort::default())
        );
        assert_eq!(loaded.columns_for(&child), None);
        assert_eq!(loaded.group_by_for(&child), crate::grouping::GroupBy::None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_columns_are_kept_for_the_saved_active_folder() {
        let dir = temp_dir("legacy-columns");
        let path = dir.join("settings.json");
        let folder = Location::folder("C:\\Demo");
        let mut old = Settings {
            version: 2,
            tabs: vec![SavedLocation::from(&folder)],
            view_mode: ViewMode::Content,
            sort: SavedSort {
                column: ColumnId::Size,
                ascending: false,
            },
            ..Settings::default()
        };
        old.columns[0].width += 20;
        std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.columns_for(&folder), Some(old.columns));
        assert_eq!(loaded.columns_for(&Location::ThisPc), None);
        assert_eq!(
            loaded.prefs_for(&folder),
            (ViewMode::Details, SavedSort::default())
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unchanged_close_does_not_replay_an_earlier_save() {
        let dir = temp_dir("close");
        let path = dir.join("settings.json");
        let location = Location::folder("C:\\Pictures");
        let first = SettingsSaver::start(path.clone());
        let second = SettingsSaver::start(path.clone());
        let mut a = Settings::default();
        a.update_folder(&location, |p| p.view_mode = Some(ViewMode::LargeIcons));
        first.flush_save(a.clone());
        let mut b = load_from(&path);
        b.update_folder(&location, |p| p.view_mode = Some(ViewMode::Tiles));
        second.flush_save(b);
        first.flush_save(a);
        assert_eq!(load_from(&path).prefs_for(&location).0, ViewMode::Tiles);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn concurrent_windows_do_not_lose_disjoint_folder_changes() {
        let dir = temp_dir("concurrent");
        let path = Arc::new(dir.join("settings.json"));
        let barrier = Arc::new(std::sync::Barrier::new(8));
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let path = path.clone();
                let barrier = barrier.clone();
                thread::spawn(move || {
                    let mut settings = load_from(&path);
                    settings.update_folder(&Location::folder(&format!("C:\\window{i}")), |p| {
                        p.view_mode = Some(ViewMode::Tiles)
                    });
                    barrier.wait();
                    Settings::save_merged(&path, &settings).unwrap();
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        assert_eq!(load_from(&path).folder_prefs.len(), 8);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn round_trip_preserves_window_tabs_sort_columns_and_mode() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("nested").join("settings.json");

        let mut s = Settings {
            window: Some(WindowRect {
                x: 120,
                y: 80,
                width: 1400,
                height: 900,
                maximized: true,
            }),
            tabs: vec![
                SavedLocation::Folder {
                    path: r"C:\Work\".into(),
                },
                SavedLocation::ThisPc,
                SavedLocation::Search {
                    root: r"C:\Work\".into(),
                    query: "rs".into(),
                },
            ],
            active_tab: 1,
            sort: SavedSort {
                column: ColumnId::Modified,
                ascending: false,
            },
            view_mode: ViewMode::LargeIcons,
            nav_width: Some(320),
            preview_open: true,
            preview_width: Some(380),
            ..Default::default()
        };
        s.columns[0].width = 333;
        s.columns[4].visible = true;
        s.columns.swap(1, 2);

        save_atomic(&path, &s).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded, s);

        // No leftover temp files in directory.
        let entries: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries, vec!["settings.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_empty_corrupt_and_bad_version_fall_back_to_defaults() {
        let dir = temp_dir("corrupt");

        let missing = dir.join("does-not-exist.json");
        assert_eq!(load_from(&missing), Settings::default());

        let empty = dir.join("empty.json");
        std::fs::write(&empty, b"   \n\t ").unwrap();
        assert_eq!(load_from(&empty), Settings::default());

        let corrupt = dir.join("corrupt.json");
        std::fs::write(&corrupt, b"{ not valid json !!!").unwrap();
        assert_eq!(load_from(&corrupt), Settings::default());

        let future = dir.join("future.json");
        std::fs::write(&future, br#"{"version": 999, "active_tab": 4}"#).unwrap();
        assert_eq!(load_from(&future), Settings::default());

        let partial = dir.join("partial.json");
        std::fs::write(
            &partial,
            br#"{"version": 1, "view_mode": "Tiles", "active_tab": 99}"#,
        )
        .unwrap();
        let p_loaded = load_from(&partial);
        assert_eq!(p_loaded.view_mode, ViewMode::Tiles);
        assert_eq!(p_loaded.active_tab, 0);
        assert_eq!(p_loaded.columns.len(), ColumnId::ALL.len());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clamp_rect_keeps_window_within_monitor_work_area() {
        let work = (0, 0, 1920, 1040);
        assert_eq!(
            clamp_rect_to_work_area(-500, -200, 800, 600, work),
            (0, 0, 800, 600)
        );
        assert_eq!(
            clamp_rect_to_work_area(1700, 900, 800, 600, work),
            (1120, 440, 800, 600)
        );
        assert_eq!(
            clamp_rect_to_work_area(100, 100, 3000, 2000, work),
            (0, 0, 1920, 1040)
        );
        assert_eq!(
            clamp_rect_to_work_area(100, 100, 50, 50, work),
            (100, 100, 320, 240)
        );
    }

    #[test]
    fn background_loader_and_saver_work_together() {
        let dir = temp_dir("async");
        let path = dir.join("settings.json");

        let saver = SettingsSaver::start(path.clone());
        let s = Settings {
            view_mode: ViewMode::MediumIcons,
            ..Default::default()
        };
        saver.flush_save(s.clone());

        let (tx, rx) = mpsc::channel();
        let mut loader = SettingsLoader::start(
            Some(path.clone()),
            Some(Arc::new(move || {
                let _ = tx.send(());
            })),
        );
        rx.recv().unwrap();
        let loaded = loader.try_take().unwrap();
        assert_eq!(loaded.settings.view_mode, ViewMode::MediumIcons);
        assert!(loader.try_take().is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gallery_and_media_folders_default_to_large_icons_and_gallery_groups_by_modified() {
        use crate::grouping::GroupBy;
        let mut settings = Settings::default();
        let gallery = Location::Shell("shell:Gallery".into());
        let gallery_clsid = Location::Shell("::{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}".into());
        let bilder = Location::folder(r"C:\Users\User\Bilder");
        let pictures = Location::folder(r"C:\Users\User\Pictures");
        let screenshots = Location::folder(r"C:\Users\User\Pictures\Screenshots");
        let bildschirmfotos = Location::folder(r"C:\Users\User\Bilder\Bildschirmfotos");
        let videos = Location::folder(r"C:\Users\User\Videos");
        let docs = Location::folder(r"C:\Users\User\Dokumente");

        assert_eq!(settings.prefs_for(&gallery).0, ViewMode::LargeIcons);
        assert_eq!(
            settings.prefs_for(&gallery).1,
            SavedSort {
                column: ColumnId::Modified,
                ascending: false
            }
        );
        assert_eq!(settings.group_by_for(&gallery), GroupBy::Modified);
        assert_eq!(settings.prefs_for(&gallery_clsid).0, ViewMode::LargeIcons);
        assert_eq!(settings.group_by_for(&gallery_clsid), GroupBy::Modified);

        for loc in [bilder, pictures, screenshots, bildschirmfotos, videos] {
            assert_eq!(settings.prefs_for(&loc).0, ViewMode::LargeIcons);
            assert_eq!(settings.group_by_for(&loc), GroupBy::None);
        }
        assert_eq!(settings.prefs_for(&docs).0, ViewMode::Details);

        // Explicit user override still wins.
        settings.update_folder(&gallery, |p| {
            p.view_mode = Some(ViewMode::Details);
            p.group_by = Some(GroupBy::None);
        });
        assert_eq!(settings.prefs_for(&gallery).0, ViewMode::Details);
        assert_eq!(settings.group_by_for(&gallery), GroupBy::None);
    }

    #[test]
    fn old_settings_without_authors_tags_title_remain_compatible() {
        let dir = temp_dir("extended-cols");
        let path = dir.join("settings.json");
        let raw = r#"{
            "version": 3,
            "columns": [
                {"id": "Name", "width": 260, "visible": true},
                {"id": "Modified", "width": 144, "visible": true},
                {"id": "Type", "width": 120, "visible": true},
                {"id": "Size", "width": 80, "visible": true},
                {"id": "Created", "width": 144, "visible": false},
                {"id": "Accessed", "width": 144, "visible": false},
                {"id": "Attributes", "width": 80, "visible": false},
                {"id": "Extension", "width": 90, "visible": false}
            ]
        }"#;
        std::fs::write(&path, raw).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.columns.len(), ColumnId::ALL.len());
        assert_eq!(loaded.columns[0].width, 260);
        for (id, label, prop) in [
            (ColumnId::Authors, "Autoren", "System.Author"),
            (ColumnId::Tags, "Markierungen", "System.Keywords"),
            (ColumnId::Title, "Titel", "System.Title"),
        ] {
            let col = loaded.columns.iter().find(|c| c.id == id).unwrap();
            assert!(!col.visible);
            assert_eq!(col.width, 140);
            assert_eq!(id.label(), label);
            assert_eq!(id.property(), Some(prop));
        }
        // Only the 4 default columns are visible.
        assert_eq!(loaded.columns.iter().filter(|c| c.visible).count(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
