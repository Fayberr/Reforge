//! The settings Reforge would change to take over a Windows component, and the undo records.
//!
//! Nothing here is applied unless the caller asks, and `apply` records what was there before so
//! `undo` can put it back exactly (docs/SAFETY.md rules 2 and 6).

use serde::{Deserialize, Serialize};

use crate::registry::{Error, Hive, Key, Registry, Value};

/// One setting to write.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub key: Key,
    /// `""` is the key's default value.
    pub name: String,
    pub value: Value,
}

/// What a component takes over and how.
#[derive(Clone, Debug)]
pub struct Plan {
    pub component: &'static str,
    pub summary: &'static str,
    pub changes: Vec<Change>,
    pub requires_admin: bool,
    /// False while the mechanism is unproven or the fallback is not safe yet. `install --apply`
    /// refuses an unready plan.
    pub ready: bool,
    pub notes: Vec<&'static str>,
}

const OPEN_COMMAND: &str = "shell\\open\\command";

/// The plan for a component. `launcher` is the full path of `reforge-launcher.exe`.
pub fn plan_for(component: &str, launcher: &str) -> Option<Plan> {
    match component {
        "explorer" => {
            let command = format!("\"{launcher}\" explorer \"%1\"");
            let mut changes: Vec<Change> = ["Folder", "Directory", "Drive"]
                .into_iter()
                .map(|class| Change {
                    key: Key::new(
                        Hive::CurrentUser,
                        &format!("Software\\Classes\\{class}\\{OPEN_COMMAND}"),
                    ),
                    name: String::new(),
                    value: Value::Str(command.clone()),
                })
                .collect();
            // The machine-wide `Folder\shell\open\command` carries a DelegateExecute value and the
            // merged view keeps it next to our command, so Windows would still use the stock
            // handler for a plain folder open (found on the real PC, 2026-12-19: only an explicit
            // `open` verb reached us). An empty per-user value of the same name masks it.
            changes.push(Change {
                key: Key::new(
                    Hive::CurrentUser,
                    &format!("Software\\Classes\\Folder\\{OPEN_COMMAND}"),
                ),
                name: "DelegateExecute".into(),
                value: Value::Str(String::new()),
            });
            Some(Plan {
                component: "explorer",
                summary: "Open folders and drives (from other programs, shortcuts and the Run box) with Reforge Explorer",
                changes,
                requires_admin: false,
                ready: true,
                notes: vec![
                    "Per user (HKCU), no administrator rights. The machine-wide DelegateExecute value on Folder\\shell\\open\\command still shows through the merged view, so the plan masks it with an empty per-user value of the same name.",
                    "Allowed for the real registry on explicit user approval. If Reforge Explorer is missing or fails within the grace period the launcher asks the shell to open the folder with the `explore` then `opennewwindow` verbs, which this plan never overrides, so it cannot loop back into the hook.",
                    "Win+E, the taskbar's File Explorer button and `explorer.exe /select,...` use the separate `explorer-watch` plan.",
                    "Undo: `reforge uninstall explorer --apply` restores the previous values or deletes the keys this created.",
                ],
            })
        }
        "explorer-watch" => {
            // The watcher sits next to the launcher; derive its path from the launcher's.
            let watcher = launcher.rsplit_once(['\\', '/']).map_or_else(
                || "reforge-watcher.exe".to_string(),
                |(dir, _)| format!("{dir}\\reforge-watcher.exe"),
            );
            Some(Plan {
                component: "explorer-watch",
                summary: "Replace stock File Explorer windows opened by Win+E, the taskbar button and `explorer /select` with Reforge Explorer",
                changes: vec![Change {
                    key: Key::new(
                        Hive::CurrentUser,
                        "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                    ),
                    name: "ReforgeWatcher".to_string(),
                    value: Value::Str(format!("\"{watcher}\"")),
                }],
                requires_admin: false,
                ready: true,
                notes: vec![
                    "Per user (HKCU Run), no administrator rights. Starts a small background program at sign-in; it also needs the folder hook (`explorer`) to be installed for the launcher fallback to make sense.",
                    "It hides a stock Explorer window the moment it appears, starts Reforge Explorer at the same folder (selecting the same item) through the launcher, and closes the stock window only when that worked. Anything it cannot handle (Control Panel, network, libraries) or any failure shows the stock window again.",
                    "Stock windows the launcher opens as its own fallback are left alone for 15 seconds, so a broken Reforge cannot loop.",
                    "Kill switch: create `%LOCALAPPDATA%\\Reforge\\disabled` (also disables redirection by the launcher). Undo: `reforge uninstall explorer-watch --apply --confirm-real-registry`, then end `reforge-watcher.exe` or sign out.",
                    "Log: `%LOCALAPPDATA%\\Reforge\\watcher.log`.",
                ],
            })
        }
        "photos" => {
            let command = format!("\"{launcher}\" photos \"%1\"");
            let mut changes = vec![
                Change {
                    key: Key::new(Hive::CurrentUser, "Software\\Classes\\Reforge.Photos"),
                    name: String::new(),
                    value: Value::Str("Reforge Photos".into()),
                },
                Change {
                    key: Key::new(
                        Hive::CurrentUser,
                        &format!("Software\\Classes\\Reforge.Photos\\{OPEN_COMMAND}"),
                    ),
                    name: String::new(),
                    value: Value::Str(command.clone()),
                },
                Change {
                    key: Key::new(
                        Hive::CurrentUser,
                        &format!(
                            "Software\\Classes\\Applications\\reforge-photos.exe\\{OPEN_COMMAND}"
                        ),
                    ),
                    name: String::new(),
                    value: Value::Str(command),
                },
            ];
            for ext in [
                ".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif", ".ico", ".tif", ".tiff",
            ] {
                changes.push(Change {
                    key: Key::new(
                        Hive::CurrentUser,
                        &format!("Software\\Classes\\{ext}\\OpenWithProgids"),
                    ),
                    name: "Reforge.Photos".into(),
                    value: Value::Str(String::new()),
                });
            }
            Some(Plan {
                component: "photos",
                summary: "Register Reforge Photos in per-user Open With and Default Apps for common image types",
                changes,
                requires_admin: false,
                ready: true,
                notes: vec![
                    "100% per user (HKCU), no administrator rights required.",
                    "Never touches UserChoice hashes: it only adds the Reforge.Photos ProgId and OpenWithProgids entries.",
                    "Makes Reforge Photos selectable in Windows \"Öffnen mit\" and Default Apps, with automatic launcher fallback to stock Photos.",
                    "Undo: `reforge uninstall photos --apply` restores previous values or deletes only the keys this created.",
                ],
            })
        }
        "player" => {
            let command = format!("\"{launcher}\" player \"%1\"");
            let mut changes = vec![
                Change {
                    key: Key::new(Hive::CurrentUser, "Software\\Classes\\Reforge.Player"),
                    name: String::new(),
                    value: Value::Str("Reforge Video Player".into()),
                },
                Change {
                    key: Key::new(
                        Hive::CurrentUser,
                        &format!("Software\\Classes\\Reforge.Player\\{OPEN_COMMAND}"),
                    ),
                    name: String::new(),
                    value: Value::Str(command.clone()),
                },
                Change {
                    key: Key::new(
                        Hive::CurrentUser,
                        &format!(
                            "Software\\Classes\\Applications\\reforge-player.exe\\{OPEN_COMMAND}"
                        ),
                    ),
                    name: String::new(),
                    value: Value::Str(command),
                },
            ];
            for ext in [".mp4", ".mkv", ".mov", ".webm", ".avi", ".wmv", ".m4v"] {
                changes.push(Change {
                    key: Key::new(
                        Hive::CurrentUser,
                        &format!("Software\\Classes\\{ext}\\OpenWithProgids"),
                    ),
                    name: "Reforge.Player".into(),
                    value: Value::Str(String::new()),
                });
            }
            Some(Plan {
                component: "player",
                summary: "Register Reforge Video Player in per-user Open With and Default Apps for common video types",
                changes,
                requires_admin: false,
                ready: true,
                notes: vec![
                    "100% per user (HKCU), no administrator rights required.",
                    "Never touches UserChoice hashes: it only adds the Reforge.Player ProgId and OpenWithProgids entries.",
                    "Makes Reforge Video Player selectable in Windows \"Öffnen mit\" and Default Apps, with automatic launcher fallback to stock video playback.",
                    "Undo: `reforge uninstall player --apply` restores previous values or deletes only the keys this created.",
                ],
            })
        }
        "taskmgr" => Some(Plan {
            component: "taskmgr",
            summary: "Open Reforge Task Manager instead of Taskmgr.exe (Image File Execution Options)",
            changes: vec![Change {
                key: Key::new(
                    Hive::LocalMachine,
                    "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Image File Execution Options\\taskmgr.exe",
                ),
                name: "Debugger".to_string(),
                value: Value::Str(format!("\"{launcher}\" taskmgr")),
            }],
            requires_admin: true,
            ready: false,
            notes: vec![
                "Machine-wide (HKLM), needs administrator rights.",
                "`reforge-taskmgr.exe` now exists with all 7 tabs live, and `reforge-launcher` implements the `DEBUG_ONLY_THIS_PROCESS` + `DebugActiveProcessStop` IFEO loop-bypass fallback.",
                "NOT READY: kept disabled (`ready: false`) until the user explicitly approves testing an HKLM Image File Execution Options hook.",
            ],
        }),
        _ => None,
    }
}

/// What to put back for one change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Undo {
    pub key: Key,
    pub name: String,
    /// The value before we wrote ours, or None if there was none.
    pub previous: Option<Value>,
    /// Keys that did not exist before and were created for this change, shallowest first.
    pub created_keys: Vec<Key>,
}

