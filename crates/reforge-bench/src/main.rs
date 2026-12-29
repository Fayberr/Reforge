//! reforge-bench: measure a Reforge program and the stock Windows one the same way, from outside.
//!
//! Both are started as real processes, their window is captured with PrintWindow over and over,
//! and the times come from the captures: when the window showed up, when its picture stopped
//! changing ("ready"), how long until the picture reacts to a scroll or a resize, plus memory, CPU
//! time and handles. No program gets any help, and the user's screen is never captured.
//!
//! ```text
//! reforge-bench run   --folder <dir> [--reforge <exe>] [--runs 10] [--tests open,idle,scroll,resize]
//!                     [--out <dir>] [--size WxH] [--only reforge|stock] [--stock-args "/separate,\"{folder}\""]
//!                     [--resident] [--open-quiet-ms 500] [--open-max-ms 25000]
//!     nav:            --tests nav --nav-small <dir> --nav-big <dir>
//!     search:         --tests search --search-term <text> (searches the tree of --folder)
//!     wheel:          --tests wheel [--scroll-events 6] (real wheel over a long list in --folder)
//!     thumbnails:     --tests thumbs-cold|thumbs-warm --media <master dir> --folder <work dir>
//!                     [--view-key 2] [--thumb-count 40] [--rect x,y,w,h] [--quiet-ms 1000] [--max-ms 60000]
//!                     [--min-idle-s 60]
//! reforge-bench probe --kind stock|reforge --folder <dir> [--out <dir>] [--resident]
//! reforge-bench capture --kind stock|reforge --folder <dir> --out <png> [--rect x,y,w,h] [--view-key 2]
//!                       [--chords "ctrl+a,down"] [--quiet-ms 1500] [--resident]
//! reforge-bench diff <a.png> <b.png> [--out diff.png] [--rect x,y,w,h] [--threshold N]   (any host)
//! reforge-bench mkfiles <dir> <count>
//! reforge-bench mkmedia <dir> <images> <videos>
//! ```
//!
//! `nav`, the thumbnail tests and `--resident` type real keys or open windows on the real
//! desktop: run them with `a visible desktop session` while nobody uses the PC.

#![cfg_attr(not(windows), allow(dead_code))]

mod diff;
mod logic;
mod stats;

#[cfg(not(windows))]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("diff") {
        if let Err(e) = diff::run(&args[1..]) {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
        return;
    }
    eprintln!("reforge-bench runs on Windows only, except `diff`");
}

#[cfg(windows)]
mod input;

#[cfg(windows)]
mod media;

#[cfg(windows)]
mod scenarios;

#[cfg(windows)]
mod win;

#[cfg(windows)]
mod runner;

#[cfg(windows)]
fn main() {
    if let Err(e) = runner::main() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
