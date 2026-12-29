//! What a user does after the window is up: go to folders, go back and forward, look at pictures.
//! The same keys for both programs, the same observation from outside.

use crate::input::{Injector, VK_ALT, VK_CONTROL, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT};
use crate::logic::{self, NAV_STEPS, Step};
use crate::stats::{self, Frame};
use crate::win::{self, Grabber, Session};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

type R<T> = Result<T, Box<dyn std::error::Error>>;

fn ms(t0: Instant) -> f64 {
    t0.elapsed().as_secs_f64() * 1000.0
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// Captures after one action, with the program's CPU time and the machine's busy time at each.
struct Watch<'a> {
    session: &'a Session,
    grab: &'a mut Grabber,
    t0: Instant,
    frames: Vec<Frame>,
    cpu: Vec<f64>,
    busy: Vec<f64>,
}

impl<'a> Watch<'a> {
    fn new(session: &'a Session, grab: &'a mut Grabber, t0: Instant) -> Self {
        Watch {
            session,
            grab,
            t0,
            frames: Vec::new(),
            cpu: Vec::new(),
            busy: Vec::new(),
        }
    }

    fn take(&mut self) {
        match self.grab.grab(self.session.hwnd, self.t0) {
            Some(f) => {
                self.frames.push(f);
                self.cpu.push(self.session.usage().cpu_ms);
                self.busy.push(win::system_busy_ms());
            }
            None => sleep(1),
        }
    }

    /// Capture until the window title names `folder`.
    fn until_title(&mut self, folder: &str, max_ms: f64) -> R<()> {
        loop {
            if logic::title_names(&win::window_title(self.session.hwnd), folder) {
                return Ok(());
            }
            if ms(self.t0) > max_ms {
                return Err(format!(
                    "the window never showed {folder}: title is {:?}",
                    win::window_title(self.session.hwnd)
                )
                .into());
            }
            self.take();
        }
    }

    /// Capture until the body is different from `before` and has not changed for `quiet_ms`
    /// (and at least `min_ms` passed since `from_ms`). Returns the first frame of that last state.
    fn until_stable(
        &mut self,
        before: u64,
        from_ms: f64,
        min_ms: f64,
        quiet_ms: f64,
        max_ms: f64,
    ) -> R<usize> {
        let mut run_start = 0;
        loop {
            self.take();
            let n = self.frames.len();
            if n >= 2 && self.frames[n - 1].body_hash != self.frames[n - 2].body_hash {
                run_start = n - 1;
            }
            if let Some(last) = self.frames.last()
                && last.body_hash != before
                && ms(self.t0) - from_ms >= min_ms
                && last.t_ms - self.frames[run_start].t_ms >= quiet_ms
            {
                return Ok(stats::body_stable_from(&self.frames).unwrap_or(0));
            }
            if ms(self.t0) > max_ms {
                return Err(
                    if self.frames.last().is_some_and(|f| f.body_hash == before) {
                        "the picture never changed: the input did not land".into()
                    } else {
                        format!("the picture was still changing after {max_ms:.0} ms").into()
                    },
                );
            }
        }
    }
}

/// How long a navigation or view switch may take and what counts as done.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub quiet_ms: f64,
    pub max_ms: f64,
}

/// One measured navigation.
pub struct NavTime {
    pub step: Step,
    /// First capture whose body differs from before the key press.
    pub reacts: f64,
    /// Start of the final unchanged body.
    pub ready: f64,
    /// Average time from one capture to the next during this navigation: the timing resolution.
    pub gap: f64,
}

fn type_path(session: &Session, input: &mut Injector, path: &str) -> R<()> {
    input.chord(session.hwnd, &[VK_CONTROL], u16::from(b'L'))?;
    sleep(300);
    input.text(session.hwnd, path)?;
    // Both programs may open a completion list; give it time to appear before Enter.
    sleep(500);
    Ok(())
}

