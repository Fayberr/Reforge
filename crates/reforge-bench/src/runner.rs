//! Command line, the order of the runs, and the report.

use crate::input::{self, Injector, USER_ACTIVE};
use crate::logic::Step;
use crate::media;
use crate::scenarios::{self, Limits};
use crate::stats::{self, Summary};
use crate::win::{self, Grabber, Kind, Session, Setup};
use std::collections::BTreeMap;
use std::io::Write;
use std::time::Duration;

type R<T> = Result<T, Box<dyn std::error::Error>>;

/// Metric key, label, unit. The order here is the order of the report.
const METRICS: &[(&str, &str, &str)] = &[
    ("window", "window visible", "ms"),
    ("first_frame", "first picture captured", "ms"),
    ("body_ready", "body ready (list + nav pane settled)", "ms"),
    (
        "ready_tolerant",
        "ready (whole window stopped changing)",
        "ms",
    ),
    ("ready_exact", "ready, exact (every pixel unchanged)", "ms"),
    ("cpu_to_ready", "CPU time used until ready", "ms"),
    ("working_set", "memory: working set when ready", "MB"),
    ("private", "memory: private bytes when ready", "MB"),
    ("handles", "handles when ready", ""),
    ("idle_cpu", "idle CPU (percent of one core)", "%"),
    ("scroll_first", "scroll: picture reacts", "ms"),
    ("scroll_done", "scroll: picture stops changing", "ms"),
    ("resize_done", "resize: picture final", "ms"),
    (
        "grab",
        "one capture takes (timing resolution of the start times)",
        "ms",
    ),
    (
        "nav_gap",
        "one capture takes while navigating (timing resolution)",
        "ms",
    ),
    ("nav_small_react", "type small folder: picture reacts", "ms"),
    ("nav_small_ready", "type small folder: body ready", "ms"),
    ("nav_big_react", "type big folder: picture reacts", "ms"),
    ("nav_big_ready", "type big folder: body ready", "ms"),
    ("back_react", "Back (to small folder): picture reacts", "ms"),
    ("back_ready", "Back (to small folder): body ready", "ms"),
    ("fwd_react", "Forward (to big folder): picture reacts", "ms"),
    ("fwd_ready", "Forward (to big folder): body ready", "ms"),
    (
        "nav_cpu",
        "CPU time of the program over all six navigations",
        "ms",
    ),
    ("nav_private", "private bytes after the navigations", "MB"),
    ("nav_ws", "working set after the navigations", "MB"),
    ("nav_peak", "peak working set after the navigations", "MB"),
    ("thumb_switch", "folder shown, view switch sent", "ms"),
    ("thumb_first", "first thumbnail visible", "ms"),
    (
        "thumb_same",
        "the same number of thumbnails showing (--thumb-count)",
        "ms",
    ),
    ("thumb_same_cpu", "CPU time of the program until then", "ms"),
    ("thumb_done", "all thumbnails standing", "ms"),
    (
        "thumb_done_switch",
        "all thumbnails standing, from view switch",
        "ms",
    ),
    ("thumb_cpu", "CPU time of the program until all stand", "ms"),
    (
        "thumb_busy",
        "busy CPU of the whole machine until all stand",
        "ms",
    ),
    ("thumb_net", "the same minus the idle rate before", "ms"),
    (
        "thumb_base",
        "busy CPU of the machine when idle, per s",
        "ms",
    ),
    ("thumb_peak", "peak working set of the program", "MB"),
    ("thumb_count", "thumbnails on screen at the end", ""),
    ("wheel_first", "real wheel: picture reacts", "ms"),
    ("wheel_done", "real wheel: picture stops changing", "ms"),
    (
        "wheel_pictures",
        "real wheel: different pictures shown per event (1 = jump)",
        "",
    ),
    (
        "search_react",
        "search: picture reacts (from the last typed key)",
        "ms",
    ),
    (
        "search_done",
        "search: results standing (from the last typed key)",
        "ms",
    ),
    (
        "search_cpu",
        "search: CPU time of the program until then",
        "ms",
    ),
    (
        "search_busy",
        "search: busy CPU of the whole machine until then",
        "ms",
    ),
    (
        "search_peak",
        "search: peak working set of the program",
        "MB",
    ),
];

