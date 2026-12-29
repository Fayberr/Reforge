//! Zero-dependency command-line argument parser for `rf`.

use std::path::PathBuf;

/// Sort field for `rf ps`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PsSort {
    #[default]
    Mem,
    Cpu,
    Pid,
    Name,
}

/// Service state filter for `rf svc`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SvcStateFilter {
    #[default]
    All,
    Running,
    Stopped,
}

/// Sort field for `rf ls`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LsSort {
    #[default]
    Name,
    Size,
    Time,
}

/// Parsed CLI command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Ps {
        filter: Option<String>,
        top: Option<usize>,
        sort: PsSort,
        json: bool,
    },
    Svc {
        filter: Option<String>,
        state: SvcStateFilter,
        json: bool,
    },
    Net {
        json: bool,
    },
    Ls {
        path: PathBuf,
        all: bool,
        sort: LsSort,
    },
    Cat {
        files: Vec<PathBuf>,
    },
    Which {
        name: String,
    },
    Find {
        pattern: String,
        path: PathBuf,
        all: bool,
        limit: usize,
    },
    Grep {
        pattern: String,
        path: PathBuf,
        case_insensitive: bool,
        all: bool,
        limit: usize,
    },
    Du {
        path: PathBuf,
        top: usize,
    },
    Kill {
        target: String,
        dry_run: bool,
    },
    SelfTest,
    Bench {
        scratch_dir: PathBuf,
    },
}

pub const HELP_TEXT: &str = "\
rf - Reforge fast native Windows commands

USAGE:
    rf <command> [args]

COMMANDS:
    ps [filter] [--top N] [--sort mem|cpu|pid|name] [--json]
        List processes via NtQuerySystemInformation (default sort: mem desc).
    svc [filter] [--running|--stopped] [--json]
        List Windows services via EnumServicesStatusExW.
    net [--json]
        List network adapters via IP Helper (IPv4 + link speed).
    ls [path] [-a|--all] [--sort name|size|time]
        Fast directory listing (directories first).
    cat <file>...
        Stream file contents directly to stdout in 256 KiB chunks.
    which <name>
        Resolve executable on PATH using PATHEXT.
    find <pattern> [path] [--all] [--limit N]
        Parallel recursive filename search (skips .git, node_modules, target).
    grep <pattern> [path] [-i] [--all] [--limit N]
        Parallel recursive text search (skips binary files and noisy dirs).
    du [path] [--top N]
        Parallel recursive folder size breakdown.
    kill <pid-or-name> [--dry-run]
        Terminate matching process(es) by PID or name.
    bench <scratch_dir>
        Benchmark rf (in-process and full spawn) against stock Windows tools.
    --selftest
        Run non-destructive self-tests across all subcommands.
    --help, -h
        Show this help message.
";

fn next_val(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("missing value for {flag}"))
}

fn parse_usize(val: &str, flag: &str) -> Result<usize, String> {
    val.parse::<usize>()
        .map_err(|_| format!("invalid integer for {flag}: {val}"))
}

/// Parse command-line arguments (excluding `argv[0]`).
pub fn parse_args(args: &[String]) -> Result<Command, String> {
    let Some(first) = args.first() else {
        return Ok(Command::Help);
    };
    let rest = &args[1..];

    match first.as_str() {
        "-h" | "--help" | "help" => Ok(Command::Help),
        "--selftest" | "selftest" => Ok(Command::SelfTest),
        "--bench" | "bench" => {
            let scratch_dir = rest
                .first()
                .map(PathBuf::from)
                .ok_or_else(|| "usage: rf bench <scratch_dir>".to_string())?;
            Ok(Command::Bench { scratch_dir })
        }
        "ps" => parse_ps(rest),
        "svc" => parse_svc(rest),
        "net" => parse_net(rest),
        "ls" => parse_ls(rest),
        "cat" => parse_cat(rest),
        "which" => parse_which(rest),
        "find" => parse_find(rest),
        "grep" => parse_grep(rest),
        "du" => parse_du(rest),
        "kill" => parse_kill(rest),
        other => Err(format!("unknown command: {other} (try rf --help)")),
    }
}

fn parse_ps(args: &[String]) -> Result<Command, String> {
    let mut filter = None;
    let mut top = None;
    let mut sort = PsSort::Mem;
    let mut json = false;
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "--json" => json = true,
            "--top" | "-n" => {
                let v = next_val(args, &mut i, "--top")?;
                top = Some(parse_usize(&v, "--top")?);
            }
            "--sort" | "-s" => {
                let v = next_val(args, &mut i, "--sort")?;
                sort = match v.to_ascii_lowercase().as_str() {
                    "mem" | "memory" => PsSort::Mem,
                    "cpu" => PsSort::Cpu,
                    "pid" => PsSort::Pid,
                    "name" => PsSort::Name,
                    _ => {
                        return Err(format!(
                            "invalid sort key for ps: {v} (expected mem|cpu|pid|name)"
                        ));
                    }
                };
            }
            "-h" | "--help" => return Ok(Command::Help),
            s if s.starts_with('-') => return Err(format!("unknown flag for ps: {s}")),
            s => {
                if filter.is_none() {
                    filter = Some(s.to_string());
                } else {
                    return Err(format!("unexpected argument for ps: {s}"));
                }
            }
        }
        i += 1;
    }

    Ok(Command::Ps {
        filter,
        top,
        sort,
        json,
    })
}

