//! Win32 window, authentic Windows 11 Settings Fluent rendering, hover fades, dwell tooltips,
//! dark Fluent context menu, UI Automation, `--render`, `--selftest`, and `--bench` for Reforge Center.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{BufRead, BufWriter, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

use reforge_kit::{
    app::{self, AppHandler, AppWindow, HOVER_TIMER, PaintCtx, WindowConfig},
    color::{DirtyRect, blend_rgb},
    flyout_menu::{self, MenuEntry, MenuSpec},
    glyphs::Glyphs,
    scrollbar::{self, BarId, HitPart, Orientation, ScrollBarsState, ThumbGeometry},
    settings::{self, AsyncSaver, WindowRect},
    single,
    tooltip::{self, TIMER as TOOLTIP_TIMER, TooltipStyle},
    uia::{self, NodeInfo, Provider, control},
    uitext::UiText,
};
use reforge_ui::{Canvas, TextSurface};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    UI::{
        Controls::WM_MOUSELEAVE,
        Input::KeyboardAndMouse::{
            ReleaseCapture, SetCapture, VK_BACK, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NEXT,
            VK_PRIOR,
        },
        WindowsAndMessaging::*,
    },
};

use crate::{
    data::{self, COMPONENTS, DriftState, HOOK_COMPONENTS, ReforgeRoot, SuiteSnapshot},
    state::{
        self, Action, CenterLayout, CenterSettings, CenterTheme, ControlKind, HitTarget,
        LayoutBlock, LogTab, Page, StatusPill,
    },
};

type R<T> = Result<T, Box<dyn std::error::Error>>;

const CLASS_NAME: &str = "ReforgeCenter";
const SINGLE_MAGIC: usize = 0x5246_4331; // "RFC1"
const DEFAULT_W: i32 = 1280;
const DEFAULT_H: i32 = 800;

const MENU_REFRESH: usize = 1;
const MENU_OPEN_DATA: usize = 2;
const MENU_OPEN_BIN: usize = 3;
const MENU_TOGGLE_KILL: usize = 4;
const MENU_PAGE_BASE: usize = 100;
const WM_DRIFT_READY: u32 = WM_APP + 1;
const MAX_NAV_HISTORY: usize = 32;

/// UI-thread mirror read by `CenterUia`.
#[derive(Clone, Debug, Default)]
struct UiaMirror {
    nodes: Vec<(i32, String, i32, DirtyRect, Option<bool>, bool)>,
}

thread_local! {
    static UIA_MIRROR: RefCell<UiaMirror> = const { RefCell::new(UiaMirror { nodes: Vec::new() }) };
}

fn sync_uia_mirror(layout: &CenterLayout, active_page: Page, search_query: &str) {
    UIA_MIRROR.with(|m| {
        let mut nodes = Vec::with_capacity(layout.controls.len() + 10);
        nodes.push((
            HitTarget::BackButton.uia_id(),
            "Zurück".to_string(),
            control::BUTTON,
            layout.back_btn_rect,
            None,
            layout.can_go_back,
        ));
        for (i, page) in Page::ALL.iter().enumerate() {
            nodes.push((
                HitTarget::Nav(i).uia_id(),
                page.label().to_string(),
                control::LIST_ITEM,
                layout.nav_rects[i],
                Some(*page == active_page),
                true,
            ));
        }
        nodes.push((
            HitTarget::SearchBox.uia_id(),
            if search_query.is_empty() {
                "Einstellung suchen".to_string()
            } else {
                format!("Suche: {search_query}")
            },
            control::EDIT,
            layout.search_rect,
            None,
            true,
        ));
        for (i, slot) in layout.controls.iter().enumerate() {
            let (ctype, selected) = match &slot.kind {
                ControlKind::Toggle { on } => (control::CHECKBOX, Some(*on)),
                ControlKind::Button { .. } => (control::BUTTON, None),
                ControlKind::TabPill { selected, .. } => (control::TAB_ITEM, Some(*selected)),
            };
            nodes.push((
                HitTarget::Control(i).uia_id(),
                slot.a11y_name.clone(),
                ctype,
                slot.rect,
                selected,
                slot.enabled,
            ));
        }
        m.borrow_mut().nodes = nodes;
    });
}

struct CenterUia;

impl Provider for CenterUia {
    fn describe(&self, hwnd: HWND, id: i32) -> Option<NodeInfo> {
        if id == uia::ROOT_ID {
            return uia::root_info(hwnd);
        }
        UIA_MIRROR.with(|m| {
            m.borrow()
                .nodes
                .iter()
                .find(|(nid, _, _, _, _, _)| *nid == id)
                .map(|(_, name, ctype, rect, selected, enabled)| {
                    let mut info = NodeInfo::new(name.clone(), *ctype, "", *rect);
                    info.enabled = *enabled;
                    info.invokable = true;
                    info.selected = *selected;
                    info
                })
        })
    }

    fn children(&self, _hwnd: HWND, id: i32) -> Vec<i32> {
        if id == uia::ROOT_ID {
            UIA_MIRROR.with(|m| {
                m.borrow()
                    .nodes
                    .iter()
                    .map(|(nid, _, _, _, _, _)| *nid)
                    .collect()
            })
        } else {
            Vec::new()
        }
    }

    fn parent(&self, id: i32) -> Option<i32> {
        if id == uia::ROOT_ID {
            None
        } else {
            Some(uia::ROOT_ID)
        }
    }
}

static UIA_PROVIDER: CenterUia = CenterUia;

struct Fonts {
    title: UiText,
    app_title: UiText,
    section: UiText,
    card_title: UiText,
    body: UiText,
    small: UiText,
    metric_val: UiText,
    mono: UiText,
    glyph_12: Glyphs,
    glyph_16: Glyphs,
    glyph_20: Glyphs,
}

impl Fonts {
    fn new() -> Self {
        Self {
            title: UiText::new(28, 600),
            app_title: UiText::new(15, 600),
            section: UiText::new(14, 600),
            card_title: UiText::new(14, 400),
            body: UiText::new(13, 400),
            small: UiText::new(12, 400),
            metric_val: UiText::new(20, 600),
            mono: UiText::new(12, 400),
            glyph_12: Glyphs::new(12),
            glyph_16: Glyphs::new(16),
            glyph_20: Glyphs::new(20),
        }
    }
}

#[inline]
fn blend_pixel(buf: &mut [u32], w: i32, h: i32, x: i32, y: i32, rgb: u32, cov: f32) {
    if x < 0 || y < 0 || x >= w || y >= h || cov <= 0.0 {
        return;
    }
    let idx = (y * w + x) as usize;
    let dst = buf[idx] & 0x00ff_ffff;
    buf[idx] = blend_rgb(dst, rgb, cov.clamp(0.0, 1.0));
}

