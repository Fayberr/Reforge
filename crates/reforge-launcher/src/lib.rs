//! The safety net between Windows and a Reforge component.
//!
//! Whatever makes Windows open a folder (a registry verb, a shortcut) should start this launcher,
//! never the component directly. It starts the Reforge program and watches it for a short grace
//! period. If the program is missing, cannot start, or exits with an error inside that period, the
//! stock Windows program is started instead, so a broken Reforge never means "nothing opens".
//!
//! Almost only the standard library is used on purpose: the safety net must be small and have
//! nothing that can fail to load. The narrow Win32 exceptions are `ShellExecuteW` (so a folder
//! can be handed back to the shell with a verb we never override) and direct kernel32 FFI for
//! `CreateProcessW` + `DebugActiveProcessStop` (so Task Manager fallback can bypass an IFEO
//! debugger redirect without pulling extra `windows` crate features).

pub mod watch;

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

/// How to start the stock Windows program.
#[derive(Debug, PartialEq, Eq)]
pub enum Stock {
    /// Run a program with arguments.
    Program { path: PathBuf, args: Vec<OsString> },
    /// Start a program while bypassing Image File Execution Options (IFEO) `Debugger` redirects.
    /// On Windows this calls `CreateProcessW` with `DEBUG_ONLY_THIS_PROCESS` followed immediately
    /// by `DebugActiveProcessStop`. Off Windows it spawns normally.
    BypassIfeo { path: PathBuf, args: Vec<OsString> },
    /// Ask the shell to open `target` with each verb in turn until one works, then fall back to
    /// `then`. Used for folders: the replacement overrides the `open` verb of the folder classes,
    /// so starting `explorer.exe <folder>` could land on that verb again and loop. Other verbs
    /// (`explore`, `opennewwindow`) are never overridden, so they reach the stock window directly.
    /// Windows only; on other systems this goes straight to `then`.
    ShellVerbs {
        verbs: Vec<String>,
        target: OsString,
        then: Box<Stock>,
    },
    /// Try `first`, and if spawning it fails, try `then`.
    Or { first: Box<Stock>, then: Box<Stock> },
}

/// Primary Reforge executable name for a component id.
pub fn primary_binary_name(component: &str) -> Option<&'static str> {
    match component {
        "explorer" => Some("reforge-explorer.exe"),
        "taskmgr" => Some("reforge-taskmgr.exe"),
        "photos" => Some("reforge-photos.exe"),
        "player" => Some("reforge-player.exe"),
        "center" => Some("reforge-center.exe"),
        "quicksettings" => Some("reforge-quicksettings.exe"),
        _ => None,
    }
}

/// Build the safe stock fallback for a component. When `stock_override` is set (used in tests),
/// that program is launched directly instead of any Windows hook bypass or shell verb.
pub fn build_stock(
    component: &str,
    args: &[OsString],
    system_root: &Path,
    program_files_x86: Option<&Path>,
    stock_override: Option<&OsStr>,
) -> Option<Stock> {
    if let Some(p) = stock_override {
        return Some(Stock::Program {
            path: PathBuf::from(p),
            args: args.to_vec(),
        });
    }
    let explorer = || system_root.join("explorer.exe");
    match component {
        "explorer" => {
            let program = Stock::Program {
                path: explorer(),
                args: args.to_vec(),
            };
            Some(match args.first() {
                Some(target) => Stock::ShellVerbs {
                    verbs: vec!["explore".into(), "opennewwindow".into()],
                    target: target.clone(),
                    then: Box::new(program),
                },
                None => program,
            })
        }
        "taskmgr" => Some(Stock::BypassIfeo {
            path: system_root.join("System32").join("Taskmgr.exe"),
            args: args.to_vec(),
        }),
        "photos" => {
            let stock = match args.first() {
                Some(target) => Stock::Program {
                    path: system_root.join("System32").join("rundll32.exe"),
                    args: vec!["shimgvw.dll,ImageView_Fullscreen".into(), target.clone()],
                },
                None => Stock::Program {
                    path: explorer(),
                    args: vec![
                        r"shell:AppsFolder\Microsoft.Windows.Photos_8wekyb3d8bbwe!App".into(),
                    ],
                },
            };
            Some(stock)
        }
        "player" => {
            let zune = Stock::Program {
                path: explorer(),
                args: vec![
                    r"shell:AppsFolder\Microsoft.ZuneVideo_8wekyb3d8bbwe!Microsoft.ZuneVideo"
                        .into(),
                ],
            };
            let stock = match args.first() {
                Some(target) => {
                    let pf86 =
                        program_files_x86.unwrap_or_else(|| Path::new(r"C:\Program Files (x86)"));
                    let wmplayer = Stock::Program {
                        path: pf86.join("Windows Media Player").join("wmplayer.exe"),
                        args: vec![target.clone()],
                    };
                    Stock::Or {
                        first: Box::new(wmplayer),
                        then: Box::new(zune),
                    }
                }
                None => zune,
            };
            Some(stock)
        }
        "center" => Some(Stock::Program {
            path: explorer(),
            args: vec!["ms-settings:".into()],
        }),
        "quicksettings" => Some(Stock::Program {
            path: explorer(),
            args: vec!["ms-settings:sound".into()],
        }),
        _ => None,
    }
}