type Metrics = BTreeMap<&'static str, Vec<f64>>;

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn parse_size(s: &str) -> Option<(i32, i32)> {
    let (w, h) = s.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

pub fn main() -> R<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    win::fine_timer();
    match args.first().map(String::as_str) {
        Some("run") => run(&args[1..]),
        Some("probe") => probe(&args[1..]),
        Some("capture") => capture(&args[1..]),
        Some("diff") => crate::diff::run(&args[1..]),
        Some("windows") => {
            // Read-only: top-level windows of every desktop, optionally only of the given classes.
            let classes = &args[1..];
            for l in win::list_all_windows() {
                if classes.is_empty() || classes.iter().any(|c| l.contains(c.as_str())) {
                    println!("{l}");
                }
            }
            Ok(())
        }
        Some("mkmedia") => {
            let usage = "usage: mkmedia <dir> <images> <videos>";
            let dir = args.get(1).ok_or(usage)?;
            let images: usize = args.get(2).ok_or(usage)?.parse()?;
            let videos: usize = args.get(3).ok_or(usage)?.parse()?;
            media::make(dir, images, videos)
        }
        Some("mkfiles") => {
            let dir = args.get(1).ok_or("usage: mkfiles <dir> <count>")?;
            let count: usize = args.get(2).ok_or("usage: mkfiles <dir> <count>")?.parse()?;
            mkfiles(dir, count)
        }
        _ => Err("usage: reforge-bench run|probe|mkfiles|mkmedia ... (see main.rs)".into()),
    }
}

fn setup_from(args: &[String], out: &str) -> Setup {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_default();
    Setup {
        reforge_exe: arg(args, "--reforge")
            .unwrap_or_else(|| exe_dir.join("reforge-explorer.exe").display().to_string()),
        stock_exe: arg(args, "--stock-exe").unwrap_or_else(|| r"C:\Windows\explorer.exe".into()),
        stock_args: arg(args, "--stock-args").unwrap_or_else(|| "/separate,\"{folder}\"".into()),
        size: arg(args, "--size").and_then(|s| parse_size(&s)),
        settings_file: format!("{out}\\bench-settings.json"),
        resident: args.iter().any(|a| a == "--resident"),
        min_ms: 1200.0,
        quiet_ms: number(args, "--open-quiet-ms").unwrap_or(500.0),
        max_ms: number(args, "--open-max-ms").unwrap_or(25000.0),
    }
}

fn number(args: &[String], name: &str) -> Option<f64> {
    arg(args, name).and_then(|s| s.parse().ok())
}

fn parse_rect(s: &str) -> Option<(i32, i32, i32, i32)> {
    let v: Vec<i32> = s.split(',').filter_map(|x| x.parse().ok()).collect();
    match v[..] {
        [x, y, w, h] => Some((x, y, w, h)),
        _ => None,
    }
}

/// Create `count` small files named like real ones, spread over a few extensions, so large-folder
/// runs have something to read. Runs at low priority is not needed: it is a few seconds of disk.
fn mkfiles(dir: &str, count: usize) -> R<()> {
    std::fs::create_dir_all(dir)?;
    let exts = ["txt", "md", "rs", "png", "json", "log", "pdf", "zip"];
    let t = std::time::Instant::now();
    for i in 0..count {
        let path = format!("{dir}\\file-{i:06}.{}", exts[i % exts.len()]);
        std::fs::write(path, [b'x'; 16])?;
    }
    println!(
        "created {count} files in {dir} in {:.1} s",
        t.elapsed().as_secs_f64()
    );
    Ok(())
}

