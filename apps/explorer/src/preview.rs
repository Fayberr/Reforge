//! Asynchronous Preview / Details pane (`Vorschau` button and `Alt+P`).
//!
//! Pure layout, extension classification, aspect-ratio fitting, and text sanitization live at
//! the top level so they are unit-tested on any host. Shell image extraction and disk reads run
//! exclusively on a background worker thread with generation-based cancellation and never block
//! UI painting.

/// Default preview pane width in pixels (including its 4 px left divider).
pub const DEFAULT_WIDTH: i32 = 320;
/// Minimum resizable preview pane width in pixels.
pub const MIN_WIDTH: i32 = 200;
/// Maximum resizable preview pane width in pixels.
pub const MAX_WIDTH: i32 = 2000;
/// Width of the resizable vertical divider on the left edge of the preview pane.
pub const DIVIDER_W: i32 = 4;
/// Maximum bytes read for a text/code file preview.
pub const MAX_TEXT_BYTES: usize = 32 * 1024;
/// Maximum stored lines after sanitizing a text preview.
pub const MAX_TEXT_LINES: usize = 200;

/// Clamp a preview pane width to `[MIN_WIDTH, MAX_WIDTH]` while leaving room for the list pane.
pub fn clamp_width(width: i32, window_right: i32, nav_right: i32) -> i32 {
    let min_list_w = 200;
    let avail_max = (window_right - nav_right - min_list_w).clamp(MIN_WIDTH, MAX_WIDTH);
    width.clamp(MIN_WIDTH, avail_max)
}

/// True for text/code extensions rendered as wrapped plain-text preview.
pub fn is_text_ext(ext_lower: &str) -> bool {
    matches!(
        ext_lower,
        "txt"
            | "md"
            | "rs"
            | "json"
            | "toml"
            | "ps1"
            | "py"
            | "js"
            | "ts"
            | "css"
            | "html"
            | "xml"
            | "yaml"
            | "yml"
            | "ini"
            | "cfg"
            | "log"
            | "c"
            | "h"
            | "cpp"
            | "bat"
            | "sh"
            | "csv"
    )
}

/// Decode a single Windows-1252 (CP1252) byte into its Unicode scalar value.
fn decode_cp1252_byte(b: u8) -> char {
    match b {
        0x80 => '\u{20AC}',
        0x82 => '\u{201A}',
        0x83 => '\u{0192}',
        0x84 => '\u{201E}',
        0x85 => '\u{2026}',
        0x86 => '\u{2020}',
        0x87 => '\u{2021}',
        0x88 => '\u{02C6}',
        0x89 => '\u{2030}',
        0x8A => '\u{0160}',
        0x8B => '\u{2039}',
        0x8C => '\u{0152}',
        0x8E => '\u{017D}',
        0x91 => '\u{2018}',
        0x92 => '\u{2019}',
        0x93 => '\u{201C}',
        0x94 => '\u{201D}',
        0x95 => '\u{2022}',
        0x96 => '\u{2013}',
        0x97 => '\u{2014}',
        0x98 => '\u{02DC}',
        0x99 => '\u{2122}',
        0x9A => '\u{0161}',
        0x9B => '\u{203A}',
        0x9C => '\u{0153}',
        0x9E => '\u{017E}',
        0x9F => '\u{0178}',
        _ => b as char,
    }
}

/// Decode text bytes as UTF-8 when valid (tolerating a partial trailing sequence when truncated),
/// falling back to Windows-1252 so legacy ANSI German text previews keep umlauts and sharp-s.
fn decode_text_utf8_or_cp1252(slice: &[u8], truncated: bool) -> std::borrow::Cow<'_, str> {
    match std::str::from_utf8(slice) {
        Ok(s) => std::borrow::Cow::Borrowed(s),
        Err(e) if truncated && e.error_len().is_none() => {
            if let Ok(s) = std::str::from_utf8(&slice[..e.valid_up_to()]) {
                std::borrow::Cow::Borrowed(s)
            } else {
                std::borrow::Cow::Owned(slice.iter().copied().map(decode_cp1252_byte).collect())
            }
        }
        Err(_) => std::borrow::Cow::Owned(slice.iter().copied().map(decode_cp1252_byte).collect()),
    }
}

