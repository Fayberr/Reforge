//! Invisible-desktop selftest and 20,000-image benchmark for settings, columns,
//! rubber-band selection, type-ahead, view modes, and async thumbnails.

use std::{
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    Graphics::Gdi::{RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

use crate::{
    columns, commandbar,
    frame::CONTENT_X,
    settings::{
        self, ColumnId, SavedLocation, Settings, SettingsLoader, SettingsSaver, ViewMode,
        WindowRect,
    },
    view::ROWS_TOP,
    window,
};

type R<T> = Result<T, Box<dyn std::error::Error>>;

fn require(cond: bool, msg: &str) -> R<()> {
    if cond { Ok(()) } else { Err(msg.into()) }
}

fn lparam_xy(x: i32, y: i32) -> LPARAM {
    LPARAM((((y as u16) as usize) << 16 | ((x as u16) as usize)) as isize)
}

fn send_mouse(hwnd: HWND, msg: u32, wp: usize, rx: i32, ry: i32) {
    // SAFETY: sends mouse message directly to our own invisible test window.
    unsafe {
        SendMessageW(
            hwnd,
            msg,
            Some(WPARAM(wp)),
            Some(lparam_xy(rx - CONTENT_X, ry)),
        );
    }
}

fn send_char(hwnd: HWND, ch: char) {
    // SAFETY: sends WM_CHAR directly to our own invisible test window.
    unsafe {
        SendMessageW(hwnd, WM_CHAR, Some(WPARAM(ch as usize)), Some(LPARAM(0)));
    }
}

fn press_key(hwnd: HWND, vk: u16) {
    // SAFETY: sends WM_KEYDOWN directly to our own test window.
    unsafe {
        SendMessageW(hwnd, WM_KEYDOWN, Some(WPARAM(vk as usize)), Some(LPARAM(0)));
    }
}

fn paint_ms(hwnd: HWND) -> f64 {
    let t = Instant::now();
    // SAFETY: forces synchronous WM_PAINT on our live test window.
    unsafe {
        let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_UPDATENOW);
    }
    t.elapsed().as_secs_f64() * 1000.0
}

fn pump_until(timeout_ms: u64, mut cond: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    let mut msg = MSG::default();
    while start.elapsed() < Duration::from_millis(timeout_ms) {
        // SAFETY: drains messages for this test UI thread only.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    cond()
}

struct KeyRestore([u8; 256]);
impl Drop for KeyRestore {
    fn drop(&mut self) {
        // SAFETY: restores this thread's keyboard state.
        unsafe {
            let _ = SetKeyboardState(&self.0);
        }
    }
}

fn with_ctrl<T>(f: impl FnOnce() -> T) -> R<T> {
    let mut orig = [0u8; 256];
    // SAFETY: reads and modifies only this test thread's keyboard state.
    unsafe {
        GetKeyboardState(&mut orig)?;
        let _guard = KeyRestore(orig);
        let mut keys = orig;
        keys[VK_CONTROL.0 as usize] = 0x80;
        SetKeyboardState(&keys)?;
        Ok(f())
    }
}

/// Encode a minimal valid 16x16 RGBA PNG in memory.
pub fn tiny_png_bytes(r: u8, g: u8, b: u8) -> R<Vec<u8>> {
    png_bytes(16, r, g, b)
}

fn png_bytes(side: u32, r: u8, g: u8, b: u8) -> R<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, side, side);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header()?;
        let mut data = vec![0u8; (side * side * 4) as usize];
        for px in data.as_chunks_mut::<4>().0 {
            px[0] = r;
            px[1] = g;
            px[2] = b;
            px[3] = 255;
        }
        writer.write_image_data(&data)?;
    }
    Ok(out)
}

