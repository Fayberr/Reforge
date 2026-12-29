//! Invisible-desktop selftest and performance benchmark for the hover engine and partial dirty-rect painting.

use std::{
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use windows::Win32::{
    Foundation::{FILETIME, HWND, LPARAM, POINT, WPARAM},
    Graphics::Gdi::ClientToScreen,
    System::Threading::{GetCurrentProcess, GetProcessTimes},
    UI::{Controls::WM_MOUSELEAVE, WindowsAndMessaging::*},
};

use crate::{
    frame::{CONTENT_X, Rect},
    settings::ViewMode,
    window,
};

type R<T> = Result<T, Box<dyn std::error::Error>>;

fn require(cond: bool, msg: &str) -> R<()> {
    if cond { Ok(()) } else { Err(msg.into()) }
}

fn pack_pt(x: i32, y: i32) -> LPARAM {
    LPARAM((((y as u16) as isize) << 16) | ((x as u16) as isize))
}

fn send_move(hwnd: HWND, cx: i32, cy: i32, nonclient: bool) {
    if nonclient {
        let mut pt = POINT { x: cx, y: cy };
        // SAFETY: converts local client coordinates to screen coordinates for our live test window.
        unsafe {
            let _ = ClientToScreen(hwnd, &mut pt);
            SendMessageW(
                hwnd,
                WM_NCMOUSEMOVE,
                Some(WPARAM(HTCLOSE as usize)),
                Some(pack_pt(pt.x, pt.y)),
            );
        }
    } else {
        // SAFETY: sends WM_MOUSEMOVE only to our own test window.
        unsafe {
            SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(pack_pt(cx, cy)));
        }
    }
}

fn send_leave(hwnd: HWND, nonclient: bool) {
    let msg = if nonclient {
        WM_NCMOUSELEAVE
    } else {
        WM_MOUSELEAVE
    };
    // SAFETY: sends mouse-leave only to our own test window.
    unsafe {
        SendMessageW(hwnd, msg, Some(WPARAM(0)), Some(LPARAM(0)));
    }
}

fn send_hover_tick(hwnd: HWND) {
    // SAFETY: drives our window's hover timer handler directly.
    unsafe {
        SendMessageW(
            hwnd,
            WM_TIMER,
            Some(WPARAM(window::HOVER_ANIM_TIMER)),
            Some(LPARAM(0)),
        );
    }
}

/// Handle whatever is queued for this thread, except the "pointer left" that Windows posts right
/// away for a test window the real pointer is not over.
fn pump() {
    let mut message = MSG::default();
    // SAFETY: a local message structure for this thread's own queue.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            if message.message == WM_MOUSELEAVE {
                continue;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// Snapshot pixels inside reference rectangle `r` from the canvas (which starts at `CONTENT_X`).
fn snapshot_ref_rect(r: Rect) -> R<Vec<u32>> {
    let (w, h, px) = window::test_canvas_pixels().ok_or("missing canvas")?;
    let x0 = (r.0 - CONTENT_X).clamp(0, w);
    let y0 = r.1.clamp(0, h);
    let x1 = (r.2 - CONTENT_X).clamp(0, w);
    let y1 = r.3.clamp(0, h);
    let mut out = Vec::with_capacity(((x1 - x0) * (y1 - y0)).max(0) as usize);
    for y in y0..y1 {
        let row = (y * w) as usize;
        for x in x0..x1 {
            out.push(px[row + x as usize] & 0x00ff_ffff);
        }
    }
    Ok(out)
}

fn pixel_sum_luma(pixels: &[u32]) -> u64 {
    pixels
        .iter()
        .map(|&p| ((p >> 16) & 0xff) as u64 + ((p >> 8) & 0xff) as u64 + (p & 0xff) as u64)
        .sum()
}

/// First and last column (or row) of a `width` wide snapshot where `a` and `b` differ.
fn diff_span(a: &[u32], b: &[u32], width: usize, rows: bool) -> Option<(usize, usize)> {
    let mut span: Option<(usize, usize)> = None;
    for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
        if x != y {
            let at = if rows { i / width } else { i % width };
            span = Some(span.map_or((at, at), |(lo, hi)| (lo.min(at), hi.max(at))));
        }
    }
    span
}

fn count_diffs(a: &[u32], b: &[u32]) -> usize {
    a.iter().zip(b.iter()).filter(|(x, y)| x != y).count()
}

