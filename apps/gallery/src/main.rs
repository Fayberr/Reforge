//! Reforge gallery: the smallest program built only from `reforge-kit`.
//!
//! It exists for two reasons. It proves that the shared building blocks (dark Fluent menu, text,
//! check boxes, row density) work in a program that has nothing to do with the Explorer, and it is
//! the template a new program starts from: a window, one painted bitmap, a menu, a self-test.
//!
//! `reforge-gallery --selftest` paints, renders the menu offscreen and checks pixels; exit code 0
//! means everything passed. Without arguments it opens a window; right-click for the menu.

#[cfg(not(windows))]
fn main() {
    eprintln!("reforge-gallery runs on Windows only");
}

#[cfg(windows)]
mod app;

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    app::run(&std::env::args().collect::<Vec<_>>())
}
