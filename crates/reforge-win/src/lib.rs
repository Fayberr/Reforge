//! Thin safe wrappers over the Win32 and NT APIs the Reforge components need.
//!
//! Rules for this crate:
//! - Every `unsafe` block carries a `// SAFETY:` comment.
//! - Callers get safe, typed functions; raw handles and pointers stay in here.
//! - On a non-Windows host the crate is empty, so the workspace can still be
//!   checked and unit tested on Linux.

#[cfg(windows)]
pub mod process {
    use windows::Win32::System::Threading::GetCurrentProcessId;

    /// CPU time (user plus kernel) this process has used so far, or zero if Windows refuses.
    pub fn cpu_time() -> std::time::Duration {
        use windows::Win32::{Foundation::FILETIME, System::Threading::GetCurrentProcess};
        let (mut creation, mut exit, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: the pseudo handle is always valid for the calling process and the four out
        // parameters are initialized locals.
        let ok = unsafe {
            windows::Win32::System::Threading::GetProcessTimes(
                GetCurrentProcess(),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        }
        .is_ok();
        if !ok {
            return std::time::Duration::ZERO;
        }
        let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        // FILETIME counts 100 ns ticks.
        std::time::Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
    }

    /// Id of the calling process.
    pub fn current_id() -> u32 {
        // SAFETY: GetCurrentProcessId takes no arguments, cannot fail and has no
        // preconditions.
        unsafe { GetCurrentProcessId() }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn current_id_is_nonzero() {
            assert_ne!(super::current_id(), 0);
        }
    }
}

#[cfg(windows)]
pub mod app_icon;
#[cfg(windows)]
pub mod dark_mode;
#[cfg(windows)]
pub mod explorer_prefs;
#[cfg(windows)]
pub mod frame;
#[cfg(windows)]
pub mod groups;
#[cfg(windows)]
pub mod infotip;
#[cfg(windows)]
pub mod popup;
#[cfg(windows)]
pub mod watch;

#[cfg(windows)]
pub mod drag;
#[cfg(windows)]
pub mod icon_probe;

pub mod alpha;
pub mod fast_decode;
#[cfg(windows)]
pub mod folder_types;
#[cfg(windows)]
pub mod folder_view;
pub mod hosted_kind;
#[cfg(windows)]
pub mod hosted_view;
pub mod image_io;
pub mod image_size;
pub mod item_id;
#[cfg(windows)]
pub mod item_props;
pub mod media_meta;
pub mod media_player;
#[cfg(windows)]
pub mod namespace;
pub mod namespace_path;
#[cfg(windows)]
pub mod namespace_test;
#[cfg(windows)]
pub mod new_menu;
pub mod open_with;
#[cfg(windows)]
pub mod places;
pub mod quick_settings;

#[cfg(windows)]
pub mod search;
