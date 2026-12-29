//! `--prewarm-selftest <scratch>`: the idle background pre-warmer fills the disk cache, later
//! cold visits are served from it, visible work is not held up by it, and a folder change, a
//! virtual or Temp path, a disabled cache and closing all stop or skip it cleanly.
//!
//! The scratch folder must not be under a `Temp` directory: the disk cache never stores those, so
//! there would be nothing to measure.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use reforge_shell::thumbnails::{ImageSource, PrewarmItem, ThumbnailService};

type R<T> = Result<T, Box<dyn std::error::Error>>;

const SIZE: i32 = 90;
const FILES: usize = 240;
const VISIBLE: usize = 24;

fn require(condition: bool, message: impl Into<String>) -> R<()> {
    if condition {
        Ok(())
    } else {
        Err(message.into().into())
    }
}

fn write_png(path: &Path, seed: usize) -> R<()> {
    let (w, h) = (320u32, 200u32);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            px.extend([
                ((x as usize * 255 / 320 + seed * 7) & 255) as u8,
                ((y as usize * 255 / 200 + seed * 13) & 255) as u8,
                (((x + y) as usize * 3) & 255) as u8,
                255,
            ]);
        }
    }
    let file = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&px)?;
    Ok(())
}

fn item(path: &Path) -> PrewarmItem {
    PrewarmItem {
        path: path.to_string_lossy().into_owned(),
        extension: "png".into(),
        modified: 42,
    }
}

fn service(cache: Option<PathBuf>) -> ThumbnailService {
    let noop: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
    let svc = ThumbnailService::start_with_cache_dir(noop, cache);
    svc.wait_disk_ready();
    svc
}

