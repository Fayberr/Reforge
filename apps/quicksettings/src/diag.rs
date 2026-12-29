//! Hidden-desktop diagnostics: `--selftest`, `--bench` and `--render-previews`. Every window made
//! here runs in dry-run mode, so no system setting is changed.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufRead, BufWriter, Write},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use reforge_kit::{
    app::{self, AppWindow, HOVER_TIMER},
    single,
    tooltip::{self, TIMER as TOOLTIP_TIMER},
    uia,
};
use reforge_win::quick_settings::{self, BluetoothDeviceInfo, NetKind, QuickSettingsSnapshot};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    UI::{
        Controls::WM_MOUSELEAVE,
        Input::KeyboardAndMouse::{VK_ESCAPE, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_TAB},
        WindowsAndMessaging::*,
    },
};

use crate::{
    audio_policy,
    state::{
        BrightnessState, HitTarget, Page, QsSettings, SideEffect, TileId, flyout_rect, tile_caption,
    },
    theme::QsTheme,
    window::{
        CLASS_NAME, Options, QsHandler, R, SINGLE_MAGIC, WM_QUERY_PAINTS, build_config,
        find_window, primary_work_area, set_stock_border, sync_uia_mirror, uia_count,
    },
};

type Win = AppWindow<QsHandler>;

const DRY: Options = Options {
    dry_run: true,
    keep_open: true,
    resident: false,
};

pub(crate) fn run(args: &[String]) -> Option<R<()>> {
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let previews = args
        .iter()
        .position(|a| a == "--render-previews")
        .and_then(|i| args.get(i + 1));
    if !(has("--bench-one") || has("--bench") || has("--selftest") || previews.is_some()) {
        return None;
    }
    reforge_kit::diagnostic::diagnostic_mode();
    Some(if has("--bench-one") {
        bench_one()
    } else if has("--bench") {
        bench()
    } else if has("--selftest") {
        selftest()
    } else {
        render_previews(Path::new(previews.map_or("previews", String::as_str)))
    })
}

fn dry_window(snapshot: QuickSettingsSnapshot, visible: bool) -> R<Win> {
    let win = AppWindow::create(
        build_config(visible),
        QsHandler::new(snapshot, QsSettings::default(), DRY, None),
    )?;
    set_stock_border(win.hwnd());
    Ok(win)
}

fn save_canvas_png(pixels: &[u32], width: i32, height: i32, out_path: &Path) -> R<()> {
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let file = File::create(out_path)?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    let mut rgb = Vec::with_capacity(pixels.len() * 3);
    for &p in pixels {
        rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
    }
    writer.write_image_data(&rgb)?;
    Ok(())
}

fn wait_for_brightness(win: &Win, timeout: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        app::pump_messages();
        if win.with_handler(|h| h.brightness_done) {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

fn require(cond: bool, msg: &str) -> R<()> {
    if cond { Ok(()) } else { Err(msg.into()) }
}

fn point(x: i32, y: i32) -> LPARAM {
    LPARAM(((y as isize) << 16) | (x as isize & 0xffff))
}

fn send(hwnd: HWND, msg: u32, wp: usize, lp: LPARAM) -> isize {
    // SAFETY: synthetic input and queries aimed only at our own hidden-desktop window.
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wp)), Some(lp)).0 }
}

fn click_at(hwnd: HWND, x: i32, y: i32) {
    send(hwnd, WM_LBUTTONDOWN, 1, point(x, y));
    send(hwnd, WM_LBUTTONUP, 0, point(x, y));
}

fn press(hwnd: HWND, vk: u16) {
    send(hwnd, WM_KEYDOWN, vk as usize, LPARAM(0));
}

/// Click the center of a control of the current view.
fn click(win: &Win, target: HitTarget) -> R<()> {
    let r = win
        .with_handler(|h| h.state.target_rect(target))
        .ok_or_else(|| format!("{target:?} is not on this view"))?;
    click_at(win.hwnd(), (r.0 + r.2) / 2, (r.1 + r.3) / 2);
    Ok(())
}

fn page(win: &Win) -> (Page, u8) {
    win.with_handler(|h| (h.state.page, h.state.main_page))
}

fn reset(win: &Win) {
    win.with_handler(|h| {
        h.state.reset_view();
        h.state.focus = None;
        sync_uia_mirror(&h.state);
    });
}

