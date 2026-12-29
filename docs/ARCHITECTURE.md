# Architecture

## Shape

The project is one Cargo workspace. Libraries live in `crates/`, and each replaced component gets a single program in `apps/`.

```
reforge-core   no platform code. Component registry, shared types. Builds and tests anywhere.
reforge-win    all unsafe Win32 and NT calls live here, behind safe functions.
reforge-cli    the `reforge` command (list, install, uninstall, status).
apps/*         one .exe per component. They depend on core and win, never on each other.
```

Planned, not created yet:

- `reforge-launcher`: the tiny program Windows starts first. It opens the Reforge component, or the stock one if that fails (see SAFETY.md rule 3). Keep it small and dependency free: it is the safety net.
- `reforge-ui`: the shared look and widgets, once the UI decision below is made.
- `reforge-shell`: shared shell code (folder reading, icons, thumbnails, context menus) used by the File Explorer replacement and later the taskbar.

## Platform

Windows 11 on x86_64 comes first (`x86_64-pc-windows-msvc`, static C runtime so no redistributable is needed). ARM64 and Windows 10 are not goals yet.

Development happens on Linux where possible: everything type-checks and lints for the Windows target from Linux, and `cargo xwin` produces real `.exe` files. Running a component needs real Windows.

## Open decision: the UI stack

This is the most important choice in the project and it is **not made**. It decides how close to 1:1 looks we can get and how fast the windows feel.

What a candidate must do:

- Match Windows 11 controls exactly: sizes, spacing, fonts, Mica and acrylic, rounded corners, light and dark mode, the user's accent color, animations.
- Render text the way Windows does (DirectWrite, ClearType or grayscale per system setting).
- Handle high DPI and mixed-DPI monitors, IME input, and right-to-left languages.
- Expose accessibility to screen readers (UI Automation). Custom-drawn UIs skip this by default, and it is a real requirement for a drop-in replacement.
- Show a list of 1,000,000 rows scrolling at the monitor refresh rate.
- Start fast and idle at near zero CPU and low memory.

## How the UI stack gets chosen

Exactness is a **gate**, speed and weight are the **ranking**. A candidate first has to prove it can reach a zero pixel difference to the real Windows screen. Among those that can, the fastest and lightest wins. The rule is written down here before any results exist, so it cannot be bent afterwards.

### Working plan

Measured, not guessed. The earlier plan (Direct2D plus optional Direct3D 11) is replaced:

