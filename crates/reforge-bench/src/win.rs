//! The Windows side of the benchmark: start a program as a real process, find its window, take
//! captures of it with PrintWindow (the same way for every program), and read its resource use.
//!
//! Everything here observes from outside. The program under test gets no hooks, no flags that
//! change how it works (Reforge only gets `--new-window` and a settings file of its own), and the
//! user's screen is never captured: PrintWindow reads the program's own window.

use crate::logic;
use crate::stats::{self, Frame};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM},
        System::{
            ProcessStatus::{
                GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
            },
            StationsAndDesktops::{
                CloseDesktop, DESKTOP_ENUMERATE, DESKTOP_READOBJECTS, EnumDesktopWindows,
                EnumDesktopsW, GetProcessWindowStation, OpenDesktopW,
            },
            Threading::{
                GetProcessHandleCount, GetProcessTimes, GetSystemTimes, OpenProcess,
                PROCESS_QUERY_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, PROCESS_VM_READ,
                TerminateProcess, WaitForSingleObject,
            },
        },
        UI::WindowsAndMessaging::*,
    },
    core::BOOL,
};

type R<T> = Result<T, Box<dyn std::error::Error>>;

/// Which program is being measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Reforge,
    Stock,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Reforge => "reforge",
            Kind::Stock => "stock",
        }
    }
    fn class(self) -> &'static str {
        match self {
            Kind::Reforge => "ReforgeExplorer",
            Kind::Stock => "CabinetWClass",
        }
    }
}

/// How to start the programs.
#[derive(Clone, Debug)]
pub struct Setup {
    pub reforge_exe: String,
    pub stock_exe: String,
    /// Arguments for the stock program; `{folder}` is replaced by the folder to open.
    pub stock_args: String,
    /// Window size to ask Reforge for (the stock window opens at its own remembered size).
    pub size: Option<(i32, i32)>,
    /// Settings file for Reforge, deleted before every start so each run begins at the defaults.
    pub settings_file: String,
    /// Start the stock program as a user does, so the already running shell opens the window.
    /// Its process is the whole desktop shell, so it is never measured and never ended.
    pub resident: bool,
    /// Watch after the window shows: minimum time, unchanged time that counts as done, give up.
    pub min_ms: f64,
    pub quiet_ms: f64,
    pub max_ms: f64,
}

/// A running program with its window.
pub struct Session {
    pub kind: Kind,
    /// The process that owns the window. For the stock program this is not the process we
    /// started: that one hands the request to a new Explorer process and ends.
    pub pid: u32,
    /// Handle of the owning process. None for the resident shell, which therefore cannot be
    /// measured or ended.
    proc: Option<HANDLE>,
    child: Child,
    pub hwnd: HWND,
    /// Window rectangle before the harness moved it, put back before closing.
    restore: Option<RECT>,
}

/// Times of one start, in milliseconds since the process was created.
#[derive(Clone, Debug, Default)]
pub struct OpenTimes {
    pub window: f64,
    pub first_frame: f64,
    pub first_change: Option<f64>,
    pub body_ready: f64,
    pub ready_exact: f64,
    pub ready_tolerant: f64,
    pub quiet_ms: f64,
    pub settled: bool,
    pub frames: usize,
    pub grab_ms: f64,
    pub size: (i32, i32),
    /// Picture changes later than 2 s.
    pub late: Vec<LateChange>,
}

/// One visible change of the picture long after the start.
#[derive(Clone, Copy, Debug)]
pub struct LateChange {
    pub t_ms: f64,
    /// How different the two pictures are, 0 to 1.
    pub difference: f64,
    /// Where it happened: left, top, right, bottom in pixels.
    pub area: (i32, i32, i32, i32),
}

/// Resource use of a process at one moment.
#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    pub working_set_mb: f64,
    pub peak_working_set_mb: f64,
    pub private_mb: f64,
    pub cpu_ms: f64,
    pub handles: u32,
}