fn probe(args: &[String]) -> R<()> {
    let out = arg(args, "--out").unwrap_or_else(|| ".".into());
    let folder = arg(args, "--folder").ok_or("--folder is required")?;
    let kind = match arg(args, "--kind").as_deref() {
        Some("reforge") => Kind::Reforge,
        Some("stock") => Kind::Stock,
        _ => return Err("--kind stock|reforge is required".into()),
    };
    let mut setup = setup_from(args, &out);
    (setup.min_ms, setup.quiet_ms, setup.max_ms) = (1500.0, 600.0, 15000.0);
    if setup.resident && !input::on_input_desktop() {
        return Err("--resident opens a window on the real desktop: use exec --visible".into());
    }
    let mut grab = Grabber::default();
    let (session, t, frames) = Session::open(kind, &setup, &folder, &mut grab)?;
    println!("{} opened {folder}", kind.name());
    println!("{t:#?}");
    println!(
        "first picture change at {:?} ms, quiet for the last {:.0} ms",
        t.first_change, t.quiet_ms
    );
    if args.iter().any(|a| a == "--timeline") {
        // Every moment the picture changed while the program started, with where it changed.
        let (w, h) = t.size;
        let mut prev: Option<&stats::Frame> = None;
        for f in &frames {
            if prev.is_none_or(|p| p.hash != f.hash) {
                let (diff, area) = prev.map_or((1.0, None), |p| {
                    (
                        stats::sig_distance(&p.sig, &f.sig),
                        stats::changed_box(&p.sig, &f.sig, win::SIG_W, w, h),
                    )
                });
                println!("  t={:7.1} ms  difference {diff:.4}  area {area:?}", f.t_ms);
            }
            prev = Some(f);
        }
    }
    println!("distinct pictures: {}", {
        let mut h: Vec<u64> = frames.iter().map(|f| f.hash).collect();
        h.dedup();
        h.len()
    });
    println!("usage: {:#?}", session.usage());
    println!("window owner process: {}", session.pid);
    println!("client origin: {:?}", win::client_origin(session.hwnd));
    for l in win::window_tree(session.hwnd) {
        println!("  {l}");
    }
    let png = format!("{out}\\probe-{}.png", kind.name());
    grab.save_png(&png)?;
    println!("saved {png}");
    if args.iter().any(|a| a == "--resize") {
        let v = session.resize(4, &mut grab)?;
        println!("resize results: {v:?}");
    }
    // Keep watching and save the picture every time it changes, to see what is still going on.
    if let Some(hold) = arg(args, "--hold").and_then(|s| s.parse::<f64>().ok()) {
        let start = frames.last().map_or(0.0, |f| f.t_ms);
        let clock = std::time::Instant::now();
        let mut last = frames.last().cloned();
        let mut saved = 0;
        while clock.elapsed().as_secs_f64() * 1000.0 < hold && saved < 30 {
            let Some(f) = grab.grab(session.hwnd, clock) else {
                continue;
            };
            let changed = last.as_ref().is_none_or(|l| l.hash != f.hash);
            if changed {
                let at = start + f.t_ms;
                let dist = last
                    .as_ref()
                    .map_or(1.0, |l| stats::sig_distance(&l.sig, &f.sig));
                let path = format!("{out}\\probe-{}-{saved:02}.png", kind.name());
                grab.save_png(&path)?;
                println!("picture changed at about {at:.0} ms (difference {dist:.4}): {path}");
                saved += 1;
                last = Some(f);
            }
        }
    }
    session.close()
}

/// `ctrl+shift+2`, `down`, `f2`: modifiers and one key as virtual-key codes.
fn parse_chord(text: &str) -> Option<(Vec<u16>, u16)> {
    let mut modifiers = Vec::new();
    let mut key = None;
    for part in text.split('+') {
        let code = match part.trim().to_ascii_lowercase().as_str() {
            "ctrl" => {
                modifiers.push(crate::input::VK_CONTROL);
                continue;
            }
            "shift" => {
                modifiers.push(crate::input::VK_SHIFT);
                continue;
            }
            "alt" => {
                modifiers.push(crate::input::VK_ALT);
                continue;
            }
            "down" => 0x28,
            "up" => 0x26,
            "left" => 0x25,
            "right" => 0x27,
            "home" => 0x24,
            "end" => 0x23,
            "tab" => 0x09,
            "enter" => 0x0D,
            "esc" => 0x1B,
            "f2" => 0x71,
            "f5" => 0x74,
            "space" => 0x20,
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => {
                u16::from(k.as_bytes()[0].to_ascii_uppercase())
            }
            _ => return None,
        };
        key = Some(code);
    }
    key.map(|k| (modifiers, k))
}