/// Type the small and the big folder, then go Back and Forward between them.
#[allow(clippy::too_many_arguments)]
pub fn nav(
    session: &Session,
    start: &str,
    small: &str,
    big: &str,
    limits: Limits,
    input: &mut Injector,
    grab: &mut Grabber,
    save: Option<&str>,
) -> R<Vec<NavTime>> {
    input.focus(session.hwnd)?;
    if !logic::title_names(&win::window_title(session.hwnd), logic::leaf(start)) {
        return Err(format!(
            "the start window title is {:?}, expected {}",
            win::window_title(session.hwnd),
            logic::leaf(start)
        )
        .into());
    }
    let mut out = Vec::new();
    // History the programs should have, to know where Back and Forward lead.
    let mut history = vec![start.to_string()];
    let mut at = 0usize;
    for (i, step) in NAV_STEPS.into_iter().enumerate() {
        sleep(500);
        let target = match step {
            Step::TypeSmall | Step::TypeBig => {
                let path = if step == Step::TypeSmall { small } else { big };
                history.truncate(at + 1);
                history.push(path.to_string());
                at += 1;
                path.to_string()
            }
            Step::Back => {
                at = at.checked_sub(1).ok_or("no history to go back to")?;
                history[at].clone()
            }
            Step::Forward => {
                at += 1;
                history
                    .get(at)
                    .ok_or("no history to go forward to")?
                    .clone()
            }
        };
        if matches!(step, Step::TypeSmall | Step::TypeBig) {
            type_path(session, input, &target)?;
        }
        let before = grab
            .grab(session.hwnd, Instant::now())
            .ok_or("capture failed")?
            .body_hash;
        let t0 = Instant::now();
        match step {
            Step::TypeSmall | Step::TypeBig => input.chord(session.hwnd, &[], VK_RETURN)?,
            Step::Back => input.chord(session.hwnd, &[VK_ALT], VK_LEFT)?,
            Step::Forward => input.chord(session.hwnd, &[VK_ALT], VK_RIGHT)?,
        }
        let mut watch = Watch::new(session, grab, t0);
        watch.until_title(logic::leaf(&target), limits.max_ms)?;
        let done = watch.until_stable(before, 0.0, 0.0, limits.quiet_ms, limits.max_ms)?;
        let ready = watch.frames[done].t_ms;
        let reacts = watch
            .frames
            .iter()
            .find(|f| f.body_hash != before)
            .map_or(ready, |f| f.t_ms);
        let gap = watch.frames.last().map_or(0.0, |f| f.t_ms) / watch.frames.len().max(1) as f64;
        input.check()?;
        if let Some(prefix) = save {
            grab.save_png(&format!("{prefix}-{i}-{step:?}.png"))?;
        }
        out.push(NavTime {
            step,
            reacts,
            ready,
            gap,
        });
    }
    Ok(out)
}

/// One real wheel event: how long until the picture reacts, until it stops, and how many
/// different pictures it showed on the way (1 means a jump, more means an animation).
pub struct WheelTime {
    pub first: f64,
    pub done: f64,
    pub pictures: usize,
}

/// Turn the real mouse wheel over the list `events` times, `notches` notches each, 700 ms apart.
pub fn wheel(
    session: &Session,
    events: usize,
    notches: i32,
    input: &mut Injector,
    grab: &mut Grabber,
) -> R<Vec<WheelTime>> {
    input.focus(session.hwnd)?;
    sleep(500);
    let (x, y) = session.list_center()?;
    let mut out = Vec::new();
    for i in 0..events {
        sleep(700);
        let before = grab
            .grab(session.hwnd, Instant::now())
            .ok_or("capture failed")?
            .hash;
        let t0 = Instant::now();
        // Down for the first events, up for the last one, so a short list never runs out.
        let n = if i + 1 == events { notches } else { -notches };
        input.wheel(session.hwnd, x, y, n)?;
        let mut last_hash = before;
        let mut pictures = 0usize;
        let mut first = None;
        let mut last_change = Instant::now();
        loop {
            if let Some(f) = grab.grab(session.hwnd, t0)
                && f.hash != last_hash
            {
                last_hash = f.hash;
                pictures += 1;
                last_change = Instant::now();
                first.get_or_insert_with(|| ms(t0));
            }
            if first.is_some() && last_change.elapsed() > Duration::from_millis(300) {
                break;
            }
            if ms(t0) > 4000.0 {
                break;
            }
        }
        let first = first.ok_or("the wheel never changed the picture")?;
        out.push(WheelTime {
            first,
            done: last_change.duration_since(t0).as_secs_f64() * 1000.0,
            pictures,
        });
        input.check()?;
    }
    Ok(out)
}

/// What the search scenario measured. Times are from the last typed character.
pub struct SearchTimes {
    /// First change of the picture below the chrome strip after the typing ended.
    pub reacts: f64,
    /// Start of the final unchanged picture: the results stand.
    pub done: f64,
    pub cpu_ms: f64,
    pub busy_ms: f64,
    pub peak_mb: f64,
}

