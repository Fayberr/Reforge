//! Real Windows media fixtures and timing through the invisible Explorer window.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use reforge_shell::thumbnails::{ImageSource, ThumbBitmap};
use reforge_win::{frame, media_meta::MediaWorker};
use windows::Win32::Foundation::HWND;

use crate::{commandbar::CmdButton, nav::Location, settings::ViewMode, view_modes, window};

type R<T> = Result<T, Box<dyn std::error::Error>>;

const FILES: [&str; 3] = ["sample.png", "sample.jpg", "sample.mp4"];

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        println!("Removing scratch directory {}", self.0.display());
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("Scratch cleanup failed: {error}");
        }
    }
}

fn require(condition: bool, message: impl Into<String>) -> R<()> {
    if condition {
        Ok(())
    } else {
        Err(message.into().into())
    }
}

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn wait<T>(mut ready: impl FnMut() -> Option<T>, description: &str) -> R<T> {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let Some(value) = ready() {
            return Ok(value);
        }
        thread::sleep(Duration::from_millis(1));
    }
    Err(format!("Timed out waiting for {description}").into())
}

fn source(bitmap: &ThumbBitmap, name: &str) -> R<()> {
    require(
        bitmap.source != ImageSource::Icon
            && bitmap
                .bgra
                .iter()
                .any(|&p| p >> 24 != 0 && p & 0x00ff_ffff != 0),
        format!(
            "{name} needs a visible thumbnail, received {:?}",
            bitmap.source
        ),
    )
}

fn copies(input: &Path, output: &Path) -> R<()> {
    fs::create_dir(output)?;
    for name in FILES {
        fs::copy(input.join(name), output.join(name))?;
    }
    Ok(())
}

pub fn run(scratch: &Path) -> R<()> {
    let unique = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = scratch.join(format!("media-{}-{unique}", std::process::id()));
    fs::create_dir(&root)?;
    let root = Scratch(root);
    let grid = root.0.join("grid");
    let preview = root.0.join("preview");
    copies(scratch, &grid)?;
    copies(scratch, &preview)?;
    let folder = grid.join("photos");
    fs::create_dir(&folder)?;
    fs::copy(scratch.join("sample.jpg"), folder.join("cover.jpg"))?;

    let hwnd = window::test_window_sized(&grid.to_string_lossy(), 1200, 720)?;
    // Match normal startup. The generic test window leaves shell-icon lookups synchronous.
    window::with_app(|app| app.view_mut().enable_async_icons(window::icon_notifier()));
    window::test_icons_ready(hwnd);
    let result = exercise(hwnd, &grid, &preview);
    window::test_close(hwnd);
    result
}

fn set_mode(hwnd: HWND, mode: ViewMode) {
    window::with_app(|app| window::set_view_mode_and_save(hwnd, app, mode));
}