fn parse_svc(args: &[String]) -> Result<Command, String> {
    let mut filter = None;
    let mut state = SvcStateFilter::All;
    let mut json = false;
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "--json" => json = true,
            "--running" => state = SvcStateFilter::Running,
            "--stopped" => state = SvcStateFilter::Stopped,
            "-h" | "--help" => return Ok(Command::Help),
            s if s.starts_with('-') => return Err(format!("unknown flag for svc: {s}")),
            s => {
                if filter.is_none() {
                    filter = Some(s.to_string());
                } else {
                    return Err(format!("unexpected argument for svc: {s}"));
                }
            }
        }
        i += 1;
    }

    Ok(Command::Svc {
        filter,
        state,
        json,
    })
}

fn parse_net(args: &[String]) -> Result<Command, String> {
    let mut json = false;
    for a in args {
        match a.as_str() {
            "--json" => json = true,
            "-h" | "--help" => return Ok(Command::Help),
            s => return Err(format!("unknown argument for net: {s}")),
        }
    }
    Ok(Command::Net { json })
}

fn parse_ls(args: &[String]) -> Result<Command, String> {
    let mut path = None;
    let mut all = false;
    let mut sort = LsSort::Name;
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "-a" | "--all" => all = true,
            "--sort" | "-s" => {
                let v = next_val(args, &mut i, "--sort")?;
                sort = match v.to_ascii_lowercase().as_str() {
                    "name" => LsSort::Name,
                    "size" => LsSort::Size,
                    "time" | "mtime" => LsSort::Time,
                    _ => {
                        return Err(format!(
                            "invalid sort key for ls: {v} (expected name|size|time)"
                        ));
                    }
                };
            }
            "-h" | "--help" => return Ok(Command::Help),
            s if s.starts_with('-') => return Err(format!("unknown flag for ls: {s}")),
            s => {
                if path.is_none() {
                    path = Some(PathBuf::from(s));
                } else {
                    return Err(format!("unexpected argument for ls: {s}"));
                }
            }
        }
        i += 1;
    }

    Ok(Command::Ls {
        path: path.unwrap_or_else(|| PathBuf::from(".")),
        all,
        sort,
    })
}

fn parse_cat(args: &[String]) -> Result<Command, String> {
    let mut files = Vec::new();
    for a in args {
        match a.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            s if s.starts_with('-') && files.is_empty() => {
                return Err(format!("unknown flag for cat: {s}"));
            }
            s => files.push(PathBuf::from(s)),
        }
    }
    if files.is_empty() {
        return Err("usage: rf cat <file>...".to_string());
    }
    Ok(Command::Cat { files })
}

fn parse_which(args: &[String]) -> Result<Command, String> {
    match args {
        [a] if a == "-h" || a == "--help" => Ok(Command::Help),
        [name] if !name.starts_with('-') => Ok(Command::Which { name: name.clone() }),
        _ => Err("usage: rf which <name>".to_string()),
    }
}

fn parse_find(args: &[String]) -> Result<Command, String> {
    let mut positional = Vec::new();
    let mut all = false;
    let mut limit = 500usize;
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "-a" | "--all" => all = true,
            "--limit" | "-n" => {
                let v = next_val(args, &mut i, "--limit")?;
                limit = parse_usize(&v, "--limit")?;
            }
            "-h" | "--help" => return Ok(Command::Help),
            s if s.starts_with('-') => return Err(format!("unknown flag for find: {s}")),
            s => positional.push(s.to_string()),
        }
        i += 1;
    }

    match positional.len() {
        1 => Ok(Command::Find {
            pattern: positional.remove(0),
            path: PathBuf::from("."),
            all,
            limit,
        }),
        2 => {
            let path = PathBuf::from(positional.remove(1));
            let pattern = positional.remove(0);
            Ok(Command::Find {
                pattern,
                path,
                all,
                limit,
            })
        }
        _ => Err("usage: rf find <pattern> [path] [--all] [--limit N]".to_string()),
    }
}

fn parse_grep(args: &[String]) -> Result<Command, String> {
    let mut positional = Vec::new();
    let mut case_insensitive = false;
    let mut all = false;
    let mut limit = 500usize;
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "-i" | "--ignore-case" => case_insensitive = true,
            "-a" | "--all" => all = true,
            "--limit" | "-n" => {
                let v = next_val(args, &mut i, "--limit")?;
                limit = parse_usize(&v, "--limit")?;
            }
            "-h" | "--help" => return Ok(Command::Help),
            s if s.starts_with('-') => return Err(format!("unknown flag for grep: {s}")),
            s => positional.push(s.to_string()),
        }
        i += 1;
    }

    match positional.len() {
        1 => Ok(Command::Grep {
            pattern: positional.remove(0),
            path: PathBuf::from("."),
            case_insensitive,
            all,
            limit,
        }),
        2 => {
            let path = PathBuf::from(positional.remove(1));
            let pattern = positional.remove(0);
            Ok(Command::Grep {
                pattern,
                path,
                case_insensitive,
                all,
                limit,
            })
        }
        _ => Err("usage: rf grep <pattern> [path] [-i] [--all] [--limit N]".to_string()),
    }
}

