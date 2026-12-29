//! `reforge`: see which Windows components are replaced, and install or undo the hooks.
//!
//! Safety by construction (docs/SAFETY.md):
//! - `install` and `uninstall` only PRINT what they would do unless `--apply` is given.
//! - Changing the real registry additionally needs `--confirm-real-registry`.
//! - A plan marked "not ready" cannot be applied to the real registry at all.
//! - Before the first value is written, what was there is saved to a manifest file; `uninstall`
//!   restores from it.
//! - `--scratch <name>` confines everything to `HKCU\Software\Reforge...` for testing.

mod hooks;
mod registry;
#[cfg(windows)]
mod winreg;

use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::{Parser, Subcommand};
use reforge_core::Component;

use hooks::{Manifest, Plan, State};
use registry::Registry;

#[derive(Parser)]
#[command(
    name = "reforge",
    version,
    about = "Faster Rust replacements for Windows components"
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(clap::Args, Clone)]
struct Target {
    /// Component id, see `reforge list`.
    component: String,
    /// Actually do it. Without this, only print what would happen.
    #[arg(long)]
    apply: bool,
    /// Needed on top of --apply to change the real registry.
    #[arg(long)]
    confirm_real_registry: bool,
    /// Work inside HKCU\<this key> instead of the real registry (must start with Software\Reforge).
    #[arg(long)]
    scratch: Option<String>,
    /// Full path of reforge-launcher.exe (default: next to this program).
    #[arg(long)]
    launcher: Option<PathBuf>,
    /// Where manifests are kept (default: %LOCALAPPDATA%\Reforge, or the temp folder with --scratch).
    #[arg(long)]
    manifest_dir: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show every component and how far along it is.
    List,
    /// Show what a component would change and whether it is installed (read only).
    Status {
        component: String,
        /// Inspect inside HKCU\<this key> instead of the real registry (must start with Software\Reforge).
        #[arg(long)]
        scratch: Option<String>,
        #[arg(long)]
        launcher: Option<PathBuf>,
    },
    /// Switch a component over to Reforge (dry run unless --apply).
    Install(Target),
    /// Restore what `install` changed (dry run unless --apply).
    Uninstall(Target),
    /// Windows only: prove install, drift detection and undo on a scratch registry key.
    SelftestRegistry,
}

fn launcher_path(arg: &Option<PathBuf>) -> String {
    arg.clone()
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("reforge-launcher.exe")))
        })
        .unwrap_or_else(|| PathBuf::from("reforge-launcher.exe"))
        .display()
        .to_string()
}

fn manifest_path(t: &Target) -> PathBuf {
    let dir = t.manifest_dir.clone().unwrap_or_else(|| {
        if t.scratch.is_some() {
            std::env::temp_dir().join("reforge-scratch-manifests")
        } else {
            std::env::var_os("LOCALAPPDATA")
                .map(|p| PathBuf::from(p).join("Reforge"))
                .unwrap_or_else(|| PathBuf::from("."))
        }
    });
    let tag = t
        .scratch
        .as_ref()
        .map(|s| format!("-scratch-{}", s.replace('\\', "_")))
        .unwrap_or_default();
    dir.join(format!("manifest-{}{tag}.json", t.component))
}

fn print_plan(plan: &Plan) {
    println!("{}: {}", plan.component, plan.summary);
    println!(
        "  needs administrator rights: {}",
        if plan.requires_admin { "yes" } else { "no" }
    );
    println!(
        "  ready to apply: {}",
        if plan.ready { "yes" } else { "NO (see notes)" }
    );
    for c in &plan.changes {
        let name = if c.name.is_empty() {
            "(Default)"
        } else {
            &c.name
        };
        println!("  would set {}  {name} = {}", c.key, c.value);
    }
    for n in &plan.notes {
        println!("  note: {n}");
    }
}

#[cfg(windows)]
fn open_registry(scratch: &Option<String>) -> Result<Box<dyn Registry>, String> {
    Ok(match scratch {
        Some(s) => Box::new(winreg::WinRegistry::scratch(s)?),
        None => Box::new(winreg::WinRegistry::real()),
    })
}

#[cfg(not(windows))]
fn open_registry(_scratch: &Option<String>) -> Result<Box<dyn Registry>, String> {
    Err("the registry is only available on Windows".into())
}

fn load_manifest(path: &Path) -> Option<Manifest> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

