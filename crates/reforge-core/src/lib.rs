//! Shared types for the Reforge suite.
//!
//! This crate has no platform dependencies, so it builds and tests on any host.

use std::fmt;

/// A Windows component that Reforge replaces, or plans to replace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Component {
    /// Task Manager (`Taskmgr.exe`).
    TaskManager,
    /// File Explorer folder windows.
    FileExplorer,
    /// The taskbar and system tray.
    Taskbar,
    /// Menus and flyouts opened from the taskbar: Start, Search, Quick Settings,
    /// Notification Center, calendar.
    Flyouts,
    /// Image viewer (`Photos`).
    Photos,
    /// Video player (`Player`).
    Player,
    /// Reforge Center management app.
    Center,
}

/// How far a component is. Keep this honest: `Usable` means a person can run it
/// as their daily driver, not that a demo window opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Planned,
    InProgress,
    Usable,
}

impl Component {
    /// Every component, in the order they are planned to be built.
    pub const ALL: [Component; 7] = [
        Component::TaskManager,
        Component::FileExplorer,
        Component::Taskbar,
        Component::Flyouts,
        Component::Photos,
        Component::Player,
        Component::Center,
    ];

    /// Stable machine id, used on the command line and in config files.
    pub const fn id(self) -> &'static str {
        match self {
            Component::TaskManager => "taskmgr",
            Component::FileExplorer => "explorer",
            Component::Taskbar => "taskbar",
            Component::Flyouts => "flyouts",
            Component::Photos => "photos",
            Component::Player => "player",
            Component::Center => "center",
        }
    }

    /// Name shown to people.
    pub const fn display_name(self) -> &'static str {
        match self {
            Component::TaskManager => "Task Manager",
            Component::FileExplorer => "File Explorer",
            Component::Taskbar => "Taskbar",
            Component::Flyouts => "Taskbar menus and flyouts",
            Component::Photos => "Photos",
            Component::Player => "Video Player",
            Component::Center => "Reforge Center",
        }
    }

    pub const fn status(self) -> Status {
        match self {
            Component::FileExplorer => Status::Usable,
            Component::TaskManager | Component::Photos | Component::Player | Component::Center => {
                Status::InProgress
            }
            Component::Taskbar | Component::Flyouts => Status::Planned,
        }
    }

    /// Look a component up by its [`id`](Component::id).
    pub fn from_id(id: &str) -> Option<Component> {
        Component::ALL.into_iter().find(|c| c.id() == id)
    }
}

impl fmt::Display for Component {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Status::Planned => "planned",
            Status::InProgress => "in progress",
            Status::Usable => "usable",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique() {
        let ids: HashSet<_> = Component::ALL.iter().map(|c| c.id()).collect();
        assert_eq!(ids.len(), Component::ALL.len());
    }

    #[test]
    fn id_round_trips() {
        for c in Component::ALL {
            assert_eq!(Component::from_id(c.id()), Some(c));
        }
        assert_eq!(Component::from_id("nope"), None);
    }

    #[test]
    fn names_have_no_em_dash() {
        for c in Component::ALL {
            assert!(!c.display_name().contains('\u{2014}'));
        }
    }

    #[test]
    fn all_seven_components_have_honest_statuses() {
        assert_eq!(Component::ALL.len(), 7);
        assert_eq!(Component::FileExplorer.status(), Status::Usable);
        assert_eq!(Component::TaskManager.status(), Status::InProgress);
        assert_eq!(Component::Photos.status(), Status::InProgress);
        assert_eq!(Component::Player.status(), Status::InProgress);
        assert_eq!(Component::Center.status(), Status::InProgress);
        assert_eq!(Component::Taskbar.status(), Status::Planned);
        assert_eq!(Component::Flyouts.status(), Status::Planned);
        assert_eq!(Component::from_id("photos"), Some(Component::Photos));
        assert_eq!(Component::from_id("player"), Some(Component::Player));
        assert_eq!(Component::from_id("center"), Some(Component::Center));
    }
}
