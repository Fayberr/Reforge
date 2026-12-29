//! `--soak-selftest <scratch>`: hammer navigation, tabs and view modes for a few hundred rounds and
//! check that nothing leaks: kernel handles, GDI objects, USER objects and private memory must stay
//! flat after a warm-up. A daily-driver file manager runs for days, so this is part of "drop-in".

use std::{
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use windows::Win32::{
    System::{
        ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        },
        Threading::{
            GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
            GetProcessHandleCount,
        },
    },
    UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage},
};

use crate::{settings::ViewMode, window};

type R<T> = Result<T, Box<dyn std::error::Error>>;

const WARM_UP_ROUNDS: usize = 60;
const MAX_HANDLE_GROWTH: i64 = 12;
const MAX_GDI_GROWTH: i64 = 12;
const MAX_USER_GROWTH: i64 = 12;
const MAX_PRIVATE_GROWTH_MB: f64 = 12.0;

#[derive(Clone, Copy, Debug)]
struct Counters {
    handles: u32,
    gdi: u32,
    user: u32,
    private_mb: f64,
}

fn counters() -> Counters {
    // SAFETY: the pseudo handle of the current process is always valid.
    let process = unsafe { GetCurrentProcess() };
    let mut handles = 0u32;
    // SAFETY: `handles` is a live out parameter for the call.
    let _ = unsafe { GetProcessHandleCount(process, &mut handles) };
    // SAFETY: plain counters of the current process.
    let (gdi, user) = unsafe {
        (
            GetGuiResources(process, GR_GDIOBJECTS),
            GetGuiResources(process, GR_USEROBJECTS),
        )
    };
    let mut mem = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: `mem` is a live, correctly sized structure; the extended counters start with the
    // basic ones, which is how this call is documented to be used.
    let _ = unsafe {
        GetProcessMemoryInfo(
            process,
            (&mut mem as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
            mem.cb,
        )
    };
    Counters {
        handles,
        gdi,
        user,
        private_mb: mem.PrivateUsage as f64 / (1024.0 * 1024.0),
    }
}

/// Handle the messages the background threads posted, like the real message loop does.
fn pump() {
    let mut msg = MSG::default();
    // SAFETY: the standard non-blocking message drain on the thread that owns the window.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn tiny_png(path: &Path, shade: u8) -> R<()> {
    let mut enc = png::Encoder::new(std::fs::File::create(path)?, 8, 8);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&[shade; 8 * 8 * 3])?;
    Ok(())
}

fn fill(dir: &Path, files: usize, folders: usize) -> R<()> {
    std::fs::create_dir_all(dir)?;
    for i in 0..folders {
        std::fs::create_dir(dir.join(format!("folder-{i}")))?;
    }
    for i in 0..files {
        let ext = ["txt", "md", "png", "bin", "log"][i % 5];
        let path = dir.join(format!("file-{i:03}.{ext}"));
        if ext == "png" {
            tiny_png(&path, (i * 7) as u8)?;
        } else {
            std::fs::write(path, vec![b'x'; 100 + i * 13])?;
        }
    }
    Ok(())
}

pub fn run(scratch: &Path) -> R<()> {
    let rounds: usize = std::env::var("REFORGE_SOAK_ROUNDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(300);
    let root = std::path::absolute(scratch)?.join(format!(
        "soak-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    let _scratch = crate::polish_test::Scratch::create(root.clone())?;
    let (a, b) = (root.join("a"), root.join("b"));
    fill(&a, 60, 3)?;
    fill(&b, 40, 2)?;
    let modes = [
        ViewMode::Details,
        ViewMode::LargeIcons,
        ViewMode::List,
        ViewMode::Tiles,
        ViewMode::MediumIcons,
        ViewMode::Content,
        ViewMode::SmallIcons,
        ViewMode::ExtraLargeIcons,
    ];
    let hwnd = window::test_window_sized(&a.to_string_lossy(), 1200, 720)?;
    let result: R<()> = (|| {
        window::test_paint(hwnd);
        let start = counters();
        println!("start: {start:?}");
        let mut baseline = None;
        for i in 0..rounds {
            window::test_navigate(&b)?;
            window::test_paint(hwnd);
            window::test_navigate(&a)?;
            window::test_paint(hwnd);
            if i % 4 == 0 {
                window::test_add_tab(hwnd);
                window::test_navigate(&b)?;
                window::test_paint(hwnd);
                window::test_close_active_tab(hwnd);
                window::test_paint(hwnd);
            }
            if i % 3 == 0 {
                window::test_set_view_mode(hwnd, modes[(i / 3) % modes.len()]);
                window::test_paint(hwnd);
            }
            pump();
            if i + 1 == WARM_UP_ROUNDS.min(rounds) {
                std::thread::sleep(Duration::from_millis(300));
                pump();
                baseline = Some(counters());
                println!("after {} rounds (warm-up done): {:?}", i + 1, baseline);
            } else if (i + 1) % 100 == 0 {
                println!("after {} rounds: {:?}", i + 1, counters());
            }
        }
        std::thread::sleep(Duration::from_millis(500));
        pump();
        let end = counters();
        let base = baseline.ok_or("no baseline: too few rounds")?;
        println!("end: {end:?}");
        let growth = |name: &str, now: f64, before: f64, limit: f64| -> R<()> {
            let d = now - before;
            if d <= limit {
                println!("PASS {name} grew by {d:.1} (limit {limit:.0}) over {rounds} rounds");
                Ok(())
            } else {
                Err(format!("{name} grew by {d:.1}, limit {limit:.0}").into())
            }
        };
        growth(
            "kernel handles",
            end.handles as f64,
            base.handles as f64,
            MAX_HANDLE_GROWTH as f64,
        )?;
        growth(
            "GDI objects",
            end.gdi as f64,
            base.gdi as f64,
            MAX_GDI_GROWTH as f64,
        )?;
        growth(
            "USER objects",
            end.user as f64,
            base.user as f64,
            MAX_USER_GROWTH as f64,
        )?;
        growth(
            "private MB",
            end.private_mb,
            base.private_mb,
            MAX_PRIVATE_GROWTH_MB,
        )?;
        let tabs = window::test_tabs().map(|t| t.0).unwrap_or(0);
        if tabs != 1 {
            return Err(format!("expected one tab at the end, found {tabs}").into());
        }
        println!("PASS one tab left after all the opening and closing");
        Ok(())
    })();
    window::test_close(hwnd);
    result
}