/// Sanitize raw file bytes for plain-text preview.
/// Returns `None` if the data appears to be binary (contains a NUL byte).
pub fn sanitize_text_preview(bytes: &[u8]) -> Option<Vec<String>> {
    let truncated = bytes.len() > MAX_TEXT_BYTES;
    let slice = if truncated {
        &bytes[..MAX_TEXT_BYTES]
    } else {
        bytes
    };
    if slice.contains(&0) {
        return None;
    }
    let decoded = decode_text_utf8_or_cp1252(slice, truncated);
    let text = decoded.strip_prefix('\u{feff}').unwrap_or(&decoded);
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                lines.push(std::mem::take(&mut current));
                if lines.len() >= MAX_TEXT_LINES {
                    break;
                }
            }
            '\n' => {
                lines.push(std::mem::take(&mut current));
                if lines.len() >= MAX_TEXT_LINES {
                    break;
                }
            }
            '\t' => current.push_str("    "),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => current.push(' '),
            c => current.push(c),
        }
    }
    if lines.len() < MAX_TEXT_LINES && (!current.is_empty() || lines.is_empty()) {
        lines.push(current);
    }
    Some(lines)
}

/// Wrap logical lines to fit within `max_w` pixels (measured with `measure`), up to `max_out` lines.
/// Returns `(wrapped_lines, was_truncated)`.
#[cfg_attr(not(windows), allow(unused_imports))]
pub use reforge_kit::tooltip::wrap_lines_with;

/// What the Preview pane (`Alt+P`) paints for a single selected item.
///
/// The worker still loads shell icons into `LoadedPreview` so callers of `bitmap()` keep them,
/// while the Preview pane itself never enlarges a generic folder or file-type icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewDisplay {
    Loading,
    Image,
    WhiteDocumentSheet,
    NoPreview,
}

/// Summary of loaded preview content used by `single_preview_display`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentKind {
    None,
    Loading,
    Image { is_icon: bool },
    Text,
    BinarySkipped,
}

/// Decide what the Preview pane paints for a single selected item.
pub fn single_preview_display(is_dir: bool, content: ContentKind) -> PreviewDisplay {
    if is_dir {
        return PreviewDisplay::NoPreview;
    }
    match content {
        ContentKind::Loading => PreviewDisplay::Loading,
        ContentKind::Image { is_icon: true } | ContentKind::BinarySkipped | ContentKind::None => {
            PreviewDisplay::NoPreview
        }
        ContentKind::Image { is_icon: false } => PreviewDisplay::Image,
        ContentKind::Text => PreviewDisplay::WhiteDocumentSheet,
    }
}

const MAX_CACHE_ENTRIES: usize = 32;
const MAX_CACHE_BYTES: usize = 16 * 1024 * 1024;

struct PreviewCache<K, V> {
    entries: std::collections::VecDeque<(K, V, usize)>,
    bytes: usize,
}

impl<K: Eq, V: Clone> PreviewCache<K, V> {
    fn new() -> Self {
        Self {
            entries: std::collections::VecDeque::new(),
            bytes: 0,
        }
    }

    fn get(&mut self, key: &K) -> Option<V> {
        let index = self.entries.iter().position(|(k, ..)| k == key)?;
        let entry = self.entries.remove(index)?;
        let value = entry.1.clone();
        self.entries.push_back(entry);
        Some(value)
    }

    fn insert(&mut self, key: K, value: V, bytes: usize) {
        if bytes > MAX_CACHE_BYTES {
            return;
        }
        if let Some(index) = self.entries.iter().position(|(k, ..)| *k == key)
            && let Some((_, _, size)) = self.entries.remove(index)
        {
            self.bytes -= size;
        }
        self.entries.push_back((key, value, bytes));
        self.bytes += bytes;
        while self.entries.len() > MAX_CACHE_ENTRIES || self.bytes > MAX_CACHE_BYTES {
            if let Some((_, _, size)) = self.entries.pop_front() {
                self.bytes -= size;
            }
        }
    }
}

#[cfg(windows)]
pub mod win {
    use super::*;
    use std::{
        fs::File,
        io::Read,
        sync::{
            Arc, Condvar, Mutex,
            atomic::{AtomicU64, Ordering},
        },
        thread,
    };