fn grid_bitmaps(hwnd: HWND, mode: ViewMode) -> R<Vec<Arc<ThumbBitmap>>> {
    set_mode(hwnd, mode);
    window::test_paint(hwnd);
    wait(
        || {
            window::with_app(|app| {
                let view = app.view();
                let size =
                    view_modes::metrics_in(mode, app.layout.left, app.layout.right).thumb_size;
                (0..view.listing.len())
                    .map(|i| {
                        view_modes::render::request_item_bitmap(
                            view.thumbs.as_deref(),
                            &view.full_path(i),
                            &view.listing.name(i),
                            view.listing.entry(i),
                            size,
                        )
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .flatten()
            .filter(|images| images.len() == 4)
        },
        "four grid bitmaps",
    )
}

fn folder_stamp() -> Option<u64> {
    window::with_app(|app| {
        let listing = &app.view().listing;
        (0..listing.len())
            .find_map(|i| (listing.name(i) == "photos").then(|| listing.entry(i).modified))
    })
    .flatten()
}

fn exercise(hwnd: HWND, grid: &Path, preview: &Path) -> R<()> {
    let started = Instant::now();
    let large = grid_bitmaps(hwnd, ViewMode::LargeIcons)?;
    let names = window::test_listing_names();
    for (name, image) in names.iter().zip(&large) {
        source(image, name)?;
        if name.ends_with(".jpg") || name.ends_with(".mp4") {
            require(
                image.bgra.iter().all(|&p| p >> 24 == 255),
                format!("{name} lost opaque alpha"),
            )?;
        }
        println!(
            "Grid LargeIcons {name}: {} x {}, {:?}",
            image.w, image.h, image.source
        );
    }
    println!(
        "Grid first fill {:.3} ms for four entries",
        elapsed_ms(started)
    );
    let extra = grid_bitmaps(hwnd, ViewMode::ExtraLargeIcons)?;
    for (name, image) in names.iter().zip(&extra) {
        source(image, name)?;
        println!(
            "Grid ExtraLargeIcons {name}: {} x {}, {:?}",
            image.w, image.h, image.source
        );
    }

    let before_folder_stamp = folder_stamp();
    frame::test_key(hwnd, b'T' as u16, true, false)?;
    require(
        window::with_app(|app| {
            app.tabs.len() == 2
                && app.active == 1
                && app.tabs[1].history.current() == &Location::Shell("shell:Home".into())
                && app.thumbnails.as_ref().is_some_and(|shared| {
                    app.tabs.iter().all(|tab| {
                        tab.view
                            .thumbs
                            .as_ref()
                            .is_some_and(|service| Arc::ptr_eq(shared, service))
                    })
                })
        })
        .unwrap_or(false),
        "Ctrl+T did not open shell:Home with the same thumbnail service attached to both tabs",
    )?;
    require(
        window::navigate_to(
            hwnd,
            Location::Folder(grid.to_string_lossy().into_owned()),
            None,
            true,
        ),
        "Failed to navigate second tab to grid fixture",
    )?;
    window::test_icons_ready(hwnd);
    let reloaded = grid_bitmaps(hwnd, ViewMode::ExtraLargeIcons)?;
    let after_folder_stamp = folder_stamp();
    for (name, image) in window::test_listing_names().iter().zip(&reloaded) {
        let index = names
            .iter()
            .position(|old| old == name)
            .ok_or("Ctrl+T listed a different fixture")?;
        if name == "photos" && before_folder_stamp != after_folder_stamp {
            source(image, name)?;
            println!(
                "Folder changed during thumbnail extraction; refreshed the thumbnail on Ctrl+T"
            );
        } else {
            require(
                Arc::ptr_eq(&extra[index], image),
                format!("Ctrl+T missed the shared cache for {name}"),
            )?;
        }
    }
    println!("PASS Ctrl+T used the window's thumbnail service and reused the cached media bitmaps");

    set_mode(hwnd, ViewMode::Details);
    window::test_navigate(preview)?;
    // A window where the preview pane was used last: the button reads "Vorschau".
    window::with_app(|app| app.preview_used = true);
    window::test_paint(hwnd);
    require(
        window::test_click_cmdbar(hwnd, CmdButton::Preview),
        "Vorschau button unavailable",
    )?;
    window::test_paint(hwnd);
    let mut paint_times = Vec::new();
    for name in FILES {
        window::test_select(name);
        let start = Instant::now();
        window::with_app(|app| app.sync_preview());
        let (image_source, rows) = wait(
            || {
                let paint = Instant::now();
                window::test_paint(hwnd);
                paint_times.push(elapsed_ms(paint));
                window::with_app(|app| {
                    app.preview.as_mut().and_then(|pane| {
                        pane.poll();
                        pane.bitmap()
                            .map(|bitmap| (bitmap.source, pane.media_rows().to_vec()))
                    })
                })
                .flatten()
            },
            name,
        )?;
        println!(
            "Pane {name}: {:?} in {:.3} ms, metadata {rows:?}",
            image_source,
            elapsed_ms(start)
        );
        require(
            image_source != ImageSource::Icon,
            format!("Pane did not decode {name}"),
        )?;
        if name == "sample.mp4" {
            for value in ["320 x 180", "0:01", "24 fps"] {
                require(
                    rows.iter().any(|(_, row)| row == value),
                    format!("MP4 metadata missing {value}"),
                )?;
            }
        }
        if name == "sample.jpg" || name == "sample.mp4" {
            require(
                window::with_app(|app| {
                    app.preview
                        .as_ref()
                        .and_then(|pane| pane.bitmap())
                        .is_some_and(|bmp| bmp.bgra.iter().all(|p| p >> 24 == 255))
                })
                .unwrap_or(false),
                format!("Pane did not preserve opaque alpha for {name}"),
            )?;
        }
    }

    let mut warm = Vec::new();
    for name in FILES.into_iter().cycle().take(30) {
        window::test_select(name);
        let start = Instant::now();
        let hit = window::with_app(|app| {
            app.sync_preview();
            app.preview
                .as_ref()
                .is_some_and(|pane| !pane.is_loading() && pane.has_image())
        })
        .unwrap_or(false);
        warm.push(elapsed_ms(start));
        require(
            hit,
            format!("Immediate preview cache hit missing for {name}"),
        )?;
    }
    let warm_max = timings("Pane memory cache selection sync", &mut warm);
    require(warm_max < 1.0, "Preview memory cache revisit reached 1 ms")?;

    let preview_path = preview.to_string_lossy();
    let mut listing = reforge_win::namespace::enumerate(&preview_path, &AtomicBool::new(false))?;
    let video = listing
        .items
        .iter_mut()
        .find(|row| {
            row.filesystem
                .as_ref()
                .is_some_and(|path| path.ends_with("sample.mp4"))
        })
        .ok_or("namespace MP4 missing")?;
    require(
        video.id.starts_with("pidl:"),
        "expected a real encoded Windows shell ID",
    )?;
    let name = video.name.clone();
    video.filesystem = None;
    window::with_app(|app| app.view_mut().apply_namespace(listing, None));
    window::test_select(&name);
    window::test_paint(hwnd);
    wait(
        || {
            window::with_app(|app| {
                app.preview.as_mut().and_then(|pane| {
                    pane.poll();
                    pane.bitmap()
                        .filter(|bmp| bmp.source != ImageSource::Icon)
                        .map(|bmp| (bmp.w, bmp.h))
                })
            })
            .flatten()
        },
        "namespace PIDL video preview",
    )?;
    println!("PASS namespace preview loaded the same fixture through an actual PIDL");

    os_cache_timings(grid)?;
    timings("Pane window paint while worker loads", &mut paint_times);

    let rapid = preview.join("rapid");
    fs::create_dir(&rapid)?;
    for i in 0..100 {
        fs::copy(
            preview.join("sample.png"),
            rapid.join(format!("frame-{i:03}.png")),
        )?;
    }
    fs::copy(preview.join("sample.mp4"), rapid.join("frame-100.mp4"))?;
    window::test_navigate(&rapid)?;
    set_mode(hwnd, ViewMode::ExtraLargeIcons);
    window::test_select("frame-000.png");
    window::test_paint(hwnd);
    let mut rapid_paints = Vec::new();
    for _ in 0..100 {
        frame::test_key(hwnd, 0x27, false, false)?; // Right traverses the icon grid in display order.
        let start = Instant::now();
        window::test_paint(hwnd);
        rapid_paints.push(elapsed_ms(start));
    }
    wait(
        || {
            window::with_app(|app| {
                app.preview.as_mut().and_then(|pane| {
                    pane.poll();
                    pane.media_rows()
                        .iter()
                        .any(|(_, v)| v == "0:01")
                        .then_some(())
                })
            })
            .flatten()
        },
        "last rapid-arrow selection (MP4)",
    )?;
    let (entries, bytes) =
        window::with_app(|app| app.preview.as_ref().unwrap().cache_stats()).unwrap();
    println!(
        "PASS 100 Right messages in ExtraLargeIcons settled on the final video; preview cache {entries} entries / {bytes} bytes"
    );
    require(
        entries <= 32 && bytes <= 16 * 1024 * 1024,
        "preview cache budget exceeded",
    )?;
    let rapid_max = timings("Rapid-arrow window paint", &mut rapid_paints);
    require(
        paint_times[paint_times.len() - 1].max(rapid_max) < 5.0,
        "Window painting reached 5 ms during preview loading or rapid arrowing",
    )?;
    Ok(())
}

fn os_cache_timings(grid: &Path) -> R<()> {
    let path = grid.join("sample.mp4");
    let path = path.to_string_lossy().into_owned();
    thread::spawn(move || {
        let worker = MediaWorker::start().map_err(|e| e.to_string())?;
        let item = worker.item(&path).ok_or("video shell item")?;
        let mut times = Vec::new();
        for _ in 0..10 {
            let start = Instant::now();
            let result = item
                .image(96, true, "mp4", || true)
                .ok_or("warm shell image")?;
            if result.source == ImageSource::OsCache {
                times.push(elapsed_ms(start));
            }
        }
        if times.is_empty() {
            return Err("Shell returned no OS-cache thumbnail hits".to_owned());
        }
        println!(
            "First Windows cache hit on a fresh worker: {:.3} ms",
            times[0]
        );
        if times.len() > 1 {
            timings("Warm Windows thumbnail cache (MP4)", &mut times[1..]);
        }
        Ok::<(), String>(())
    })
    .join()
    .map_err(|_| "OS-cache worker panicked")??;
    Ok(())
}

fn timings(label: &str, values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let median = values[values.len() / 2];
    let p95 = values[(values.len() * 95).div_ceil(100) - 1];
    let max = values[values.len() - 1];
    println!(
        "{label}: n={} median {median:.3} ms, p95 {p95:.3} ms, max {max:.3} ms",
        values.len()
    );
    max
}
