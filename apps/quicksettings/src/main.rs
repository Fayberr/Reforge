#![cfg_attr(all(windows, feature = "gui"), windows_subsystem = "windows")]
//! Reforge Quick Settings: dark German Windows 11 Quick Settings flyout.
//!
//! Supported CLI modes on Windows:
//! - (default): open the bottom-right flyout. A second start toggles (closes) an open copy.
//! - `--resident`: start hidden and pre-warmed; later starts show and hide it instantly.
//! - `--toggle` / `--quit`: message a running flyout, or fail if there is none.
//! - `--keep-open`: stay open when losing focus (manual inspection).
//! - `--dry-run`: never change a system setting.
//! - `--selftest`: hidden-desktop self-test suite (dry run, zero system mutations).
//! - `--bench`: cold start, memory and resident wake latency, 5 runs each.
//! - `--render-previews <dir>`: render the main pages, two subpages and the reference state.

use std::process::ExitCode;

#[allow(dead_code)]
mod state;
#[allow(dead_code)]
mod theme;

#[cfg(windows)]
mod audio_policy;
#[cfg(windows)]
mod diag;
#[cfg(windows)]
mod draw;
#[cfg(windows)]
mod icons;
#[cfg(any(windows, test))]
#[allow(dead_code)]
mod vectors;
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
        eprintln!("reforge-quicksettings: interactive UI runs on Windows only");
        ExitCode::from(2)
    }
}
