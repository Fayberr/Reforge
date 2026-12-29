//! Shared settings storage, window placement clamping and non-blocking disk I/O.
//!
//! Every Reforge program keeps its JSON preferences under `%LOCALAPPDATA%\Reforge\<file>`, writes
//! them atomically (temp file in the same directory + `sync_all` + `rename`) and moves all disk
//! reads and writes onto background threads so the first frame is never blocked.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Saved top-level window geometry and maximized state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    #[serde(default)]
    pub maximized: bool,
}

/// Resolve a settings file path: explicit CLI override, then environment variable `env_var`,
/// then `%LOCALAPPDATA%\Reforge\<file_name>`.
pub fn resolve_path(
    cli_override: Option<&Path>,
    env_var: &str,
    file_name: &str,
) -> Option<PathBuf> {
    if let Some(p) = cli_override {
        return Some(p.to_path_buf());
    }
    if !env_var.is_empty()
        && let Some(env_path) = std::env::var_os(env_var)
        && !env_path.is_empty()
    {
        return Some(PathBuf::from(env_path));
    }
    std::env::var_os("LOCALAPPDATA").map(|base| {
        let mut p = PathBuf::from(base);
        p.push("Reforge");
        p.push(file_name);
        p
    })
}

/// Sidecar lock file path for `path` (e.g. `settings.json` -> `settings.json.lock`).
pub fn lock_path_for(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "settings.json".into());
    name.push(".lock");
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(name),
        _ => PathBuf::from(name),
    }
}

/// Run `f` while holding an exclusive OS file lock on the sidecar lock file for `path`.
pub fn with_lock<R>(path: &Path, f: impl FnOnce() -> std::io::Result<R>) -> std::io::Result<R> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path_for(path))?;
    lock.lock()?;
    f()
}

/// Write raw `data` atomically to `path` via a same-directory temp file, `sync_all` and `rename`.
pub fn save_atomic_bytes(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("settings.json");
    let tmp_name = format!("{file_name}.tmp.{}.{seq}", std::process::id());
    let tmp_path = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    };

    {
        let mut f = std::fs::File::create(&tmp_path)?;
        if let Err(e) = f.write_all(data).and_then(|()| f.sync_all()) {
            drop(f);
            let _ = std::fs::remove_file(&tmp_path);
            return Err(e);
        }
    }
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}

/// Serialize `value` as pretty JSON and write it atomically to `path`.
pub fn save_json_atomic<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let data = serde_json::to_vec_pretty(value)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    save_atomic_bytes(path, &data)
}

/// Read JSON from `path`, returning `T::default()` when missing, blank or unreadable.
pub fn load_json_or_default<T: DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(bytes) = std::fs::read(path) else {
        return T::default();
    };
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return T::default();
    }
    serde_json::from_slice::<T>(&bytes).unwrap_or_default()
}

/// Clamp a window rectangle `(x, y, w, h)` to a monitor work area `(left, top, right, bottom)`.
pub fn clamp_rect_to_work_area(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    work: (i32, i32, i32, i32),
) -> (i32, i32, i32, i32) {
    let work_w = (work.2 - work.0).max(1);
    let work_h = (work.3 - work.1).max(1);
    let min_w = 320.min(work_w);
    let min_h = 240.min(work_h);
    let cw = w.clamp(min_w, work_w);
    let ch = h.clamp(min_h, work_h);
    let cx = x.clamp(work.0, (work.2 - cw).max(work.0));
    let cy = y.clamp(work.1, (work.3 - ch).max(work.1));
    (cx, cy, cw, ch)
}

#[cfg(windows)]
pub fn clamp_to_monitors(x: i32, y: i32, w: i32, h: i32) -> (i32, i32, i32, i32) {
    use windows::Win32::{
        Foundation::RECT,
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect},
    };
    let rc = RECT {
        left: x,
        top: y,
        right: x.saturating_add(w.max(320)),
        bottom: y.saturating_add(h.max(240)),
    };
    // SAFETY: `rc` and `mi` are valid local structs; `cbSize` is initialized before calling `GetMonitorInfoW`.
    let work = unsafe {
        let hmon = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            Some((
                mi.rcWork.left,
                mi.rcWork.top,
                mi.rcWork.right,
                mi.rcWork.bottom,
            ))
        } else {
            None
        }
    };
    match work {
        Some(w_area) => clamp_rect_to_work_area(x, y, w, h, w_area),
        None => (x, y, w.max(320), h.max(240)),
    }
}

/// Non-blocking one-shot background loader (keeps disk I/O off the UI startup thread).
pub struct AsyncLoader<T> {
    rx: mpsc::Receiver<T>,
    taken: bool,
}

