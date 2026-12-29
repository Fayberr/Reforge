//! The gallery window built on `reforge_kit::app` (shared window loop, hover engine, dark
//! tooltips, settings persistence, single-instance handoff, UI Automation and dark Fluent menu).

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use reforge_kit::{
    app::{self, AppHandler, AppWindow, HOVER_TIMER, PaintCtx, WindowConfig},
    checkbox::{self, BoxKind},
    color::{DirtyRect, blend_rgb},
    density, draw as hdraw,
    flyout_menu::{self, MenuEntry, MenuSpec},
    hover::ROW_HOVER,
    settings::{self, AsyncSaver, WindowRect},
    single,
    tooltip::{self, TIMER as TOOLTIP_TIMER, TooltipStyle},
    uia::{self, NodeInfo, Provider, control},
    uitext::UiText,
};
use reforge_ui::Canvas;
use serde::{Deserialize, Serialize};
use windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, WPARAM},
    UI::{Controls::WM_MOUSELEAVE, WindowsAndMessaging::*},
};

type R<T> = Result<T, Box<dyn std::error::Error>>;

const CLASS_NAME: &str = "ReforgeGallery";
const SINGLE_MAGIC: usize = 0x5246_4731; // "RFG1"
const BG: u32 = 0x202020;
const TEXT: u32 = 0xffffff;
const MUTED: u32 = 0xc5c5c5;
const ID_COMPACT: usize = 1;
const ID_CHECKS: usize = 2;
const ID_QUIT: usize = 3;

