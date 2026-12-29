//! Search matching and Windows streaming search UI.

/// The parts of a name the query matched, in original UTF-8 byte coordinates, without overlaps.
/// A word matches where a word of the name starts with it (see `reforge_shell::search_query`);
/// leftmost matches win and ties prefer the longest. Filter operands are not filename terms.
pub fn find_match_ranges(text: &str, query: &str) -> Vec<(usize, usize)> {
    let mut hits = reforge_shell::search_query::SearchQuery::parse(query).highlight_ranges(text);
    hits.sort_unstable_by_key(|&(a, b)| (a, std::cmp::Reverse(b)));
    let mut result = Vec::new();
    let mut end = 0;
    for hit in hits {
        if hit.0 >= end {
            end = hit.1;
            result.push(hit);
        }
    }
    result
}

/// Clip original matches to a displayed prefix, retaining original byte offsets across wrapping.
pub fn visible_match_ranges(
    original: &str,
    display: &str,
    query: &str,
    offset: usize,
) -> (Vec<(usize, usize)>, usize) {
    let Some(rest) = original.get(offset..) else {
        return (Vec::new(), offset);
    };
    let common = rest
        .chars()
        .zip(display.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum::<usize>();
    let end = offset + common;
    let ranges = find_match_ranges(original, query)
        .into_iter()
        .filter_map(|(a, b)| {
            let start = a.max(offset);
            let end = b.min(end);
            (start < end).then(|| (start - offset, end - offset))
        })
        .collect();
    let next = end + original[end..].len() - original[end..].trim_start().len();
    (ranges, next)
}

/// Submenu entries of the date filter: the label and the German value the search box gets.
pub const SEARCH_DATES: [(&str, &str); 8] = [
    ("Heute", "heute"),
    ("Gestern", "gestern"),
    ("Diese Woche", "diese woche"),
    ("Letzte Woche", "letzte woche"),
    ("Diesen Monat", "diesen monat"),
    ("Letzten Monat", "letzten monat"),
    ("Dieses Jahr", "dieses jahr"),
    ("Letztes Jahr", "letztes jahr"),
];

/// Kinds in stock's order: the label and the German filter value (`art:=<value>`) the search box gets.
pub const SEARCH_KINDS: [(&str, &str); 23] = [
    ("Kalender", "=kalender"),
    ("Kommunikation", "=kommunikation"),
    ("Kontakt", "=kontakt"),
    ("Dokument", "=dokument"),
    ("E-Mail", "=e-mail"),
    ("Feed", "=feed"),
    ("Ordner", "=ordner"),
    ("Spiel", "=spiel"),
    ("Sofortnachricht", "=sofortnachricht"),
    ("Journal", "=journal"),
    ("Link", "=link"),
    ("Film", "=film"),
    ("Musik", "=musik"),
    ("Notiz", "=notiz"),
    ("Bild", "=bild"),
    ("Wiedergabeliste", "=wiedergabeliste"),
    ("Programm", "=programm"),
    ("TV-Aufzeichnungen", "=tv-aufzeichnungen"),
    ("Gespeicherte Suche", "=gespeicherte suche"),
    ("Aufgabe", "=aufgabe"),
    ("Video", "=video"),
    ("Webverlauf", "=webverlauf"),
    ("Unbekannt", "=unbekannt"),
];

/// Submenu entries of the size filter: the label and the German value the search box gets.
pub const SEARCH_SIZES: [(&str, &str); 7] = [
    ("Leer (0 KB)", "leer"),
    ("Sehr klein (0\u{2013}16 KB)", "sehr klein"),
    ("Klein (16 KB\u{2013}1 MB)", "klein"),
    ("Mittel (1\u{2013}128 MB)", "mittel"),
    ("Gro\u{df} (128 MB\u{2013}1 GB)", "gro\u{df}"),
    ("Sehr gro\u{df} (1\u{2013}4 GB)", "sehr gro\u{df}"),
    ("Riesig (>4 GB)", "riesig"),
];

/// Update `query` with a filter chosen from the "Suchoptionen" menu, replacing any existing filter
/// for the same property (German, English, or `System.*` spelling).
pub fn apply_search_filter(query: &str, key: &str, value: &str) -> String {
    let keys: &[&str] = match key {
        "art" => &["art", "kind", "system.kind"],
        "gr\u{f6}\u{df}e" => &["gr\u{f6}\u{df}e", "size", "system.size"],
        _ => &[
            "\u{e4}nderungsdatum",
            "datemodified",
            "modified",
            "system.datemodified",
        ],
    };
    reforge_shell::search_query::with_filter(query, keys, key, value)
}

/// Display name shown in the `Ordner` column for hits directly inside the searched root.
/// Returns the folder leaf name (e.g. `"Bilder"`) or drive root (e.g. `"X:\\"`), never `"."`.
pub fn root_folder_label(root: &str) -> String {
    let trimmed = root.trim().trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        return format!("{trimmed}\\");
    }
    trimmed
        .rsplit(['\\', '/'])
        .next()
        .filter(|s| !s.is_empty() && *s != ".")
        .map_or_else(|| trimmed.to_string(), ToString::to_string)
}