/// `capture`: put one program into a known state and save a picture of its window, for parity
/// work against the stock program. Needs the real desktop when it sends keys (exec --visible).
///
/// ```text
/// reforge-bench capture --kind stock|reforge --folder <dir> --out <png> [--rect x,y,w,h]
///     [--view-key 2] [--chords "ctrl+a,down,f2"] [--quiet-ms 1500] [--max-ms 20000]
///     [--reforge <exe>] [--resident]
/// ```
fn capture(args: &[String]) -> R<()> {
    let out = arg(args, "--out").ok_or("--out <png> is required")?;
    let folder = arg(args, "--folder").ok_or("--folder is required")?;
    let kind = match arg(args, "--kind").as_deref() {
        Some("reforge") => Kind::Reforge,
        Some("stock") => Kind::Stock,
        _ => return Err("--kind stock|reforge is required".into()),
    };
    let dir = std::path::Path::new(&out)
        .parent()
        .map(|p| p.display().to_string())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| ".".into());
    let setup = setup_from(args, &dir);
    let rect = arg(args, "--rect")
        .and_then(|s| parse_rect(&s))
        .unwrap_or((100, 100, 1600, 1000));
    let mut grab = Grabber::default();
    let (mut session, _times, _frames) = Session::open(kind, &setup, &folder, &mut grab)?;
    let result = (|| -> R<()> {
        session.place(rect)?;
        std::thread::sleep(Duration::from_millis(1500));
        let mut input = crate::input::Injector::new(0);
        // Out of the way, so no hover highlight ends up in the picture.
        input.park_mouse(2400, 700);
        // `Some(text)` types the text (or, with a `move:` prefix, moves the pointer to a client
        // position), otherwise the keys.
        type Step = (Vec<u16>, u16, Option<String>);
        let mut chords: Vec<Step> = Vec::new();
        if let Some(k) = arg(args, "--view-key").and_then(|s| s.bytes().next()) {
            chords.push((
                vec![crate::input::VK_CONTROL, crate::input::VK_SHIFT],
                u16::from(k),
                None,
            ));
        }
        for text in arg(args, "--chords").iter().flat_map(|c| c.split(',')) {
            if let Some(at) = text.strip_prefix("move:") {
                chords.push((Vec::new(), 0, Some(format!("\u{1}{at}"))));
            } else if let Some(n) = text.strip_prefix("wheel:") {
                chords.push((Vec::new(), 0, Some(format!("\u{2}{n}"))));
            } else if let Some(typed) = text.strip_prefix("text:") {
                chords.push((Vec::new(), 0, Some(typed.to_string())));
            } else {
                let (m, k) =
                    parse_chord(text).ok_or_else(|| format!("unknown key chord: {text}"))?;
                chords.push((m, k, None));
            }
        }
        if !chords.is_empty() {
            input.focus(session.hwnd)?;
            for (modifiers, key, typed) in &chords {
                match typed {
                    Some(t) if t.starts_with('\u{2}') => {
                        // `wheel:N`: N wheel notches (negative scrolls down) at the pointer.
                        let notches: i32 = t[1..].parse().map_err(|_| "wheel: needs a number")?;
                        let mut p = windows::Win32::Foundation::POINT::default();
                        // SAFETY: reads the pointer position into a local.
                        unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p)? };
                        for _ in 0..(notches.unsigned_abs().div_ceil(20)) {
                            input.wheel(session.hwnd, p.x, p.y, 20 * notches.signum())?;
                            std::thread::sleep(Duration::from_millis(60));
                        }
                    }
                    Some(t) if t.starts_with('\u{1}') => {
                        // `move:XxY`: client coordinates of the window under test.
                        let (x, y) = t[1..]
                            .split_once('x')
                            .and_then(|(x, y)| {
                                Some((x.parse::<i32>().ok()?, y.parse::<i32>().ok()?))
                            })
                            .ok_or("move: needs XxY")?;
                        let (ox, oy) =
                            win::client_origin(session.hwnd).ok_or("no client origin")?;
                        input.move_to(session.hwnd, ox + x, oy + y)?;
                    }
                    Some(t) => {
                        input.text(session.hwnd, t)?;
                        // Both programs may open a completion list: let it appear first.
                        std::thread::sleep(Duration::from_millis(500));
                    }
                    None => input.chord(session.hwnd, modifiers, *key)?,
                }
                std::thread::sleep(Duration::from_millis(400));
            }
        }
        let quiet = number(args, "--quiet-ms").unwrap_or(1500.0);
        let max = number(args, "--max-ms").unwrap_or(20000.0);
        let t0 = std::time::Instant::now();
        let mut last_hash = None;
        let mut last_change = std::time::Instant::now();
        loop {
            if let Some(f) = grab.grab(session.hwnd, t0)
                && last_hash != Some(f.hash)
            {
                last_hash = Some(f.hash);
                last_change = std::time::Instant::now();
            }
            let el = t0.elapsed().as_secs_f64() * 1000.0;
            if last_change.elapsed().as_secs_f64() * 1000.0 >= quiet || el > max {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        grab.save_png(&out)?;
        println!(
            "saved {out}, client {:?}, picture stable: {}",
            win::client_size(session.hwnd),
            last_change.elapsed().as_secs_f64() * 1000.0 >= quiet
        );
        Ok(())
    })();
    let closed = session.close();
    result?;
    closed?;
    Ok(())
}