/// Build the full launcher plan for a component.
#[allow(clippy::too_many_arguments)]
pub fn build_plan(
    component: &str,
    args: Vec<OsString>,
    exe_dir: &Path,
    system_root: &Path,
    program_files_x86: Option<&Path>,
    primary_override: Option<&OsStr>,
    stock_override: Option<&OsStr>,
    grace: Duration,
    stock_stamp: Option<PathBuf>,
) -> Option<Plan> {
    let primary_name = primary_binary_name(component)?;
    let stock = build_stock(
        component,
        &args,
        system_root,
        program_files_x86,
        stock_override,
    )?;
    Some(Plan {
        primary: primary_override
            .map(PathBuf::from)
            .unwrap_or_else(|| exe_dir.join(primary_name)),
        primary_args: args,
        stock,
        grace,
        stock_stamp,
    })
}

/// Append one Windows command-line argument as UTF-16 using `CommandLineToArgvW` quoting rules.
#[cfg_attr(not(any(test, windows)), allow(dead_code))]
fn push_quoted_utf16(out: &mut Vec<u16>, arg: &[u16]) {
    let needs_quotes = arg.is_empty()
        || arg
            .iter()
            .any(|&c| c == b' ' as u16 || c == b'\t' as u16 || c == b'"' as u16);
    if !needs_quotes {
        out.extend_from_slice(arg);
        return;
    }
    out.push(b'"' as u16);
    let mut backslashes = 0usize;
    for &c in arg {
        if c == b'\\' as u16 {
            backslashes += 1;
        } else if c == b'"' as u16 {
            for _ in 0..(backslashes * 2 + 1) {
                out.push(b'\\' as u16);
            }
            out.push(b'"' as u16);
            backslashes = 0;
        } else {
            for _ in 0..backslashes {
                out.push(b'\\' as u16);
            }
            backslashes = 0;
            out.push(c);
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push(b'\\' as u16);
    }
    out.push(b'"' as u16);
}

/// What to run and how long to watch it.
pub struct Plan {
    pub primary: PathBuf,
    pub primary_args: Vec<OsString>,
    pub stock: Stock,
    /// How long the primary program must stay alive (or exit cleanly) to count as started.
    pub grace: Duration,
    /// A file that gets the current time (Unix milliseconds) written to it just before the stock
    /// program is started. The Explorer watcher reads it so it does not take the stock window the
    /// fallback opens straight back (which would loop).
    pub stock_stamp: Option<PathBuf>,
}

/// What happened.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The Reforge program started and is fine.
    Primary,
    /// The kill-switch was set, the stock program was started.
    Disabled,
    /// The Reforge program could not be started, the stock program was started.
    Missing(String),
    /// The Reforge program exited with an error during the grace period (its exit code, if any),
    /// the stock program was started.
    Crashed(Option<i32>),
    /// Even the stock program could not be started.
    NothingStarted(String),
}

/// Try to start the stock program. Returns what went wrong, if anything.
fn start(stock: &Stock) -> Result<(), String> {
    match stock {
        // Dropping the child does not stop it: it keeps running on its own.
        Stock::Program { path, args } => Command::new(path)
            .args(args)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("{}: {e}", path.display())),
        Stock::BypassIfeo { path, args } => spawn_bypassing_ifeo(path, args).map(|_| ()),
        Stock::ShellVerbs {
            verbs,
            target,
            then,
        } => {
            #[cfg(windows)]
            for verb in verbs {
                if shell_execute(verb, target) {
                    return Ok(());
                }
            }
            #[cfg(not(windows))]
            let _ = (verbs, target);
            start(then)
        }
        Stock::Or { first, then } => start(first).or_else(|_| start(then)),
    }
}

