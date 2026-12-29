//! Standalone read-only Windows 11 taskbar measurement and rendering spike.

mod layout;
#[cfg(windows)]
mod render;
#[cfg(windows)]
mod win;

use layout::spec;
use std::path::PathBuf;

#[derive(Default)]
struct CliArgs {
    render_out: Option<PathBuf>,
    compare_ref: Option<PathBuf>,
    dump_json: bool,
    bench: bool,
    selftest: bool,
    demo_states: bool,
    width: i32,
    height: i32,
}

fn parse_args() -> Result<CliArgs, String> {
    let mut out = CliArgs {
        width: spec::DEFAULT_WIDTH,
        height: spec::HEIGHT,
        ..Default::default()
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--render" => out.render_out = Some(PathBuf::from(next_val(&mut it, "--render")?)),
            "--compare" => out.compare_ref = Some(PathBuf::from(next_val(&mut it, "--compare")?)),
            "--width" => {
                out.width = next_val(&mut it, "--width")?
                    .parse::<i32>()
                    .map_err(|e| format!("invalid --width: {e}"))?;
            }
            "--height" => {
                out.height = next_val(&mut it, "--height")?
                    .parse::<i32>()
                    .map_err(|e| format!("invalid --height: {e}"))?;
            }
            "--dump-json" => out.dump_json = true,
            "--bench" => out.bench = true,
            "--selftest" => out.selftest = true,
            "--demo-states" => out.demo_states = true,
            "--help" | "-h" => {
                println!(
                    "reforge-taskbar-spike [--render out.png] [--compare ref.png] [--bench] [--selftest] [--dump-json] [--demo-states] [--width 2560] [--height 48]"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(out)
}

fn next_val(it: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    it.next().ok_or_else(|| format!("missing value for {flag}"))
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };

    #[cfg(windows)]
    if let Err(e) = run_windows(args) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }

    #[cfg(not(windows))]
    {
        let _ = args;
        let cfg = layout::TaskbarConfig::default();
        let l = layout::compute_layout(&cfg, &[], 64);
        println!(
            "reforge-taskbar-spike (non-Windows host): layout OK, width={}, height={}, tray_left={}",
            l.bar_rect.w, l.bar_rect.h, l.tray.left_edge
        );
    }
}

#[cfg(windows)]
fn run_windows(args: CliArgs) -> Result<(), String> {
    use layout::{
        ButtonKind, Rect, RunState, TaskbarEntry, compute_layout, diff_rgba_region,
        merge_pins_and_windows, write_png,
    };
    use render::TaskbarRenderer;
    use std::time::Instant;

    let shell_info = win::query_shell_tray_info();
    let cfg = win::config_from_shell_info(&shell_info, args.width, args.height);

    let pins = win::enumerate_pinned_shortcuts(true);
    let running = win::enumerate_windows(true);
    let mut apps = merge_pins_and_windows(pins.clone(), running.clone());
    let tray = win::query_tray_data();

    // On an invisible agent desktop there may be no active user window; `--demo-states` applies
    // representative running indicators purely for visual inspection without claiming live focus.
    if args.demo_states && apps.len() >= 5 {
        for (idx, state) in [
            (0usize, RunState::RunningInactive),
            (4usize, RunState::RunningActive),
            (11usize, RunState::RunningInactive),
            (12usize, RunState::RunningInactive),
        ] {
            if let Some(a) = apps.get_mut(idx) {
                a.state = state;
                a.window_count = a.window_count.max(1);
            }
        }
    }

    if args.dump_json {
        let layout = compute_layout(&cfg, &apps, 64);
        let obj = serde_json::json!({
            "shell_tray": {
                "hwnd_found": shell_info.hwnd_found,
                "rect": shell_info.rect,
                "appbar_rect": shell_info.appbar_rect,
                "auto_hide": shell_info.auto_hide,
                "centered": shell_info.centered,
                "show_search_icon": shell_info.show_search_icon,
                "show_task_view": shell_info.show_task_view,
                "show_widgets": shell_info.show_widgets,
                "pinned_dir": shell_info.pinned_dir,
            },
            "tray_data": {
                "time": tray.time_text,
                "date": tray.date_text,
                "lang": tray.input_lang_code,
                "net_connected": tray.net_connected,
                "net_kind": format!("{:?}", tray.net_kind),
                "volume_pct": tray.volume_pct,
                "volume_muted": tray.volume_muted,
            },
            "pin_count": pins.len(),
            "running_window_count": running.len(),
            "merged_item_count": apps.len(),
            "overflow_app_count": layout.overflow_app_count,
            "buttons": layout.buttons.iter().map(|b| serde_json::json!({
                "kind": format!("{:?}", b.kind),
                "x": b.rect.x,
                "y": b.rect.y,
                "w": b.rect.w,
                "h": b.rect.h,
                "state": format!("{:?}", b.state),
                "label": if b.kind == ButtonKind::App {
                    apps.get(b.index).map(|e| e.label.as_str()).unwrap_or("")
                } else {
                    ""
                },
                "has_icon": if b.kind == ButtonKind::App {
                    apps.get(b.index).is_some_and(|e| e.icon.is_some())
                } else {
                    true
                }
            })).collect::<Vec<_>>(),
            "pins": pins.iter().map(|p| serde_json::json!({
                "label": p.label,
                "exe_stem": p.exe_stem,
                "has_icon": p.icon.is_some(),
            })).collect::<Vec<_>>(),
            "running": running.iter().map(|r| serde_json::json!({
                "label": r.label,
                "exe_stem": r.exe_stem,
                "state": format!("{:?}", r.state),
                "has_icon": r.icon.is_some(),
            })).collect::<Vec<_>>(),
            "tray_rects": {
                "chevron": [layout.tray.overflow_chevron.x, layout.tray.overflow_chevron.y, layout.tray.overflow_chevron.w, layout.tray.overflow_chevron.h],
                "input_lang": layout.tray.input_lang.map(|r| [r.x, r.y, r.w, r.h]),
                "quick_settings": [layout.tray.quick_settings.x, layout.tray.quick_settings.y, layout.tray.quick_settings.w, layout.tray.quick_settings.h],
                "clock": [layout.tray.clock.x, layout.tray.clock.y, layout.tray.clock.w, layout.tray.clock.h],
                "bell": [layout.tray.notification_bell.x, layout.tray.notification_bell.y, layout.tray.notification_bell.w, layout.tray.notification_bell.h],
                "show_desktop": [layout.tray.show_desktop.x, layout.tray.show_desktop.y, layout.tray.show_desktop.w, layout.tray.show_desktop.h],
            }
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&obj).map_err(|e| e.to_string())?
        );
    }

    let mut renderer = TaskbarRenderer::new(args.width, args.height)?;
    let layout = renderer.render(&cfg, &apps, &tray);
    let rgba = renderer.to_rgba();

    if let Some(ref out_path) = args.render_out {
        write_png(out_path, args.width as u32, args.height as u32, &rgba)?;
        println!(
            "rendered {}x{} -> {} (pins={}, running={}, merged={}, demo_states={})",
            args.width,
            args.height,
            out_path.display(),
            pins.len(),
            running.len(),
            apps.len(),
            args.demo_states
        );
    }

    if let Some(ref ref_path) = args.compare_ref {
        let ref_rgba = load_png_rgba(ref_path, args.width as u32, args.height as u32)?;
        let full = diff_rgba_region(
            &rgba,
            &ref_rgba,
            args.width as usize,
            args.height as usize,
            Rect::new(0, 0, args.width, args.height),
        );
        let top_line = diff_rgba_region(
            &rgba,
            &ref_rgba,
            args.width as usize,
            args.height as usize,
            Rect::new(0, 0, args.width, 1),
        );
        println!(
            "compare full: gt8={:.2}% ({} px) mae={:.2} | top_border: gt8={:.2}% mae={:.2}",
            full.diff_gt8_pct, full.diff_gt8_px, full.mae, top_line.diff_gt8_pct, top_line.mae
        );
    }

    if args.bench {
        let n = 10usize;
        let mut enum_win_ms = Vec::with_capacity(n);
        let mut enum_pin_ms = Vec::with_capacity(n);
        let mut enum_pin_noicon_ms = Vec::with_capacity(n);
        let mut tray_ms = Vec::with_capacity(n);
        let mut paint_ms = Vec::with_capacity(n);

        // Warmup paint so font/glyph caches are populated like a steady-state frame.
        let _ = renderer.render(&cfg, &apps, &tray);

        for _ in 0..n {
            let t = Instant::now();
            let _ = win::enumerate_windows(false);
            enum_win_ms.push(t.elapsed().as_secs_f64() * 1000.0);

            let t = Instant::now();
            let _ = win::enumerate_pinned_shortcuts(false);
            enum_pin_noicon_ms.push(t.elapsed().as_secs_f64() * 1000.0);

            let t = Instant::now();
            let _ = win::enumerate_pinned_shortcuts(true);
            enum_pin_ms.push(t.elapsed().as_secs_f64() * 1000.0);

            let t = Instant::now();
            let _ = win::query_tray_data();
            tray_ms.push(t.elapsed().as_secs_f64() * 1000.0);

            let t = Instant::now();
            let _ = renderer.render(&cfg, &apps, &tray);
            paint_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }

        print_stat("enum_windows_no_icons", &mut enum_win_ms);
        print_stat("enum_pins_no_icons", &mut enum_pin_noicon_ms);
        print_stat("enum_pins_with_icons", &mut enum_pin_ms);
        print_stat("query_tray_data", &mut tray_ms);
        print_stat("full_paint_2560x48", &mut paint_ms);
    }

    if args.selftest {
        let mut passed = 0usize;
        let mut check = |name: &str, ok: bool, detail: &str| {
            if ok {
                passed += 1;
                println!("PASS {name}: {detail}");
            } else {
                println!("FAIL {name}: {detail}");
            }
        };

        check(
            "canvas_dims",
            renderer.width() == args.width && renderer.height() == args.height,
            &format!("{}x{}", renderer.width(), renderer.height()),
        );
        check(
            "pins_enumerated",
            !pins.is_empty(),
            &format!(
                "count={}, with_icons={}",
                pins.len(),
                pins.iter().filter(|p| p.icon.is_some()).count()
            ),
        );
        check(
            "window_enum_runs",
            running.len() < 1000,
            &format!("count={}", running.len()),
        );
        check(
            "tray_clock_format",
            tray.time_text.len() == 5 && tray.date_text.len() == 10,
            &format!("{} {}", tray.time_text, tray.date_text),
        );
        check(
            "top_border_hairline",
            rgba_rgb_at(&rgba, args.width as usize, 10, 0) == spec::TOP_BORDER,
            &format!("#{:06x}", rgba_rgb_at(&rgba, args.width as usize, 10, 0)),
        );
        check(
            "surface_bg_color",
            rgba_rgb_at(&rgba, args.width as usize, 10, 24) == spec::BG,
            &format!("#{:06x}", rgba_rgb_at(&rgba, args.width as usize, 10, 24)),
        );
        check(
            "buttons_do_not_overlap_tray",
            layout
                .buttons
                .last()
                .is_none_or(|b| b.rect.right() <= layout.tray.left_edge),
            &format!("tray_left={}", layout.tray.left_edge),
        );

        // Verify Start button actually painted blue pixels inside its icon rect.
        let start_rect = layout.buttons[0].icon_rect;
        let blue_px = count_blue_pixels(&rgba, args.width as usize, start_rect);
        check(
            "start_logo_pixels",
            blue_px >= 120,
            &format!("blue_px={blue_px}"),
        );

        // Verify active/inactive indicator pills paint exact colors.
        let synth: Vec<TaskbarEntry> = vec![
            TaskbarEntry {
                id: "s0".into(),
                label: "Active".into(),
                exe_stem: "active".into(),
                state: RunState::RunningActive,
                window_count: 1,
                pinned: true,
                ..Default::default()
            },
            TaskbarEntry {
                id: "s1".into(),
                label: "Inactive".into(),
                exe_stem: "inactive".into(),
                state: RunState::RunningInactive,
                window_count: 1,
                pinned: true,
                ..Default::default()
            },
        ];
        let slayout = renderer.render(&cfg, &synth, &tray);
        let srgba = renderer.to_rgba();
        let active_btn = slayout
            .buttons
            .iter()
            .find(|b| b.state == RunState::RunningActive)
            .unwrap();
        let active_pill = active_btn.pill_rect.unwrap();
        let pill_rgb = rgba_rgb_at(
            &srgba,
            args.width as usize,
            (active_pill.x + active_pill.w / 2) as usize,
            (active_pill.y + 1) as usize,
        );
        check(
            "active_pill_accent",
            pill_rgb == spec::PILL_ACTIVE,
            &format!("#{pill_rgb:06x}"),
        );

        let inactive_btn = slayout
            .buttons
            .iter()
            .find(|b| b.state == RunState::RunningInactive)
            .unwrap();
        let inactive_pill = inactive_btn.pill_rect.unwrap();
        let ipill_rgb = rgba_rgb_at(
            &srgba,
            args.width as usize,
            (inactive_pill.x + inactive_pill.w / 2) as usize,
            (inactive_pill.y + 1) as usize,
        );
        check(
            "inactive_pill_grey",
            ipill_rgb == spec::PILL_INACTIVE,
            &format!("#{ipill_rgb:06x}"),
        );

        // Verify tray clock region contains lit pixels.
        let clock_lit = count_lit_pixels(&srgba, args.width as usize, slayout.tray.clock);
        check(
            "tray_clock_pixels",
            clock_lit >= 60,
            &format!("lit_px={clock_lit}"),
        );

        println!("selftest summary: {passed}/11 passed");
        if passed != 11 {
            return Err(format!("selftest failed: {passed}/11 passed"));
        }
    }

    Ok(())
}

#[cfg(windows)]
fn rgba_rgb_at(rgba: &[u8], stride_px: usize, x: usize, y: usize) -> u32 {
    let idx = (y * stride_px + x) * 4;
    (u32::from(rgba[idx]) << 16) | (u32::from(rgba[idx + 1]) << 8) | u32::from(rgba[idx + 2])
}

#[cfg(windows)]
fn count_blue_pixels(rgba: &[u8], stride_px: usize, r: layout::Rect) -> usize {
    let mut n = 0;
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            let idx = (y as usize * stride_px + x as usize) * 4;
            let (red, green, blue) = (rgba[idx], rgba[idx + 1], rgba[idx + 2]);
            if blue > 150 && blue > red.saturating_add(40) && green > 80 {
                n += 1;
            }
        }
    }
    n
}