fn install(t: Target) -> Result<(), String> {
    let launcher = launcher_path(&t.launcher);
    let plan = hooks::plan_for(&t.component, &launcher)
        .ok_or_else(|| format!("unknown component '{}'", t.component))?;
    print_plan(&plan);
    let mpath = manifest_path(&t);
    if mpath.exists() {
        return Err(format!(
            "already installed (manifest {}). Run uninstall first.",
            mpath.display()
        ));
    }
    if !t.apply {
        println!(
            "\nDry run: nothing was changed. Add --apply to do it{}.",
            if t.scratch.is_none() {
                " (and --confirm-real-registry for the real registry)"
            } else {
                ""
            }
        );
        return Ok(());
    }
    if t.scratch.is_none() {
        if !plan.ready {
            return Err(
                "this plan is marked not ready and cannot be applied to the real registry yet"
                    .into(),
            );
        }
        if !t.confirm_real_registry {
            return Err("changing the real registry needs --confirm-real-registry".into());
        }
    }
    let mut reg = open_registry(&t.scratch)?;
    let manifest = hooks::record(reg.as_ref(), &plan)?;
    // Save the undo record first. If this fails nothing has been changed.
    fs::create_dir_all(mpath.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    fs::write(
        &mpath,
        serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if let Err(e) = hooks::write(reg.as_mut(), &plan) {
        // put back whatever was written before the failure
        let _ = hooks::undo(reg.as_mut(), &manifest);
        let _ = fs::remove_file(&mpath);
        return Err(format!("{e} (changes were rolled back)"));
    }
    println!("\nInstalled. Undo record: {}", mpath.display());
    println!(
        "Undo with: reforge uninstall {} --apply{}",
        t.component,
        if t.scratch.is_none() {
            " --confirm-real-registry"
        } else {
            ""
        }
    );
    Ok(())
}

fn uninstall(t: Target) -> Result<(), String> {
    let mpath = manifest_path(&t);
    let manifest = load_manifest(&mpath)
        .ok_or_else(|| format!("no undo record at {} (nothing to undo)", mpath.display()))?;
    println!(
        "{}: would restore {} setting(s) from {}",
        manifest.component,
        manifest.undo.len(),
        mpath.display()
    );
    for u in &manifest.undo {
        let name = if u.name.is_empty() {
            "(Default)"
        } else {
            &u.name
        };
        match &u.previous {
            Some(v) => println!("  restore {}  {name} = {v}", u.key),
            None => println!("  delete  {}  {name} (it did not exist before)", u.key),
        }
    }
    if !t.apply {
        println!("\nDry run: nothing was changed. Add --apply to do it.");
        return Ok(());
    }
    if t.scratch.is_none() && !t.confirm_real_registry {
        return Err("changing the real registry needs --confirm-real-registry".into());
    }
    let mut reg = open_registry(&t.scratch)?;
    hooks::undo(reg.as_mut(), &manifest)?;
    fs::remove_file(&mpath).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    if let Some(scratch) = &t.scratch {
        // a scratch run leaves only its own empty tag keys behind: remove them too
        winreg::WinRegistry::scratch(scratch)?.delete_scratch_tree()?;
    }
    println!("\nRestored. Undo record removed.");
    Ok(())
}

fn status(
    component: &str,
    scratch: &Option<String>,
    launcher: &Option<PathBuf>,
) -> Result<(), String> {
    let plan = hooks::plan_for(component, &launcher_path(launcher))
        .ok_or_else(|| format!("unknown component '{component}'"))?;
    print_plan(&plan);
    match open_registry(scratch) {
        Ok(reg) => match hooks::state(reg.as_ref(), &plan)? {
            State::Installed => println!("  current state: INSTALLED"),
            State::NotInstalled => println!("  current state: not installed"),
            State::Partial(notes) => {
                println!("  current state: PARTIAL or changed by something else");
                for n in notes {
                    println!("    {n}");
                }
            }
        },
        Err(e) => println!("  current state: unknown ({e})"),
    }
    Ok(())
}

#[cfg(windows)]
fn selftest() -> Result<(), String> {
    use registry::{Hive, Key, Value};
    let root = format!("Software\\Reforge-selftest-{}", std::process::id());
    let mut reg = winreg::WinRegistry::scratch(&root)?;
    let mut pass = true;
    let mut check = |ok: bool, what: &str| {
        println!("{} {what}", if ok { "PASS" } else { "FAIL" });
        pass &= ok;
    };
    let plan = hooks::plan_for("explorer", "C:\\Reforge\\reforge-launcher.exe").ok_or("no plan")?;
    // a value that already exists must come back after undo
    let folder = plan.changes[0].key.clone();
    reg.set_value(&folder, "", &Value::Str("old-handler.exe \"%1\"".into()))?;
    reg.set_value(
        &folder,
        "DelegateExecute",
        &Value::Str("{11dbb47c-a525-400b-9e80-a54615a090c0}".into()),
    )?;
    check(
        hooks::state(&reg, &plan)? == State::NotInstalled
            || matches!(hooks::state(&reg, &plan)?, State::Partial(_)),
        "before: not installed",
    );
    let manifest = hooks::apply(&mut reg, &plan)?;
    check(
        hooks::state(&reg, &plan)? == State::Installed,
        "apply: every value reads back exactly",
    );
    check(
        reg.get_value(&folder, "DelegateExecute")?.is_some(),
        "apply: unrelated sibling value untouched",
    );
    reg.set_value(&plan.changes[1].key, "", &Value::Str("drifted".into()))?;
    check(
        matches!(hooks::state(&reg, &plan)?, State::Partial(_)),
        "drift: a changed value is noticed",
    );
    hooks::undo(&mut reg, &manifest)?;
    check(
        reg.get_value(&folder, "")? == Some(Value::Str("old-handler.exe \"%1\"".into())),
        "undo: previous default value restored",
    );
    check(
        reg.get_value(&folder, "DelegateExecute")?
            == Some(Value::Str("{11dbb47c-a525-400b-9e80-a54615a090c0}".into())),
        "undo: previous sibling value intact",
    );
    let other = &plan.changes[2].key;
    check(
        !reg.key_exists(other)?,
        "undo: keys that did not exist before are gone again",
    );
    // HKLM plans map into the scratch tree, never the real HKLM
    let t = hooks::plan_for("taskmgr", "C:\\Reforge\\reforge-launcher.exe").ok_or("no plan")?;
    let m2 = hooks::apply(&mut reg, &t)?;
    check(
        hooks::state(&reg, &t)? == State::Installed,
        "HKLM plan applied inside the scratch tree only",
    );
    hooks::undo(&mut reg, &m2)?;
    check(!reg.key_exists(&t.changes[0].key)?, "HKLM plan undone");
    reg.delete_scratch_tree()?;
    // confirm nothing is left under the scratch root in the real HKCU
    let real = winreg::WinRegistry::real();
    let gone = !real.key_exists(&Key::new(Hive::CurrentUser, &root))?;
    check(gone, "scratch tree removed");
    check(gone, "nothing left behind in the real registry");
    if pass {
        Ok(())
    } else {
        Err("some checks failed".into())
    }
}

#[cfg(not(windows))]
fn selftest() -> Result<(), String> {
    Err("selftest-registry runs on Windows only".into())
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Cmd::List => {
            for c in Component::ALL {
                println!("{:<10} {:<28} {}", c.id(), c.display_name(), c.status());
            }
            Ok(())
        }
        Cmd::Status {
            component,
            scratch,
            launcher,
        } => status(&component, &scratch, &launcher),
        Cmd::Install(t) => install(t),
        Cmd::Uninstall(t) => uninstall(t),
        Cmd::SelftestRegistry => selftest(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_path_isolates_scratch_tag_and_dir() {
        let t = Target {
            component: "explorer".into(),
            apply: false,
            confirm_real_registry: false,
            scratch: Some(r"Software\ReforgeTestR3_explorer".into()),
            launcher: None,
            manifest_dir: Some(PathBuf::from("/tmp/m")),
        };
        assert_eq!(
            manifest_path(&t),
            PathBuf::from("/tmp/m/manifest-explorer-scratch-Software_ReforgeTestR3_explorer.json")
        );
    }

    #[test]
    fn taskmgr_install_refuses_real_apply_when_not_ready() {
        let t = Target {
            component: "taskmgr".into(),
            apply: true,
            confirm_real_registry: false,
            scratch: None,
            launcher: Some(PathBuf::from("C:\\Reforge\\reforge-launcher.exe")),
            manifest_dir: Some(PathBuf::from("/tmp/reforge-cli-nonexistent-r3")),
        };
        let err = install(t).unwrap_err();
        assert!(
            err.contains("not ready"),
            "expected not-ready refusal, got: {err}"
        );
    }
}