/// Start `path` while bypassing any Image File Execution Options `Debugger` redirect.
///
/// On Windows this calls `CreateProcessW` with `DEBUG_ONLY_THIS_PROCESS` (`0x0000_0002`),
/// immediately detaches via `DebugActiveProcessStop(pi.dw_process_id)` so the child keeps running
/// independently after the launcher exits, and returns the spawned PID. Off Windows this falls
/// back to a normal `std::process::Command::spawn`.
#[cfg(windows)]
pub fn spawn_bypassing_ifeo(path: &Path, args: &[OsString]) -> Result<u32, String> {
    use std::os::windows::ffi::OsStrExt;

    const DEBUG_ONLY_THIS_PROCESS: u32 = 0x0000_0002;

    #[repr(C)]
    struct StartupInfoW {
        cb: u32,
        lp_reserved: *mut u16,
        lp_desktop: *mut u16,
        lp_title: *mut u16,
        dw_x: u32,
        dw_y: u32,
        dw_x_size: u32,
        dw_y_size: u32,
        dw_x_count_chars: u32,
        dw_y_count_chars: u32,
        dw_fill_attribute: u32,
        dw_flags: u32,
        w_show_window: u16,
        cb_reserved2: u16,
        lp_reserved2: *mut u8,
        h_std_input: *mut std::ffi::c_void,
        h_std_output: *mut std::ffi::c_void,
        h_std_error: *mut std::ffi::c_void,
    }

    #[repr(C)]
    struct ProcessInformation {
        h_process: *mut std::ffi::c_void,
        h_thread: *mut std::ffi::c_void,
        dw_process_id: u32,
        dw_thread_id: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateProcessW(
            lp_application_name: *const u16,
            lp_command_line: *mut u16,
            lp_process_attributes: *const std::ffi::c_void,
            lp_thread_attributes: *const std::ffi::c_void,
            b_inherit_handles: i32,
            dw_creation_flags: u32,
            lp_environment: *const std::ffi::c_void,
            lp_current_directory: *const u16,
            lp_startup_info: *const StartupInfoW,
            lp_process_information: *mut ProcessInformation,
        ) -> i32;
        fn DebugActiveProcessStop(dw_process_id: u32) -> i32;
        fn CloseHandle(h_object: *mut std::ffi::c_void) -> i32;
        fn GetLastError() -> u32;
    }

    let app_wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut cmd_wide = Vec::new();
    let prog_wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    push_quoted_utf16(&mut cmd_wide, &prog_wide);
    for arg in args {
        cmd_wide.push(b' ' as u16);
        let a_wide: Vec<u16> = arg.encode_wide().collect();
        push_quoted_utf16(&mut cmd_wide, &a_wide);
    }
    cmd_wide.push(0);

    // SAFETY: StartupInfoW and ProcessInformation are plain C structs where all-zero is valid.
    let mut si: StartupInfoW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<StartupInfoW>() as u32;
    // SAFETY: all-zero ProcessInformation is valid before CreateProcessW populates it.
    let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };

    // SAFETY: `app_wide` and `cmd_wide` are NUL terminated UTF-16 buffers that outlive the call;
    // `cmd_wide` is mutable as CreateProcessW requires; `si` and `pi` are valid structs.
    let ok = unsafe {
        CreateProcessW(
            app_wide.as_ptr(),
            cmd_wide.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            DEBUG_ONLY_THIS_PROCESS,
            std::ptr::null(),
            std::ptr::null(),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        // SAFETY: GetLastError has no preconditions.
        let err = unsafe { GetLastError() };
        return Err(format!(
            "{}: CreateProcessW failed (Win32 {err})",
            path.display()
        ));
    }

    let pid = pi.dw_process_id;
    // SAFETY: `pid` is the process we just created with DEBUG_ONLY_THIS_PROCESS, so detaching
    // prevents Windows from killing it when this launcher exits.
    let detached = unsafe { DebugActiveProcessStop(pid) };
    let detach_err = if detached == 0 {
        // SAFETY: GetLastError has no preconditions.
        Some(unsafe { GetLastError() })
    } else {
        None
    };

    // SAFETY: both handles were returned by a successful CreateProcessW call and are closed once.
    unsafe {
        let _ = CloseHandle(pi.h_thread);
        let _ = CloseHandle(pi.h_process);
    }

    if let Some(err) = detach_err {
        return Err(format!(
            "{}: DebugActiveProcessStop failed (Win32 {err})",
            path.display()
        ));
    }
    Ok(pid)
}