/// `--render <dir> --view <1..8> --size WxH --out png [--select name|--select-all|--focus name]`:
/// the list pane of one view mode, off screen, at the coordinates of a `W` x `H` client area.
pub fn render_mode(dir: &str, mode: &str, (w, h): (i32, i32), out: &str, args: &[String]) -> R<()> {
    use crate::view::{Layout, ListView};
    let this_pc = mode == "thispc";
    let mode = match mode {
        "1" => ViewMode::ExtraLargeIcons,
        "2" | "largeicons" => ViewMode::LargeIcons,
        "3" => ViewMode::MediumIcons,
        "4" => ViewMode::SmallIcons,
        "5" => ViewMode::List,
        "6" => ViewMode::Details,
        "7" | "tiles" | "thispc" => ViewMode::Tiles,
        "8" | "content" => ViewMode::Content,
        _ => {
            return Err(
                "--view expects 1, 2, 3, 4, 5, 6, 7, 8, largeicons, tiles, content or thispc"
                    .into(),
            );
        }
    };
    let layout = Layout {
        left: crate::view_modes::PANE_X,
        right: crate::frame::CONTENT_X + w,
        bottom: h - crate::frame::STATUS_H,
    };
    let get = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let mut canvas = reforge_ui::Canvas::new(w, h)?;
    canvas.clear(reforge_ui::theme::LIST_BG);
    canvas.set_origin(-crate::frame::CONTENT_X, 0);
    let mut view = if this_pc {
        let mut drives = ListView::empty("");
        drives.show_this_pc();
        drives
    } else {
        ListView::open(dir)?
    };
    let (wake, ready) = std::sync::mpsc::channel();
    view.enable_async_icons(std::sync::Arc::new(move || {
        let _ = wake.send(());
    }));
    view.thumbs = Some(std::sync::Arc::new(
        reforge_shell::thumbnails::ThumbnailService::start(std::sync::Arc::new(|| {})),
    ));
    view.set_view_mode(mode, layout);
    if let Some(group) = get("--group") {
        let g = match group.as_str() {
            "modified" => crate::grouping::GroupBy::Modified,
            "created" => crate::grouping::GroupBy::Created,
            "name" => crate::grouping::GroupBy::Name,
            "type" => crate::grouping::GroupBy::Type,
            "size" => crate::grouping::GroupBy::Size,
            "authors" => crate::grouping::GroupBy::Authors,
            "tags" => crate::grouping::GroupBy::Tags,
            "title" => crate::grouping::GroupBy::Title,
            _ => crate::grouping::GroupBy::None,
        };
        view.set_group_by(g);
    }
    if let Some(name) = get("--select") {
        view.select_by_name(&name, layout);
    }
    if args.iter().any(|a| a == "--select-all") {
        view.selection.rows = (0..view.listing.len()).collect();
        view.selection.focus = Some(0);
    } else if view.selection.focus.is_none() {
        // A fresh stock window focuses the first item without selecting it.
        view.selection.focus = Some(0);
    }
    if let Some(y) = get("--scroll") {
        view.scroll_by(y.parse()?, layout);
    }
    let start = Instant::now();
    loop {
        view.paint(&mut canvas, layout);
        if start.elapsed().as_secs() > 30 {
            return Err("render did not settle".into());
        }
        // Wait for late property text as well as icons and thumbnails.
        if view.pending_thumbs() == 0 && view.pending_icons() == 0 {
            if ready.recv_timeout(Duration::from_millis(150)).is_err() {
                break;
            }
            while ready.try_recv().is_ok() {}
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
        while view.pending_thumbs() > 0 && start.elapsed().as_secs() <= 30 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    canvas.set_origin(0, 0);
    crate::parity::write_png(out, w as u32, h as u32, &canvas.to_rgba())?;
    println!("rendered {} entries to {out}", view.listing.len());
    Ok(())
}

/// `--ctx-menu-render <png>`: render the real file item context menu (strip, body, and open
/// `App-Erweiterungen` submenu) onto a dark canvas matching Explorer's list background.
pub fn render_ctx_menu(out: &str) -> R<()> {
    use crate::{context_menu_ui, flyout_menu};
    let spec = context_menu_ui::build_item_menu(&context_menu_ui::ItemMenuContext {
        count: 1,
        can_copy: true,
        can_cut: true,
        can_rename: true,
        can_delete: true,
        has_paths: true,
        has_properties: true,
        ..Default::default()
    });
    let strip = flyout_menu::render_strip_offscreen(&spec, None)
        .ok_or("failed to render context menu strip")?;
    let body = flyout_menu::render_offscreen(&spec, Some(7))
        .ok_or("failed to render context menu body")?;
    let sub_entries = spec
        .entries
        .iter()
        .find_map(|e| match e {
            flyout_menu::MenuEntry::Item {
                id,
                submenu: Some(entries),
                ..
            } if *id == context_menu_ui::ID_APP_EXTENSIONS => Some(entries.clone()),
            _ => None,
        })
        .ok_or("missing App-Erweiterungen submenu")?;
    let sub_spec = flyout_menu::MenuSpec::new(sub_entries).min_width(180);
    let sub = flyout_menu::render_offscreen(&sub_spec, None).ok_or("failed to render submenu")?;
    let pad = 20;
    let total_w = pad + body.width + sub.width + pad;
    let total_h = pad + strip.height + body.height + pad;
    let mut canvas = reforge_ui::Canvas::new(total_w, total_h)?;
    canvas.clear(reforge_ui::theme::LIST_BG);
    let blit = |dst: &mut reforge_ui::Canvas, src: &reforge_ui::Canvas, ox: i32, oy: i32| {
        let dw = dst.width as usize;
        let sw = src.width as usize;
        let src_px = src.pixels();
        let dst_px = dst.pixels_mut();
        for y in 0..src.height as usize {
            let sy = y * sw;
            let dy = (oy as usize + y) * dw + ox as usize;
            dst_px[dy..dy + sw].copy_from_slice(&src_px[sy..sy + sw]);
        }
    };
    blit(&mut canvas, &strip, pad, pad);
    blit(&mut canvas, &body, pad, pad + strip.height);
    let sub_y = pad + strip.height + (body.height - 9 - 32 * 2 - 2);
    blit(&mut canvas, &sub, pad + body.width - 4, sub_y);
    crate::parity::write_png(out, total_w as u32, total_h as u32, &canvas.to_rgba())?;
    println!(
        "rendered ctx menu strip={}x{} body={}x{} sub={}x{} to {out}",
        strip.width, strip.height, body.width, body.height, sub.width, sub.height
    );
    Ok(())
}

fn check_media_sort(root: &Path) -> R<()> {
    use crate::view::ListView;
    let dir = root.join("Bilder");
    std::fs::create_dir(&dir)?;
    std::fs::create_dir(dir.join("folder"))?;
    for (name, side) in [("alpha.png", 64), ("item2.png", 16), ("item10.png", 16)] {
        std::fs::write(dir.join(name), png_bytes(side, 40, 120, 255)?)?;
    }
    let mut v = ListView::open(&dir.to_string_lossy())?;
    let dims = ColumnId::Dimensions;
    let visible = |v: &ListView| v.visible_columns().iter().any(|c| c.id == dims);
    require(visible(&v), "Pictures dimensions missing")?;
    let menu = columns::menu::build_header_menu(v.cols(), true)?;
    require(!menu.labels().is_empty(), "template header menu empty")?;
    columns::toggle_column_visibility(v.cols_mut(), dims);
    require(!visible(&v), "could not hide dimensions")?;
    columns::toggle_column_visibility(v.cols_mut(), dims);
    require(
        visible(&v) && v.columns == settings::default_columns(),
        "template changed general columns",
    )?;
    let names = |v: &ListView| {
        (0..v.listing.len())
            .map(|i| v.listing.name(i))
            .collect::<Vec<_>>()
    };
    v.set_sort(ColumnId::Size, false);
    let order = names(&v);
    require(
        order.last().is_some_and(|s| s == "folder")
            // Stock keeps equal sizes A to Z, also when descending.
            && order.iter().position(|s| s == "item2.png")
                < order.iter().position(|s| s == "item10.png"),
        "Size descending ties or folders",
    )?;
    v.set_sort(ColumnId::Type, false);
    require(
        names(&v) == ["folder", "item10.png", "item2.png", "alpha.png"],
        "Type descending ties or folders",
    )?;
    for (asc, expected) in [
        (true, ["folder", "item2.png", "item10.png", "alpha.png"]),
        (false, ["alpha.png", "item10.png", "item2.png", "folder"]),
    ] {
        v.set_sort(dims, asc);
        let start = Instant::now();
        while names(&v) != expected && start.elapsed() < Duration::from_secs(5) {
            v.poll_property_sort();
            std::thread::sleep(Duration::from_millis(5));
        }
        require(
            names(&v) == expected,
            &format!("dimensions sort {asc}: {:?}", names(&v)),
        )?;
    }
    println!(
        "PASS Pictures header toggles and numeric dimension sort, natural ties and folder placement for Dimensions, Size and Type"
    );
    Ok(())
}

pub fn selftest(scratch: &Path) -> R<()> {
    let canonical = scratch.canonicalize()?;
    let scratch = std::path::PathBuf::from(canonical.to_string_lossy().trim_start_matches(r"\\?\"));
    let root = scratch.join(format!(
        "views-selftest-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir(root.join("alpha_dir"))?;
    std::fs::write(root.join("alpha.txt"), b"hello")?;
    std::fs::write(root.join("beta.txt"), b"world")?;
    std::fs::write(root.join("gamma.txt"), b"gamma")?;
    std::fs::write(root.join("sample.png"), tiny_png_bytes(30, 140, 220)?)?;
    std::fs::write(root.join("zebra.png"), tiny_png_bytes(220, 90, 40)?)?;
    check_media_sort(&root)?;
    std::fs::remove_dir_all(root.join("Bilder"))?;
    let settings_path = root.join("settings.json");

    let hwnd = window::test_window_sized(&root.to_string_lossy(), 1200, 720)?;
    let res: R<()> = (|| {
        let p0 = paint_ms(hwnd);
        println!("PASS initial paint ({p0:.2} ms)");

        // 1. Column drag-resize, auto-fit double-click, reorder drag, and header menu build.
        let t1 = Instant::now();
        send_mouse(hwnd, WM_LBUTTONDOWN, 1, 548, 148);
        send_mouse(hwnd, WM_MOUSEMOVE, 1, 648, 148);
        send_mouse(hwnd, WM_LBUTTONUP, 0, 648, 148);
        let w_after_drag = window::with_app(|a| a.view().cols()[0].width).unwrap_or(0);
        require(
            w_after_drag == 348,
            &format!("expected Name width 348 after drag, got {w_after_drag}"),
        )?;

        send_mouse(hwnd, WM_LBUTTONDBLCLK, 1, 648, 148);
        let w_after_fit = window::with_app(|a| a.view().cols()[0].width).unwrap_or(0);
        require(
            w_after_fit >= 40 && w_after_fit != 348,
            &format!("expected auto-fit to adjust Name width, got {w_after_fit}"),
        )?;

        // Reorder Modified (second column) past Size (end)
        let mod_mid = window::with_app(|a| {
            let vis = a.view().visible_columns();
            (vis[1].cell_left + vis[1].divider_x) / 2
        })
        .unwrap_or(620);
        let end_x = window::with_app(|a| a.view().visible_columns().last().unwrap().divider_x + 40)
            .unwrap_or(950);
        send_mouse(hwnd, WM_LBUTTONDOWN, 1, mod_mid, 148);
        send_mouse(hwnd, WM_MOUSEMOVE, 1, end_x, 148);
        send_mouse(hwnd, WM_LBUTTONUP, 0, end_x, 148);
        let vis_order: Vec<ColumnId> = window::with_app(|a| {
            a.view()
                .visible_columns()
                .into_iter()
                .map(|c| c.id)
                .collect()
        })
        .unwrap_or_default();
        require(
            vis_order
                == vec![
                    ColumnId::Name,
                    ColumnId::Type,
                    ColumnId::Size,
                    ColumnId::Modified,
                ],
            &format!("unexpected column order after drag: {vis_order:?}"),
        )?;

        let specs = window::with_app(|a| a.view().cols().to_vec()).unwrap_or_default();
        let hdr_menu = columns::menu::build_header_menu(&specs, true)?;
        let labels = hdr_menu.labels();
        let at = |label: &str| labels.iter().position(|l| l == label);
        require(
            labels.first().map(String::as_str) == Some("Größe der Spalte anpassen")
                && labels.get(1).map(String::as_str) == Some("Größe aller Spalten anpassen")
                && at("Name")
                    .is_some_and(|i| columns::menu::menu_item_checked(&hdr_menu, i as u32))
                && at("Änderungsdatum")
                    .is_some_and(|i| columns::menu::menu_item_checked(&hdr_menu, i as u32))
                && at("Erstelldatum")
                    .is_some_and(|i| !columns::menu::menu_item_checked(&hdr_menu, i as u32))
                && at("Autoren")
                    .is_some_and(|i| !columns::menu::menu_item_checked(&hdr_menu, i as u32))
                && at("Markierungen")
                    .is_some_and(|i| !columns::menu::menu_item_checked(&hdr_menu, i as u32))
                && at("Titel")
                    .is_some_and(|i| !columns::menu::menu_item_checked(&hdr_menu, i as u32))
                && at("Weitere...").is_some(),
            &format!(
                "header menu should list the fit entries, the columns and Weitere...: {labels:?}"
            ),
        )?;
        println!(
            "PASS stage 2 columns: resize->348, auto-fit->{w_after_fit}, reorder, header menu (fit entries, Weitere...) ({:.2} ms)",
            t1.elapsed().as_secs_f64() * 1000.0
        );

        // 2. Rubber-band selection + Ctrl-add.
        let t2 = Instant::now();
        // Start in empty right area of Details rows 0..3, drag into Name column
        send_mouse(hwnd, WM_LBUTTONDOWN, 1, 1050, ROWS_TOP + 10);
        send_mouse(hwnd, WM_MOUSEMOVE, 1, 350, ROWS_TOP + 70);
        send_mouse(hwnd, WM_LBUTTONUP, 0, 350, ROWS_TOP + 70);
        let rb_count = window::with_app(|a| a.view().selection.rows.len()).unwrap_or(0);
        require(
            rb_count >= 2,
            &format!("rubber band should select multiple rows, got {rb_count}"),
        )?;
        with_ctrl(|| {
            send_mouse(hwnd, WM_LBUTTONDOWN, 1 | 0x8, 1050, ROWS_TOP + 115);
            send_mouse(hwnd, WM_MOUSEMOVE, 1 | 0x8, 350, ROWS_TOP + 150);
            send_mouse(hwnd, WM_LBUTTONUP, 0, 350, ROWS_TOP + 150);
        })?;
        let rb_ctrl_count = window::with_app(|a| a.view().selection.rows.len()).unwrap_or(0);
        require(
            rb_ctrl_count > rb_count,
            &format!("Ctrl+rubber band should add rows ({rb_count} -> {rb_ctrl_count})"),
        )?;
        println!(
            "PASS stage 3 rubber band: {rb_count} -> {rb_ctrl_count} with Ctrl ({:.2} ms)",
            t2.elapsed().as_secs_f64() * 1000.0
        );

        // Beside a short name: a click selects the row, a drag starts a marquee, and a right
        // click takes it for empty space.
        let (blank_x, name_x, row, row_y) = window::with_app(|a| {
            let layout = a.layout;
            let view = a.view();
            let columns = view.visible_columns_for(layout);
            let name = columns
                .iter()
                .find(|c| c.id == crate::settings::ColumnId::Name)?;
            let row = (1..view.listing.len().min(6)).min_by_key(|&i| view.listing.name(i).len())?;
            let row_y = ROWS_TOP + row as i32 * crate::density::row_h() + 10 - view.scroll_px;
            Some((name.divider_x - 5, name.text_x + 4, row, row_y))
        })
        .flatten()
        .ok_or("no Name column")?;
        let selected = || {
            window::with_app(|a| a.view().selection.rows.iter().copied().collect::<Vec<_>>())
                .unwrap_or_default()
        };
        let blank_at =
            |x| window::with_app(|a| a.view().name_blank_at(x, row_y, a.layout)).flatten();
        require(
            blank_at(blank_x) == Some(row) && blank_at(name_x).is_none(),
            &format!(
                "name area of row {row}: {:?} {:?}",
                blank_at(blank_x),
                blank_at(name_x)
            ),
        )?;
        send_mouse(hwnd, WM_LBUTTONDOWN, 1, blank_x, row_y);
        send_mouse(hwnd, WM_LBUTTONUP, 0, blank_x, row_y);
        require(
            selected() == [row],
            &format!(
                "a click beside a name should select the row: {:?}",
                selected()
            ),
        )?;
        send_mouse(hwnd, WM_LBUTTONDOWN, 1, blank_x, row_y);
        send_mouse(hwnd, WM_MOUSEMOVE, 1, blank_x + 40, row_y + 50);
        let marquee = window::with_app(|a| a.rubber_band_dragging()).unwrap_or(false);
        send_mouse(hwnd, WM_LBUTTONUP, 0, blank_x + 40, row_y + 50);
        require(
            marquee && selected().len() >= 2,
            &format!("a drag beside a name should be a marquee: {:?}", selected()),
        )?;
        let client = Some((blank_x - CONTENT_X, row_y));
        let _ = window::menu_snapshot(client);
        require(
            selected().is_empty(),
            &format!("a right click beside a name should clear: {:?}", selected()),
        )?;
        let _ = window::menu_snapshot(Some((name_x - CONTENT_X, row_y)));
        require(
            selected() == [row],
            &format!("a right click on a name should select it: {:?}", selected()),
        )?;
        println!("PASS space beside a name: click selects, drag marks, right click clears");

        // 3. Type-ahead.
        let t3 = Instant::now();
        send_char(hwnd, 'z');
        send_char(hwnd, 'e');
        send_char(hwnd, 'b');
        let ta_name =
            window::with_app(|a| a.view().selection.focus.map(|i| a.view().listing.name(i)))
                .flatten();
        require(
            ta_name.as_deref() == Some("zebra.png"),
            &format!("type-ahead 'zeb' should jump to zebra.png, got {ta_name:?}"),
        )?;
        println!(
            "PASS stage 3 type-ahead: 'zeb' -> zebra.png ({:.2} ms)",
            t3.elapsed().as_secs_f64() * 1000.0
        );

        // 4. View modes, Anzeigen menu, Ctrl+Shift+1..8, Ctrl+Wheel zoom, 2D nav, async thumbnails.
        let t4 = Instant::now();
        let vm_menu = commandbar::build_view_menu(
            ViewMode::Details,
            Default::default(),
            crate::details_pane::RightPaneMode::None,
        )?;
        require(
            commandbar::menu_item_count(&vm_menu) == 13
                && commandbar::menu_item_checked(&vm_menu, 5),
            "Anzeigen menu should have 13 items with Details checked",
        )?;

        for (idx, expected) in ViewMode::ALL.iter().enumerate() {
            reforge_win::frame::test_key(hwnd, (b'1' + idx as u8) as u16, true, true)?;
            let got = window::with_app(|a| a.view().view_mode);
            require(
                got == Some(*expected),
                &format!("Ctrl+Shift+{} expected {expected:?}, got {got:?}", idx + 1),
            )?;
            let _ = paint_ms(hwnd);
        }

        // Switch to LargeIcons and wait for real thumbnails
        reforge_win::frame::test_key(hwnd, b'2' as u16, true, true)?;
        paint_ms(hwnd);
        let settled = pump_until(3000, || {
            window::with_app(|a| a.view().pending_thumbs() == 0).unwrap_or(true)
        });
        require(settled, "thumbnails did not settle within 3s")?;
        paint_ms(hwnd);
        let (cache_entries, cache_bytes) =
            window::with_app(|a| a.view().thumb_cache_stats()).unwrap_or((0, 0));
        require(
            cache_entries > 0 && cache_bytes > 0,
            &format!(
                "expected ThumbnailService cache to decode real bitmaps ({cache_entries} entries, {cache_bytes} B)"
            ),
        )?;

        // 2D keyboard navigation in LargeIcons
        press_key(hwnd, VK_HOME.0);
        press_key(hwnd, VK_RIGHT.0);
        let after_right = window::with_app(|a| a.view().selection.focus).flatten();
        require(
            after_right == Some(1),
            &format!("expected focus 1 after VK_RIGHT, got {after_right:?}"),
        )?;

        // Rename target works in icon mode
        require(
            window::with_app(|a| a.view().rename_target().is_some()).unwrap_or(false),
            "expected rename_target in LargeIcons mode",
        )?;

        // Ctrl+MouseWheel zoom up (LargeIcons -> ExtraLargeIcons) and down (-> LargeIcons)
        // SAFETY: sends wheel zoom message directly to our own window.
        unsafe {
            SendMessageW(
                hwnd,
                WM_MOUSEWHEEL,
                Some(WPARAM(((120i16 as u16 as usize) << 16) | 0x0008)),
                Some(LPARAM(0)),
            );
        }
        require(
            window::with_app(|a| a.view().view_mode) == Some(ViewMode::ExtraLargeIcons),
            "Ctrl+Wheel up from LargeIcons should zoom to ExtraLargeIcons",
        )?;
        // SAFETY: sends wheel zoom out message directly to our own window.
        unsafe {
            SendMessageW(
                hwnd,
                WM_MOUSEWHEEL,
                Some(WPARAM((((-120i16) as u16 as usize) << 16) | 0x0008)),
                Some(LPARAM(0)),
            );
        }
        require(
            window::with_app(|a| a.view().view_mode) == Some(ViewMode::LargeIcons),
            "Ctrl+Wheel down from ExtraLargeIcons should zoom back to LargeIcons",
        )?;
        println!(
            "PASS stage 4 view modes, Ctrl+Shift+1..8, Ctrl+Wheel, 2D nav, thumbs ({cache_entries} entries, {cache_bytes} B, {:.2} ms)",
            t4.elapsed().as_secs_f64() * 1000.0
        );

        // 5. Settings round-trip with temporary settings file.
        let t5 = Instant::now();
        let saved = Settings {
            version: settings::CURRENT_VERSION,
            window: Some(WindowRect {
                x: 42,
                y: 55,
                width: 1200,
                height: 720,
                maximized: false,
            }),
            tabs: vec![SavedLocation::Folder {
                path: root.to_string_lossy().to_string(),
            }],
            active_tab: 0,
            sort: settings::SavedSort {
                column: ColumnId::Size,
                ascending: false,
            },
            columns: specs,
            view_mode: ViewMode::LargeIcons,
            ..Default::default()
        };
        let saver = SettingsSaver::start(settings_path.clone());
        saver.flush_save(saved.clone());
        let mut loader = SettingsLoader::start(Some(settings_path.clone()), None);
        let mut loaded = None;
        for _ in 0..500 {
            if let Some(s) = loader.try_take() {
                loaded = Some(s);
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let loaded = loaded
            .ok_or("async settings loader did not return")?
            .settings;
        require(
            loaded.view_mode == ViewMode::LargeIcons
                && loaded.sort == saved.sort
                && loaded.columns == saved.columns,
            "loaded settings did not match saved settings",
        )?;
        println!(
            "PASS stage 1 settings round-trip via {} ({:.2} ms)",
            settings_path.display(),
            t5.elapsed().as_secs_f64() * 1000.0
        );
        Ok(())
    })();

    // SAFETY: closes our own test window.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    let _ = std::fs::remove_dir_all(&root);
    res
}

/// Measure scrolling, repaint, and thumbnail latencies on `dir` (creates 20,000 PNGs if `--create-20k`).
pub fn benchmark(dir: &Path, create_20k: bool) -> R<()> {
    let canonical = dir.canonicalize()?;
    let dir = std::path::PathBuf::from(canonical.to_string_lossy().trim_start_matches(r"\\?\"));
    let bench_dir = if create_20k {
        let d = dir.join(format!(
            "views-bench-20k-{}",
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        std::fs::create_dir_all(&d)?;
        let png_bytes = tiny_png_bytes(60, 150, 230)?;
        let t_create = Instant::now();
        for i in 0..20_000usize {
            let p = d.join(format!("img_{i:05}.png"));
            std::fs::write(p, &png_bytes)?;
        }
        println!(
            "created 20,000 PNGs in {} in {:.1} ms",
            d.display(),
            t_create.elapsed().as_secs_f64() * 1000.0
        );
        d
    } else {
        dir.to_path_buf()
    };

    let hwnd = window::test_window_sized(&bench_dir.to_string_lossy(), 1902, 1030)?;
    let res: R<()> = (|| {
        let first_details = paint_ms(hwnd);
        println!("Details first paint (20k entries): {first_details:.2} ms");

        for (vk, label) in [
            (b'3' as u16, "MediumIcons (48px)"),
            (b'2' as u16, "LargeIcons (96px)"),
            (b'1' as u16, "ExtraLargeIcons (256px)"),
        ] {
            reforge_win::frame::test_key(hwnd, vk, true, true)?;
            let switch_paint = paint_ms(hwnd);
            let t_thumbs = Instant::now();
            let mut first_thumb_ms = None;
            let mut msg = MSG::default();
            while t_thumbs.elapsed() < Duration::from_secs(15) {
                // SAFETY: pumps UI messages so thumbnail notifications arrive.
                unsafe {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                let (cached, _) =
                    window::with_app(|a| a.view().thumb_cache_stats()).unwrap_or((0, 0));
                if first_thumb_ms.is_none() && cached > 0 {
                    first_thumb_ms = Some(t_thumbs.elapsed().as_secs_f64() * 1000.0);
                }
                let pending = window::with_app(|a| a.view().pending_thumbs()).unwrap_or(0);
                if pending == 0 && cached > 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            let all_visible_ms = t_thumbs.elapsed().as_secs_f64() * 1000.0;
            let settled_paint = paint_ms(hwnd);

            let t_scroll = Instant::now();
            for _ in 0..10 {
                // SAFETY: sends wheel scroll message directly to our test window.
                unsafe {
                    SendMessageW(
                        hwnd,
                        WM_MOUSEWHEEL,
                        Some(WPARAM(((-120i16) as u16 as usize) << 16)),
                        Some(LPARAM(0)),
                    );
                }
            }
            let scroll_repaint = paint_ms(hwnd);
            let scroll_total = t_scroll.elapsed().as_secs_f64() * 1000.0;
            let (entries, bytes) =
                window::with_app(|a| a.view().thumb_cache_stats()).unwrap_or((0, 0));
            println!(
                "{label}: switch+fallback {switch_paint:.2} ms | first thumb {:.1} ms | all visible {all_visible_ms:.1} ms | settled repaint {settled_paint:.2} ms | 10-notch scroll {scroll_total:.2} ms (repaint {scroll_repaint:.2} ms) | cache {entries} entries, {:.2} MB",
                first_thumb_ms.unwrap_or(-1.0),
                bytes as f64 / (1024.0 * 1024.0),
            );
        }
        Ok(())
    })();

    // SAFETY: destroys only our own test window.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    if create_20k {
        let t_del = Instant::now();
        let _ = std::fs::remove_dir_all(&bench_dir);
        println!(
            "deleted 20,000 scratch PNGs in {:.1} ms",
            t_del.elapsed().as_secs_f64() * 1000.0
        );
    }
    res
}