fn push(m: &mut Metrics, key: &'static str, v: f64) {
    m.entry(key).or_default().push(v);
}

/// What to run, the same for every start.
struct Plan<'a> {
    setup: Setup,
    folder: String,
    tests: Vec<&'a str>,
    scroll_events: usize,
    out: String,
    /// Outer window rectangle both programs get for the interactive scenarios.
    rect: (i32, i32, i32, i32),
    nav: Option<(String, String)>,
    media: Option<String>,
    search_term: Option<String>,
    view_key: u8,
    thumb_count: u32,
    limits: Limits,
}

impl Plan<'_> {
    fn has(&self, test: &str) -> bool {
        self.tests.contains(&test)
    }
    fn interactive(&self) -> bool {
        self.has("nav")
            || self.has("thumbs-cold")
            || self.has("thumbs-warm")
            || self.has("search")
            || self.has("wheel")
    }
}

/// A media copy that is removed again when the run is over.
struct MediaCopy(String, Vec<std::path::PathBuf>);

impl Drop for MediaCopy {
    fn drop(&mut self) {
        scenarios::remove_copy(&self.0, &self.1);
        if std::path::Path::new(&self.0).exists() {
            println!("note: could not remove all of {}", self.0);
        }
    }
}

fn one_run(
    plan: &Plan,
    kind: Kind,
    run: usize,
    input: &mut Injector,
    m: &mut Metrics,
) -> R<String> {
    let mut cold = None;
    if plan.has("thumbs-cold") {
        let dest = format!("{}\\cold-r{run:02}-{}", plan.folder, kind.name());
        let master = plan.media.as_deref().ok_or("--media is required")?;
        let files = scenarios::copy_fresh(master, &dest, run, kind as usize)?;
        cold = Some(MediaCopy(dest, files));
        // Let the virus scanner finish with the new files before anything is timed.
        std::thread::sleep(Duration::from_secs(3));
    }
    let mut grab = Grabber::default();
    let (mut session, t, _) = Session::open(kind, &plan.setup, &plan.folder, &mut grab)?;
    let result = measure(
        plan,
        &mut session,
        &t,
        run,
        cold.as_ref(),
        input,
        m,
        &mut grab,
    );
    let closed = session.close();
    let line = result?;
    closed?;
    Ok(line)
}

