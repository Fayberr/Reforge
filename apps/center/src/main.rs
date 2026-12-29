#![cfg_attr(all(windows, feature = "gui"), windows_subsystem = "windows")]
//! Reforge Center: Windows 11 Settings style control center for the Reforge suite.
//!
//! Supported CLI modes on Windows:
//! - `[--data-dir <path>]`: open GUI window (single-instance handoff via `WM_COPYDATA`).
//! - `--render <out.png> [--page home|components|safety|storage|logs|about] [--data-dir <path>]`:
//!   render a 1280x800 PNG (reads `%LOCALAPPDATA%\Reforge` strictly read-only by default).
//! - `--selftest <scratch_dir>`: run the 15-check hidden-desktop verification suite strictly
//!   isolated inside `<scratch_dir>`.
//! - `--bench <scratch_dir>`: run 5 hidden-desktop launch and memory benchmarks.
//! - `--send <page>`: switch a running `ReforgeCenter` window to `<page>`.

use std::process::ExitCode;

#[allow(dead_code)]
mod data;
#[allow(dead_code)]
mod state;

#[cfg(windows)]
mod window;

fn main() -> ExitCode {
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().collect();
        match window::run(&args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::from(1)
            }
        }
    }

    #[cfg(not(windows))]
    {
        eprintln!("reforge-center: interactive UI runs on Windows only");
        ExitCode::from(2)
    }
}
