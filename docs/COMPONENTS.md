# Components

This document outlines what Reforge plans to replace, in build order, and how each replacement would plug in.

**Read this first:** the "how it plugs in" column comes from general knowledge of how Windows works, not from testing on a real Windows 11 build here. Each mechanism needs a small proof (a spike) before we build on it. Spike results get written back into this file.

| # | Component | Stock program | How a replacement could plug in | Difficulty | Status |
|---|-----------|---------------|---------------------------------|------------|--------|
| 1 | Task Manager | `Taskmgr.exe` | An Image File Execution Options "Debugger" entry for `taskmgr.exe`, which is how Process Explorer's "Replace Task Manager" works. Goes through a small launcher (`Stock::BypassIfeo`) that falls back to the stock one. | Medium | installed (all 7 tabs, custom title bar; IFEO hook off) |
| 2 | File Explorer (folder windows) | `explorer.exe` | Registry verbs that decide what opens a folder or drive, plus a hook for Win+E. Cannot replace the file open/save dialogs used inside other apps. | High | installed (folder hook + watcher active) |
| 3 | Taskbar and system tray | `explorer.exe` (the shell) | Replacing the whole shell through the per-user Winlogon "Shell" setting. We would have to provide the tray, window buttons, jump lists and thumbnails ourselves. | Very high | planned |
| 4 | Taskbar menus and flyouts | Start, Search, Quick Settings, Notification Center, calendar (separate host programs on Windows 11) | Standalone flyouts first (no shell replacement); Quick Settings (`reforge-quicksettings.exe`) runs as a borderless bottom-right popup using live Audio/Network/Bluetooth/DDC-CI/Power/Display APIs. | Very high | Quick Settings installed (standalone); Start/Search/Notifications planned |
| 5 | Image viewer (Photos) | the Photos app (`Microsoft.Windows.Photos`) | Registered as the handler for picture types per user (`HKCU` `OpenWithProgids` + `Applications`), with the stock app as fallback. Reuses Reforge's decoders (`fast_decode`, WIC) and thumbnail cache so opening is instant. | Medium | installed (custom title bar; hook ready, off) |
| 6 | Video player | the Media Player app | Same per-user `HKCU` handler registration for video types. Built directly on Windows Media Foundation (`IMFSourceReader`, zero external DLLs) and shared-mode WASAPI audio. | High | installed (custom title bar; hook ready, off) |
| 7 | Faster commands | `cmd.exe`, PowerShell, Windows Terminal | Single native Rust CLI (`apps/rf`, `rf.exe`, `634 KB`) replacing slow built-ins (`ps`, `svc`, `net`, `ls`, `cat`, `which`, `find`, `grep`, `du`, `kill`) with zero PowerShell startup. | Medium | installed (`rf.exe`, 3.7x to 960x faster vs cold stock) |

## Notes per component

### 1. Task Manager

The easiest first target: one window, one launch path, well understood.
Parity is mostly about data, so it needs the same numbers as the stock one: per-process CPU, memory,
disk, network and GPU, plus the Performance, App history, Startup, Users, Details and Services tabs.
Open question: which Windows APIs give GPU and per-process network numbers cheaply.

Progress (2026-12-21 to 2026-12-22):
- **Reference captures:** 10 real hidden-desktop captures of dark German Windows 11 26H2 Task
  Manager from local Task Manager captures (`1264x792`: Processes x4, Details, Performance, Startup, Users,
  Services, App History), with measured colors, column widths, row heights, UIA trees and proof
  that stock's "Arbeitsspeicher" column displays `WorkingSetPrivate`.
- **Data layer (`crates/reforge-procs`):** single-syscall `NtQuerySystemInformation` snapshot
  including `working_set_private`, system CPU/RAM/uptime, per-process/system GPU % (`PDH` + `DXGI`),
  system Disk busy % / MB/s (`PDH`), system Network throughput (`GetIfTable2`), per-process TCP
  throughput (`GetExtendedTcpTable` + `GetPerTcpConnectionEStats`), real process user names
  (`LookupAccountSidW`) and `x86`/`x64` architecture (`IsWow64Process2`), visible-window
  classification, grouping, sorting, filtering, German formatters, history rings, Startup apps
  (`Run` + `StartupApproved` toggle + BIOS `FwPOSTTime`), Windows Services (`EnumServicesStatusExW`
  + `svchost -k` group parsing + `Start`/`Stop`/`Restart`), WTS User sessions, live session
  App-History accumulator, and safe process actions (`terminate_process`, `open_file_location`).
  34 host unit tests.
- **Window (`apps/taskmgr` on `reforge-kit`):** built on `reforge_kit::app::AppWindow` with all
  **7 of 7 tabs live**, matching the measured stock layouts:
  - **Prozesse:** live GPU/CPU/RAM/Disk/Net header totals, per-process GPU % and TCP MBit/s, real
    16x16 app icons, sortable columns, expandable process groups, search filter, and measured
    heatmap shading (`#11243E` / `#08336E`).
  - **Leistung:** 5 live selector cards (`CPU`, `Arbeitsspeicher`, `Datenträger`, `Netzwerk`,
    `GPU 0`), 60 s area charts and live system counters.
  - **App-Verlauf:** live session CPU-time and network accumulator per app with real icons,
    sortable columns, `#11243E` heatmap, and working `Auslastungsverlauf löschen` reset link.
  - **Autostart von Apps:** 18 live registry entries with real 16x16 icons, publishers,
    `Aktiviert`/`Deaktiviert` status, `Letzte BIOS-Zeit` banner (`9.3 Sekunden`), and interactive
    `Aktivieren`/`Deaktivieren` buttons and context menu.
  - **Benutzer:** live WTS sessions with expandable per-user process lists and heatmap shading.
  - **Details:** exact 8 stock columns with real account names (`user`, `SYSTEM`, `Lokaler Dienst`),
    `x64`/`x86`, `WorkingSetPrivate` in `K`, image-name sort and PE descriptions.
  - **Dienste:** all 320 live Windows services with PIDs, descriptions, `Wird ausgeführt`/`Beendet`,
    parsed `svchost` groups (231 grouped), `Starten`/`Beenden`/`Neu starten` controls, and
    `Dienste öffnen`.
  - Plus hover fades (0.00% idle CPU), dark Fluent context menus, UIA provider, single-instance
    handoff (21 ms) and `taskmgr.json` settings persistence. All 14 hidden-desktop self-test checks
    pass twice (`--selftest`).
