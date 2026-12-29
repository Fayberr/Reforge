//! Where the window is, and how to get back: locations, history and path handling.
//!
//! Pure logic with no Windows calls so it is unit tested on any host.

/// A place the list can show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Location {
    /// The "This PC" list of drives.
    ThisPc,
    /// A folder. The path always ends with a backslash.
    Folder(String),
    /// Shell parsing name or encoded absolute item ID list. Never append a backslash.
    Shell(String),
    /// Recursive search results rooted at `root` (empty for This PC, else trailing backslash).
    Search { root: String, query: String },
}

impl Location {
    pub fn folder(path: &str) -> Location {
        Location::Folder(with_trailing_slash(path))
    }

    pub fn search(root: &str, query: &str) -> Location {
        let root = if root.is_empty() {
            String::new()
        } else {
            with_trailing_slash(root)
        };
        Location::Search {
            root,
            query: query.to_string(),
        }
    }

    /// The folder or location this search is rooted in, or `self` otherwise.
    pub fn search_root_location(&self) -> Location {
        match self {
            Location::Search { root, .. } => {
                if root.is_empty() {
                    Location::ThisPc
                } else {
                    Location::Folder(root.clone())
                }
            }
            other => other.clone(),
        }
    }

    /// The parent location. A drive root goes up to This PC, This PC to the Desktop namespace.
    /// Search results go up to their root folder (or This PC).
    pub fn parent(&self) -> Option<Location> {
        match self {
            Location::ThisPc => Some(Location::Shell(DESKTOP_ROOT.into())),
            Location::Shell(_) => None, // Resolved from the PIDL on the shell worker.
            Location::Search { root, .. } => {
                if root.is_empty() {
                    Some(Location::ThisPc)
                } else {
                    Some(Location::Folder(root.clone()))
                }
            }
            Location::Folder(p) => {
                let trimmed = p.trim_end_matches('\\');
                match trimmed.rsplit_once('\\') {
                    // "X:" has no backslash left to split at: that was the root
                    None => Some(Location::ThisPc),
                    // "\\server\share" splits to an empty or one-segment UNC prefix: stay put
                    Some((rest, _)) if rest.is_empty() || rest == "\\" => Some(Location::ThisPc),
                    Some((rest, _)) if rest.ends_with(':') => {
                        Some(Location::Folder(format!("{rest}\\")))
                    }
                    Some((rest, _)) => Some(Location::Folder(format!("{rest}\\"))),
                }
            }
        }
    }
}

pub fn with_trailing_slash(path: &str) -> String {
    format!("{}\\", path.trim_end_matches('\\'))
}

/// Back and forward history, like a browser's.
#[derive(Clone, Debug)]
pub struct History {
    back: Vec<Location>,
    forward: Vec<Location>,
    current: Location,
}

impl History {
    pub fn new(start: Location) -> History {
        History {
            back: Vec::new(),
            forward: Vec::new(),
            current: start,
        }
    }

    pub fn current(&self) -> &Location {
        &self.current
    }

    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// Go somewhere new. Going to where we already are changes nothing.
    /// Refining an active search in the same root updates the current search entry in place
    /// so Back / Backspace returns directly to the folder before the search.
    pub fn go(&mut self, to: Location) {
        if to == self.current {
            return;
        }
        if let (Location::Search { root: cur_root, .. }, Location::Search { root: new_root, .. }) =
            (&self.current, &to)
            && cur_root.eq_ignore_ascii_case(new_root)
        {
            self.current = to;
            self.forward.clear();
            return;
        }
        let from = std::mem::replace(&mut self.current, to);
        self.back.push(from);
        self.forward.clear();
    }

    /// Leave search (on Esc): if the top of `back` is the search root, pop it; otherwise jump
    /// to the root without leaving the cancelled search in `back`.
    pub fn leave_search(&mut self) -> Option<Location> {
        let root_loc = match &self.current {
            Location::Search { .. } => self.current.search_root_location(),
            _ => return None,
        };
        if self.back.last() == Some(&root_loc) {
            self.back.pop();
        }
        self.current = root_loc.clone();
        Some(root_loc)
    }

