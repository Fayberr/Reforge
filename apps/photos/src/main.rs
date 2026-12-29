#![cfg_attr(all(windows, feature = "gui"), windows_subsystem = "windows")]
//! Reforge Photos: fast dark Win11 image viewer built on `reforge-kit` and `reforge-win::image_io`.
//!
//! Supported CLI modes on Windows:
//! - `<image_or_folder>`: open viewer window (hands off to running instance via `WM_COPYDATA`).
//! - `--render <image_path> --out <out.png> [--width W] [--height H] [--info] [--filmstrip]
//!   [--edit] [--crop [frei|16:9|4:3|1:1]]`: render one frame to a PNG.
//! - `--probe-sheet <spec> <out.png>`: draw glyph and text probes for pixel matching.
//! - `--selftest <scratch_dir>`: run the hidden-desktop verification suite (dry run: no
//!   clipboard, printing, wallpaper, shell dialogs or deletion).
//! - `--bench <scratch_dir>`: run 5-launch decode/paint/switch/memory benchmarks.
//! - `--send <path>`: forward an image path to an already-running `ReforgePhotos` window.

use std::process::ExitCode;

#[allow(dead_code)]
mod crop;
#[allow(dead_code)]
mod icons;
#[allow(dead_code)]
mod state;
#[allow(dead_code)]
mod theme;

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
        eprintln!("reforge-photos: interactive UI runs on Windows only");
        ExitCode::from(2)
    }
}