/// Search the current folder tree for `term` like a user: Ctrl+E, type the term, Enter at once.
/// Stock Explorer may already search while typing, Reforge on Enter; timing from the last typed
/// character is what the user waits for in both cases.
pub fn search(
    session: &Session,
    term: &str,
    limits: Limits,
    input: &mut Injector,
    grab: &mut Grabber,
) -> R<SearchTimes> {
    input.focus(session.hwnd)?;
    sleep(500);
    let before = grab
        .grab(session.hwnd, Instant::now())
        .ok_or("capture failed")?
        .body_hash;
    input.chord(session.hwnd, &[VK_CONTROL], u16::from(b'E'))?;
    sleep(400);
    let cpu0 = session.usage().cpu_ms;
    let busy0 = win::system_busy_ms();
    input.text(session.hwnd, term)?;
    let t0 = Instant::now();
    input.chord(session.hwnd, &[], VK_RETURN)?;
    let mut watch = Watch::new(session, grab, t0);
    let done_at = watch.until_stable(before, 0.0, 0.0, limits.quiet_ms, limits.max_ms)?;
    let done = watch.frames[done_at].t_ms;
    let reacts = watch
        .frames
        .iter()
        .find(|f| f.body_hash != before)
        .map_or(done, |f| f.t_ms);
    let usage = session.usage();
    Ok(SearchTimes {
        reacts,
        done,
        cpu_ms: usage.cpu_ms - cpu0,
        busy_ms: win::system_busy_ms() - busy0,
        peak_mb: usage.peak_working_set_mb,
    })
}

/// What the thumbnail scenario measured. Times are from the Enter key that opens the folder.
pub struct ThumbTimes {
    pub switch_at: f64,
    pub first_thumb: f64,
    pub done: f64,
    pub cpu_ms: f64,
    pub busy_ms: f64,
    /// Busy time of the whole machine per second just before, with both programs idle.
    pub base_busy_ms_per_s: f64,
    pub peak_mb: f64,
    /// Thumbnails on screen at the end.
    pub count: u32,
    /// Time and program CPU time when `same` thumbnails were showing: the same work for both.
    pub same: Option<(f64, f64)>,
}

/// Go into a media folder, switch to large pictures and wait until all shown thumbnails stand.
#[allow(clippy::too_many_arguments)]
pub fn thumbs(
    session: &Session,
    folder: &str,
    view_key: u8,
    same: u32,
    limits: Limits,
    input: &mut Injector,
    grab: &mut Grabber,
) -> R<ThumbTimes> {
    input.focus(session.hwnd)?;
    let base0 = win::system_busy_ms();
    let base_t = Instant::now();
    sleep(1000);
    let base_busy_ms_per_s = (win::system_busy_ms() - base0) / base_t.elapsed().as_secs_f64();
    type_path(session, input, folder)?;
    let before = grab
        .grab(session.hwnd, Instant::now())
        .ok_or("capture failed")?
        .body_hash;
    let cpu0 = session.usage().cpu_ms;
    let busy0 = win::system_busy_ms();
    let t0 = Instant::now();
    input.chord(session.hwnd, &[], VK_RETURN)?;
    let mut watch = Watch::new(session, grab, t0);
    watch.until_title(logic::leaf(folder), limits.max_ms)?;
    let switch_at = ms(t0);
    input.chord(session.hwnd, &[VK_CONTROL, VK_SHIFT], u16::from(view_key))?;
    let done_at = watch.until_stable(before, switch_at, 4000.0, limits.quiet_ms, limits.max_ms)?;
    let done = watch.frames[done_at].t_ms;
    let count = watch.frames[done_at].marker;
    let first_thumb = watch
        .frames
        .iter()
        .find(|f| f.marker > 0)
        .ok_or("no thumbnail ever appeared")?
        .t_ms;
    let same = watch
        .frames
        .iter()
        .position(|f| f.marker >= same)
        .map(|i| (watch.frames[i].t_ms, watch.cpu[i] - cpu0));
    let cpu_ms = watch.cpu[done_at] - cpu0;
    let busy_ms = watch.busy[done_at] - busy0;
    input.check()?;
    Ok(ThumbTimes {
        switch_at,
        first_thumb,
        done,
        cpu_ms,
        busy_ms,
        base_busy_ms_per_s,
        peak_mb: session.usage().peak_working_set_mb,
        count,
        same,
    })
}

/// A fresh copy of the media folder: new files with new times, so no thumbnail cache entry fits.
/// Returns the files made, which are the only ones removed again.
pub fn copy_fresh(master: &str, dest: &str, run: usize, program: usize) -> R<Vec<PathBuf>> {
    std::fs::create_dir(dest)?;
    let now = std::time::SystemTime::now();
    let mut made = Vec::new();
    let mut names: Vec<_> = std::fs::read_dir(master)?
        .filter_map(|e| e.ok().map(|e| e.file_name()))
        .collect();
    names.sort();
    for (i, name) in names.iter().enumerate() {
        let to = Path::new(dest).join(name);
        std::fs::copy(Path::new(master).join(name), &to)?;
        let time = now + Duration::from_secs(logic::time_offset(run, program, i));
        std::fs::File::options()
            .write(true)
            .open(&to)?
            .set_modified(time)?;
        made.push(to);
    }
    Ok(made)
}

/// Remove a copy made by `copy_fresh`: exactly those files, then the folder if it is empty.
pub fn remove_copy(dest: &str, files: &[PathBuf]) {
    for f in files {
        let _ = std::fs::remove_file(f);
    }
    let _ = std::fs::remove_dir(dest);
}
