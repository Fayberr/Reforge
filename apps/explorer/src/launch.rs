//! What the command line asks for: a folder to show, and optionally an item to select in it.
//!
//! Understands the forms other programs use to open Explorer: a folder path, a file path (open its
//! folder and select the file), `/select,<path>`, `/e,<folder>` and `/root,<folder>`, with or
//! without quotes. Pure logic, no Windows calls, so it is tested on any host.

use crate::nav::{self, Location};

/// A request to show a location, optionally with an item selected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub location: Location,
    /// File or folder name to select once the location is shown.
    pub select: Option<String>,
}

fn unquote(s: &str) -> &str {
    s.trim().trim_matches('"').trim()
}

fn split_parent(path: &str) -> Option<(String, String)> {
    let trimmed = path.trim_end_matches('\\');
    let (parent, name) = trimmed.rsplit_once('\\')?;
    if name.is_empty() {
        return None;
    }
    let parent = if parent.ends_with(':') {
        format!("{parent}\\")
    } else {
        parent.to_string()
    };
    Some((parent, name.to_string()))
}

/// Parse the arguments after the program name. `is_dir` tells whether a path is an existing
/// folder, `is_file` whether it is an existing file, `expand` expands `%VAR%`. Arguments starting
/// with `--` are this program's own switches and are skipped. Returns None when no location was
/// asked for.
pub fn parse(
    args: &[String],
    is_dir: &dyn Fn(&str) -> bool,
    is_file: &dyn Fn(&str) -> bool,
    expand: &dyn Fn(&str) -> String,
) -> Option<Launch> {
    let mut i = 0;
    while i < args.len() {
        let a = args[i].trim();
        i += 1;
        if a.starts_with("--") || a.is_empty() {
            continue;
        }
        let lower = a.to_lowercase();
        // /select,<path>  or  /select <path>
        if let Some(rest) = lower.strip_prefix("/select") {
            let target = if let Some(r) = a[7..].strip_prefix(',') {
                r.to_string()
            } else if rest.is_empty() && i < args.len() {
                i += 1;
                args[i - 1].clone()
            } else {
                continue;
            };
            let target = unquote(&target).to_string();
            // /select targets the containing folder even for an archive.
            let path = match nav::parse_typed(&target, expand) {
                Some(Location::Folder(p)) => p,
                Some(Location::Shell(p)) if p.to_ascii_lowercase().ends_with(".zip") => p,
                _ => continue,
            };
            if let Some((parent, name)) = split_parent(&path) {
                return Some(Launch {
                    location: Location::folder(&parent),
                    select: Some(name),
                });
            }
            return Some(Launch {
                location: Location::folder(&path),
                select: None,
            });
        }
        // /e,<folder>  /root,<folder>  (the leading switch carries the path after the comma)
        for prefix in ["/e,", "/root,"] {
            if lower.starts_with(prefix) {
                let target = unquote(&a[prefix.len()..]).to_string();
                if let Some(loc) = nav::parse_typed(&target, expand) {
                    return Some(Launch {
                        location: loc,
                        select: None,
                    });
                }
            }
        }
        if lower.starts_with("/e,") || lower.starts_with("/root,") {
            continue;
        }
        // other /switches (/n, /separate, ...) are ignored; a lone "/e" is followed by the path
        if a.starts_with('/') {
            if lower == "/e" && i < args.len() {
                i += 1;
                if let Some(loc) = nav::parse_typed(unquote(&args[i - 1]), expand) {
                    return Some(Launch {
                        location: loc,
                        select: None,
                    });
                }
            }
            continue;
        }
        let path = unquote(a);
        if let Some(loc) = nav::parse_typed(path, expand) {
            if let Location::Folder(p) = &loc
                && !is_dir(p)
                && is_file(p.trim_end_matches('\\'))
                && let Some((parent, name)) = split_parent(p)
            {
                return Some(Launch {
                    location: Location::folder(&parent),
                    select: Some(name),
                });
            }
            return Some(Launch {
                location: loc,
                select: None,
            });
        }
    }
    None
}

/// The wire form used to hand a request to a running window: `path` and optional `select`
/// separated by a NUL.
pub fn encode(l: &Launch) -> String {
    let path = match &l.location {
        Location::Folder(p) => p.clone(),
        Location::ThisPc => "This PC".to_string(),
        Location::Shell(s) => s.clone(),
        Location::Search { root, .. } => root.clone(),
    };
    match &l.select {
        Some(s) => format!("{path}\0{s}"),
        None => path,
    }
}