- **One window, one memory bitmap, shown with BitBlt.** No graphics card path. Measured: first frame 36 ms after process start and 16 MB private memory at 2560x1440, a full repaint in about 3 ms. The Direct3D 11 path cost about 275 ms more startup and about 65 MB more memory.
- **List and navigation pane text: classic GDI ClearType with the font's kerning pairs.** This is pixel-exact against the reference (experiment 1). Direct2D text is not.
- **Command bar, address bar, search box, tab: software Direct2D and DirectWrite into the same bitmap**, only the strip that changed. Cheap (15 ms start, 0.7 ms per frame) but **not exact yet** (5 to 10 percent of pixels differ). Open problem.
- **Direct3D 11: dropped** unless a later measurement shows a need.
- **WinUI (D): not measured.** Only worth revisiting if software Direct2D cannot reach exact text for the modern strips. WinUI's published numbers (colors, sizes, corner radii, timing) in [microsoft-ui-xaml](https://github.com/microsoft/microsoft-ui-xaml) are still read for layout. Check that repo's license before reusing anything beyond the numbers.
- **Screen reader:** the Windows adapter of [AccessKit](https://docs.rs/crate/accesskit_windows/latest/source) turns our own control tree into what Windows screen readers read. Not tried yet. Text input and IME stay our job (or we host a native Windows text box).

Still unproven: that this beats stock Explorer (no stock baseline yet), and that it keeps these numbers once icons, selection, hover and live updates are added.

### Gates (pass or out)

- Text drawn through DirectWrite with Segoe UI Variable and the system's smoothing settings, pixel identical to Windows text in a side-by-side capture.
- Follows the system: light and dark, accent color, Mica backdrop, rounded corners, title bar.
- Per-monitor DPI at 100, 125, 150 and 200 percent.
- A real path to screen reader support (UI Automation).
- IME input works.
- Draws its own title bar with tabs and the window buttons, like the Explorer reference (local reference captures).
- Takes text, icons, date and size formats and the backdrop from Windows itself, never copies of them (local reference captures).
- A list of 1,000,000 rows scrolls without stutter.

### Ranking (all from MEASURING.md, same machine, median and slow end)

Cold start, time to ready, idle memory (private working set), exe size, scroll frame time, input latency. Where two candidates are within 10 percent on speed, take the one with less code to maintain.

Measure UI cost separately from data cost. Reading a big folder or process list is not toolkit time, and mixing them would credit or blame the wrong thing.

### Candidates

| Option | For | Against |
|--------|-----|---------|
| A. Win32 window, DirectComposition, Direct2D, DirectWrite, own widgets | The same parts Windows draws with, so text and backdrops match by construction. No extra runtime to load. | We write every widget and the accessibility layer. |
| B. Win32 window, DirectComposition, Direct3D 11, DirectWrite text, own widgets | Same shape a GPUI Windows renderer uses. Likely smoothest for huge lists and animation. | More setup than A. GPU start-up cost unknown. |
| D. WinUI 3 / XAML driven from Rust | The real Windows controls, with text input and screen reader support built in. | Not a free match, see below. No official Rust support found, only community bindings. Weight unknown. |

The stock Windows apps are the baseline everything must beat. Slint, iced and egui are left out of the bake-off: they bring their own text and controls, so matching Windows exactly would mean fighting them (a judgment, not a measurement).

The bake-off builds the **same test screen** in each candidate: a Windows 11 style file list with 100,000 rows, toolbar, sidebar, light and dark, plus a live-updating process table for the Task Manager side.

Letters are kept stable so older notes stay readable. There is no candidate C any more.

### Expected comparison (reasoned guesses, NOT measurements)

Written before the experiments. Experiments 1 and 2 in local experiment notes have since measured the start speed, memory and text exactness of the Direct2D and Direct3D 11 columns, and they contradict some of these guesses (Direct2D text is not exact; the Direct3D 11 path is much heavier). Where they disagree, local experiment notes wins.

| Metric | A: Direct2D | B: Direct3D 11 | D: WinUI 3 |
|--------|-------------|----------------|------------|
| Can reach pixel-identical | Yes. Text and backdrop come from Windows' own drawing | Yes, but we must match ClearType text blending ourselves. DirectWrite can produce the glyph images ([docs](https://learn.microsoft.com/en-us/windows/win32/directwrite/introducing-directwrite)), the blending is on us | Partly. Real controls match for the WinUI parts, but the Explorer file list is not plain WinUI, and our WinUI build may differ from the one inside Windows (unverified) |
| Start speed | Best | Middle (adds graphics device setup, size unknown) | Slowest. Microsoft says startup grows with the number of XAML elements ([guidance](https://learn.microsoft.com/en-au/windows/apps/develop/performance/app-startup-performance)) |
| Idle memory | Lowest | Middle (graphics card resources) | Highest. An unverified social media report says switching off WinUI parts cut Explorer memory by 69% ([Neowin](https://www.neowin.net/amp/simple-tweak-makes-windows-11-file-explorer-faster-and-fixes-a-very-annoying-bug/)) |
| File size | Small | Small plus shaders | Biggest. Needs the Windows App SDK runtime installed or bundled (size not found) |
| Scrolling 1,000,000 rows | Good, draws visible rows only | Best headroom | OK, heavier per row (each row is a tree of XAML elements) |
| Input delay | Fine | Fine | Fine. All three likely differ little compared with data cost |
| Work for us | High: every control, text box, IME, screen reader | Highest: all of A plus our own renderer | Lowest for controls: accessibility and IME built in |
| Fit with Rust | Good, official `windows` crate | Good, official `windows` crate | Weak. No official support found, only community bindings ([winio-winui3](https://docs.rs/crate/winio-winui3/0.3.3/source/src/lib.rs)) and an old thread saying custom controls were not supported yet ([issue](https://www.github.com/microsoft/microsoft-ui-xaml/issues/2488)) |
| Risk from Windows updates | Low, old stable APIs | Low | Medium, tied to Windows App SDK versions |

### What we know about the stock apps (checked 2026-12-17, news reports, not Microsoft docs)

- Task Manager already uses some WinUI controls (sidebar, search bar, settings page), but the process list still looks like the Windows 10 one ([Windows Latest, 2026-12-13](https://www.windowslatest.com/2026/12/13/windows-11s-task-manager-could-finally-replace-its-windows-10-era-process-list-with-winui/)).
- File Explorer is moving from DirectUI to WinUI, with a WinUI command bar ([Neowin](https://www.neowin.net/news/microsoft-may-soon-ditch-directui-and-move-to-xaml-winappsdk-on-next-gen-windows-11/)). Which parts of the file list are which is not confirmed.

So no toolkit gives 1:1 looks for free, because the stock apps are a mix. The pixel diff decides. For the WinUI parts the exact numbers (colors, sizes, corner radii, timing) are published in [microsoft/microsoft-ui-xaml](https://github.com/microsoft/microsoft-ui-xaml), so we read them instead of guessing from screenshots. For the rest we measure from captures.

## Startup mode: instant open or low memory

A setting, per component, so each person picks. It is designed in from the start because bolting it on later is harder.

| Level | What stays alive | Opening | Memory |
|-------|------------------|---------|--------|
| Off | Nothing, the program exits when the window closes | Cold start every time | Lowest |
| Light | A small hidden process with its memory trimmed | Wakes up and pages back in | Low |
| Full | A hidden process with the window and caches ready | Just shows the window | Highest |

The real sizes of these levels are unknown until measured. With option A the cold start may already be fast enough that Full buys little. For Explorer, Full may be needed to match the stock one, which is already running as part of the desktop (my understanding, unverified).

How it works: one program that either exits when its window closes or stays hidden. The launcher (SAFETY.md rule 3) first asks a running instance to show itself, and starts a new one only if there is none or it does not answer in time. A resident instance starts at sign-in through a setting that `reforge uninstall` removes. The hard parts are the handoff from the launcher to the running instance and making a woken window refresh its data (process list, folder contents) before it is shown. A hung resident instance must never block opening: fall back to a cold start, then to the stock component.

## Open decision: how components plug in

See COMPONENTS.md. Task Manager first: it is the safest place to prove the launcher, the manifest and the uninstall path before anything touches the shell.