#[allow(clippy::too_many_arguments)]
fn measure(
    plan: &Plan,
    session: &mut Session,
    t: &win::OpenTimes,
    run: usize,
    cold: Option<&MediaCopy>,
    input: &mut Injector,
    m: &mut Metrics,
    grab: &mut Grabber,
) -> R<String> {
    let kind = session.kind;
    let out = &plan.out;
    let u = session.usage();
    let resident = plan.setup.resident;
    push(m, "window", t.window);
    push(m, "grab", t.grab_ms);
    push(m, "first_frame", t.first_frame);
    push(m, "body_ready", t.body_ready);
    // The resident shell is the whole desktop: its counters say nothing about this window, so in
    // that mode only the three times above are reported for both.
    if !resident {
        push(m, "ready_tolerant", t.ready_tolerant);
        push(m, "ready_exact", t.ready_exact);
        push(m, "cpu_to_ready", u.cpu_ms);
        push(m, "working_set", u.working_set_mb);
        push(m, "private", u.private_mb);
        push(m, "handles", u.handles as f64);
    }
    let mut line = format!(
        "{:<7} run {run}: window {:.0} ms, body {:.0} ms, ready {:.0} ms (exact {:.0}), {} pictures at {:.1} ms each, {}x{}, {:.0} MB working set, {:.0} ms CPU{}",
        kind.name(),
        t.window,
        t.body_ready,
        t.ready_tolerant,
        t.ready_exact,
        t.frames,
        t.grab_ms,
        t.size.0,
        t.size.1,
        u.working_set_mb,
        u.cpu_ms,
        if t.settled {
            ""
        } else {
            " (never fully settled)"
        }
    );
    if resident {
        line.push_str(&format!(
            ", owner pid {}{}",
            session.pid,
            if win::shell_pids().contains(&session.pid) {
                " (the shell)"
            } else {
                ""
            }
        ));
    }
    let _ = grab.save_png(&format!("{out}\\{}-run{run:02}-ready.png", kind.name()));
    for c in &t.late {
        let (l, top, r, b) = c.area;
        line.push_str(&format!(
            ", late change at {:.0} ms (difference {:.4}, area {l},{top}..{r},{b})",
            c.t_ms, c.difference
        ));
    }
    if plan.has("idle") && !resident {
        let pct = session.idle_cpu_percent(3000);
        push(m, "idle_cpu", pct);
        line.push_str(&format!(", idle {pct:.2} %"));
    }
    if plan.has("scroll") {
        match session.scroll(plan.scroll_events, 3, grab) {
            Ok(v) => {
                let first: Vec<f64> = v.iter().map(|x| x.0).collect();
                let done: Vec<f64> = v.iter().map(|x| x.1).collect();
                for x in &first {
                    push(m, "scroll_first", *x);
                }
                for x in &done {
                    push(m, "scroll_done", *x);
                }
                if let (Some(a), Some(b)) = (stats::summarize(&first), stats::summarize(&done)) {
                    line.push_str(&format!(
                        ", scroll reacts {:.1} ms (median of {}), done {:.0} ms",
                        a.median, a.n, b.median
                    ));
                }
            }
            Err(e) => line.push_str(&format!(", scroll failed: {e}")),
        }
    }
    if plan.has("resize") {
        match session.resize(8, grab) {
            Ok(v) => {
                for x in &v {
                    push(m, "resize_done", *x);
                }
                if let Some(s) = stats::summarize(&v) {
                    line.push_str(&format!(
                        ", resize final {:.0} ms (median of {})",
                        s.median, s.n
                    ));
                }
            }
            Err(e) => line.push_str(&format!(", resize failed: {e}")),
        }
    }
    if plan.interactive() {
        session.place(plan.rect)?;
        std::thread::sleep(Duration::from_millis(1500));
        line.push_str(&format!(
            ", window placed, client {:?}",
            win::client_size(session.hwnd)
        ));
    }
    if plan.has("nav") {
        let (small, big) = plan.nav.as_ref().ok_or("--nav-small and --nav-big")?;
        let save = (run == 1).then(|| format!("{out}\\nav-{}", kind.name()));
        let cpu_before = session.usage().cpu_ms;
        let times = scenarios::nav(
            session,
            &plan.folder,
            small,
            big,
            plan.limits,
            input,
            grab,
            save.as_deref(),
        )?;
        // Not for the resident shell, whose counters are not this window's.
        if !(resident && kind == Kind::Stock) {
            let after = session.usage();
            push(m, "nav_cpu", after.cpu_ms - cpu_before);
            push(m, "nav_private", after.private_mb);
            push(m, "nav_ws", after.working_set_mb);
            push(m, "nav_peak", after.peak_working_set_mb);
            line.push_str(&format!(
                ", after: CPU {:.0} ms, private {:.0} MB, peak {:.0} MB",
                after.cpu_ms - cpu_before,
                after.private_mb,
                after.peak_working_set_mb
            ));
        }
        for t in &times {
            let (react, ready) = match t.step {
                Step::TypeSmall => ("nav_small_react", "nav_small_ready"),
                Step::TypeBig => ("nav_big_react", "nav_big_ready"),
                Step::Back => ("back_react", "back_ready"),
                Step::Forward => ("fwd_react", "fwd_ready"),
            };
            push(m, "nav_gap", t.gap);
            push(m, react, t.reacts);
            push(m, ready, t.ready);
            line.push_str(&format!(", {:?} {:.0}/{:.0} ms", t.step, t.reacts, t.ready));
        }
    }
    if plan.has("wheel") {
        let times = scenarios::wheel(session, plan.scroll_events, 3, input, grab)?;
        let (mut f, mut d, mut p) = (Vec::new(), Vec::new(), Vec::new());
        for t in &times {
            push(m, "wheel_first", t.first);
            push(m, "wheel_done", t.done);
            push(m, "wheel_pictures", t.pictures as f64);
            f.push(t.first);
            d.push(t.done);
            p.push(t.pictures as f64);
        }
        if let (Some(a), Some(b), Some(c)) = (
            stats::summarize(&f),
            stats::summarize(&d),
            stats::summarize(&p),
        ) {
            line.push_str(&format!(
                ", wheel reacts {:.0} ms, stops {:.0} ms, {:.0} pictures per event (median of {})",
                a.median, b.median, c.median, a.n
            ));
        }
        let _ = grab.save_png(&format!("{out}\\{}-run{run:02}-wheel.png", kind.name()));
    }
    if plan.has("search") {
        let term = plan
            .search_term
            .as_deref()
            .ok_or("--search-term is required")?;
        let r = scenarios::search(session, term, plan.limits, input, grab)?;
        push(m, "search_react", r.reacts);
        push(m, "search_done", r.done);
        push(m, "search_busy", r.busy_ms);
        if !(resident && kind == Kind::Stock) {
            push(m, "search_cpu", r.cpu_ms);
            push(m, "search_peak", r.peak_mb);
        }
        let _ = grab.save_png(&format!("{out}\\{}-run{run:02}-search.png", kind.name()));
        line.push_str(&format!(
            ", search {term:?}: reacts {:.0} ms, results standing {:.0} ms, CPU {:.0} ms, machine {:.0} ms, peak {:.0} MB",
            r.reacts, r.done, r.cpu_ms, r.busy_ms, r.peak_mb
        ));
    }
    if plan.has("thumbs-cold") || plan.has("thumbs-warm") {
        let folder = cold.map_or_else(|| format!("{}\\warm-media", plan.folder), |c| c.0.clone());
        let r = scenarios::thumbs(
            session,
            &folder,
            plan.view_key,
            plan.thumb_count,
            plan.limits,
            input,
            grab,
        )?;
        push(m, "thumb_switch", r.switch_at);
        push(m, "thumb_first", r.first_thumb);
        push(m, "thumb_done", r.done);
        push(m, "thumb_done_switch", r.done - r.switch_at);
        push(m, "thumb_busy", r.busy_ms);
        push(m, "thumb_base", r.base_busy_ms_per_s);
        push(
            m,
            "thumb_net",
            r.busy_ms - r.base_busy_ms_per_s * r.done / 1000.0,
        );
        push(m, "thumb_count", f64::from(r.count));
        if let Some((at, cpu)) = r.same {
            push(m, "thumb_same", at);
            if !(resident && kind == Kind::Stock) {
                push(m, "thumb_same_cpu", cpu);
            }
        }
        if !(resident && kind == Kind::Stock) {
            push(m, "thumb_cpu", r.cpu_ms);
            push(m, "thumb_peak", r.peak_mb);
        }
        let _ = grab.save_png(&format!("{out}\\{}-run{run:02}-thumbs.png", kind.name()));
        line.push_str(&format!(
            ", switch {:.0}, first thumbnail {:.0}, all {:.0} ms, CPU {:.0} ms, machine {:.0} ms (idle {:.0}/s), peak {:.0} MB, {} thumbnails, same-count at {:?} ms",
            r.switch_at,
            r.first_thumb,
            r.done,
            r.cpu_ms,
            r.busy_ms,
            r.base_busy_ms_per_s,
            r.peak_mb,
            r.count,
            r.same.map(|x| x.0.round())
        ));
    }
    Ok(line)
}