- **Head-to-head vs stock `Taskmgr.exe` (full 7-tab build, hidden desktop, n=5 interleaved, active
  gaming load, 437 procs):** window visible **217.2 vs 1,282.7 ms (5.9x)**, first painted frame
  **373.3 vs 1,783.7 ms (4.8x)**, settled `WorkingSetPrivate` **18.06 vs 54.68 MB (3.0x)**,
  `WorkingSet64` **44.55 vs 160.45 MB (3.6x)**, `PrivateMemorySize64` **21.73 vs 115.17 MB (5.3x)**,
  handles **395 vs 1,274 (3.2x)**. (Idle-PC v1 baseline before PDH/DXGI was 127.1 vs 659.8 ms and
  9.89 vs 80.80 MB.)
- **Custom Windows 11 title bar & launcher fallback (2026-12-22):** `reforge-kit::app` gained
  borderless Mica custom title bars (`WM_NCCALCSIZE`, `WM_NCHITTEST` `HTCAPTION`/`HTMINBUTTON`/
  `HTMAXBUTTON`/`HTCLOSE`, hover states, caption buttons). Task Manager's top `52 px` strip now
  matches the dark Task Manager reference (0 px error on title, search, max and close
  bounding boxes; 1 px on minimize; 15/15 `--selftest` checks pass twice). `reforge-launcher` now
  supports `taskmgr` with `Stock::BypassIfeo` (`DEBUG_ONLY_THIS_PROCESS` + `DebugActiveProcessStop`)
  verified on Windows 11; `reforge-taskmgr.exe` (GUI) is installed in `%LOCALAPPDATA%\Reforge\bin\`,
  while the HKLM IFEO hook stays `ready: false` pending explicit admin approval.
- **Stock-parity overhaul v2 (2026-12-22):** fixed the cross-suite `#404040` real-desktop
  title-bar stripe (`reforge_win::frame::configure_opaque_dark` in `reforge-kit::app`), hid the
  search box on `Leistung` and `Einstellungen` (cutting `Leistung` titlebar `gt8` diff from
  **`21.79%` to `1.01%`**), fixed `#4CC2FF` nav pill to exact `14 px`, added `...` overflow menus +
  Fluent glyphs on all 7 tabs, added `Effizienzmodus` + `#6CCB5F` leaf badge + `(32 Bit)` suffix on
  `Prozesse`, overhauled `Leistung` with per-disk NVMe cards (`Datenträger 0 (C:)`,
  `Datenträger 1 (X:)`), mini sparklines, live CPU GHz (`3,20 GHz`), NVML GPU temp (`65 °C`),
  `Speicherzusammensetzung` stacked bar + SMBIOS Type 17 (`64,0 GB DDR4`, `3200 MT/s`, `4 von 4`,
  `DIMM`, `93,7 MB`), fixed locale-order `Details` sort + `Angehalten` suspended detection +
  `Priorität festlegen` submenu, added `Startauswirkungen` + Startup folder scan, blank active
  `Benutzer` status, and implemented a real 3-card `Einstellungen` page. All 16 `--selftest`
  checks pass twice; updated GUI `reforge-taskmgr.exe` installed.
- **Final 1:1 parity pass v3 (2026-12-23, `local experiment notes`):**
  titlebar `gt8` dropped to **`0.46%`** on `Prozesse` (`search_box = 0.01%`, `MAE 0.02`) and
  **`0.97%`** on `Leistung`, full `Leistung` `gt8` dropped to **`7.76%`** (`MAE 4.43`) with
  `4 Minuten` default window, exact sparkline row alignment, live 8c/16t CPU + virtualization +
  dedicated/shared GPU VRAM, draggable column-width resizing, `Ressourcenwerte` (`Werte` /
  `Prozentsätze`), CPU Affinity (`SetProcessAffinityMask`) + `Eigenschaften` + `Online suchen`,
  UWP `App-Verlauf` filter (`GetPackageFullName`), `Dienste` -> `Details` scroll jump, and
  `GetUserNameExW` display name. `22/22` `--selftest` x2.