/// Non-Windows counterpart for host testing.
#[cfg(not(windows))]
pub fn spawn_bypassing_ifeo(path: &Path, args: &[OsString]) -> Result<u32, String> {
    Command::new(path)
        .args(args)
        .spawn()
        .map(|c| c.id())
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Windows: `ShellExecuteW(verb, target)`. True when the shell accepted it (result above 32).
#[cfg(windows)]
fn shell_execute(verb: &str, target: &std::ffi::OsStr) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        core::PCWSTR,
    };
    let verb: Vec<u16> = verb.encode_utf16().chain(std::iter::once(0)).collect();
    let target: Vec<u16> = target.encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: both strings are NUL terminated and outlive the call.
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    result.0 as isize > 32
}

fn start_stock(plan: &Plan, then: Outcome) -> Outcome {
    if let Some(stamp) = &plan.stock_stamp {
        let _ = std::fs::write(stamp, watch::unix_millis_now().to_string());
    }
    match start(&plan.stock) {
        Ok(()) => then,
        Err(e) => Outcome::NothingStarted(e),
    }
}

/// Run the plan. `disabled` is the kill-switch.
pub fn run(plan: &Plan, disabled: bool) -> Outcome {
    if disabled {
        return start_stock(plan, Outcome::Disabled);
    }
    let mut child = match Command::new(&plan.primary).args(&plan.primary_args).spawn() {
        Ok(c) => c,
        Err(e) => {
            let why = format!("{}: {e}", plan.primary.display());
            return start_stock(plan, Outcome::Missing(why));
        }
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Outcome::Primary,
            Ok(Some(status)) => return start_stock(plan, Outcome::Crashed(status.code())),
            Ok(None) if start.elapsed() >= plan.grace => return Outcome::Primary,
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(e) => return start_stock(plan, Outcome::Missing(e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> (PathBuf, Vec<OsString>) {
        (PathBuf::from("/bin/sh"), vec!["-c".into(), script.into()])
    }

    fn plan(primary: (PathBuf, Vec<OsString>), stock: (PathBuf, Vec<OsString>)) -> Plan {
        Plan {
            primary: primary.0,
            primary_args: primary.1,
            stock: Stock::Program {
                path: stock.0,
                args: stock.1,
            },
            grace: Duration::from_millis(400),
            stock_stamp: None,
        }
    }

    fn marker(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "reforge-launcher-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&p);
        p
    }

    /// Wait briefly for a detached stock program to leave its mark.
    fn appeared(p: &std::path::Path) -> bool {
        for _ in 0..100 {
            if p.exists() {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn healthy_program_that_stays_is_primary_and_stock_is_not_started() {
        let m = marker("stay");
        let p = plan(sh("sleep 2"), sh(&format!("touch {}", m.display())));
        assert_eq!(run(&p, false), Outcome::Primary);
        thread::sleep(Duration::from_millis(200));
        assert!(!m.exists());
    }

    #[test]
    fn program_that_exits_cleanly_counts_as_started() {
        let m = marker("clean");
        let p = plan(sh("exit 0"), sh(&format!("touch {}", m.display())));
        assert_eq!(run(&p, false), Outcome::Primary);
        assert!(!m.exists());
    }

    #[test]
    fn crash_inside_the_grace_period_starts_the_stock_program() {
        let m = marker("crash");
        let p = plan(sh("exit 3"), sh(&format!("touch {}", m.display())));
        assert_eq!(run(&p, false), Outcome::Crashed(Some(3)));
        assert!(appeared(&m));
        let _ = std::fs::remove_file(&m);
    }

    #[test]
    fn missing_program_starts_the_stock_program() {
        let m = marker("missing");
        let p = plan(
            (PathBuf::from("/nonexistent/reforge-explorer"), vec![]),
            sh(&format!("touch {}", m.display())),
        );
        assert!(matches!(run(&p, false), Outcome::Missing(_)));
        assert!(appeared(&m));
        let _ = std::fs::remove_file(&m);
    }

    #[test]
    fn kill_switch_goes_straight_to_stock() {
        let m = marker("off");
        let p = plan(sh("sleep 2"), sh(&format!("touch {}", m.display())));
        assert_eq!(run(&p, true), Outcome::Disabled);
        assert!(appeared(&m));
        let _ = std::fs::remove_file(&m);
    }

    #[test]
    fn reports_when_not_even_stock_starts() {
        let p = plan(
            (PathBuf::from("/nonexistent/a"), vec![]),
            (PathBuf::from("/nonexistent/b"), vec![]),
        );
        assert!(matches!(run(&p, false), Outcome::NothingStarted(_)));
    }

    #[test]
    fn shell_verbs_fall_through_to_the_program_when_no_verb_works() {
        // Off Windows there are no verbs at all, so this always reaches the fallback program.
        // On Windows a bogus verb is rejected by the shell and the fallback runs as well.
        let m = marker("verbs");
        let (path, args) = sh(&format!("touch {}", m.display()));
        let p = Plan {
            primary: PathBuf::from("/nonexistent/primary"),
            primary_args: vec![],
            stock: Stock::ShellVerbs {
                verbs: vec!["reforge-no-such-verb".into()],
                target: OsString::from("/nonexistent/folder"),
                then: Box::new(Stock::Program { path, args }),
            },
            grace: Duration::from_millis(100),
            stock_stamp: None,
        };
        assert!(matches!(run(&p, false), Outcome::Missing(_)));
        assert!(appeared(&m));
        let _ = std::fs::remove_file(&m);
    }

    #[test]
    fn stock_or_falls_through_when_first_fails() {
        let m = marker("or");
        let (path, args) = sh(&format!("touch {}", m.display()));
        let p = Plan {
            primary: PathBuf::from("/nonexistent/primary"),
            primary_args: vec![],
            stock: Stock::Or {
                first: Box::new(Stock::Program {
                    path: PathBuf::from("/nonexistent/wmplayer.exe"),
                    args: vec![],
                }),
                then: Box::new(Stock::Program { path, args }),
            },
            grace: Duration::from_millis(100),
            stock_stamp: None,
        };
        assert!(matches!(run(&p, false), Outcome::Missing(_)));
        assert!(appeared(&m));
        let _ = std::fs::remove_file(&m);
    }

    #[test]
    fn component_routing_and_fallbacks_never_loop() {
        let exe_dir = Path::new(r"C:\Reforge");
        let sys_root = Path::new(r"C:\Windows");
        let pf86 = Path::new(r"C:\Program Files (x86)");

        assert_eq!(
            primary_binary_name("explorer"),
            Some("reforge-explorer.exe")
        );
        assert_eq!(primary_binary_name("taskmgr"), Some("reforge-taskmgr.exe"));
        assert_eq!(primary_binary_name("photos"), Some("reforge-photos.exe"));
        assert_eq!(primary_binary_name("player"), Some("reforge-player.exe"));
        assert_eq!(primary_binary_name("center"), Some("reforge-center.exe"));
        assert_eq!(
            primary_binary_name("quicksettings"),
            Some("reforge-quicksettings.exe")
        );
        assert_eq!(primary_binary_name("unknown"), None);

        // Explorer with folder uses shell verbs that never override `open`.
        let exp = build_plan(
            "explorer",
            vec![r"X:\.Development".into()],
            exe_dir,
            sys_root,
            Some(pf86),
            None,
            None,
            Duration::from_millis(100),
            None,
        )
        .unwrap();
        assert_eq!(exp.primary, exe_dir.join("reforge-explorer.exe"));
        assert!(matches!(exp.stock, Stock::ShellVerbs { .. }));

        // Task Manager uses BypassIfeo so stock Taskmgr.exe cannot loop back into IFEO.
        let tm = build_plan(
            "taskmgr",
            vec![],
            exe_dir,
            sys_root,
            Some(pf86),
            None,
            None,
            Duration::from_millis(100),
            None,
        )
        .unwrap();
        assert_eq!(tm.primary, exe_dir.join("reforge-taskmgr.exe"));
        assert_eq!(
            tm.stock,
            Stock::BypassIfeo {
                path: sys_root.join("System32").join("Taskmgr.exe"),
                args: vec![],
            }
        );

        // Photos with path uses rundll32 Photo Viewer; without path opens Microsoft.Windows.Photos.
        let ph_file = build_stock(
            "photos",
            &[r"C:\Pics\cat.png".into()],
            sys_root,
            Some(pf86),
            None,
        )
        .unwrap();
        assert_eq!(
            ph_file,
            Stock::Program {
                path: sys_root.join("System32").join("rundll32.exe"),
                args: vec![
                    "shimgvw.dll,ImageView_Fullscreen".into(),
                    r"C:\Pics\cat.png".into(),
                ],
            }
        );
        let ph_empty = build_stock("photos", &[], sys_root, Some(pf86), None).unwrap();
        assert_eq!(
            ph_empty,
            Stock::Program {
                path: sys_root.join("explorer.exe"),
                args: vec![r"shell:AppsFolder\Microsoft.Windows.Photos_8wekyb3d8bbwe!App".into()],
            }
        );

        // Player with path tries wmplayer then Microsoft.ZuneVideo; without path opens ZuneVideo.
        let pl_file = build_stock(
            "player",
            &[r"C:\Videos\clip.mp4".into()],
            sys_root,
            Some(pf86),
            None,
        )
        .unwrap();
        match pl_file {
            Stock::Or { first, then } => {
                assert_eq!(
                    *first,
                    Stock::Program {
                        path: pf86.join("Windows Media Player").join("wmplayer.exe"),
                        args: vec![r"C:\Videos\clip.mp4".into()],
                    }
                );
                assert_eq!(
                    *then,
                    Stock::Program {
                        path: sys_root.join("explorer.exe"),
                        args: vec![
                            r"shell:AppsFolder\Microsoft.ZuneVideo_8wekyb3d8bbwe!Microsoft.ZuneVideo"
                                .into()
                        ],
                    }
                );
            }
            other => panic!("expected Stock::Or for player with path, got {other:?}"),
        }
        let pl_empty = build_stock("player", &[], sys_root, Some(pf86), None).unwrap();
        assert_eq!(
            pl_empty,
            Stock::Program {
                path: sys_root.join("explorer.exe"),
                args: vec![
                    r"shell:AppsFolder\Microsoft.ZuneVideo_8wekyb3d8bbwe!Microsoft.ZuneVideo"
                        .into()
                ],
            }
        );

        // Center falls back to Windows Settings.
        let ctr = build_plan(
            "center",
            vec![],
            exe_dir,
            sys_root,
            Some(pf86),
            None,
            None,
            Duration::from_millis(100),
            None,
        )
        .unwrap();
        assert_eq!(ctr.primary, exe_dir.join("reforge-center.exe"));
        assert_eq!(
            ctr.stock,
            Stock::Program {
                path: sys_root.join("explorer.exe"),
                args: vec!["ms-settings:".into()],
            }
        );

        // Quick Settings falls back to Windows sound settings.
        let qs = build_plan(
            "quicksettings",
            vec![],
            exe_dir,
            sys_root,
            Some(pf86),
            None,
            None,
            Duration::from_millis(100),
            None,
        )
        .unwrap();
        assert_eq!(qs.primary, exe_dir.join("reforge-quicksettings.exe"));
        assert_eq!(
            qs.stock,
            Stock::Program {
                path: sys_root.join("explorer.exe"),
                args: vec!["ms-settings:sound".into()],
            }
        );

        // REFORGE_STOCK override replaces hook-specific fallbacks with Stock::Program.
        let overridden = build_stock(
            "taskmgr",
            &["/foo".into()],
            sys_root,
            Some(pf86),
            Some(OsStr::new(r"C:\Temp\dummy.exe")),
        )
        .unwrap();
        assert_eq!(
            overridden,
            Stock::Program {
                path: PathBuf::from(r"C:\Temp\dummy.exe"),
                args: vec!["/foo".into()],
            }
        );
    }

    #[test]
    fn windows_command_line_quoting_matches_argv_rules() {
        let quote = |s: &str| {
            let input: Vec<u16> = s.encode_utf16().collect();
            let mut out = Vec::new();
            push_quoted_utf16(&mut out, &input);
            String::from_utf16_lossy(&out)
        };
        assert_eq!(quote("plain"), "plain");
        assert_eq!(quote(""), "\"\"");
        assert_eq!(
            quote(r"C:\Program Files\a.exe"),
            "\"C:\\Program Files\\a.exe\""
        );
        assert_eq!(quote(r#"a\b"c\"#), r#""a\b\"c\\""#);
    }

    #[cfg(windows)]
    #[test]
    fn spawn_bypassing_ifeo_runs_dummy_cmd() {
        let system_root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let cmd = system_root.join("System32").join("cmd.exe");
        let pid = spawn_bypassing_ifeo(&cmd, &["/c".into(), "exit".into(), "0".into()])
            .expect("spawn_bypassing_ifeo should succeed on cmd.exe /c exit 0");
        assert!(pid > 0);
    }

    #[test]
    fn no_em_dash_in_sources() {
        assert!(!include_str!("lib.rs").contains('\u{2014}'));
        assert!(!include_str!("main.rs").contains('\u{2014}'));
    }
}
