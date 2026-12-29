#![cfg_attr(all(windows, feature = "gui"), windows_subsystem = "windows")]
//! Reforge Video Player: dark Windows 11 Media Player built on `reforge-kit` and
//! `reforge-win::media_player` (Media Foundation + WASAPI).
//!
//! Supported CLI modes on Windows:
//! - `<video_or_folder>`: open player window (`AudioMode::Live`, single-instance handoff).
//! - `--render <video_path> --out <out.png> [--width W] [--height H] [--seek-ms N] [--info] [--subtitles] [--playing]`:
//!   render a frame with translucent stock-matched overlays (`AudioMode::Silent`, zero sound).
//! - `--selftest <sample_mp4_path>`: run the hidden-desktop verification suite
//!   (`AudioMode::Silent`, zero speaker output).
//! - `--bench <sample_mp4_path>`: run 5-launch open/decode/FPS/seek/memory benchmarks
//!   (`AudioMode::Silent`, zero speaker output).
//! - `--send <path>`: forward a video path to an already-running `ReforgePlayer` window.

use std::process::ExitCode;

#[cfg(any(windows, test))]
mod drawer;
#[allow(dead_code)]
mod state;
#[allow(dead_code)]
mod subtitles;
#[allow(dead_code)]
mod theme;
#[cfg(any(windows, test))]
mod upscale;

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
        eprintln!("reforge-player: interactive UI runs on Windows only");
        ExitCode::from(2)
    }
}