    use crate::view_modes::render::{blit_thumb, play_badge};
    use reforge_shell::Icon;
    use reforge_ui::{Canvas, TextRenderer, theme};
    use reforge_win::media_meta::{
        ImageSource, MediaKind, MediaWorker, ThumbBitmap, file_ext_lower, format_duration,
        media_kind,
    };

    /// Measured on stock's pane (`pane-preview-file-stock.png`, `preview-txt-stock.png`,
    /// `pics-current-pane-stock.png`, dark, 100 percent): pane fill, one-pixel divider in the
    /// second column, white text sheet offset and colors, and the two centred sentences.
    const PANE_BG: u32 = 0x202020;
    const DIVIDER_LINE: u32 = 0x2b2b2b;
    const MSG_NOTHING_SELECTED: &str = "Wählen Sie eine Datei für die Vorschau aus.";
    const MSG_NO_PREVIEW: &str = "Es ist keine Vorschau verfügbar.";
    /// The sentence sits this far above the centre of the pane's body, then is nudged to the
    /// measured pixel row (see `docs/experiments/audit-round3-2026-12-20.md`).
    const MSG_UP: i32 = 8;
    const MSG_Y_NUDGE: i32 = 6;
    const MSG_X_NUDGE: i32 = 1;
    /// Plain-text preview sheet measured on `preview-txt-stock.png`: `#ffffff` starts at
    /// `left + 7` (`496` vs pane `left = 489`, leaving 5 px of `PANE_BG` right of `DIVIDER_LINE`),
    /// fills to `right`/`bottom`, with `#000000` Courier New 10 pt (8 px pitch, 10 px ink height)
    /// starting at `sheet_left + 1` horizontally and ink top at `body_y + 4`.
    const TEXT_SHEET_INSET: i32 = 7;
    const TEXT_SHEET_BG: u32 = 0xffffff;
    const TEXT_SHEET_FG: u32 = 0x000000;
    const TEXT_PAD_X: i32 = 1;
    const TEXT_PAD_Y: i32 = 2;
    const TEXT_LINE_H: i32 = 15;

    enum PreviewContent {
        None,
        Loading,
        Image(ThumbBitmap),
        Text {
            lines: Vec<String>,
            truncated_bytes: bool,
        },
        BinarySkipped,
    }

    struct LoadedPreview {
        content: PreviewContent,
        type_name: String,
        rows: Vec<(String, String)>,
        duration_badge: Option<String>,
        video: bool,
    }

    impl LoadedPreview {
        fn byte_len(&self) -> usize {
            let content = match &self.content {
                PreviewContent::Image(bitmap) => bitmap.byte_len(),
                PreviewContent::Text { lines, .. } => {
                    lines.capacity() * std::mem::size_of::<String>()
                        + lines.iter().map(String::capacity).sum::<usize>()
                }
                _ => 0,
            };
            std::mem::size_of::<Self>()
                + content
                + self.type_name.capacity()
                + self.rows.capacity() * std::mem::size_of::<(String, String)>()
                + self
                    .rows
                    .iter()
                    .map(|(k, v)| k.capacity() + v.capacity())
                    .sum::<usize>()
                + self.duration_badge.as_ref().map_or(0, String::capacity)
        }
    }

    #[derive(Clone)]
    pub struct SingleMeta {
        pub path: String,
        pub name: String,
        pub is_dir: bool,
        pub size: u64,
        pub modified: u64,
        #[allow(dead_code)]
        pub created: u64,
        pub type_name: String,
        pub icon: Option<Icon>,
    }

    #[derive(Clone)]
    pub enum PreviewTarget {
        Empty {
            folder_name: String,
            total_items: usize,
        },
        Multi {
            count: usize,
            total_file_bytes: u64,
        },
        Single(SingleMeta),
    }

    #[derive(Clone, PartialEq, Eq)]
    enum TargetKey {
        Empty(String, usize),
        Multi(usize, u64),
        Single {
            path: String,
            size: u64,
            modified: u64,
            is_dir: bool,
            image_box: (i32, i32),
        },
    }

    struct WorkerReq {
        epoch: u64,
        path: String,
        extension: String,
        is_dir: bool,
        image_box: (i32, i32),
    }

    fn preview_box(width: i32, height: i32) -> (i32, i32) {
        // Leave space for the heading, card padding and metadata. Round down so that a small
        // splitter drag can reuse the same bitmap without any resampling in paint.
        let w = (width - DIVIDER_W - 28 - 12).clamp(0, 512) / 16 * 16;
        let h = (height - 76 - 126 - 12).clamp(0, 512) / 16 * 16;
        (w, h)
    }

