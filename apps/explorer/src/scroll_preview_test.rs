//! Invisible-desktop end-to-end selftest for scrollbars, nav splitter, expandable nav tree,
//! and asynchronous Preview / Details pane.
//!
//! Drives the real Win32 window procedure and removes its scratch folder on exit.

use std::{
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, WPARAM},
    Graphics::Gdi::ClientToScreen,
    UI::{
        Input::KeyboardAndMouse::{GetKeyboardState, SetKeyboardState, VK_MENU},
        WindowsAndMessaging::*,
    },
};

use crate::{
    chrome::{NAV_PANE_RIGHT, NAV_WIDTH_MAX, NAV_WIDTH_MIN},
    commandbar::CmdButton,
    frame::CONTENT_X,
    nav::Location,
    nav_tree::{CHEVRON_HIT_LEFT, Chevron, NAV_ROW_H, NAV_ROWS_TOP},
    parity, preview,
    scrollbar::BarId,
    settings::ViewMode,
    window,
};

type R<T> = Result<T, Box<dyn std::error::Error>>;

fn require(cond: bool, msg: &str) -> R<()> {
    if cond { Ok(()) } else { Err(msg.into()) }
}

fn lparam_xy(x: i32, y: i32) -> LPARAM {
    LPARAM((((y as u16 as u32) << 16) | (x as u16 as u32)) as isize)
}

fn send_mouse(hwnd: HWND, msg: u32, wp: usize, client_x: i32, client_y: i32) {
    // SAFETY: sends synchronous mouse messages only to our own test window.
    unsafe {
        SendMessageW(
            hwnd,
            msg,
            Some(WPARAM(wp)),
            Some(lparam_xy(client_x, client_y)),
        );
    }
}

fn send_wheel(hwnd: HWND, notches: i16, client_x: i32, client_y: i32) {
    let mut pt = POINT {
        x: client_x,
        y: client_y,
    };
    // SAFETY: converts local test point to screen coords and sends WM_MOUSEWHEEL to our own window.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
        let wp = ((notches * 120) as u16 as usize) << 16;
        SendMessageW(
            hwnd,
            WM_MOUSEWHEEL,
            Some(WPARAM(wp)),
            Some(lparam_xy(pt.x, pt.y)),
        );
    }
}

fn pump_messages(hwnd: HWND) {
    let mut msg = MSG::default();
    // SAFETY: drains queued messages for our test thread's window only.
    unsafe {
        while PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&msg);
        }
    }
}

fn wait_until(hwnd: HWND, timeout_ms: u64, mut cond: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(timeout_ms) {
        pump_messages(hwnd);
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    pump_messages(hwnd);
    cond()
}

fn create_sample_png(path: &Path) -> R<()> {
    let (w, h) = (64u32, 48u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            rgba[i] = ((x * 4) % 256) as u8;
            rgba[i + 1] = ((y * 5) % 256) as u8;
            rgba[i + 2] = 180;
            rgba[i + 3] = 255;
        }
    }
    parity::write_png(&path.to_string_lossy(), w, h, &rgba)
}