    pub fn back(&mut self) -> Option<&Location> {
        let prev = self.back.pop()?;
        let from = std::mem::replace(&mut self.current, prev);
        self.forward.push(from);
        Some(&self.current)
    }

    pub fn forward(&mut self) -> Option<&Location> {
        let next = self.forward.pop()?;
        let from = std::mem::replace(&mut self.current, next);
        self.back.push(from);
        Some(&self.current)
    }
}

/// The drive a folder sits on. Stock marks that in the navigation pane of a window opened at a
/// path, and after a typed address (measured 2026-12-24).
pub fn drive_mark(loc: &Location) -> Option<Location> {
    let Location::Folder(path) = loc else {
        return None;
    };
    let mut chars = path.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic() => Some(Location::folder(
            &format!("{}:\\", letter.to_ascii_uppercase()),
        )),
        _ => None,
    }
}

/// Turn what someone typed into the address bar into a location. `expand` replaces `%NAME%`
/// environment variables. Returns None for empty or unusable input.
pub fn parse_typed(input: &str, expand: &dyn Fn(&str) -> String) -> Option<Location> {
    let mut s = input.trim().trim_matches('"').trim().to_string();
    if s.is_empty() {
        return None;
    }
    if s.contains('%') {
        s = expand(&s);
    }
    let trimmed = s.trim_end_matches('\\');
    let lower_trimmed = trimmed.to_ascii_lowercase();
    if lower_trimmed == "shell:mycomputerfolder"
        || lower_trimmed == "shell:::{20d04fe0-3aea-1069-a2d8-08002b30309d}"
        || lower_trimmed == "::{20d04fe0-3aea-1069-a2d8-08002b30309d}"
    {
        return Some(Location::ThisPc);
    }
    if reforge_shell::namespace_path::is_shell_location(&s) {
        return Some(Location::Shell(trimmed.to_string()));
    }
    s = s.replace('/', "\\");
    let trimmed = s.trim_end_matches('\\');
    let lower_trimmed = trimmed.to_ascii_lowercase();
    if lower_trimmed == "shell:mycomputerfolder"
        || lower_trimmed == "shell:::{20d04fe0-3aea-1069-a2d8-08002b30309d}"
        || lower_trimmed == "::{20d04fe0-3aea-1069-a2d8-08002b30309d}"
    {
        return Some(Location::ThisPc);
    }
    if reforge_shell::namespace_path::is_shell_location(&s) {
        return Some(Location::Shell(trimmed.to_string()));
    }
    let lower = s.to_lowercase();
    if lower == "this pc" || lower == "dieser pc" || lower == "computer" {
        return Some(Location::ThisPc);
    }
    let b = s.as_bytes();
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    let unc = s.starts_with("\\\\") && s.len() > 2;
    if !(drive || unc) {
        return None;
    }
    if drive && s.len() == 2 {
        s.push('\\');
    }
    // collapse accidental double separators after the drive or UNC prefix
    let (prefix, rest) = if unc { ("\\\\", &s[2..]) } else { ("", &s[..]) };
    let rest: Vec<&str> = rest.split('\\').filter(|p| !p.is_empty()).collect();
    Some(Location::folder(&format!("{prefix}{}", rest.join("\\"))))
}

/// Format a folder path as stock Explorer displays it in the "not found" dialog: trims
/// surrounding whitespace/quotes and strips a trailing backslash except on a drive root (`C:\`).
fn display_error_path(path: &str) -> &str {
    let trimmed = path.trim().trim_matches('"').trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        return trimmed;
    }
    trimmed.trim_end_matches('\\')
}