    struct WorkerSlot {
        pending: Option<WorkerReq>,
        closed: bool,
    }

    pub struct PreviewPane {
        body_text: TextRenderer,
        code_text: TextRenderer,
        target: PreviewTarget,
        key: Option<TargetKey>,
        loaded: Option<Arc<LoadedPreview>>,
        loading: bool,
        cache: PreviewCache<TargetKey, Arc<LoadedPreview>>,
        active_gen: u64,
        generation: Arc<AtomicU64>,
        slot: Arc<(Mutex<WorkerSlot>, Condvar)>,
        result: Arc<Mutex<Option<(u64, LoadedPreview)>>>,
    }

    impl PreviewPane {
        pub fn new(notify: Arc<dyn Fn() + Send + Sync>) -> Self {
            let generation = Arc::new(AtomicU64::new(1));
            let slot = Arc::new((
                Mutex::new(WorkerSlot {
                    pending: None,
                    closed: false,
                }),
                Condvar::new(),
            ));
            let result: Arc<Mutex<Option<(u64, LoadedPreview)>>> = Arc::new(Mutex::new(None));

            let w_gen = generation.clone();
            let w_slot = slot.clone();
            let w_res = result.clone();
            let _ = thread::Builder::new()
                .name("reforge-preview".into())
                .spawn(move || {
                    let worker = MediaWorker::start().ok();
                    loop {
                        let req = {
                            let (lock, cvar) = &*w_slot;
                            let mut guard = match lock.lock() {
                                Ok(g) => g,
                                Err(_) => break,
                            };
                            while guard.pending.is_none() && !guard.closed {
                                guard = match cvar.wait(guard) {
                                    Ok(g) => g,
                                    Err(_) => return,
                                };
                            }
                            if guard.closed {
                                break;
                            }
                            guard.pending.take()
                        };
                        let Some(req) = req else { continue };
                        let current = || req.epoch == w_gen.load(Ordering::Relaxed);
                        if !current() {
                            continue;
                        }
                        let loaded = load_preview(worker.as_ref(), &req, current);
                        if let Ok(mut out) = w_res.lock()
                            && current()
                        {
                            *out = Some((req.epoch, loaded));
                            drop(out);
                            notify();
                        }
                    }
                });

            Self {
                body_text: TextRenderer::segoe_ui_12(),
                code_text: TextRenderer::new("Courier New", 13),
                target: PreviewTarget::Empty {
                    folder_name: String::new(),
                    total_items: 0,
                },
                key: None,
                loaded: None,
                loading: false,
                cache: PreviewCache::new(),
                active_gen: 0,
                generation,
                slot,
                result,
            }
        }

        /// Pull any completed background preview result matching the current generation.
        pub fn poll(&mut self) -> bool {
            let ready = self.result.lock().ok().and_then(|mut r| r.take());
            if let Some((epoch, loaded)) = ready
                && epoch == self.active_gen
                && let Some(key) = &self.key
            {
                let bytes = loaded.byte_len();
                let loaded = Arc::new(loaded);
                let key_bytes = match key {
                    TargetKey::Single { path, .. } => path.capacity(),
                    _ => 0,
                };
                self.cache
                    .insert(key.clone(), loaded.clone(), bytes + key_bytes);
                self.loaded = Some(loaded);
                self.loading = false;
                return true;
            }
            false
        }