- **Iterative diff-heatmap loop (2026-12-23, `local experiment notes`):**
  `nav_0_240` `gt8` dropped `1.80%..1.86% ->` **`0.47%..0.53%`** across all 7 tabs, `cmdbar_53_101`
  `gt8` dropped `2.49%..7.07% ->` **`0.41%..1.59%`** (`4.4x..6.7x` lower), `users` full `MAE` `0.99`,
  `performance` full `MAE` `3.98`. Round 2
  pushed active `titlebar` `0.97% ->` **`0.12%`** (`8.0x` drop), `nav_0_240` `0.51% ->` **`0.30%`**,
  and `cmdbar` to **`0.40%..0.58%`**. Round 3 pushed
  active `titlebar` to **`0.10%` (`67 px`)**, `nav_0_240` to **`0.04%` (`65 px`)**, and `cmdbar` to
  **`0.02%..0.03%` (`10..14 px`)** across all 7 tabs, added GDI ClearType text on `Leistung` and
  tables, header focus borders, and proportional `800x600` column scaling. `24/24` `--selftest` x2.
  Round 5
  verified `0 px` `Leistung` gridlines/labels/card borders, cut `startup`/`users`/`apphistory` headers
  by `35%..81%`, and verified real-desktop DWM/maximized composition (`24/24` `--selftest` x2).
- **Still open:** real-desktop interactive test, IPv6/UDP per-process network (TCP IPv4 works when
  elevated), higher heatmap bucket captures, and enabling the HKLM IFEO hook with approval.

### 2. File Explorer

This is where most of the felt slowness is, and by far the largest job. Things that make "same as Explorer"
big: This PC and Quick Access, OneDrive and other cloud folders, zip folders, phones and cameras,
the Recycle Bin, thumbnails, preview pane, search, drag and drop, and the right-click menu that other
installed programs add entries to.

Design lean (a guess, to be tested): do not rewrite all of that. Reuse Windows' own shell extension
interfaces (the COM ones Explorer itself uses) so third-party context menu entries, cloud providers
and previewers keep working, and replace only the window, the list rendering and the directory
reading, which is where the speed is.