/// Make `Sleep` accurate to about a millisecond for the rest of the run.
pub fn fine_timer() {
    // SAFETY: a plain timer-resolution request with no pointers.
    unsafe {
        windows::Win32::Media::timeBeginPeriod(1);
    }
}

struct Find {
    /// Only windows of this process (None: any process on this desktop).
    pid: Option<u32>,
    class: String,
    /// Windows that existed before the program was started.
    exclude: Vec<isize>,
    /// Collect every window of the class instead of stopping at the first match.
    collect: bool,
    all: Vec<isize>,
    found: Option<(HWND, u32)>,
}

unsafe extern "system" fn find_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the address of the `Find` that EnumWindows' caller keeps alive.
    let find = unsafe { &mut *(lparam.0 as *mut Find) };
    let mut pid = 0;
    // SAFETY: local out pointer, window handle comes from the enumeration.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if find.pid.is_some_and(|p| p != pid) {
        return BOOL(1);
    }
    let mut class = [0u16; 128];
    // SAFETY: live window and a correctly sized buffer.
    let n = unsafe { GetClassNameW(hwnd, &mut class) };
    if String::from_utf16_lossy(&class[..n.max(0) as usize]) != find.class {
        return BOOL(1);
    }
    if find.collect {
        find.all.push(hwnd.0 as isize);
        return BOOL(1);
    }
    if find.exclude.contains(&(hwnd.0 as isize)) {
        return BOOL(1);
    }
    // SAFETY: reads the visibility flag of a live window.
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return BOOL(1);
    }
    find.found = Some((hwnd, pid));
    BOOL(0)
}

fn enum_find(find: &mut Find) {
    // SAFETY: the callback only runs inside this call and `find` outlives it.
    unsafe {
        let _ = EnumWindows(Some(find_cb), LPARAM(find as *mut Find as isize));
    }
}

/// The visible top-level window of `class` on this desktop that was not there before (and, when
/// `pid` is given, belongs to that process), with its owner process.
fn find_window(pid: Option<u32>, class: &str, exclude: &[isize]) -> Option<(HWND, u32)> {
    let mut find = Find {
        pid,
        class: class.to_string(),
        exclude: exclude.to_vec(),
        collect: false,
        all: Vec::new(),
        found: None,
    };
    enum_find(&mut find);
    find.found
}

/// Every window of `class` on this desktop right now.
pub fn class_windows(class: &str) -> Vec<isize> {
    let mut find = Find {
        pid: None,
        class: class.to_string(),
        exclude: Vec::new(),
        collect: true,
        all: Vec::new(),
        found: None,
    };
    enum_find(&mut find);
    find.all
}

pub fn client_size(hwnd: HWND) -> Option<(i32, i32)> {
    let mut r = RECT::default();
    // SAFETY: live window, local out rectangle.
    unsafe { GetClientRect(hwnd, &mut r) }.ok()?;
    Some((r.right - r.left, r.bottom - r.top))
}

fn window_rect(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    // SAFETY: live window, local out rectangle.
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    Some(r)
}

pub const SIG_W: usize = 32;
const SIG_H: usize = 18;

/// Takes captures of one window, reusing its pixel buffer while the size stays the same.
#[derive(Default)]
pub struct Grabber {
    canvas: Option<reforge_ui::Canvas>,
}

