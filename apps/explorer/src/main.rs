// Product builds use `--features gui`: a GUI program with no console window next to the real window.
// Development builds keep the console so the test modes (--render, --autotest) can print results.
#![cfg_attr(all(windows, feature = "gui"), windows_subsystem = "windows")]

//! Reforge File Explorer.
//!
//! Interactive details window with Windows shell file work and an offscreen parity renderer.
//!   reforge-explorer --render <dir> --out <png> [--size WxH] [--select NAME] [--compare <ref.png>] [--probe]
//!   reforge-explorer --fileops-selftest <scratch_dir>
//!   reforge-explorer --single-selftest <scratch_dir>

#[cfg(not(windows))]
fn main() {
    eprintln!("reforge-explorer runs on Windows only");
}

// The shared building blocks live in `reforge-kit`; the Explorer keeps using them under the old names.
#[cfg(windows)]
pub(crate) use reforge_kit::glyphs as nav_glyphs;
#[cfg(windows)]
pub(crate) use reforge_kit::uitext;
#[cfg_attr(not(windows), allow(unused_imports))]
pub(crate) use reforge_kit::{checkbox, density, flyout_menu, menu_icons, scrollbar};
#[cfg_attr(not(windows), allow(dead_code))]
mod address_list;
#[cfg(windows)]
mod address_parity;
#[cfg(windows)]
mod chrome;
#[cfg_attr(not(windows), allow(dead_code))]
mod cmdbar_layout;
#[cfg(windows)]
mod cmdbar_sprites;
#[cfg(windows)]
mod cmdbar_test;
#[cfg_attr(not(windows), allow(dead_code))]
mod col_filter;
#[cfg(windows)]
mod col_filter_ui;
#[cfg_attr(not(windows), allow(dead_code))]
mod columns;
#[cfg(windows)]
mod commandbar;
#[cfg(windows)]
mod confirm_test;
#[cfg_attr(not(windows), allow(dead_code))]
mod context_menu_ui;
#[cfg(windows)]
mod crumb_menu;
#[cfg_attr(not(windows), allow(dead_code))]
mod crumbs;
#[cfg(windows)]
mod cut_state;
#[cfg_attr(not(windows), allow(dead_code))]
mod details_dialog;
#[cfg(windows)]
mod details_dialog_ui;
#[cfg_attr(not(windows), allow(dead_code))]
mod details_pane;
#[cfg_attr(not(windows), allow(dead_code))]
mod field;
#[cfg(windows)]
mod filework;
#[cfg(windows)]
mod filework_test;
#[cfg_attr(not(windows), allow(dead_code))]
mod film_strip;
#[cfg_attr(not(windows), allow(dead_code))]
mod film_strip_169;
#[cfg_attr(not(windows), allow(dead_code))]
mod film_strip_table;
#[cfg(windows)]
mod flyout_test;
mod folder_template;
#[cfg(windows)]
mod frame;
#[cfg_attr(not(windows), allow(dead_code))]
mod fullscreen;
#[cfg_attr(not(windows), allow(dead_code))]
mod gallery_view;
#[cfg(windows)]
mod group_probe;
#[cfg(windows)]
mod group_ranges;
#[cfg_attr(not(windows), allow(dead_code))]
mod grouping;
#[cfg_attr(not(windows), allow(dead_code))]
mod home_view;
#[cfg_attr(not(windows), allow(dead_code))]
mod hover;
#[cfg(windows)]
mod hover_test;
#[cfg_attr(not(windows), allow(dead_code))]
mod kbfocus;
#[cfg_attr(not(windows), allow(dead_code))]
mod launch;
#[cfg_attr(not(windows), allow(dead_code))]
mod menu_keys;
#[cfg(windows)]
mod more_overflow;
mod namespace_view;
#[cfg_attr(not(windows), allow(dead_code))]
mod nav;
#[cfg(windows)]
mod nav_probe;
#[cfg_attr(not(windows), allow(dead_code))]
mod nav_tree;
#[cfg(windows)]
mod open_test;
#[cfg(windows)]
mod parity;
#[cfg(any(windows, test))]
mod polish;
#[cfg(windows)]
mod polish_test;
#[cfg_attr(not(windows), allow(dead_code))]
mod preview;
#[cfg(windows)]
mod preview_test;
#[cfg(windows)]
mod prewarm_test;
#[cfg(windows)]
mod scroll_preview_test;
#[cfg_attr(not(windows), allow(dead_code))]
mod search;
mod sel_dim;
#[cfg(any(windows, test))]
mod selection;
#[cfg_attr(not(windows), allow(dead_code))]
mod selection_ui;
#[cfg_attr(not(windows), allow(dead_code))]
mod settings;
#[cfg(windows)]
mod single;
#[cfg(windows)]
mod single_test;
#[cfg(windows)]
mod soak_test;
#[cfg(windows)]
mod strip_surfaces;
#[cfg_attr(not(windows), allow(dead_code))]
mod subfolders;
#[cfg_attr(not(windows), allow(dead_code))]
mod tabs;
#[cfg(windows)]
mod text_fit;
#[cfg_attr(not(windows), allow(dead_code))]
mod this_pc_sort;
#[cfg_attr(not(windows), allow(dead_code))]
mod this_pc_view;
#[cfg_attr(not(windows), allow(dead_code))]
mod tooltip;
#[cfg(windows)]
mod uia;
#[cfg(windows)]
mod undo_test;
#[cfg(windows)]
mod view;
#[cfg_attr(not(windows), allow(dead_code))]
mod view_modes;
#[cfg(windows)]
mod views_test;
#[cfg(windows)]
mod window;