/// Title and body for stock Explorer's native MessageBox when a typed address-bar path does not
/// exist (`ERROR_FILE_NOT_FOUND` = 2, `ERROR_PATH_NOT_FOUND` = 3). Returns `None` for other OS
/// errors (such as access denied) so callers show the real system error message.
pub fn address_not_found_dialog(path: &str, os_error: u32) -> Option<(&'static str, String)> {
    match os_error {
        2 | 3 => {
            let shown = display_error_path(path);
            Some((
                "Explorer",
                format!(
                    "Die Datei \"{shown}\" wurde nicht gefunden. Überprüfen Sie die Schreibweise, und wiederholen Sie den Vorgang."
                ),
            ))
        }
        _ => None,
    }
}

/// The cumulative folder paths that make up a path, for a breadcrumb: `X:\a\b\` gives
/// `X:\`, `X:\a\`, `X:\a\b\`.
pub fn breadcrumb_paths(path: &str) -> Vec<String> {
    let trimmed = path.trim_end_matches('\\');
    let (root, rest) = if let Some(unc) = trimmed.strip_prefix("\\\\") {
        let mut it = unc.splitn(3, '\\');
        let (server, share, tail) = (
            it.next().unwrap_or(""),
            it.next().unwrap_or(""),
            it.next().unwrap_or(""),
        );
        (format!("\\\\{server}\\{share}\\"), tail.to_string())
    } else if let Some((drive, tail)) = trimmed.split_once('\\') {
        (format!("{drive}\\"), tail.to_string())
    } else {
        (format!("{trimmed}\\"), String::new())
    };
    let mut out = vec![root.clone()];
    let mut acc = root;
    for part in rest.split('\\').filter(|p| !p.is_empty()) {
        acc = format!("{acc}{part}\\");
        out.push(acc.clone());
    }
    out
}

/// The encoded ID of the root of the shell namespace, the Desktop.
pub const DESKTOP_ROOT: &str = "pidl:0000";

pub fn is_desktop_root(id: &str) -> bool {
    id.eq_ignore_ascii_case(DESKTOP_ROOT)
}