        /// Synchronize the preview pane with the current selection.
        /// Does nothing if the selection key has not changed. Never performs disk/shell I/O.
        pub fn sync(&mut self, target: PreviewTarget, pane_width: i32, pane_height: i32) {
            let image_box = preview_box(pane_width, pane_height);
            let new_key = match &target {
                PreviewTarget::Empty {
                    folder_name,
                    total_items,
                } => TargetKey::Empty(folder_name.clone(), *total_items),
                PreviewTarget::Multi {
                    count,
                    total_file_bytes,
                } => TargetKey::Multi(*count, *total_file_bytes),
                PreviewTarget::Single(m) => TargetKey::Single {
                    path: m.path.clone(),
                    size: m.size,
                    modified: m.modified,
                    is_dir: m.is_dir,
                    image_box,
                },
            };
            if self.key.as_ref() == Some(&new_key) {
                // Keep icon refreshed if it arrived asynchronously.
                if let (PreviewTarget::Single(cur), PreviewTarget::Single(next)) =
                    (&mut self.target, &target)
                {
                    if cur.icon.is_none() && next.icon.is_some() {
                        cur.icon = next.icon;
                    }
                    if cur.type_name.is_empty() && !next.type_name.is_empty() {
                        cur.type_name = next.type_name.clone();
                    }
                }
                return;
            }

            self.active_gen = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
            self.target = target;
            self.loaded = self.cache.get(&new_key);
            self.key = Some(new_key);
            self.loading = false;
            if let Ok(mut out) = self.result.lock() {
                *out = None;
            }

            let (lock, cvar) = &*self.slot;
            if let Ok(mut guard) = lock.lock() {
                guard.pending = None;
                if self.loaded.is_none()
                    && let PreviewTarget::Single(m) = &self.target
                {
                    let extension = if m.is_dir {
                        String::new()
                    } else {
                        file_ext_lower(if m.path.starts_with("pidl:") {
                            &m.name
                        } else {
                            &m.path
                        })
                    };
                    guard.pending = Some(WorkerReq {
                        epoch: self.active_gen,
                        path: m.path.clone(),
                        extension,
                        is_dir: m.is_dir,
                        image_box,
                    });
                    self.loading = true;
                    cvar.notify_one();
                }
            }
        }

        /// Cancel any in-flight preview work (for example when closing the pane).
        pub fn cancel(&mut self) {
            self.active_gen = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
            self.key = None;
            self.loaded = None;
            self.loading = false;
            if let Ok(mut result) = self.result.lock() {
                *result = None;
            }
            if let Ok(mut guard) = self.slot.0.lock() {
                guard.pending = None;
            }
        }

        pub fn is_loading(&self) -> bool {
            self.loading
        }

        pub(crate) fn bitmap(&self) -> Option<&ThumbBitmap> {
            match &self.loaded.as_ref()?.content {
                PreviewContent::Image(bitmap) => Some(bitmap),
                _ => None,
            }
        }

        pub fn has_image(&self) -> bool {
            self.bitmap().is_some()
        }

        pub(crate) fn media_rows(&self) -> &[(String, String)] {
            self.loaded.as_ref().map_or(&[], |loaded| &loaded.rows)
        }

        pub(crate) fn cache_stats(&self) -> (usize, usize) {
            (self.cache.entries.len(), self.cache.bytes)
        }

        pub fn text_line_count(&self) -> usize {
            match self.loaded.as_ref().map(|loaded| &loaded.content) {
                Some(PreviewContent::Text { lines, .. }) => lines.len(),
                _ => 0,
            }
        }

        pub fn multi_summary(&self) -> Option<(usize, u64)> {
            match &self.target {
                PreviewTarget::Multi {
                    count,
                    total_file_bytes,
                } => Some((*count, *total_file_bytes)),
                _ => None,
            }
        }