impl Grabber {
    /// Capture the window now. The time stamp is taken after PrintWindow returns, so it is an upper
    /// bound for when the pixels were produced (off by at most one capture, about `grab_ms`).
    pub fn grab(&mut self, hwnd: HWND, t0: Instant) -> Option<Frame> {
        let (w, h) = client_size(hwnd)?;
        if w < 8 || h < 8 {
            return None;
        }
        if self.canvas.as_ref().map(|c| (c.width, c.height)) != Some((w, h)) {
            self.canvas = Some(reforge_ui::Canvas::new(w, h).ok()?);
        }
        let canvas = self.canvas.as_ref()?;
        if !reforge_win::frame::capture_client(hwnd, canvas.hdc()) {
            return None;
        }
        reforge_win::frame::flush();
        let t_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let px = canvas.pixels();
        let (w, h) = (w as usize, h as usize);
        let mut sig = vec![0u32; SIG_W * SIG_H];
        let col: Vec<usize> = (0..w).map(|x| x * SIG_W / w).collect();
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut body_hash = 0xcbf2_9ce4_8422_2325u64;
        let body_y = 135.min(h);
        let mut marker = logic::Blocks::default();
        for y in 0..h {
            let row = &px[y * w..(y + 1) * w];
            let cells = &mut sig[(y * SIG_H / h) * SIG_W..][..SIG_W];
            if y >= body_y {
                marker.row(row);
            }
            for (x, p) in row.iter().enumerate() {
                let p = p & 0x00ff_ffff;
                hash = (hash ^ p as u64).wrapping_mul(0x0000_0100_0000_01b3);
                if y >= body_y {
                    body_hash = (body_hash ^ p as u64).wrapping_mul(0x0000_0100_0000_01b3);
                }
                cells[col[x]] += (p & 0xff) + ((p >> 8) & 0xff) + ((p >> 16) & 0xff);
            }
        }
        Some(Frame {
            t_ms,
            hash,
            body_hash,
            marker: marker.count(),
            sig,
        })
    }

    /// Save the most recent capture as a PNG.
    pub fn save_png(&self, path: &str) -> R<()> {
        let Some(c) = &self.canvas else {
            return Err("nothing captured yet".into());
        };
        let mut enc = png::Encoder::new(
            std::fs::File::create(path)?,
            c.width as u32,
            c.height as u32,
        );
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&c.to_rgba())?;
        Ok(())
    }
}

fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

/// Memory, CPU time and handle count of a process we started.
pub fn usage(h: HANDLE) -> Usage {
    let mut u = Usage::default();
    let mut pmc = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: valid process handle with query rights; the buffer is the EX layout with its size in `cb`.
    let ok = unsafe {
        GetProcessMemoryInfo(
            h,
            &mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX as *mut PROCESS_MEMORY_COUNTERS,
            pmc.cb,
        )
    };
    if ok.is_ok() {
        u.working_set_mb = pmc.WorkingSetSize as f64 / 1_048_576.0;
        u.peak_working_set_mb = pmc.PeakWorkingSetSize as f64 / 1_048_576.0;
        u.private_mb = pmc.PrivateUsage as f64 / 1_048_576.0;
    }
    let (mut c, mut e, mut k, mut us) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: valid process handle, local out structs.
    if unsafe { GetProcessTimes(h, &mut c, &mut e, &mut k, &mut us) }.is_ok() {
        u.cpu_ms = (ft(k) + ft(us)) as f64 / 10_000.0;
    }
    let mut n = 0u32;
    // SAFETY: valid process handle, local out value.
    if unsafe { GetProcessHandleCount(h, &mut n) }.is_ok() {
        u.handles = n;
    }
    u
}

/// Visible changes after the first two seconds, to see what keeps a window from being done.
fn late_changes(frames: &[Frame], (w, h): (i32, i32)) -> Vec<LateChange> {
    let mut out = Vec::new();
    for pair in frames.windows(2) {
        if pair[1].t_ms < 2000.0 || pair[0].hash == pair[1].hash {
            continue;
        }
        let dist = stats::sig_distance(&pair[0].sig, &pair[1].sig);
        if let Some(b) = stats::changed_box(&pair[0].sig, &pair[1].sig, SIG_W, w, h) {
            out.push(LateChange {
                t_ms: pair[1].t_ms,
                difference: dist,
                area: b,
            });
        }
    }
    out.truncate(6);
    out
}

