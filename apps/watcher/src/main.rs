//! `reforge-watcher`: the catch-all for the ways Windows opens File Explorer that no registry verb
//! reaches (Win+E, the taskbar's File Explorer button, `explorer.exe /select,...` from other
//! programs, jump lists).
//!
//! It sits in the background (a per-user autostart entry, see `reforge install explorer-watch`),
//! waits for a stock Explorer folder window to appear, and replaces it: the window is hidden at
//! once, the launcher starts Reforge Explorer at the same folder (with the same item selected),
//! and only when that worked the stock window is closed. If anything fails the stock window is
//! shown again, so the worst case is the Explorer you had before.
//!
//! It reads no files, injects nothing and changes no settings. Switches off with the same
//! kill-switch as the launcher: the file `%LOCALAPPDATA%\Reforge\disabled` or the environment
//! variable `REFORGE_DISABLE=1`. Stock windows that the launcher opened as its own fallback are left
//! alone for 15 seconds (`stock.stamp`), so a broken Reforge cannot make a loop.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("reforge-watcher runs on Windows only");
}

#[cfg_attr(not(windows), allow(dead_code))]
mod logic {
    use std::collections::HashSet;
    use std::ffi::OsStr;

    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub struct WatcherArgs {
        pub dump: bool,
        pub test_url: Option<String>,
    }

    /// Parse command-line arguments (excluding `argv[0]`).
    pub fn parse_args(args: impl IntoIterator<Item = String>) -> WatcherArgs {
        let mut parsed = WatcherArgs::default();
        let mut iter = args.into_iter();
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--dump" => parsed.dump = true,
                "--test-url" => {
                    if let Some(val) = iter.next() {
                        parsed.test_url = Some(val);
                    }
                }
                _ => {}
            }
        }
        parsed
    }

    /// Returns true when `REFORGE_DISABLE` is set to a non-empty value other than `"0"`.
    pub fn is_disabled_env(val: Option<&OsStr>) -> bool {
        val.is_some_and(|v| !v.is_empty() && v != "0")
    }

    /// Tracks handled window handles so re-showing a left-alone window never loops.
    #[derive(Default)]
    pub struct SeenSet {
        seen: HashSet<isize>,
    }

    impl SeenSet {
        pub fn mark_seen(&mut self, hwnd: isize) -> bool {
            self.seen.insert(hwnd)
        }
    }
}

#[cfg(windows)]
mod app {
    use std::{
        env,
        fs::{self, OpenOptions},
        io::Write,
        path::{Path, PathBuf},
        process::Command,
        thread,
        time::{Duration, Instant},
    };

