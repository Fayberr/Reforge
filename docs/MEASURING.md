# Measuring

Reforge makes two promises: it looks the same, and it is faster. Both are backed by measurements. Nothing here is called "1:1" or "faster" until the numbers are written down in this file.

## Looks: pixel parity

For every screen of a stock component we keep a local reference capture (gitignored under `references/`) and compare our output against it. "Exact" means zero differing pixels for the same data and settings, not "close". The first reference is the dark, German File Explorer window from local captures.

- Same machine, same Windows build, same data. Test data will live in `testdata/` (not created yet): a fixed
  folder tree, and a fixed set of processes for Task Manager where possible.
- Same window size and position, same theme, same accent color.
- Matrix: 100%, 125%, 150%, 200% scale, light and dark.
- Compare with a pixel diff and report two numbers per screen: how many pixels differ, and the
  largest local difference. The goal is zero, and every exception is listed and explained
  (live values such as a CPU percentage are masked out, for example).
- Captures are large and machine specific, so they stay out of git (`captures/`). The scripts and
  the fixtures are in git.

## Features: parity checklist

Each component gets a checklist built from the stock one: every tab, menu entry, shortcut, column,
right-click entry and setting. Every item is `missing`, `partial` or `done`, and is checked by hand
or by a test. Once work starts, the list lives next to the component (`apps/<name>/PARITY.md`).

## Speed: benchmarks

Metrics, per component:

| Metric | Meaning |
|--------|---------|
| Cold start | Launch to first visible window |
| Time to ready | Launch to the window responding to input and showing real data |
| Open large folder | Opening a folder with 100,000 files: first rows shown, and everything loaded |
| Scroll and resize | Frame times while scrolling a long list and resizing the window |
| Sort and filter | Time to re-sort or filter a large list |
| Idle cost | CPU, memory and handle count while sitting open and doing nothing |

Method:

- Stock and Reforge are measured on the **same machine, back to back**, with many runs each.
- Report the median and the slow end (95th percentile), never a single best run.
- Record the Windows build, CPU, RAM, disk type and whether the run was a cold start (after a
  reboot or a cache clear) or warm.
- Raw results go in `bench-results/` (not in git). A short summary table with the date and the
  machine goes in this file.

## Results

### File Explorer: Stock Windows 11 vs Reforge Explorer (2026-12-18)

Machine: Windows 11 build 26300.9711 (26H2), German, dark, 100 percent scale, Ryzen 7 5700X3D, 64 GB
RAM, RTX 3080 Ti, NVMe SSD, warm disk cache, invisible agent desktop. Full method and caveats in
local benchmark records.

| Scenario & metric | Stock median / p95 | Reforge median / p95 | Stock / Reforge |
|---|---:|---:|---:|
| `X:\.Development` (23 items, n=6): window visible | 458.7 / 473.2 ms | **44.4 / 47.5 ms** | **10.3x** |
| `X:\.Development`: body ready (list + nav pane settled) | 1,347.1 / 1,372.6 ms | **344.7 / 371.6 ms** | **3.9x** |
| `X:\.Development`: private memory / working set | 124.3 / 180.4 MB | **19.4 / 56.6 MB** | **6.4x / 3.2x** |
| `X:\.Development`: resize settle (n=48) | 73.5 / 81.1 ms | **20.7 / 26.6 ms** | **3.6x** |
| 10,000-file folder (n=5): window visible | 474.6 / 502.8 ms | **62.5 / 65.9 ms** | **7.6x** |
| 10,000-file folder: body ready (list + nav pane settled) | 1,437.7 / 1,495.6 ms | **366.6 / 448.1 ms** | **3.9x** |
| 10,000-file folder: private memory / working set | 129.2 / 185.4 MB | **22.2 / 58.5 MB** | **5.8x / 3.2x** |
| 10,000-file folder: resize settle (n=40) | 86.4 / 98.7 ms | **21.1 / 27.0 ms** | **4.1x** |
| Pixel parity (`X:\.Development`, dark, de-DE, 100%) | reference | list 1 px (excl. 7 `.ps1` drift rows), nav 0, status 0, command bar 0, tab chrome 0 | - |
