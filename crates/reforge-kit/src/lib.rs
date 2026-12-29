//! Building blocks every Reforge program shares.
//!
//! Everything here used to live inside the Explorer. It is what a second program (an image viewer,
//! the Task Manager, a Quick Settings flyout) needs on day one and would otherwise copy: the dark
//! Fluent menu with its measured geometry, scrollbars, text and checkbox drawing, the icon sets and
//! the row density switch. The Explorer re-exports these modules under their old names.

#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
pub mod app;
pub mod checkbox;
pub mod color;
pub mod density;
pub mod diagnostic;
#[cfg(windows)]
pub mod draw;
pub mod flyout_menu;
pub mod focus_ring;
#[cfg(windows)]
pub mod glyphs;
pub mod hover;
pub mod menu_icons;
pub mod popup_frame;
pub mod scrollbar;
pub mod settings;
pub mod single;
pub mod tooltip;
pub mod uia;
#[cfg(windows)]
pub mod uitext;