    use reforge_launcher::watch;
    use windows::{
        Win32::{
            Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError},
            System::Threading::CreateMutexW,
        },
        core::w,
    };

    use crate::logic;

    fn data_dir() -> Option<PathBuf> {
        env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Reforge"))
    }

    fn log(line: &str) {
        let Some(dir) = data_dir() else { return };
        let _ = fs::create_dir_all(&dir);
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("watcher.log"))
        {
            let _ = writeln!(f, "{} {line}", watch::unix_millis_now() / 1000);
        }
    }

    fn disabled() -> bool {
        logic::is_disabled_env(env::var_os("REFORGE_DISABLE").as_deref())
            || data_dir().is_some_and(|d| d.join("disabled").exists())
    }

    fn fallback_recent() -> bool {
        data_dir()
            .and_then(|d| fs::read_to_string(d.join("stock.stamp")).ok())
            .is_some_and(|s| watch::fallback_is_recent(&s, watch::unix_millis_now()))
    }

    /// Wait for a new window to appear in the shell's window list and report what it shows.
    fn locate(hwnd: isize) -> Option<reforge_win::watch::Location> {
        let deadline = Instant::now() + Duration::from_millis(2500);
        while Instant::now() < deadline {
            if !reforge_win::watch::exists(hwnd) {
                return None;
            }
            if let Some(found) = reforge_win::watch::locate(hwnd) {
                // A window that has not navigated yet reports an empty address.
                if !found.url.is_empty() {
                    return Some(found);
                }
            }
            thread::sleep(Duration::from_millis(25));
        }
        None
    }

    fn replace(launcher: &Path, test_url: Option<&str>, hwnd: isize) {
        if disabled() || fallback_recent() {
            return;
        }
        reforge_win::watch::hide(hwnd);
        let started = Instant::now();
        let outcome = (|| {
            // `--test-url` (tests only) stands in for the shell's window list, which does not list
            // windows on the hidden test desktop.
            let found = match test_url {
                Some(url) => reforge_win::watch::Location {
                    url: url.to_string(),
                    focused: None,
                },
                None => locate(hwnd).ok_or("no location")?,
            };
            let folder = watch::location_from_url(&found.url)
                .filter(|p| p.starts_with("shell:") || Path::new(p).exists())
                .ok_or_else(|| format!("not a folder we handle: {}", found.url))?;
            let item = found.focused.filter(|p| Path::new(p).exists());
            let args = watch::launcher_args(&folder, item.as_deref());
            let status = Command::new(launcher)
                .args(&args)
                .status()
                .map_err(|e| format!("launcher: {e}"))?;
            if !status.success() {
                return Err(format!("launcher exit {status}"));
            }
            Ok(folder)
        })();
        match outcome {
            Ok(folder) => {
                reforge_win::watch::close(hwnd);
                log(&format!(
                    "replaced {folder} in {} ms",
                    started.elapsed().as_millis()
                ));
            }
            Err(why) => {
                reforge_win::watch::show(hwnd);
                log(&format!("left alone: {why}"));
            }
        }
    }

    // Handled windows are not looked at again: showing a window that was left alone raises a new
    // "window shown" event for it.
    thread_local! {
        static SEEN: std::cell::RefCell<logic::SeenSet> = std::cell::RefCell::default();
    }

    pub fn main() -> std::process::ExitCode {
        let parsed = logic::parse_args(env::args().skip(1));
        if parsed.dump {
            reforge_win::watch::init_com();
            for (hwnd, url) in reforge_win::watch::list() {
                println!("{hwnd} {url}");
            }
            return std::process::ExitCode::SUCCESS;
        }
        // One watcher per user session.
        // SAFETY: a named mutex held until the process ends.
        let mutex = unsafe { CreateMutexW(None, true, w!("Local\\ReforgeWatcher")) };
        // SAFETY: plain query right after the call above.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            if let Ok(h) = mutex {
                // SAFETY: the handle was just created by this process.
                let _ = unsafe { CloseHandle(h) };
            }
            return std::process::ExitCode::SUCCESS;
        }
        let launcher = env::var_os("REFORGE_LAUNCHER")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.join("reforge-launcher.exe")))
                    .unwrap_or_else(|| PathBuf::from("reforge-launcher.exe"))
            });
        log(&format!("watching, launcher {}", launcher.display()));
        let test_url = parsed.test_url;
        let handler = move |hwnd: isize| {
            if SEEN.with(|s| s.borrow_mut().mark_seen(hwnd)) {
                replace(&launcher, test_url.as_deref(), hwnd);
            }
        };
        match reforge_win::watch::run(handler) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(e) => {
                log(&format!("cannot watch: {e}"));
                std::process::ExitCode::from(1)
            }
        }
    }
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    app::main()
}

#[cfg(test)]
mod tests {
    use super::logic::*;
    use std::ffi::OsStr;

    #[test]
    fn parse_args_handles_dump_test_url_and_missing_value() {
        assert_eq!(
            parse_args(Vec::<String>::new()),
            WatcherArgs {
                dump: false,
                test_url: None,
            }
        );
        assert_eq!(
            parse_args(["--dump".to_string()]),
            WatcherArgs {
                dump: true,
                test_url: None,
            }
        );
        assert_eq!(
            parse_args(["--test-url".to_string(), "file:///C:/Temp".to_string()]),
            WatcherArgs {
                dump: false,
                test_url: Some("file:///C:/Temp".to_string()),
            }
        );
        assert_eq!(
            parse_args(["--unknown".to_string(), "--test-url".to_string()]),
            WatcherArgs {
                dump: false,
                test_url: None,
            }
        );
    }

    #[test]
    fn disabled_env_checks_zero_and_empty() {
        assert!(!is_disabled_env(None));
        assert!(!is_disabled_env(Some(OsStr::new(""))));
        assert!(!is_disabled_env(Some(OsStr::new("0"))));
        assert!(is_disabled_env(Some(OsStr::new("1"))));
        assert!(is_disabled_env(Some(OsStr::new("true"))));
    }

    #[test]
    fn seen_set_deduplicates_hwnds() {
        let mut seen = SeenSet::default();
        assert!(seen.mark_seen(100));
        assert!(!seen.mark_seen(100));
        assert!(seen.mark_seen(200));
        assert!(!seen.mark_seen(200));
    }

    #[test]
    fn no_em_dash_in_watcher_source() {
        assert!(!include_str!("main.rs").contains('\u{2014}'));
    }
}