fn cell(s: Option<Summary>) -> String {
    match s {
        Some(s) => format!("{:.1} / {:.1}", s.median, s.p95),
        None => "-".into(),
    }
}

fn run(args: &[String]) -> R<()> {
    let folder = arg(args, "--folder").ok_or("--folder is required")?;
    let out = arg(args, "--out").unwrap_or_else(|| ".".into());
    let runs: usize = arg(args, "--runs")
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or(10);
    let tests_arg = arg(args, "--tests").unwrap_or_else(|| "open,idle".into());
    let tests: Vec<&str> = tests_arg.split(',').collect();
    let scroll_events: usize = arg(args, "--scroll-events")
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or(12);
    let only = arg(args, "--only");
    let nav = arg(args, "--nav-small").zip(arg(args, "--nav-big"));
    let plan = Plan {
        setup: setup_from(args, &out),
        folder: folder.clone(),
        tests,
        scroll_events,
        out: out.clone(),
        rect: arg(args, "--rect")
            .and_then(|s| parse_rect(&s))
            .unwrap_or((100, 100, 1600, 1000)),
        nav,
        media: arg(args, "--media"),
        search_term: arg(args, "--search-term"),
        thumb_count: number(args, "--thumb-count").map_or(40, |n| n as u32),
        view_key: arg(args, "--view-key")
            .and_then(|s| s.bytes().next())
            .unwrap_or(b'2'),
        limits: Limits {
            quiet_ms: number(args, "--quiet-ms").unwrap_or(1000.0),
            max_ms: number(args, "--max-ms").unwrap_or(60000.0),
        },
    };
    let interactive = ["nav", "thumbs-cold", "thumbs-warm", "search", "wheel"]
        .iter()
        .filter(|t| plan.has(t))
        .count();
    if interactive > 1 {
        return Err("only one of nav, thumbs-cold, thumbs-warm, search, wheel per run".into());
    }
    if (plan.interactive() || plan.setup.resident) && !input::on_input_desktop() {
        return Err("this needs the real desktop: run with a visible desktop session".into());
    }
    let min_idle = number(args, "--min-idle-s").unwrap_or(60.0);
    let mut injector = Injector::new((min_idle * 1000.0) as u32);
    if plan.setup.resident {
        println!(
            "resident shell mode, {} Explorer windows open before the first run",
            win::class_windows("CabinetWClass").len()
        );
    }
    println!("shell processes (never ended): {:?}", win::shell_pids());
    let mut order = vec![Kind::Stock, Kind::Reforge];
    if let Some(o) = &only {
        order.retain(|k| k.name() == o);
    }
    let mut stock = Metrics::new();
    let mut reforge = Metrics::new();
    let mut failures = 0;
    // Warm thumbnails: one folder, seen once by both programs before anything is counted.
    let warm = if plan.has("thumbs-warm") {
        let master = plan.media.as_deref().ok_or("--media is required")?;
        let dest = format!("{folder}\\warm-media");
        let files = scenarios::copy_fresh(master, &dest, 0, 0)?;
        let copy = MediaCopy(dest, files);
        std::thread::sleep(Duration::from_secs(3));
        for &kind in &order {
            let line = one_run(&plan, kind, 0, &mut injector, &mut Metrics::new())?;
            println!("priming {line}");
        }
        Some(copy)
    } else {
        None
    };
    for run_no in 1..=runs {
        // Alternate who goes first so neither always benefits from the other having warmed the disk.
        let mut kinds = order.clone();
        if run_no % 2 == 0 {
            kinds.reverse();
        }
        for kind in kinds {
            if plan.interactive() {
                injector.park_mouse(2400, 700);
            }
            let m = if kind == Kind::Stock {
                &mut stock
            } else {
                &mut reforge
            };
            match one_run(&plan, kind, run_no, &mut injector, m) {
                Ok(line) => println!("{line}"),
                Err(e) if e.to_string().starts_with(USER_ACTIVE) => return Err(e),
                Err(e) => {
                    failures += 1;
                    println!("{:<7} run {run_no}: FAILED: {e}", kind.name());
                    if failures >= 3 {
                        return Err("three failed runs, stopping".into());
                    }
                }
            }
            let _ = std::io::stdout().flush();
            std::thread::sleep(Duration::from_millis(800));
        }
    }
    drop(warm);
    println!();
    println!("folder: {folder}");
    println!("| metric | stock median / p95 | reforge median / p95 | stock / reforge (median) |");
    println!("|--------|--------------------|----------------------|--------------------------|");
    for (key, label, unit) in METRICS {
        let s = stock.get(key).and_then(|v| stats::summarize(v));
        let r = reforge.get(key).and_then(|v| stats::summarize(v));
        if s.is_none() && r.is_none() {
            continue;
        }
        let ratio = match (s, r) {
            (Some(s), Some(r)) if r.median > 0.0 => format!("{:.1}x", s.median / r.median),
            _ => "-".into(),
        };
        println!(
            "| {label} ({unit}) | {} (n={}) | {} (n={}) | {ratio} |",
            cell(s),
            s.map_or(0, |x| x.n),
            cell(r),
            r.map_or(0, |x| x.n)
        );
    }
    Ok(())
}