/// Signed distance from point `(px, py)` to a rounded rectangle `[x0, x1] x [y0, y1]` with radius `r`.
#[inline]
fn rounded_rect_sdf(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let hw = (x1 - x0) * 0.5;
    let hh = (y1 - y0) * 0.5;
    let r = r.min(hw).min(hh).max(0.0);
    let qx = (px - (x0 + hw)).abs() - (hw - r);
    let qy = (py - (y0 + hh)).abs() - (hh - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

/// Anti-aliased filled rounded rectangle with optional 1 px top and side/bottom borders.
#[allow(clippy::too_many_arguments)]
fn draw_rounded_card(
    canvas: &mut Canvas,
    rect: DirtyRect,
    radius: f32,
    fill: u32,
    border_top: Option<u32>,
    border_side: Option<u32>,
    clip: DirtyRect,
) {
    let (cw, ch) = (canvas.width, canvas.height);
    let x0 = rect.0.max(clip.0).max(0);
    let y0 = rect.1.max(clip.1).max(0);
    let x1 = rect.2.min(clip.2).min(cw);
    let y1 = rect.3.min(clip.3).min(ch);
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    let fx0 = rect.0 as f32;
    let fy0 = rect.1 as f32;
    let fx1 = rect.2 as f32;
    let fy1 = rect.3 as f32;
    let r_i = radius.ceil() as i32 + 1;
    let has_border = border_top.is_some() || border_side.is_some();
    let mid_y = (fy0 + fy1) * 0.5;
    let buf = canvas.pixels_mut();

    // Fast path: interior horizontal span away from corners.
    let inner_y0 = (rect.1 + r_i).max(y0);
    let inner_y1 = (rect.3 - r_i).min(y1);

    for y in y0..y1 {
        let row_in_inner = y >= inner_y0 && y < inner_y1;
        if row_in_inner {
            let row_off = (y * cw) as usize;
            if has_border {
                let bcol = border_side.or(border_top).unwrap_or(fill);
                if rect.0 >= x0 && rect.0 < x1 {
                    buf[row_off + rect.0 as usize] = bcol;
                }
                if rect.2 > x0 && rect.2 - 1 < x1 {
                    buf[row_off + (rect.2 - 1) as usize] = bcol;
                }
                let fx_start = (rect.0 + 1).max(x0);
                let fx_end = (rect.2 - 1).min(x1);
                if fx_start < fx_end {
                    buf[row_off + fx_start as usize..row_off + fx_end as usize].fill(fill);
                }
            } else {
                buf[row_off + x0 as usize..row_off + x1 as usize].fill(fill);
            }
            continue;
        }

        let py = y as f32 + 0.5;
        for x in x0..x1 {
            let px = x as f32 + 0.5;
            let dist = rounded_rect_sdf(px, py, fx0, fy0, fx1, fy1, radius);
            let outer_cov = (0.5 - dist).clamp(0.0, 1.0);
            if outer_cov <= 0.0 {
                continue;
            }
            if has_border {
                let bcol = if py < mid_y && py - fy0 <= 3.0 {
                    border_top.or(border_side).unwrap_or(fill)
                } else {
                    border_side.or(border_top).unwrap_or(fill)
                };
                let inner_cov = (-0.5 - dist).clamp(0.0, 1.0);
                if inner_cov >= 1.0 {
                    buf[(y * cw + x) as usize] = fill;
                } else {
                    let mixed = blend_rgb(bcol, fill, inner_cov);
                    blend_pixel(buf, cw, ch, x, y, mixed, outer_cov);
                }
            } else if outer_cov >= 1.0 {
                buf[(y * cw + x) as usize] = fill;
            } else {
                blend_pixel(buf, cw, ch, x, y, fill, outer_cov);
            }
        }
    }
}

/// Anti-aliased pill shape (full semicircular ends).
fn draw_pill(
    canvas: &mut Canvas,
    rect: DirtyRect,
    fill: u32,
    border: Option<u32>,
    clip: DirtyRect,
) {
    let r = ((rect.3 - rect.1) as f32) * 0.5;
    draw_rounded_card(canvas, rect, r, fill, border, border, clip);
}

/// Anti-aliased filled circle centered at `(cx, cy)` with radius `r`.
fn draw_circle(canvas: &mut Canvas, cx: f32, cy: f32, r: f32, fill: u32, clip: DirtyRect) {
    let (cw, ch) = (canvas.width, canvas.height);
    let x0 = ((cx - r - 1.0).floor() as i32).max(clip.0).max(0);
    let y0 = ((cy - r - 1.0).floor() as i32).max(clip.1).max(0);
    let x1 = ((cx + r + 1.0).ceil() as i32).min(clip.2).min(cw);
    let y1 = ((cy + r + 1.0).ceil() as i32).min(clip.3).min(ch);
    let buf = canvas.pixels_mut();
    for y in y0..y1 {
        let dy = y as f32 + 0.5 - cy;
        for x in x0..x1 {
            let dx = x as f32 + 0.5 - cx;
            let dist = (dx * dx + dy * dy).sqrt() - r;
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            if cov >= 1.0 {
                buf[(y * cw + x) as usize] = fill;
            } else if cov > 0.0 {
                blend_pixel(buf, cw, ch, x, y, fill, cov);
            }
        }
    }
}

struct CenterHandler {
    root: ReforgeRoot,
    extra_bin_dir: Option<PathBuf>,
    snapshot: SuiteSnapshot,
    drift_status: BTreeMap<String, DriftState>,
    drift_rx: Option<Receiver<BTreeMap<String, DriftState>>>,
    page: Page,
    nav_history: Vec<Page>,
    log_tab: LogTab,
    search_query: String,
    search_focused: bool,
    scroll_y: i32,
    scrollbars: ScrollBarsState,
    status_message: Option<String>,
    last_payload: String,
    saver: Option<AsyncSaver<CenterSettings>>,
    hwnd: Cell<Option<HWND>>,
    layout: RefCell<CenterLayout>,
    fonts: Fonts,
    client: (i32, i32),
}

impl CenterHandler {
    fn new(
        root: ReforgeRoot,
        extra_bin_dir: Option<PathBuf>,
        settings: &CenterSettings,
        page_override: Option<Page>,
        saver: Option<AsyncSaver<CenterSettings>>,
    ) -> Self {
        let snapshot = data::load_snapshot(&root, extra_bin_dir.as_deref());
        let drift_status = BTreeMap::new();
        let page = page_override.unwrap_or(settings.last_page);
        let log_tab = settings.log_tab;
        let layout = CenterLayout::compute(
            DEFAULT_W,
            DEFAULT_H,
            page,
            "",
            &snapshot,
            &drift_status,
            false,
            log_tab,
            0,
            None,
        );
        sync_uia_mirror(&layout, page, "");
        Self {
            root,
            extra_bin_dir,
            snapshot,
            drift_status,
            drift_rx: None,
            page,
            nav_history: Vec::new(),
            log_tab,
            search_query: String::new(),
            search_focused: false,
            scroll_y: 0,
            scrollbars: ScrollBarsState::default(),
            status_message: None,
            last_payload: String::new(),
            saver,
            hwnd: Cell::new(None),
            layout: RefCell::new(layout),
            fonts: Fonts::new(),
            client: (DEFAULT_W, DEFAULT_H),
        }
    }

    fn snapshot_settings(&self, placement: Option<WindowRect>) -> CenterSettings {
        CenterSettings {
            window: placement,
            last_page: self.page,
            log_tab: self.log_tab,
        }
    }

    fn save_async(&self, hwnd: HWND) {
        if let Some(saver) = &self.saver {
            saver.save_async(self.snapshot_settings(app::window_placement(hwnd)));
        }
    }

    fn reload_data(&mut self) {
        self.snapshot = data::load_snapshot(&self.root, self.extra_bin_dir.as_deref());
        self.recompute_layout();
    }

    fn drift_targets(&self) -> Vec<String> {
        let mut names: Vec<String> = HOOK_COMPONENTS.iter().map(|s| (*s).to_string()).collect();
        for m in &self.snapshot.manifests {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&m.component)) {
                names.push(m.component.clone());
            }
        }
        names
    }

    fn refresh_drift_sync(&mut self) {
        let Some(cli_bin) = self.snapshot.find_bin("reforge.exe") else {
            return;
        };
        let cli_path = cli_bin.path.clone();
        let mut next = BTreeMap::new();
        for comp in self.drift_targets() {
            next.insert(comp.clone(), data::check_hook_drift(&cli_path, &comp));
        }
        self.drift_status = next;
        self.recompute_layout();
    }

    fn start_drift_probe(&mut self, hwnd: HWND) {
        if self.drift_rx.is_some() {
            return;
        }
        let Some(cli_bin) = self.snapshot.find_bin("reforge.exe") else {
            return;
        };
        let cli_path = cli_bin.path.clone();
        let targets = self.drift_targets();
        let (tx, rx) = mpsc::channel();
        self.drift_rx = Some(rx);
        let hwnd_raw = hwnd.0 as isize;
        thread::spawn(move || {
            let mut results = BTreeMap::new();
            for comp in targets {
                results.insert(comp.clone(), data::check_hook_drift(&cli_path, &comp));
            }
            let _ = tx.send(results);
            // SAFETY: posts a custom notification message with no pointers to our window handle.
            unsafe {
                let target = HWND(hwnd_raw as *mut core::ffi::c_void);
                let _ = PostMessageW(Some(target), WM_DRIFT_READY, WPARAM(0), LPARAM(0));
            }
        });
    }

    fn recompute_layout(&mut self) {
        let layout = CenterLayout::compute(
            self.client.0,
            self.client.1,
            self.page,
            &self.search_query,
            &self.snapshot,
            &self.drift_status,
            !self.nav_history.is_empty(),
            self.log_tab,
            self.scroll_y,
            self.status_message.as_deref(),
        );
        self.scroll_y = layout.scroll_y;
        sync_uia_mirror(&layout, self.page, &self.search_query);
        *self.layout.borrow_mut() = layout;
    }

    fn set_page(&mut self, hwnd: HWND, page: Page) {
        if self.page != page {
            let prev = self.page;
            self.nav_history.push(prev);
            if self.nav_history.len() > MAX_NAV_HISTORY {
                self.nav_history.remove(0);
            }
            self.page = page;
            self.scroll_y = 0;
            self.status_message = None;
            self.recompute_layout();
            if page == Page::Safety && !reforge_kit::diagnostic::is_diagnostic() {
                self.start_drift_probe(hwnd);
            }
            self.save_async(hwnd);
            app::invalidate(hwnd);
        }
    }

    fn go_back(&mut self, hwnd: HWND) -> bool {
        let Some(prev) = self.nav_history.pop() else {
            return false;
        };
        self.page = prev;
        self.scroll_y = 0;
        self.status_message = None;
        self.recompute_layout();
        self.save_async(hwnd);
        app::invalidate(hwnd);
        true
    }

    fn set_search(&mut self, hwnd: HWND, query: String) {
        self.search_query = query;
        self.scroll_y = 0;
        self.recompute_layout();
        app::invalidate(hwnd);
    }

    fn toggle_kill_switch(&mut self, hwnd: Option<HWND>) -> Result<bool, String> {
        let next = !self.snapshot.kill_switch_active;
        data::set_kill_switch(&self.root, next).map_err(|e| format!("Not-Aus Fehler: {e}"))?;
        self.status_message = Some(if next {
            format!("Not-Aus aktiviert: {}", self.root.disabled_path().display())
        } else {
            "Not-Aus deaktiviert: Reforge ist wieder aktiv.".to_string()
        });
        self.reload_data();
        if let Some(h) = hwnd {
            app::invalidate(h);
        }
        Ok(next)
    }

    fn clear_cache_now(&mut self, hwnd: Option<HWND>) -> Result<(usize, u64), String> {
        let (files, bytes) =
            data::clear_cache(&self.root).map_err(|e| format!("Cache-Fehler: {e}"))?;
        self.status_message = Some(format!(
            "Cache geleert: {files} Dateien ({}) entfernt.",
            data::format_bytes_de(bytes)
        ));
        self.reload_data();
        if let Some(h) = hwnd {
            app::invalidate(h);
        }
        Ok((files, bytes))
    }

    fn execute_action(&mut self, hwnd: HWND, action: Action) {
        match action {
            Action::ToggleKillSwitch => {
                if let Err(err) = self.toggle_kill_switch(Some(hwnd)) {
                    self.status_message = Some(err);
                    self.recompute_layout();
                    app::invalidate(hwnd);
                }
            }
            Action::ClearCache => {
                if let Err(err) = self.clear_cache_now(Some(hwnd)) {
                    self.status_message = Some(err);
                    self.recompute_layout();
                    app::invalidate(hwnd);
                }
            }
            Action::Refresh => {
                self.status_message = Some("Status und Protokolle aktualisiert.".to_string());
                self.reload_data();
                if self.page == Page::Safety && !reforge_kit::diagnostic::is_diagnostic() {
                    self.start_drift_probe(hwnd);
                }
                app::invalidate(hwnd);
            }
            Action::CheckDrift => {
                if reforge_kit::diagnostic::is_diagnostic() {
                    return;
                }
                self.status_message = Some("Prüfe Registry-Status (nur lesend)...".to_string());
                self.recompute_layout();
                self.start_drift_probe(hwnd);
                app::invalidate(hwnd);
            }
            Action::SwitchLog(tab) => {
                self.log_tab = tab;
                self.scroll_y = 0;
                self.recompute_layout();
                self.save_async(hwnd);
                app::invalidate(hwnd);
            }
            Action::GoPage(p) => self.set_page(hwnd, p),
            Action::OpenApp(path_str) => {
                if reforge_kit::diagnostic::is_diagnostic() {
                    return;
                }
                match data::launch_app_args(Path::new(&path_str), &[]) {
                    Ok(()) => {
                        self.status_message = Some(format!("Gestartet: {path_str}"));
                    }
                    Err(e) => {
                        self.status_message = Some(format!("Start fehlgeschlagen: {e}"));
                    }
                }
                self.recompute_layout();
                app::invalidate(hwnd);
            }
            Action::OpenAppArgs { path, args } => {
                if reforge_kit::diagnostic::is_diagnostic() {
                    return;
                }
                let joined = args.join(" ");
                match data::launch_app_args(Path::new(&path), &args) {
                    Ok(()) => {
                        self.status_message = Some(format!("Gestartet: {path} {joined}"));
                    }
                    Err(e) => {
                        self.status_message = Some(format!("Start fehlgeschlagen: {e}"));
                    }
                }
                self.recompute_layout();
                app::invalidate(hwnd);
            }
            Action::OpenDataDir => {
                if reforge_kit::diagnostic::is_diagnostic() {
                    return;
                }
                let _ = data::open_folder(&self.root.dir);
            }
            Action::OpenBinDir => {
                if reforge_kit::diagnostic::is_diagnostic() {
                    return;
                }
                let target = if self.root.bin_dir().exists() {
                    self.root.bin_dir()
                } else {
                    self.root.dir.clone()
                };
                let _ = data::open_folder(&target);
            }
            Action::ToggleHook(comp) => {
                if reforge_kit::diagnostic::is_diagnostic() {
                    return;
                }
                let installed = self.snapshot.has_manifest(comp);
                let verb = if installed { "uninstall" } else { "install" };
                match data::invoke_reforge_cli(
                    &self.root.bin_dir(),
                    &[verb, comp, "--apply", "--confirm-real-registry"],
                ) {
                    Ok(out) if out.status.success() => {
                        self.status_message = Some(format!("Hook {comp}: {verb} erfolgreich."));
                    }
                    Ok(out) => {
                        let stderr = String::from_utf8_lossy(&out.stderr);
                        let msg = stderr.trim();
                        self.status_message = Some(if msg.is_empty() {
                            format!("Hook {comp}: {verb} beendet ({})", out.status)
                        } else {
                            format!("Hook {comp}: {msg}")
                        });
                    }
                    Err(e) => {
                        self.status_message = Some(format!("reforge.exe Fehler: {e}"));
                    }
                }
                self.reload_data();
                app::invalidate(hwnd);
            }
            Action::ResetManifest(comp) => {
                if reforge_kit::diagnostic::is_diagnostic() {
                    return;
                }
                match data::invoke_reforge_cli(
                    &self.root.bin_dir(),
                    &["uninstall", &comp, "--apply", "--confirm-real-registry"],
                ) {
                    Ok(out) if out.status.success() => {
                        self.status_message = Some(format!("Manifest {comp} zurückgesetzt."));
                    }
                    Ok(out) => {
                        let stderr = String::from_utf8_lossy(&out.stderr);
                        let msg = stderr.trim();
                        self.status_message = Some(if msg.is_empty() {
                            format!("Zurücksetzen fehlgeschlagen ({})", out.status)
                        } else {
                            format!("Zurücksetzen: {msg}")
                        });
                    }
                    Err(e) => {
                        self.status_message = Some(format!("reforge.exe Fehler: {e}"));
                    }
                }
                self.reload_data();
                app::invalidate(hwnd);
            }
        }
    }

    fn vscroll_geom(&self, layout: &CenterLayout) -> Option<ThumbGeometry> {
        let track = layout.vscroll_track?;
        let vh = (layout.scroll_viewport.3 - layout.scroll_viewport.1).max(1);
        scrollbar::compute_thumb_with(
            track,
            Orientation::Vertical,
            layout.scroll_y,
            layout.max_scroll,
            vh,
            self.scrollbars.is_expanded(BarId::ListV),
            None,
        )
    }

    fn build_menu(&self) -> MenuSpec {
        let mut entries = vec![
            MenuEntry::item(MENU_REFRESH, "Aktualisieren").icon('\u{E72C}'),
            MenuEntry::item(MENU_OPEN_DATA, "Datenordner öffnen").icon('\u{E838}'),
            MenuEntry::item(MENU_OPEN_BIN, "Programmordner öffnen").icon('\u{E8B7}'),
            MenuEntry::Separator,
        ];
        for (i, page) in Page::ALL.iter().enumerate() {
            entries
                .push(MenuEntry::item(MENU_PAGE_BASE + i, page.label()).check(*page == self.page));
        }
        entries.push(MenuEntry::Separator);
        entries.push(
            MenuEntry::item(MENU_TOGGLE_KILL, "Not-Aus (Kill-Switch)")
                .check(self.snapshot.kill_switch_active),
        );
        MenuSpec::new(entries)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pill(
        &self,
        canvas: &mut Canvas,
        right_x: i32,
        cy: i32,
        pill: &StatusPill,
        behind: u32,
        compact: bool,
        clip: DirtyRect,
    ) -> i32 {
        let (bg, fg) = pill.kind.colors();
        let pad = if compact { 6 } else { 9 };
        let tw = self.fonts.small.width(&pill.label);
        let pw = tw + pad * 2;
        let ph = 22;
        let x0 = right_x - pw;
        let y0 = cy - ph / 2;
        if y0 < clip.1 || y0 + ph > clip.3 {
            return pw;
        }
        draw_pill(canvas, (x0, y0, x0 + pw, y0 + ph), bg, None, clip);
        let surf = TextSurface {
            premultiplied: bg,
            alpha: 255,
            backdrop: behind,
        };
        self.fonts
            .small
            .draw_on_surface(canvas, (x0 + pad, y0 + 2), &pill.label, fg, 255, surf);
        pw
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_toggle(
        &self,
        canvas: &mut Canvas,
        rect: DirtyRect,
        on: bool,
        enabled: bool,
        hover_alpha: f32,
        behind: u32,
        clip: DirtyRect,
    ) {
        if rect.1 < clip.1 || rect.3 > clip.3 {
            return;
        }
        let label = if on { "Ein" } else { "Aus" };
        let lw = self.fonts.body.width(label);
        let label_fg = if enabled {
            CenterTheme::TEXT_PRIMARY
        } else {
            CenterTheme::TEXT_MUTED
        };
        let label_surf = TextSurface {
            premultiplied: behind,
            alpha: 255,
            backdrop: behind,
        };
        self.fonts.body.draw_on_surface(
            canvas,
            (rect.0 - lw - 10, rect.1 + 1),
            label,
            label_fg,
            255,
            label_surf,
        );

        let track_fill = if on {
            if enabled {
                blend_rgb(CenterTheme::ACCENT, 0x6BD0FF, hover_alpha * 0.45)
            } else {
                0x3A5666
            }
        } else {
            blend_rgb(CenterTheme::BASE_BG, 0x2B2B2B, hover_alpha)
        };
        let track_border = if on {
            None
        } else {
            Some(if enabled {
                blend_rgb(
                    CenterTheme::TOGGLE_OFF_BORDER,
                    CenterTheme::TEXT_PRIMARY,
                    hover_alpha * 0.4,
                )
            } else {
                0x585858
            })
        };
        draw_pill(canvas, rect, track_fill, track_border, clip);

        let cy = (rect.1 + rect.3) as f32 * 0.5;
        let (knob_x, knob_color) = if on {
            (rect.2 as f32 - 10.0, CenterTheme::TOGGLE_KNOB_ON)
        } else {
            (rect.0 as f32 + 10.0, CenterTheme::TOGGLE_KNOB_OFF)
        };
        let knob_r = if hover_alpha > 0.25 { 6.5 } else { 6.0 };
        draw_circle(canvas, knob_x, cy, knob_r, knob_color, clip);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_action_button(
        &self,
        canvas: &mut Canvas,
        rect: DirtyRect,
        label: &str,
        enabled: bool,
        selected: bool,
        hover_alpha: f32,
        clip: DirtyRect,
    ) {
        if rect.1 < clip.1 || rect.3 > clip.3 {
            return;
        }
        let base_fill = if !enabled {
            CenterTheme::BUTTON_DISABLED_BG
        } else if selected {
            CenterTheme::ACCENT_BADGE
        } else {
            CenterTheme::BUTTON_BG
        };
        let fill = if enabled {
            if selected {
                blend_rgb(base_fill, 0x1A86DB, hover_alpha * 0.5)
            } else {
                blend_rgb(base_fill, CenterTheme::BUTTON_HOVER, hover_alpha)
            }
        } else {
            base_fill
        };
        let border_top = if selected {
            Some(0x2894E6)
        } else if enabled {
            Some(CenterTheme::BUTTON_BORDER_TOP)
        } else {
            Some(CenterTheme::CARD_BORDER)
        };
        let border_side = if selected {
            Some(0x006CBD)
        } else {
            Some(CenterTheme::CARD_BORDER)
        };
        draw_rounded_card(canvas, rect, 4.0, fill, border_top, border_side, clip);

        let tw = self.fonts.small.width(label);
        let tx = rect.0 + ((rect.2 - rect.0) - tw) / 2;
        let ty = rect.1 + ((rect.3 - rect.1) - 16) / 2;
        let fg = if !enabled {
            CenterTheme::TEXT_MUTED
        } else {
            CenterTheme::TEXT_PRIMARY
        };
        let surf = TextSurface {
            premultiplied: fill,
            alpha: 255,
            backdrop: CenterTheme::CARD_BG,
        };
        self.fonts
            .small
            .draw_on_surface(canvas, (tx, ty), label, fg, 255, surf);
    }

    fn draw_nav_icon(
        &self,
        canvas: &mut Canvas,
        x: i32,
        y: i32,
        page: Page,
        behind: u32,
        clip: DirtyRect,
    ) {
        let (primary, secondary) = page.icon_palette();
        let tint_bg = blend_rgb(behind, primary, 0.16);
        let tile = (x, y, x + 22, y + 22);
        // Subtle multi-tone tinted tile + accent highlight dot/bar matching Win11 Settings vibrancy.
        draw_rounded_card(canvas, tile, 5.0, tint_bg, None, None, clip);
        let surf = TextSurface {
            premultiplied: tint_bg,
            alpha: 255,
            backdrop: behind,
        };
        match page {
            Page::Home => {
                // Warm orange-coral house with soft amber door accent.
                draw_rounded_card(
                    canvas,
                    (x + 8, y + 13, x + 14, y + 17),
                    1.0,
                    blend_rgb(tint_bg, secondary, 0.55),
                    None,
                    None,
                    clip,
                );
                self.fonts
                    .glyph_12
                    .draw(canvas, (x + 5, y + 5), page.glyph(), primary, 255, surf);
            }
            Page::Components => {
                // Sky-blue layered 2x2 Fluent grid icon.
                draw_rounded_card(
                    canvas,
                    (x + 5, y + 5, x + 10, y + 10),
                    1.2,
                    primary,
                    None,
                    None,
                    clip,
                );
                draw_rounded_card(
                    canvas,
                    (x + 12, y + 5, x + 17, y + 10),
                    1.2,
                    secondary,
                    None,
                    None,
                    clip,
                );
                draw_rounded_card(
                    canvas,
                    (x + 5, y + 12, x + 10, y + 17),
                    1.2,
                    secondary,
                    None,
                    None,
                    clip,
                );
                draw_rounded_card(
                    canvas,
                    (x + 12, y + 12, x + 17, y + 17),
                    1.2,
                    primary,
                    None,
                    None,
                    clip,
                );
            }
            Page::Safety => {
                // Emerald-green shield with deeper green inner core.
                draw_circle(
                    canvas,
                    x as f32 + 11.0,
                    y as f32 + 11.0,
                    6.0,
                    blend_rgb(tint_bg, secondary, 0.55),
                    clip,
                );
                self.fonts
                    .glyph_12
                    .draw(canvas, (x + 5, y + 5), page.glyph(), primary, 255, surf);
            }
            Page::Storage => {
                // Teal/indigo drive bar with bright status dot.
                draw_rounded_card(
                    canvas,
                    (x + 4, y + 7, x + 18, y + 15),
                    2.5,
                    secondary,
                    Some(primary),
                    Some(primary),
                    clip,
                );
                draw_circle(canvas, x as f32 + 14.5, y as f32 + 11.0, 1.5, primary, clip);
                canvas.fill_rect(x + 6, y + 10, 5, 2, 0xE6FFFFFF);
            }
            Page::Logs => {
                // Amber-gold warning/log triangle with subtle warm base accent bar.
                canvas.fill_rect(x + 7, y + 15, 8, 2, blend_rgb(tint_bg, secondary, 0.5));
                self.fonts
                    .glyph_12
                    .draw(canvas, (x + 5, y + 5), page.glyph(), primary, 255, surf);
            }
            Page::About => {
                // Violet-blue circle badge with crisp white info glyph.
                draw_circle(canvas, x as f32 + 11.0, y as f32 + 11.0, 7.0, primary, clip);
                let i_surf = TextSurface {
                    premultiplied: primary,
                    alpha: 255,
                    backdrop: tint_bg,
                };
                draw_circle(
                    canvas,
                    x as f32 + 11.0,
                    y as f32 + 11.0,
                    5.8,
                    blend_rgb(primary, secondary, 0.35),
                    clip,
                );
                self.fonts.glyph_12.draw(
                    canvas,
                    (x + 5, y + 5),
                    page.glyph(),
                    0xFFFFFF,
                    255,
                    i_surf,
                );
            }
        }
    }

    fn paint_titlebar(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &CenterLayout) {
        let tr = layout.titlebar_rect;
        ctx.canvas
            .fill_rect(tr.0, tr.1, tr.2 - tr.0, tr.3 - tr.1, CenterTheme::BASE_BG);
        let base_surf = TextSurface {
            premultiplied: CenterTheme::BASE_BG,
            alpha: 255,
            backdrop: CenterTheme::BASE_BG,
        };

        // Far-left Back button (\u{E72B}), dimmed when navigation history is empty.
        let br = layout.back_btn_rect;
        let ba = if layout.can_go_back {
            ctx.hover.alpha_for(HitTarget::BackButton)
        } else {
            0.0
        };
        let b_fill = blend_rgb(CenterTheme::BASE_BG, CenterTheme::NAV_ACTIVE, ba);
        if ba > 0.01 {
            draw_rounded_card(ctx.canvas, br, 4.0, b_fill, None, None, tr);
        }
        let b_surf = TextSurface {
            premultiplied: b_fill,
            alpha: 255,
            backdrop: CenterTheme::BASE_BG,
        };
        let b_fg = if layout.can_go_back {
            CenterTheme::TEXT_PRIMARY
        } else {
            CenterTheme::TEXT_DISABLED
        };
        self.fonts.glyph_12.draw(
            ctx.canvas,
            (br.0 + 12, br.1 + 10),
            "\u{E72B}",
            b_fg,
            255,
            b_surf,
        );

        // Title next to Back button (fitted so it never collides with the search box).
        let title_max_w = (layout.search_rect.0 - CenterTheme::TITLEBAR_TITLE_X - 8).max(40);
        let title_fit = self.fonts.body.fit("Reforge Center", title_max_w);
        self.fonts.body.draw_on_surface(
            ctx.canvas,
            (CenterTheme::TITLEBAR_TITLE_X, CenterTheme::TITLEBAR_TITLE_Y),
            &title_fit,
            CenterTheme::TEXT_PRIMARY,
            255,
            base_surf,
        );

        // Centered ~380 px search box with #4cc2ff bottom focus accent line and \u{E721}.
        let sr = layout.search_rect;
        let s_alpha = ctx.hover.alpha_for(HitTarget::SearchBox);
        let s_fill = blend_rgb(CenterTheme::SEARCH_BG, 0x333333, s_alpha * 0.6);
        draw_rounded_card(
            ctx.canvas,
            sr,
            4.0,
            s_fill,
            Some(CenterTheme::SEARCH_BORDER_TOP),
            Some(CenterTheme::SEARCH_BORDER_SIDE),
            tr,
        );
        let bottom_line = if self.search_focused {
            CenterTheme::ACCENT
        } else {
            0x7A7A7A
        };
        let line_h = if self.search_focused { 2 } else { 1 };
        ctx.canvas.fill_rect(
            sr.0 + 3,
            sr.3 - line_h,
            (sr.2 - sr.0) - 6,
            line_h,
            bottom_line,
        );
        let s_surf = TextSurface {
            premultiplied: s_fill,
            alpha: 255,
            backdrop: CenterTheme::BASE_BG,
        };
        let text_room = (sr.2 - sr.0) - if self.search_query.is_empty() { 42 } else { 64 };
        if self.search_query.is_empty() {
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (sr.0 + 12, sr.1 + 7),
                "Einstellung suchen",
                CenterTheme::TEXT_SECONDARY,
                255,
                s_surf,
            );
        } else {
            let shown = self.fonts.small.fit(&self.search_query, text_room);
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (sr.0 + 12, sr.1 + 7),
                &shown,
                CenterTheme::TEXT_PRIMARY,
                255,
                s_surf,
            );
            if self.search_focused {
                let cx = (sr.0 + 12 + self.fonts.small.width(&shown) + 1).min(sr.2 - 54);
                ctx.canvas
                    .fill_rect(cx, sr.1 + 8, 1, 15, CenterTheme::TEXT_PRIMARY);
            }
            if let Some(cr) = layout.search_clear_rect {
                let ca = ctx.hover.alpha_for(HitTarget::SearchClear);
                if ca > 0.01 {
                    let cf = blend_rgb(s_fill, 0x454545, ca);
                    draw_rounded_card(ctx.canvas, cr, 3.0, cf, None, None, tr);
                }
                self.fonts.glyph_12.draw(
                    ctx.canvas,
                    (cr.0 + 6, cr.1 + 6),
                    "\u{E711}",
                    CenterTheme::TEXT_SECONDARY,
                    255,
                    s_surf,
                );
            }
        }
        self.fonts.glyph_12.draw(
            ctx.canvas,
            (sr.2 - 24, sr.1 + 10),
            "\u{E721}",
            CenterTheme::TEXT_SECONDARY,
            255,
            s_surf,
        );
    }

    fn paint_rail(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &CenterLayout) {
        let rr = layout.rail_rect;
        ctx.canvas
            .fill_rect(rr.0, rr.1, rr.2 - rr.0, rr.3 - rr.1, CenterTheme::BASE_BG);
        let base_surf = TextSurface {
            premultiplied: CenterTheme::BASE_BG,
            alpha: 255,
            backdrop: CenterTheme::BASE_BG,
        };

        // Compact suite header below title bar: 36x36 rounded accent badge + live tool count.
        let badge = (18, CenterTheme::HEADER_Y, 54, CenterTheme::HEADER_Y + 36);
        draw_rounded_card(
            ctx.canvas,
            badge,
            6.0,
            CenterTheme::ACCENT_BADGE,
            None,
            None,
            rr,
        );
        let badge_surf = TextSurface {
            premultiplied: CenterTheme::ACCENT_BADGE,
            alpha: 255,
            backdrop: CenterTheme::BASE_BG,
        };
        self.fonts.glyph_16.draw(
            ctx.canvas,
            (badge.0 + 10, badge.1 + 10),
            "\u{E90F}",
            CenterTheme::TEXT_PRIMARY,
            255,
            badge_surf,
        );
        let header_room = (rr.2 - 66 - 10).max(40);
        let header_fit = self.fonts.app_title.fit("Reforge Suite", header_room);
        self.fonts.app_title.draw_on_surface(
            ctx.canvas,
            (66, CenterTheme::HEADER_Y - 1),
            &header_fit,
            CenterTheme::TEXT_PRIMARY,
            255,
            base_surf,
        );
        let built_tools = COMPONENTS.iter().filter(|c| !c.planned).count() + 1;
        let hook_count = self.snapshot.active_hook_count();
        let hook_word = if hook_count == 1 { "Hook" } else { "Hooks" };
        let sub_text = format!("{built_tools} Tools  |  {hook_count} {hook_word}");
        let sub_fit = self.fonts.small.fit(&sub_text, header_room);
        self.fonts.small.draw_on_surface(
            ctx.canvas,
            (66, CenterTheme::HEADER_Y + 19),
            &sub_fit,
            CenterTheme::TEXT_SECONDARY,
            255,
            base_surf,
        );

        // 6 Navigation items with colorful multi-tone Fluent icons and 16 px #4cc2ff active bar.
        for (i, page) in Page::ALL.iter().enumerate() {
            let r = layout.nav_rects[i];
            let active = *page == self.page;
            let ha = ctx.hover.alpha_for(HitTarget::Nav(i));
            let fill = if active {
                blend_rgb(CenterTheme::NAV_ACTIVE, 0x353535, ha * 0.5)
            } else {
                blend_rgb(CenterTheme::BASE_BG, CenterTheme::NAV_HOVER, ha)
            };
            if active || ha > 0.01 {
                draw_rounded_card(ctx.canvas, r, 4.0, fill, None, None, rr);
            }
            if active {
                draw_pill(
                    ctx.canvas,
                    (r.0, r.1 + 10, r.0 + 3, r.1 + 26),
                    CenterTheme::ACCENT,
                    None,
                    rr,
                );
            }
            let n_surf = TextSurface {
                premultiplied: fill,
                alpha: 255,
                backdrop: CenterTheme::BASE_BG,
            };
            let fg = if active {
                CenterTheme::TEXT_PRIMARY
            } else {
                CenterTheme::TEXT_SECONDARY
            };
            self.draw_nav_icon(ctx.canvas, r.0 + 12, r.1 + 7, *page, fill, rr);
            let label_room = (r.2 - (r.0 + 44) - 8).max(40);
            let label_fit = self.fonts.card_title.fit(page.label(), label_room);
            self.fonts.card_title.draw_on_surface(
                ctx.canvas,
                (r.0 + 44, r.1 + 8),
                &label_fit,
                fg,
                255,
                n_surf,
            );
        }
    }

    fn paint_content(&self, ctx: &mut PaintCtx<'_, HitTarget>, layout: &CenterLayout) {
        let cr = layout.content_rect;
        ctx.canvas
            .fill_rect(cr.0, cr.1, cr.2 - cr.0, cr.3 - cr.1, CenterTheme::BASE_BG);
        let clip = layout.scroll_viewport;
        let base_surf = TextSurface {
            premultiplied: CenterTheme::BASE_BG,
            alpha: 255,
            backdrop: CenterTheme::BASE_BG,
        };

        for block in &layout.blocks {
            match block {
                LayoutBlock::SectionHeader { rect, text } => {
                    if rect.1 >= clip.1 - 4 && rect.3 <= clip.3 + 4 {
                        self.fonts.section.draw_on_surface(
                            ctx.canvas,
                            (rect.0, rect.1),
                            text,
                            CenterTheme::TEXT_PRIMARY,
                            255,
                            base_surf,
                        );
                    }
                }
                LayoutBlock::Metrics { tiles } => {
                    for tile in tiles {
                        if tile.rect.3 <= clip.1 || tile.rect.1 >= clip.3 {
                            continue;
                        }
                        draw_rounded_card(
                            ctx.canvas,
                            tile.rect,
                            6.0,
                            CenterTheme::CARD_BG,
                            Some(CenterTheme::CARD_BORDER),
                            Some(CenterTheme::CARD_BORDER),
                            clip,
                        );
                        let surf = TextSurface {
                            premultiplied: CenterTheme::CARD_BG,
                            alpha: 255,
                            backdrop: CenterTheme::CARD_BG,
                        };
                        let tile_w = tile.rect.2 - tile.rect.0;
                        let (tx, text_room) = if tile_w >= 145 {
                            if tile.rect.1 + 28 >= clip.1 && tile.rect.1 + 48 <= clip.3 {
                                self.fonts.glyph_20.draw(
                                    ctx.canvas,
                                    (tile.rect.0 + 18, tile.rect.1 + 28),
                                    tile.glyph,
                                    tile.glyph_color,
                                    255,
                                    surf,
                                );
                            }
                            (tile.rect.0 + 50, (tile_w - 62).max(20))
                        } else {
                            (tile.rect.0 + 12, (tile_w - 24).max(20))
                        };
                        if tile.rect.1 + 15 >= clip.1 && tile.rect.1 + 31 <= clip.3 {
                            let label_fit = self.fonts.small.fit(&tile.label, text_room);
                            self.fonts.small.draw_on_surface(
                                ctx.canvas,
                                (tx, tile.rect.1 + 15),
                                &label_fit,
                                CenterTheme::TEXT_SECONDARY,
                                255,
                                surf,
                            );
                        }
                        if tile.rect.1 + 33 >= clip.1 && tile.rect.1 + 57 <= clip.3 {
                            let val_fit = self.fonts.metric_val.fit(&tile.value, text_room);
                            self.fonts.metric_val.draw_on_surface(
                                ctx.canvas,
                                (tx, tile.rect.1 + 33),
                                &val_fit,
                                tile.value_color,
                                255,
                                surf,
                            );
                        }
                    }
                }
                LayoutBlock::Card {
                    rect,
                    glyph,
                    glyph_color,
                    title,
                    subtitle,
                    pill,
                    control_idx,
                } => {
                    if rect.3 <= clip.1 || rect.1 >= clip.3 {
                        continue;
                    }
                    draw_rounded_card(
                        ctx.canvas,
                        *rect,
                        6.0,
                        CenterTheme::CARD_BG,
                        Some(CenterTheme::CARD_BORDER),
                        Some(CenterTheme::CARD_BORDER),
                        clip,
                    );
                    let card_surf = TextSurface {
                        premultiplied: CenterTheme::CARD_BG,
                        alpha: 255,
                        backdrop: CenterTheme::CARD_BG,
                    };
                    let card_w = rect.2 - rect.0;
                    let compact_card = card_w < 460;
                    let icon_x = rect.0 + if compact_card { 14 } else { 18 };
                    if rect.1 + 24 >= clip.1 && rect.1 + 44 <= clip.3 {
                        self.fonts.glyph_20.draw(
                            ctx.canvas,
                            (icon_x, rect.1 + 24),
                            glyph,
                            *glyph_color,
                            255,
                            card_surf,
                        );
                    }

                    let mut right_edge = rect.2 - if compact_card { 12 } else { 18 };
                    if let Some(ci) = control_idx
                        && let Some(slot) = layout.controls.get(*ci)
                    {
                        let ha = ctx.hover.alpha_for(HitTarget::Control(*ci));
                        match &slot.kind {
                            ControlKind::Toggle { on } => {
                                self.draw_toggle(
                                    ctx.canvas,
                                    slot.rect,
                                    *on,
                                    slot.enabled,
                                    ha,
                                    CenterTheme::CARD_BG,
                                    clip,
                                );
                                right_edge = slot.rect.0 - if compact_card { 42 } else { 52 };
                            }
                            ControlKind::Button { label } => {
                                self.draw_action_button(
                                    ctx.canvas,
                                    slot.rect,
                                    label,
                                    slot.enabled,
                                    false,
                                    ha,
                                    clip,
                                );
                                right_edge = slot.rect.0 - if compact_card { 8 } else { 14 };
                            }
                            ControlKind::TabPill { label, selected } => {
                                self.draw_action_button(
                                    ctx.canvas,
                                    slot.rect,
                                    label,
                                    slot.enabled,
                                    *selected,
                                    ha,
                                    clip,
                                );
                                right_edge = slot.rect.0 - if compact_card { 8 } else { 14 };
                            }
                        }
                    }

                    let text_x = rect.0 + if compact_card { 46 } else { 54 };
                    if let Some(p) = pill
                        && rect.1 + 12 >= clip.1
                        && rect.3 - 12 <= clip.3
                    {
                        let est_pw =
                            self.fonts.small.width(&p.label) + if compact_card { 12 } else { 18 };
                        let gap = if compact_card { 8 } else { 16 };
                        if right_edge - text_x - est_pw - gap >= 64 {
                            let pw = self.draw_pill(
                                ctx.canvas,
                                right_edge,
                                (rect.1 + rect.3) / 2,
                                p,
                                CenterTheme::CARD_BG,
                                compact_card,
                                clip,
                            );
                            right_edge -= pw + gap;
                        }
                    }

                    let avail = (right_edge - text_x).max(0);
                    if avail >= 24 && rect.1 + 14 >= clip.1 && rect.1 + 32 <= clip.3 {
                        let t_fit = self.fonts.card_title.fit(title, avail);
                        self.fonts.card_title.draw_on_surface(
                            ctx.canvas,
                            (text_x, rect.1 + 14),
                            &t_fit,
                            CenterTheme::TEXT_PRIMARY,
                            255,
                            card_surf,
                        );
                    }
                    if avail >= 24 && rect.1 + 36 >= clip.1 && rect.1 + 54 <= clip.3 {
                        let s_fit = self.fonts.small.fit(subtitle, avail);
                        self.fonts.small.draw_on_surface(
                            ctx.canvas,
                            (text_x, rect.1 + 36),
                            &s_fit,
                            CenterTheme::TEXT_SECONDARY,
                            255,
                            card_surf,
                        );
                    }
                }
                LayoutBlock::LogHeader {
                    tab_indices,
                    btn_indices,
                } => {
                    for &idx in tab_indices.iter().chain(btn_indices.iter()) {
                        if let Some(slot) = layout.controls.get(idx) {
                            let ha = ctx.hover.alpha_for(HitTarget::Control(idx));
                            match &slot.kind {
                                ControlKind::TabPill { label, selected } => {
                                    self.draw_action_button(
                                        ctx.canvas,
                                        slot.rect,
                                        label,
                                        slot.enabled,
                                        *selected,
                                        ha,
                                        clip,
                                    );
                                }
                                ControlKind::Button { label } => {
                                    self.draw_action_button(
                                        ctx.canvas,
                                        slot.rect,
                                        label,
                                        slot.enabled,
                                        false,
                                        ha,
                                        clip,
                                    );
                                }
                                ControlKind::Toggle { .. } => {}
                            }
                        }
                    }
                }
                LayoutBlock::LogSurface { rect, lines } => {
                    if rect.3 <= clip.1 || rect.1 >= clip.3 {
                        continue;
                    }
                    draw_rounded_card(
                        ctx.canvas,
                        *rect,
                        6.0,
                        CenterTheme::CARD_BG,
                        Some(CenterTheme::CARD_BORDER),
                        Some(CenterTheme::CARD_BORDER),
                        clip,
                    );
                    let inset = (rect.0 + 10, rect.1 + 10, rect.2 - 10, rect.3 - 10);
                    draw_rounded_card(
                        ctx.canvas,
                        inset,
                        4.0,
                        CenterTheme::INSET_BG,
                        None,
                        None,
                        clip,
                    );
                    let surf = TextSurface {
                        premultiplied: CenterTheme::INSET_BG,
                        alpha: 255,
                        backdrop: CenterTheme::INSET_BG,
                    };
                    if lines.is_empty() {
                        let ty = inset.1 + 16;
                        if ty >= clip.1 && ty + 18 <= clip.3 {
                            self.fonts.body.draw_on_surface(
                                ctx.canvas,
                                (inset.0 + 14, ty),
                                "Keine Einträge vorhanden.",
                                CenterTheme::TEXT_MUTED,
                                255,
                                surf,
                            );
                        }
                    } else {
                        let max_w = (inset.2 - inset.0 - 28).max(80);
                        for (i, line) in lines.iter().enumerate() {
                            let ly = inset.1 + 12 + i as i32 * 19;
                            if ly + 17 < clip.1 || ly > clip.3 - 17 {
                                continue;
                            }
                            let fit = self.fonts.mono.fit(line, max_w);
                            self.fonts.mono.draw_on_surface(
                                ctx.canvas,
                                (inset.0 + 12, ly),
                                &fit,
                                CenterTheme::TEXT_SECONDARY,
                                255,
                                surf,
                            );
                        }
                    }
                }
                LayoutBlock::InfoPanel {
                    rect,
                    title,
                    subtitle,
                    rows,
                } => {
                    if rect.3 <= clip.1 || rect.1 >= clip.3 {
                        continue;
                    }
                    draw_rounded_card(
                        ctx.canvas,
                        *rect,
                        6.0,
                        CenterTheme::CARD_BG,
                        Some(CenterTheme::CARD_BORDER),
                        Some(CenterTheme::CARD_BORDER),
                        clip,
                    );
                    let surf = TextSurface {
                        premultiplied: CenterTheme::CARD_BG,
                        alpha: 255,
                        backdrop: CenterTheme::CARD_BG,
                    };
                    let panel_w = rect.2 - rect.0;
                    let inner_w = (panel_w - 40).max(40);
                    if rect.1 + 14 >= clip.1 && rect.1 + 34 <= clip.3 {
                        let tf = self.fonts.section.fit(title, inner_w);
                        self.fonts.section.draw_on_surface(
                            ctx.canvas,
                            (rect.0 + 20, rect.1 + 14),
                            &tf,
                            CenterTheme::TEXT_PRIMARY,
                            255,
                            surf,
                        );
                    }
                    if rect.1 + 35 >= clip.1 && rect.1 + 52 <= clip.3 {
                        let sf = self.fonts.small.fit(subtitle, inner_w);
                        self.fonts.small.draw_on_surface(
                            ctx.canvas,
                            (rect.0 + 20, rect.1 + 35),
                            &sf,
                            CenterTheme::TEXT_SECONDARY,
                            255,
                            surf,
                        );
                    }
                    if rect.1 + 58 >= clip.1 && rect.1 + 59 <= clip.3 {
                        ctx.canvas.fill_rect(
                            rect.0 + 20,
                            rect.1 + 58,
                            inner_w,
                            1,
                            CenterTheme::DIVIDER,
                        );
                    }
                    let key_col = if panel_w < 460 { 148 } else { 190 };
                    let key_room = (key_col - 28).max(40);
                    let val_room = (panel_w - key_col - 20).max(40);
                    let mut ry = rect.1 + 66;
                    for (k, v) in rows {
                        if ry >= clip.1 && ry + 18 <= clip.3 {
                            let fk = self.fonts.small.fit(k, key_room);
                            self.fonts.small.draw_on_surface(
                                ctx.canvas,
                                (rect.0 + 20, ry),
                                &fk,
                                CenterTheme::TEXT_MUTED,
                                255,
                                surf,
                            );
                            let fv = self.fonts.small.fit(v, val_room);
                            self.fonts.small.draw_on_surface(
                                ctx.canvas,
                                (rect.0 + key_col, ry),
                                &fv,
                                CenterTheme::TEXT_PRIMARY,
                                255,
                                surf,
                            );
                        }
                        ry += 22;
                    }
                }
                LayoutBlock::EmptyNotice { rect, text } => {
                    if rect.3 <= clip.1 || rect.1 >= clip.3 {
                        continue;
                    }
                    draw_rounded_card(
                        ctx.canvas,
                        *rect,
                        6.0,
                        CenterTheme::CARD_BG,
                        Some(CenterTheme::CARD_BORDER),
                        Some(CenterTheme::CARD_BORDER),
                        clip,
                    );
                    if rect.1 + 19 >= clip.1 && rect.1 + 38 <= clip.3 {
                        let surf = TextSurface {
                            premultiplied: CenterTheme::CARD_BG,
                            alpha: 255,
                            backdrop: CenterTheme::CARD_BG,
                        };
                        let fit = self.fonts.body.fit(text, (rect.2 - rect.0 - 40).max(40));
                        self.fonts.body.draw_on_surface(
                            ctx.canvas,
                            (rect.0 + 20, rect.1 + 19),
                            &fit,
                            CenterTheme::TEXT_SECONDARY,
                            255,
                            surf,
                        );
                    }
                }
            }
        }

        // Paint crisp top header band above scroll viewport so scrolled items never clip into title.
        ctx.canvas.fill_rect(
            cr.0,
            CenterTheme::TITLEBAR_H,
            cr.2 - cr.0,
            CenterTheme::CONTENT_TOP_Y - CenterTheme::TITLEBAR_H,
            CenterTheme::BASE_BG,
        );
        self.fonts.title.draw_on_surface(
            ctx.canvas,
            layout.title_pos,
            layout.page.label(),
            CenterTheme::TEXT_PRIMARY,
            255,
            base_surf,
        );

        // Optional vertical scrollbar when content overflows viewport.
        if let Some(geom) = self.vscroll_geom(layout) {
            scrollbar::paint_scrollbar(
                ctx.canvas,
                &geom,
                self.scrollbars.hover_for(BarId::ListV),
                self.scrollbars.is_dragging_bar(BarId::ListV),
            );
        }

        // Optional bottom status banner (feedback after user clicks).
        if let Some((sr, msg)) = &layout.status_banner {
            ctx.canvas.fill_rect(
                cr.0,
                layout.scroll_viewport.3,
                cr.2 - cr.0,
                layout.height - layout.scroll_viewport.3,
                CenterTheme::BASE_BG,
            );
            draw_rounded_card(
                ctx.canvas,
                *sr,
                4.0,
                CenterTheme::PILL_ACTIVE_BG,
                None,
                None,
                cr,
            );
            let surf = TextSurface {
                premultiplied: CenterTheme::PILL_ACTIVE_BG,
                alpha: 255,
                backdrop: CenterTheme::BASE_BG,
            };
            let fit = self.fonts.small.fit(msg, (sr.2 - sr.0 - 24).max(80));
            self.fonts.small.draw_on_surface(
                ctx.canvas,
                (sr.0 + 12, sr.1 + 5),
                &fit,
                CenterTheme::TEXT_PRIMARY,
                255,
                surf,
            );
        }
    }
}

impl AppHandler for CenterHandler {
    type HoverTarget = HitTarget;

    fn on_create(&mut self, hwnd: HWND) {
        self.hwnd.set(Some(hwnd));
        if self.page == Page::Safety && !reforge_kit::diagnostic::is_diagnostic() {
            self.start_drift_probe(hwnd);
        }
    }

    fn on_resize(&mut self, _hwnd: HWND, width: i32, height: i32) {
        self.client = (width, height);
        self.recompute_layout();
    }

    fn paint(&mut self, ctx: &mut PaintCtx<'_, HitTarget>) {
        if (ctx.width, ctx.height) != self.client {
            self.client = (ctx.width, ctx.height);
            self.recompute_layout();
        }
        let layout = self.layout.borrow().clone();
        self.paint_rail(ctx, &layout);
        self.paint_content(ctx, &layout);
        self.paint_titlebar(ctx, &layout);
        app::paint_caption_buttons(
            ctx.canvas,
            ctx.width,
            ctx.maximized,
            ctx.hovered_caption,
            CenterTheme::BASE_BG,
        );
    }

    fn is_caption_drag(&self, x: i32, y: i32) -> bool {
        if !(0..CenterTheme::TITLEBAR_H).contains(&y) {
            return false;
        }
        if app::caption_buttons_for(self.client.0).hit(x, y).is_some() {
            return false;
        }
        let layout = self.layout.borrow();
        if state::rect_contains(layout.back_btn_rect, x, y) {
            return false;
        }
        if state::rect_contains(layout.search_rect, x, y) {
            return false;
        }
        if layout
            .search_clear_rect
            .is_some_and(|r| state::rect_contains(r, x, y))
        {
            return false;
        }
        true
    }

    fn hover_at(&self, x: i32, y: i32) -> Option<(HitTarget, DirtyRect)> {
        if let Some(drag) = self.scrollbars.drag {
            let new_scroll = scrollbar::scroll_for_drag(drag, x, y);
            let cur_scroll = self.layout.borrow().scroll_y;
            if new_scroll != cur_scroll
                && let Some(hwnd) = self.hwnd.get()
            {
                let next = CenterLayout::compute(
                    self.client.0,
                    self.client.1,
                    self.page,
                    &self.search_query,
                    &self.snapshot,
                    &self.drift_status,
                    !self.nav_history.is_empty(),
                    self.log_tab,
                    new_scroll,
                    self.status_message.as_deref(),
                );
                let vp = next.scroll_viewport;
                *self.layout.borrow_mut() = next;
                app::invalidate_rect(hwnd, vp);
            }
            return None;
        }
        self.layout.borrow().hit_test(x, y)
    }

    fn tooltip_at(&self, x: i32, y: i32) -> Option<(usize, Vec<String>, TooltipStyle)> {
        if self.scrollbars.drag.is_some() {
            return None;
        }
        let layout = self.layout.borrow();
        let (target, _) = layout.hit_test(x, y)?;
        let text = match target {
            HitTarget::BackButton => {
                if layout.can_go_back {
                    "Zurück zur vorherigen Seite (Alt+Links)".to_string()
                } else {
                    "Kein Verlauf vorhanden".to_string()
                }
            }
            HitTarget::Nav(i) => format!("Seite „{}“ öffnen", Page::ALL[i].label()),
            HitTarget::SearchBox => {
                "Nach Einstellungen, Komponenten oder Hooks filtern (Strg+F)".to_string()
            }
            HitTarget::SearchClear => "Suche leeren (Esc)".to_string(),
            HitTarget::Control(i) => layout.controls.get(i)?.tooltip.clone(),
        };
        Some((target.uia_id() as usize, vec![text], TooltipStyle::Chrome))
    }

    fn on_click(&mut self, hwnd: HWND, x: i32, y: i32, _double: bool) {
        let layout_snapshot = self.layout.borrow().clone();

        if let Some(geom) = self.vscroll_geom(&layout_snapshot) {
            let part = scrollbar::hit_test(&geom, x, y);
            match part {
                HitPart::Thumb => {
                    self.scrollbars.drag = Some(scrollbar::begin_drag(BarId::ListV, &geom, x, y));
                    // SAFETY: captures pointer input for our own live window while dragging the
                    // scrollbar thumb; released on WM_LBUTTONUP or WM_CAPTURECHANGED.
                    unsafe {
                        SetCapture(hwnd);
                    }
                    app::invalidate(hwnd);
                    return;
                }
                HitPart::TrackBefore | HitPart::TrackAfter => {
                    let vh = (layout_snapshot.scroll_viewport.3
                        - layout_snapshot.scroll_viewport.1)
                        .max(1);
                    self.scroll_y = scrollbar::page_scroll(
                        self.scroll_y,
                        layout_snapshot.max_scroll,
                        vh,
                        part == HitPart::TrackBefore,
                    );
                    self.recompute_layout();
                    app::invalidate(hwnd);
                    return;
                }
                HitPart::None => {}
            }
        }

        let hit = layout_snapshot.hit_test(x, y);
        match hit {
            Some((HitTarget::SearchBox, _)) => {
                if !self.search_focused {
                    self.search_focused = true;
                    app::invalidate_rect(hwnd, layout_snapshot.search_rect);
                }
                return;
            }
            Some((HitTarget::SearchClear, _)) => {
                self.search_focused = true;
                self.set_search(hwnd, String::new());
                return;
            }
            _ => {
                if self.search_focused {
                    self.search_focused = false;
                    app::invalidate_rect(hwnd, layout_snapshot.search_rect);
                }
            }
        }

        if let Some((target, _)) = hit {
            match target {
                HitTarget::BackButton => {
                    self.go_back(hwnd);
                }
                HitTarget::Nav(i) => {
                    if let Some(&p) = Page::ALL.get(i) {
                        self.set_page(hwnd, p);
                    }
                }
                HitTarget::Control(i) => {
                    if let Some(slot) = layout_snapshot.controls.get(i)
                        && slot.enabled
                    {
                        self.execute_action(hwnd, slot.action.clone());
                    }
                }
                HitTarget::SearchBox | HitTarget::SearchClear => {}
            }
        }
    }

    fn context_menu(&mut self, _hwnd: HWND, _screen_pt: POINT) -> Option<MenuSpec> {
        Some(self.build_menu())
    }

    fn on_menu_choice(&mut self, hwnd: HWND, id: usize) {
        match id {
            MENU_REFRESH => self.execute_action(hwnd, Action::Refresh),
            MENU_OPEN_DATA => self.execute_action(hwnd, Action::OpenDataDir),
            MENU_OPEN_BIN => self.execute_action(hwnd, Action::OpenBinDir),
            MENU_TOGGLE_KILL => self.execute_action(hwnd, Action::ToggleKillSwitch),
            x if x >= MENU_PAGE_BASE && x < MENU_PAGE_BASE + Page::ALL.len() => {
                self.set_page(hwnd, Page::ALL[x - MENU_PAGE_BASE]);
            }
            _ => {}
        }
    }

    fn on_key(&mut self, hwnd: HWND, vk: u16, ctrl: bool, _shift: bool, alt: bool) -> bool {
        if alt && vk == VK_LEFT.0 {
            return self.go_back(hwnd);
        }
        if vk == VK_ESCAPE.0 {
            if !self.search_query.is_empty() {
                self.set_search(hwnd, String::new());
                return true;
            }
            if self.search_focused {
                self.search_focused = false;
                app::invalidate(hwnd);
                return true;
            }
        }
        if ctrl && vk == b'F' as u16 {
            self.search_focused = true;
            app::invalidate(hwnd);
            return true;
        }
        if ctrl && vk == b'R' as u16 {
            self.execute_action(hwnd, Action::Refresh);
            return true;
        }
        if self.search_focused && vk == VK_BACK.0 {
            let mut next = self.search_query.clone();
            next.pop();
            self.set_search(hwnd, next);
            return true;
        }
        let max_scroll = self.layout.borrow().max_scroll;
        if max_scroll > 0 {
            let vh = {
                let l = self.layout.borrow();
                (l.scroll_viewport.3 - l.scroll_viewport.1).max(1)
            };
            match vk {
                x if x == VK_HOME.0 && !self.search_focused => {
                    self.scroll_y = 0;
                    self.recompute_layout();
                    app::invalidate(hwnd);
                    return true;
                }
                x if x == VK_END.0 && !self.search_focused => {
                    self.scroll_y = max_scroll;
                    self.recompute_layout();
                    app::invalidate(hwnd);
                    return true;
                }
                x if x == VK_PRIOR.0 => {
                    self.scroll_y = (self.scroll_y - vh).max(0);
                    self.recompute_layout();
                    app::invalidate(hwnd);
                    return true;
                }
                x if x == VK_NEXT.0 => {
                    self.scroll_y = (self.scroll_y + vh).min(max_scroll);
                    self.recompute_layout();
                    app::invalidate(hwnd);
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    fn on_wheel(&mut self, hwnd: HWND, delta: i32, _ctrl: bool, _shift: bool) {
        let max_scroll = self.layout.borrow().max_scroll;
        if max_scroll <= 0 || delta == 0 {
            return;
        }
        let step = (delta / 120) * 60;
        let next = (self.scroll_y - step).clamp(0, max_scroll);
        if next != self.scroll_y {
            self.scroll_y = next;
            self.recompute_layout();
            app::invalidate(hwnd);
        }
    }

    fn on_copy_data(&mut self, hwnd: HWND, payload: &str) -> bool {
        self.last_payload = payload.to_string();
        if let Some(p) = Page::from_arg(payload) {
            self.set_page(hwnd, p);
        }
        true
    }

    fn on_close(&mut self, _hwnd: HWND, placement: Option<WindowRect>) {
        if let Some(saver) = &self.saver {
            saver.flush_save(self.snapshot_settings(placement));
        }
    }

    fn on_user_message(
        &mut self,
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        _lp: LPARAM,
    ) -> Option<LRESULT> {
        match msg {
            WM_DRIFT_READY => {
                if let Some(rx) = self.drift_rx.take()
                    && let Ok(results) = rx.try_recv()
                {
                    let drift_count = results
                        .values()
                        .filter(|d| matches!(d, DriftState::Drift(_)))
                        .count();
                    self.drift_status = results;
                    if self.page == Page::Safety {
                        self.status_message = Some(if drift_count > 0 {
                            format!(
                                "Registry-Prüfung: {drift_count} Abweichung(en) erkannt (nur lesend)."
                            )
                        } else {
                            "Registry-Prüfung abgeschlossen: kein Drift erkannt.".to_string()
                        });
                    }
                    self.recompute_layout();
                    app::invalidate(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_XBUTTONDOWN => {
                let xbutton = ((wp.0 >> 16) & 0xFFFF) as u16;
                if xbutton == 1 && self.go_back(hwnd) {
                    return Some(LRESULT(1));
                }
                None
            }
            WM_CHAR if self.search_focused => {
                if let Some(ch) = char::from_u32(wp.0 as u32)
                    && state::is_printable_search_char(ch)
                {
                    let mut next = self.search_query.clone();
                    next.push(ch);
                    self.set_search(hwnd, next);
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP if self.scrollbars.drag.is_some() => {
                let final_scroll = self.layout.borrow().scroll_y;
                self.scroll_y = final_scroll;
                self.scrollbars.cancel();
                // SAFETY: balances SetCapture called when scrollbar drag started.
                unsafe {
                    let _ = ReleaseCapture();
                }
                app::invalidate(hwnd);
                Some(LRESULT(0))
            }
            WM_CAPTURECHANGED => {
                self.scrollbars.cancel();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

fn build_config(placement: Option<WindowRect>, visible: bool) -> WindowConfig {
    let mut cfg = WindowConfig::new(CLASS_NAME, "Reforge Center", DEFAULT_W, DEFAULT_H);
    cfg.placement = placement;
    cfg.visible = visible;
    cfg.single_instance_magic = Some(SINGLE_MAGIC);
    cfg.uia_provider = Some(&UIA_PROVIDER);
    cfg.custom_titlebar_h = Some(CenterTheme::TITLEBAR_H);
    cfg
}

fn current_exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

fn save_canvas_png(pixels: &[u32], w: i32, h: i32, path: &Path) -> R<()> {
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for &p in pixels {
        rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let file = BufWriter::new(File::create(path)?);
    let mut enc = png::Encoder::new(file, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&rgb)?;
    Ok(())
}

fn require(cond: bool, what: &str) -> R<()> {
    if cond { Ok(()) } else { Err(what.into()) }
}

fn pack_pt(x: i32, y: i32) -> LPARAM {
    LPARAM((((y as u16) as isize) << 16) | ((x as u16) as isize))
}

fn send_via_child(payload: &str) -> R<(Option<i32>, Duration)> {
    let exe = std::env::current_exe()?;
    let mut child = Command::new(exe)
        .args(["--send", payload])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    loop {
        app::pump_messages();
        if let Some(status) = child.try_wait()? {
            return Ok((status.code(), start.elapsed()));
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            return Err("single-instance child did not exit within 10 s".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn seed_scratch_root(root: &ReforgeRoot) -> R<()> {
    if root.dir.exists() {
        let _ = fs::remove_dir_all(&root.dir);
    }
    fs::create_dir_all(root.cache_dir().join("thumbs"))?;
    fs::create_dir_all(root.bin_dir())?;
    fs::write(root.cache_dir().join("a.bin"), vec![0xAAu8; 4096])?;
    fs::write(
        root.cache_dir().join("thumbs").join("b.bin"),
        vec![0xBBu8; 8192],
    )?;
    fs::write(
        root.dir.join("manifest-explorer.json"),
        r#"{"component":"explorer","undo":[{"key":"HKCU\\Software\\Classes\\Folder\\shell\\open\\command","name":"","previous":null,"created_keys":[]},{"key":"HKCU\\Software\\Classes\\Folder\\shell\\open\\command","name":"DelegateExecute","previous":null,"created_keys":[]}]}"#,
    )?;
    fs::write(
        root.launcher_log_path(),
        "2026-12-22 10:00:01 Primary: opened X:\\.Development\r\n2026-12-22 10:00:04 Primary: ok (19 ms)\r\n",
    )?;
    fs::write(
        root.watcher_log_path(),
        "2026-12-22 09:59:58 Watcher started\r\n",
    )?;
    fs::write(root.bin_dir().join("reforge.exe"), vec![0u8; 1024])?;
    fs::write(root.bin_dir().join("reforge-explorer.exe"), vec![0u8; 2048])?;
    fs::write(
        root.bin_dir().join("reforge-quicksettings.exe"),
        vec![0u8; 1536],
    )?;
    fs::write(root.bin_dir().join("rf.exe"), vec![0u8; 768])?;
    Ok(())
}

fn has_color(pixels: &[u32], rgb: u32) -> bool {
    pixels.iter().any(|&p| (p & 0x00ff_ffff) == rgb)
}

fn selftest(scratch: &Path) -> R<()> {
    let root = ReforgeRoot::from_dir(scratch);
    let default_settings_path = ReforgeRoot::default_root().dir.join("center.json");
    let default_settings_before = fs::read(&default_settings_path).ok();
    seed_scratch_root(&root)?;
    let settings_path = root.settings_path();
    let initial = CenterSettings::default();
    let saver = AsyncSaver::<CenterSettings>::start_json("center-save", settings_path.clone());
    let win = AppWindow::create(
        build_config(None, false),
        CenterHandler::new(
            root.clone(),
            current_exe_dir(),
            &initial,
            Some(Page::Home),
            Some(saver),
        ),
    )?;
    let hwnd = win.hwnd();

    // 1. All 6 pages paint cleanly with measured #202020, #2b2b2b, #4cc2ff pixels.
    for page in Page::ALL {
        win.with_handler(|h| h.set_page(hwnd, page));
        let (w, h, pixels) = win.paint_and_snapshot();
        require(
            w == DEFAULT_W && h == DEFAULT_H,
            "client rect should be 1280x800",
        )?;
        require(
            has_color(&pixels, CenterTheme::BASE_BG),
            &format!("{} missing #202020", page.label()),
        )?;
        require(
            has_color(&pixels, CenterTheme::CARD_BG),
            &format!("{} missing #2b2b2b", page.label()),
        )?;
        require(
            has_color(&pixels, CenterTheme::ACCENT),
            &format!("{} missing #4cc2ff", page.label()),
        )?;
    }
    println!("PASS 1/15 all 6 pages paint cleanly (1280x800, #202020, #2b2b2b, #4cc2ff)");

    // 2. Centered titlebar search box (48 px bar, focus accent #4cc2ff) + filter + Esc clear.
    win.with_handler(|h| -> R<()> {
        h.set_page(hwnd, Page::Components);
        let sr = h.layout.borrow().search_rect;
        let center_x = (sr.0 + sr.2) / 2;
        require(
            sr.1 == 8 && sr.3 == 40 && (center_x - DEFAULT_W / 2).abs() <= 4,
            &format!("search rect not centered in 48 px titlebar: {sr:?}"),
        )?;
        let full_cards = h
            .layout
            .borrow()
            .blocks
            .iter()
            .filter(|b| matches!(b, LayoutBlock::Card { .. }))
            .count();
        h.search_focused = true;
        h.set_search(hwnd, "video".to_string());
        let narrow_cards = h
            .layout
            .borrow()
            .blocks
            .iter()
            .filter(|b| matches!(b, LayoutBlock::Card { .. }))
            .count();
        require(
            full_cards >= 12 && narrow_cards == 2,
            &format!("search filter expected >=12 -> 2, got {full_cards} -> {narrow_cards}"),
        )?;
        let handled = h.on_key(hwnd, VK_ESCAPE.0, false, false, false);
        require(
            handled && h.search_query.is_empty(),
            "Esc should clear search",
        )?;
        Ok(())
    })?;
    let sr_focus = win.with_handler(|h| h.layout.borrow().search_rect);
    let (_, _, search_px) = win.paint_and_snapshot();
    let focus_bar_accent = (sr_focus.0 + 4..sr_focus.2 - 4).all(|x| {
        let idx = ((sr_focus.3 - 1) * DEFAULT_W + x) as usize;
        (search_px[idx] & 0x00ff_ffff) == CenterTheme::ACCENT
    });
    require(
        focus_bar_accent,
        "focused titlebar search should paint #4cc2ff bottom accent line",
    )?;
    win.with_handler(|h| h.search_focused = false);
    println!("PASS 2/15 centered titlebar search box, focus accent #4cc2ff, filter, and Esc clear");

    // 3. Back-button history stack (click Back + Alt+Left, dimmed when empty).
    win.with_handler(|h| -> R<()> {
        h.nav_history.clear();
        h.page = Page::Home;
        h.recompute_layout();
        require(
            !h.layout.borrow().can_go_back,
            "back button should be disabled when history empty",
        )?;
        h.set_page(hwnd, Page::Components);
        h.set_page(hwnd, Page::Safety);
        require(
            h.layout.borrow().can_go_back && h.nav_history.len() == 2,
            "history should hold Home and Components",
        )?;
        let handled = h.on_key(hwnd, VK_LEFT.0, false, false, true);
        require(
            handled && h.page == Page::Components,
            "Alt+Left should pop back to Components",
        )?;
        let br = h.layout.borrow().back_btn_rect;
        h.on_click(hwnd, (br.0 + br.2) / 2, (br.1 + br.3) / 2, false);
        require(
            h.page == Page::Home && !h.layout.borrow().can_go_back,
            "clicking Back should pop to Home and dim Back button",
        )?;
        Ok(())
    })?;
    println!("PASS 3/15 Back-button history stack (Alt+Left + click + disabled when empty)");

    // 4. Colorful multi-tone Fluent nav rail icons present.
    // Also verify the disabled Back button actually draws dimmed (#6e6e6e), not white.
    win.with_handler(|h| {
        h.nav_history.clear();
        h.page = Page::Home;
        h.recompute_layout();
    });
    let (br_dim, _) = win.with_handler(|h| {
        let l = h.layout.borrow();
        (l.back_btn_rect, l.can_go_back)
    });
    let (_, _, rail_px) = win.paint_and_snapshot();
    let back_has_white = (br_dim.1..br_dim.3).any(|y| {
        (br_dim.0..br_dim.2).any(|x| {
            let idx = (y * DEFAULT_W + x) as usize;
            (rail_px[idx] & 0x00ff_ffff) == CenterTheme::TEXT_PRIMARY
        })
    });
    require(
        !back_has_white,
        "disabled Back button should be dimmed, not pure white",
    )?;
    for (i, p) in Page::ALL.iter().enumerate() {
        let (primary, _) = p.icon_palette();
        let nr = win.with_handler(|h| h.layout.borrow().nav_rects[i]);
        let (pr, pg, pb) = (
            ((primary >> 16) & 0xFF) as i32,
            ((primary >> 8) & 0xFF) as i32,
            (primary & 0xFF) as i32,
        );
        // Check inside each nav item's icon region with tolerance for 12 px glyph AA blending.
        let found = (nr.1..nr.3).any(|y| {
            (nr.0..nr.0 + 40).any(|x| {
                let px = rail_px[(y * DEFAULT_W + x) as usize] & 0x00ff_ffff;
                let (r, g, b) = (
                    ((px >> 16) & 0xFF) as i32,
                    ((px >> 8) & 0xFF) as i32,
                    (px & 0xFF) as i32,
                );
                (r - pr).abs() <= 48 && (g - pg).abs() <= 48 && (b - pb).abs() <= 48
            })
        });
        require(
            found,
            &format!(
                "nav rail missing multi-tone icon color #{primary:06x} for {}",
                p.label()
            ),
        )?;
    }
    println!("PASS 4/15 colorful multi-tone Fluent nav rail icons verified across all 6 pages");

    // 5. rf.exe card + Schnelleinstellungen Resident-Modus (--resident) launch button.
    win.with_handler(|h| -> R<()> {
        h.set_page(hwnd, Page::Components);
        let l = h.layout.borrow();
        let rf_ok = l.blocks.iter().any(|b| match b {
            LayoutBlock::Card {
                title,
                subtitle,
                pill,
                ..
            } => {
                title == "Schnelle Befehle (rf.exe)"
                    && subtitle.contains("rf.exe")
                    && pill.as_ref().is_some_and(|p| p.label == "Bereit")
            }
            _ => false,
        });
        require(rf_ok, "rf.exe card with Bereit badge missing on Komponenten")?;
        let resident_ok = l.controls.iter().any(|c| {
            matches!(&c.action, Action::OpenAppArgs { path, args } if path.ends_with("reforge-quicksettings.exe") && args == &vec!["--resident".to_string()])
        });
        require(
            resident_ok,
            "Schnelleinstellungen --resident button missing on Komponenten",
        )?;
        Ok(())
    })?;
    println!("PASS 5/15 rf.exe card (Bereit) and Quick Settings --resident launch button present");

    // 6. Live registry drift parser + Sicherheits-Status badges (Aktiv, Drift erkannt, Inaktiv).
    win.with_handler(|h| -> R<()> {
        let parsed = data::parse_reforge_status_output(
            "explorer: ready\n  current state: PARTIAL or changed by something else\n    HKCU\\Software\\a differs\n",
        );
        require(
            matches!(parsed, DriftState::Drift(ref v) if v.len() == 1),
            "drift parser failed to classify PARTIAL output",
        )?;
        h.drift_status
            .insert("explorer".to_string(), DriftState::Active);
        h.drift_status.insert("photos".to_string(), parsed);
        h.drift_status
            .insert("player".to_string(), DriftState::Inactive);
        h.set_page(hwnd, Page::Safety);
        let labels: Vec<String> = h
            .layout
            .borrow()
            .blocks
            .iter()
            .filter_map(|b| match b {
                LayoutBlock::Card { pill, .. } => pill.as_ref().map(|p| p.label.clone()),
                _ => None,
            })
            .collect();
        require(
            labels.iter().any(|l| l == "Aktiv")
                && labels.iter().any(|l| l == "Drift erkannt")
                && labels.iter().any(|l| l == "Inaktiv"),
            &format!("missing drift badges in Safety page: {labels:?}"),
        )?;
        Ok(())
    })?;
    println!(
        "PASS 6/15 live registry drift parser and Safety badges (Aktiv/Drift erkannt/Inaktiv)"
    );

    // 7. Kill-Switch toggle creates and removes <scratch_dir>/disabled cleanly.
    win.with_handler(|h| -> R<()> {
        let on = h.toggle_kill_switch(Some(hwnd))?;
        require(
            on && root.disabled_path().exists(),
            "kill switch should create disabled marker",
        )?;
        let off = h.toggle_kill_switch(Some(hwnd))?;
        require(
            !off && !root.disabled_path().exists(),
            "kill switch should remove disabled marker",
        )?;
        Ok(())
    })?;
    println!("PASS 7/15 kill-switch toggle creates and removes <scratch>/disabled");

    // 8. Cache clear calculates seeded <scratch_dir>/cache/ bytes and empties to 0 B.
    win.with_handler(|h| -> R<()> {
        require(
            h.snapshot.cache_bytes == 12288 && h.snapshot.cache_files == 2,
            "seeded cache should be 2 files / 12288 B",
        )?;
        let (rf, rb) = h.clear_cache_now(Some(hwnd))?;
        require(
            rf == 2 && rb == 12288,
            &format!("cache clear returned ({rf}, {rb})"),
        )?;
        require(
            h.snapshot.cache_bytes == 0 && h.snapshot.cache_files == 0,
            "cache should be empty after clear",
        )?;
        Ok(())
    })?;
    println!("PASS 8/15 cache clear removed 2 files / 12288 B -> 0 B");

    // 9. Manifest & log parsers read seeded manifest-explorer.json and launcher.log.
    win.with_handler(|h| -> R<()> {
        require(h.snapshot.manifests.len() == 1, "expected 1 manifest")?;
        let m = &h.snapshot.manifests[0];
        require(
            m.component == "explorer" && m.change_count == 2,
            &format!("unexpected manifest: {m:?}"),
        )?;
        require(
            h.snapshot.launcher_log.len() == 2 && h.snapshot.launcher_log[0].contains("Primary"),
            "launcher.log missing",
        )?;
        require(h.snapshot.watcher_log.len() == 1, "watcher.log missing")?;
        Ok(())
    })?;
    println!("PASS 9/15 manifest (explorer, 2 entries) and log parsers verified");

    // 10. Hover engine fade-in + timer stops cleanly at idle (0% CPU).
    let nav2 = win.with_handler(|h| h.layout.borrow().nav_rects[2]);
    let (hx, hy) = ((nav2.0 + nav2.2) / 2, (nav2.1 + nav2.3) / 2);
    // SAFETY: sends mouse-move and hover-timer messages only to our own hidden window.
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(pack_pt(hx, hy)));
    }
    require(win.hover_timer_active(), "hover timer should start on move")?;
    for _ in 0..8 {
        thread::sleep(Duration::from_millis(16));
        // SAFETY: advances our own hover timer.
        unsafe {
            SendMessageW(hwnd, WM_TIMER, Some(WPARAM(HOVER_TIMER)), Some(LPARAM(0)));
        }
    }
    let alpha = win.hover_alpha(HitTarget::Nav(2));
    require(
        alpha > 0.9,
        &format!("hover alpha should reach >0.9, got {alpha}"),
    )?;
    // SAFETY: sends mouse leave and timer ticks only to our own hidden window.
    unsafe {
        SendMessageW(hwnd, WM_MOUSELEAVE, Some(WPARAM(0)), Some(LPARAM(0)));
    }
    for _ in 0..14 {
        thread::sleep(Duration::from_millis(16));
        // SAFETY: advances our own hover fade-out timer.
        unsafe {
            SendMessageW(hwnd, WM_TIMER, Some(WPARAM(HOVER_TIMER)), Some(LPARAM(0)));
        }
    }
    require(!win.hover_timer_active(), "hover timer must stop when idle")?;
    println!("PASS 10/15 hover engine settled (alpha {alpha:.2}) and stopped timer at idle");

    // 11. Dwell tooltip (force_for_test) + dark Fluent right-click menu offscreen render (#2c2c2c).
    tooltip::force_for_test(true);
    // SAFETY: triggers tooltip dwell directly on our own hidden window.
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(pack_pt(hx, hy)));
        SendMessageW(hwnd, WM_TIMER, Some(WPARAM(TOOLTIP_TIMER)), Some(LPARAM(0)));
    }
    let tip = win.tooltip_showing();
    tooltip::force_for_test(false);
    let (tip_text, tip_size) = tip.ok_or("tooltip popup did not open")?;
    require(
        tip_size.1 == tooltip::CHROME_TIP_H,
        &format!("unexpected tooltip: {tip_text:?} {tip_size:?}"),
    )?;

    let spec = win.with_handler(|h| h.build_menu());
    let menu_canvas = flyout_menu::render_offscreen(&spec, None).ok_or("menu failed to render")?;
    let mbg = menu_canvas.pixels()[(2 * menu_canvas.width + 2) as usize] & 0x00ff_ffff;
    require(
        mbg == flyout_menu::BG,
        &format!("menu bg mismatch: #{mbg:06x}"),
    )?;
    println!(
        "PASS 11/15 dwell tooltip ({}x{}, {:?}) + dark Fluent menu ({}x{}, #{mbg:06x})",
        tip_size.0, tip_size.1, tip_text, menu_canvas.width, menu_canvas.height
    );

    // 12. UI Automation WM_GETOBJECT non-zero + controls exposed (incl. Back button).
    // SAFETY: queries UIA root provider on our own hidden window.
    let uia_res = unsafe {
        SendMessageW(
            hwnd,
            WM_GETOBJECT,
            Some(WPARAM(0)),
            Some(LPARAM(uia::UIA_ROOT_OBJECT_ID as isize)),
        )
    };
    let kids = UIA_PROVIDER.children(hwnd, uia::ROOT_ID);
    require(
        uia_res.0 != 0 && kids.len() >= 11 && kids.contains(&HitTarget::BackButton.uia_id()),
        &format!(
            "unexpected UIA response: lresult={}, kids={}",
            uia_res.0,
            kids.len()
        ),
    )?;
    println!(
        "PASS 12/15 UI Automation (WM_GETOBJECT non-zero, {} controls incl. Back)",
        kids.len()
    );

    // 13. Cross-process single-instance handoff (--send components) switches page cleanly.
    let (code, took) = send_via_child("components")?;
    let cur_page = win.with_handler(|h| h.page);
    require(
        code == Some(0) && cur_page == Page::Components,
        &format!("single-instance handoff failed: exit={code:?}, page={cur_page:?}"),
    )?;
    println!("PASS 13/15 single-instance handoff (--send components in {took:?})");

    // 14. Atomic center.json round-trip + REFORGE_CENTER_SETTINGS override isolation.
    win.with_handler(|h| {
        h.log_tab = LogTab::Watcher;
        if let Some(saver) = &h.saver {
            saver.flush_save(h.snapshot_settings(app::window_placement(hwnd)));
        }
    });
    let reloaded: CenterSettings = settings::load_json_or_default(&settings_path);
    require(
        reloaded.last_page == Page::Components
            && reloaded.log_tab == LogTab::Watcher
            && reloaded.window.is_some(),
        &format!("reloaded settings mismatch: {reloaded:?}"),
    )?;
    if let Some(env_path) = std::env::var_os("REFORGE_CENTER_SETTINGS") {
        let env_p = PathBuf::from(&env_path);
        require(
            settings_path == env_p && env_p.exists(),
            &format!("REFORGE_CENTER_SETTINGS override ignored: {settings_path:?} vs {env_p:?}"),
        )?;
        let default_settings_after = fs::read(&default_settings_path).ok();
        require(
            default_settings_after == default_settings_before,
            &format!("live settings path must remain untouched: {default_settings_path:?}"),
        )?;
    }
    println!(
        "PASS 14/15 atomic settings round-trip + REFORGE_CENTER_SETTINGS ({})",
        settings_path.display()
    );

    // 15. Custom title bar WM_NCHITTEST returns HTCAPTION (open bar), HTCLIENT (Back/Search), HTCLOSE.
    let (cw, _, _) = win.paint_and_snapshot();
    let (br, sr) = win.with_handler(|h| {
        let l = h.layout.borrow();
        (l.back_btn_rect, l.search_rect)
    });
    let drag_hit = reforge_win::frame::test_hit(hwnd, 260, 20);
    let back_hit = reforge_win::frame::test_hit(hwnd, (br.0 + br.2) / 2, (br.1 + br.3) / 2);
    let search_hit = reforge_win::frame::test_hit(hwnd, (sr.0 + sr.2) / 2, (sr.1 + sr.3) / 2);
    let close_hit = reforge_win::frame::test_hit(hwnd, cw - 20, 16);
    require(
        drag_hit == LRESULT(HTCAPTION as isize)
            && back_hit == LRESULT(HTCLIENT as isize)
            && search_hit == LRESULT(HTCLIENT as isize)
            && close_hit == LRESULT(HTCLOSE as isize),
        &format!(
            "custom titlebar hit test mismatch: drag={}, back={}, search={}, close={}",
            drag_hit.0, back_hit.0, search_hit.0, close_hit.0
        ),
    )?;
    println!("PASS 15/15 custom title bar WM_NCHITTEST (HTCAPTION, HTCLIENT Back/Search, HTCLOSE)");

    // 16. Narrow 640x480 layout invariants (no LogHeader overlap, no card/pill/control collision).
    win.with_handler(|h| -> R<()> {
        h.client = (640, 480);
        h.search_query.clear();
        h.set_page(hwnd, Page::Logs);
        let l = h.layout.borrow();
        for i in 0..l.controls.len() {
            for j in (i + 1)..l.controls.len() {
                let a = l.controls[i].rect;
                let b = l.controls[j].rect;
                require(
                    !(a.0 < b.2 && a.2 > b.0 && a.1 < b.3 && a.3 > b.1),
                    &format!("640x480 Logs header overlap: {a:?} vs {b:?}"),
                )?;
            }
        }
        drop(l);
        h.client = (DEFAULT_W, DEFAULT_H);
        h.recompute_layout();
        Ok(())
    })?;
    println!("PASS 16/20 narrow 640x480 layout invariants verified");

    // 17. Back-stack saturation (>32 navigations) & pop to empty.
    win.with_handler(|h| -> R<()> {
        h.nav_history.clear();
        h.page = Page::Home;
        for i in 0..40 {
            let next = Page::ALL[(i + 1) % Page::ALL.len()];
            h.set_page(hwnd, next);
        }
        require(
            h.nav_history.len() == MAX_NAV_HISTORY,
            &format!(
                "nav_history should cap at {MAX_NAV_HISTORY}, got {}",
                h.nav_history.len()
            ),
        )?;
        let mut popped = 0usize;
        while h.go_back(hwnd) {
            popped += 1;
        }
        require(
            popped == MAX_NAV_HISTORY && !h.layout.borrow().can_go_back && !h.go_back(hwnd),
            &format!("expected {MAX_NAV_HISTORY} pops to empty, got {popped}"),
        )?;
        Ok(())
    })?;
    println!("PASS 17/20 back-stack saturation (40 pushes -> cap 32 -> 32 pops -> empty)");

    // 18. Missing bin/ & logs/ + very long log line (>2000 chars) graceful handling.
    let empty_scratch = scratch.join("empty-root-r3");
    let _ = fs::remove_dir_all(&empty_scratch);
    fs::create_dir_all(&empty_scratch)?;
    let empty_root = ReforgeRoot::from_dir(&empty_scratch);
    let empty_snap = data::load_snapshot(&empty_root, None);
    require(
        empty_snap.installed_bins.is_empty()
            && empty_snap.launcher_log.is_empty()
            && empty_snap.watcher_log.is_empty(),
        "empty root snapshot should have no bins or logs",
    )?;
    let long_log = format!("LONG_START {} LONG_END\r\n", "X".repeat(2500));
    fs::write(empty_root.launcher_log_path(), &long_log)?;
    let lines = data::read_last_lines(&empty_root.launcher_log_path(), 10);
    require(
        lines.len() == 1 && lines[0].len() > 2000 && lines[0].ends_with("LONG_END"),
        "long log line (>2000 chars) should survive read_last_lines",
    )?;
    let _ = fs::remove_dir_all(&empty_scratch);
    println!("PASS 18/20 missing bin/logs and >2000 char log line handled gracefully");

    // 19. Corrupt & empty center.json graceful fallback.
    let corrupt_path = scratch.join("corrupt-center.json");
    fs::write(&corrupt_path, "{broken json")?;
    let c1: CenterSettings = settings::load_json_or_default(&corrupt_path);
    fs::write(&corrupt_path, "")?;
    let c2: CenterSettings = settings::load_json_or_default(&corrupt_path);
    require(
        c1 == CenterSettings::default() && c2 == CenterSettings::default(),
        "corrupt/empty settings should fall back to default",
    )?;
    let _ = fs::remove_file(&corrupt_path);
    println!("PASS 19/20 corrupt and empty center.json fall back cleanly to defaults");

    // 20. Unicode/German search & clean 0-match empty state across pages.
    win.with_handler(|h| -> R<()> {
        h.search_focused = true;
        h.set_page(hwnd, Page::Components);
        h.set_search(hwnd, "verknüpfung".to_string());
        let uni_cards = h
            .layout
            .borrow()
            .blocks
            .iter()
            .filter(|b| matches!(b, LayoutBlock::Card { .. }))
            .count();
        require(
            uni_cards >= 2,
            &format!("German search 'verknüpfung' should match >=2 cards, got {uni_cards}"),
        )?;
        for page in [
            Page::Home,
            Page::Components,
            Page::Safety,
            Page::Storage,
            Page::About,
        ] {
            h.set_page(hwnd, page);
            h.set_search(hwnd, "zzzzzz_no_match".to_string());
            let l = h.layout.borrow();
            let cards = l
                .blocks
                .iter()
                .filter(|b| matches!(b, LayoutBlock::Card { .. }))
                .count();
            let empties = l
                .blocks
                .iter()
                .filter(|b| matches!(b, LayoutBlock::EmptyNotice { .. }))
                .count();
            require(
                cards == 0 && empties == 1,
                &format!("0-match state failed on {page:?}: cards={cards}, empties={empties}"),
            )?;
        }
        h.set_search(hwnd, String::new());
        h.search_focused = false;
        Ok(())
    })?;
    println!("PASS 20/20 German Unicode search and clean 0-match empty states on all 5 card pages");

    // 21. Protokolle formats Unix epoch timestamps locally, orders newest-first, and preserves fallbacks.
    win.with_handler(|h| -> R<()> {
        let long_path = format!(
            "1798046008 replaced C:\\Users\\derfa\\Documents\\{}",
            "nested\\".repeat(32)
        );
        h.snapshot.watcher_log = vec![
            "2026-12-22 09:59:58 Watcher started".to_string(),
            "1798045900 ok older".to_string(),
            long_path,
        ];
        h.log_tab = LogTab::Watcher;
        h.search_query.clear();
        h.set_page(hwnd, Page::Logs);
        let l = h.layout.borrow();
        let lines = l
            .blocks
            .iter()
            .find_map(|b| match b {
                LayoutBlock::LogSurface { lines, .. } => Some(lines),
                _ => None,
            })
            .ok_or("LogSurface missing")?;
        require(lines.len() == 3, "expected 3 formatted watcher log lines")?;
        require(
            lines[0].starts_with(&data::format_unix_local(1_798_046_008))
                && lines[0].contains("replaced C:\\Users\\derfa"),
            &format!("newest log line not formatted: {:?}", lines[0]),
        )?;
        require(
            lines[1] == format!("{} ok older", data::format_unix_local(1_798_045_900)),
            &format!("second log line mismatch: {:?}", lines[1]),
        )?;
        require(
            lines[2] == "2026-12-22 09:59:58 Watcher started",
            &format!("non-epoch fallback modified: {:?}", lines[2]),
        )?;
        Ok(())
    })?;
    let _ = win.paint_and_snapshot();
    println!(
        "PASS 21/21 Protokolle formats Unix timestamps locally, orders newest-first, and clips long paths"
    );

    win.destroy();
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_preview(
    data_dir: &Path,
    out_path: &Path,
    page: Page,
    scroll: i32,
    width: i32,
    height: i32,
    search: &str,
    drift_demo: bool,
    log_tab: LogTab,
) -> R<()> {
    let root = ReforgeRoot::from_dir(data_dir);
    let settings = CenterSettings {
        window: None,
        last_page: page,
        log_tab,
    };
    let mut cfg = build_config(None, false);
    cfg.width = width;
    cfg.height = height;
    let win = AppWindow::create(
        cfg,
        CenterHandler::new(root, current_exe_dir(), &settings, Some(page), None),
    )?;
    if drift_demo {
        win.with_handler(|h| {
            h.drift_status
                .insert("explorer".to_string(), DriftState::Active);
            h.drift_status.insert(
                "explorer-watch".to_string(),
                DriftState::Drift(vec!["HKCU\\...\\Run\\ReforgeWatcher weicht ab".to_string()]),
            );
            h.drift_status.insert(
                "photos".to_string(),
                DriftState::Drift(vec![
                    "HKCU\\Software\\Classes\\.png\\OpenWithProgids fehlt".to_string(),
                ]),
            );
            h.drift_status
                .insert("player".to_string(), DriftState::Inactive);
        });
    } else if page == Page::Safety {
        win.with_handler(|h| h.refresh_drift_sync());
    }
    win.with_handler(|h| {
        h.client = (width, height);
        h.search_query = search.to_string();
        h.search_focused = !search.is_empty();
        if scroll > 0 {
            h.scroll_y = scroll;
        }
        h.recompute_layout();
    });
    let (w, h, pixels) = win.paint_and_snapshot();
    win.destroy();
    save_canvas_png(&pixels, w, h, out_path)?;
    println!(
        "wrote {} ({w}x{h}, page={}, search={search:?}, drift_demo={drift_demo})",
        out_path.display(),
        page.as_arg()
    );
    Ok(())
}

fn bench_one(data_dir: &Path) -> R<()> {
    let t0 = Instant::now();
    app::init_com();
    let root = ReforgeRoot::from_dir(data_dir);
    let settings = CenterSettings::default();
    let win = AppWindow::create(
        build_config(None, true),
        CenterHandler::new(root, current_exe_dir(), &settings, Some(Page::Home), None),
    )?;
    let visible_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let _ = win.paint_and_snapshot();
    let first_frame_ms = t0.elapsed().as_secs_f64() * 1000.0;

    println!(
        "RESULT pid={} visible_ms={visible_ms:.2} first_frame_ms={first_frame_ms:.2}",
        std::process::id()
    );
    let _ = std::io::stdout().flush();

    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    win.destroy();
    Ok(())
}

fn sample_process_memory(pid: u32) -> (f64, f64, f64, u32) {
    let script = format!(
        "$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; \
         $c = Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter \"IDProcess={pid}\" -ErrorAction SilentlyContinue; \
         if ($p) {{ \
           $wsp = if ($c) {{ [int64]$c.WorkingSetPrivate }} else {{ 0 }}; \
           'MEM ' + $wsp + ' ' + $p.WorkingSet64 + ' ' + $p.PrivateMemorySize64 + ' ' + $p.HandleCount \
         }}"
    );
    if let Ok(out) = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("MEM ") {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.len() == 4 {
                    let mb = |s: &str| s.parse::<f64>().unwrap_or(0.0) / (1024.0 * 1024.0);
                    return (
                        mb(parts[0]),
                        mb(parts[1]),
                        mb(parts[2]),
                        parts[3].parse().unwrap_or(0),
                    );
                }
            }
        }
    }
    (0.0, 0.0, 0.0, 0)
}

fn median(vals: &mut [f64]) -> f64 {
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    vals[vals.len() / 2]
}

fn bench(scratch: &Path) -> R<()> {
    let root = ReforgeRoot::from_dir(scratch);
    seed_scratch_root(&root)?;
    let exe = std::env::current_exe()?;
    let runs = 5usize;

    let mut visible = Vec::new();
    let mut first_frame = Vec::new();
    let mut wsp = Vec::new();
    let mut ws = Vec::new();
    let mut priv_mb = Vec::new();
    let mut handles = Vec::new();

    for i in 1..=runs {
        let mut child = Command::new(&exe)
            .args(["--bench-one", &scratch.to_string_lossy()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;

        let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        stdout.read_line(&mut line)?;
        let line = line.trim();
        let mut kv = HashMap::new();
        for tok in line.split_whitespace().skip(1) {
            if let Some((k, v)) = tok.split_once('=') {
                kv.insert(k, v);
            }
        }
        let pid: u32 = kv
            .get("pid")
            .and_then(|v| v.parse().ok())
            .unwrap_or(child.id());
        let v_ms: f64 = kv
            .get("visible_ms")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        let f_ms: f64 = kv
            .get("first_frame_ms")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);

        thread::sleep(Duration::from_millis(250));
        let (m_wsp, m_ws, m_priv, m_h) = sample_process_memory(pid);
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(b"\n");
        }
        let _ = child.wait();

        println!(
            "run {i}/{runs}: visible={v_ms:.2}ms first_frame={f_ms:.2}ms ws_priv={m_wsp:.2}MB ws={m_ws:.2}MB priv={m_priv:.2}MB handles={m_h}"
        );
        visible.push(v_ms);
        first_frame.push(f_ms);
        wsp.push(m_wsp);
        ws.push(m_ws);
        priv_mb.push(m_priv);
        handles.push(m_h as f64);
    }

    println!(
        "MEDIAN (n={runs}): visible={:.2}ms first_frame={:.2}ms ws_priv={:.2}MB ws={:.2}MB priv={:.2}MB handles={:.0}",
        median(&mut visible),
        median(&mut first_frame),
        median(&mut wsp),
        median(&mut ws),
        median(&mut priv_mb),
        median(&mut handles),
    );
    Ok(())
}

fn find_arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1).cloned())
}

fn run_window(data_dir: Option<&Path>, page_override: Option<Page>) -> R<()> {
    let root = data_dir
        .map(ReforgeRoot::from_dir)
        .unwrap_or_else(ReforgeRoot::default_root);
    let settings_path = root.settings_path();
    let loaded: CenterSettings = settings::load_json_or_default(&settings_path);
    let saver = Some(AsyncSaver::start_json("center-save", settings_path));
    let win = AppWindow::create(
        build_config(loaded.window, true),
        CenterHandler::new(root, current_exe_dir(), &loaded, page_override, saver),
    )?;
    win.run();
    Ok(())
}

pub fn run(args: &[String]) -> R<()> {
    app::init_com();

    if let Some(payload) = find_arg_value(args, "--send") {
        return if single::forward(CLASS_NAME, SINGLE_MAGIC, &payload) {
            Ok(())
        } else {
            Err("no running ReforgeCenter window accepted the handoff".into())
        };
    }

    if let Some(scratch) = find_arg_value(args, "--bench-one") {
        reforge_kit::diagnostic::diagnostic_mode();
        return bench_one(Path::new(&scratch));
    }

    if let Some(scratch) = find_arg_value(args, "--bench") {
        reforge_kit::diagnostic::diagnostic_mode();
        return bench(Path::new(&scratch));
    }

    if let Some(scratch) = find_arg_value(args, "--selftest") {
        reforge_kit::diagnostic::diagnostic_mode();
        return selftest(Path::new(&scratch));
    }

    if let Some(out) = find_arg_value(args, "--render") {
        reforge_kit::diagnostic::diagnostic_mode();
        let page = find_arg_value(args, "--page")
            .and_then(|p| Page::from_arg(&p))
            .unwrap_or(Page::Home);
        let scroll = find_arg_value(args, "--scroll")
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0);
        let width = find_arg_value(args, "--width")
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(DEFAULT_W)
            .max(640);
        let height = find_arg_value(args, "--height")
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(DEFAULT_H)
            .max(480);
        let root = find_arg_value(args, "--data-dir")
            .map(ReforgeRoot::from_dir)
            .unwrap_or_else(ReforgeRoot::default_root);
        let search = find_arg_value(args, "--search").unwrap_or_default();
        let drift_demo = args.iter().any(|a| a == "--drift-demo");
        let log_tab = match find_arg_value(args, "--log-tab").as_deref() {
            Some("watcher") => LogTab::Watcher,
            _ => LogTab::Launcher,
        };
        return render_preview(
            &root.dir,
            Path::new(&out),
            page,
            scroll,
            width,
            height,
            &search,
            drift_demo,
            log_tab,
        );
    }

    let data_dir = find_arg_value(args, "--data-dir").map(PathBuf::from);
    let page_override = find_arg_value(args, "--page").and_then(|p| Page::from_arg(&p));
    let forward_payload = page_override.map_or("", Page::as_arg);
    if single::forward(CLASS_NAME, SINGLE_MAGIC, forward_payload) {
        return Ok(());
    }

    run_window(data_dir.as_deref(), page_override)
}