/// Inverse of `encode`. Anything that does not parse as a location is rejected, so a stray
/// message from another program can never navigate anywhere unexpected.
pub fn decode(text: &str, expand: &dyn Fn(&str) -> String) -> Option<Launch> {
    let (path, select) = match text.split_once('\0') {
        Some((p, s)) if !s.is_empty() => (p, Some(s.to_string())),
        Some((p, _)) => (p, None),
        None => (text, None),
    };
    Some(Launch {
        location: nav::parse_typed(path, expand)?,
        select,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_expand(s: &str) -> String {
        s.to_string()
    }
    fn dir_only(p: &str) -> bool {
        p.trim_end_matches('\\') == "C:\\Users\\me" || p.trim_end_matches('\\') == "D:"
    }
    fn file_only(p: &str) -> bool {
        p == "C:\\Users\\me\\notes.txt"
    }
    fn run(args: &[&str]) -> Option<Launch> {
        let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        parse(&a, &dir_only, &file_only, &no_expand)
    }

    #[test]
    fn zip_launch_and_handoff_start_in_the_archive() {
        let path = r"C:\Users\me\Photos.ZIP";
        let launch = run(&[path]).unwrap();
        assert_eq!(launch.location, Location::Shell(path.into()));
        assert_eq!(launch.select, None);
        assert_eq!(decode(&encode(&launch), &no_expand), Some(launch.clone()));
        assert!(!nav::History::new(launch.location).can_back());
        let selected = run(&[&format!("/select,{path}")]).unwrap();
        assert_eq!(selected.location, Location::folder(r"C:\Users\me"));
        assert_eq!(selected.select.as_deref(), Some("Photos.ZIP"));
    }

    #[test]
    fn a_folder_path() {
        assert_eq!(
            run(&["C:\\Users\\me"]),
            Some(Launch {
                location: Location::folder("C:\\Users\\me"),
                select: None
            })
        );
        assert_eq!(
            run(&["\"C:\\Users\\me\\\""]),
            Some(Launch {
                location: Location::folder("C:\\Users\\me"),
                select: None
            })
        );
    }

    #[test]
    fn a_file_path_opens_its_folder_and_selects_it() {
        assert_eq!(
            run(&["C:\\Users\\me\\notes.txt"]),
            Some(Launch {
                location: Location::folder("C:\\Users\\me"),
                select: Some("notes.txt".into())
            })
        );
    }

    #[test]
    fn select_switch_in_both_spellings() {
        let want = Some(Launch {
            location: Location::folder("C:\\Users\\me"),
            select: Some("notes.txt".into()),
        });
        assert_eq!(run(&["/select,C:\\Users\\me\\notes.txt"]), want);
        assert_eq!(run(&["/select,\"C:\\Users\\me\\notes.txt\""]), want);
        assert_eq!(run(&["/SELECT", "C:\\Users\\me\\notes.txt"]), want);
        // selecting a drive root: nothing above it, so the drive itself opens
        assert_eq!(
            run(&["/select,D:\\"]),
            Some(Launch {
                location: Location::folder("D:\\"),
                select: None
            })
        );
    }

    #[test]
    fn e_and_root_switches() {
        let want = Some(Launch {
            location: Location::folder("C:\\Users\\me"),
            select: None,
        });
        assert_eq!(run(&["/e,C:\\Users\\me"]), want);
        assert_eq!(run(&["/e,", "C:\\Users\\me"]), want);
        assert_eq!(run(&["/root,\"C:\\Users\\me\""]), want);
        assert_eq!(run(&["/n", "/e,C:\\Users\\me"]), want);
    }

    #[test]
    fn our_own_switches_and_junk_are_skipped() {
        assert_eq!(
            run(&["--autotest", "C:\\Users\\me"]),
            Some(Launch {
                location: Location::folder("C:\\Users\\me"),
                select: None
            })
        );
        assert_eq!(run(&[]), None);
        assert_eq!(run(&["/separate"]), None);
        assert_eq!(run(&["not a path"]), None);
    }

    #[test]
    fn the_wire_form_round_trips_and_rejects_nonsense() {
        let l = Launch {
            location: Location::folder("C:\\Users\\me"),
            select: Some("notes.txt".into()),
        };
        assert_eq!(decode(&encode(&l), &no_expand), Some(l));
        let plain = Launch {
            location: Location::folder("C:\\x"),
            select: None,
        };
        assert_eq!(decode(&encode(&plain), &no_expand), Some(plain));
        assert_eq!(decode("calc.exe", &no_expand), None);
        assert_eq!(decode("", &no_expand), None);
    }

    #[test]
    fn no_em_dash_in_sources() {
        assert!(!include_str!("launch.rs").contains('\u{2014}'));
    }
}