fn pixel(px: &[u32], x: i32, y: i32) -> u32 {
    px[(y * QsTheme::FLYOUT_W + x) as usize] & 0x00ff_ffff
}

fn default_audio(snap: &QuickSettingsSnapshot) -> (String, u8, bool) {
    let id = snap
        .audio
        .devices
        .iter()
        .find(|d| d.is_default)
        .map(|d| d.id.clone())
        .unwrap_or_default();
    (id, snap.audio.volume_pct, snap.audio.muted)
}

struct Checks(u32);

impl Checks {
    fn pass(&mut self, text: String) {
        self.0 += 1;
        println!("PASS {:02} {text}", self.0);
    }
}

fn selftest() -> R<()> {
    let mut checks = Checks(0);
    let t0 = Instant::now();
    let snap = quick_settings::query_snapshot();
    let snap_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let (work, monitor_bottom) = primary_work_area();
    require(work.2 > work.0 && work.3 > work.1, "invalid work area")?;
    let real_before = default_audio(&snap);
    checks.pass(format!("read-only snapshot query ({snap_ms:.2} ms)"));

    let win = dry_window(snap.clone(), false)?;
    let hwnd = win.hwnd();

    // Window styles, size and the stock anchor.
    // SAFETY: read-only style and rect inspection on our own test window.
    let (style, ex_style, rect) = unsafe {
        let mut r = RECT::default();
        let _ = GetWindowRect(hwnd, &mut r);
        (
            GetWindowLongW(hwnd, GWL_STYLE) as u32,
            GetWindowLongW(hwnd, GWL_EXSTYLE) as u32,
            r,
        )
    };
    require(
        (style & WS_POPUP.0) != 0
            && (ex_style & WS_EX_TOOLWINDOW.0) != 0
            && (ex_style & WS_EX_TOPMOST.0) != 0,
        &format!("unexpected flyout styles: style={style:#x} ex={ex_style:#x}"),
    )?;
    let want = flyout_rect(work, monitor_bottom);
    require(
        (rect.left, rect.top, rect.right, rect.bottom) == want,
        &format!("flyout rect {rect:?}, expected {want:?}"),
    )?;
    checks.pass(format!(
        "popup flyout 360x335 at {want:?} (work area {work:?}, monitor bottom {monitor_bottom})"
    ));

    // Page 1 palette, sampled where the stock capture was.
    let (w, h, px) = win.paint_and_snapshot();
    require((w, h) == (360, 335), "canvas is not 360x335")?;
    for (x, y, want) in [
        (12, 200, QsTheme::SURFACE_BG),
        (180, 213, QsTheme::GRID_DIVIDER),
        (100, 286, QsTheme::FOOTER_DIVIDER),
        (100, 320, QsTheme::FOOTER_BG),
        (180, 0, QsTheme::OUTER_BORDER),
        (0, 150, QsTheme::OUTER_BORDER),
    ] {
        let got = pixel(&px, x, y);
        require(
            got == want,
            &format!("pixel ({x},{y}) is {got:06x}, expected {want:06x}"),
        )?;
    }
    for x in [34, 142, 250] {
        for y in [33, 129] {
            let got = pixel(&px, x, y);
            require(
                got == QsTheme::ACCENT || got == QsTheme::TILE_BG,
                &format!("tile pixel ({x},{y}) is {got:06x}"),
            )?;
        }
    }
    let captions: Vec<String> = win.with_handler(|h| {
        h.state
            .layout()
            .tiles
            .iter()
            .map(|t| tile_caption(t.id, &h.state.snapshot))
            .collect()
    });
    checks.pass(format!("page 1 geometry and palette, tiles {captions:?}"));

    require(
        wait_for_brightness(&win, Duration::from_millis(3000)),
        "DDC/CI brightness probe timed out",
    )?;
    let brightness = win.with_handler(|h| h.state.brightness);
    checks.pass(format!("async DDC/CI brightness probe: {brightness:?}"));

    // Pagination: chevrons, dots, wheel and keys.
    reset(&win);
    click(&win, HitTarget::PagerDown)?;
    require(
        page(&win) == (Page::Main, 1),
        "down chevron did not open page 2",
    )?;
    let (_, _, px2) = win.paint_and_snapshot();
    require(px2 != px, "page 2 looks like page 1")?;
    click(&win, HitTarget::PagerUp)?;
    require(page(&win) == (Page::Main, 0), "up chevron did not return")?;
    let wheel = |delta: i16| {
        send(
            hwnd,
            WM_MOUSEWHEEL,
            (delta as u16 as usize) << 16,
            LPARAM(0),
        )
    };
    wheel(-120);
    require(
        page(&win) == (Page::Main, 1),
        "wheel down did not open page 2",
    )?;
    wheel(120);
    require(page(&win) == (Page::Main, 0), "wheel up did not return")?;
    wheel(-40);
    wheel(-40);
    require(
        page(&win) == (Page::Main, 0),
        "partial wheel deltas flipped early",
    )?;
    wheel(-40);
    require(
        page(&win) == (Page::Main, 1),
        "summed wheel deltas did not flip",
    )?;
    press(hwnd, VK_PRIOR.0);
    require(page(&win) == (Page::Main, 0), "PageUp did not return")?;
    press(hwnd, VK_NEXT.0);
    require(
        page(&win) == (Page::Main, 1),
        "PageDown did not open page 2",
    )?;
    click(&win, HitTarget::PagerDot(0))?;
    require(page(&win) == (Page::Main, 0), "first dot did not return")?;
    checks.pass("page 1 <-> page 2 by chevrons, dots, wheel and PageUp/PageDown".to_string());

    // DDC/CI brightness slider on page 2 (dry run: no monitor write).
    reset(&win);
    win.with_handler(|h| {
        h.state.set_main_page(1);
    });
    if let BrightnessState::Available(original) = brightness {
        let track = win
            .with_handler(|h| h.state.layout().brightness_slider)
            .ok_or("no brightness slider on page 2")?
            .track;
        let y = (track.1 + track.3) / 2;
        send(hwnd, WM_LBUTTONDOWN, 1, point(179, y));
        send(hwnd, WM_MOUSEMOVE, 1, point(track.0, y));
        send(hwnd, WM_LBUTTONUP, 0, point(track.0, y));
        let (state, effect) = win.with_handler(|h| (h.state.brightness, h.last_effect.clone()));
        require(
            state == BrightnessState::Available(0) && effect == SideEffect::SetBrightness(0),
            &format!("dry-run brightness drag: {state:?} {effect:?}"),
        )?;
        win.with_handler(|h| h.state.apply_brightness_probe(Some(original)));
        checks.pass("page 2 brightness slider drags in memory only".to_string());
    } else {
        checks
            .pass("page 2 brightness slider: monitor reports no DDC/CI, drag skipped".to_string());
    }

    // All six subpages are reachable from their controls and paint; Escape goes back.
    for (main_page, target, sub) in [
        (0, HitTarget::VolumeChevron, Page::Audio),
        (0, HitTarget::TileChevron(TileId::Network), Page::Network),
        (
            0,
            HitTarget::TileChevron(TileId::Bluetooth),
            Page::Bluetooth,
        ),
        (
            0,
            HitTarget::TileMain(TileId::Accessibility),
            Page::Accessibility,
        ),
        (1, HitTarget::TileChevron(TileId::Power), Page::Power),
        (1, HitTarget::TileChevron(TileId::Project), Page::Project),
    ] {
        reset(&win);
        win.with_handler(|h| {
            h.state.set_main_page(main_page);
        });
        click(&win, target)?;
        require(
            page(&win).0 == sub,
            &format!("{target:?} did not open {sub:?}"),
        )?;
        let (_, _, sp) = win.paint_and_snapshot();
        require(
            pixel(&sp, 180, QsTheme::SUB_HEADER_H) == QsTheme::DIVIDER
                && pixel(&sp, 100, 330) == QsTheme::FOOTER_BG,
            &format!("subpage {sub:?} chrome missing"),
        )?;
        press(hwnd, VK_ESCAPE.0);
        require(page(&win).0 == Page::Main, "Escape did not return to Main")?;
    }
    checks
        .pass("Audio, Network, Bluetooth, Access, Power and Project subpages, Escape back".into());

    // Volume slider and mute in dry run.
    reset(&win);
    let track = win.with_handler(|h| h.state.layout().volume_slider.track);
    let y = (track.1 + track.3) / 2;
    send(hwnd, WM_LBUTTONDOWN, 1, point(179, y));
    send(hwnd, WM_MOUSEMOVE, 1, point(track.0, y));
    send(hwnd, WM_LBUTTONUP, 0, point(track.0, y));
    let dragged = win.with_handler(|h| h.state.snapshot.audio.volume_pct);
    require(dragged == 0, &format!("dry-run drag ended at {dragged}"))?;
    let muted = win.with_handler(|h| h.state.snapshot.audio.muted);
    click(&win, HitTarget::VolumeMute)?;
    require(
        win.with_handler(|h| h.state.snapshot.audio.muted) != muted,
        "dry-run mute did not flip",
    )?;
    win.with_handler(|h| h.state.snapshot.audio = snap.audio.clone());
    checks.pass("volume drag and mute change the UI only".to_string());

    // Default output device: selecting in dry run must not reach Windows.
    reset(&win);
    click(&win, HitTarget::VolumeChevron)?;
    let other = snap.audio.devices.iter().position(|d| !d.is_default);
    if let Some(i) = other {
        click(&win, HitTarget::AudioDevice(i))?;
        let (effect, selected) = win.with_handler(|h| {
            (
                h.last_effect.clone(),
                h.state.snapshot.audio.devices[i].is_default,
            )
        });
        require(
            selected && effect == SideEffect::SetDefaultAudio(snap.audio.devices[i].id.clone()),
            &format!("device click: selected={selected} effect={effect:?}"),
        )?;
        let now = default_audio(&quick_settings::query_snapshot());
        require(now.0 == real_before.0, "the real default device changed")?;
        checks.pass(format!(
            "device click selects in place among {} endpoints, real default unchanged",
            snap.audio.devices.len()
        ));
    } else {
        checks.pass("only one output endpoint: device selection not exercised".to_string());
    }
    win.with_handler(|h| h.state.snapshot.audio = snap.audio.clone());

    audio_policy::probe()?;
    checks.pass("IPolicyConfig COM interface is available (queried only, no call)".to_string());

    // Tiles that hand off to Windows.
    for (target, expected) in [
        (
            TileId::Airplane,
            SideEffect::OpenSettings("ms-settings:network-airplanemode"),
        ),
        (TileId::LiveCaptions, SideEffect::LaunchLiveCaptions),
        (
            TileId::NightLight,
            SideEffect::OpenSettings("ms-settings:nightlight"),
        ),
    ] {
        reset(&win);
        click(&win, HitTarget::TileMain(target))?;
        let effect = win.with_handler(|h| h.last_effect.clone());
        require(
            effect == expected && page(&win) == (Page::Main, 0),
            &format!("{target:?}: {effect:?}"),
        )?;
    }
    checks.pass("Flugzeugmodus, Liveuntertitel and Nachtmodus request their targets".to_string());

    // Keyboard focus ring (hidden on open, shown on keyboard nav, hidden on mouse move/click).
    win.with_handler(|h| h.state.reset_view());
    let (_, _, no_initial_ring) = win.paint_and_snapshot();
    require(
        pixel(&no_initial_ring, 21, 47) != QsTheme::FOCUS_RING
            && win.with_handler(|h| !h.state.keyboard_focus_visible),
        "focus ring must stay hidden after initial open",
    )?;
    press(hwnd, VK_TAB.0);
    let (_, _, tab_ring) = win.paint_and_snapshot();
    require(
        win.with_handler(|h| {
            h.state.keyboard_focus_visible
                && h.state.focus == Some(HitTarget::TileChevron(TileId::Network))
        }) && pixel(&tab_ring, 122, 47) == QsTheme::FOCUS_RING,
        "Tab did not reveal focus ring on network chevron",
    )?;
    send(hwnd, WM_MOUSEMOVE, 0, point(180, 200));
    let (_, _, hover_no_ring) = win.paint_and_snapshot();
    require(
        win.with_handler(|h| !h.state.keyboard_focus_visible)
            && pixel(&hover_no_ring, 122, 47) != QsTheme::FOCUS_RING,
        "mouse move did not hide the focus ring",
    )?;
    press(hwnd, VK_RETURN.0);
    require(
        page(&win).0 == Page::Network,
        "Tab + Enter did not open Network",
    )?;
    press(hwnd, VK_ESCAPE.0);
    win.with_handler(|h| h.state.focus = Some(HitTarget::VolumeSlider));
    let before = win.with_handler(|h| h.state.snapshot.audio.volume_pct);
    press(hwnd, VK_RIGHT.0);
    let after = win.with_handler(|h| h.state.snapshot.audio.volume_pct);
    require(
        after == before.saturating_add(2).min(100)
            && win.with_handler(|h| h.state.keyboard_focus_visible),
        &format!("arrow key: {before} -> {after}"),
    )?;
    click_at(hwnd, 4, 200);
    let (_, _, no_ring) = win.paint_and_snapshot();
    require(
        pixel(&no_ring, 21, 47) != QsTheme::FOCUS_RING
            && win.with_handler(|h| !h.state.keyboard_focus_visible),
        "pointer click did not hide the focus ring",
    )?;
    win.with_handler(|h| h.state.snapshot.audio = snap.audio.clone());
    checks.pass("focus ring hidden on open, Tab/arrows show, move/click hide".into());

    // Hover fade and idle timer.
    reset(&win);
    let target = HitTarget::TileMain(TileId::Network);
    send(hwnd, WM_MOUSEMOVE, 0, point(40, 40));
    require(win.hover_timer_active(), "hover timer did not start")?;
    for _ in 0..40 {
        thread::sleep(Duration::from_millis(16));
        send(hwnd, WM_TIMER, HOVER_TIMER, LPARAM(0));
        if win.hover_alpha(target) > 0.99 {
            break;
        }
    }
    let alpha = win.hover_alpha(target);
    require(alpha > 0.9, &format!("hover alpha stayed at {alpha}"))?;
    send(hwnd, WM_MOUSELEAVE, 0, LPARAM(0));
    for _ in 0..50 {
        thread::sleep(Duration::from_millis(16));
        send(hwnd, WM_TIMER, HOVER_TIMER, LPARAM(0));
        if !win.hover_timer_active() {
            break;
        }
    }
    require(!win.hover_timer_active(), "hover timer kept running")?;
    checks.pass(format!(
        "hover fade (alpha {alpha:.2}), timer stops at idle"
    ));

    let gear = win.with_handler(|h| h.state.layout().footer_settings);
    tooltip::force_for_test(true);
    send(
        hwnd,
        WM_MOUSEMOVE,
        0,
        point((gear.0 + gear.2) / 2, (gear.1 + gear.3) / 2),
    );
    send(hwnd, WM_TIMER, TOOLTIP_TIMER, LPARAM(0));
    let tip = win.tooltip_showing();
    tooltip::force_for_test(false);
    let (tip_text, (tw, th)) = tip.ok_or("no tooltip on the gear")?;
    require(
        tip_text.contains("Windows-Einstellungen"),
        &format!("unexpected tooltip {tip_text:?}"),
    )?;
    send(hwnd, WM_MOUSELEAVE, 0, LPARAM(0));
    checks.pass(format!("dwell tooltip {tw}x{th} {tip_text:?}"));

    let object = send(
        hwnd,
        WM_GETOBJECT,
        0,
        LPARAM(uia::UIA_ROOT_OBJECT_ID as isize),
    );
    let controls = uia_count();
    require(
        object != 0 && controls >= 13,
        &format!("UIA failed: result={object} controls={controls}"),
    )?;
    checks.pass(format!("UI Automation root and {controls} controls"));

    // Edge checks: rapid Page 1 <-> Page 2 flips, all 6 subpage open/back via Esc,
    // and slider boundary clamping to 0% / 100%.
    reset(&win);
    for step in 0..20u8 {
        let down = step % 2 == 0;
        let expected = if down { 1 } else { 0 };
        win.with_handler(|h| {
            let _ = h.state.flip_main_page(down);
        });
        require(
            page(&win) == (Page::Main, expected),
            &format!("rapid page flip {step} gave {:?}", page(&win)),
        )?;
    }
    let _ = win.paint_and_snapshot();
    checks.pass("rapid Page 1 <-> Page 2 flip (20x) stays consistent".into());

    for sub in [
        Page::Audio,
        Page::Network,
        Page::Bluetooth,
        Page::Project,
        Page::Power,
        Page::Accessibility,
    ] {
        win.with_handler(|h| {
            h.state.set_page(sub);
            h.state.focus = None;
        });
        require(
            page(&win).0 == sub,
            &format!("failed to enter subpage {sub:?}"),
        )?;
        let _ = win.paint_and_snapshot();
        press(hwnd, VK_ESCAPE.0);
        require(
            page(&win).0 == Page::Main,
            &format!("Esc did not exit {sub:?} back to Main"),
        )?;
    }
    checks.pass("all 6 subpages open, paint, and exit via Esc".into());

    let track = win.with_handler(|h| h.state.layout().volume_slider.track);
    let cy = (track.1 + track.3) / 2;
    send(hwnd, WM_LBUTTONDOWN, 1, point(track.0 + 4, cy));
    send(hwnd, WM_MOUSEMOVE, 1, point(-50, cy));
    send(hwnd, WM_LBUTTONUP, 0, point(-50, cy));
    let low_pct = win.with_handler(|h| h.state.snapshot.audio.volume_pct);
    require(low_pct == 0, &format!("slider low clamp gave {low_pct}"))?;
    send(hwnd, WM_LBUTTONDOWN, 1, point(track.2 - 4, cy));
    send(hwnd, WM_MOUSEMOVE, 1, point(500, cy));
    send(hwnd, WM_LBUTTONUP, 0, point(500, cy));
    let high_pct = win.with_handler(|h| h.state.snapshot.audio.volume_pct);
    require(
        high_pct == 100,
        &format!("slider high clamp gave {high_pct}"),
    )?;
    win.with_handler(|h| h.state.snapshot.audio = snap.audio.clone());
    checks.pass("slider drag clamps cleanly at 0% and 100%".into());

    require(
        win.with_handler(|h| h.live_effects) == 0,
        "a side effect reached Windows in dry run",
    )?;
    let real_after = default_audio(&quick_settings::query_snapshot());
    require(
        real_after == real_before,
        &format!("system audio state changed: {real_before:?} -> {real_after:?}"),
    )?;
    checks.pass("dry run: 0 live effects, default device, volume and mute unchanged".to_string());

    // Cross-process toggle closes a normal flyout.
    let exe = std::env::current_exe()?;
    let child = Command::new(&exe).arg("--toggle").spawn()?;
    wait_child(child, "--toggle")?;
    for _ in 0..40 {
        app::pump_messages();
        // SAFETY: read-only liveness query on our own window handle.
        if unsafe { !IsWindow(Some(hwnd)).as_bool() } {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    // SAFETY: read-only liveness query on our own window handle.
    let alive = unsafe { IsWindow(Some(hwnd)).as_bool() };
    require(!alive, "flyout survived --toggle")?;
    checks.pass("second process --toggle closes the flyout".to_string());

    // Resident mode: hidden until toggled, 5 consecutive wake/hide cycles for latency stability.
    let resident = Resident::start()?;
    require(!visible(resident.hwnd), "resident window started visible")?;
    let mut wakes = Vec::with_capacity(5);
    for i in 0..5 {
        let ms = resident.wake()?;
        require(visible(resident.hwnd), &format!("wake {i} did not show"))?;
        wakes.push(ms);
        if i < 4 {
            resident.hide()?;
        }
    }
    resident.quit()?;
    checks.pass(format!(
        "resident: hidden start, 5x wake/hide stable ({}), quit",
        summary(&wakes)
    ));

    println!("SELFTEST OK {} checks", checks.0);
    Ok(())
}

fn wait_child(mut child: Child, what: &str) -> R<()> {
    let start = Instant::now();
    loop {
        app::pump_messages();
        if let Some(status) = child.try_wait()? {
            return require(status.success(), &format!("{what} exited with {status}"));
        }
        if start.elapsed() > Duration::from_secs(5) {
            let _ = child.kill();
            return Err(format!("timed out waiting for {what}").into());
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn visible(hwnd: HWND) -> bool {
    // SAFETY: read-only visibility query on our test child's window.
    unsafe { IsWindowVisible(hwnd).as_bool() }
}

fn paints(hwnd: HWND) -> isize {
    let mut result = 0usize;
    // SAFETY: scalar query with a timeout to our test child's window.
    unsafe {
        let _ = SendMessageTimeoutW(
            hwnd,
            WM_QUERY_PAINTS,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            1000,
            Some(&mut result),
        );
    }
    result as isize
}

/// A `--resident --dry-run` child process. Killed on drop if a check failed before `quit`.
struct Resident {
    child: Option<Child>,
    hwnd: HWND,
}

impl Resident {
    fn start() -> R<Self> {
        require(find_window().is_none(), "a flyout window is already open")?;
        let child = Command::new(std::env::current_exe()?)
            .args(["--resident", "--dry-run", "--keep-open"])
            .stdout(Stdio::null())
            .spawn()?;
        let mut resident = Self {
            child: Some(child),
            hwnd: HWND::default(),
        };
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(8) {
            if let Some(hwnd) = find_window()
                && paints(hwnd) >= 1
            {
                resident.hwnd = hwnd;
                // Let the warm-up probes finish.
                thread::sleep(Duration::from_millis(700));
                return Ok(resident);
            }
            thread::sleep(Duration::from_millis(10));
        }
        Err("resident child did not come up".into())
    }

    fn pid(&self) -> u32 {
        self.child.as_ref().map_or(0, Child::id)
    }

    /// Send `toggle` and wait for the first frame painted after it, in milliseconds.
    fn wake(&self) -> R<f64> {
        let before = paints(self.hwnd);
        let t0 = Instant::now();
        require(
            single::forward(CLASS_NAME, SINGLE_MAGIC, "toggle"),
            "resident did not accept toggle",
        )?;
        self.wait_paint(before, t0)
    }

    /// The same through a new `--toggle` process, as a hotkey launcher would do it.
    fn wake_by_process(&self) -> R<f64> {
        let before = paints(self.hwnd);
        let t0 = Instant::now();
        let child = Command::new(std::env::current_exe()?)
            .arg("--toggle")
            .spawn()?;
        let ms = self.wait_paint(before, t0)?;
        wait_child(child, "--toggle")?;
        Ok(ms)
    }

    fn wait_paint(&self, before: isize, t0: Instant) -> R<f64> {
        while t0.elapsed() < Duration::from_secs(3) {
            if paints(self.hwnd) > before {
                return Ok(t0.elapsed().as_secs_f64() * 1000.0);
            }
            thread::yield_now();
        }
        Err("no frame after toggle".into())
    }

    fn hide(&self) -> R<()> {
        require(
            single::forward(CLASS_NAME, SINGLE_MAGIC, "toggle"),
            "resident did not accept toggle",
        )?;
        require(!visible(self.hwnd), "toggle did not hide the resident")?;
        thread::sleep(Duration::from_millis(400));
        Ok(())
    }

    fn quit(mut self) -> R<()> {
        require(
            single::forward(CLASS_NAME, SINGLE_MAGIC, "quit"),
            "resident did not accept quit",
        )?;
        let child = self.child.take().ok_or("no child")?;
        wait_child(child, "resident quit")
    }
}

impl Drop for Resident {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The state the stock capture was taken in: Wi-Fi unavailable, `Echo Dot-KNM` connected,
/// full volume, night light off, no battery.
fn reference_state(snap: &mut QuickSettingsSnapshot) {
    snap.network.connected = true;
    snap.network.airplane_mode = false;
    snap.network.primary_kind = NetKind::Wifi;
    snap.network.primary_label = "Nicht verfügbar".to_string();
    snap.bluetooth.radio_present = true;
    snap.bluetooth.radio_on = true;
    snap.bluetooth.devices = vec![BluetoothDeviceInfo {
        name: "Echo Dot-KNM".to_string(),
        connected: true,
        remembered: true,
    }];
    snap.audio.volume_pct = 100;
    snap.audio.muted = false;
    snap.display.night_light_on = false;
    snap.power.has_battery = false;
}

fn render_previews(out_dir: &Path) -> R<()> {
    fs::create_dir_all(out_dir)?;
    let snap = quick_settings::query_snapshot();
    let mut reference = snap.clone();
    reference_state(&mut reference);
    let win = dry_window(snap, false)?;
    let arrived = wait_for_brightness(&win, Duration::from_millis(3000));
    println!(
        "brightness probe arrived={arrived} state={:?}",
        win.with_handler(|h| h.state.brightness)
    );

    let shot = |name: &str| -> R<()> {
        let (w, h, pixels) = win.paint_and_snapshot();
        let target = out_dir.join(name);
        save_canvas_png(&pixels, w, h, &target)?;
        println!("wrote {} ({w}x{h})", target.display());
        Ok(())
    };
    shot("qs-v2-main.png")?;
    win.with_handler(|h| {
        h.state.keyboard_focus_visible = true;
    });
    shot("qs-v2-main-kbfocus.png")?;
    win.with_handler(|h| {
        h.state.set_main_page(1);
        h.state.focus = None;
    });
    shot("qs-v2-page2.png")?;
    for (sub, name) in [
        (Page::Audio, "qs-v2-audio.png"),
        (Page::Network, "qs-v2-network.png"),
        (Page::Bluetooth, "qs-v2-bluetooth.png"),
        (Page::Power, "qs-v2-power.png"),
        (Page::Project, "qs-v2-project.png"),
        (Page::Accessibility, "qs-v2-accessibility.png"),
    ] {
        win.with_handler(|h| {
            h.state.set_page(sub);
            h.state.focus = None;
        });
        shot(name)?;
    }
    win.with_handler(|h| {
        h.state.reset_view();
        h.state.keyboard_focus_visible = true;
        h.state.snapshot = reference;
    });
    shot("qs-v2-main-ref.png")?;
    win.destroy();
    Ok(())
}

fn bench_one() -> R<()> {
    let t0 = Instant::now();
    app::init_com();
    let snap = quick_settings::query_snapshot();
    let win = dry_window(snap, true)?;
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

/// Private working set, working set and private bytes in MB, plus the handle count.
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

fn print_memory(label: &str, pid: u32) {
    let (wsp, ws, private, handles) = sample_process_memory(pid);
    println!("{label}: ws_priv={wsp:.2}MB ws={ws:.2}MB priv={private:.2}MB handles={handles}");
}

/// `median (min..max)` of the samples.
fn summary(vals: &[f64]) -> String {
    let mut v = vals.to_vec();
    v.sort_by(f64::total_cmp);
    let (Some(min), Some(max)) = (v.first(), v.last()) else {
        return "n/a".to_string();
    };
    format!("{:.2} ({min:.2}..{max:.2})", v[v.len() / 2])
}

fn bench() -> R<()> {
    let exe = std::env::current_exe()?;
    let runs = 5usize;
    let mut series: [Vec<f64>; 7] = Default::default();

    println!("cold start (new process per run)");
    for i in 1..=runs {
        // Timed from here as well: the child's own clock starts after process load.
        let spawned = Instant::now();
        let mut child = Command::new(&exe)
            .arg("--bench-one")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;

        let mut stdout = std::io::BufReader::new(child.stdout.take().ok_or("no stdout")?);
        let mut line = String::new();
        stdout.read_line(&mut line)?;
        let spawn_ms = spawned.elapsed().as_secs_f64() * 1000.0;
        let mut kv = HashMap::new();
        for tok in line.split_whitespace().skip(1) {
            if let Some((k, v)) = tok.split_once('=') {
                kv.insert(k, v);
            }
        }
        let get = |k: &str| kv.get(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        let pid = get("pid") as u32;

        thread::sleep(Duration::from_millis(300));
        let (wsp, ws, private, handles) = sample_process_memory(pid);
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(b"\n");
        }
        let _ = child.wait();

        let row = [
            get("visible_ms"),
            get("first_frame_ms"),
            wsp,
            ws,
            private,
            f64::from(handles),
            spawn_ms,
        ];
        println!(
            "run {i}/{runs}: spawn_to_first_frame={spawn_ms:.2}ms visible={:.2}ms first_frame={:.2}ms ws_priv={wsp:.2}MB ws={ws:.2}MB priv={private:.2}MB handles={handles}",
            row[0], row[1]
        );
        for (s, v) in series.iter_mut().zip(row) {
            s.push(v);
        }
    }
    for (name, values) in [
        "visible_ms",
        "first_frame_ms",
        "ws_priv_mb",
        "ws_mb",
        "priv_mb",
        "handles",
        "spawn_to_first_frame_ms",
    ]
    .iter()
    .zip(&series)
    {
        println!("COLD median (n={runs}) {name}: {}", summary(values));
    }

    println!("resident wake (--resident --dry-run, hidden before each run)");
    let resident = Resident::start()?;
    print_memory("resident hidden after warm-up", resident.pid());
    let mut direct = Vec::new();
    let mut by_process = Vec::new();
    for i in 1..=runs {
        let a = resident.wake()?;
        resident.hide()?;
        let b = resident.wake_by_process()?;
        resident.hide()?;
        println!("run {i}/{runs}: toggle_message={a:.2}ms toggle_process={b:.2}ms");
        direct.push(a);
        by_process.push(b);
    }
    print_memory("resident hidden after 10 wakes", resident.pid());
    println!(
        "WAKE median (n={runs}) message to painted frame: {}",
        summary(&direct)
    );
    println!(
        "WAKE median (n={runs}) new --toggle process to painted frame: {}",
        summary(&by_process)
    );
    resident.quit()
}