impl<T: Send + 'static> AsyncLoader<T> {
    pub fn start(
        thread_name: &str,
        load: impl FnOnce() -> T + Send + 'static,
        notify: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let _ = thread::Builder::new()
            .name(thread_name.into())
            .spawn(move || {
                let value = load();
                let _ = tx.send(value);
                if let Some(n) = notify {
                    n();
                }
            });
        Self { rx, taken: false }
    }

    pub fn try_take(&mut self) -> Option<T> {
        if self.taken {
            return None;
        }
        match self.rx.try_recv() {
            Ok(v) => {
                self.taken = true;
                Some(v)
            }
            Err(_) => None,
        }
    }
}

enum SaveCmd<T> {
    Save(T),
    Flush(mpsc::Sender<()>),
}

/// Coalescing background writer: rapid edits collapse into a single write, while `flush_save`
/// waits for the last queued value to reach disk cleanly before exit.
pub struct AsyncSaver<T> {
    tx: mpsc::Sender<SaveCmd<T>>,
}

impl<T: Send + 'static> AsyncSaver<T> {
    pub fn start(thread_name: &str, mut write: impl FnMut(T) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<SaveCmd<T>>();
        let _ = thread::Builder::new()
            .name(thread_name.into())
            .spawn(move || {
                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        SaveCmd::Save(mut latest) => {
                            let mut flush_waiters = Vec::new();
                            while let Ok(more) = rx.try_recv() {
                                match more {
                                    SaveCmd::Save(v) => latest = v,
                                    SaveCmd::Flush(ack) => flush_waiters.push(ack),
                                }
                            }
                            write(latest);
                            for ack in flush_waiters {
                                let _ = ack.send(());
                            }
                        }
                        SaveCmd::Flush(ack) => {
                            let _ = ack.send(());
                        }
                    }
                }
            });
        Self { tx }
    }

    /// Convenience constructor for plain locked atomic JSON persistence.
    pub fn start_json(thread_name: &str, path: PathBuf) -> Self
    where
        T: Serialize,
    {
        let label = thread_name.to_owned();
        Self::start(thread_name, move |value| {
            if let Err(e) = with_lock(&path, || save_json_atomic(&path, &value)) {
                eprintln!("{label}: {e}");
            }
        })
    }

    pub fn save_async(&self, value: T) {
        let _ = self.tx.send(SaveCmd::Save(value));
    }

    /// Enqueue `value` and block until it has been written to disk.
    pub fn flush_save(&self, value: T) {
        let _ = self.tx.send(SaveCmd::Save(value));
        let (ack_tx, ack_rx) = mpsc::channel();
        if self.tx.send(SaveCmd::Flush(ack_tx)).is_ok() {
            let _ = ack_rx.recv();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    struct Sample {
        window: Option<WindowRect>,
        compact: bool,
    }

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "reforge-kit-settings-{name}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn atomic_save_lock_and_corrupt_fallback() {
        let dir = temp_dir("atomic");
        let path = dir.join("app.json");
        assert_eq!(load_json_or_default::<Sample>(&path), Sample::default());

        let sample = Sample {
            window: Some(WindowRect {
                x: 40,
                y: 50,
                width: 800,
                height: 600,
                maximized: false,
            }),
            compact: true,
        };
        with_lock(&path, || save_json_atomic(&path, &sample)).unwrap();
        assert_eq!(load_json_or_default::<Sample>(&path), sample);
        assert!(lock_path_for(&path).exists());

        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(load_json_or_default::<Sample>(&path), Sample::default());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn async_loader_and_saver_flush() {
        let dir = temp_dir("async");
        let path = dir.join("gallery.json");
        let saver = AsyncSaver::<Sample>::start_json("test-save", path.clone());
        let expected = Sample {
            window: None,
            compact: true,
        };
        saver.save_async(Sample::default());
        saver.flush_save(expected.clone());

        let p = path.clone();
        let mut loader = AsyncLoader::start(
            "test-load",
            move || load_json_or_default::<Sample>(&p),
            None,
        );
        let mut loaded = None;
        for _ in 0..200 {
            if let Some(v) = loader.try_take() {
                loaded = Some(v);
                break;
            }
            thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(loaded, Some(expected));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn clamp_keeps_window_on_work_area() {
        let work = (0, 0, 1920, 1040);
        assert_eq!(
            clamp_rect_to_work_area(-200, -100, 5000, 3000, work),
            (0, 0, 1920, 1040)
        );
        assert_eq!(
            clamp_rect_to_work_area(1800, 900, 600, 400, work),
            (1320, 640, 600, 400)
        );
        assert_eq!(
            clamp_rect_to_work_area(10, 10, 50, 50, work),
            (10, 10, 320, 240)
        );
    }
}