/// `(full path, modified time, lowercase extension)` of every image WIC decodes directly.
#[cfg(windows)]
type ThumbImage = (String, u64, String);

#[cfg(windows)]
fn list_thumb_images(dir: &std::path::Path) -> Result<Vec<ThumbImage>, Box<dyn std::error::Error>> {
    use reforge_shell::thumbnails::is_direct_wic_extension;
    let listing = reforge_shell::read_dir(&dir.to_string_lossy())?;
    let mut images = Vec::new();
    for i in 0..listing.len() {
        let entry = listing.entry(i);
        if entry.is_dir() {
            continue;
        }
        let name = listing.name(i);
        let ext = std::path::Path::new(&name)
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if is_direct_wic_extension(&ext) {
            let full = dir.join(&name).to_string_lossy().into_owned();
            images.push((full, entry.modified, ext));
        }
    }
    Ok(images)
}

/// `--thumb-compare <dir>`: decode the same images through WIC and through the in-process
/// PNG/JPEG decoder on one thread and report time per image, fallbacks and pixel differences.
#[cfg(windows)]
fn thumb_compare(
    dir: &std::path::Path,
    count: usize,
    size: i32,
    offset: usize,
    only: Option<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    use reforge_win::{fast_decode, media_meta::MediaWorker};
    use std::time::Instant;

    let mut images = list_thumb_images(dir)?;
    if let Some(ext) = &only {
        images.retain(|(_, _, e)| e == ext);
    }
    if images.is_empty() {
        return Err("no matching images found in directory".into());
    }
    let start = offset.min(images.len().saturating_sub(count));
    let slice = &images[start..(start + count).min(images.len())];
    let worker = MediaWorker::start()?;
    let mut scratch = fast_decode::DecodeScratch::default();
    // Warm the file cache and both decoders so the timings compare decode work, not disk reads.
    for (path, _, ext) in slice {
        let _ = worker.decode_thumbnail_with(path, size, ext, false);
        let _ = fast_decode::decode_thumbnail(&mut scratch, std::path::Path::new(path), ext, size);
    }
    let (mut wic_ms, mut fast_ms) = (0.0f64, 0.0f64);
    let (mut fast_only_wic_ms, mut fast_only_ms) = (0.0f64, 0.0f64);
    let (mut fell_back, mut size_mismatch, mut compared) = (0usize, 0usize, 0usize);
    let (mut sum_abs, mut max_abs, mut channels) = (0u64, 0u32, 0u64);
    let mut worst: Option<(String, f64)> = None;
    for (path, _, ext) in slice {
        let t = Instant::now();
        let wic = worker.decode_thumbnail_with(path, size, ext, false);
        let wic_t = t.elapsed().as_secs_f64() * 1000.0;
        wic_ms += wic_t;
        let t = Instant::now();
        let fast =
            fast_decode::decode_thumbnail(&mut scratch, std::path::Path::new(path), ext, size);
        let fast_t = t.elapsed().as_secs_f64() * 1000.0;
        let Some(fast) = fast else {
            fell_back += 1;
            fast_ms += wic_t;
            continue;
        };
        fast_ms += fast_t;
        fast_only_wic_ms += wic_t;
        fast_only_ms += fast_t;
        let Some(wic) = wic else { continue };
        if (wic.w, wic.h) != (fast.w as i32, fast.h as i32) {
            size_mismatch += 1;
            println!(
                "size mismatch {path}: wic {}x{} fast {}x{}",
                wic.w, wic.h, fast.w, fast.h
            );
            continue;
        }
        compared += 1;
        let (mut file_sum, mut file_n) = (0u64, 0u64);
        for (a, b) in wic.bgra.iter().zip(&fast.bgra) {
            for (x, y) in a.to_le_bytes().into_iter().zip(b.to_le_bytes()) {
                let d = u32::from(x.abs_diff(y));
                sum_abs += u64::from(d);
                file_sum += u64::from(d);
                file_n += 1;
                max_abs = max_abs.max(d);
            }
        }
        channels += file_n;
        let mean = file_sum as f64 / file_n.max(1) as f64;
        if worst.as_ref().is_none_or(|(_, m)| mean > *m) {
            worst = Some((path.clone(), mean));
        }
    }
    let n = slice.len();
    println!(
        "thumb-compare: dir={} offset={start} count={n} size={size}",
        dir.display()
    );
    println!(
        "WIC only:         {wic_ms:8.2} ms total | {:6.3} ms/img",
        wic_ms / n as f64
    );
    println!(
        "fast (fallbacks run WIC): {fast_ms:8.2} ms total | {:6.3} ms/img | {fell_back}/{n} fell back to WIC",
        fast_ms / n as f64
    );
    let fast_n = n - fell_back;
    if fast_n > 0 {
        println!(
            "on the {fast_n} fast images: WIC {:6.3} ms/img vs fast {:6.3} ms/img ({:.2}x)",
            fast_only_wic_ms / fast_n as f64,
            fast_only_ms / fast_n as f64,
            fast_only_wic_ms / fast_only_ms.max(1e-9)
        );
    }
    println!(
        "size mismatches: {size_mismatch} | compared {compared} | mean abs diff {:.3} | max abs diff {max_abs} (per 8-bit channel, premultiplied)",
        sum_abs as f64 / channels.max(1) as f64
    );
    if let Some((path, mean)) = worst {
        println!("largest mean diff: {mean:.3} in {path}");
    }
    Ok(())
}

