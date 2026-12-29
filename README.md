# Reforge

Faster, drop-in Rust replacements for Windows 11 components: File Explorer, Task Manager, Photos, Media Player, Quick Settings, a native CLI, and a management center.

Status: **Early development, usable daily on Windows 11 (x86_64).** Everything below is implemented except the full taskbar, Start, and notification replacements.

## Components

| Component | Binary | Status |
| --- | --- | --- |
| File Explorer | `reforge-explorer.exe` | Usable daily. Tabs, search, drag & drop, file ops, 8 view modes, async thumbnails, preview/details panes, shell namespaces (Recycle Bin, ZIP, Home, Gallery, Network, WSL, long paths). Reversible per-user folder hook plus optional watcher. |
| Task Manager | `reforge-taskmgr.exe` | All 7 tabs live (`Processes`, `Performance`, `App history`, `Startup apps`, `Users`, `Details`, `Services`), with a custom Windows 11 title bar. HKLM IFEO hook stays disabled by default. |
| Photos | `reforge-photos.exe` | Fast image viewer that reuses in-process PNG/WIC decoding and the thumbnail cache; custom title bar. Per-user hook ready (off by default). |
| Media Player | `reforge-player.exe` | Video player built on Windows Media Foundation (`IMFSourceReader`) and shared-mode WASAPI audio; custom title bar. Per-user hook ready (off by default). |
| Quick Settings | `reforge-quicksettings.exe` | Standalone borderless popup built on live Audio, Network, Bluetooth, DDC/CI brightness, Power, and Display APIs. |
| Faster CLI (`rf`) | `rf.exe` | A single 634 KB native Rust CLI that replaces slow shell lookups (`ps`, `svc`, `net`, `ls`, `cat`, `which`, `find`, `grep`, `du`, `kill`). |
| Reforge Center | `reforge-center.exe` | Management UI for inspecting components, toggling hooks and kill-switches, and checking logs. |
| Taskbar & flyouts | planned | Full shell replacement, plus the Start, Search, and Notifications flyouts, is not built yet. |

Full details per component live in [docs/COMPONENTS.md](docs/COMPONENTS.md).

## Highlights (measured on Windows 11)

- **File Explorer** vs stock `explorer.exe /separate` (interleaved end-to-end benchmarks): window visible **44 to 63 ms vs 459 to 475 ms (7.6x to 10.3x faster)**, list + navigation pane settled **345 to 367 ms vs 1,347 to 1,438 ms (3.9x faster)**, private memory **19 to 22 MB vs 124 to 129 MB (5.8x to 6.4x less)**, resize **21 ms vs 74 to 86 ms (3.6x to 4.1x faster)**.
- **Task Manager** (full 7-tab build vs stock `Taskmgr.exe`, n=5 interleaved): window visible **217 ms vs 1,283 ms (5.9x faster)**, private memory **21.7 MB vs 115.2 MB (5.3x less)**, handles **395 vs 1,274 (3.2x fewer)**.
- Benchmark methodology: [docs/MEASURING.md](docs/MEASURING.md).

## Principles

- **Drop-in and reversible.** No Windows system files are modified. Every hook is a documented setting that one command undoes. See [docs/SAFETY.md](docs/SAFETY.md).
- **Fall back to stock.** If a Reforge binary is missing or crashes during startup, the launcher falls back to the stock Windows component automatically.
- **Parity first.** Components aim to match stock Windows 11 behavior and layout closely before exploring custom designs.
- **Measured, not guessed.** Performance and visual parity claims are backed by repeatable measurements.

## Layout

```text
apps/       explorer, taskmgr, photos, player, quicksettings, gallery, center, rf, watcher
crates/     reforge-core, reforge-win, reforge-shell, reforge-ui, reforge-kit,
            reforge-procs, reforge-cli, reforge-launcher, reforge-bench
spikes/     standalone measurement programs
docs/       architecture, components, measuring, safety, file operations, foundation
```

Note: machine-specific reference screenshots and experiment logs are kept untracked locally under `references/` and `docs/experiments/`.

## Quick start (building)

The target is Windows 11 x86_64 (`x86_64-pc-windows-msvc`). Host unit tests and type checking work on Linux as well:

```sh
cargo test --workspace                                         # host tests
cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc -- -D warnings
cargo xwin build --release --target x86_64-pc-windows-msvc     # cross-build .exe files from Linux
cargo build --release                                          # native Windows build
```

List installed and available components and dry-run hooks with `reforge`:

```sh
reforge list
reforge status
reforge install explorer                                       # dry run by default
```

## Notes on assets

Some stock-style icon tables in `crates/reforge-kit/src/menu_icons/` ship as empty zero-pixel placeholders in this public repository, so no copyrighted Windows screenshot pixels are redistributed. Local builds can supply their own icon tables if needed.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for build commands, safety rules, and asset guidelines.

## License

Copyright 2026 Fayber. Licensed under the [Apache License, Version 2.0](LICENSE). See [NOTICE](NOTICE) for attribution notices.