        /// Paint the preview pane inside reference rect `[left, right) x [top, bottom)`.
        ///
        /// Stock's Vorschaufenster shows only the preview of the selected file. With nothing
        /// selected, or nothing to preview, it shows one centred sentence; the name, type and
        /// properties of the file belong to the Detailbereich (`details_pane`). Colours and the
        /// two-column divider were measured on a capture of the real pane.
        pub fn paint(
            &mut self,
            canvas: &mut Canvas,
            left: i32,
            top: i32,
            right: i32,
            bottom: i32,
            origin_x: i32,
        ) {
            self.poll();
            let w = (right - left).max(0);
            let h = (bottom - top).max(0);
            if w <= DIVIDER_W + 20 || h <= 20 {
                return;
            }
            // Top border line below command bar.
            canvas.fill_rect(left, top, w, 1, theme::HEADER_LINE);
            let body_y = top + 1;
            let body_h = (h - 1).max(0);
            canvas.fill_rect(left, body_y, w, body_h, PANE_BG);
            canvas.fill_rect(left + 1, body_y, 1, body_h, DIVIDER_LINE);

            let inner_left = left + DIVIDER_W;
            let inner_w = (right - inner_left).max(0);
            let clip_all = (inner_left, body_y, right, bottom);
            let content = if self.loading {
                &PreviewContent::Loading
            } else {
                self.loaded
                    .as_ref()
                    .map_or(&PreviewContent::None, |loaded| &loaded.content)
            };
            match &self.target {
                PreviewTarget::Empty { .. } => {
                    self.draw_centered(canvas, MSG_NOTHING_SELECTED, left, right, body_y, bottom);
                }
                // Stock leaves the pane blank for several selected items.
                PreviewTarget::Multi { .. } => {}
                PreviewTarget::Single(meta) => {
                    let kind = match content {
                        PreviewContent::None => ContentKind::None,
                        PreviewContent::Loading => ContentKind::Loading,
                        PreviewContent::Image(bmp) => ContentKind::Image {
                            is_icon: bmp.source == ImageSource::Icon,
                        },
                        PreviewContent::Text { .. } => ContentKind::Text,
                        PreviewContent::BinarySkipped => ContentKind::BinarySkipped,
                    };
                    match single_preview_display(meta.is_dir, kind) {
                        PreviewDisplay::Image => {
                            if let PreviewContent::Image(bmp) = content {
                                let dx = inner_left + (inner_w - bmp.w) / 2;
                                let dy = body_y + (body_h - bmp.h) / 2;
                                blit_thumb(canvas, bmp, dx, dy, clip_all, false, origin_x);
                                if let Some(loaded) = &self.loaded
                                    && loaded.video
                                    && bmp.source != ImageSource::Icon
                                    && bmp.h >= 24
                                    && bmp.w >= 72
                                {
                                    let badge_y = dy + bmp.h - 18;
                                    play_badge(canvas, dx + 4, badge_y, clip_all);
                                    if let Some(duration) = &loaded.duration_badge {
                                        let width = self.body_text.width(duration) + 10;
                                        let x = dx + bmp.w - width - 4;
                                        canvas.fill_rect(x, badge_y, width, 14, 0x292929);
                                        self.body_text.draw_clipped(
                                            canvas.hdc(),
                                            x + 5,
                                            badge_y,
                                            duration,
                                            theme::TEXT_PRIMARY,
                                            clip_all,
                                        );
                                    }
                                }
                            }
                        }
                        PreviewDisplay::WhiteDocumentSheet => {
                            if let PreviewContent::Text {
                                lines,
                                truncated_bytes,
                            } = content
                            {
                                let sheet_left = left + TEXT_SHEET_INSET;
                                let sheet_w = (right - sheet_left).max(0);
                                let sheet_clip = (sheet_left, body_y, right, bottom);
                                canvas.fill_rect(
                                    sheet_left,
                                    body_y,
                                    sheet_w,
                                    body_h,
                                    TEXT_SHEET_BG,
                                );
                                let max_vis = ((body_h - TEXT_PAD_Y) / TEXT_LINE_H).max(1) as usize;
                                let text_w = (sheet_w - 2 * TEXT_PAD_X).max(24);
                                let (wrapped, cut) = wrap_lines_with(lines, text_w, max_vis, |s| {
                                    self.code_text.width(s)
                                });
                                let mut ty = body_y + TEXT_PAD_Y;
                                for (idx, l) in wrapped.iter().enumerate() {
                                    let is_last_cut =
                                        (cut || *truncated_bytes) && idx + 1 == wrapped.len();
                                    let shown = if is_last_cut {
                                        self.code_text.fit_end_ellipsis(&format!("{l} ..."), text_w)
                                    } else {
                                        l.clone()
                                    };
                                    self.code_text.draw_clipped(
                                        canvas.hdc(),
                                        sheet_left + TEXT_PAD_X,
                                        ty,
                                        &shown,
                                        TEXT_SHEET_FG,
                                        sheet_clip,
                                    );
                                    ty += TEXT_LINE_H;
                                }
                            }
                        }
                        // The preview arrives asynchronously: stock shows the bare pane meanwhile.
                        PreviewDisplay::Loading => {}
                        PreviewDisplay::NoPreview => {
                            self.draw_centered(canvas, MSG_NO_PREVIEW, left, right, body_y, bottom);
                        }
                    }
                }
            }
        }