#[cfg(windows)]
fn thumb_bench(
    dir: &std::path::Path,
    count: usize,
    size: i32,
    offset: usize,
    cache_dir_arg: Option<std::path::PathBuf>,
) -> Result<(), Box<dyn std::error::Error>> {
    use reforge_shell::thumbnails::ThumbnailService;
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };

    let images = list_thumb_images(dir)?;
    if images.is_empty() {
        return Err("no WIC-supported images found in directory".into());
    }
    let start = if offset + count <= images.len() {
        offset
    } else if images.len() > count {
        images.len() - count
    } else {
        0
    };
    let slice = &images[start..(start + count).min(images.len())];
    let n = slice.len();
    let noop: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});

    println!(
        "thumb-bench: dir={} total_images={} offset={start} count={n} size={size}",
        dir.display(),
        images.len()
    );

    // 1. Cold pass (no disk cache, empty RAM cache).
    let cold_svc = ThumbnailService::start_with_cache_dir(noop.clone(), None);
    let t0 = Instant::now();
    for (path, mtime, ext) in slice {
        let _ = cold_svc.get_or_request(path, path, size, *mtime, ext, true);
    }
    while cold_svc.pending() > 0 {
        std::thread::sleep(Duration::from_millis(1));
    }
    let cold_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let (cold_entries, cold_bytes) = cold_svc.cache_stats();
    drop(cold_svc);
    println!(
        "cold (no disk cache):   {cold_ms:7.2} ms total | {:6.3} ms/img | {cold_entries}/{n} cached ({} KB)",
        cold_ms / n as f64,
        cold_bytes / 1024
    );

    // 2. Populate persistent disk cache in an isolated temp directory.
    let owned_dir = cache_dir_arg.is_none();
    let cache_dir = cache_dir_arg.unwrap_or_else(|| {
        std::env::temp_dir().join(format!("reforge-thumb-bench-cache-{}", std::process::id()))
    });
    let _ = std::fs::remove_dir_all(&cache_dir);
    {
        let pop_svc = ThumbnailService::start_with_cache_dir(noop.clone(), Some(cache_dir.clone()));
        pop_svc.wait_disk_ready();
        for (path, mtime, ext) in slice {
            let _ = pop_svc.get_or_request(path, path, size, *mtime, ext, true);
        }
        while pop_svc.pending() > 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        pop_svc.flush_disk();
    }

    let mut disk_bytes = 0u64;
    if let Ok(rd) = std::fs::read_dir(&cache_dir) {
        for e in rd.flatten() {
            disk_bytes += e.metadata().map_or(0, |m| m.len());
        }
    }

    // 3. Disk-cache warm pass (fresh ThumbnailService, empty RAM cache).
    let warm_svc = ThumbnailService::start_with_cache_dir(noop.clone(), Some(cache_dir.clone()));
    warm_svc.wait_disk_ready();
    let t1 = Instant::now();
    for (path, mtime, ext) in slice {
        let _ = warm_svc.get_or_request(path, path, size, *mtime, ext, true);
    }
    while warm_svc.pending() > 0 {
        std::thread::sleep(Duration::from_millis(1));
    }
    let disk_ms = t1.elapsed().as_secs_f64() * 1000.0;
    let (disk_entries, _) = warm_svc.cache_stats();
    println!(
        "warm (disk cache):      {disk_ms:7.2} ms total | {:6.3} ms/img | {disk_entries}/{n} hits (pack {} KB)",
        disk_ms / n as f64,
        disk_bytes / 1024
    );

    // 4. RAM-cache warm pass (same ThumbnailService).
    let t2 = Instant::now();
    let mut ram_hits = 0usize;
    for (path, mtime, ext) in slice {
        if let Some(Some(_)) = warm_svc.get_or_request(path, path, size, *mtime, ext, true) {
            ram_hits += 1;
        }
    }
    let ram_us = t2.elapsed().as_secs_f64() * 1_000_000.0;
    println!(
        "warm (RAM cache):       {:7.3} ms total | {:6.3} us/img | {ram_hits}/{n} hits",
        ram_us / 1000.0,
        ram_us / n as f64
    );
    drop(warm_svc);

    // 5. Idle pre-warm of the same images into a fresh disk cache at background priority, then a
    // cold-RAM visit that should find everything on disk.
    let prewarm_dir = cache_dir.with_file_name(format!(
        "reforge-thumb-bench-prewarm-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&prewarm_dir);
    {
        let svc = ThumbnailService::start_with_cache_dir(noop.clone(), Some(prewarm_dir.clone()));
        svc.wait_disk_ready();
        let cpu0 = reforge_win::process::cpu_time();
        let t3 = Instant::now();
        svc.prewarm_folder(
            slice
                .iter()
                .map(
                    |(path, modified, ext)| reforge_shell::thumbnails::PrewarmItem {
                        path: path.clone(),
                        extension: ext.clone(),
                        modified: *modified,
                    },
                )
                .collect(),
            size,
        );
        let finished = svc.wait_prewarm(Duration::from_secs(120));
        svc.flush_disk();
        let wall_ms = t3.elapsed().as_secs_f64() * 1000.0;
        let cpu_ms = (reforge_win::process::cpu_time().saturating_sub(cpu0)).as_secs_f64() * 1000.0;
        let st = svc.prewarm_stats();
        println!(
            "idle pre-warm:          {wall_ms:7.2} ms wall incl. 150 ms quiet wait | {cpu_ms:7.2} ms CPU | done {} cached {} failed {} finished {finished}",
            st.done, st.skipped_cached, st.failed
        );
    }
    {
        let svc = ThumbnailService::start_with_cache_dir(noop, Some(prewarm_dir.clone()));
        svc.wait_disk_ready();
        let t4 = Instant::now();
        for (path, mtime, ext) in slice {
            let _ = svc.get_or_request(path, path, size, *mtime, ext, true);
        }
        while svc.pending() > 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        let ms = t4.elapsed().as_secs_f64() * 1000.0;
        let (entries, _) = svc.cache_stats();
        println!(
            "visit after pre-warm:   {ms:7.2} ms total | {:6.3} ms/img | {entries}/{n} in RAM",
            ms / n as f64
        );
    }
    let _ = std::fs::remove_dir_all(&prewarm_dir);

    if owned_dir {
        let _ = std::fs::remove_dir_all(&cache_dir);
    }
    Ok(())
}

/// `--menu-render <prefix>`: write the Anzeigen menu and its Einblenden submenu, drawn offscreen in
/// the state of the stock capture (Große Symbole, Vorschaufenster, extensions and hidden items on),
/// to `<prefix>-view.png` and `<prefix>-show.png` for pixel comparison with `references/explorer`,
/// plus the Suchoptionen menu in its default state as `<prefix>-search.png`.
#[cfg(windows)]
fn menu_render(prefix: &str) -> Result<(), Box<dyn std::error::Error>> {
    let menu = commandbar::build_view_menu(
        settings::ViewMode::LargeIcons,
        polish::Visibility::default(),
        details_pane::RightPaneMode::Preview,
    )?;
    let sub = match menu.entries.last() {
        Some(flyout_menu::MenuEntry::Item {
            submenu: Some(entries),
            ..
        }) => flyout_menu::MenuSpec::new(entries.clone()),
        _ => return Err("the view menu has no Einblenden submenu".into()),
    };
    let search = commandbar::build_search_options_menu(Default::default());
    let item = |kind: fn(&mut context_menu_ui::ItemMenuContext)| {
        let mut ctx = context_menu_ui::ItemMenuContext {
            count: 1,
            can_copy: true,
            can_cut: true,
            can_rename: true,
            can_delete: true,
            has_paths: true,
            has_properties: true,
            ..Default::default()
        };
        kind(&mut ctx);
        context_menu_ui::build_item_menu(&ctx)
    };
    let txt = item(|_| {});
    let png = item(|c| c.single_is_image = true);
    let folder = item(|c| c.single_is_dir = true);
    let zip = item(|c| c.single_is_zip = true);
    let lnk = item(|c| {
        c.single_is_lnk = true;
        c.lnk_opens_folder = true;
    });
    let background =
        context_menu_ui::build_background_menu(&context_menu_ui::BackgroundMenuContext {
            has_clipboard_files: false,
            can_create: true,
            can_paste: false,
            has_fs_dir: true,
            has_properties: true,
            view_mode: settings::ViewMode::LargeIcons,
            sort: (settings::ColumnId::Name, true),
            group_by: grouping::GroupBy::None,
            undo_what: Some("Umbenennen"),
            new_rows: Vec::new(),
            this_pc: None,
        });
    let panels = [
        ("view", &menu),
        ("show", &sub),
        ("search", &search),
        ("ctx-txt", &txt),
        ("ctx-png", &png),
        ("ctx-folder", &folder),
        ("ctx-zipfile", &zip),
        ("ctx-lnk", &lnk),
        ("ctx-background", &background),
    ];
    for (name, spec) in panels {
        let canvas = flyout_menu::render_offscreen(spec, None).ok_or("menu render failed")?;
        let path = format!("{prefix}-{name}.png");
        parity::write_png(
            &path,
            canvas.width as u32,
            canvas.height as u32,
            &canvas.to_rgba(),
        )?;
        println!("wrote {path} ({}x{})", canvas.width, canvas.height);
        if let Some(strip) = flyout_menu::render_strip_offscreen(spec, None) {
            let path = format!("{prefix}-{name}-strip.png");
            parity::write_png(
                &path,
                strip.width as u32,
                strip.height as u32,
                &strip.to_rgba(),
            )?;
            println!("wrote {path} ({}x{})", strip.width, strip.height);
        }
    }
    Ok(())
}

#[cfg(windows)]
fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    use parity::Reference;
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--no-fast-decode") {
        reforge_win::media_meta::set_fast_decode(false);
    }
    let selftest = args
        .iter()
        .any(|a| a.starts_with("--") && a.ends_with("-selftest"));
    if selftest {
        let private = args.iter().any(|arg| {
            matches!(
                arg.as_str(),
                "--polish-selftest"
                    | "--cmdbar-selftest"
                    | "--fileops-selftest"
                    | "--shell-selftest"
                    | "--shell-extended-selftest"
            )
        });
        if private {
            reforge_win::explorer_prefs::isolate_diagnostic_clipboard()?;
        }
        // The private station cannot deliver normal dirty-rect painting or child handoffs.
        // Other tests stay on their caller's desktop and never query Paste availability.
        window::configure_selftest(private);
        single::use_test_class(std::process::id());
    }
    let _apartment = reforge_shell::ops::Apartment::new()?;
    let _ui_lifetime = window::UiLifetime;
    if args.iter().any(|a| {
        a.ends_with("-selftest")
            || matches!(
                a.as_str(),
                "--render"
                    | "--overlay-dump"
                    | "--menu-render"
                    | "--autotest"
                    | "--search-bench"
                    | "--search-compare"
                    | "--newmenu-probe"
                    | "--thumb-bench"
                    | "--thumb-compare"
                    | "--prewarm-selftest"
            )
    }) {
        tooltip::suppress();
    }
    let get = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    if let Some(path) = get("--props-dump") {
        // Print what the property system says about a path (used to check the search row text).
        for name in [
            "System.ItemPathDisplay",
            "System.ItemNameDisplay",
            "System.ItemFolderPathDisplay",
            "System.ItemFolderNameDisplay",
            "System.Size",
            "System.Media.Duration",
            "System.Image.Dimensions",
        ] {
            println!(
                "{name} = {:?}",
                reforge_win::item_props::property_texts(&path, &[name])
            );
        }
        println!(
            "folder label = {:?}",
            reforge_win::item_props::folder_path_label(&path)
        );
        println!("profile = {:?}", std::env::var("USERPROFILE"));
        return Ok(());
    }
    if let Some(reference) = get("--text-fit") {
        let colour = |flag: &str, default: u32| {
            get(flag)
                .map(|v| {
                    let n: Vec<u32> = v.split(',').filter_map(|c| c.trim().parse().ok()).collect();
                    n.first().map_or(default, |&r| {
                        r << 16
                            | n.get(1).copied().unwrap_or(0) << 8
                            | n.get(2).copied().unwrap_or(0)
                    })
                })
                .unwrap_or(default)
        };
        return text_fit::run(
            &reference,
            &get("--crop").ok_or("--crop required")?,
            &get("--text").ok_or("--text required")?,
            colour("--bg", 0x191919),
            colour("--fg", 0xffffff),
            &get("--sizes")
                .map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect())
                .unwrap_or_else(|| vec![15.0]),
        );
    }
    if let Some(property) = get("--groups-describe") {
        return group_probe::describe(&property);
    }
    if let Some(first) = get("--groups-names") {
        let at = args.iter().position(|a| a == "--groups-names").unwrap_or(0);
        let _ = first;
        return group_probe::names(&args[at + 1..]);
    }
    if let Some(location) = get("--groups-library") {
        return group_probe::library(&location);
    }
    if let Some(property) = get("--groups-classify") {
        let at = args
            .iter()
            .position(|a| a == "--groups-classify")
            .unwrap_or(0);
        return group_probe::classify(&property, &args[at + 2..]);
    }
    if let Some(i) = args.iter().position(|a| a == "--view-report") {
        for place in &args[i + 1..] {
            println!("{}", reforge_win::folder_view::report(place));
        }
        return Ok(());
    }
    if let Some(i) = args.iter().position(|a| a == "--menu-report") {
        for place in &args[i + 1..] {
            for line in reforge_win::places::menu_report(place) {
                println!("{line}");
            }
        }
        return Ok(());
    }
    if args.iter().any(|a| a == "--places-report") {
        for line in reforge_win::places::resolve_report() {
            println!("{line}");
        }
        return Ok(());
    }
    if let Some(dir) = get("--shell-selftest") {
        return window::places::selftest(std::path::Path::new(&dir));
    }
    if let Some(dir) = get("--shell-extended-selftest") {
        return window::places::extended_selftest(std::path::Path::new(&dir));
    }
    if let Some(place) = get("--shell-probe") {
        return window::places::probe(
            &place,
            std::path::Path::new(&get("--scratch").ok_or("--scratch required")?),
        );
    }
    if let Some(dir) = get("--dnd-selftest") {
        return window::dnd_selftest(std::path::Path::new(&dir));
    }
    if let Some(dir) = get("--single-selftest") {
        return single_test::run(std::path::Path::new(&dir));
    }
    if let Some(dir) = get("--fileops-selftest") {
        selection::selftest()?;
        reforge_shell::ops::fileops_selftest(std::path::Path::new(&dir))?;
        return filework_test::run(std::path::Path::new(&dir));
    }
    if let Some(dir) = get("--polish-selftest") {
        return polish_test::run(std::path::Path::new(&dir));
    }
    if let Some(dir) = get("--cmdbar-selftest") {
        return cmdbar_test::run(std::path::Path::new(&dir));
    }
    if let Some(dir) = get("--preview-selftest") {
        return preview_test::run(std::path::Path::new(&dir));
    }
    if let Some(dir) = get("--hover-selftest") {
        return hover_test::run(std::path::Path::new(&dir));
    }
    if let Some(dir) = get("--scroll-preview-selftest") {
        return scroll_preview_test::run(std::path::Path::new(&dir));
    }
    if let Some(dir) = get("--views-selftest") {
        return views_test::selftest(std::path::Path::new(&dir));
    }
    if let Some(dir) = get("--views-bench") {
        let create_20k = args.iter().any(|a| a == "--create-20k");
        return views_test::benchmark(std::path::Path::new(&dir), create_20k);
    }
    if let Some(dir) = get("--thumb-bench") {
        let count: usize = get("--count").and_then(|s| s.parse().ok()).unwrap_or(160);
        let size: i32 = get("--size").and_then(|s| s.parse().ok()).unwrap_or(90);
        let offset: usize = get("--offset").and_then(|s| s.parse().ok()).unwrap_or(2000);
        let cache_dir = get("--cache-dir").map(std::path::PathBuf::from);
        return thumb_bench(std::path::Path::new(&dir), count, size, offset, cache_dir);
    }
    if let Some(dir) = get("--thumb-compare") {
        let count: usize = get("--count").and_then(|s| s.parse().ok()).unwrap_or(160);
        let size: i32 = get("--size").and_then(|s| s.parse().ok()).unwrap_or(90);
        let offset: usize = get("--offset").and_then(|s| s.parse().ok()).unwrap_or(0);
        return thumb_compare(
            std::path::Path::new(&dir),
            count,
            size,
            offset,
            get("--ext"),
        );
    }
    if args.iter().any(|a| a == "--overlay-dump") {
        // Size of the link badge in each system image list (SHIL_LARGE 0, SMALL 1, EXTRALARGE 2, JUMBO 4).
        let mut shell = reforge_shell::ShellInfo::new();
        for kind in [0, 1, 2, 4] {
            match shell.link_overlay_from_list(kind) {
                Some(b) => {
                    let (mut x0, mut y0, mut x1, mut y1) = (b.w, b.h, -1, -1);
                    for y in 0..b.h {
                        for x in 0..b.w {
                            if b.bgra[(y * b.w + x) as usize] >> 24 > 16 {
                                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                            }
                        }
                    }
                    println!(
                        "list {kind}: canvas {}x{}, badge {}x{} at ({x0},{y0})..({x1},{y1})",
                        b.w,
                        b.h,
                        x1 - x0 + 1,
                        y1 - y0 + 1
                    );
                    if let Some(prefix) = get("--out") {
                        let mut rgba = Vec::with_capacity(b.bgra.len() * 4);
                        for p in &b.bgra {
                            let [bl, g, r, a] = p.to_le_bytes();
                            // Premultiplied in memory, straight in the file.
                            let un = |c: u8| {
                                if a == 0 {
                                    0
                                } else {
                                    ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a))
                                        .min(255) as u8
                                }
                            };
                            rgba.extend_from_slice(&[un(r), un(g), un(bl), a]);
                        }
                        parity::write_png(
                            &format!("{prefix}-{kind}.png"),
                            b.w as u32,
                            b.h as u32,
                            &rgba,
                        )?;
                    }
                }
                None => println!("list {kind}: no overlay"),
            }
        }
        return Ok(());
    }
    if let Some(prefix) = get("--menu-render") {
        return menu_render(&prefix);
    }
    if args.iter().any(|a| a == "--flyout-selftest") {
        return flyout_test::run();
    }
    if let Some(dir) = get("--prewarm-selftest") {
        return prewarm_test::run(std::path::Path::new(&dir));
    }
    if let Some(out) = get("--ctx-menu-render") {
        return views_test::render_ctx_menu(&out);
    }
    if let Some(dir) = get("--undo-selftest") {
        return undo_test::run(std::path::Path::new(&dir));
    }
    if let Some(path) = get("--thumb-dump") {
        // `--thumb-dump <file> --shell-size 96 --out thumb.png`: write the bitmap the shell hands
        // out for a file (what the icon views start from), for measuring how stock scales it.
        let size: i32 = get("--shell-size")
            .and_then(|s| s.parse().ok())
            .unwrap_or(96);
        let out = get("--out").unwrap_or_else(|| "thumb.png".into());
        let worker = reforge_win::media_meta::MediaWorker::start()?;
        let item = worker.item(&path).ok_or("cannot open that file")?;
        let ext = std::path::Path::new(&path)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let bmp = item
            .image(size, true, &ext, || true)
            .ok_or("the shell returned no thumbnail")?;
        let mut rgba = Vec::with_capacity(bmp.bgra.len() * 4);
        for p in &bmp.bgra {
            let [b, g, r, a] = p.to_le_bytes();
            rgba.extend_from_slice(&[r, g, b, a]);
        }
        parity::write_png(&out, bmp.w as u32, bmp.h as u32, &rgba)?;
        println!(
            "wrote {out}: {}x{} from {:?}, opaque {}, video {}",
            bmp.w, bmp.h, bmp.source, bmp.opaque, bmp.video
        );
        return Ok(());
    }
    if let Some(dir) = get("--hosted-selftest") {
        return window::hosted_view::selftest(std::path::Path::new(&dir));
    }
    if let Some(dir) = get("--open-selftest") {
        return open_test::run(std::path::Path::new(&dir));
    }
    if let Some(dir) = get("--soak-selftest") {
        return soak_test::run(std::path::Path::new(&dir));
    }
    if let Some(dir) = get("--search-selftest") {
        return search::selftest(std::path::Path::new(&dir));
    }
    if let Some(dir) = get("--newmenu-probe") {
        let items = reforge_win::new_menu::list(std::path::Path::new(&dir))?;
        for item in &items {
            println!(
                "offset={} sep={} enabled={} icon={:?} label={:?}",
                item.offset,
                item.separator,
                item.enabled,
                item.icon.as_ref().map(|i| (i.width, i.height)),
                item.label
            );
        }
        // `--create <label>`: create that item in the folder and print what appeared.
        if let Some(label) = get("--create") {
            let names = |d: &str| -> std::collections::BTreeSet<String> {
                std::fs::read_dir(d)
                    .map(|e| {
                        e.filter_map(|e| e.ok())
                            .map(|e| e.file_name().to_string_lossy().into_owned())
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let item = items
                .iter()
                .find(|i| i.label.replace('&', "") == label)
                .ok_or("no such New item")?;
            let before = names(&dir);
            reforge_win::new_menu::invoke(
                std::path::Path::new(&dir),
                item.offset,
                windows::Win32::Foundation::HWND::default(),
            )?;
            for name in names(&dir).difference(&before) {
                let path = std::path::Path::new(&dir).join(name);
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                println!("created {name:?} ({size} bytes)");
            }
        }
        return Ok(());
    }
    if let Some(dir) = get("--search-compare") {
        return search::compare_paths(
            &dir,
            &get("--query").ok_or("missing --query")?,
            args.iter().any(|a| a == "--contents"),
        );
    }
    if let Some(dir) = get("--search-bench") {
        let count = get("--count")
            .and_then(|s| s.parse().ok())
            .unwrap_or(100_000);
        return search::benchmark(
            std::path::Path::new(&dir),
            count,
            args.iter().any(|a| a == "--with-provider"),
        );
    }
    let settings_file = get("--settings-file").map(std::path::PathBuf::from);
    let size = get("--size").and_then(|s| {
        s.split_once('x')
            .map(|(a, b)| (a.parse().unwrap_or(1919), b.parse().unwrap_or(1079)))
    });
    if let Some(dir) = get("--frame-selftest") {
        return window::frame_selftest(&dir, &get("--out").unwrap_or_else(|| "frame.png".into()));
    }
    if args.iter().any(|a| a == "--nav-timing") {
        return chrome::nav_timing();
    }
    if let Some(reference) = get("--nav-probe") {
        return nav_probe::run(&reference);
    }
    if let Some(reference) = get("--frame-probe") {
        return tabs::probe(&reference);
    }
    if let Some(dir) = get("--autotest") {
        let (w, h) = size.unwrap_or((1633, 911));
        return window::autotest(
            &dir,
            w,
            h,
            &get("--out").unwrap_or_else(|| "autotest.png".into()),
        );
    }
    let Some(dir) = get("--render") else {
        // No render flags: open the interactive window. The folder (and item to select) come from
        // the command line the way Explorer's do: a path, a file path, /select,<path>, /e,<folder>.
        // Our own switches that carry a value are dropped first so the value is not read as a path.
        let mut plain: Vec<String> = Vec::new();
        let mut i = 0;
        while i < args.len() {
            if matches!(
                args[i].as_str(),
                "--size" | "--settings-file" | "--out" | "--search-query" | "--single-test-parent"
            ) {
                i += 2;
                continue;
            }
            if args[i] == "--details-pane" {
                i += 1;
                continue;
            }
            plain.push(args[i].clone());
            i += 1;
        }
        let request = launch::parse(
            &plain,
            &|p| std::path::Path::new(p).is_dir(),
            &|p| std::path::Path::new(p).is_file(),
            &window::expand_env,
        );
        if let Some(parent) = get("--single-test-parent") {
            single::use_test_class(parent.parse()?);
            if !single::forward(request.as_ref()) {
                return Err("diagnostic parent did not receive handoff".into());
            }
            return Ok(());
        }
        // A running Reforge window on this desktop takes the request as a new tab (unless asked
        // for a window of its own), and this process ends here.
        let own_window = args.iter().any(|a| a == "--new-window");
        if !own_window && single::forward(request.as_ref()) {
            return Ok(());
        }
        let has_explicit_dir = request.is_some();
        let (dir, select) = match request {
            Some(launch::Launch {
                location: nav::Location::Folder(p),
                select,
            }) => (p, select),
            Some(launch::Launch {
                location: nav::Location::Shell(s),
                select,
            }) => (s, select),
            Some(launch::Launch {
                location: nav::Location::ThisPc,
                select,
            }) => ("This PC".to_string(), select),
            // A location was asked for but is none we know (not a path, not a `shell:` name):
            // never fall through to the working directory, which is wherever the caller was.
            _ if plain
                .iter()
                .any(|a| !a.trim().is_empty() && !a.starts_with(['-', '/']))
                && !plain
                    .iter()
                    .any(|a| std::path::Path::new(a.trim().trim_matches('"')).exists()) =>
            {
                ("This PC".to_string(), None)
            }
            _ => {
                let dir = std::fs::canonicalize(".")
                    .map(|p| {
                        p.display()
                            .to_string()
                            .trim_start_matches(r"\\?\")
                            .to_string()
                    })
                    .unwrap_or_else(|_| ".".into());
                (dir, None)
            }
        };
        single::set_initial_select(select);
        let (w, h) = size.unwrap_or((1633, 911));
        return window::run(
            &dir,
            w,
            h,
            settings_file,
            has_explicit_dir,
            get("--search-query"),
        );
    };
    let out = get("--out").unwrap_or_else(|| "explorer.png".into());
    let (w, h) = get("--size")
        .and_then(|s| {
            s.split_once('x')
                .map(|(a, b)| (a.parse().unwrap_or(1919), b.parse().unwrap_or(1079)))
        })
        .unwrap_or((1919, 1079));
    if let Some(mode) = get("--view") {
        // A non-Details mode of the list pane, drawn as a `w` x `h` window shows it, so the result
        // compares directly with a capture of the stock window's client area.
        return views_test::render_mode(&dir, &mode, (w, h), &out, &args);
    }
    let mut canvas = reforge_ui::Canvas::new(w, h)?;
    canvas.clear(reforge_ui::theme::LIST_BG);
    let mut view = view::ListView::open(&dir)?;
    if let Some(name) = get("--select") {
        view.select_by_name(&name, view::Layout::REFERENCE);
    }
    let reference = get("--compare").map(|p| Reference::load(&p)).transpose()?;

    if let (true, Some(reference)) = (args.iter().any(|a| a == "--probe"), reference.as_ref()) {
        // Find the exact offsets of the header labels and the size column by trying them all.
        let mut best = (usize::MAX, (0, 0));
        for dy in -3..=3 {
            for dx in -3..=3 {
                view.tweak.header = (dx, dy);
                view.paint(&mut canvas, view::Layout::REFERENCE);
                let n = reference.count(&canvas, 300, 137, 548, 159)
                    + reference.count(&canvas, 549, 137, 692, 159)
                    + reference.count(&canvas, 693, 137, 812, 159)
                    + reference.count(&canvas, 813, 137, 892, 159);
                if n < best.0 {
                    best = (n, (dx, dy));
                }
            }
        }
        println!(
            "header labels: best offset {:?} with {} differing pixels",
            best.1, best.0
        );
        view.tweak.header = best.1;
        let mut best = (usize::MAX, (0, 0));
        for dy in -3..=3 {
            for dx in -3..=3 {
                view.tweak.size = (dx, dy);
                view.paint(&mut canvas, view::Layout::REFERENCE);
                let n = reference.count(&canvas, 812, 166, 892, 1046);
                if n < best.0 {
                    best = (n, (dx, dy));
                }
            }
        }
        println!(
            "size column: best offset {:?} with {} differing pixels",
            best.1, best.0
        );
        view.tweak.size = best.1;
    }

    let chrome_mode = args.iter().any(|a| a == "--chrome");
    let cmdbar_mode = chrome_mode || args.iter().any(|a| a == "--cmdbar");
    view.paint(&mut canvas, view::Layout::REFERENCE);
    if cmdbar_mode && !chrome_mode {
        let cmdbar = commandbar::CommandBar::new();
        let state = commandbar::CommandBarState {
            shell_capabilities: None,
            is_this_pc: view.this_pc.is_some(),
            is_home: view.is_home(),
            is_bin: false,
            bin_has_items: false,
            is_gallery: false,
            is_search: view.search.is_some(),
            searching: view.search.is_some(),
            in_archive: false,
            zip_selected: false,
            selection_count: view.selection.rows.len(),
            files_only: false,
            wallpaper: false,
            rotatable: false,
            has_clipboard_files: false,
            sort: view.sort,
            view_mode: view.view_mode,
            hovered: None,
            active_menu: None,
            preview_open: false,
            preview_used: true,
        };
        let idle_hover = hover::HoverEngine::new();
        let _ = cmdbar.paint(
            &mut canvas,
            frame::CONTENT_X,
            parity::PANE_RIGHT as i32,
            state,
            &idle_hover,
        );
    }
    if chrome_mode {
        address_parity::paint(&mut canvas, &view, &dir);
    }
    parity::write_png(&out, w as u32, h as u32, &canvas.to_rgba())?;
    println!(
        "rendered {} entries from {dir} to {out}",
        view.listing.len()
    );
    if let Some(reference) = &reference {
        if chrome_mode {
            parity::compare_chrome(reference, &canvas, &out)?;
            parity::compare_tabs(reference, &canvas);
        } else if cmdbar_mode {
            parity::compare_cmdbar(reference, &canvas, &out)?;
        } else {
            parity::compare(reference, &canvas, &out)?;
        }
    }
    Ok(())
}