/// Remove the synthetic Desktop namespace root (`pidl:0000`) when a more specific crumb follows
/// it, matching stock Explorer (`[Desktop, Dieser PC]` -> `[Dieser PC]`, `[Desktop, Start]` ->
/// `[Start]`). If Desktop is the only crumb, keep it.
pub fn strip_desktop_root(mut crumbs: Vec<(String, Location)>) -> Vec<(String, Location)> {
    if crumbs.len() > 1
        && matches!(
            &crumbs[0].1,
            Location::Shell(id) if is_desktop_root(id)
        )
    {
        crumbs.remove(0);
    }
    crumbs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_expand(s: &str) -> String {
        s.to_string()
    }

    #[test]
    fn history_back_and_forward() {
        let a = Location::folder("C:\\a");
        let b = Location::folder("C:\\b");
        let c = Location::folder("C:\\c");
        let mut h = History::new(a.clone());
        assert!(!h.can_back() && !h.can_forward());
        h.go(b.clone());
        h.go(c.clone());
        assert_eq!(h.current(), &c);
        assert_eq!(h.back(), Some(&b));
        assert_eq!(h.back(), Some(&a));
        assert_eq!(h.back(), None);
        assert!(h.can_forward());
        assert_eq!(h.forward(), Some(&b));
        // going somewhere new drops the forward list
        h.go(Location::folder("C:\\d"));
        assert!(!h.can_forward());
        assert_eq!(h.back(), Some(&b));
    }

    #[test]
    fn going_to_the_same_place_is_ignored() {
        let a = Location::folder("C:\\a");
        let mut h = History::new(a.clone());
        h.go(a);
        assert!(!h.can_back());
    }

    #[test]
    fn parents() {
        assert_eq!(
            Location::folder("X:\\a\\b").parent(),
            Some(Location::folder("X:\\a"))
        );
        assert_eq!(
            Location::folder("X:\\a").parent(),
            Some(Location::folder("X:\\"))
        );
        assert_eq!(Location::folder("X:\\").parent(), Some(Location::ThisPc));
        assert_eq!(
            Location::ThisPc.parent(),
            Some(Location::Shell(DESKTOP_ROOT.into()))
        );
        assert_eq!(
            Location::folder("\\\\srv\\share\\x").parent(),
            Some(Location::folder("\\\\srv\\share"))
        );
    }

    #[test]
    fn typed_paths() {
        assert_eq!(
            parse_typed("  \"C:\\Users\\me\"  ", &no_expand),
            Some(Location::folder("C:\\Users\\me"))
        );
        assert_eq!(
            parse_typed("c:/a//b/", &no_expand),
            Some(Location::folder("c:\\a\\b"))
        );
        assert_eq!(
            parse_typed("D:", &no_expand),
            Some(Location::folder("D:\\"))
        );
        assert_eq!(
            parse_typed("\\\\srv\\share\\x", &no_expand),
            Some(Location::Shell("\\\\srv\\share\\x".into()))
        );
        assert_eq!(parse_typed("This PC", &no_expand), Some(Location::ThisPc));
        assert_eq!(parse_typed("Dieser PC", &no_expand), Some(Location::ThisPc));
        assert_eq!(
            parse_typed("shell:::{20d04fe0-3aea-1069-a2d8-08002b30309d}", &no_expand),
            Some(Location::ThisPc)
        );
        assert_eq!(
            parse_typed("shell:MyComputerFolder", &no_expand),
            Some(Location::ThisPc)
        );
        assert_eq!(parse_typed("", &no_expand), None);
        assert_eq!(parse_typed("not a path", &no_expand), None);
        let expand = |s: &str| s.replace("%TMP%", "C:\\Temp");
        assert_eq!(
            parse_typed("%TMP%\\x", &expand),
            Some(Location::folder("C:\\Temp\\x"))
        );
    }

    #[test]
    fn breadcrumbs() {
        assert_eq!(
            breadcrumb_paths("X:\\.Development\\Projects\\"),
            vec!["X:\\", "X:\\.Development\\", "X:\\.Development\\Projects\\"]
        );
        assert_eq!(breadcrumb_paths("X:\\"), vec!["X:\\"]);
        assert_eq!(
            breadcrumb_paths("\\\\srv\\share\\a"),
            vec!["\\\\srv\\share\\", "\\\\srv\\share\\a\\"]
        );
    }

    #[test]
    fn shell_parse_round_trips_and_history() {
        for s in [
            "shell:RecycleBinFolder",
            "shell:Downloads",
            "::{123}",
            "shell:::{123}",
            "shell:Gallery",
            "\\\\server",
            "\\\\wsl.localhost",
            "C:\\a.zip",
            "C:\\a.zip\\nested",
            "pidl:0000",
        ] {
            assert_eq!(
                parse_typed(s, &no_expand),
                Some(Location::Shell(s.to_string()))
            );
        }
        let start = Location::folder("C:\\scratch");
        let shell = Location::Shell("shell:RecycleBinFolder".into());
        let mut h = History::new(start.clone());
        h.go(shell.clone());
        h.go(Location::Shell("C:\\scratch\\a.zip".into()));
        assert_eq!(h.back(), Some(&shell));
        assert_eq!(h.back(), Some(&start));
        assert_eq!(h.forward(), Some(&shell));
    }

    #[test]
    fn search_location_history_and_parent() {
        let folder = Location::folder("X:\\.Development");
        let s1 = Location::search("X:\\.Development", "foo");
        let s2 = Location::search("X:\\.Development\\", "foobar");
        assert_eq!(s1.parent(), Some(folder.clone()));
        assert_eq!(Location::search("", "foo").parent(), Some(Location::ThisPc));

        let mut h = History::new(folder.clone());
        h.go(s1.clone());
        assert!(h.can_back());
        // Refining a search in the same root updates in place.
        h.go(s2.clone());
        assert_eq!(h.current(), &s2);
        assert_eq!(h.back(), Some(&folder));
        assert!(!h.can_back());
        assert_eq!(h.forward(), Some(&s2));

        // Opening a result folder from search keeps search in back history.
        let sub = Location::folder("X:\\.Development\\sub");
        h.go(sub.clone());
        assert_eq!(h.back(), Some(&s2));
        assert_eq!(h.back(), Some(&folder));

        // Leaving search via Esc pops back to the search root cleanly.
        h.go(s1);
        assert_eq!(h.leave_search(), Some(folder.clone()));
        assert_eq!(h.current(), &folder);
        assert!(!h.can_back());
    }

    #[test]
    fn strip_desktop_root_only_removes_leading_empty_pidl() {
        let pc = vec![
            ("Desktop".into(), Location::Shell("pidl:0000".into())),
            ("Dieser PC".into(), Location::Shell("pidl:1400".into())),
        ];
        assert_eq!(
            strip_desktop_root(pc),
            vec![("Dieser PC".into(), Location::Shell("pidl:1400".into()))]
        );

        let home = vec![
            ("Desktop".into(), Location::Shell("PIDL:0000".into())),
            ("Start".into(), Location::Shell("pidl:2200".into())),
        ];
        assert_eq!(
            strip_desktop_root(home),
            vec![("Start".into(), Location::Shell("pidl:2200".into()))]
        );

        // Standalone Desktop root is preserved.
        let desktop_only = vec![("Desktop".into(), Location::Shell("pidl:0000".into()))];
        assert_eq!(strip_desktop_root(desktop_only.clone()), desktop_only);

        // Non-root Desktop folder is preserved.
        let folder_desktop = vec![
            ("Desktop".into(), Location::folder("C:\\Users\\me\\Desktop")),
            (
                "Notes".into(),
                Location::folder("C:\\Users\\me\\Desktop\\Notes"),
            ),
        ];
        assert_eq!(strip_desktop_root(folder_desktop.clone()), folder_desktop);
    }

    #[test]
    fn no_em_dash_in_sources() {
        assert!(!include_str!("nav.rs").contains('\u{2014}'));
    }

    #[test]
    fn a_path_marks_its_drive_in_the_navigation_pane() {
        let mark = |path: &str| drive_mark(&Location::folder(path));
        assert_eq!(mark("c:\\Users\\me"), Some(Location::folder("C:\\")));
        assert_eq!(mark("X:\\"), Some(Location::folder("X:\\")));
        assert_eq!(mark("\\\\srv\\share"), None);
        assert_eq!(drive_mark(&Location::ThisPc), None);
    }

    #[test]
    fn address_not_found_dialog_matches_stock_text_and_keeps_other_errors() {
        let expected = (
            "Explorer",
            "Die Datei \"C:\\qqqq_nonexistent_reforge\" wurde nicht gefunden. Überprüfen Sie die Schreibweise, und wiederholen Sie den Vorgang.".to_string(),
        );
        assert_eq!(
            address_not_found_dialog("C:\\qqqq_nonexistent_reforge\\", 2),
            Some(expected.clone())
        );
        assert_eq!(
            address_not_found_dialog("C:\\qqqq_nonexistent_reforge", 3),
            Some(expected.clone())
        );
        assert_eq!(
            address_not_found_dialog("  \"C:\\qqqq_nonexistent_reforge\"  ", 3),
            Some(expected)
        );
        assert_eq!(
            address_not_found_dialog("Z:\\", 3),
            Some((
                "Explorer",
                "Die Datei \"Z:\\\" wurde nicht gefunden. Überprüfen Sie die Schreibweise, und wiederholen Sie den Vorgang.".to_string(),
            ))
        );
        // Access denied (5) and other OS errors fall back to the real system error message.
        assert_eq!(address_not_found_dialog("C:\\secret\\", 5), None);
        assert_eq!(address_not_found_dialog("C:\\broken\\", 1), None);
    }
}