const LABELS: [&str; 3] = ["Dunkles Menü", "Gemessene Abstände", "Gemeinsame Bausteine"];
const TIPS: [&str; 3] = [
    "Rechtsklick öffnet das gemessene dunkle Fluent-Menü.",
    "Umschaltbare Zeilenhöhe (28 px normal, 21 px kompakt).",
    "Fensterschleife, Hover-Fades, Tooltips, Einstellungen, UIA.",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct GallerySettings {
    window: Option<WindowRect>,
    checked: [bool; 3],
    compact: bool,
}

impl Default for GallerySettings {
    fn default() -> Self {
        Self {
            window: None,
            checked: [true, false, true],
            compact: false,
        }
    }
}

/// Shared UI-thread snapshot read by the UIA provider.
#[derive(Clone, Debug)]
struct UiaMirror {
    checked: [bool; 3],
    last_payload: String,
}

thread_local! {
    static UIA_MIRROR: RefCell<UiaMirror> = const {
        RefCell::new(UiaMirror {
            checked: [true, false, true],
            last_payload: String::new(),
        })
    };
}

fn sync_mirror(checked: [bool; 3], last_payload: &str) {
    UIA_MIRROR.with(|m| {
        let mut guard = m.borrow_mut();
        guard.checked = checked;
        guard.last_payload.clear();
        guard.last_payload.push_str(last_payload);
    });
}

/// Client rectangle for row `i`.
fn row_rect(i: usize) -> DirtyRect {
    let h = density::row_h();
    let y = 96 + i as i32 * h;
    (16, y, 340, y + h)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum GalleryTarget {
    Row(usize),
}

struct GalleryHandler {
    checked: [bool; 3],
    last_payload: String,
    saver: Option<AsyncSaver<GallerySettings>>,
}

impl GalleryHandler {
    fn new(settings: &GallerySettings, saver: Option<AsyncSaver<GallerySettings>>) -> Self {
        density::set_compact(settings.compact);
        sync_mirror(settings.checked, "");
        Self {
            checked: settings.checked,
            last_payload: String::new(),
            saver,
        }
    }

    fn snapshot_settings(&self, placement: Option<WindowRect>) -> GallerySettings {
        GallerySettings {
            window: placement,
            checked: self.checked,
            compact: density::compact(),
        }
    }

    fn save_async(&self, hwnd: HWND) {
        if let Some(saver) = &self.saver {
            saver.save_async(self.snapshot_settings(app::window_placement(hwnd)));
        }
    }

    fn toggle(&mut self, hwnd: HWND, idx: usize) {
        if idx < self.checked.len() {
            self.checked[idx] = !self.checked[idx];
            sync_mirror(self.checked, &self.last_payload);
            self.save_async(hwnd);
            app::invalidate(hwnd);
        }
    }
}

fn menu() -> MenuSpec {
    MenuSpec::new(vec![
        MenuEntry::item(ID_COMPACT, "Kompakte Ansicht").check(density::compact()),
        MenuEntry::item(ID_CHECKS, "Elementkontrollkästchen").check(density::checkboxes()),
        MenuEntry::Separator,
        MenuEntry::item(ID_QUIT, "Beenden").icon('\u{E711}'),
    ])
}

impl AppHandler for GalleryHandler {
    type HoverTarget = GalleryTarget;

    fn paint(&mut self, ctx: &mut PaintCtx<'_, GalleryTarget>) {
        let (width, height) = (ctx.width, ctx.height);
        ctx.canvas.fill_rect(0, 0, width, height, BG);
        let title = UiText::new(20, 600);
        let body = UiText::new(14, 400);
        title.draw(ctx.canvas, 24, 20, "Reforge Kit", TEXT);
        body.draw(
            ctx.canvas,
            24,
            56,
            "Ein Fenster, nur aus dem gemeinsamen Gerüst gebaut.",
            MUTED,
        );
        for (i, label) in LABELS.iter().enumerate() {
            let (x0, y0, x1, y1) = row_rect(i);
            let alpha = ctx.hover.alpha_for(GalleryTarget::Row(i));
            if alpha > 0.0 {
                let fill = blend_rgb(BG, ROW_HOVER, alpha * 0.45);
                hdraw::rounded_rect(ctx.canvas, (x0, y0, x1, y1), fill, BG);
            }
            let bx = 24;
            let box_y = y0 + density::checkbox_dy().max(0);
            checkbox::draw(
                ctx.canvas,
                bx,
                box_y,
                if self.checked[i] {
                    BoxKind::Checked
                } else {
                    BoxKind::Hover
                },
            );
            body.draw(ctx.canvas, bx + checkbox::SIZE + 12, y0 + 2, label, TEXT);
        }
        let footer = if self.last_payload.is_empty() {
            "Rechtsklick öffnet das Menü.".to_owned()
        } else {
            format!("Empfangen: {}", self.last_payload)
        };
        body.draw(ctx.canvas, 24, height - 40, &footer, MUTED);
    }

    fn hover_at(&self, x: i32, y: i32) -> Option<(GalleryTarget, DirtyRect)> {
        for i in 0..LABELS.len() {
            let r = row_rect(i);
            if x >= r.0 && x < r.2 && y >= r.1 && y < r.3 {
                return Some((GalleryTarget::Row(i), r));
            }
        }
        None
    }

    fn tooltip_at(&self, x: i32, y: i32) -> Option<(usize, Vec<String>, TooltipStyle)> {
        for (i, tip) in TIPS.iter().enumerate() {
            let r = row_rect(i);
            if x >= r.0 && x < r.2 && y >= r.1 && y < r.3 {
                return Some((i + 1, vec![(*tip).to_owned()], TooltipStyle::Chrome));
            }
        }
        None
    }

    fn on_click(&mut self, hwnd: HWND, x: i32, y: i32, _double: bool) {
        for i in 0..LABELS.len() {
            let r = row_rect(i);
            if x >= r.0 && x < r.2 && y >= r.1 && y < r.3 {
                self.toggle(hwnd, i);
                return;
            }
        }
    }

    fn context_menu(&mut self, _hwnd: HWND, _screen_pt: POINT) -> Option<MenuSpec> {
        Some(menu())
    }

    fn on_menu_choice(&mut self, hwnd: HWND, id: usize) {
        match id {
            ID_COMPACT => {
                density::set_compact(!density::compact());
                self.save_async(hwnd);
            }
            ID_CHECKS => density::set_checkboxes(!density::checkboxes()),
            ID_QUIT => {
                // SAFETY: asks our own window to close.
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            _ => {}
        }
        app::invalidate(hwnd);
    }

    fn on_copy_data(&mut self, hwnd: HWND, payload: &str) -> bool {
        self.last_payload = payload.to_owned();
        sync_mirror(self.checked, &self.last_payload);
        app::invalidate(hwnd);
        true
    }

    fn on_close(&mut self, _hwnd: HWND, placement: Option<WindowRect>) {
        if let Some(saver) = &self.saver {
            saver.flush_save(self.snapshot_settings(placement));
        }
    }
}

struct GalleryUia;

impl Provider for GalleryUia {
    fn describe(&self, hwnd: HWND, id: i32) -> Option<NodeInfo> {
        if id == uia::ROOT_ID {
            return uia::root_info(hwnd);
        }
        let idx = usize::try_from(id - 10).ok()?;
        let label = *LABELS.get(idx)?;
        let checked = UIA_MIRROR.with(|m| m.borrow().checked[idx]);
        let mut info = NodeInfo::new(label, control::CHECKBOX, "", row_rect(idx));
        info.selected = Some(checked);
        info.invokable = true;
        Some(info)
    }

    fn children(&self, _hwnd: HWND, id: i32) -> Vec<i32> {
        if id == uia::ROOT_ID {
            (0..LABELS.len()).map(|i| 10 + i as i32).collect()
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

static UIA_PROVIDER: GalleryUia = GalleryUia;

fn build_config(placement: Option<WindowRect>, visible: bool) -> WindowConfig {
    let mut cfg = WindowConfig::new(CLASS_NAME, "Reforge Kit", 760, 480);
    cfg.placement = placement;
    cfg.visible = visible;
    cfg.single_instance_magic = Some(SINGLE_MAGIC);
    cfg.uia_provider = Some(&UIA_PROVIDER);
    cfg
}

fn require(cond: bool, what: &str) -> R<()> {
    if cond { Ok(()) } else { Err(what.into()) }
}

fn pack_pt(x: i32, y: i32) -> LPARAM {
    LPARAM((((y as u16) as isize) << 16) | ((x as u16) as isize))
}

/// Runs a child process that forwards `payload` via `reforge_kit::single::forward` while this
/// thread pumps messages so our hidden window receives `WM_COPYDATA`.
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
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Exercises every piece of the shared program skeleton on the hidden desktop.
fn selftest() -> R<()> {
    let temp_dir = std::env::temp_dir().join(format!("reforge-gallery-{}", std::process::id()));
    let settings_path = temp_dir.join("gallery.json");

    // 1. Window creation + Canvas paint through AppWindow
    let initial = GallerySettings::default();
    let saver = AsyncSaver::<GallerySettings>::start_json("gallery-save", settings_path.clone());
    let win = AppWindow::create(
        build_config(None, false),
        GalleryHandler::new(&initial, Some(saver)),
    )?;
    let hwnd = win.hwnd();

    let (w, h, pixels) = win.paint_and_snapshot();
    let px = |buf: &[u32], x: i32, y: i32| buf[(y * w + x) as usize] & 0x00ff_ffff;
    require(
        w >= 700 && h >= 400,
        "window client size should be populated",
    )?;
    require(
        px(&pixels, 2, 2) == BG,
        "window background should be #202020",
    )?;
    let r0 = row_rect(0);
    let accent = px(&pixels, 24 + 6, r0.1 + density::checkbox_dy().max(0) + 3);
    require(accent != BG, "checked box should be drawn")?;
    let lit = (24..300).any(|x| px(&pixels, x, 28) != BG);
    require(lit, "title text should be drawn")?;
    println!("PASS window loop painted ({w}x{h}): background, text and check box");

    // 2. Row density
    let rows_normal = density::row_h();
    density::set_compact(true);
    let rows_compact = density::row_h();
    density::set_compact(false);
    require(
        rows_compact < rows_normal,
        "compact rows should be lower than normal rows",
    )?;
    println!("PASS row density: {rows_normal} px normal, {rows_compact} px compact");

    // 3. Dark Fluent menu offscreen render
    let rendered = flyout_menu::render_offscreen(&menu(), None).ok_or("the menu did not render")?;
    let bg = rendered.pixels()[(2 * rendered.width + 2) as usize] & 0x00ff_ffff;
    require(
        bg == flyout_menu::BG && rendered.width >= 160 && rendered.height > 90,
        &format!(
            "unexpected menu: {}x{} bg #{bg:06x}",
            rendered.width, rendered.height
        ),
    )?;
    println!(
        "PASS dark Fluent menu: {}x{}, surface #{bg:06x}",
        rendered.width, rendered.height
    );

    // 4. Generic hover animation engine + 60 Hz timer idle-stop
    let (hx, hy) = (r0.0 + 180, (r0.1 + r0.3) / 2);
    let before_px = px(&pixels, r0.2 - 12, hy);
    // SAFETY: sends mouse-move and hover-timer messages only to our own hidden window.
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(pack_pt(hx, hy)));
    }
    require(win.hover_timer_active(), "hover timer should start on move")?;
    for _ in 0..8 {
        std::thread::sleep(Duration::from_millis(16));
        // SAFETY: advances our own hover timer handler.
        unsafe {
            SendMessageW(hwnd, WM_TIMER, Some(WPARAM(HOVER_TIMER)), Some(LPARAM(0)));
        }
    }
    let alpha = win.hover_alpha(GalleryTarget::Row(0));
    let (_, _, lit_pixels) = win.paint_and_snapshot();
    let after_px = px(&lit_pixels, r0.2 - 12, hy);
    require(
        alpha > 0.9,
        &format!("hover alpha should settle near 1.0, got {alpha}"),
    )?;
    require(
        after_px != before_px,
        "hovered row background should brighten",
    )?;
    // Leave and settle back to 0% idle CPU.
    // SAFETY: sends WM_MOUSELEAVE and timer ticks only to our own hidden window.
    unsafe {
        SendMessageW(hwnd, WM_MOUSELEAVE, Some(WPARAM(0)), Some(LPARAM(0)));
    }
    for _ in 0..14 {
        std::thread::sleep(Duration::from_millis(16));
        // SAFETY: advances our own hover fade-out timer.
        unsafe {
            SendMessageW(hwnd, WM_TIMER, Some(WPARAM(HOVER_TIMER)), Some(LPARAM(0)));
        }
    }
    require(!win.hover_timer_active(), "hover timer must stop when idle")?;
    println!(
        "PASS hover engine: faded in (alpha {alpha:.2}, #{before_px:06x} -> #{after_px:06x}) and stopped timer at idle"
    );

    // 5. Dark Fluent dwell tooltip
    tooltip::force_for_test(true);
    // SAFETY: triggers hover dwell and fires the tooltip timer on our own hidden window.
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(pack_pt(hx, hy)));
        SendMessageW(hwnd, WM_TIMER, Some(WPARAM(TOOLTIP_TIMER)), Some(LPARAM(0)));
    }
    let tip = win.tooltip_showing();
    tooltip::force_for_test(false);
    let (tip_text, tip_size) = tip.ok_or("tooltip popup did not open")?;
    require(
        tip_text == TIPS[0] && tip_size.1 == tooltip::CHROME_TIP_H,
        &format!("unexpected tooltip: {tip_text:?} {tip_size:?}"),
    )?;
    println!(
        "PASS dwell tooltip: {}x{}, text {:?}",
        tip_size.0, tip_size.1, tip_text
    );

    // 6. UI Automation provider via WM_GETOBJECT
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
    let first_node = UIA_PROVIDER
        .describe(hwnd, kids[0])
        .ok_or("missing UIA child 0")?;
    require(
        uia_res.0 != 0 && kids.len() == 3 && first_node.name == LABELS[0],
        &format!(
            "unexpected UIA response: lresult={}, kids={}",
            uia_res.0,
            kids.len()
        ),
    )?;
    println!(
        "PASS UI Automation: WM_GETOBJECT non-zero, {} checkbox children ({:?})",
        kids.len(),
        first_node.name
    );

    // 7. Single-instance handoff from a real child process
    let payload = "kit-handoff-ok";
    let (code, took) = send_via_child(payload)?;
    let received = win.with_handler(|h| h.last_payload.clone());
    require(
        code == Some(0) && received == payload,
        &format!("single-instance failed: exit={code:?}, received={received:?}"),
    )?;
    println!("PASS single-instance: child exited 0 in {took:?}, received {received:?}");

    // 8. Atomic locked settings persistence
    win.with_handler(|h| {
        h.toggle(hwnd, 1);
        if let Some(saver) = &h.saver {
            saver.flush_save(h.snapshot_settings(app::window_placement(hwnd)));
        }
    });
    let reloaded: GallerySettings = settings::load_json_or_default(&settings_path);
    require(
        reloaded.checked == [true, true, true] && reloaded.window.is_some(),
        &format!("reloaded settings mismatch: {reloaded:?}"),
    )?;
    println!(
        "PASS settings persistence: reloaded checked={:?}, window={:?}",
        reloaded.checked, reloaded.window
    );

    win.destroy();
    let _ = std::fs::remove_dir_all(&temp_dir);
    Ok(())
}

/// Writes `canvas` as a PNG (the canvas holds `0x00RRGGBB` pixels, top row first).
fn save_png(canvas: &Canvas, path: &str) -> R<()> {
    let mut rgb = Vec::with_capacity(canvas.pixels().len() * 3);
    for p in canvas.pixels() {
        rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, canvas.width as u32, canvas.height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&rgb)?;
    Ok(())
}

/// `--render out.png`: the window as it paints, with the menu composed next to it.
fn render(path: &str) -> R<()> {
    let win = AppWindow::create(
        build_config(None, false),
        GalleryHandler::new(&GallerySettings::default(), None),
    )?;
    let (w, h, pixels) = win.paint_and_snapshot();
    win.destroy();
    let mut canvas = Canvas::new(w, h)?;
    canvas.pixels_mut().copy_from_slice(&pixels);
    let menu_canvas =
        flyout_menu::render_offscreen(&menu(), None).ok_or("the menu did not render")?;
    let (ox, oy) = (440, 90);
    for y in 0..menu_canvas.height {
        for x in 0..menu_canvas.width {
            let (dx, dy) = (ox + x, oy + y);
            if dx < canvas.width && dy < canvas.height {
                let i = (dy * canvas.width + dx) as usize;
                canvas.pixels_mut()[i] = menu_canvas.pixels()[(y * menu_canvas.width + x) as usize];
            }
        }
    }
    save_png(&canvas, path)?;
    println!("wrote {path}");
    Ok(())
}

fn run_window(settings_override: Option<&Path>) -> R<()> {
    let path = settings::resolve_path(
        settings_override,
        "REFORGE_GALLERY_SETTINGS",
        "gallery.json",
    );
    let loaded: GallerySettings = path
        .as_deref()
        .map(settings::load_json_or_default)
        .unwrap_or_default();
    let saver = path.map(|p| AsyncSaver::start_json("gallery-save", p));
    let win = AppWindow::create(
        build_config(loaded.window, true),
        GalleryHandler::new(&loaded, saver),
    )?;
    win.run();
    Ok(())
}

pub fn run(args: &[String]) -> R<()> {
    app::init_com();
    if let Some(i) = args.iter().position(|a| a == "--send") {
        let payload = args.get(i + 1).map(String::as_str).unwrap_or("");
        return if single::forward(CLASS_NAME, SINGLE_MAGIC, payload) {
            Ok(())
        } else {
            Err("no running ReforgeGallery window accepted the handoff".into())
        };
    }
    if let Some(i) = args.iter().position(|a| a == "--render") {
        reforge_kit::diagnostic::diagnostic_mode();
        render(args.get(i + 1).ok_or("--render needs a file name")?)
    } else if args.iter().any(|a| a == "--selftest") {
        reforge_kit::diagnostic::diagnostic_mode();
        selftest()
    } else {
        if single::forward(CLASS_NAME, SINGLE_MAGIC, "") {
            return Ok(());
        }
        let settings_override = args
            .iter()
            .position(|a| a == "--settings")
            .and_then(|i| args.get(i + 1))
            .map(PathBuf::from);
        run_window(settings_override.as_deref())
    }
}