impl Session {
    /// Start the program on `folder` and watch until its window is up and has stopped changing.
    /// `quiet_ms` of unchanged frames (and at least `min_ms` since the window appeared) end the watch.
    pub fn open(
        kind: Kind,
        setup: &Setup,
        folder: &str,
        grab: &mut Grabber,
    ) -> R<(Session, OpenTimes, Vec<Frame>)> {
        let resident_stock = setup.resident && kind == Kind::Stock;
        let (min_ms, quiet_ms, max_ms) = (setup.min_ms, setup.quiet_ms, setup.max_ms);
        let mut cmd;
        match kind {
            Kind::Reforge => {
                let _ = std::fs::remove_file(&setup.settings_file);
                cmd = Command::new(&setup.reforge_exe);
                cmd.arg(folder).arg("--new-window");
                cmd.arg("--settings-file").arg(&setup.settings_file);
                if let Some((w, h)) = setup.size {
                    cmd.arg("--size").arg(format!("{w}x{h}"));
                }
            }
            Kind::Stock if resident_stock => {
                cmd = Command::new(&setup.stock_exe);
                cmd.raw_arg(format!("\"{folder}\""));
            }
            Kind::Stock => {
                cmd = Command::new(&setup.stock_exe);
                cmd.raw_arg(setup.stock_args.replace("{folder}", folder));
            }
        }
        // Windows already on this desktop (leftovers must never be mistaken for the new one).
        let before = class_windows(kind.class());
        let t0 = Instant::now();
        let mut child = cmd.spawn()?;
        let only_pid = (kind == Kind::Reforge).then(|| child.id());
        let (hwnd, pid) = loop {
            if let Some(found) = find_window(only_pid, kind.class(), &before) {
                break found;
            }
            // Reforge's own process must still be alive; the stock launcher ends on purpose.
            if kind == Kind::Reforge
                && let Ok(Some(status)) = child.try_wait()
            {
                return Err(
                    format!("the process ended ({status}) before showing its window").into(),
                );
            }
            if t0.elapsed() > Duration::from_secs(30) {
                if may_end(child.id()) {
                    let _ = child.kill();
                }
                return Err("no window after 30 s".into());
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let proc = if resident_stock {
            None
        } else {
            // SAFETY: opens the process that owns the window we just saw, to read its use and end it.
            Some(unsafe {
                OpenProcess(
                    PROCESS_QUERY_INFORMATION
                        | PROCESS_VM_READ
                        | PROCESS_TERMINATE
                        | PROCESS_SYNCHRONIZE,
                    false,
                    pid,
                )
            }?)
        };
        let t_window = t0.elapsed().as_secs_f64() * 1000.0;
        let mut frames: Vec<Frame> = Vec::new();
        let mut grab_total = 0.0;
        let mut run_start = 0usize;
        let mut settled = false;
        let mut saved_late = 0usize;
        let save_late_dir = std::env::var("REFORGE_BENCH_SAVE_LATE").ok();
        loop {
            let before = t0.elapsed().as_secs_f64() * 1000.0;
            match grab.grab(hwnd, t0) {
                Some(f) => {
                    grab_total += f.t_ms - before;
                    if frames.last().is_some_and(|l| l.hash != f.hash) {
                        run_start = frames.len();
                        if f.t_ms >= 2000.0
                            && saved_late < 3
                            && let Some(dir) = &save_late_dir
                        {
                            let _ = grab.save_png(&format!(
                                "{dir}\\late-{}-{saved_late}-{:.0}ms.png",
                                kind.name(),
                                f.t_ms
                            ));
                            saved_late += 1;
                        }
                    }
                    frames.push(f);
                }
                None => std::thread::sleep(Duration::from_millis(1)),
            }
            let now = t0.elapsed().as_secs_f64() * 1000.0;
            if let Some(last) = frames.last()
                && now - t_window >= min_ms
                && last.t_ms - frames[run_start].t_ms >= quiet_ms
            {
                settled = true;
                break;
            }
            if now > max_ms {
                break;
            }
        }
        if frames.is_empty() {
            let failed = Session {
                kind,
                pid,
                proc,
                child,
                hwnd,
                restore: None,
            };
            failed.close()?;
            return Err("the window never produced a capture".into());
        }
        let body_ready = frames[stats::body_stable_from(&frames).unwrap_or(0)].t_ms;
        let ready_exact = frames[stats::stable_from(&frames).unwrap_or(0)].t_ms;
        let ready_tol = frames[stats::stable_from_tol(&frames, 0.002).unwrap_or(0)].t_ms;
        let times = OpenTimes {
            window: t_window,
            first_frame: frames[0].t_ms,
            first_change: stats::first_change(&frames).map(|i| frames[i].t_ms),
            body_ready,
            ready_exact,
            ready_tolerant: ready_tol,
            quiet_ms: frames.last().map(|l| l.t_ms).unwrap_or(0.0) - frames[run_start].t_ms,
            settled,
            frames: frames.len(),
            grab_ms: grab_total / frames.len() as f64,
            size: client_size(hwnd).unwrap_or((0, 0)),
            late: late_changes(&frames, client_size(hwnd).unwrap_or((1, 1))),
        };
        Ok((
            Session {
                kind,
                pid,
                proc,
                child,
                hwnd,
                restore: None,
            },
            times,
            frames,
        ))
    }

    /// Memory, CPU time and handles of the process that owns the window. All zero for the
    /// resident shell, which is not measured.
    pub fn usage(&self) -> Usage {
        self.proc.map(usage).unwrap_or_default()
    }

    /// Give the window the same outer rectangle for both programs, as a user would by dragging.
    /// The rectangle it had before is put back when it is closed.
    pub fn place(&mut self, (x, y, w, h): (i32, i32, i32, i32)) -> R<()> {
        let before = window_rect(self.hwnd).ok_or("no window rect")?;
        self.restore.get_or_insert(before);
        // SAFETY: restores (if maximized) and moves a window of the program under test.
        unsafe {
            if IsZoomed(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE)?;
        }
        Ok(())
    }

    /// CPU use in percent of one core while the program sits idle for `ms`.
    pub fn idle_cpu_percent(&self, ms: u64) -> f64 {
        let a = self.usage().cpu_ms;
        std::thread::sleep(Duration::from_millis(ms));
        let b = self.usage().cpu_ms;
        (b - a) / ms as f64 * 100.0
    }

    /// Centre of the list on the screen: where a real wheel event has to be pointed.
    pub fn list_center(&self) -> R<(i32, i32)> {
        let r = window_rect(self.list_window()).ok_or("no list window")?;
        Ok(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
    }

    /// Where mouse-wheel messages go: the program's list. For the stock program that is the
    /// largest DirectUI child window, for Reforge the window itself.
    fn list_window(&self) -> HWND {
        match self.kind {
            Kind::Reforge => self.hwnd,
            Kind::Stock => largest_child(self.hwnd, "DirectUIHWND").unwrap_or(self.hwnd),
        }
    }

    /// Scroll the list `events` times by `notches` wheel notches and measure, per event, how long
    /// until the picture changes and until it stops changing.
    pub fn scroll(&self, events: usize, notches: i32, grab: &mut Grabber) -> R<Vec<(f64, f64)>> {
        let target = self.list_window();
        let r = window_rect(target).ok_or("no list window")?;
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let mut out = Vec::new();
        let t0 = Instant::now();
        let mut base = grab.grab(self.hwnd, t0).ok_or("capture failed")?.hash;
        for _ in 0..events {
            std::thread::sleep(Duration::from_millis(120));
            let delta = (-120 * notches) as i16 as u16 as usize;
            let t_send = Instant::now();
            // SAFETY: posts a wheel message to a window of the program under test.
            unsafe {
                let _ = PostMessageW(
                    Some(target),
                    WM_MOUSEWHEEL,
                    WPARAM(delta << 16),
                    LPARAM((((y as u16 as usize) << 16) | (x as u16 as usize)) as isize),
                );
            }
            let mut first = None;
            let mut last_change = Instant::now();
            let mut last_hash = base;
            let deadline = t_send + Duration::from_secs(3);
            loop {
                if let Some(f) = grab.grab(self.hwnd, t0)
                    && f.hash != last_hash
                {
                    last_hash = f.hash;
                    last_change = Instant::now();
                    first.get_or_insert_with(|| t_send.elapsed().as_secs_f64() * 1000.0);
                }
                if first.is_some() && last_change.elapsed() > Duration::from_millis(150) {
                    break;
                }
                if Instant::now() > deadline {
                    break;
                }
            }
            match first {
                Some(f) => out.push((f, last_change.duration_since(t_send).as_secs_f64() * 1000.0)),
                None => return Err("scrolling never changed the picture".into()),
            }
            base = last_hash;
        }
        Ok(out)
    }

    /// Resize the window back and forth `times` and measure how long until the picture at the
    /// new size is final (`SetWindowPos` is synchronous, so its own duration is included).
    pub fn resize(&self, times: usize, grab: &mut Grabber) -> R<Vec<f64>> {
        let r = window_rect(self.hwnd).ok_or("no window rect")?;
        let (w0, h0) = (r.right - r.left, r.bottom - r.top);
        let sizes = [(w0 - 400, h0 - 250), (w0, h0)];
        let mut out = Vec::new();
        for i in 0..times {
            std::thread::sleep(Duration::from_millis(150));
            let (w, h) = sizes[i % 2];
            let t0 = Instant::now();
            // SAFETY: moves a window of the program under test; no pointers involved.
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    r.left,
                    r.top,
                    w,
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            let mut frames: Vec<Frame> = Vec::new();
            loop {
                if let Some(f) = grab.grab(self.hwnd, t0) {
                    frames.push(f);
                }
                let el = t0.elapsed().as_secs_f64() * 1000.0;
                if let Some(i) = stats::stable_from(&frames)
                    && frames.last().unwrap().t_ms - frames[i].t_ms >= 200.0
                {
                    out.push(frames[i].t_ms);
                    break;
                }
                if el > 4000.0 {
                    return Err("the picture never settled after a resize".into());
                }
            }
        }
        Ok(out)
    }

    /// Ask the window to close. For a process of our own: if it does not end in time, end it.
    /// For the resident shell: only wait until the window is gone, never touch the process.
    pub fn close(mut self) -> R<()> {
        if let Some(r) = self.restore {
            // SAFETY: moves a window of the program under test back to where it was.
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        // SAFETY: posts WM_CLOSE to the window of the program we started.
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        let Some(proc) = self.proc else {
            let start = Instant::now();
            // SAFETY: only asks whether the window still exists.
            while unsafe { IsWindow(Some(self.hwnd)) }.as_bool() {
                if start.elapsed() > Duration::from_secs(5) {
                    return Err("the shell window did not close within 5 s, left open".into());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = self.child.try_wait();
            return Ok(());
        };
        // SAFETY: waits on a process handle we opened with SYNCHRONIZE; it is ended only when the
        // guard says it is not the shell.
        let result = unsafe {
            let mut result = Ok(());
            if WaitForSingleObject(proc, 4000) != windows::Win32::Foundation::WAIT_OBJECT_0 {
                if may_end(self.pid) {
                    let _ = TerminateProcess(proc, 1);
                    let _ = WaitForSingleObject(proc, 4000);
                } else {
                    result = Err("refusing to end the desktop shell's process".into());
                }
            }
            let _ = CloseHandle(proc);
            result
        };
        let _ = self.child.try_wait();
        result
    }
}

struct Biggest {
    class: String,
    best: Option<(i64, HWND)>,
}

unsafe extern "system" fn biggest_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the address of the `Biggest` kept alive by the caller.
    let b = unsafe { &mut *(lparam.0 as *mut Biggest) };
    let mut class = [0u16; 128];
    // SAFETY: live window and a correctly sized buffer.
    let n = unsafe { GetClassNameW(hwnd, &mut class) };
    if String::from_utf16_lossy(&class[..n.max(0) as usize]) == b.class
        && let Some(r) = window_rect(hwnd)
    {
        let area = (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
        if b.best.is_none_or(|(a, _)| area > a) {
            b.best = Some((area, hwnd));
        }
    }
    BOOL(1)
}

fn largest_child(parent: HWND, class: &str) -> Option<HWND> {
    let mut b = Biggest {
        class: class.to_string(),
        best: None,
    };
    // SAFETY: the callback only runs inside this call and `b` outlives it.
    unsafe {
        let _ = EnumChildWindows(
            Some(parent),
            Some(biggest_cb),
            LPARAM(&mut b as *mut Biggest as isize),
        );
    }
    b.best.map(|(_, h)| h)
}

struct Tree {
    lines: Vec<String>,
}

unsafe extern "system" fn tree_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the address of the `Tree` kept alive by the caller.
    let t = unsafe { &mut *(lparam.0 as *mut Tree) };
    let mut class = [0u16; 128];
    // SAFETY: live window and a correctly sized buffer.
    let n = unsafe { GetClassNameW(hwnd, &mut class) };
    let mut depth = 0;
    // SAFETY: walks up the parent chain of a live window.
    let mut p = unsafe { GetParent(hwnd) }.ok();
    while let Some(w) = p {
        depth += 1;
        // SAFETY: as above.
        p = unsafe { GetParent(w) }.ok();
        if depth > 12 {
            break;
        }
    }
    let r = window_rect(hwnd).unwrap_or_default();
    t.lines.push(format!(
        "{}{} {}x{} at {},{}",
        "  ".repeat(depth),
        String::from_utf16_lossy(&class[..n.max(0) as usize]),
        r.right - r.left,
        r.bottom - r.top,
        r.left,
        r.top
    ));
    BOOL(1)
}

/// The class names, sizes and positions of all child windows, for finding out what a program is made of.
pub fn window_tree(hwnd: HWND) -> Vec<String> {
    let mut t = Tree { lines: Vec::new() };
    // SAFETY: the callback only runs inside this call and `t` outlives it.
    unsafe {
        let _ = EnumChildWindows(
            Some(hwnd),
            Some(tree_cb),
            LPARAM(&mut t as *mut Tree as isize),
        );
    }
    t.lines
}

/// Screen position check used by the probe output.
pub fn client_origin(hwnd: HWND) -> Option<(i32, i32)> {
    let mut p = POINT::default();
    // SAFETY: live window, local point.
    unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut p) }
        .as_bool()
        .then_some((p.x, p.y))
}

struct Listing {
    desktop: String,
    lines: Vec<String>,
}

unsafe extern "system" fn list_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the address of the `Listing` kept alive by the caller.
    let l = unsafe { &mut *(lparam.0 as *mut Listing) };
    let mut pid = 0;
    // SAFETY: local out pointer, window handle comes from the enumeration.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    let mut class = [0u16; 128];
    // SAFETY: live window and a correctly sized buffer.
    let n = unsafe { GetClassNameW(hwnd, &mut class) };
    let mut title = [0u16; 128];
    // SAFETY: live window and a correctly sized buffer.
    let t = unsafe { GetWindowTextW(hwnd, &mut title) };
    // SAFETY: reads the visibility flag of a live window.
    let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
    l.lines.push(format!(
        "{} pid {pid} {} visible={visible} title={:?}",
        l.desktop,
        String::from_utf16_lossy(&class[..n.max(0) as usize]),
        String::from_utf16_lossy(&title[..t.max(0) as usize]),
    ));
    BOOL(1)
}

unsafe extern "system" fn desktop_cb(name: windows::core::PCWSTR, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the address of the `Vec<String>` kept alive by the caller.
    let names = unsafe { &mut *(lparam.0 as *mut Vec<String>) };
    // SAFETY: the system passes a valid NUL-terminated name for the duration of the call.
    names.push(unsafe { name.to_string() }.unwrap_or_default());
    BOOL(1)
}

/// Names of the desktops of this window station.
fn desktop_names() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    // SAFETY: the callback only runs inside this call and `names` outlives it.
    unsafe {
        if let Ok(ws) = GetProcessWindowStation() {
            let _ = EnumDesktopsW(
                Some(ws),
                Some(desktop_cb),
                LPARAM(&mut names as *mut Vec<String> as isize),
            );
        }
    }
    names
}

unsafe extern "system" fn shell_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the address of the `Vec<u32>` kept alive by the caller.
    let pids = unsafe { &mut *(lparam.0 as *mut Vec<u32>) };
    let mut class = [0u16; 64];
    // SAFETY: live window and a correctly sized buffer.
    let n = unsafe { GetClassNameW(hwnd, &mut class) };
    let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
    if class == "Progman" || class == "Shell_TrayWnd" {
        let mut pid = 0;
        // SAFETY: local out pointer, window handle comes from the enumeration.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if !pids.contains(&pid) {
            pids.push(pid);
        }
    }
    BOOL(1)
}