        /// One sentence centred in the pane, as stock draws its two messages.
        fn draw_centered(
            &self,
            canvas: &mut Canvas,
            message: &str,
            left: i32,
            right: i32,
            top: i32,
            bottom: i32,
        ) {
            let width = self.body_text.width(message);
            let x = left + ((right - left) - width) / 2 + MSG_X_NUDGE;
            let y = top + (bottom - top) / 2 - MSG_UP + MSG_Y_NUDGE;
            self.body_text.draw_clipped(
                canvas.hdc(),
                x,
                y,
                message,
                theme::TEXT_PRIMARY,
                (left, top, right, bottom),
            );
        }
    }

    impl Drop for PreviewPane {
        fn drop(&mut self) {
            self.generation.fetch_add(1, Ordering::SeqCst);
            let (lock, cvar) = &*self.slot;
            if let Ok(mut guard) = lock.lock() {
                guard.closed = true;
                guard.pending = None;
                cvar.notify_all();
            }
        }
    }

    fn load_preview(
        worker: Option<&MediaWorker>,
        req: &WorkerReq,
        current: impl Fn() -> bool,
    ) -> LoadedPreview {
        let mut out = LoadedPreview {
            content: PreviewContent::None,
            type_name: String::new(),
            rows: Vec::new(),
            duration_badge: None,
            video: false,
        };
        let pidl = req.path.starts_with("pidl:");
        if !req.is_dir && !pidl && is_text_ext(&req.extension) {
            out.content = load_text_file(&req.path);
        }
        let Some(item) = worker
            .filter(|_| current())
            .and_then(|worker| worker.item(&req.path))
        else {
            return out;
        };
        let parsed = if pidl && !req.is_dir {
            item.extension()
        } else {
            String::new()
        };
        let ext = if parsed.is_empty() {
            &req.extension
        } else {
            &parsed
        };
        let kind = media_kind(ext);
        out.video = kind == MediaKind::Video;
        let (w, h) = req.image_box;
        if (req.is_dir || kind != MediaKind::Other || pidl)
            && w > 0
            && h > 0
            && let Some(bitmap) = item.image(w.max(h), true, ext, &current)
            && current()
        {
            out.content = PreviewContent::Image(bitmap.fit(w, h));
        }
        if current() {
            let metadata = item.metadata(kind, &current);
            out.duration_badge = metadata.duration.map(format_duration);
            if current() {
                out.type_name = item.type_name().unwrap_or_default();
                out.rows = metadata.display_rows();
            }
        }
        out
    }