/// Everything needed to reverse an install, saved on disk before the first change is made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub component: String,
    pub undo: Vec<Undo>,
}

/// Write the plan. Returns the manifest, which the caller must save BEFORE calling `apply` for
/// real use (use `record` first, persist it, then `write`). `apply` does both for tests.
pub fn record(reg: &dyn Registry, plan: &Plan) -> Result<Manifest, Error> {
    let mut undo = Vec::new();
    for c in &plan.changes {
        let created_keys = c
            .key
            .ancestry()
            .into_iter()
            .filter(|k| !reg.key_exists(k).unwrap_or(true))
            .collect();
        undo.push(Undo {
            key: c.key.clone(),
            name: c.name.clone(),
            previous: reg.get_value(&c.key, &c.name)?,
            created_keys,
        });
    }
    Ok(Manifest {
        component: plan.component.to_string(),
        undo,
    })
}

/// Write the plan's values.
pub fn write(reg: &mut dyn Registry, plan: &Plan) -> Result<(), Error> {
    for c in &plan.changes {
        reg.set_value(&c.key, &c.name, &c.value)?;
    }
    Ok(())
}

/// Record, then write. The manifest is returned so the caller can store it. (The command line
/// records, saves, then writes in three steps; this one-step form is for the selftest and tests.)
#[cfg_attr(not(any(test, windows)), allow(dead_code))]
pub fn apply(reg: &mut dyn Registry, plan: &Plan) -> Result<Manifest, Error> {
    let m = record(reg, plan)?;
    write(reg, plan)?;
    Ok(m)
}