pub fn run(scratch: &Path) -> R<()> {
    std::fs::create_dir_all(scratch)?;
    let root = scratch.join(format!(
        "scroll-preview-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    std::fs::create_dir_all(&root)?;
    let small_dir = root.join("small_dir");
    std::fs::create_dir_all(root.join("sub_a").join("nested_1"))?;
    std::fs::create_dir_all(root.join("sub_b"))?;
    std::fs::create_dir_all(&small_dir)?;
    std::fs::write(small_dir.join("one.txt"), b"one")?;
    std::fs::write(small_dir.join("two.txt"), b"two")?;

    let sample_png = root.join("sample.png");
    create_sample_png(&sample_png)?;
    let readme_txt = root.join("readme.txt");
    let readme_bytes = b"Reforge Explorer preview test\r\nLine two with\ttabs\r\nLine three for wrapping verification\r\nLine four";
    std::fs::write(&readme_txt, readme_bytes)?;
    std::fs::write(root.join("binary_fake.txt"), b"not\0text\0data")?;
    for i in 1..=200 {
        std::fs::write(root.join(format!("item_{i:03}.dat")), b"x")?;
    }

    let hwnd = window::test_window_sized(&root.to_string_lossy(), 1280, 620)?;
    window::test_icons_ready(hwnd);

    let result: R<()> = (|| {
        window::test_paint(hwnd);

        // ---- 1. List vertical & horizontal scrollbars ----
        let (v_geom, _) =
            window::with_app(|app| app.view().scrollbar_geoms(app.layout, &app.scrollbars))
                .ok_or("missing app")?;
        let v_geom = v_geom.ok_or("expected list vertical scrollbar on 80+ items")?;
        // Verify painted pixels include thumb color on canvas.
        let (cw, ch, px) = window::test_canvas_pixels().ok_or("missing canvas")?;
        let thumb_cx = v_geom.thumb.x + v_geom.thumb.w / 2 - CONTENT_X;
        let thumb_cy = v_geom.thumb.y + v_geom.thumb.h / 2;
        require(
            thumb_cx >= 0 && thumb_cx < cw && thumb_cy >= 0 && thumb_cy < ch,
            "thumb center out of canvas bounds",
        )?;
        let painted_rgb = px[(thumb_cy * cw + thumb_cx) as usize] & 0x00ff_ffff;
        require(
            painted_rgb != reforge_ui::theme::LIST_BG,
            &format!("expected visible list thumb pixel, got #{painted_rgb:06x}"),
        )?;

        // Track click below thumb pages down.
        let before_track = window::with_app(|app| app.view().scroll_px).unwrap_or(0);
        let track_click_y =
            (v_geom.thumb.y + v_geom.thumb.h + 20).min(v_geom.track.y + v_geom.track.h - 4);
        send_mouse(
            hwnd,
            WM_LBUTTONDOWN,
            1,
            v_geom.track.x + v_geom.track.w / 2 - CONTENT_X,
            track_click_y,
        );
        send_mouse(
            hwnd,
            WM_LBUTTONUP,
            0,
            v_geom.track.x + v_geom.track.w / 2 - CONTENT_X,
            track_click_y,
        );
        window::test_paint(hwnd);
        let after_track = window::with_app(|app| app.view().scroll_px).unwrap_or(0);
        require(
            after_track > before_track,
            &format!("track click should increase scroll_px ({before_track} -> {after_track})"),
        )?;

        // Thumb drag moves scroll_px smoothly near max_scroll.
        let v_geom2 =
            window::with_app(|app| app.view().scrollbar_geoms(app.layout, &app.scrollbars).0)
                .flatten()
                .ok_or("vertical scrollbar vanished")?;
        let grab_x = v_geom2.track.x + v_geom2.track.w / 2 - CONTENT_X;
        let grab_y = v_geom2.thumb.y + v_geom2.thumb.h / 2;
        send_mouse(hwnd, WM_LBUTTONDOWN, 1, grab_x, grab_y);
        send_mouse(
            hwnd,
            WM_MOUSEMOVE,
            1,
            grab_x,
            v_geom2.track.y + v_geom2.track.h - 4,
        );
        send_mouse(
            hwnd,
            WM_LBUTTONUP,
            0,
            grab_x,
            v_geom2.track.y + v_geom2.track.h - 4,
        );
        window::test_paint(hwnd);
        let after_drag = window::with_app(|app| app.view().scroll_px).unwrap_or(0);
        require(
            after_drag > after_track,
            &format!("thumb drag should increase scroll_px ({after_track} -> {after_drag})"),
        )?;

        // Horizontal scrollbar in List mode (200 items overflow horizontally with the stock List column width).
        window::with_app(|app| {
            let layout = app.layout;
            app.tabs[app.active]
                .view
                .set_view_mode(ViewMode::List, layout);
        });
        window::test_paint(hwnd);
        // Exercise both layouts without activating a real desktop window. The hidden
        // desktop cannot gain foreground focus, so model the active track for the drag.
        let hidden = window::with_app(|app| {
            app.tabs[app.active].view.set_track_hidden(true);
            let absent = app
                .view()
                .scrollbar_geoms(app.layout, &app.scrollbars)
                .1
                .is_none();
            app.tabs[app.active].view.set_track_hidden(false);
            absent
        })
        .unwrap_or(false);
        require(hidden, "inactive List must hide the horizontal scrollbar")?;
        let h_geom =
            window::with_app(|app| app.view().scrollbar_geoms(app.layout, &app.scrollbars).1)
                .flatten()
                .ok_or("expected horizontal scrollbar in List mode")?;
        let hx = h_geom.thumb.x + h_geom.thumb.w / 2 - CONTENT_X;
        let hy = h_geom.track.y + h_geom.track.h / 2;
        send_mouse(hwnd, WM_LBUTTONDOWN, 1, hx, hy);
        send_mouse(
            hwnd,
            WM_MOUSEMOVE,
            1,
            h_geom.track.x + h_geom.track.w - 10 - CONTENT_X,
            hy,
        );
        send_mouse(
            hwnd,
            WM_LBUTTONUP,
            0,
            h_geom.track.x + h_geom.track.w - 10 - CONTENT_X,
            hy,
        );
        window::test_paint(hwnd);
        let after_hdrag = window::with_app(|app| app.view().scroll_x).unwrap_or(0);
        require(
            after_hdrag > 0,
            &format!("horizontal thumb drag should increase scroll_x (got {after_hdrag})"),
        )?;
        // Restore Details mode.
        window::with_app(|app| {
            let layout = app.layout;
            app.tabs[app.active]
                .view
                .set_view_mode(ViewMode::Details, layout);
        });
        window::test_paint(hwnd);

        // Navigate to small_dir (2 files) -> scrollbar must disappear.
        window::test_navigate(&small_dir)?;
        window::test_paint(hwnd);
        let (small_v, small_h) =
            window::with_app(|app| app.view().scrollbar_geoms(app.layout, &app.scrollbars))
                .ok_or("missing app")?;
        require(
            small_v.is_none() && small_h.is_none(),
            "scrollbars must disappear when content fits",
        )?;
        window::test_navigate(&root)?;
        window::test_paint(hwnd);
        println!(
            "PASS 1 list scrollbars: V track {before_track}->{after_track}, V drag->{after_drag}, H drag->{after_hdrag}, hidden on fit"
        );

        // ---- 2. Nav pane wheel scroll + scrollbar + chevron expand/collapse ----
        require(
            wait_until(hwnd, 4000, || {
                window::with_app(|app| app.frame.nav_ready()).unwrap_or(false)
            }),
            "nav pane did not populate within 4 s",
        )?;
        window::test_paint(hwnd);
        let initial_rows = window::with_app(|app| app.frame.nav_row_count()).unwrap_or(0);
        let loc_before = window::with_app(|app| app.tabs[app.active].history.current().clone())
            .ok_or("missing loc")?;

        // Find C:\ drive row under Dieser PC and click its chevron.
        let drive_loc = Location::folder("C:\\");
        let (drive_idx, drive_indent, drive_chev) =
            window::with_app(|app| app.frame.nav_find_target(&drive_loc))
                .flatten()
                .ok_or("C:\\ drive row not found in nav pane")?;
        require(
            drive_chev == Chevron::Collapsed,
            "expected C:\\ to start collapsed",
        )?;

        // Ensure the C:\ row is scrolled into view before clicking its chevron.
        window::with_app(|app| {
            let status_top = app.layout.bottom;
            let row_y = NAV_ROWS_TOP + drive_idx as i32 * NAV_ROW_H;
            if row_y + NAV_ROW_H > status_top {
                app.frame
                    .nav_set_scroll(row_y + NAV_ROW_H - status_top + 16, status_top);
            }
        });
        window::test_paint(hwnd);

        let (chev_cx, chev_cy) = window::with_app(|app| {
            let scroll = app.frame.nav_scroll_px();
            let rx = CHEVRON_HIT_LEFT + drive_indent + 10;
            let ry = NAV_ROWS_TOP + drive_idx as i32 * NAV_ROW_H - scroll + 16;
            (rx - CONTENT_X, ry)
        })
        .ok_or("missing app")?;
        send_mouse(hwnd, WM_LBUTTONDOWN, 1, chev_cx, chev_cy);
        send_mouse(hwnd, WM_LBUTTONUP, 0, chev_cx, chev_cy);

        // Current folder must NOT have changed!
        let loc_after = window::with_app(|app| app.tabs[app.active].history.current().clone())
            .ok_or("missing loc")?;
        require(
            loc_after == loc_before,
            "clicking nav chevron must not navigate away",
        )?;

        // Wait for async child directory enumeration to finish.
        require(
            wait_until(hwnd, 4000, || {
                window::with_app(|app| !app.frame.nav_loading()).unwrap_or(true)
            }),
            "nav tree expansion did not finish within 4 s",
        )?;
        window::test_paint(hwnd);

        let expanded_rows = window::with_app(|app| app.frame.nav_row_count()).unwrap_or(0);
        require(
            expanded_rows > initial_rows,
            &format!("expanding C:\\ should insert child rows ({initial_rows} -> {expanded_rows})"),
        )?;

        // Verify nav scrollbar appears and wheel scrolling over nav pane moves nav_scroll_px.
        let nav_sb = window::with_app(|app| {
            app.frame
                .nav_scrollbar_geom(app.layout.bottom, app.scrollbars.is_expanded(BarId::NavV))
        })
        .flatten();
        require(
            nav_sb.is_some(),
            "expected nav vertical scrollbar after expanding C:\\ in 620 px window",
        )?;
        window::with_app(|app| app.frame.nav_set_scroll(0, app.layout.bottom));
        let nav_scroll_0 = window::with_app(|app| app.frame.nav_scroll_px()).unwrap_or(0);
        send_wheel(hwnd, -2, 80 - CONTENT_X, 260);
        window::test_paint(hwnd);
        let nav_scroll_1 = window::with_app(|app| app.frame.nav_scroll_px()).unwrap_or(0);
        require(
            nav_scroll_1 > nav_scroll_0,
            &format!("wheel over nav pane should scroll nav ({nav_scroll_0} -> {nav_scroll_1})"),
        )?;

        // Collapse C:\ back by clicking its chevron again.
        let (drive_idx2, drive_indent2, _) =
            window::with_app(|app| app.frame.nav_find_target(&drive_loc))
                .flatten()
                .ok_or("C:\\ row vanished")?;
        window::with_app(|app| {
            let status_top = app.layout.bottom;
            let row_y = NAV_ROWS_TOP + drive_idx2 as i32 * NAV_ROW_H;
            let target_s = (row_y - NAV_ROWS_TOP).max(0);
            app.frame.nav_set_scroll(target_s, status_top);
        });
        window::test_paint(hwnd);
        let (c2x, c2y) = window::with_app(|app| {
            let s = app.frame.nav_scroll_px();
            (
                CHEVRON_HIT_LEFT + drive_indent2 + 10 - CONTENT_X,
                NAV_ROWS_TOP + drive_idx2 as i32 * NAV_ROW_H - s + 16,
            )
        })
        .ok_or("missing app")?;
        send_mouse(hwnd, WM_LBUTTONDOWN, 1, c2x, c2y);
        send_mouse(hwnd, WM_LBUTTONUP, 0, c2x, c2y);
        window::test_paint(hwnd);
        let collapsed_rows = window::with_app(|app| app.frame.nav_row_count()).unwrap_or(0);
        require(
            collapsed_rows == initial_rows,
            &format!(
                "collapsing C:\\ should restore row count ({collapsed_rows} vs {initial_rows})"
            ),
        )?;
        println!(
            "PASS 2 nav tree & scroll: rows {initial_rows}->{expanded_rows}->{collapsed_rows}, wheel scroll {nav_scroll_0}->{nav_scroll_1}"
        );

        // ---- 3. Nav splitter drag & clamp ----
        let start_nav = window::with_app(|app| app.nav_width).unwrap_or(0);
        require(start_nav == NAV_PANE_RIGHT, "nav width should start at 277")?;
        let split_y = 300;
        // Drag to 360.
        send_mouse(
            hwnd,
            WM_LBUTTONDOWN,
            1,
            NAV_PANE_RIGHT - 2 - CONTENT_X,
            split_y,
        );
        send_mouse(hwnd, WM_MOUSEMOVE, 1, 360 - CONTENT_X, split_y);
        send_mouse(hwnd, WM_LBUTTONUP, 0, 360 - CONTENT_X, split_y);
        window::test_paint(hwnd);
        let (nw1, ll1) = window::with_app(|app| (app.nav_width, app.layout.left)).unwrap_or((0, 0));
        require(
            nw1 == 360 && ll1 == 360,
            &format!("expected nav width & layout.left 360, got ({nw1}, {ll1})"),
        )?;
        // Drag below min -> clamp to 160.
        send_mouse(hwnd, WM_LBUTTONDOWN, 1, 360 - 2 - CONTENT_X, split_y);
        send_mouse(hwnd, WM_MOUSEMOVE, 1, 40 - CONTENT_X, split_y);
        send_mouse(hwnd, WM_LBUTTONUP, 0, 40 - CONTENT_X, split_y);
        let nw_min = window::with_app(|app| app.nav_width).unwrap_or(0);
        require(
            nw_min == NAV_WIDTH_MIN,
            &format!("expected nav min clamp {NAV_WIDTH_MIN}, got {nw_min}"),
        )?;
        // Drag above max -> clamp to 520.
        send_mouse(hwnd, WM_LBUTTONDOWN, 1, nw_min - 2 - CONTENT_X, split_y);
        send_mouse(hwnd, WM_MOUSEMOVE, 1, 900 - CONTENT_X, split_y);
        send_mouse(hwnd, WM_LBUTTONUP, 0, 900 - CONTENT_X, split_y);
        let nw_max = window::with_app(|app| app.nav_width).unwrap_or(0);
        require(
            nw_max == NAV_WIDTH_MAX,
            &format!("expected nav max clamp {NAV_WIDTH_MAX}, got {nw_max}"),
        )?;
        // Restore to default 277.
        send_mouse(hwnd, WM_LBUTTONDOWN, 1, nw_max - 2 - CONTENT_X, split_y);
        send_mouse(hwnd, WM_MOUSEMOVE, 1, NAV_PANE_RIGHT - CONTENT_X, split_y);
        send_mouse(hwnd, WM_LBUTTONUP, 0, NAV_PANE_RIGHT - CONTENT_X, split_y);
        window::test_paint(hwnd);
        println!(
            "PASS 3 nav splitter: 277->360, min clamp {nw_min}, max clamp {nw_max}, restored 277"
        );

        // ---- 4. Preview / Details pane (Vorschau button + Alt+P + async image/text/multi) ----
        require(
            window::with_app(|app| !app.preview_open).unwrap_or(false),
            "preview pane must start closed",
        )?;
        // The pane normally opens as wide as Explorer saved it; the test pins the built-in width.
        window::with_app(|app| {
            app.explorer_preferences.pane_width = None;
            app.preview_width = preview::DEFAULT_WIDTH;
        });
        let right_closed = window::with_app(|app| app.layout.right).unwrap_or(0);
        // A window that never used the preview pane offers the details pane, as stock does.
        for want in [
            crate::details_pane::RightPaneMode::Details,
            crate::details_pane::RightPaneMode::None,
        ] {
            require(
                window::test_click_cmdbar(hwnd, CmdButton::Preview),
                "Details command bar button missing",
            )?;
            window::test_paint(hwnd);
            require(
                window::with_app(|app| app.right_pane) == Some(want),
                "Details button did not toggle the details pane",
            )?;
        }
        // From here on: a window where the preview pane was used last.
        window::with_app(|app| app.preview_used = true);
        window::test_paint(hwnd);
        require(
            window::test_click_cmdbar(hwnd, CmdButton::Preview),
            "Vorschau command bar button missing",
        )?;
        window::test_paint(hwnd);
        let (open_now, right_open) =
            window::with_app(|app| (app.preview_open, app.layout.right)).unwrap_or((false, 0));
        require(
            open_now && right_open == right_closed - preview::DEFAULT_WIDTH,
            &format!(
                "Vorschau click did not open preview pane ({open_now}, {right_open} vs {right_closed})"
            ),
        )?;

        // Resize preview pane via its left splitter.
        let p_split_x = right_open + 2 - CONTENT_X;
        send_mouse(hwnd, WM_LBUTTONDOWN, 1, p_split_x, 300);
        send_mouse(hwnd, WM_MOUSEMOVE, 1, p_split_x - 60, 300);
        send_mouse(hwnd, WM_LBUTTONUP, 0, p_split_x - 60, 300);
        window::test_paint(hwnd);
        let pw_after = window::with_app(|app| app.preview_width).unwrap_or(0);
        require(
            pw_after > preview::DEFAULT_WIDTH,
            &format!("preview splitter drag should widen pane (got {pw_after})"),
        )?;

        // Async PNG image preview.
        window::test_select("sample.png");
        let t_paint_img = Instant::now();
        window::test_paint(hwnd);
        let paint_img_ms = t_paint_img.elapsed().as_secs_f64() * 1000.0;
        require(
            wait_until(hwnd, 4000, || {
                window::with_app(|app| {
                    app.preview.as_mut().is_some_and(|p| {
                        p.poll();
                        !p.is_loading() && p.has_image()
                    })
                })
                .unwrap_or(false)
            }),
            "async PNG preview did not deliver an image within 4 s",
        )?;
        window::test_paint(hwnd);

        // Async text preview.
        window::test_select("readme.txt");
        let t_paint_txt = Instant::now();
        window::test_paint(hwnd);
        let paint_txt_ms = t_paint_txt.elapsed().as_secs_f64() * 1000.0;
        require(
            wait_until(hwnd, 4000, || {
                window::with_app(|app| {
                    app.preview.as_mut().is_some_and(|p| {
                        p.poll();
                        !p.is_loading() && p.text_line_count() >= 4
                    })
                })
                .unwrap_or(false)
            }),
            "async text preview did not deliver text lines within 4 s",
        )?;
        window::test_paint(hwnd);

        // Multi-selection summary.
        let expected_multi_bytes =
            std::fs::metadata(&sample_png)?.len() + std::fs::metadata(&readme_txt)?.len();
        window::with_app(|app| {
            let v = &mut app.tabs[app.active].view;
            v.selection.clear();
            for i in 0..v.listing.len() {
                let n = v.listing.name(i);
                if n == "sample.png" || n == "readme.txt" {
                    v.selection.rows.insert(i);
                    v.selection.focus = Some(i);
                }
            }
        });
        window::test_paint(hwnd);
        let multi =
            window::with_app(|app| app.preview.as_ref().and_then(|p| p.multi_summary())).flatten();
        require(
            multi == Some((2, expected_multi_bytes)),
            &format!("expected multi summary Some((2, {expected_multi_bytes})), got {multi:?}"),
        )?;

        // Alt+P closes the preview pane.
        // SAFETY: updates only this test thread's keyboard state, sends WM_SYSKEYDOWN to our own
        // window, and immediately restores the original keyboard state.
        unsafe {
            let mut saved = [0u8; 256];
            GetKeyboardState(&mut saved)?;
            let mut keys = saved;
            keys[VK_MENU.0 as usize] = 0x80;
            SetKeyboardState(&keys)?;
            SendMessageW(
                hwnd,
                WM_SYSKEYDOWN,
                Some(WPARAM(b'P' as usize)),
                Some(LPARAM(1 << 29)),
            );
            let _ = SetKeyboardState(&saved);
        }
        window::test_paint(hwnd);
        let (open_final, right_final) =
            window::with_app(|app| (app.preview_open, app.layout.right)).unwrap_or((true, 0));
        require(
            !open_final && right_final == right_closed,
            &format!(
                "Alt+P should close preview pane ({open_final}, {right_final} vs {right_closed})"
            ),
        )?;
        println!(
            "PASS 4 preview pane: Vorschau open, resize->{pw_after}, PNG async (paint {paint_img_ms:.2} ms), text async (paint {paint_txt_ms:.2} ms), multi (2, {expected_multi_bytes} B), Alt+P close"
        );

        Ok(())
    })();

    window::test_close(hwnd);
    println!("removing scratch dir: {}", root.display());
    let _ = std::fs::remove_dir_all(&root);
    if root.exists() {
        eprintln!("warning: scratch dir still exists: {}", root.display());
    }
    result
}