/// Processes that own the desktop or the taskbar: the shell, which must never be ended.
pub fn shell_pids() -> Vec<u32> {
    let mut pids: Vec<u32> = Vec::new();
    for name in desktop_names() {
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        // SAFETY: `wide` is a NUL-terminated name; read-only access; the callback only runs inside
        // the enumeration and `pids` outlives it.
        unsafe {
            if let Ok(desk) = OpenDesktopW(
                windows::core::PCWSTR(wide.as_ptr()),
                Default::default(),
                false,
                DESKTOP_READOBJECTS.0 | DESKTOP_ENUMERATE.0,
            ) {
                let _ = EnumDesktopWindows(
                    Some(desk),
                    Some(shell_cb),
                    LPARAM(&mut pids as *mut Vec<u32> as isize),
                );
                let _ = CloseDesktop(desk);
            }
        }
    }
    pids
}

/// The guard every ending of a process goes through.
fn may_end(pid: u32) -> bool {
    logic::may_terminate(pid, &shell_pids())
}

/// Title text of a window.
pub fn window_title(hwnd: HWND) -> String {
    let mut title = [0u16; 260];
    // SAFETY: live window and a correctly sized buffer.
    let n = unsafe { GetWindowTextW(hwnd, &mut title) };
    String::from_utf16_lossy(&title[..n.max(0) as usize])
}