/// Put everything back, last change first.
pub fn undo(reg: &mut dyn Registry, manifest: &Manifest) -> Result<(), Error> {
    for u in manifest.undo.iter().rev() {
        match &u.previous {
            Some(v) => reg.set_value(&u.key, &u.name, v)?,
            None => reg.delete_value(&u.key, &u.name)?,
        }
        // Remove only keys we created, deepest first, and only if nothing else lives in them now.
        for k in u.created_keys.iter().rev() {
            reg.delete_key_if_empty(k)?;
        }
    }
    Ok(())
}

/// How the live registry compares with a plan.
#[derive(Debug, PartialEq, Eq)]
pub enum State {
    /// Every value is what the plan would write.
    Installed,
    /// None of the values exist.
    NotInstalled,
    /// Some exist or differ (Windows or another program changed something).
    Partial(Vec<String>),
}

pub fn state(reg: &dyn Registry, plan: &Plan) -> Result<State, Error> {
    let mut missing = 0;
    let mut notes = Vec::new();
    for c in &plan.changes {
        match reg.get_value(&c.key, &c.name)? {
            Some(v) if v == c.value => {}
            Some(v) => notes.push(format!("{} differs: {v}", c.key)),
            None => missing += 1,
        }
    }
    Ok(if notes.is_empty() && missing == 0 {
        State::Installed
    } else if notes.is_empty() && missing == plan.changes.len() {
        State::NotInstalled
    } else {
        if missing > 0 {
            notes.push(format!(
                "{missing} of {} values are missing",
                plan.changes.len()
            ));
        }
        State::Partial(notes)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_watch_plan_starts_the_watcher_next_to_the_launcher() {
        let plan = plan_for("explorer-watch", r"C:\Apps\Reforge\reforge-launcher.exe").unwrap();
        assert!(plan.ready && !plan.requires_admin);
        assert_eq!(plan.changes.len(), 1);
        let c = &plan.changes[0];
        assert_eq!(c.name, "ReforgeWatcher");
        assert_eq!(
            c.value,
            Value::Str(r#""C:\Apps\Reforge\reforge-watcher.exe""#.into())
        );
        // Only the per-user autostart key is touched.
        assert!(format!("{:?}", c.key).contains("CurrentVersion"));
        assert!(plan.notes.iter().any(|n| n.contains("Kill switch")));
    }
    use crate::registry::MemoryRegistry;

    const L: &str = "C:\\Reforge\\reforge-launcher.exe";

    #[test]
    fn apply_then_undo_restores_an_empty_registry_exactly() {
        let mut reg = MemoryRegistry::new();
        let before = reg.snapshot();
        let plan = plan_for("explorer", L).unwrap();
        let m = apply(&mut reg, &plan).unwrap();
        assert_eq!(state(&reg, &plan).unwrap(), State::Installed);
        undo(&mut reg, &m).unwrap();
        assert_eq!(reg.snapshot(), before, "undo must leave no key behind");
        assert_eq!(state(&reg, &plan).unwrap(), State::NotInstalled);
    }

    #[test]
    fn undo_restores_previous_values_and_keeps_keys_that_already_existed() {
        let mut reg = MemoryRegistry::new();
        let plan = plan_for("explorer", L).unwrap();
        let folder = plan.changes[0].key.clone();
        // the user already had their own handler, plus an unrelated sibling key
        reg.set_value(&folder, "", &Value::Str("old-handler.exe %1".into()))
            .unwrap();
        reg.set_value(&folder, "DelegateExecute", &Value::Str("{abc}".into()))
            .unwrap();
        reg.create_key(&Key::new(
            Hive::CurrentUser,
            "Software\\Classes\\Folder\\shell\\other",
        ))
        .unwrap();
        let before = reg.snapshot();
        let m = apply(&mut reg, &plan).unwrap();
        assert_ne!(reg.snapshot(), before);
        undo(&mut reg, &m).unwrap();
        assert_eq!(reg.snapshot(), before);
    }

    #[test]
    fn undo_does_not_delete_a_key_someone_else_added_in_the_meantime() {
        let mut reg = MemoryRegistry::new();
        let plan = plan_for("explorer", L).unwrap();
        let m = apply(&mut reg, &plan).unwrap();
        let foreign = Key::new(
            Hive::CurrentUser,
            "Software\\Classes\\Folder\\shell\\open\\ddeexec",
        );
        reg.set_value(&foreign, "", &Value::Str("x".into()))
            .unwrap();
        undo(&mut reg, &m).unwrap();
        assert_eq!(
            reg.get_value(&foreign, "").unwrap(),
            Some(Value::Str("x".into()))
        );
        // our own value is gone
        assert_eq!(reg.get_value(&plan.changes[0].key, "").unwrap(), None);
    }

    #[test]
    fn state_reports_drift() {
        let mut reg = MemoryRegistry::new();
        let plan = plan_for("explorer", L).unwrap();
        assert_eq!(state(&reg, &plan).unwrap(), State::NotInstalled);
        apply(&mut reg, &plan).unwrap();
        reg.set_value(
            &plan.changes[1].key,
            "",
            &Value::Str("something else".into()),
        )
        .unwrap();
        assert!(matches!(state(&reg, &plan).unwrap(), State::Partial(_)));
    }

    #[test]
    fn manifest_survives_a_round_trip_through_json() {
        let mut reg = MemoryRegistry::new();
        let plan = plan_for("explorer", L).unwrap();
        let m = apply(&mut reg, &plan).unwrap();
        let text = serde_json::to_string_pretty(&m).unwrap();
        let back: Manifest = serde_json::from_str(&text).unwrap();
        assert_eq!(back, m);
    }

    #[test]
    fn plans_are_honest_about_readiness_and_rights() {
        let e = plan_for("explorer", L).unwrap();
        assert!(!e.requires_admin);
        assert!(
            e.ready,
            "the folder hook was approved for the real registry"
        );
        assert!(e.changes.iter().all(|c| c.key.hive == Hive::CurrentUser));
        let p = plan_for("photos", L).unwrap();
        assert!(!p.requires_admin && p.ready);
        assert!(p.changes.iter().all(|c| c.key.hive == Hive::CurrentUser));
        let pl = plan_for("player", L).unwrap();
        assert!(!pl.requires_admin && pl.ready);
        assert!(pl.changes.iter().all(|c| c.key.hive == Hive::CurrentUser));
        let t = plan_for("taskmgr", L).unwrap();
        assert!(t.requires_admin && !t.ready);
        assert!(
            t.notes
                .iter()
                .any(|n| n.contains("DEBUG_ONLY_THIS_PROCESS"))
        );
        assert!(plan_for("nope", L).is_none());
    }

    #[test]
    fn photos_install_status_drift_and_exact_undo() {
        let mut reg = MemoryRegistry::new();
        // Pre-populate an unrelated sibling OpenWithProgids value that undo must preserve.
        let png_owp = Key::new(
            Hive::CurrentUser,
            "Software\\Classes\\.png\\OpenWithProgids",
        );
        reg.set_value(&png_owp, "Existing.Viewer", &Value::Str(String::new()))
            .unwrap();
        let before = reg.snapshot();

        let plan = plan_for("photos", L).unwrap();
        assert_eq!(plan.changes.len(), 3 + 9);
        assert_eq!(state(&reg, &plan).unwrap(), State::NotInstalled);

        let m = apply(&mut reg, &plan).unwrap();
        assert_eq!(state(&reg, &plan).unwrap(), State::Installed);
        assert_eq!(
            reg.get_value(
                &Key::new(Hive::CurrentUser, "Software\\Classes\\Reforge.Photos"),
                ""
            )
            .unwrap(),
            Some(Value::Str("Reforge Photos".into()))
        );
        assert_eq!(
            reg.get_value(
                &Key::new(
                    Hive::CurrentUser,
                    "Software\\Classes\\Applications\\reforge-photos.exe\\shell\\open\\command"
                ),
                ""
            )
            .unwrap(),
            Some(Value::Str(format!("\"{L}\" photos \"%1\"")))
        );

        // Simulate drift on one extension.
        reg.set_value(&png_owp, "Reforge.Photos", &Value::Str("hijacked".into()))
            .unwrap();
        assert!(matches!(state(&reg, &plan).unwrap(), State::Partial(_)));

        // Exact undo restores the pre-existing state and keeps the unrelated value.
        undo(&mut reg, &m).unwrap();
        assert_eq!(reg.snapshot(), before);
        assert_eq!(state(&reg, &plan).unwrap(), State::NotInstalled);
    }

    #[test]
    fn player_install_status_drift_and_exact_undo() {
        let mut reg = MemoryRegistry::new();
        let mp4_owp = Key::new(
            Hive::CurrentUser,
            "Software\\Classes\\.mp4\\OpenWithProgids",
        );
        reg.set_value(&mp4_owp, "Existing.Player", &Value::Str(String::new()))
            .unwrap();
        let before = reg.snapshot();

        let plan = plan_for("player", L).unwrap();
        assert_eq!(plan.changes.len(), 3 + 7);
        assert_eq!(state(&reg, &plan).unwrap(), State::NotInstalled);

        let m = apply(&mut reg, &plan).unwrap();
        assert_eq!(state(&reg, &plan).unwrap(), State::Installed);
        assert_eq!(
            reg.get_value(
                &Key::new(Hive::CurrentUser, "Software\\Classes\\Reforge.Player"),
                ""
            )
            .unwrap(),
            Some(Value::Str("Reforge Video Player".into()))
        );
        assert_eq!(
            reg.get_value(
                &Key::new(
                    Hive::CurrentUser,
                    "Software\\Classes\\Applications\\reforge-player.exe\\shell\\open\\command"
                ),
                ""
            )
            .unwrap(),
            Some(Value::Str(format!("\"{L}\" player \"%1\"")))
        );

        // Simulate drift by deleting one OpenWithProgids value.
        reg.delete_value(&mp4_owp, "Reforge.Player").unwrap();
        assert!(matches!(state(&reg, &plan).unwrap(), State::Partial(_)));

        // Exact undo restores everything and leaves no Reforge keys behind.
        undo(&mut reg, &m).unwrap();
        assert_eq!(reg.snapshot(), before);
        assert_eq!(state(&reg, &plan).unwrap(), State::NotInstalled);
    }

    #[test]
    fn no_em_dash_in_sources() {
        assert!(!include_str!("hooks.rs").contains('\u{2014}'));
        assert!(!include_str!("registry.rs").contains('\u{2014}'));
    }
}