#[cfg(windows)]
fn count_lit_pixels(rgba: &[u8], stride_px: usize, r: layout::Rect) -> usize {
    let mut n = 0;
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            let idx = (y as usize * stride_px + x as usize) * 4;
            if rgba[idx] > 100 || rgba[idx + 1] > 100 || rgba[idx + 2] > 100 {
                n += 1;
            }
        }
    }
    n
}

#[cfg(windows)]
fn print_stat(name: &str, samples: &mut [f64]) {
    samples.sort_by(|a, b| a.total_cmp(b));
    let min = samples[0];
    let max = samples[samples.len() - 1];
    let med = if samples.len().is_multiple_of(2) {
        (samples[samples.len() / 2 - 1] + samples[samples.len() / 2]) * 0.5
    } else {
        samples[samples.len() / 2]
    };
    println!(
        "bench {name}: median={med:.3} ms min={min:.3} ms max={max:.3} ms (n={})",
        samples.len()
    );
}

#[cfg(windows)]
fn load_png_rgba(path: &std::path::Path, expect_w: u32, expect_h: u32) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let decoder = png::Decoder::new(std::io::BufReader::new(file));
    let mut reader = decoder.read_info().map_err(|e| format!("png info: {e}"))?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("png frame: {e}"))?;
    if info.width != expect_w || info.height != expect_h {
        return Err(format!(
            "reference size mismatch: got {}x{}, expected {expect_w}x{expect_h}",
            info.width, info.height
        ));
    }
    let raw = &buf[..info.buffer_size()];
    match info.color_type {
        png::ColorType::Rgba => Ok(raw.to_vec()),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for c in raw.as_chunks::<3>().0 {
                out.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
            Ok(out)
        }
        other => Err(format!("unsupported reference color type: {other:?}")),
    }
}