fn wait_idle(svc: &ThumbnailService) {
    while svc.pending() > 0 {
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Request every path the way the views do and wait until all of them are decoded or loaded.
fn request_all(svc: &ThumbnailService, paths: &[PathBuf]) -> Duration {
    let t = Instant::now();
    for p in paths {
        let s = p.to_string_lossy();
        let _ = svc.get_or_request(&s, &s, SIZE, 42, "png", true);
    }
    wait_idle(svc);
    t.elapsed()
}

pub fn run(scratch: &Path) -> R<()> {
    let root = std::path::absolute(scratch)?.join(format!(
        "prewarm-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    require(
        !root
            .to_string_lossy()
            .to_ascii_lowercase()
            .contains("\\temp\\"),
        "the scratch folder must not be under a Temp directory (the disk cache skips those)",
    )?;
    let _scratch = crate::polish_test::Scratch::create(root.clone())?;
    let pics = root.join("pics");
    let vis = root.join("visible");
    std::fs::create_dir(&pics)?;
    std::fs::create_dir(&vis)?;
    let mut files = Vec::new();
    for i in 0..FILES {
        let p = pics.join(format!("p{i:04}.png"));
        write_png(&p, i)?;
        files.push(p);
    }
    let mut visible = Vec::new();
    for i in 0..VISIBLE {
        let p = vis.join(format!("v{i:03}.png"));
        write_png(&p, 1000 + i)?;
        visible.push(p);
    }
    // Three files WIC cannot decode: they must count as failed, not stall or crash anything.
    let mut broken = Vec::new();
    for i in 0..3 {
        let p = pics.join(format!("broken{i}.png"));
        std::fs::write(&p, b"not a png at all")?;
        broken.push(p);
    }
    println!("fixture: {FILES} png + 3 broken + {VISIBLE} visible");

    // (a) Idle pre-warm fills the disk cache.
    let cache = root.join("cache-a");
    {
        let svc = service(Some(cache.clone()));
        require(
            svc.prewarm_wanted(SIZE),
            "prewarm should be wanted for a new folder",
        )?;
        let mut items: Vec<PrewarmItem> = files.iter().map(|p| item(p)).collect();
        items.extend(broken.iter().map(|p| item(p)));
        let t = Instant::now();
        svc.prewarm_folder(items, SIZE);
        require(
            !svc.prewarm_wanted(SIZE),
            "prewarm must not be wanted twice",
        )?;
        require(
            svc.prewarm_wanted(SIZE + 1),
            "a new size must be wanted again",
        )?;
        require(
            svc.wait_prewarm(Duration::from_secs(60)),
            "prewarm did not finish",
        )?;
        svc.flush_disk();
        let st = svc.prewarm_stats();
        println!(
            "(a) prewarm {} items in {:.0} ms: done {} cached {} failed {} bytes {}",
            st.total,
            t.elapsed().as_secs_f64() * 1000.0,
            st.done,
            st.skipped_cached,
            st.failed,
            st.bytes_written
        );
        require(
            st.total == FILES + 3,
            format!("total {} != {}", st.total, FILES + 3),
        )?;
        require(st.done == FILES, format!("done {} != {FILES}", st.done))?;
        require(st.failed == 3, format!("failed {} != 3", st.failed))?;
        require(
            svc.disk_entry_count() == FILES,
            format!("disk holds {} of {FILES}", svc.disk_entry_count()),
        )?;
        // Prewarm never fills the RAM cache.
        require(
            svc.cache_stats().0 == 0,
            "prewarm must not touch the RAM cache",
        )?;
    }

    // (b) A fresh process view of the same folder is served from the disk cache, no decoding.
    {
        let svc = service(Some(cache.clone()));
        let t = request_all(&svc, &files);
        let mut from_disk = 0;
        for p in &files {
            let s = p.to_string_lossy();
            if let Some(Some(b)) = svc.get_or_request(&s, &s, SIZE, 42, "png", true)
                && b.source == ImageSource::OsCache
            {
                from_disk += 1;
            }
        }
        println!(
            "(b) cold RAM, warm disk: {:.2} ms for {FILES}, {from_disk} from disk",
            t.as_secs_f64() * 1000.0
        );
        require(
            from_disk == FILES,
            format!("only {from_disk} of {FILES} came from disk"),
        )?;
    }

    // (c) Visible work is not held up by a running pre-warm.
    {
        let idle = service(Some(root.join("cache-c1")));
        let t_idle = request_all(&idle, &visible);
        drop(idle);
        let svc = service(Some(root.join("cache-c2")));
        svc.prewarm_folder(files.iter().map(|p| item(p)).collect(), SIZE);
        // Give it time to pass the quiet period and start decoding.
        let start = Instant::now();
        while svc.prewarm_stats().done == 0 && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let before = svc.prewarm_stats().done;
        require(before > 0, "prewarm never started")?;
        let t_busy = request_all(&svc, &visible);
        println!(
            "(c) {VISIBLE} visible cold decodes: {:.1} ms alone, {:.1} ms while pre-warming ({before} already done)",
            t_idle.as_secs_f64() * 1000.0,
            t_busy.as_secs_f64() * 1000.0
        );
        require(
            t_busy < t_idle * 3 + Duration::from_millis(100),
            "visible decodes were held up by the pre-warmer",
        )?;
        // It resumes by itself once the viewport is quiet again.
        let resumed = Instant::now();
        while svc.prewarm_stats().done <= before && resumed.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        require(svc.prewarm_stats().done > before, "prewarm did not resume")?;
    }

    // (d) A folder change (cancel_pending) stops it and wants a fresh list.
    {
        let svc = service(Some(root.join("cache-d")));
        svc.prewarm_folder(files.iter().map(|p| item(p)).collect(), SIZE);
        let start = Instant::now();
        while svc.prewarm_stats().done < 3 && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        svc.cancel_pending();
        std::thread::sleep(Duration::from_millis(400));
        let st = svc.prewarm_stats();
        println!(
            "(d) after cancel: total {} finished {}",
            st.total,
            st.finished()
        );
        require(
            st.total == 0 && st.finished() == 0,
            "pre-warm kept going after cancel",
        )?;
        require(
            svc.prewarm_wanted(SIZE),
            "a new folder must be wanted again",
        )?;
        require(
            svc.wait_prewarm(Duration::from_secs(5)),
            "cancelled prewarm still busy",
        )?;
    }

    // (e) Temp and virtual paths are skipped, a disabled disk cache does nothing.
    {
        let svc = service(Some(root.join("cache-e")));
        let temp = PrewarmItem {
            path: r"C:\Users\someone\AppData\Local\Temp\a.png".into(),
            extension: "png".into(),
            modified: 1,
        };
        let pidl = PrewarmItem {
            path: "pidl:0123".into(),
            extension: "png".into(),
            modified: 1,
        };
        svc.prewarm_folder(vec![temp, pidl], SIZE);
        require(
            svc.prewarm_stats().total == 0,
            "Temp and pidl items must be dropped",
        )?;
        let off = service(None);
        require(
            !off.prewarm_wanted(SIZE),
            "no disk cache means nothing to warm",
        )?;
        off.prewarm_folder(files.iter().map(|p| item(p)).collect(), SIZE);
        require(
            off.prewarm_stats().total == 0,
            "no disk cache must ignore the list",
        )?;
    }

    // (f) Closing the service while it works returns promptly.
    {
        let svc = service(Some(root.join("cache-f")));
        svc.prewarm_folder(files.iter().map(|p| item(p)).collect(), SIZE);
        let start = Instant::now();
        while svc.prewarm_stats().done < 3 && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let t = Instant::now();
        drop(svc);
        println!("(f) drop took {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
        require(t.elapsed() < Duration::from_millis(500), "drop hung")?;
        std::thread::sleep(Duration::from_millis(300));
    }
    println!("prewarm selftest: ALL PASS");
    Ok(())
}