fn drive_hover_to_settle(hwnd: HWND, max_ticks: usize) -> R<usize> {
    window::test_update_window(hwnd);
    let mut ticks = 0usize;
    while ticks < max_ticks {
        let (_, _, _, timer_active, _) = window::test_hover_stats().ok_or("missing hover stats")?;
        if !timer_active {
            break;
        }
        send_hover_tick(hwnd);
        window::test_update_window(hwnd);
        ticks += 1;
    }
    Ok(ticks)
}

fn filetime_100ns(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn process_cpu_us() -> u64 {
    let mut create = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: queries CPU time of the current process into local FILETIME structs.
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut create,
            &mut exit,
            &mut kernel,
            &mut user,
        )
        .is_ok()
    };
    if !ok {
        return 0;
    }
    (filetime_100ns(kernel) + filetime_100ns(user)) / 10
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = (((sorted.len() - 1) as f64) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

pub fn run(scratch: &Path) -> R<()> {
    let root = std::path::absolute(scratch)?.join(format!(
        "hover-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    let _scratch = crate::polish_test::Scratch::create(root.clone())?;
    for i in 0..16 {
        std::fs::write(root.join(format!("item_{i:02}.txt")), b"hover-test")?;
    }

    let hwnd = window::test_window_sized(&root.to_string_lossy(), 1902, 1030)?;
    let result: R<()> = (|| {
        window::test_wait_nav_ready(hwnd);
        // Add a second tab so we can test inactive tab hover as well as active tab close & '+'.
        window::test_add_tab(hwnd);
        let _ = window::test_full_paint_ms(hwnd);

        // 0. Tooltips of the window's own controls: the text stock shows, 32 px high and the text
        //    plus 24 px wide, gone again when the pointer leaves.
        {
            crate::tooltip::force_for_test(true);
            let targets = window::test_hover_targets().ok_or("missing hover targets")?;
            let (_, cx, cy, _, _) = targets
                .iter()
                .find(|t| t.0 == "cmdbar_new")
                .ok_or("missing New button target")?;
            send_move(hwnd, *cx, *cy, false);
            crate::tooltip::ItemTooltip::tick(hwnd);
            let shown = window::with_app(|app| {
                app.tooltip
                    .showing()
                    .map(|(text, size)| (text.to_owned(), size))
            })
            .flatten();
            let (text, (w, h)) = shown.ok_or("hovering Neu should show a tooltip")?;
            let font = crate::uitext::UiText::new(12, 400);
            require(
                text == "Ein neues Element am aktuellen Speicherort erstellen."
                    && h == 32
                    && w == font.width_ceil(&text) + 20,
                &format!("unexpected Neu tooltip: {text:?} {w}x{h}"),
            )?;
            // Leaving for an empty part of the window removes it.
            send_move(hwnd, 700, 780, false);
            let gone = window::with_app(|app| app.tooltip.showing().is_none()).unwrap_or(false);
            crate::tooltip::force_for_test(false);
            require(gone, "the tooltip should vanish when the pointer leaves")?;

            // Widths of stock's tooltips (UI Automation, 2026-12-21) against the text widths here.
            let stock = [
                ("Ein neues Element am aktuellen Speicherort erstellen.", 309),
                ("Ausschneiden", 95),
                ("Kopieren", 69),
                ("Einfügen", 68),
                ("Umbenennen", 94),
                ("Freigabe", 67),
                ("Löschen", 65),
                ("Optionen zum Sortieren und Gruppieren.", 242),
                ("Layout- und Ansichtsoptionen.", 187),
                ("Weitere Infos", 92),
                ("Das Vorschaufenster ein- oder ausblenden.", 252),
                ("Neuer Tab (STRG+T)", 129),
            ];
            let report: Vec<String> = stock
                .iter()
                .map(|(t, w)| {
                    format!(
                        "{}:{}/{}",
                        t.chars().take(8).collect::<String>(),
                        font.width_ceil(t) + 20,
                        w
                    )
                })
                .collect();
            println!("tooltip widths (here/stock): {}", report.join(" "));
            println!("PASS tooltip of the Neu button: {text:?}, {w}x{h}, gone after leaving");
            {
                // A file's tooltip is the shell's own info tip, which arrives from another thread.
                crate::tooltip::force_for_test(true);
                let (_, rx, ry, _, _) = targets
                    .iter()
                    .find(|t| t.0 == "details_row")
                    .ok_or("missing row target")?;
                send_move(hwnd, *rx, *ry, false);
                crate::tooltip::ItemTooltip::tick(hwnd);
                let started = Instant::now();
                let mut shown = None;
                while shown.is_none() && started.elapsed().as_secs() < 5 {
                    pump();
                    shown = window::with_app(|app| {
                        app.tooltip
                            .showing()
                            .map(|(text, size)| (text.to_owned(), size))
                    })
                    .flatten();
                    std::thread::sleep(Duration::from_millis(5));
                }
                let (first, (w, h)) = shown.ok_or("hovering a file should show its info tip")?;
                require(
                    !first.starts_with("item_") && first.contains(':') && h % 15 == 5 && w > 60,
                    &format!("unexpected info tip: {first:?} {w}x{h}"),
                )?;
                println!(
                    "PASS file info tip from the shell: {first:?}, {w}x{h} after {:.0} ms",
                    started.elapsed().as_secs_f64() * 1000.0
                );
                send_move(hwnd, 700, 780, false);
                crate::tooltip::force_for_test(false);
                drive_hover_to_settle(hwnd, 100)?;
            }
            // Tabs, their close button, the status bar's view buttons and the window buttons.
            {
                let mut texts = Vec::new();
                for (name, nonclient) in [
                    ("inactive_tab", false),
                    ("tab_close", false),
                    ("status_view_btn", false),
                    ("caption_close", true),
                ] {
                    let (_, x, y, _, _) = targets
                        .iter()
                        .find(|t| t.0 == name)
                        .ok_or("missing tooltip target")?;
                    crate::tooltip::force_for_test(true);
                    send_move(hwnd, *x, *y, nonclient);
                    crate::tooltip::ItemTooltip::tick(hwnd);
                    let shown = window::with_app(|app| {
                        app.tooltip.showing().map(|(text, _)| text.to_owned())
                    })
                    .flatten();
                    texts.push(shown.ok_or_else(|| format!("{name} should show a tooltip"))?);
                    send_move(hwnd, 700, 780, false);
                    crate::tooltip::force_for_test(false);
                    drive_hover_to_settle(hwnd, 100)?;
                }
                println!("PASS other control tooltips: {}", texts.join(" | "));
            }
        }

        // 1. Sweep every hoverable element: verify visible brightening on hover AND exact return to baseline.
        let targets = window::test_hover_targets().ok_or("missing hover targets")?;
        require(
            targets.len() >= 12,
            &format!("expected at least 12 hover targets, got {}", targets.len()),
        )?;
        for (name, cx, cy, rect, nonclient) in &targets {
            let baseline = snapshot_ref_rect(*rect)?;
            let base_luma = pixel_sum_luma(&baseline);

            send_move(hwnd, *cx, *cy, *nonclient);
            let in_ticks = drive_hover_to_settle(hwnd, 20)?;
            let (_, _, was_partial, timer_active, is_active) =
                window::test_hover_stats().ok_or("missing stats")?;
            require(
                !timer_active,
                &format!("{name}: timer did not stop after fade-in"),
            )?;
            require(is_active, &format!("{name}: hover should stay active"))?;
            require(
                was_partial,
                &format!("{name}: hover paint should use partial dirty rect"),
            )?;

            let hovered = snapshot_ref_rect(*rect)?;
            let hover_luma = pixel_sum_luma(&hovered);
            let hover_diffs = count_diffs(&baseline, &hovered);
            require(
                hover_diffs > 0 && hover_luma > base_luma,
                &format!(
                    "{name}: expected visible brightening on hover (diffs={hover_diffs}, luma {base_luma} -> {hover_luma})"
                ),
            )?;

            // Verify Windows 11 red (#c42b1c) on Close Window caption button.
            if *name == "caption_close" {
                let red_pixels = hovered
                    .iter()
                    .filter(|&&p| ((p >> 16) & 0xff) >= 0xb0 && (p & 0xff) <= 0x30)
                    .count();
                require(
                    red_pixels > 400,
                    &format!(
                        "caption_close: expected Windows 11 red fill, got {red_pixels} red px"
                    ),
                )?;
            }

            // Mouse leave -> fade-out -> verify exact 0 differing pixels vs baseline!
            send_leave(hwnd, *nonclient);
            let out_ticks = drive_hover_to_settle(hwnd, 30)?;
            let (_, _, _, timer_after, active_after) =
                window::test_hover_stats().ok_or("missing stats")?;
            require(
                !timer_after && !active_after,
                &format!("{name}: hover did not settle cleanly to idle after leave"),
            )?;
            let after = snapshot_ref_rect(*rect)?;
            let residual = count_diffs(&baseline, &after);
            require(
                residual == 0,
                &format!(
                    "{name}: expected 0 residual differing pixels after fade-out, got {residual}"
                ),
            )?;
            println!(
                "PASS hover {name:20} in_ticks={in_ticks} out_ticks={out_ticks} diffs={hover_diffs} residual=0"
            );
        }

        // Verify disabled command bar button (Share) and disabled nav button (Back) do NOT light up.
        let share_rc = (301, 95, 341, 129);
        let share_base = snapshot_ref_rect(share_rc)?;
        send_move(hwnd, 321 - CONTENT_X, 112, false);
        let _ = drive_hover_to_settle(hwnd, 10)?;
        let share_after = snapshot_ref_rect(share_rc)?;
        require(
            count_diffs(&share_base, &share_after) == 0,
            "disabled Share button must not light up on hover",
        )?;
        let back_rc = (11, 48, 59, 80);
        let back_base = snapshot_ref_rect(back_rc)?;
        send_move(hwnd, 35 - CONTENT_X, 64, false);
        let _ = drive_hover_to_settle(hwnd, 10)?;
        let back_after = snapshot_ref_rect(back_rc)?;
        require(
            count_diffs(&back_base, &back_after) == 0,
            "disabled Back button must not light up on hover",
        )?;
        println!("PASS disabled buttons never light up");

        // Verify non-Details view mode (LargeIcons) cell hover brighten + exact return.
        window::test_set_view_mode(hwnd, ViewMode::LargeIcons);
        let _ = window::test_full_paint_ms(hwnd);
        let cell_rc = (277 + 12, 141 + 4, 277 + 12 + 124, 141 + 4 + 148);
        let cell_base = snapshot_ref_rect(cell_rc)?;
        send_move(
            hwnd,
            (cell_rc.0 + cell_rc.2) / 2 - CONTENT_X,
            (cell_rc.1 + cell_rc.3) / 2,
            false,
        );
        let _ = drive_hover_to_settle(hwnd, 20)?;
        let cell_hov = snapshot_ref_rect(cell_rc)?;
        require(
            pixel_sum_luma(&cell_hov) > pixel_sum_luma(&cell_base),
            "LargeIcons cell should brighten on hover",
        )?;
        send_leave(hwnd, false);
        let _ = drive_hover_to_settle(hwnd, 30)?;
        let cell_done = snapshot_ref_rect(cell_rc)?;
        require(
            count_diffs(&cell_base, &cell_done) == 0,
            &format!(
                "LargeIcons cell must return to exact baseline after fade-out ({} pixels differ, x {:?} y {:?})",
                count_diffs(&cell_base, &cell_done),
                diff_span(
                    &cell_base,
                    &cell_done,
                    (cell_rc.2 - cell_rc.0) as usize,
                    false
                ),
                diff_span(
                    &cell_base,
                    &cell_done,
                    (cell_rc.2 - cell_rc.0) as usize,
                    true
                )
            ),
        )?;
        println!("PASS non-Details LargeIcons cell hover + fade-out");

        // Switch back to Details mode for dedup & paint-time benchmarks.
        window::test_set_view_mode(hwnd, ViewMode::Details);
        let _ = window::test_full_paint_ms(hwnd);

        // 2. Verify moving the cursor 50 times inside the SAME row produces ZERO extra repaints!
        let row2_y = crate::view::ROWS_TOP + 2 * crate::view::ROW_H + 10;
        let row2_x0 = 277 + 40 - CONTENT_X;
        send_move(hwnd, row2_x0, row2_y, false);
        let _ = drive_hover_to_settle(hwnd, 20)?;
        let (paints_before, _, _, timer_settled, _) =
            window::test_hover_stats().ok_or("missing stats")?;
        require(
            !timer_settled,
            "timer should be stopped after settling on row 2",
        )?;
        for step in 0..50 {
            send_move(hwnd, row2_x0 + step * 4, row2_y + (step % 5) - 2, false);
            window::test_update_window(hwnd);
        }
        let (paints_after, _, _, timer_after_50, _) =
            window::test_hover_stats().ok_or("missing stats")?;
        require(
            paints_after == paints_before && !timer_after_50,
            &format!(
                "50 moves inside same row caused {} extra paints (timer={timer_after_50})",
                paints_after - paints_before
            ),
        )?;
        println!("PASS same-row deduplication: 50 WM_MOUSEMOVE -> 0 extra repaints");

        // Leave row 2 and settle before benchmark.
        send_leave(hwnd, false);
        let _ = drive_hover_to_settle(hwnd, 30)?;

        // 3. Measure partial dirty-rect hover frame paint time (30 ticks) vs full repaint time (10 paints).
        let mut full_times = Vec::with_capacity(10);
        for _ in 0..10 {
            full_times.push(window::test_full_paint_ms(hwnd));
        }
        full_times.sort_by(|a, b| a.total_cmp(b));

        let mut partial_times = Vec::with_capacity(30);
        let mut row_idx = 0usize;
        while partial_times.len() < 30 {
            let y = crate::view::ROWS_TOP + (row_idx % 12) as i32 * crate::view::ROW_H + 12;
            send_move(hwnd, 277 + 120 - CONTENT_X, y, false);
            window::test_update_window(hwnd);
            let (_, ms, was_partial, _, _) = window::test_hover_stats().ok_or("missing stats")?;
            require(
                was_partial,
                "expected partial dirty-rect paint on hover move",
            )?;
            partial_times.push(ms);
            for _ in 0..3 {
                if partial_times.len() >= 30 {
                    break;
                }
                send_hover_tick(hwnd);
                window::test_update_window(hwnd);
                let (_, ms, was_partial, _, _) =
                    window::test_hover_stats().ok_or("missing stats")?;
                require(
                    was_partial,
                    "expected partial dirty-rect paint on hover tick",
                )?;
                partial_times.push(ms);
            }
            row_idx += 1;
        }
        partial_times.sort_by(|a, b| a.total_cmp(b));
        let partial_med = percentile(&partial_times, 0.50);
        let partial_p95 = percentile(&partial_times, 0.95);
        let full_med = percentile(&full_times, 0.50);
        let full_p95 = percentile(&full_times, 0.95);
        println!(
            "BENCH partial dirty-rect hover paint (n=30): median {partial_med:.3} ms, p95 {partial_p95:.3} ms"
        );
        println!(
            "BENCH full window repaint            (n=10): median {full_med:.3} ms, p95 {full_p95:.3} ms (speedup {:.2}x)",
            full_med / partial_med.max(0.001)
        );

        // 4. Verify HOVER_ANIM_TIMER stops automatically using real OS message pump, and measure idle CPU.
        send_leave(hwnd, false);
        let settle_start = Instant::now();
        let mut msg = MSG::default();
        while settle_start.elapsed() < Duration::from_millis(800) {
            // SAFETY: pumps messages for our own test thread.
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() } {
                // SAFETY: standard message dispatch.
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            let (_, _, _, timer_active, is_active) =
                window::test_hover_stats().ok_or("missing stats")?;
            if !timer_active && !is_active {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let (paints_idle_start, _, _, timer_idle_start, active_idle_start) =
            window::test_hover_stats().ok_or("missing stats")?;
        require(
            !timer_idle_start && !active_idle_start,
            "HOVER_ANIM_TIMER did not stop automatically via real OS timer pump",
        )?;

        // Measure 500 ms post-fade idle window: 0 hover timers, 0 hover repaints, ~0.0% CPU.
        let cpu0 = process_cpu_us();
        let wall0 = Instant::now();
        let mut hover_timer_msgs = 0usize;
        while wall0.elapsed() < Duration::from_millis(500) {
            // SAFETY: inspects queued messages for our test thread.
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() } {
                if msg.message == WM_TIMER && msg.wParam.0 == window::HOVER_ANIM_TIMER {
                    hover_timer_msgs += 1;
                }
                // SAFETY: standard dispatch.
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let wall_us = wall0.elapsed().as_micros().max(1) as f64;
        let cpu_us = (process_cpu_us().saturating_sub(cpu0)) as f64;
        let idle_cpu_pct = (cpu_us / wall_us) * 100.0;
        let (paints_idle_end, _, _, timer_idle_end, active_idle_end) =
            window::test_hover_stats().ok_or("missing stats")?;
        require(
            hover_timer_msgs == 0 && !timer_idle_end && !active_idle_end,
            &format!("expected 0 hover timer messages during idle, got {hover_timer_msgs}"),
        )?;
        require(
            paints_idle_end == paints_idle_start,
            &format!(
                "expected 0 repaints during idle, got {}",
                paints_idle_end - paints_idle_start
            ),
        )?;
        println!(
            "PASS post-fade idle (500 ms): hover_timer_msgs=0, extra_paints=0, process_cpu={idle_cpu_pct:.2}%"
        );
        Ok(())
    })();
    window::test_close(hwnd);
    result
}