fn parse_du(args: &[String]) -> Result<Command, String> {
    let mut path = None;
    let mut top = 20usize;
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "--top" | "-n" => {
                let v = next_val(args, &mut i, "--top")?;
                top = parse_usize(&v, "--top")?;
            }
            "-h" | "--help" => return Ok(Command::Help),
            s if s.starts_with('-') => return Err(format!("unknown flag for du: {s}")),
            s => {
                if path.is_none() {
                    path = Some(PathBuf::from(s));
                } else {
                    return Err(format!("unexpected argument for du: {s}"));
                }
            }
        }
        i += 1;
    }

    Ok(Command::Du {
        path: path.unwrap_or_else(|| PathBuf::from(".")),
        top,
    })
}

fn parse_kill(args: &[String]) -> Result<Command, String> {
    let mut target = None;
    let mut dry_run = false;

    for a in args {
        match a.as_str() {
            "--dry-run" | "-n" => dry_run = true,
            "-h" | "--help" => return Ok(Command::Help),
            s if s.starts_with('-') => return Err(format!("unknown flag for kill: {s}")),
            s => {
                if target.is_none() {
                    target = Some(s.to_string());
                } else {
                    return Err(format!("unexpected argument for kill: {s}"));
                }
            }
        }
    }

    let target = target.ok_or_else(|| "usage: rf kill <pid-or-name> [--dry-run]".to_string())?;
    Ok(Command::Kill { target, dry_run })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn parse_ps_and_svc_variants() {
        assert_eq!(
            parse_args(&s(&[
                "ps", "chrome", "--top", "5", "--sort", "cpu", "--json"
            ])),
            Ok(Command::Ps {
                filter: Some("chrome".to_string()),
                top: Some(5),
                sort: PsSort::Cpu,
                json: true,
            })
        );
        assert_eq!(
            parse_args(&s(&["svc", "win", "--running"])),
            Ok(Command::Svc {
                filter: Some("win".to_string()),
                state: SvcStateFilter::Running,
                json: false,
            })
        );
        assert_eq!(
            parse_args(&s(&["net", "--json"])),
            Ok(Command::Net { json: true })
        );
    }

    #[test]
    fn parse_fs_and_kill_variants() {
        assert_eq!(
            parse_args(&s(&["ls", "-a", "--sort", "size", "C:\\Windows"])),
            Ok(Command::Ls {
                path: PathBuf::from("C:\\Windows"),
                all: true,
                sort: LsSort::Size,
            })
        );
        assert_eq!(
            parse_args(&s(&["cat", "a.txt", "b.txt"])),
            Ok(Command::Cat {
                files: vec![PathBuf::from("a.txt"), PathBuf::from("b.txt")],
            })
        );
        assert_eq!(
            parse_args(&s(&["which", "cmd"])),
            Ok(Command::Which {
                name: "cmd".to_string()
            })
        );
        assert_eq!(
            parse_args(&s(&["find", "cargo", ".", "--all", "--limit", "10"])),
            Ok(Command::Find {
                pattern: "cargo".to_string(),
                path: PathBuf::from("."),
                all: true,
                limit: 10,
            })
        );
        assert_eq!(
            parse_args(&s(&["grep", "-i", "needle", "src", "--limit", "25"])),
            Ok(Command::Grep {
                pattern: "needle".to_string(),
                path: PathBuf::from("src"),
                case_insensitive: true,
                all: false,
                limit: 25,
            })
        );
        assert_eq!(
            parse_args(&s(&["du", "src", "--top", "7"])),
            Ok(Command::Du {
                path: PathBuf::from("src"),
                top: 7,
            })
        );
        assert_eq!(
            parse_args(&s(&["kill", "notepad.exe", "--dry-run"])),
            Ok(Command::Kill {
                target: "notepad.exe".to_string(),
                dry_run: true,
            })
        );
    }

    #[test]
    fn parse_errors_and_meta_flags() {
        assert_eq!(parse_args(&[]), Ok(Command::Help));
        assert_eq!(parse_args(&s(&["--selftest"])), Ok(Command::SelfTest));
        assert_eq!(
            parse_args(&s(&["--bench", "C:\\tmp"])),
            Ok(Command::Bench {
                scratch_dir: PathBuf::from("C:\\tmp")
            })
        );
        assert!(parse_args(&s(&["bogus"])).is_err());
        assert!(parse_args(&s(&["ps", "--sort", "bogus"])).is_err());
        assert!(parse_args(&s(&["ps", "--top"])).is_err());
        assert!(parse_args(&s(&["cat"])).is_err());
        assert!(parse_args(&s(&["kill"])).is_err());
    }
}