#[cfg(test)]
mod match_tests {
    use super::*;
    #[test]
    fn multiple_terms_filters_and_repeats() {
        assert_eq!(
            find_match_ranges("Foo_bar_FOO.txt", "foo BAR ext:txt"),
            vec![(0, 3), (4, 7), (8, 11)]
        );
        assert!(find_match_ranges("anything", "  ext:png  ").is_empty());
        assert!(find_match_ranges("anything", " ").is_empty());
        // Needs an index in stock, so nothing matches and nothing is highlighted.
        assert!(find_match_ranges("anything", "type:image").is_empty());
    }
    #[test]
    fn only_word_starts_are_highlighted() {
        assert_eq!(find_match_ranges("report-10.txt", "port"), vec![]);
        assert_eq!(find_match_ranges("report-10.txt", "report"), vec![(0, 6)]);
        assert_eq!(find_match_ranges("aaaaa", "aa"), vec![(0, 2)]);
    }
    #[test]
    fn matches_survive_truncation_and_line_breaks() {
        assert_eq!(
            visible_match_ranges("longfilename.txt", "long...", "longfilename", 0).0,
            vec![(0, 4)]
        );
        let (first, next) = visible_match_ranges("Äpfel Birnen", "Äpfel", "Äpfel Birnen", 0);
        assert_eq!(first, vec![(0, 6)]);
        assert_eq!(next, 7);
        assert_eq!(
            visible_match_ranges("Äpfel Birnen", "Birnen", "birnen", next).0,
            vec![(0, 6)]
        );
        assert_eq!(
            visible_match_ranges("abcdef", "abc", "abcdef", 0).0,
            vec![(0, 3)]
        );
        assert_eq!(
            visible_match_ranges("abcdef", "def", "abcdef", 3).0,
            vec![(0, 3)]
        );
        assert_eq!(
            visible_match_ranges("abc def", "def", "abc def", 4).0,
            vec![(0, 3)]
        );
    }
    #[test]
    fn unicode_ranges_reference_original_bytes() {
        assert_eq!(
            find_match_ranges("Äpfel ÄPFEL", "äpfel"),
            vec![(0, 6), (7, 13)]
        );
        assert_eq!(find_match_ranges("İ x", "x"), vec![(3, 4)]);
        assert!(find_match_ranges("İ", "i").is_empty());
        for (a, b) in find_match_ranges("文档-Ä.png", "文档 ä") {
            assert!("文档-Ä.png".get(a..b).is_some());
        }
    }
    #[test]
    fn root_folder_label_never_returns_dot() {
        assert_eq!(root_folder_label(r"C:\Users\user\Pictures"), "Pictures");
        assert_eq!(root_folder_label(r"X:\Bilder\"), "Bilder");
        assert_eq!(root_folder_label(r"X:\"), r"X:\");
        assert_eq!(root_folder_label("X:"), r"X:\");
        assert_eq!(root_folder_label(r"\\server\share\docs\"), "docs");
        assert_eq!(root_folder_label(""), "");
        assert_ne!(root_folder_label(r"X:\Bilder"), ".");
    }

    #[test]
    fn search_options_submenus_update_and_parse_cleanly() {
        use reforge_shell::search_query::{Clock, EntryInfo, SearchQuery, days_since_1601};
        let now_days = days_since_1601(2026, 12, 25);
        let day_ticks = 864_000_000_000i64;
        let clock = Clock {
            now: (now_days * day_ticks + 12 * 36_000_000_000) as u64,
            utc_offset: 0,
        };
        for &(label, value) in &SEARCH_DATES {
            let updated = apply_search_filter("gamma", "\u{e4}nderungsdatum", value);
            let mut q = SearchQuery::parse(&updated);
            q.set_clock(clock);
            assert!(
                !q.is_empty() && !q.needs_native_parser(),
                "{label}: {updated}"
            );
            let replaced = apply_search_filter(&updated, "\u{e4}nderungsdatum", "heute");
            assert_eq!(replaced, "gamma \u{e4}nderungsdatum:heute", "{label}");
        }
        assert_eq!(
            apply_search_filter("gamma", "\u{e4}nderungsdatum", "heute"),
            "gamma \u{e4}nderungsdatum:heute"
        );
        let today = EntryInfo {
            size: 10,
            modified: clock.now,
            kind: None,
        };
        let yesterday = EntryInfo {
            size: 10,
            modified: clock.now - day_ticks as u64,
            kind: None,
        };
        let mut q_today = SearchQuery::parse(&apply_search_filter(
            "gamma",
            "\u{e4}nderungsdatum",
            "heute",
        ));
        q_today.set_clock(clock);
        assert!(q_today.matches_entry("gamma.txt", false, &today));
        assert!(!q_today.matches_entry("gamma.txt", false, &yesterday));

        let expected_kinds = [
            "calendar",
            "communication",
            "contact",
            "document",
            "email",
            "feed",
            "folder",
            "game",
            "instantmessage",
            "journal",
            "link",
            "movie",
            "music",
            "note",
            "picture",
            "playlist",
            "program",
            "recordedtv",
            "savedsearch",
            "task",
            "video",
            "webhistory",
            "unknown",
        ];
        assert_eq!(SEARCH_KINDS.len(), expected_kinds.len());
        for (&(label, value), expected_kind) in SEARCH_KINDS.iter().zip(expected_kinds) {
            let updated = apply_search_filter("gamma", "art", value);
            let q = SearchQuery::parse(&updated);
            assert!(
                q.needs_kind() && !q.is_empty() && !q.needs_native_parser(),
                "{label}: {updated}"
            );
            assert!(
                q.matches_entry(
                    "gamma.file",
                    false,
                    &EntryInfo {
                        kind: Some(expected_kind.to_string()),
                        ..EntryInfo::default()
                    },
                ),
                "{label}: {updated} did not match {expected_kind}"
            );
            assert!(
                !q.matches_entry(
                    "gamma.file",
                    false,
                    &EntryInfo {
                        kind: Some("other".to_string()),
                        ..EntryInfo::default()
                    },
                ),
                "{label}: {updated} matched unrelated kind"
            );
        }
        assert_eq!(
            apply_search_filter("gamma", "art", "=bild"),
            "gamma art:=bild"
        );
        assert_eq!(
            apply_search_filter("gamma System.Kind:=video", "art", "=bild"),
            "gamma art:=bild"
        );

        for &(label, value) in &SEARCH_SIZES {
            let updated = apply_search_filter("gamma", "gr\u{f6}\u{df}e", value);
            let q = SearchQuery::parse(&updated);
            assert!(
                !q.is_empty() && !q.needs_native_parser(),
                "{label}: {updated}"
            );
            let replaced = apply_search_filter(&updated, "gr\u{f6}\u{df}e", "klein");
            assert_eq!(replaced, "gamma gr\u{f6}\u{df}e:klein", "{label}");
        }
        let q_small = SearchQuery::parse(&apply_search_filter("gamma", "gr\u{f6}\u{df}e", "klein"));
        assert!(q_small.matches_entry(
            "gamma.txt",
            false,
            &EntryInfo {
                size: 100_000,
                ..EntryInfo::default()
            }
        ));
        assert!(!q_small.matches_entry(
            "gamma.txt",
            false,
            &EntryInfo {
                size: 4_000,
                ..EntryInfo::default()
            }
        ));
        assert_eq!(
            apply_search_filter("gamma size:>1mb", "gr\u{f6}\u{df}e", "klein"),
            "gamma gr\u{f6}\u{df}e:klein"
        );
    }
}

// Search box native EDIT control, streaming background search integration,
// invisible-desktop selftest (`--search-selftest`) and 100k-file benchmark (`--search-bench`).

#[cfg(windows)]
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[cfg(windows)]
use reforge_shell::search::{
    DEFAULT_MAX_RESULTS, SearchEvent, SearchHandle, SearchStats, explorer_visibility,
    process_memory_bytes, shell_search_baseline, start_search,
};
#[cfg(windows)]
use reforge_shell::search_query::SearchQuery;
#[cfg(windows)]
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{
            ANTIALIASED_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH,
            DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DeleteObject, DrawTextW, FW_NORMAL, GetDC, HFONT,
            InvalidateRect, OUT_DEFAULT_PRECIS, ReleaseDC, SelectObject, SetBkMode, SetTextColor,
            TRANSPARENT,
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
        },
        UI::{
            Input::KeyboardAndMouse::{
                GetKeyState, SetFocus, VK_BACK, VK_CONTROL, VK_ESCAPE, VK_RETURN,
            },
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

#[cfg(windows)]
use crate::{
    frame::{CONTENT_X, Frame},
    nav::Location,
    window::{self, App},
};

#[cfg(windows)]
type R<T> = Result<T, Box<dyn std::error::Error>>;

/// Posted by search worker threads when new batches or completion arrive.
#[cfg(windows)]
pub const WM_APP_SEARCH: u32 = WM_APP + 4;
/// Posted by the search EDIT subclass on Enter / Escape / Focus loss.
#[cfg(windows)]
pub(crate) const WM_APP_SEARCH_COMMIT: u32 = WM_APP + 5;
#[cfg(windows)]
pub(crate) const WM_APP_SEARCH_CANCEL: u32 = WM_APP + 6;
#[cfg(windows)]
pub(crate) const WM_APP_SEARCH_BLUR: u32 = WM_APP + 7;

#[cfg(windows)]
pub(crate) const SEARCH_PAINT_TIMER: usize = 0xF017;
#[cfg(windows)]
const SEARCH_PAINT_INTERVAL_MS: u32 = 50;
#[cfg(windows)]
const EN_CHANGE_CODE: u32 = 0x0300;
#[cfg(windows)]
const EM_SETSEL_MSG: u32 = 0x00B1;
#[cfg(windows)]
const EM_SETMARGINS_MSG: u32 = 0x00D3;
#[cfg(windows)]
thread_local! {
    /// "<folder> durchsuchen", drawn in the search edit control while it is empty.
    static PLACEHOLDER: std::cell::RefCell<Vec<u16>> = const { std::cell::RefCell::new(Vec::new()) };
}
/// How far the edit control stops short of the field's right edge: the search glyph, or also the
/// clear button once there is text.
#[cfg(windows)]
const EDIT_RIGHT_EMPTY: i32 = 45;
#[cfg(windows)]
const EDIT_RIGHT_TEXT: i32 = 66;

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Active background search owned by a single tab; dropping cancels the workers immediately.
#[cfg(windows)]
pub struct ActiveSearch {
    rx: mpsc::Receiver<SearchEvent>,
    handle: SearchHandle,
    pub stats: Option<SearchStats>,
    root_label: String,
    root_dir: Option<Arc<reforge_shell::search::SearchDir>>,
}

#[cfg(windows)]
impl Drop for ActiveSearch {
    fn drop(&mut self) {
        self.handle.cancel();
    }
}

/// Window-level search UI state (one search EDIT overlay and repaint throttle).
#[cfg(windows)]
pub struct SearchUi {
    pub edit: Option<HWND>,
    /// The "Suchoptionen" menu's settings; they apply to every search of this window.
    pub options: reforge_shell::search_query::SearchOptions,
    edit_font: Option<HFONT>,
    suppress_change: bool,
    last_paint: Option<Instant>,
    paint_timer_armed: bool,
    wake_pending: Arc<AtomicBool>,
}

#[cfg(windows)]
impl Default for SearchUi {
    fn default() -> Self {
        Self {
            edit: None,
            options: Default::default(),
            edit_font: None,
            suppress_change: false,
            last_paint: None,
            paint_timer_armed: false,
            wake_pending: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[cfg(windows)]
impl Drop for SearchUi {
    fn drop(&mut self) {
        if let Some(font) = self.edit_font.take() {
            // SAFETY: owns the HFONT created for the search EDIT control.
            let _ = unsafe { DeleteObject(font.into()) };
        }
    }
}

#[cfg(windows)]
fn search_notifier(hwnd: HWND, wake_pending: Arc<AtomicBool>) -> Arc<dyn Fn() + Send + Sync> {
    let raw_hwnd = hwnd.0 as isize;
    Arc::new(move || {
        if !wake_pending.swap(true, Ordering::AcqRel) {
            // SAFETY: posting a notification message to our live window handle from a worker
            // thread is thread-safe; if the window was destroyed the call fails harmlessly.
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(raw_hwnd as *mut _)),
                    WM_APP_SEARCH,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        }
    })
}

/// Start (or restart) a background search for `app.tabs[app.active]` in `root` for `query`.
#[cfg(windows)]
pub fn start_tab_search(hwnd: HWND, app: &mut App, root: &str, query: &str) {
    let mut parsed = SearchQuery::parse(query);
    parsed.set_options(app.search_ui.options);
    if parsed.is_empty() {
        return;
    }
    let wake_pending = app.search_ui.wake_pending.clone();
    let notify = search_notifier(hwnd, wake_pending);
    let (tx, rx) = mpsc::channel();
    let roots = if root.is_empty() {
        reforge_shell::drives()
            .into_iter()
            .map(|d| {
                let rel = d.root.trim_end_matches('\\').to_string();
                (d.root, rel)
            })
            .collect()
    } else {
        vec![(root.to_string(), String::new())]
    };
    let visibility = explorer_visibility();
    app.tabs[app.active].view.enter_search(root);
    // Drop any previous ActiveSearch before storing the new one, cancelling old workers immediately.
    app.tabs[app.active].search = None;
    let root_label = if root.is_empty() {
        String::new()
    } else {
        let shown = reforge_shell::display_name(root);
        if shown.is_empty() || shown == "." {
            root_folder_label(root)
        } else {
            shown
        }
    };
    let handle = start_search(roots, parsed, DEFAULT_MAX_RESULTS, visibility, tx, notify);
    app.tabs[app.active].search = Some(ActiveSearch {
        rx,
        handle,
        stats: None,
        root_label,
        root_dir: None,
    });
    app.search_ui.last_paint = None;
}

#[cfg(windows)]
unsafe extern "system" fn search_edit_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    field_width: usize,
) -> LRESULT {
    // SAFETY: queries parent HWND and posts messages only to our own parent window.
    unsafe {
        let parent = GetParent(hwnd).ok();
        match msg {
            WM_PAINT => {
                let result = DefSubclassProc(hwnd, msg, wp, lp);
                if GetWindowTextLengthW(hwnd) == 0 {
                    paint_placeholder(hwnd);
                }
                return result;
            }
            WM_KEYDOWN if wp.0 == VK_RETURN.0 as usize => {
                if let Some(p) = parent {
                    let _ = PostMessageW(Some(p), WM_APP_SEARCH_COMMIT, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => {
                if let Some(p) = parent {
                    let _ = PostMessageW(Some(p), WM_APP_SEARCH_CANCEL, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            WM_KEYDOWN if wp.0 == b'A' as usize && GetKeyState(VK_CONTROL.0 as i32) < 0 => {
                SendMessageW(hwnd, EM_SETSEL_MSG, Some(WPARAM(0)), Some(LPARAM(-1)));
                return LRESULT(0);
            }
            WM_CHAR if wp.0 == 13 || wp.0 == 27 => return LRESULT(0),
            WM_KILLFOCUS => {
                if let Some(p) = parent {
                    let _ = PostMessageW(Some(p), WM_APP_SEARCH_BLUR, WPARAM(0), LPARAM(0));
                }
            }
            _ => {}
        }
        let changes_text = matches!(
            msg,
            WM_CHAR | WM_KEYDOWN | WM_PASTE | WM_CUT | WM_CLEAR | WM_UNDO | WM_SETTEXT
        );
        let was_empty = changes_text && GetWindowTextLengthW(hwnd) == 0;
        let result = DefSubclassProc(hwnd, msg, wp, lp);
        if changes_text && was_empty != (GetWindowTextLengthW(hwnd) == 0) {
            fit_edit(hwnd, field_width as i32);
            let _ = InvalidateRect(Some(hwnd), None, true);
        }
        result
    }
}

/// Size the edit control to the room left of the field's buttons.
#[cfg(windows)]
fn fit_edit(edit: HWND, field_width: i32) {
    // SAFETY: `edit` is our live child control; only its size changes.
    unsafe {
        let right = if GetWindowTextLengthW(edit) == 0 {
            EDIT_RIGHT_EMPTY
        } else {
            EDIT_RIGHT_TEXT
        };
        let _ = SetWindowPos(
            edit,
            None,
            0,
            0,
            (field_width - 11 - right).max(40),
            20,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Stock keeps the grey "<folder> durchsuchen" in the empty field while it has the cursor.
#[cfg(windows)]
fn paint_placeholder(edit: HWND) {
    PLACEHOLDER.with(|text| {
        let mut text = text.borrow().clone();
        if text.is_empty() {
            return;
        }
        // SAFETY: the device context belongs to our own edit control and is released again; the
        // selected font is the control's own and is deselected before that. `text` and `rect`
        // live across the draw call.
        unsafe {
            let hdc = GetDC(Some(edit));
            if hdc.is_invalid() {
                return;
            }
            let font = HFONT(SendMessageW(edit, WM_GETFONT, None, None).0 as *mut _);
            let old = SelectObject(hdc, font.into());
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, COLORREF(0x00cd_cdcd));
            let mut rect = RECT::default();
            let _ = GetClientRect(edit, &mut rect);
            let _ = HideCaret(Some(edit));
            DrawTextW(
                hdc,
                &mut text,
                &mut rect,
                DT_SINGLELINE | DT_NOPREFIX | DT_LEFT,
            );
            let _ = ShowCaret(Some(edit));
            SelectObject(hdc, old);
            ReleaseDC(Some(edit), hdc);
        }
    });
}

/// Open the native EDIT control over the search box (or select all if already open).
#[cfg(windows)]
pub fn start_edit(hwnd: HWND) {
    window::close_edit(hwnd);
    crate::filework::finish_rename(true);
    let info = window::with_app(|app| {
        if let Some(edit) = app.search_ui.edit {
            return Some(Err(edit));
        }
        let (right, _) = app.extent();
        let rect = crate::fullscreen::overlay_field_rect(
            app.fullscreen.is_active(),
            Frame::search_rect(right)?,
        );
        let current = app.tabs[app.active].history.current().clone();
        let place = app.frame.search_placeholder(&current);
        PLACEHOLDER.with(|p| *p.borrow_mut() = place.encode_utf16().collect());
        let prefill = match current {
            Location::Search { query, .. } => query,
            _ => String::new(),
        };
        app.search_ui.suppress_change = true;
        Some(Ok((rect, prefill)))
    })
    .flatten();

    let (rect, prefill) = match info {
        Some(Ok(v)) => v,
        Some(Err(existing)) => {
            // SAFETY: `existing` is our live child EDIT control.
            unsafe {
                SendMessageW(existing, EM_SETSEL_MSG, Some(WPARAM(0)), Some(LPARAM(-1)));
                let _ = SetFocus(Some(existing));
            }
            return;
        }
        None => return,
    };

    let (x, y) = (rect.0 - CONTENT_X + 10, rect.1 + 6);
    let field_width = rect.2 - rect.0;
    let (cw, ch) = ((field_width - 11 - EDIT_RIGHT_EMPTY).max(40), 20);
    // SAFETY: creates a child EDIT control owned by our window; all strings are NUL terminated.
    let created = unsafe {
        let hinst = GetModuleHandleW(None).ok();
        let t = wide(&prefill);
        let Ok(edit) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            PCWSTR(t.as_ptr()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x80), // ES_AUTOHSCROLL
            x,
            y,
            cw,
            ch,
            Some(hwnd),
            None,
            hinst.map(Into::into),
            None,
        ) else {
            window::with_app(|app| app.search_ui.suppress_change = false);
            return;
        };
        let font = CreateFontW(
            -14,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            DEFAULT_PITCH.0 as u32,
            w!("Segoe UI Variable Text"),
        );
        SendMessageW(
            edit,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
        // Stock's text starts 11 px into the field, with no margin of the control's own.
        SendMessageW(edit, EM_SETMARGINS_MSG, Some(WPARAM(3)), Some(LPARAM(0)));
        let _ = SetWindowSubclass(edit, Some(search_edit_proc), 2, field_width.max(0) as usize);
        fit_edit(edit, field_width);
        SendMessageW(edit, EM_SETSEL_MSG, Some(WPARAM(0)), Some(LPARAM(-1)));
        let _ = SetFocus(Some(edit));
        (edit, font)
    };
    window::with_app(|app| {
        if let Some(old_font) = app.search_ui.edit_font.replace(created.1) {
            // SAFETY: replaces previous owned font handle.
            let _ = unsafe { DeleteObject(old_font.into()) };
        }
        app.search_ui.edit = Some(created.0);
        app.search_ui.suppress_change = false;
    });
    window::invalidate(hwnd);
}

/// Remove the search EDIT control if open (keeps any active search results visible).
#[cfg(windows)]
pub fn close_edit(hwnd: HWND) {
    let edit = window::with_app(|app| app.search_ui.edit.take()).flatten();
    if let Some(edit) = edit {
        // SAFETY: destroys only the child EDIT control created in `start_edit`.
        let _ = unsafe { DestroyWindow(edit) };
        window::invalidate(hwnd);
    }
}

#[cfg(windows)]
fn read_edit_text(edit: HWND) -> String {
    let mut buf = [0u16; 2048];
    // SAFETY: `buf` is a writable UTF-16 buffer of the length passed.
    let n = unsafe { GetWindowTextW(edit, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// Apply the current search text (either on live typing or on Enter commit).
#[cfg(windows)]
fn apply_search_text(hwnd: HWND, text: &str, commit: bool) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        let was_search = window::with_app(|app| {
            matches!(
                app.tabs[app.active].history.current(),
                Location::Search { .. }
            )
        })
        .unwrap_or(false);
        if was_search {
            return_to_folder(hwnd);
        }
        if commit {
            close_edit(hwnd);
            // SAFETY: restores focus to our main window.
            let _ = unsafe { SetFocus(Some(hwnd)) };
        }
        return;
    }

    let action = window::with_app(|app| {
        let cur = app.tabs[app.active].history.current().clone();
        let root = match &cur {
            Location::Search { root, .. } => root.clone(),
            Location::Folder(p) => p.clone(),
            Location::ThisPc => String::new(),
            Location::Shell(_) => return None,
        };
        if let Location::Search {
            root: cur_root,
            query: cur_query,
        } = &cur
            && cur_root == &root
            && cur_query == trimmed
        {
            return None;
        }
        Some(Location::search(&root, trimmed))
    })
    .flatten();

    if let Some(loc) = action {
        let title = window::with_app(|app| {
            app.tabs[app.active].history.go(loc.clone());
            if let Location::Search { root, query } = &loc {
                start_tab_search(hwnd, app, root, query);
            }
            let title = app.frame.tab_title(&loc);
            app.tabs[app.active].title = title.clone();
            app.tabs[app.active].icon = None;
            title
        });
        if let Some(title) = title {
            window::set_title(hwnd, &title);
            window::invalidate(hwnd);
        }
    }

    if commit {
        close_edit(hwnd);
        // SAFETY: restores keyboard focus to the main window so arrow keys / Enter work on hits.
        let _ = unsafe { SetFocus(Some(hwnd)) };
    }
}

/// Apply a pick from the "Suchoptionen" menu: change an option and search again, or put a filter
/// into the search box.
#[cfg(windows)]
pub fn apply_options_choice(hwnd: HWND, choice: crate::commandbar::SearchChoice) {
    use crate::commandbar::SearchChoice;
    match choice {
        SearchChoice::Subfolders(on) => {
            window::with_app(|app| app.search_ui.options.subfolders = on);
            refresh_search(hwnd);
        }
        SearchChoice::SystemFiles => {
            window::with_app(|app| {
                app.search_ui.options.system_files = !app.search_ui.options.system_files;
            });
            refresh_search(hwnd);
        }
        SearchChoice::ZipFiles => {
            window::with_app(|app| {
                app.search_ui.options.zip_files = !app.search_ui.options.zip_files;
            });
            refresh_search(hwnd);
        }
        SearchChoice::Contents => {
            window::with_app(|app| {
                app.search_ui.options.contents = !app.search_ui.options.contents;
            });
            refresh_search(hwnd);
        }
        SearchChoice::IndexedLocations => {
            // The same dialog stock opens: Indexing Options in the control panel.
            let _ = std::process::Command::new("control.exe")
                .arg("srchadmin.dll")
                .spawn();
        }
        SearchChoice::Filter { key, value } => {
            let current = window::with_app(|app| match app.tabs[app.active].history.current() {
                Location::Search { query, .. } => Some(query.clone()),
                _ => None,
            })
            .flatten();
            if let Some(query) = current {
                let text = apply_search_filter(&query, key, value);
                apply_search_text(hwnd, &text, true);
            }
        }
    }
}

/// Esc cancels the active search, closes the EDIT control, and returns to the root folder.
#[cfg(windows)]
pub fn cancel_and_return(hwnd: HWND) {
    close_edit(hwnd);
    let was_search = window::with_app(|app| {
        matches!(
            app.tabs[app.active].history.current(),
            Location::Search { .. }
        )
    })
    .unwrap_or(false);
    if was_search {
        return_to_folder(hwnd);
    }
    // SAFETY: restores focus to our main window.
    let _ = unsafe { SetFocus(Some(hwnd)) };
}

#[cfg(windows)]
fn return_to_folder(hwnd: HWND) {
    let target = window::with_app(|app| app.tabs[app.active].history.leave_search()).flatten();
    if let Some(root_loc) = target {
        let title = window::with_app(|app| {
            app.tabs[app.active].search = None;
            match &root_loc {
                Location::ThisPc => app.tabs[app.active].view.show_this_pc(),
                Location::Folder(p) => {
                    let _ = app.tabs[app.active].view.navigate(p);
                }
                Location::Shell(_) | Location::Search { .. } => {}
            }
            let title = app.frame.location_name(&root_loc);
            app.tabs[app.active].title = title.clone();
            app.tabs[app.active].icon = None;
            title
        });
        if let Some(title) = title {
            window::set_title(hwnd, &title);
            window::invalidate(hwnd);
        }
    }
}

/// Re-run the active search (on F5 or after delete/rename in search results).
#[cfg(windows)]
pub fn refresh_search(hwnd: HWND) {
    reforge_shell::search::clear_snapshot();
    let title = window::with_app(|app| {
        let cur = app.tabs[app.active].history.current().clone();
        if let Location::Search { root, query } = &cur {
            start_tab_search(hwnd, app, root, query);
            let title = app.frame.tab_title(&cur);
            app.tabs[app.active].title = title.clone();
            Some(title)
        } else {
            None
        }
    })
    .flatten();
    if let Some(title) = title {
        window::set_title(hwnd, &title);
        window::invalidate(hwnd);
    }
}

/// Handle `WM_COMMAND` notifications from the search EDIT control.
#[cfg(windows)]
pub fn on_command(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> bool {
    let code = ((wp.0 >> 16) & 0xffff) as u32;
    if code != EN_CHANGE_CODE {
        return false;
    }
    let sender = HWND(lp.0 as *mut _);
    let text = window::with_app(|app| {
        if app.search_ui.edit == Some(sender) && !app.search_ui.suppress_change {
            Some(read_edit_text(sender))
        } else {
            None
        }
    })
    .flatten();
    let Some(text) = text else {
        return false;
    };
    apply_search_text(hwnd, &text, false);
    true
}

#[cfg(windows)]
fn drain_search_events(hwnd: HWND, from_timer: bool) {
    let (repaint, arm_timer, kill_timer) = window::with_app(|app| {
        app.search_ui.wake_pending.store(false, Ordering::Release);
        // Apply the search sort before ingesting the first rows. Otherwise a fast query
        // can sort the entire set by the old folder key and then sort it again.
        window::sync_folder_preferences(app);
        let mut any_updates = false;
        let mut any_done = false;
        for tab in &mut app.tabs {
            let Some(active) = tab.search.as_mut() else {
                continue;
            };
            let mut batch_buf = Vec::new();
            let mut finished: Option<SearchStats> = None;
            while let Ok(ev) = active.rx.try_recv() {
                match ev {
                    SearchEvent::Batch(hits) => batch_buf.extend(hits),
                    SearchEvent::Done(stats) => finished = Some(stats),
                }
            }
            if !batch_buf.is_empty() {
                if !active.root_label.is_empty() {
                    for hit in &mut batch_buf {
                        if hit.dir.rel_dir.is_empty() || hit.dir.rel_dir == "." {
                            let reuse = active
                                .root_dir
                                .as_ref()
                                .filter(|d| d.full_dir == hit.dir.full_dir)
                                .cloned();
                            let replacement = reuse.unwrap_or_else(|| {
                                let dir = Arc::new(reforge_shell::search::SearchDir {
                                    full_dir: hit.dir.full_dir.clone(),
                                    rel_dir: active.root_label.clone(),
                                });
                                active.root_dir = Some(dir.clone());
                                dir
                            });
                            hit.dir = replacement;
                        }
                    }
                }
                tab.view.append_search_hits(&batch_buf);
                any_updates = true;
            }
            if let Some(stats) = finished {
                tab.view.finish_search(stats.truncated);
                active.stats = Some(stats);
                any_done = true;
                any_updates = true;
            }
        }
        if !any_updates && !from_timer {
            return (false, false, false);
        }
        let now = Instant::now();
        let due = from_timer
            || any_done
            || app.search_ui.last_paint.is_none_or(|t| {
                now.duration_since(t) >= Duration::from_millis(SEARCH_PAINT_INTERVAL_MS as u64)
            });
        if due {
            app.search_ui.last_paint = Some(now);
            let kill = app.search_ui.paint_timer_armed;
            app.search_ui.paint_timer_armed = false;
            (true, false, kill)
        } else {
            let arm = !app.search_ui.paint_timer_armed;
            app.search_ui.paint_timer_armed = true;
            (false, arm, false)
        }
    })
    .unwrap_or((false, false, false));

    if kill_timer {
        // SAFETY: stops only our own search-paint throttle timer.
        unsafe {
            let _ = KillTimer(Some(hwnd), SEARCH_PAINT_TIMER);
        }
    }
    if arm_timer {
        // SAFETY: starts a 50 ms throttle timer on our own window.
        unsafe {
            let _ = SetTimer(
                Some(hwnd),
                SEARCH_PAINT_TIMER,
                SEARCH_PAINT_INTERVAL_MS,
                None,
            );
        }
    }
    if repaint {
        window::invalidate(hwnd);
    }
}

/// Handle search custom messages and throttle timer. Returns true if handled.
#[cfg(windows)]
pub fn on_message(hwnd: HWND, msg: u32, wp: WPARAM) -> bool {
    match msg {
        WM_APP_SEARCH => {
            drain_search_events(hwnd, false);
            true
        }
        WM_TIMER if wp.0 == SEARCH_PAINT_TIMER => {
            drain_search_events(hwnd, true);
            true
        }
        WM_APP_SEARCH_COMMIT => {
            let text = window::with_app(|app| app.search_ui.edit.map(read_edit_text)).flatten();
            if let Some(text) = text {
                apply_search_text(hwnd, &text, true);
            }
            true
        }
        WM_APP_SEARCH_CANCEL => {
            cancel_and_return(hwnd);
            true
        }
        WM_APP_SEARCH_BLUR => {
            close_edit(hwnd);
            true
        }
        _ => false,
    }
}

// ---- selftest and benchmark -------------------------------------------------------------------

#[cfg(windows)]
fn qpc() -> i64 {
    let mut t = 0i64;
    // SAFETY: `t` is a valid out pointer.
    let _ = unsafe { QueryPerformanceCounter(&mut t) };
    t
}

#[cfg(windows)]
fn ms_between(a: i64, b: i64) -> f64 {
    let mut f = 0i64;
    // SAFETY: `f` is a valid out pointer.
    let _ = unsafe { QueryPerformanceFrequency(&mut f) };
    (b - a) as f64 * 1000.0 / f as f64
}

#[cfg(windows)]
fn pump_until(timeout_ms: f64, mut cond: impl FnMut() -> bool) -> bool {
    let t0 = qpc();
    let mut msg = MSG::default();
    loop {
        // SAFETY: pumps pending messages on this thread's own message queue.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if cond() {
            return true;
        }
        if ms_between(t0, qpc()) >= timeout_ms {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(windows)]
fn require(cond: bool, msg: &str) -> R<()> {
    if cond { Ok(()) } else { Err(msg.into()) }
}

/// Exercise search through the real window procedure on the invisible desktop.
#[cfg(windows)]
pub fn selftest(scratch: &Path) -> R<()> {
    std::fs::create_dir_all(scratch)?;
    let root = scratch.join(format!(
        "search-selftest-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    std::fs::create_dir_all(root.join("alpha").join("deep"))?;
    std::fs::create_dir_all(root.join("beta"))?;
    std::fs::create_dir_all(root.join("gamma").join("sub").join("match_folder"))?;
    std::fs::write(
        root.join("alpha").join("deep").join("match_target.txt"),
        b"target-bytes",
    )?;
    std::fs::write(root.join("beta").join("other.txt"), b"other")?;
    std::fs::write(
        root.join("gamma")
            .join("sub")
            .join("match_folder")
            .join("inside.txt"),
        b"inside-bytes",
    )?;
    for i in 0..100 {
        std::fs::write(root.join("beta").join(format!("filler_{i}.log")), b"x")?;
    }

    let run = |text: &str, cap: usize, contents: bool| -> R<(SearchStats, Vec<String>)> {
        let (tx, rx) = mpsc::channel();
        let _handle = start_search(
            vec![(root.to_string_lossy().into_owned(), String::new())],
            {
                let mut query = SearchQuery::parse(text);
                let mut opts = query.options();
                opts.contents = contents;
                query.set_options(opts);
                query
            },
            cap,
            explorer_visibility(),
            tx,
            Arc::new(|| {}),
        );
        let mut rows = vec![];
        loop {
            match rx.recv_timeout(std::time::Duration::from_secs(10))? {
                SearchEvent::Batch(hits) => {
                    rows.extend(hits.iter().map(|h| String::from_utf16_lossy(&h.name_utf16)))
                }
                SearchEvent::Done(stats) => {
                    require(
                        stats.matches_found == rows.len(),
                        "lost a batch during search",
                    )?;
                    return Ok((stats, rows));
                }
            }
        }
    };
    let (stats, rows) = run("filler", 17, false)?;
    require(
        stats.truncated && rows.len() == 17,
        "stream truncated early",
    )?;
    let (stats, rows) = run("filler", 200, false)?;
    require(
        !stats.reused && rows.len() == 100,
        "cached an incomplete scan",
    )?;
    // A just-created NTFS tree can still signal a change on the first full walk.
    // After a stable walk, require reuse for a different query.
    require(
        run("target", 200, false)?.1 == ["match_target.txt"],
        "wrong target result",
    )?;
    let (stats, rows) = run("inside", 200, false)?;
    require(
        stats.reused && rows == ["inside.txt"],
        "second query did not reuse tree",
    )?;
    let renamed = root.join("beta").join("renamed.txt");
    let other = root.join("beta").join("other.txt");
    std::fs::rename(&other, &renamed)?;
    let (stats, rows) = run("other OR renamed", 200, false)?;
    require(
        !stats.reused && rows == ["renamed.txt"],
        "stale after nested rename",
    )?;
    std::fs::remove_file(&renamed)?;
    require(
        run("renamed", 200, false)?.1.is_empty(),
        "stale after delete",
    )?;
    std::fs::write(&other, b"other")?;
    require(
        run("other", 200, false)?.1 == ["other.txt"],
        "stale after create",
    )?;
    require(
        run("inhalt:bytes ext:txt OR content:other ext:log", 200, true)?
            .1
            .len()
            == 2,
        "wrong content alternatives",
    )?;
    println!("PASS result limit, reuse, nested rename/delete/create and content filters");

    let hwnd = window::test_window_sized(&root.to_string_lossy(), 1280, 720)?;
    let result: R<()> = (|| {
        window::test_paint(hwnd);

        // 1. Ctrl+F opens search EDIT; Esc closes; clicking search box opens it again.
        reforge_win::frame::test_key(hwnd, b'F' as u16, true, false)?;
        let edit = window::with_app(|app| app.search_ui.edit).flatten();
        require(edit.is_some(), "Ctrl+F should open search EDIT")?;
        let edit_hwnd = edit.unwrap();
        // SAFETY: sends VK_ESCAPE to our own child EDIT control.
        unsafe {
            SendMessageW(
                edit_hwnd,
                WM_KEYDOWN,
                Some(WPARAM(VK_ESCAPE.0 as usize)),
                Some(LPARAM(0)),
            );
        }
        require(
            pump_until(1000.0, || {
                window::with_app(|app| app.search_ui.edit.is_none()).unwrap_or(false)
            }),
            "Esc should close search EDIT",
        )?;

        let search_rect = window::with_app(|app| app.frame.hits.search).unwrap();
        let cx = (search_rect.0 + search_rect.2) / 2 - CONTENT_X;
        let cy = (search_rect.1 + search_rect.3) / 2;
        // SAFETY: sends real left click to our own test window.
        unsafe {
            SendMessageW(
                hwnd,
                WM_LBUTTONDOWN,
                Some(WPARAM(1)),
                Some(LPARAM(((cy as u16 as isize) << 16) | (cx as u16 as isize))),
            );
        }
        let edit_hwnd = window::with_app(|app| app.search_ui.edit)
            .flatten()
            .ok_or("clicking search box should open search EDIT")?;
        println!("PASS activation: Ctrl+F, Esc, and clicking search box");

        // 2. Typing starts search and streams results into the list + updates titles & status.
        let t_type = qpc();
        let q_wide = wide("match");
        // SAFETY: sets text on our child EDIT, which triggers EN_CHANGE through WM_COMMAND.
        unsafe {
            SetWindowTextW(edit_hwnd, PCWSTR(q_wide.as_ptr()))?;
        }
        let done = pump_until(5000.0, || {
            window::with_app(|app| {
                app.tabs[app.active]
                    .view
                    .search
                    .as_ref()
                    .is_some_and(|s| s.done)
            })
            .unwrap_or(false)
        });
        require(done, "search for 'match' did not finish in time")?;
        window::test_paint(hwnd);
        require(
            window::test_canvas_pixels().is_some_and(|(_, _, pixels)| {
                pixels
                    .iter()
                    .any(|pixel| matches!(pixel & 0x00ff_ffff, 0xe6cc3c | 0xa3890a))
            }),
            "search filenames should contain warm yellow match boxes",
        )?;
        let elapsed_ui = ms_between(t_type, qpc());
        let (loc_ok, title, names, stats, dirs) = window::with_app(|app| {
            let tab = &app.tabs[app.active];
            let loc_ok = matches!(
                tab.history.current(),
                Location::Search { query, .. } if query == "match"
            );
            let names: Vec<String> = (0..tab.view.listing.len())
                .map(|i| tab.view.listing.name(i))
                .collect();
            let dirs: Vec<String> = tab
                .view
                .search
                .as_ref()
                .map(|s| {
                    s.folder_ids
                        .iter()
                        .map(|&id| s.dirs[id as usize].rel_dir.clone())
                        .collect()
                })
                .unwrap_or_default();
            (
                loc_ok,
                tab.title.clone(),
                names,
                tab.search.as_ref().and_then(|s| s.stats),
                dirs,
            )
        })
        .ok_or("missing app")?;
        require(loc_ok, "history current should be Location::Search")?;
        require(
            title.contains(" - Suchergebnisse in "),
            &format!("unexpected tab title: {title}"),
        )?;
        require(
            names.contains(&"match_target.txt".to_string())
                && names.contains(&"match_folder".to_string())
                && names.len() == 2,
            &format!("expected 2 search hits, got {names:?}"),
        )?;
        require(
            dirs.contains(&"alpha\\deep".to_string()) && dirs.contains(&"gamma\\sub".to_string()),
            &format!("expected relative paths, got {dirs:?}"),
        )?;
        println!(
            "PASS typing & streaming: 2 hits arrived (first {:?} ms, total {:.2} ms, UI roundtrip {elapsed_ui:.2} ms)",
            stats.and_then(|s| s.first_result_ms),
            stats.map_or(0.0, |s| s.elapsed_ms),
        );

        // 3. Context menu & opening a result folder with Enter.
        window::test_select("match_target.txt");
        let (paths, parent) = window::with_app(|app| {
            let v = &app.tabs[app.active].view;
            let row = *v.selection.rows.first().unwrap();
            (
                v.selected_paths(),
                std::path::PathBuf::from(&v.parent_dir(row)),
            )
        })
        .unwrap();
        let menu_count =
            reforge_shell::context_menu::context_menu_item_count(hwnd, &paths, &parent)?;
        require(menu_count > 0, "context menu on search result had 0 items")?;

        // Press Enter on edit to close edit and focus main window, then select match_folder and open it.
        // SAFETY: sends Enter to our child EDIT.
        unsafe {
            SendMessageW(
                edit_hwnd,
                WM_KEYDOWN,
                Some(WPARAM(VK_RETURN.0 as usize)),
                Some(LPARAM(0)),
            );
        }
        pump_until(500.0, || {
            window::with_app(|app| app.search_ui.edit.is_none()).unwrap_or(false)
        });
        window::test_select("match_folder");
        // SAFETY: sends Enter to our main window procedure.
        unsafe {
            SendMessageW(
                hwnd,
                WM_KEYDOWN,
                Some(WPARAM(VK_RETURN.0 as usize)),
                Some(LPARAM(0)),
            );
        }
        let opened_folder = window::with_app(|app| {
            matches!(
                app.tabs[app.active].history.current(),
                Location::Folder(p) if p.contains("match_folder")
            ) && app.tabs[app.active].view.search.is_none()
        })
        .unwrap_or(false);
        require(
            opened_folder,
            "Enter on match_folder should open that folder",
        )?;
        require(
            window::test_has_name("inside.txt"),
            "opened match_folder should list inside.txt",
        )?;
        println!("PASS context menu ({menu_count} items) & opening search result folder");

        // 4. Backspace returns to search results; Esc cancels and returns to root folder.
        // SAFETY: sends Backspace to our main window procedure.
        unsafe {
            SendMessageW(
                hwnd,
                WM_KEYDOWN,
                Some(WPARAM(VK_BACK.0 as usize)),
                Some(LPARAM(0)),
            );
        }
        require(
            pump_until(5000.0, || {
                window::with_app(|app| {
                    app.tabs[app.active]
                        .view
                        .search
                        .as_ref()
                        .is_some_and(|s| s.done)
                })
                .unwrap_or(false)
            }),
            "Backspace should return to search results",
        )?;
        // Press Esc while in search results (list focused).
        // SAFETY: sends Escape to our main window procedure.
        unsafe {
            SendMessageW(
                hwnd,
                WM_KEYDOWN,
                Some(WPARAM(VK_ESCAPE.0 as usize)),
                Some(LPARAM(0)),
            );
        }
        let back_at_root = window::with_app(|app| {
            matches!(app.tabs[app.active].history.current(), Location::Folder(_))
                && app.tabs[app.active].view.search.is_none()
                && app.tabs[app.active].search.is_none()
        })
        .unwrap_or(false);
        require(back_at_root, "Esc should return to root folder")?;
        window::test_paint(hwnd);
        require(
            window::test_canvas_pixels().is_some_and(|(_, _, pixels)| {
                pixels.iter().all(|pixel| pixel & 0x00ff_ffff != 0xe6cc3c)
            }),
            "ordinary folders should not retain search match boxes",
        )?;
        println!("PASS Backspace returns to search results & Esc cancels back to folder");

        // 5. Cancel on new query + navigation away cancels old search.
        reforge_win::frame::test_key(hwnd, b'E' as u16, true, false)?;
        let edit2 = window::with_app(|app| app.search_ui.edit)
            .flatten()
            .ok_or("Ctrl+E should open search EDIT")?;
        let q1 = wide("filler");
        let q2 = wide("match_target");
        // SAFETY: rapid query replacement through real EDIT EN_CHANGE messages.
        unsafe {
            SetWindowTextW(edit2, PCWSTR(q1.as_ptr()))?;
            SetWindowTextW(edit2, PCWSTR(q2.as_ptr()))?;
        }
        require(
            pump_until(5000.0, || {
                window::with_app(|app| {
                    app.tabs[app.active]
                        .view
                        .search
                        .as_ref()
                        .is_some_and(|s| s.done)
                })
                .unwrap_or(false)
            }),
            "replaced query search did not finish",
        )?;
        let names = window::test_listing_names();
        require(
            names == vec!["match_target.txt".to_string()],
            &format!("rapid query replace leaked old results: {names:?}"),
        )?;

        // Start search then immediately navigate via Backspace (cmd_back) to verify navigation away cancels.
        let q3 = wide("filler");
        // SAFETY: triggers search via EDIT EN_CHANGE.
        unsafe {
            SetWindowTextW(edit2, PCWSTR(q3.as_ptr()))?;
        }
        // Close edit and press Backspace immediately.
        // SAFETY: sends Escape/Backspace to our own test window.
        unsafe {
            SendMessageW(
                hwnd,
                WM_KEYDOWN,
                Some(WPARAM(VK_BACK.0 as usize)),
                Some(LPARAM(0)),
            );
        }
        pump_until(500.0, || false);
        let nav_cancelled = window::with_app(|app| {
            matches!(app.tabs[app.active].history.current(), Location::Folder(_))
                && app.tabs[app.active].view.search.is_none()
                && app.tabs[app.active].search.is_none()
                && !window::test_has_name("filler_0.log")
        })
        .unwrap_or(false);
        require(nav_cancelled, "navigation away must cancel search cleanly")?;
        println!("PASS cancel on new query & navigation away cancels");

        Ok(())
    })();

    close_edit(hwnd);
    // SAFETY: destroys only our selftest window.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    let _ = std::fs::remove_dir_all(&root);
    println!("cleaned up selftest fixture: {}", root.display());
    if let Err(e) = result {
        println!("FAIL search selftest: {e}");
        return Err(e);
    }
    Ok(())
}

#[cfg(windows)]
fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

/// Compare full path sets without logging file names from the user's folder.
#[cfg(windows)]
pub fn compare_paths(root: &str, text: &str, contents: bool) -> R<()> {
    use std::collections::BTreeSet;
    let mut query = SearchQuery::parse(text);
    let mut options = query.options();
    options.contents = contents;
    query.set_options(options);
    let mut ours = BTreeSet::new();
    let mut native = BTreeSet::new();
    let (tx, rx) = mpsc::channel();
    let _handle = start_search(
        vec![(root.to_owned(), String::new())],
        query,
        DEFAULT_MAX_RESULTS,
        explorer_visibility(),
        tx,
        Arc::new(|| {}),
    );
    loop {
        match rx.recv_timeout(Duration::from_secs(60))? {
            SearchEvent::Batch(hits) => {
                for h in hits {
                    let path = format!(
                        "{}{}",
                        h.dir.full_dir,
                        String::from_utf16_lossy(&h.name_utf16)
                    );
                    require(ours.insert(path), "duplicate result")?;
                }
            }
            SearchEvent::Done(stats) => {
                require(stats.matches_found == ours.len(), "incomplete delivery")?;
                println!(
                    "Reforge {} matches ({} native), {:.2} ms",
                    ours.len(),
                    stats.native_hits,
                    stats.elapsed_ms
                );
                break;
            }
        }
    }
    if contents {
        // A provider query without the same menu setting isn't comparable.
        return Ok(());
    }
    let timer = std::time::Instant::now();
    std::thread::scope(|s| {
        s.spawn(|| {
            reforge_win::search::in_apartment(|| {
                println!("Indexed scope {}", reforge_win::search::crawl_scope(root)?);
                reforge_win::search::search_paths(
                    root,
                    text,
                    true,
                    false,
                    &std::sync::atomic::AtomicBool::new(false),
                    |path| {
                        native.insert(path);
                        native.len() <= DEFAULT_MAX_RESULTS
                    },
                )
            })
        })
        .join()
        .unwrap()
    })?;
    println!(
        "Windows provider {} matches, {:.2} ms, {} Reforge only, {} Windows only",
        native.len(),
        timer.elapsed().as_secs_f64() * 1000.,
        ours.difference(&native).count(),
        native.difference(&ours).count()
    );
    Ok(())
}

/// Build a nested fixture tree of `count` files (default 100,000), measure Reforge parallel
/// search vs IShellFolder single-threaded baseline for few-hit and many-hit queries, and clean up.
#[cfg(windows)]
pub fn benchmark(scratch: &Path, count: usize, with_provider: bool) -> R<()> {
    std::fs::create_dir_all(scratch)?;
    let root = scratch.join(format!(
        "search-bench-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    let t_create = Instant::now();
    let top_dirs = 10usize;
    let sub_dirs = 20usize; // 200 leaf directories
    let mut leaf_dirs = Vec::with_capacity(top_dirs * sub_dirs);
    for a in 0..top_dirs {
        for b in 0..sub_dirs {
            let p = root
                .join(format!("group_{a:02}"))
                .join(format!("sub_{b:02}"));
            std::fs::create_dir_all(&p)?;
            leaf_dirs.push(p);
        }
    }
    let words = [
        "Backups",
        "Learning",
        "Playground",
        "report",
        "IMG",
        "Vortex",
        "swr-wt",
        "Tools",
    ];
    let exts = ["txt", "ps1", "md", "rs", "png", "docx"];
    let threads = 8usize;
    let chunk = count.div_ceil(threads);
    std::thread::scope(|s| -> std::io::Result<()> {
        let mut handles = Vec::new();
        for t in 0..threads {
            let start = t * chunk;
            let end = (start + chunk).min(count);
            let leaf_dirs = &leaf_dirs;
            handles.push(s.spawn(move || -> std::io::Result<()> {
                for i in start..end {
                    let dir = &leaf_dirs[i % leaf_dirs.len()];
                    let name = if i % 10_000 == 42 {
                        format!("needle_rare_{i}.txt")
                    } else {
                        format!("{}{}.{}", words[i % 8], (i * 7919) % 100_003, exts[i % 6])
                    };
                    std::fs::File::create(dir.join(name))?;
                }
                Ok(())
            }));
        }
        for h in handles {
            h.join()
                .map_err(|_| std::io::Error::other("worker panicked"))??;
        }
        Ok(())
    })?;
    println!(
        "created {count} files across {} leaf dirs in {} in {:.2} s",
        leaf_dirs.len(),
        root.display(),
        t_create.elapsed().as_secs_f64()
    );

    let root_str = format!("{}\\", root.to_string_lossy().trim_end_matches('\\'));
    let run_reforge = |query_str: &str| -> SearchStats {
        let (tx, rx) = mpsc::channel();
        let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let _handle = start_search(
            vec![(root_str.clone(), String::new())],
            SearchQuery::parse(query_str),
            DEFAULT_MAX_RESULTS,
            explorer_visibility(),
            tx,
            notify,
        );
        let mut delivered = 0;
        let mut final_stats = SearchStats::default();
        while let Ok(ev) = rx.recv() {
            if let SearchEvent::Done(s) = ev {
                final_stats = s;
                break;
            } else if let SearchEvent::Batch(hits) = ev {
                delivered += hits.len();
            }
        }
        assert_eq!(delivered, final_stats.matches_found);
        final_stats
    };

    // Warm the filesystem cache once before timed runs.
    let cold = run_reforge("needle_rare");
    println!(
        "First direct search {:.2} ms, {} hits, reused={}",
        cold.elapsed_ms, cold.matches_found, cold.reused
    );

    let runs = 5usize;
    for (label, query_str) in [
        ("few hits ('needle_rare')", "needle_rare"),
        ("many hits ('report')", "report"),
    ] {
        let mut uncached = Vec::new();
        for _ in 0..runs {
            reforge_shell::search::clear_snapshot();
            let s = run_reforge(query_str);
            uncached.push(s.elapsed_ms);
        }
        println!(
            "Direct walk [{label}] median of {runs} {:.2} ms",
            median(uncached)
        );
        let mut first_ms = Vec::new();
        let mut total_ms = Vec::new();
        let mut last = SearchStats::default();
        for _ in 0..runs {
            let s = run_reforge(query_str);
            if let Some(f) = s.first_result_ms {
                first_ms.push(f);
            }
            total_ms.push(s.elapsed_ms);
            last = s;
        }
        let mem = process_memory_bytes()
            .map(|(ws, peak)| {
                format!(
                    "ws {:.1} MB, peak {:.1} MB",
                    ws as f64 / 1e6,
                    peak as f64 / 1e6
                )
            })
            .unwrap_or_else(|| "n/a".into());
        println!(
            "Reforge parallel [{label}] reused={} (median of {runs}): first {:.2} ms, complete {:.2} ms, matches {}, dirs {}, scanned {}, threads {}, {mem}",
            last.reused,
            median(first_ms),
            median(total_ms),
            last.matches_found,
            last.dirs_visited,
            last.entries_scanned,
            last.threads_used,
        );

        if with_provider {
            let provider = std::thread::scope(|s| {
                s.spawn(|| {
                    reforge_win::search::in_apartment(|| {
                        let mut times = Vec::new();
                        for _ in 0..3 {
                            let t = std::time::Instant::now();
                            let mut n = 0usize;
                            reforge_win::search::search_paths(
                                &root_str,
                                query_str,
                                true,
                                false,
                                &std::sync::atomic::AtomicBool::new(false),
                                |_| {
                                    n += 1;
                                    true
                                },
                            )?;
                            times.push(t.elapsed().as_secs_f64() * 1000.);
                            println!("Windows storage provider [{label}] {n} matches");
                        }
                        Ok(median(times))
                    })
                })
                .join()
                .unwrap()
            });
            println!("Windows storage provider [{label}] complete ms (median of 3) {provider:?}");
        }
        let shell_q = SearchQuery::parse(query_str);
        let mut s_first = Vec::new();
        let mut s_total = Vec::new();
        let mut s_last = SearchStats::default();
        for _ in 0..3 {
            let s = shell_search_baseline(&root_str, &shell_q)?;
            if let Some(f) = s.first_result_ms {
                s_first.push(f);
            }
            s_total.push(s.elapsed_ms);
            s_last = s;
        }
        println!(
            "Shell IShellFolder baseline [{label}] (median of 3, 1 thread): first {:.2} ms, complete {:.2} ms, matches {}, dirs {}, scanned {}",
            median(s_first),
            median(s_total),
            s_last.matches_found,
            s_last.dirs_visited,
            s_last.entries_scanned,
        );
    }

    // Also measure end-to-end UI streaming inside an already-painted real window for the many-hits query.
    let hwnd = window::test_window_sized(&root_str, 1280, 720)?;
    window::test_paint(hwnd);
    for input in ["report", "needle_rare", "report", "needle_rare", "report"] {
        let t_ui = qpc();
        reforge_win::frame::test_key(hwnd, b'F' as u16, true, false)?;
        if let Some(edit) = window::with_app(|app| app.search_ui.edit).flatten() {
            let q = wide(input);
            // SAFETY: sets text on our test window's child EDIT control.
            unsafe {
                let _ = SetWindowTextW(edit, PCWSTR(q.as_ptr()));
            }
        }
        let setup_ms = ms_between(t_ui, qpc());
        let mut first_ui_ms: Option<f64> = None;
        let ui_done = pump_until(30_000.0, || {
            window::with_app(|app| {
                let tab = &app.tabs[app.active];
                if first_ui_ms.is_none() && !tab.view.listing.is_empty() {
                    first_ui_ms = Some(ms_between(t_ui, qpc()));
                }
                tab.view.search.as_ref().is_some_and(|s| s.done)
            })
            .unwrap_or(false)
        });
        window::test_paint(hwnd);
        let ui_total_ms = ms_between(t_ui, qpc());
        let (ui_rows, ui_mem) = (
            window::with_app(|app| app.tabs[app.active].view.listing.len()).unwrap_or(0),
            process_memory_bytes()
                .map(|(ws, peak)| {
                    format!(
                        "ws {:.1} MB, peak {:.1} MB",
                        ws as f64 / 1e6,
                        peak as f64 / 1e6
                    )
                })
                .unwrap_or_else(|| "n/a".into()),
        );
        println!(
            "Reforge UI streaming [{input}] setup={setup_ms:.2}, done={ui_done}, first_observed={first_ui_ms:?} ms, complete+paint={ui_total_ms:.2} ms, rows={ui_rows}, {ui_mem}"
        );
        require(ui_done, "UI timed out")?;
    }
    close_edit(hwnd);
    // SAFETY: destroys only our benchmark window.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }

    std::fs::remove_dir_all(&root)?;
    println!("deleted benchmark fixture: {}", root.display());
    Ok(())
}

#[cfg(windows)]
thread_local! { static HIGHLIGHT_QUERY: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) }; }
#[cfg(windows)]
pub struct HighlightQuery(String);
#[cfg(windows)]
pub fn highlight_query(query: &str) -> HighlightQuery {
    HighlightQuery(HIGHLIGHT_QUERY.with(|q| q.replace(query.into())))
}
#[cfg(windows)]
impl Drop for HighlightQuery {
    fn drop(&mut self) {
        HIGHLIGHT_QUERY.with(|q| {
            q.replace(std::mem::take(&mut self.0));
        });
    }
}

/// Redraw the same complete GDI run through clipped match boxes so kerning stays intact.
/// Empty query returns before touching the canvas, preserving ordinary folder pixels.
#[cfg(windows)]
pub fn highlight_name(
    canvas: &mut reforge_ui::Canvas,
    font: &reforge_ui::TextRenderer,
    position: (i32, i32),
    name: (&str, &str),
    clip: (i32, i32, i32, i32),
) {
    HIGHLIGHT_QUERY.with(|q| {
        let query = q.borrow();
        if query.is_empty() {
            return;
        }
        let ranges = visible_match_ranges(name.1, name.0, &query, 0).0;
        draw_match_ranges(
            canvas,
            font,
            (position.0, position.1, 17),
            name.0,
            clip,
            &ranges,
        );
    });
}

#[cfg(windows)]
fn draw_match_ranges(
    canvas: &mut reforge_ui::Canvas,
    font: &reforge_ui::TextRenderer,
    position: (i32, i32, i32),
    name: &str,
    clip: (i32, i32, i32, i32),
    ranges: &[(usize, usize)],
) {
    if ranges.is_empty() {
        return;
    }
    let (x, y, height) = position;
    reforge_win::frame::flush();
    for &(start, end) in ranges {
        let left = x + font.width(&name[..start]);
        let right = x + font.width(&name[..end]);
        let r = (
            left.max(clip.0),
            y.max(clip.1),
            right.min(clip.2),
            (y + height).min(clip.3),
        );
        if r.0 < r.2 && r.1 < r.3 {
            canvas.fill_rect(r.0, r.1, r.2 - r.0, r.3 - r.1, 0xe6cc3c);
            font.draw_clipped(canvas.hdc(), x, y, name, 0x000000, r);
            reforge_win::frame::flush();
        }
    }
}

#[cfg(windows)]
fn draw_rounded_highlight_pill(
    canvas: &mut reforge_ui::Canvas,
    r: (i32, i32, i32, i32),
    fill: u32,
    border: u32,
) {
    let (x0, y0, x1, y1) = r;
    let w = x1 - x0;
    let h = y1 - y0;
    if w < 8 || h < 8 {
        canvas.fill_rect(x0, y0, w, h, fill);
        return;
    }
    canvas.fill_rect(x0, y0, w, h, fill);
    // 1 px rounded border matching Stock Win11 26300 (r=3) AA corner ramps on #191919.
    canvas.fill_rect(x0 + 3, y0, w - 6, 1, border);
    canvas.fill_rect(x0 + 3, y1 - 1, w - 6, 1, border);
    canvas.fill_rect(x0, y0 + 3, 1, h - 6, border);
    canvas.fill_rect(x1 - 1, y0 + 3, 1, h - 6, border);
    let bg = reforge_ui::theme::LIST_BG;
    let blend = crate::hover::blend_rgb;
    let corner: [(i32, i32, u32); 8] = [
        (0, 0, blend(bg, border, 0.03)),
        (1, 0, blend(bg, border, 0.42)),
        (2, 0, blend(bg, border, 0.72)),
        (0, 1, blend(bg, border, 0.42)),
        (1, 1, blend(fill, border, 0.56)),
        (2, 1, blend(fill, border, 0.04)),
        (0, 2, blend(bg, border, 0.72)),
        (1, 2, blend(fill, border, 0.04)),
    ];
    for &(dx, dy, c) in &corner {
        canvas.fill_rect(x0 + dx, y0 + dy, 1, 1, c);
        canvas.fill_rect(x1 - 1 - dx, y0 + dy, 1, 1, c);
        canvas.fill_rect(x0 + dx, y1 - 1 - dy, 1, 1, c);
        canvas.fill_rect(x1 - 1 - dx, y1 - 1 - dy, 1, 1, c);
    }
}

/// Overlay matches using the already fitted grid and its shared layout constants. The regular
/// renderer owns layout, thumbnail fitting and all non-search pixels, including partial paints.
#[cfg(windows)]
pub fn highlight_grid(
    canvas: &mut reforge_ui::Canvas,
    grid: &crate::view_modes::Grid,
    font: &reforge_ui::TextRenderer,
    view: &crate::view::ListView,
    dirty: Option<crate::frame::Rect>,
) {
    use crate::{settings::ViewMode, view_modes::*};
    HIGHLIGHT_QUERY.with(|q| {
        let query = q.borrow();
        if query.is_empty() || view.search.is_none() {
            return;
        }
        let pane = (grid.left, ITEMS_TOP, grid.right, grid.bottom);
        let Some(area) = crate::hover::intersect_rect(pane, dirty.unwrap_or(pane)) else {
            return;
        };
        let scroll = view.scroll_offset();
        let doc = (
            area.0 + scroll.0,
            area.1 + scroll.1,
            area.2 + scroll.0,
            area.3 + scroll.1,
        );
        for i in grid.items_in_doc_rect(doc) {
            let (dx0, dy0, dx1, dy1) = grid.item_rect(i);
            let (x, y, right, bottom) = (
                dx0 - scroll.0,
                dy0 - scroll.1,
                dx1 - scroll.0,
                dy1 - scroll.1,
            );
            let Some(clip) = crate::hover::intersect_rect(pane, (x, y, right, bottom)) else {
                continue;
            };
            let name = view.listing.name(i);
            let entry = view.listing.entry(i);
            let label = view.show_name(&name, entry.is_dir());
            let mut draw = |line: &str, lx: i32, ly: i32, offset: usize| {
                let (ranges, next) = visible_match_ranges(label, line, &query, offset);
                draw_match_ranges(canvas, font, (lx, ly, LINE_H), line, clip, &ranges);
                next
            };
            if let Some(spec) = icon_spec(grid.mode) {
                let mut offset = 0;
                for (n, line) in wrap_name(label, spec.wrap_w, spec.max_lines, |s| font.width(s))
                    .iter()
                    .enumerate()
                {
                    let lx = x + (right - x - font.width(line) + 1).div_euclid(2);
                    offset = draw(line, lx, y + grid.text_top(i) + n as i32 * LINE_H, offset);
                }
                continue;
            }
            match grid.mode {
                ViewMode::List | ViewMode::SmallIcons => {
                    let tx = x + ROW_TEXT_X;
                    let line = font.fit_end_ellipsis(label, (right - tx - LIST_TEXT_PAD).max(8));
                    draw(&line, tx, y + (bottom - y - LINE_H) / 2, 0);
                }
                ViewMode::Content => {
                    // Same text, font and position as the row painter (view_modes::render).
                    let tx = x + CONTENT_TEXT_X;
                    let scrollbar_extra = if grid.max_scroll().1 == 0 {
                        GRID_SCROLLBAR_W
                    } else {
                        0
                    };
                    let cols = reforge_shell::content_spec::content_columns(
                        right - x + scrollbar_extra + CONTENT_LIST_PAD,
                    );
                    let avail = (x + 1 + cols.right_x - 12 - tx).max(40);
                    render::with_content_name_font(|name_font| {
                        let line = name_font.fit(label, avail);
                        let (ranges, _) = visible_match_ranges(label, &line, &query, 0);
                        for &(start, end) in &ranges {
                            let left = tx + name_font.width(&line[..start]);
                            let right = tx + name_font.width(&line[..end]);
                            let r = (
                                (left - 2).max(clip.0),
                                (y + CONTENT_NAME_Y).max(clip.1),
                                (right + 2).min(clip.2),
                                (y + CONTENT_NAME_Y + 21).min(clip.3),
                            );
                            if r.0 < r.2 && r.1 < r.3 {
                                if crate::sel_dim::is_dim() {
                                    // Live Stock Win11 26300 inactive highlight pill:
                                    // #a3890a fill, 1 px rounded #ffab00 border (r=3), white text.
                                    draw_rounded_highlight_pill(canvas, r, 0xa3890a, 0xffab00);
                                    name_font.draw(
                                        canvas,
                                        (tx, y + CONTENT_NAME_Y),
                                        &line,
                                        0xffffff,
                                        r,
                                        crate::frame::CONTENT_X,
                                    );
                                } else {
                                    canvas.fill_rect(r.0, r.1, r.2 - r.0, r.3 - r.1, 0xe6cc3c);
                                    name_font.draw(
                                        canvas,
                                        (tx, y + CONTENT_NAME_Y),
                                        &line,
                                        0x000000,
                                        r,
                                        crate::frame::CONTENT_X,
                                    );
                                }
                            }
                        }
                    });
                }
                ViewMode::Tiles => {
                    let folder = entry.is_dir()
                        || name
                            .rsplit_once('.')
                            .is_some_and(|(_, e)| e.eq_ignore_ascii_case("zip"));
                    let mut offset = 0;
                    let ly = y + if folder { 9 } else { 2 };
                    for (n, line) in wrap_name(label, TILE_WRAP_W, 2, |s| font.width(s))
                        .iter()
                        .enumerate()
                    {
                        offset = draw(line, x + TILE_TEXT_X, ly + n as i32 * LINE_H, offset);
                    }
                }
                _ => {}
            }
        }
    });
}
