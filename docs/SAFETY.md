# Safety

Replacing parts of Windows can leave a PC unusable if done carelessly. These rules are not optional.

## Rules

1. **No system file edits.** Never modify, replace or delete anything in `System32`, `WinSxS`, the
   Windows folder or other protected locations. Reforge only adds its own files and its own settings.
2. **Every hook is recorded and undoable.** Each registry value or setting Reforge changes is written
   to a manifest first (what it was before, what it is now). `reforge uninstall <component>` restores
   exactly that, and `reforge uninstall all` restores everything.
3. **Fall back to stock.** Components start through a small launcher. If the Reforge program is
   missing, fails to start, or crashes during the first seconds, the launcher opens the stock Windows
   one instead. A broken Reforge must never mean "Task Manager does nothing".
4. **Never remove the last way out.** Task Manager is the tool people reach for when something is
   wrong, so it is replaced only with the fallback in place. The shell (taskbar) is replaced last.
5. **Documented mechanisms only.** No injecting code into other programs, no patching Windows in
   memory, no kernel drivers. This also keeps game anti-cheat systems and security software calm.
   (Not yet checked against the games and security tools in use here. Test before enabling by default.)
6. **Per-user first.** Prefer settings that apply to one user over machine-wide ones. Machine-wide
   changes need administrator rights and get an extra confirmation.
7. **Detect drift.** Windows updates can undo a hook. `reforge status` must say which components are
   active, and whether Windows has silently put the stock one back.

## Manual recovery

The point of rule 3 is that you should never need this. It is still written down so it exists
before it is needed. This is filled in with the exact registry paths once each hook is built and
tested on a real machine:

- Boot to Safe Mode, or use Recovery Environment command prompt, and remove the Reforge entries.
- Each component's section in this file lists the exact entries it creates.

## How the tooling enforces this

- `reforge install <component>` prints the exact registry values it would write and does nothing
  else. Add `--apply` to act and `--confirm-real-registry` to touch the real registry. The Task Manager
  plan is still marked "not ready" and is blocked on the real registry.
- Before the first value is written, the old state of every value and every key that did not exist
  is saved to `%LOCALAPPDATA%\Reforge\manifest-<component>.json`. If a write fails halfway, the
  partial changes are rolled back and the manifest is removed.
- `reforge uninstall <component> --apply --confirm-real-registry` restores previous values in the
  real registry, deletes only keys it created, and leaves a key alone if something else has added a value.
- `reforge status <component>` reads the registry and reports installed, not installed, or changed
  by something else (drift).
- Measured on the real PC with a scratch key (`reforge selftest-registry`, 11 checks pass, nothing
  left behind) and with a full CLI install, refused second install and uninstall inside a scratch
  key. Host unit tests cover undo with pre-existing values, foreign keys added in between, drift
  and manifest round trips.

## File Explorer recovery

The installed tools are in `%LOCALAPPDATA%\Reforge\bin`. Run this PowerShell command to undo
the watcher's sign-in entry. `manifest-explorer-watch.json` records the previous value of
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run\ReforgeWatcher`.

```powershell
& "$env:LOCALAPPDATA\Reforge\bin\reforge.exe" uninstall explorer-watch --apply --confirm-real-registry
```

After uninstall, sign out to end the running watcher.

To also restore the folder and drive commands, run:

```powershell
& "$env:LOCALAPPDATA\Reforge\bin\reforge.exe" uninstall explorer --apply --confirm-real-registry
```

For temporary stock fallback, create an empty file named `disabled` in `%LOCALAPPDATA%\Reforge`.
The launcher and watcher both check that file when handling a new window.