    fn load_text_file(path: &str) -> PreviewContent {
        let Ok(file) = File::open(path) else {
            return PreviewContent::None;
        };
        let mut buf = Vec::new();
        let mut limited = file.take((MAX_TEXT_BYTES + 1) as u64);
        if limited.read_to_end(&mut buf).is_err() {
            return PreviewContent::None;
        }
        let truncated_bytes = buf.len() > MAX_TEXT_BYTES;
        if truncated_bytes {
            buf.truncate(MAX_TEXT_BYTES);
        }
        match sanitize_text_preview(&buf) {
            Some(lines) => PreviewContent::Text {
                lines,
                truncated_bytes,
            },
            None => PreviewContent::BinarySkipped,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_clamping_respects_bounds_and_list_room() {
        assert_eq!(clamp_width(100, 1910, 277), MIN_WIDTH);
        assert_eq!(clamp_width(900, 1910, 277), 900);
        // The list keeps 200 px: 1910 - 277 - 200.
        assert_eq!(clamp_width(2500, 1910, 277), 1433);
        assert_eq!(clamp_width(320, 1910, 277), 320);
        // Narrow window: 800 - 277 - 200 = 323 max preview width.
        assert_eq!(clamp_width(500, 800, 277), 323);
    }

    #[test]
    fn text_extension_classification_works() {
        assert!(is_text_ext("rs"));
        assert!(is_text_ext("toml"));
        assert!(is_text_ext("ps1"));
        assert!(!is_text_ext("exe"));
    }

    #[test]
    fn text_sanitizer_skips_binary_and_normalizes_text() {
        assert_eq!(sanitize_text_preview(b"abc\0def"), None);
        let raw = b"\xef\xbb\xbfhello\r\n\tworld\x07\nline3";
        let lines = sanitize_text_preview(raw).unwrap();
        assert_eq!(lines, vec!["hello", "    world ", "line3"]);
    }

    #[test]
    fn text_sanitizer_decodes_utf8_and_cp1252_german_text() {
        let utf8 = "Größe, Äpfel, Übung, 12,50 €".as_bytes();
        assert_eq!(
            sanitize_text_preview(utf8).unwrap(),
            vec!["Größe, Äpfel, Übung, 12,50 €"]
        );
        // Windows-1252: ä=0xe4, ö=0xf6, ü=0xfc, Ä=0xc4, Ö=0xd6, Ü=0xdc, ß=0xdf, €=0x80, „=0x84, “=0x93
        let cp1252 = b"Bericht \xfcber Gr\xf6\xdfen und \xc4pfel\r\n\xd6l, \xdcbung, \xe4\xf6\xfc: 12,50 \x80 \x84ok\x93";
        assert_eq!(
            sanitize_text_preview(cp1252).unwrap(),
            vec![
                "Bericht über Größen und Äpfel",
                "Öl, Übung, äöü: 12,50 € „ok“",
            ]
        );
        // Truncation inside a multi-byte UTF-8 character at MAX_TEXT_BYTES keeps valid UTF-8.
        let mut buf = vec![b'a'; MAX_TEXT_BYTES - 1];
        buf.extend_from_slice("ä".as_bytes());
        let truncated = sanitize_text_preview(&buf).unwrap();
        assert_eq!(truncated.len(), 1);
        assert_eq!(truncated[0].len(), MAX_TEXT_BYTES - 1);
        assert!(truncated[0].bytes().all(|b| b == b'a'));
    }

    #[test]
    fn lru_evicts_by_count_and_bytes_and_promotes_hits() {
        let mut cache = PreviewCache::new();
        for k in 0..MAX_CACHE_ENTRIES {
            cache.insert(k, k, 1);
        }
        assert_eq!(cache.get(&0), Some(0));
        cache.insert(MAX_CACHE_ENTRIES, 99, 1);
        assert_eq!(cache.get(&1), None);
        assert_eq!(cache.get(&0), Some(0));
        assert_eq!(cache.entries.len(), MAX_CACHE_ENTRIES);
        cache.insert(0, 42, MAX_CACHE_BYTES);
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.bytes, MAX_CACHE_BYTES);
        assert_eq!(cache.get(&0), Some(42));
        cache.insert(2, 0, MAX_CACHE_BYTES + 1);
        assert_eq!(cache.get(&2), None);
    }

    #[test]
    fn wrap_lines_breaks_long_lines_and_reports_truncation() {
        let lines = vec![
            "short".to_string(),
            "alpha beta gamma delta epsilon".to_string(),
        ];
        let (wrapped, truncated) = wrap_lines_with(&lines, 70, 3, |s| s.chars().count() as i32 * 7);
        assert_eq!(wrapped[0], "short");
        assert!(wrapped.len() <= 3);
        assert!(truncated || wrapped.iter().all(|l| l.chars().count() <= 10));
    }

    #[test]
    fn preview_display_matches_stock_rules() {
        // Folders never blit a giant folder icon or any fallback content.
        for kind in [
            ContentKind::None,
            ContentKind::Loading,
            ContentKind::Image { is_icon: true },
            ContentKind::Image { is_icon: false },
            ContentKind::Text,
            ContentKind::BinarySkipped,
        ] {
            assert_eq!(
                single_preview_display(true, kind),
                PreviewDisplay::NoPreview
            );
        }
        // Files: icon-only fallback shows NoPreview, real thumbnails render as images,
        // text uses the white document sheet, loading stays blank, binary/none show NoPreview.
        assert_eq!(
            single_preview_display(false, ContentKind::Image { is_icon: true }),
            PreviewDisplay::NoPreview
        );
        assert_eq!(
            single_preview_display(false, ContentKind::Image { is_icon: false }),
            PreviewDisplay::Image
        );
        assert_eq!(
            single_preview_display(false, ContentKind::Text),
            PreviewDisplay::WhiteDocumentSheet
        );
        assert_eq!(
            single_preview_display(false, ContentKind::Loading),
            PreviewDisplay::Loading
        );
        assert_eq!(
            single_preview_display(false, ContentKind::BinarySkipped),
            PreviewDisplay::NoPreview
        );
        assert_eq!(
            single_preview_display(false, ContentKind::None),
            PreviewDisplay::NoPreview
        );
    }

    #[test]
    fn no_em_dash_in_source() {
        assert!(!include_str!("preview.rs").contains('\u{2014}'));
    }
}