Progress (2026-12-18, details in MEASURING.md): the full File Explorer window is
built, verified across 9 Windows selftest suites and 106 host unit tests, and benchmarked end-to-end
against stock `explorer.exe /separate` (3.9x faster body ready, 7.6x to 10.3x faster window visible,
5.8x to 6.4x less private memory, 3.6x to 4.1x faster resize). Offscreen parity against the dark German
reference: list 1 pixel (excluding 7 `.ps1` shell-association drift rows), nav pane 0, status bar 0,
command bar 0, tab shape/glyphs/caption buttons 0, tab icon 20, tab title 35. Implemented: real tabs
with single-instance handoff, middle-click and `Ctrl+Shift+T` reopen, clickable/typed address bar with
native `SHAutoComplete`, streaming recursive search, OLE drag and drop, `IFileOperation` file work and
native `IContextMenu2/3`, all 8 view modes with async thumbnails, column resize/reorder/auto-fit/menu,
rubber-band marquee and type-ahead, interactive dark-mode scrollbars (list V/H + nav V + wheel),
draggable nav splitter, async expandable nav tree, async `Vorschau`/`Alt+P` preview pane (images, text,
metadata), async shell namespaces (Recycle Bin, ZIP browsing/extraction, Home, Gallery, Network, WSL,
OneDrive, long paths >260 chars), `Alt+Enter` Properties, `Ctrl+Shift+C` Copy Path, `Ctrl+N` New
Window, working `...` More menu, selected file total size in the status bar, Hidden/Extensions toggles
synced with Windows Explorer `Advanced` defaults, and async persistent settings. Hover fades on every
interactive element and thumbnails/previews for images, videos, documents and folders were added on
2026-12-18 ( and `previews.md`). On 2026-12-19 the cold thumbnail fill of image folders got a direct in-process PNG decoder (1.5x to 1.9x faster than WIC on 160 real screenshots), visible decodes run at normal priority (offscreen lookahead below normal), and an idle background pre-warmer fills the disk cache with the rest of the folder at lowest priority (). The navigation pane marks the deepest visible row that contains the current folder when the folder itself is not shown (stock does the same; checked on a folder under C:). The title strip uses Mica Alt like stock (before it was plain Mica: `#202020` instead of `#0a0a0a` on the real screen; the offscreen parity render could not see it). Ctrl+Z undoes the last rename, move (also cut and paste and drag and drop), copy, new folder and delete to the Recycle Bin, up to 32 steps (`crates/reforge-shell/src/undo.rs`, `--undo-selftest`, Ctrl+Y redoes all of these except deletes; permanent deletes cannot be undone, as in Explorer). Opening a file (Enter, double click) now starts it with its own folder as working directory, shows the "Open with" dialog when no program is set and an error when the shell refuses (found by `--open-selftest` on 2026-12-19: before, it ran in Reforge's own directory and ignored failures). Video thumbnails in Large icons now carry stock's film strip frame.

The [hosted view experiment](experiments/hosted-views-2026-12-25.md) uses the Windows
Explorer Browser for Control Panel, Fonts, Network Connections, Printers and Network. The earlier
prototype capture showed 84 Fonts entries in the native gallery. The current integration has
local build checks. Interactive navigation, frame behavior and teardown still need Windows checks.

The 2026-12-19 View menu update revised the Anzeigen icons and menu width. All five Einblenden options
work, including the navigation pane, compact view and item check boxes. Flyouts dismiss when the owner
is hidden or the user clicks outside, and use the foreground window to detect an app switch. Medium icon
spacing and shortcut badge sizes were also corrected. See [measurements](experiments/view-menu-parity.md).

The [hidden desktop audit](experiments/hidden-desktop-audit-2026-12-19.md) covers the current menus,
tabs, search, archive browsing, preview, folder updates and all eight views. It found missing accessible
controls, missing search and archive toolbar actions, a Large-icons column count difference, and unframed
widescreen video thumbnails. The audit's deep path kept the current folder visible at both tested widths,
though the command bar lost access to More and Preview at the narrower width. Broader theme and display
scaling coverage, screen-reader support and an optional resident startup mode remain open.

The follow-up [fixes](experiments/audit-fixes-2026-12-19.md) (2026-12-19 and 2026-12-20) closed most of
those differences: search (word-start matching measured on about 60 stock queries, newest first, Content
layout, Suchoptionen menu), the Content and Tiles views (properties from Windows' own `TileInfo` and
property system), ZIP columns and "Alle extrahieren", the narrow-window command bar, Large icons column
count, and the item and background context menus (rows per item kind, labelled strip, shell verbs for pins,
`tar.exe` for "Komprimieren in"). The [second audit follow-up](experiments/audit-fixes-2026-12-20.md)
covers templates, sorting, command and status bars, focus, thumbnails and scrolling.
Explorer's `uia.rs` handles WM_GETOBJECT, exposes visible items and routes selection and invocation
to window handlers. Content releases its cached font before renderer teardown. Open questions include
Narrator coverage, Content name anti-aliasing and the "Menü anpassen" page.

The [third comparison round](experiments/audit-round3-2026-12-20.md) (December 20) found and fixed:
pasting into the item's own folder (`- Kopie` naming through `FOF_RENAMEONCOLLISION`), the Neu menu
(now the shell's own list through `reforge_win::new_menu`, so names, icons and the language follow
Windows and new items are created by the shell), the Weitere Optionen menu (stock's entries, three
variants), the Vorschaufenster (measured colours, only the preview and two sentences, width read from
Explorer's saved `DetailsContainerSizer`), and "Alle extrahieren" for a selected `.zip`. Still open:
the Sortieren `Mehr` submenu, the column header menu, command bar tooltips, system-wide undo. Stock's
preview pane state is a registry value shared with the user's Explorer: harness scenarios must restore it.

The [December 20 search comparison](experiments/search-parity-2026-12-20.md) covers the indexed and
unindexed paths. Ordinary name queries use the bulk walker and reuse a watched, bounded snapshot of
the last local scope. Indexed matches come from Windows in parallel. Windows handles localized
document filters and advanced expressions. Dateiinhalte adds streaming text and Office search and
can inspect members of ZIPs when archive search is enabled. The search menu reads labels and help
from shell32. Results use a separate newest-first tie order. Use `--search-selftest` for the window,
invalidation and result cap checks, `--search-compare` for provider differences and `--search-bench`
for fresh, repeat and UI timing.

The [December 23 iterative diff loops](experiments/explorer-diff-loop-views-2026-12-23.md) and
[chrome/panes diff loop](experiments/explorer-diff-loop-chrome-2026-12-23.md) diff-tested live Stock
Windows 11 26300 Explorer against Reforge across all 11 views and 7 chrome/pane/menu areas through
multi-cycle fix passes: **List `0.00%`**, **Empty `0.00%`**, **Small Icons `0.01%`**, **Medium
Icons `0.59%`**, **Tiles `0.63%`**, **This PC `0.86%` (`MAE 0.21`)**, **Large Icons `0.96%` (`MAE
0.51`)**, **Content `3.07%`**, **Extra Large Icons `4.14%`** (4:3 + 16:9 film strips), **Grouped
Large Icons `11.06%`** (clean headers, 11x7 chevron, `"Letzten Monat"`), **Start tab & address bar
`0 px`**, **two-tab trailing separator `0 px`**, **Detailbereich** rebuilt to stock `#222222` hero
+ 2-column table, and **Details pixel gate preserved (`0 px` header/names/dates/sizes/cmdbar/status,
`1 px` list)**. Round 2 ([explorer-diff-loop-round2-2026-12-23.md](experiments/explorer-diff-loop-round2-2026-12-23.md))
added grouped picture-row shortening + Stock `"Vor langer Zeit"` cutoff, verified `t3-middle` tab
strip **`0 px`**, aligned Search Content metadata (`x = 976`, removed stray row-3 divider, `8.92%
-> 5.53%`), added Windows-1252 German umlaut preview decoding, added interactive `Teilen` /
`Eigenschaften` pills + empty folder hero in `Detailbereich`, dimmed disabled `Rückgängig` icons,
and enabled multi-select Rename matching Stock 26300 (`8/8` Explorer selftests green). Rounds 3 and 4
([explorer-diff-loop-round3-2026-12-23.md](experiments/explorer-diff-loop-round3-2026-12-23.md),
[explorer-diff-loop-round4-2026-12-23.md](experiments/explorer-diff-loop-round4-2026-12-23.md))
drove **Grouped Large Icons** to **`0.18%`** (`Letzten Monat` `0 px`), **Search Content** to
**`0.16%`** (`0.14%` excl. pill), **Extra Large Icons** to **`0.42%`**, **Content** to **`0.90%`**
(`0.60%` excl. `tiny-icon.png`), and **Detailbereich** to **`0.51%`** (`foto.png` no-path),
**`0.93%`** (`bericht.txt` no-path, `0.44%` body), and **`1.20%`** (`empty`), while fixing
`--preview-selftest` so all **17/17 runnable Explorer selftests** (including `--soak-selftest`, `0.0`
GDI/USER leaks over 300 rounds) and **14/14 edge/stress tests** pass with Details gate untouched.
Round 5 ([real-desktop-audit-2026-12-23.md](experiments/real-desktop-audit-2026-12-23.md)) verified
`--prewarm-selftest` outside `\Temp\` (**18/18 Explorer selftests** green), fixed `reforge-watcher`
virtual-folder handoff (`Folder2::Self_.Path()`, live `Win+E` -> `Start` and `/select` in `409 ms`),
aligned chrome tooltips `4 px` above the hovered button matching live Stock, verified real-desktop
DWM/maximized glass, `Alt+Enter` Properties, outside-click menu dismissal, and drag-and-drop +
`Ctrl+Z` undo, and re-benchmarked 20,000-file Search on the real desktop (`n=3` interleaved: window
`89.7` vs `572.5 ms` `6.4x`, body ready `225.1` vs `1,651.1 ms` `7.3x`, search results `90.3` vs
`1,069.3 ms` **`11.8x`**, machine CPU `3.1x` lower).
Round 6 (2026-12-23) rebuilt `Start` (`Home`): no files leaking into `Schnellzugriff`, collapse
chevron, `Neueste`/`Favoriten` pills with icons, `32x32` thumbnails on recent rows and selected-row
actions. "Öffnen mit" is now a real submenu from `SHAssocEnumHandlers` (seen live on the real
desktop). `Start` was then rebuilt from stock's own measured layout
([report](experiments/explorer-start-parity-2026-12-23.md)): body `10.89% -> 0.32%`, command bar
`1.89% -> 0.37%`, with Explorer's collapsed sections, pinned order, pins and location texts and the
`Filter` menu. The same pass fixed column header dragging in views without column headers (a click at
the top of the icon views re-sorted the folder). The Recycle Bin, never compared before, listed
items under their old full path; it now has stock's columns and commands
([report](experiments/explorer-recycle-bin-2026-12-23.md), list `0.06%`). `Galerie` was a plain
grid and is now stock's justified flow with month header and year scrubber
([report](experiments/explorer-gallery-parity-2026-12-23.md), picture area `8.84%` from a different
downscaling filter, chrome under `0.7%`). `Netzwerk` (info bar, no column headers) still differs. The context menus
now have stock's width, strip geometry and icons, and the command bar's right button names the last
used pane ([report](experiments/explorer-context-menu-parity-2026-12-23.md)). Popup menus in every
program now repaint on hover and arrow keys and draw their submenus, and the sidebar, several-item
and view menus follow stock ([report](experiments/popup-menu-highlight-2026-12-23.md)).

All apps (2026-12-23): closing a window while a popup menu was open left the process running without
a window, because the menu loop dropped `WM_QUIT`. Fixed in `reforge_kit::flyout_menu`, reproduced
and re-checked on the hidden desktop, and covered by `--flyout-selftest`. Round 6 also: the player
starts playing when a file is opened, Quick Settings shows its focus ring only for keyboard use, and
Center lists logs newest first with local times.

Hook research (2026-12-17, read-only registry queries on the PC, nothing changed):

- `HKCR\Folder\shell\open\command` has the default value `%SystemRoot%\Explorer.exe` and a
  `DelegateExecute` value `{11dbb47c-a525-400b-9e80-a54615a090c0}`: folders are opened by a COM
  delegate, not by a plain command line. `opennewwindow`, `opennewtab` and `opennewprocess` use the
  same delegate.
- `HKCR\Directory\shell` and `HKCR\Drive\shell` hold the extra right-click entries (cmd, Git GUI,
  BitLocker, ...). Other programs here (Warp, CompactGUI) add their entries per user under
  `HKCU\Software\Classes\Directory\shell`, so per-user additions in that tree work on this machine.
- **Hypothesis, untested:** a per-user override of the open verb for `Folder`, `Directory` and `Drive`
  under `HKCU\Software\Classes` (command line `reforge-launcher.exe "%1"`, no `DelegateExecute`) would
  make double-clicks and "open folder" calls from other programs start Reforge, and deleting those keys
  undoes it. Win+E and the taskbar's Explorer button are probably handled differently and need their
  own spike. Everything here follows the safety rules in SAFETY.md: record before, undo command,
  launcher that falls back to the stock Explorer.

### 3 and 4. Taskbar and flyouts

Last on purpose. Replacing the shell is the riskiest thing in this project: if it fails, the user
sees no desktop. These come only after the safety tooling (see SAFETY.md) is proven on Task Manager
and File Explorer.

## Suite expansion plan (2026-12-21)

Planned replacements include: the **video and image player/viewer**, the
**Task Manager**, the **taskbar** and/or the **Quick Settings menu**, and maybe the **shell so that
commands are quicker, if that makes sense**. Nothing of this is started; the Explorer's open items
are finished first. No order was chosen yet.

- **Task Manager** (row 1) already has its data layer (`reforge-procs`, one refresh of 334 processes
  in 1.8 ms) and needs a window, a reference capture of the real one and the launcher.
- **Image viewer (`apps/photos`, binary `reforge-photos`)** (row 5): v1 built on `reforge-kit` and
  `reforge-win::image_io` (2026-12-22). Full-res fast `fdeflate` PNG + EXIF-aware WIC
  decode (PNG/JPEG/WebP/BMP/GIF/TIFF/ICO/HEIC/AVIF), cursor-anchored zoom and drag-to-pan, nearest
  >=2x / bilinear / area-averaged <0.5x scaling, checkerboard alpha, lossless rotate/flip,
  bounded 5-image / 160 MiB background adjacent-image prefetcher, collapsible Info pane and
  Filmstrip, dark Fluent menus, tooltips, hover fades, UIA, single-instance handoff and
  `photos.json` settings. Measured on a 2560x1440 PNG (hidden desktop, n=5): decode **17.28 ms**,
  window visible **32.91 ms**, first frame **138.66 ms**, prefetched next-image switch **4.74 ms**,
  settled `WorkingSetPrivate` **24.50 MB** (3 images cached), **418** handles. All 11 hidden-desktop
  `--selftest` checks (including custom `48 px` Mica title bar `WM_NCHITTEST`) pass twice.
  `reforge-photos.exe` (GUI) is installed in `%LOCALAPPDATA%\Reforge\bin\`, and `reforge-cli` +
  `reforge-launcher` now provide a reversible per-user HKCU `OpenWithProgids` hook (`photos`,
  verified via scratch install/status/uninstall round-trip; not applied to real registry until
  toggled in Reforge Center or explicitly approved).
  **Stock-parity overhaul v2 (2026-12-22):** pixel diff vs the dark Photos reference
  (`1906x1052`) dropped from **`28.09%` (`MAE 24.80`) to `2.49%` (`MAE 0.76`, `gt24 = 0.33%`)**:
  flat `#202020` `48 px` top bar (`Bearbeiten` inline Quick-Adjust bar, Rotate, Delete, Print,
  Share, `...`, centered filename, `Öffnen mit v`), edge-to-edge `#202020` canvas at exact `67 %`
  fit zoom with auto-hiding nav arrows, `33 px` `#272727` bottom bar with interactive SDF zoom
  slider, real WIC EXIF metadata in Info pane, multi-frame animated GIF playback, Fullscreen
  (`F11`), Slideshow (`F5`), and Print (`Ctrl+P`). 13/13 `--selftest` x2.
  **Final 1:1 parity pass v3 (2026-12-23, `local experiment notes`):**
  top bar `gt8` dropped `5.03% -> 2.27%` (**`0.07%`** without DWM frame, `MAE 0.03`), bottom bar
  `5.80% -> 1.90%` (**`0.41%`** without DWM frame, `MAE 0.12`), full image **`2.24%`** (`MAE 0.52`),
  added interactive `Zuschneiden` crop tool (draggable rect, `Frei`/`16:9`/`4:3`/`1:1` presets,
  apply, reset, Save Copy), fixed zoom/brightness/contrast slider dragging and cache eviction.
  `19/19` host tests, `18/18` `--selftest` x2 (diff-heatmap Round 2 pushed bottom noframe
  `0.41% ->` **`0.37%`** (`226 px`, `MAE 0.11`, slider `51 -> 27 px`) and added pointer-leave
  edge-arrow auto-hide; Round 3 `local experiment notes` pushed top noframe to
  **`0.028%` (`24 px`)** with `More`/`Max`/`Close` `0 px`, bottom noframe to **`0.347%`**, fixed
  `640x480` title overlap, and passed `20/20` multi-format & corrupt/truncated image matrix plus
  `18/18` `--selftest` x2). Still open: real-screen interactive test.
- **Video player (`apps/player`, binary `reforge-player`)** (row 6): v1 built on `reforge-kit` and
  `reforge-win::media_player` (2026-12-22).
  Zero-external-DLL playback using Windows Media Foundation (`IMFSourceReader`, `RGB32` with
  portable BT.709 `NV12` fallback, frame-accurate seeking, duration/fps/audio metadata) and
  shared-mode WASAPI audio (`AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM`, strict `AudioMode::Silent` for
  hidden-desktop tests). `1.06 MB` release exe with dark Fluent transport bar, seek/volume sliders,
  playback speed `0.5x..2.0x`, loop, fullscreen, collapsible `Videoinformationen` pane, folder
  playlist, hover fades, tooltips, dark Fluent menu, UIA, single-instance handoff and `player.json`
  settings. Measured on a silent 1280x720 30 fps H.264/AAC MP4 (hidden desktop, n=5): window
  visible **16.80 ms**, first painted frame **182.95 ms**, `MfDecoder` open + frame 1 **67.72 ms**,
  sequential decode **131.4 fps** (`4.4x` realtime), seek `0 -> 1.5 s` **370.94 ms**, settled
  `WorkingSetPrivate` **93.94 MB**, **700** handles. All 11 hidden-desktop `--selftest` checks
  (including custom `44 px` Mica title bar `WM_NCHITTEST`) pass twice with zero speaker output.
  `reforge-player.exe` (GUI) is installed in `%LOCALAPPDATA%\Reforge\bin\`, and `reforge-cli` +
  `reforge-launcher` now provide a reversible per-user HKCU `OpenWithProgids` hook (`player`,
  verified via scratch install/status/uninstall round-trip; not applied to real registry until
  toggled in Reforge Center or explicitly approved).
  **Stock-parity overhaul v2 (2026-12-22):** pixel diff vs the dark Media Player reference
  (`2560x1440`, frame-matched) dropped from **`22.46%` (`MAE 13.31`) to `5.28%` (`MAE 1.77`)**:
  full-bleed edge-to-edge video stage, translucent `#1c1c1c` `32 px` top & `116 px` bottom overlays
  with `2.5 s` auto-hide, `#ff8232` orange-coral seekbar, double-ring Play/Pause circle,
  `-10s`/`+30s` skip, `HH:MM:SS` timecodes, `.srt` subtitle parser & renderer, Shuffle, inline
  volume flyout, `480x270` `HWND_TOPMOST` Mini-Player (`Ctrl+M`), `WM_DROPFILES` drag-and-drop, and
  frame-buffer reuse dropping `WorkingSetPrivate` to `99.80 MB` (below stock's `103.69 MB`; seek
  `124.8 ms`, decode `137.1 fps`). 14/14 `--selftest` x2 (zero sound).
  **Final 1:1 parity pass v3 (2026-12-23, `local experiment notes`):**
  top bar `gt8` dropped `5.42% -> 2.40%`, bottom bar `5.48% -> 1.58%`, full frame `5.28% -> 4.37%`
  (`MAE 1.00`), `WorkingSetPrivate` `97.84 MiB` (`13.05 ms` visible, `152.16 ms` first frame),
  added interactive `Wiedergabeliste` playlist drawer, seekbar hover `HH:MM:SS` timestamp pill, and
  `CC` multi-`.srt` / audio stream picker. `17/17` host tests, `17/17` `--selftest` x2 (zero sound;
  diff-heatmap Round 2 tightened top `2.35%` (`Home` ink `0 px`, title ink `2 px`), bottom
  `1.48% ->` **`1.43%`** (`MAE 0.64`, Play/Pause `MAE 6.33 -> 3.46`), `\u{ED1E}` CC,
  solid Prev/Next, off-slashes on Shuffle/Repeat, filled play triangle; Round 3
  `local experiment notes` pushed top to **`2.240%`**, bottom to **`1.292%`**,
  fixed Windows-1252 `.srt` German umlaut decoding, added `0.25x` speed, and passed corrupt/seek/narrow
  edge checks + `17/17` `--selftest` x2 silent; Round 5 `bucket2-polish-round5-2026-12-23.md` /
  `real-desktop-audit-2026-12-23.md` cut `bot_title` `607 -> 69 px`, `bottom` to **`1.071%`**, and
  verified real `AudioMode::Live` WASAPI playback advancing frames cleanly on a 0-amplitude AAC stream).
  Still open: live audible WASAPI check on speakers and hardware D3D11/DXGI video presentation.
- **Quick Settings flyout (`apps/quicksettings`, binary `reforge-quicksettings`)** (row 4): v1 built
  on `reforge-kit::app::AppWindow` (`popup_flyout: true`) and `reforge-win::quick_settings`
  (2026-12-22). Borderless `360x448`
  dark German Windows 11 flyout anchored bottom-right (`12 px` from work area), with 3x2 Quick Action
  tiles (`Netzwerk`, `Bluetooth`, `Nachtmodus`, `Energiemodus`, `Barrierefreiheit`, `Projizieren`),
  async DDC/CI monitor brightness slider (`70%` on the test PC, decoupled from startup so I2C never
  blocks first paint), master volume slider + mute, and 6 drill-down subpages including live
  **Soundausgabe & Lautstärkemixer** (all render endpoints + per-app volume sliders) and live
  **Netzwerk** (`Ethernet 2`, `Mullvad`, `WLAN`, link speed, IPv4). Measured on hidden desktop
  (`n = 5`, `887 KB` GUI release): window visible **38.99 ms**, first painted frame **85.04 ms**,
  settled `WorkingSetPrivate` **5.55 MB**, **453** handles. All 11 `--selftest` checks pass twice
  (dry-run read-only, zero hardware mutations).
  **Final 1:1 parity pass v2 (2026-12-23, `local experiment notes`):**
  exact `360x335` Page 1 matching the dark Quick Settings reference (`gt8` dropped from
  **`31.61%` (`MAE 25.43`) to `0.74%` (`MAE 0.97`)** state-matched, `1.20%` live), paginated
  2-page grid (`• • v`, Page 2 holds `Höchstleistung`, `Erweitern`, `Reforge Center`, and live
  DDC/CI brightness), in-place `IPolicyConfig` audio device switching, and `--resident` mode waking
  in **`3.3 ms`** (`21.2 ms` via `--toggle` process). `20/20` host tests, `18/18` `--selftest` x2
  (diff-heatmap Round 2 pushed state-matched `gt8` `0.74% -> 0.67% ->` **`0.59%`** (`716 px`,
  `MAE 0.91`), live `1.20% -> 1.11% ->` **`1.06%`**; Round 3 `local experiment notes`
  pushed state-matched `gt8` to **`0.47%` (`561 px`, `MAE 0.87`)**, live `gt8` to **`0.93%`**, fixed
  4-card subpage clipping on `Project`/`Accessibility`, and passed `21/21` `--selftest` x2 with
  `3.62 ms` median resident wake; Round 5 `bucket2-polish-round5-2026-12-23.md` pushed state-matched
  `gt8` to **`0.36%` (`432 px`, `MAE 0.861`)** and live `gt8` to **`0.83%` (`1,004 px`)**, verified
  live bottom-right flyout on the real desktop, `21/21` `--selftest` x2).
  Still open: live desktop click test of `IPolicyConfig` switching and Win+A binding.
- **Taskbar** (row 3) remains the riskiest component: it replaces the desktop shell, so it stays
  planned until all standalone flyouts and safety tooling are proven (`SAFETY.md`). A read-only
  spike (`spikes/taskbar-spike`, [report](experiments/taskbar-spike-2026-12-23.md)) lists windows,
  pins, tray data and clock and paints a `2560x48` strip offscreen. A stock reference was captured
  afterwards (the dark Taskbar reference); no hook or shell change exists.
- **Faster native commands (`apps/rf`, binary `rf.exe`)** (row 7): v1 built on `reforge-procs` and
  `reforge-win::quick_settings::query_network` (2026-12-22, measured in
  `local experiment notes`). `634 KB` native CLI with `ps`, `svc`, `net`, `ls`
  (`FindFirstFileExW` + `FIND_FIRST_EX_LARGE_FETCH`), `cat` (256 KiB streaming), `which`, parallel
  `find`, parallel `grep` (binary-file skip), parallel `du`, and `kill --dry-run`. Head-to-head
  hidden-desktop benchmark (`n = 5`, warm cache, full process spawn vs stock): `rf ps` **14.1 ms** vs
  `tasklist.exe` **386.4 ms** (**27.3x**), `rf svc` **19.4 ms** vs PowerShell `Get-Service`
  **440.3 ms** (**22.7x**), `rf net` **19.4 ms** vs PowerShell `Get-NetAdapter` **1,377.4 ms**
  (**71.0x**), `rf ls System32` **16.1 ms** vs `Get-ChildItem` **5,208.5 ms** (**324.3x**; 4.7x vs
  in-session 75 ms), `rf cat 10 MB` **10.7 ms** vs `Get-Content` **10,272.7 ms** (**960.7x**; 64.5x
  vs in-session 689 ms), `rf which cmd` **22.7 ms** vs `where.exe` **83.7 ms** (**3.7x**). All 10
  `--selftest` checks pass twice. Installed to `%LOCALAPPDATA%\Reforge\bin\rf.exe` (pure file copy;
  PATH untouched until the user approves).
- **Nothing is decided between the apps.** Instead the parts all of them share were built first: the
  kit (`reforge-kit`, moved out of the Explorer on 2026-12-21) and a gallery program that proves it
  works without the Explorer. See [FOUNDATION.md](FOUNDATION.md) for what is shared and what is left.

## Not decided yet

Other candidates that could join later, only if wanted: the Win+R Run box, the Alt+Tab switcher,
volume and network flyouts. Not planned until asked for.

## Suite management app: Reforge Center (`apps/center`, binary `reforge-center`)

Built v1 on 2026-12-22 on top of `reforge-kit::app::AppWindow` in the style of dark German
**Windows 11 Settings** ():

- 6 pages (`Startseite`, `Komponenten`, `Sicherheit & Hooks`, `Speicher & Cache`, `Protokolle`,
  `Info`) with left navigation rail (`280 px`), live search filter, rounded `#2b2b2b` Settings
  cards, SDF anti-aliased `#4cc2ff` Fluent toggle switches, hover fades, tooltips, dark Fluent menu,
  UIA provider, single-instance handoff (`16.6 ms`), and `center.json` settings persistence.
- Live `%LOCALAPPDATA%\Reforge` integration: displays active hooks and `manifest-*.json` records
  with rollback actions, toggles the `disabled` kill-switch, measures and clears the thumbnail
  `cache/` folder, scans installed `bin/reforge-*.exe` binaries with 1-click launch, and tails
  `launcher.log` / `watcher.log`.
- Measured on the hidden desktop (`n = 5`, `1.04 MB` release exe): window visible **16.44 ms**,
  first painted frame **97.16 ms**, settled `WorkingSetPrivate` **8.92 MB**, **389** handles.
  All 11 hidden-desktop `--selftest` checks (including custom `40 px` Mica title bar `WM_NCHITTEST`)
  pass twice in an isolated scratch directory (zero writes to the live `%LOCALAPPDATA%\Reforge`
  folder).
- **Parity pass v2 (2026-12-23, `local experiment notes`):** moved search
  box centered into the `48 px` title bar with Back-button navigation history (`Alt+Left`), added
  colorful multi-tone Fluent nav icons matching Windows 11 Settings, added `rf.exe` card and Quick
  Settings `--resident` launch, added live read-only registry drift diagnostics (`Aktiv`/`Drift
  erkannt`/`Inaktiv`), and fixed `REFORGE_CENTER_SETTINGS` isolation (`9.37 ms` visible, `67.28 ms`
  first frame, `6.85 MB` `WorkingSetPrivate`, `181` handles, `16/16` host tests, `15/15`
  `--selftest` x2; diff-heatmap pass fixed `960x680` partial-clip orphan button culling and `Info`
  built count `7 gebaut, 1 geplant`; Round 3 `local experiment notes`
  hardened `640x480..1920x1080` responsive layouts, Unicode search, 0-match empty states, and
  `20/20` `--selftest` x2 alongside `40/40` `rf.exe` edge tests, `4/4` `reforge-cli` scratch
  lifecycles, `8/8` `gallery` selftest x2, and isolated launcher/watcher tests).
- Still open: UAC elevation for machine-wide hooks (Task Manager IFEO), and startup mode (`Off` /
  `Light` / `Full`) management.

### Folder hook applied (2026-12-19)

`reforge install explorer --apply --confirm-real-registry` was applied on the test PC (his explicit OK), files in
`%LOCALAPPDATA%\Reforge\bin`, undo record `%LOCALAPPDATA%\Reforge\manifest-explorer.json`, undo with
`reforge uninstall explorer --apply --confirm-real-registry`, kill switch: create `%LOCALAPPDATA%\Reforge\disabled`.
Found live: the merged HKCR view keeps the machine-wide `DelegateExecute` next to the per-user command, so a plain folder
open (no verb) still went to stock and only an explicit `open` verb reached Reforge. An empty per-user `DelegateExecute`
value on `Folder\shell\open\command` fixes it; after that a folder and a drive root opened through ShellExecute both
started Reforge (launcher.log "Primary").

### Explorer watcher enabled (2026-12-19)

The separate `explorer-watch` plan starts `reforge-watcher.exe` at sign-in to hand new eligible stock
Explorer windows to Reforge. It targets Win+E, the taskbar button and `explorer.exe /select,...`.
The watcher was verified running with its sign-in entry. On 2026-12-23 (`real-desktop-audit-2026-12-23.md`)
`reforge_win::watch` gained a `Folder2::Self_.Path()` fallback when `LocationURL()` is empty, and
live real-desktop handoffs were verified for `Win+E` (`Start` / `shell:::{F874310E-...}`) and
`explorer.exe /select,...` (`409 ms`).
See [recovery commands](SAFETY.md#file-explorer-recovery).