/// CPU time the whole machine has spent working so far, in milliseconds (all cores added up).
pub fn system_busy_ms() -> f64 {
    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: local out structs.
    if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_err() {
        return 0.0;
    }
    // Kernel time includes idle time.
    (ft(kernel) + ft(user)).saturating_sub(ft(idle)) as f64 / 10_000.0
}

/// Every top-level window of every desktop in this window station, read only. Used to check where
/// a program put its window (the invisible agent desktop or the user's own).
pub fn list_all_windows() -> Vec<String> {
    let names = desktop_names();
    let mut all = Vec::new();
    for name in names {
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        // SAFETY: `wide` is a NUL-terminated name; read-only access to the desktop's objects.
        let desk = unsafe {
            OpenDesktopW(
                windows::core::PCWSTR(wide.as_ptr()),
                Default::default(),
                false,
                DESKTOP_READOBJECTS.0 | DESKTOP_ENUMERATE.0,
            )
        };
        let Ok(desk) = desk else {
            all.push(format!("{name}: cannot be opened"));
            continue;
        };
        let mut l = Listing {
            desktop: name,
            lines: Vec::new(),
        };
        // SAFETY: the callback only runs inside this call and `l` outlives it.
        unsafe {
            let _ = EnumDesktopWindows(
                Some(desk),
                Some(list_cb),
                LPARAM(&mut l as *mut Listing as isize),
            );
            let _ = CloseDesktop(desk);
        }
        all.extend(l.lines);
    }
    all
}
