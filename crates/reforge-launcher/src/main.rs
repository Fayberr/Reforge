//! `reforge-launcher <component> [arguments...]`
//!
//! Example: `reforge-launcher explorer "X:\.Development"`. See the library for the behaviour.
//!
//! Switches, all optional:
//! - kill-switch: environment variable `REFORGE_DISABLE=1`, or the file
//!   `%LOCALAPPDATA%\Reforge\disabled` (create it to send everything to stock Windows at once).
//! - `REFORGE_PRIMARY`, `REFORGE_STOCK`, `REFORGE_GRACE_MS`: override the programs and the grace
//!   period (used by tests so they never start the real Explorer; REFORGE_STOCK also turns off the
//!   shell-verb fallback).
//!
//! One line per run is appended to `%LOCALAPPDATA%\Reforge\launcher.log`.

// A launcher started by Windows must not flash a console window.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::{
    env,
    ffi::OsString,
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    process::ExitCode,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use reforge_launcher::{Outcome, build_plan, run};

fn data_dir() -> Option<PathBuf> {
    env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Reforge"))
}

fn log(line: &str) {
    let Some(dir) = data_dir() else { return };
    let _ = fs::create_dir_all(&dir);
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("launcher.log"))
    {
        let _ = writeln!(f, "{secs} {line}");
    }
}

fn main() -> ExitCode {
    let mut args: Vec<OsString> = env::args_os().skip(1).collect();
    if args.is_empty() {
        log("usage: reforge-launcher <component> [arguments...]");
        return ExitCode::from(2);
    }
    let component = args.remove(0).to_string_lossy().to_lowercase();
    let exe_dir = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_default();
    let system_root = env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let program_files_x86 = env::var_os("ProgramFiles(x86)").map(PathBuf::from);
    let primary_override = env::var_os("REFORGE_PRIMARY");
    let stock_override = env::var_os("REFORGE_STOCK");
    let grace = Duration::from_millis(
        env::var("REFORGE_GRACE_MS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(2500),
    );
    let Some(plan) = build_plan(
        &component,
        args,
        &exe_dir,
        &system_root,
        program_files_x86.as_deref(),
        primary_override.as_deref(),
        stock_override.as_deref(),
        grace,
        data_dir().map(|d| d.join("stock.stamp")),
    ) else {
        log(&format!("unknown component {component}"));
        return ExitCode::from(2);
    };
    let disabled = env::var_os("REFORGE_DISABLE").is_some_and(|v| v != "0")
        || data_dir().is_some_and(|d| d.join("disabled").exists());
    let outcome = run(&plan, disabled);
    log(&format!("{component}: {outcome:?}"));
    match outcome {
        Outcome::NothingStarted(_) => ExitCode::from(1),
        _ => ExitCode::SUCCESS,
    }
}
