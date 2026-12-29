# Foundation: what every Reforge program shares

Open question from 2026-12-21: the next programs (image viewer, video player, Task Manager, taskbar, Quick Settings, maybe a quicker command shell) are not decided yet. Is there something all of them need that can be built first, so the choice does not matter yet?

Yes. Reading through the code, seven things repeat in every program. All seven now live in shared crates, so the next program does not have to copy boilerplate out of the Explorer.

| # | Shared thing | Where it lives | State |
|---|---|---|---|
| 1 | **Drawing**: one memory bitmap per window, text that matches Windows pixel for pixel, measured dark colours | `reforge-ui` (1,700 lines) | existed |
| 2 | **Building blocks**: the dark Fluent menu with its measured geometry, scrollbars, check boxes, row density, icon sets, rounded corners and hover drawing, tooltips, the Fluent icon font helper | `reforge-kit` | **moved out of the Explorer on 2026-12-21** |
| 3 | **Windows glue**: window frame (dark title bar, Mica, rounded corners), popups, folder watching, registry preferences | `reforge-win` (6,200 lines) | existed |
| 4 | **Safe replacement**: a launcher that starts the stock program if ours fails, hooks that can be undone exactly, a dry run first | `reforge-launcher`, `reforge-cli`, `docs/SAFETY.md` | existed, proven on the Explorer |
| 5 | **Data from Windows**: shell items, thumbnails, search, file operations, process list | `reforge-shell` (10,800 lines), `reforge-procs` | existed |
| 6 | **Proof against stock**: hidden-desktop comparison with pixel counts, benchmarks, the no-sound and no-focus rules | `reforge-bench` | existed |
| 7 | **Program skeleton**: shared window loop (`AppWindow`), single-instance handoff (`WM_COPYDATA`), locked atomic JSON settings and monitor clamping, UI Automation provider scaffolding, generic zero-allocation hover animation engine, dwell tooltips | `reforge-kit` (`app`, `single`, `settings`, `uia`, `hover`, `tooltip`) | **extracted and verified on 2026-12-21** |

## What each candidate program takes from it

| Program | Uses | Needs on top |
|---|---|---|
| Image viewer | 1, 2, 3, 4 (file type handler with fallback), 5 (fast decode and thumbnails, already there) | zoom and pan, next and previous image, the image's own metadata |
| Video player | 1, 2, 3, 4 | decoding, rendering and audio output: new and the largest unknown |
| Task Manager | 1, 2, 3, 4 (a `taskmgr.exe` hook), 5 (`reforge-procs`: 334 processes in 1.8 ms) | the window itself, GPU and per-process network numbers, a reference capture of stock |
| Taskbar | 1, 3, 4 (shell setting, the riskiest hook) | tray, window buttons, jump lists: not ordinary windows |
| Quick Settings flyout | 1, 2 (the menu look), 3 (popup anchored to the tray) | toggles for network, Bluetooth, volume, brightness through system APIs |
| Quicker commands | 4, 5 | see below |

So the common base is items 1 to 7, and all seven are now in place.

## Proof that items 2 and 7 stand on their own

`apps/gallery` (`reforge-gallery`) is a window built only on `reforge-kit`, with no Explorer code and no hand-written Win32 window loop. `reforge-gallery --selftest` passes twice on the PC and proves all eight pieces end to end:

- window loop paint (`760x480` bitmap: background, DirectWrite text, check boxes)
- row density switch (`28 px` normal, `21 px` compact)
- dark Fluent menu offscreen render (`240x103`, surface `#2c2c2c`)
- generic hover fade (`#202020 -> #343434`, alpha settles to `1.00`, 60 Hz timer stops at idle)
- dark Fluent dwell tooltip (`317x32` passive popup)
- UI Automation provider (`WM_GETOBJECT` returns a live COM provider exposing 3 check boxes)
- real cross-process single-instance handoff (`WM_COPYDATA`, child exits 0 in ~17 to 23 ms)
- locked atomic JSON settings persistence (`WindowRect` and state saved and reloaded)

The Explorer was rewired onto `reforge-kit` for `hover`, `single`, `settings`, `uia` and `tooltip` with no behaviour change: its warm list pane parity against the reference screenshot stays at 1 differing pixel (excluding the 7 known `.ps1` drift rows), all 13 Windows self-test suites pass on the PC, and 330 host tests pass.

## "Commands are slow sometimes": what was measured (PC, 2026-12-21, Defender on)

Starting a program (median of 11 runs, hidden, no window):

| Program | Time |
|---|---|
| a minimal Rust program (`reforge.exe --help`) | 25 ms (the floor on this PC) |
| `cmd /c exit`, `whoami` | 33 ms, 31 ms |
| `ipconfig /all`, `git --version` | 46 ms, 73 ms |
| `where.exe` | 105 ms |
| `tasklist.exe` | 178 ms |
| Windows PowerShell 5.1 (no profile) | 238 ms |
| PowerShell 7 (no profile) | 354 ms |
| a program run for the first time after it was built | about 110 ms extra, once (Defender scans it) |

No profile scripts exist on the PC, so PowerShell's cost is its own start-up.

Inside an open PowerShell (median, first run in brackets):

| Command | Time |
|---|---|
| `Get-Process` | 5 ms |
| `Get-ChildItem C:\Windows\System32` | 75 ms |
| `Get-CimInstance Win32_Process` | 181 ms (246) |
| `Get-Service` | 407 ms (782) |
| `tasklist.exe` | 439 ms (481) |
| `Get-Content` of a 10 MB file | 689 ms (2,907) |
| `Get-NetAdapter` | 46 ms (**2,131**) |

Reforge's own process list reads all 334 processes in 1.8 ms, and a small native program starts in 25 ms. So the slow cases are the built-in tools (`tasklist`, `Get-Service`, `Get-Content` on big files, the first `Get-NetAdapter`) and PowerShell's own start-up, not the idea of a shell. Options, none started yet: fast native versions of the commands used most, a warm command host that answers without starting a process, or both. Which commands feel slow in practice is the missing piece.

## Order if work continues

1. All seven foundation items are done. Pick the first real program on top of `reforge-kit`: Task Manager is the cheapest (data layer and launcher pattern exist); the image viewer second; the video player and the shell surfaces last.
2. Only then decide about a resident helper or fast commands, with the slow commands in hand.
