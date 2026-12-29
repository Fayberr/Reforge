//! Interactive Windows 11 dark-mode German Reforge Task Manager window.
//!
//! Built directly on `reforge_kit::app::AppWindow` with a background 1-second refresh thread,
//! virtualized Processes and Details grids, live Performance area chart, dark Fluent context
//! menus, hover fades, dwell tooltips, UI Automation, single-instance handoff, and atomic settings.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::classic::Classic;
use reforge_kit::{
    app::{self, AppHandler, AppWindow, HOVER_TIMER, PaintCtx, WindowConfig},
    color::{DirtyRect, blend_rgb},
    draw as hdraw,
    flyout_menu::{self, MenuEntry, MenuSpec},
    glyphs::Glyphs,
    hover::{HoverEngine, ROW_HOVER},
    scrollbar::{self, BarId, Orientation, ScrollBarsState},
    settings::{self, AsyncSaver, WindowRect},
    single,
    tooltip::TooltipStyle,
    uia::{self, NodeInfo, Provider, control},
    uitext::UiText,
};
use reforge_procs::{
    AppHistorySort, CpuTimes, DisplayRow, MemoryDetails, PerProcNetCollector, PerfCollector,
    PerfSample, ProcessMeta, ProcessPriority, ProcessRow, ServiceAction, ServiceEntry, Snapshot,
    SortColumn, StartupEntry, StartupStatus, SystemSummary, UserSessionRow,
    aggregate_user_sessions, apply_extra_metrics, compute_rows, control_service, cpu_times,
    disconnect_wts_session, extract_exe_path, format_bios_time_de, format_cpu_duration,
    format_mb_int_de, format_net_mbps_de, format_uptime, heat_level_cpu, heat_level_disk,
    heat_level_gpu, heat_level_memory, heat_level_net, last_bios_time_ms, list_services,
    list_startup_apps, list_wts_sessions, memory_details, memory_status, open_file_location,
    process_arch, process_description, process_eco_qos, process_exe_path, process_user_name,
    set_process_eco_qos, set_process_priority, set_startup_enabled, snapshot, system_cpu_percent,
    terminate_process, uptime_secs, windowed_pids,
};
use reforge_ui::{Canvas, TextSurface};
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::Gdi::ClientToScreen,
        Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
        UI::{
            Controls::{
                HIMAGELIST, ILD_TRANSPARENT, IMAGELISTDRAWPARAMS, ImageList_DrawIndirect,
                WM_MOUSELEAVE,
            },
            Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, VK_LBUTTON},
            Shell::{
                SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, SHFILEINFOW, SHGFI_SMALLICON,
                SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW, ShellExecuteExW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::PCWSTR,
};

use crate::{
    state::{
        self, GpuMemInfo, HitTarget, KeyAction, Layout, Page, PerfGraphWindow, PerfKind,
        ServiceSortColumn, StartupSortColumn, TaskMgrSettings, TaskMgrState, UserDisplayRow,
    },
    sys_ext, theme,
};

type R<T> = Result<T, Box<dyn std::error::Error>>;

const CLASS_NAME: &str = "ReforgeTaskManager";
const SINGLE_MAGIC: usize = 0x5246_5431; // "RFT1"
const WM_REFRESH: u32 = WM_APP + 1;
const SCROLL_DRAG_TIMER: usize = 0xF02B;

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_file_properties(path: &str) -> Result<(), String> {
    let verb = to_wide_null("properties");
    let file = to_wide_null(path);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: `info.cbSize` is initialized and both wide strings outlive the synchronous call.
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| e.to_string())
}

fn apply_topmost(hwnd: HWND, topmost: bool) {
    let insert_after = if topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    // SAFETY: updates z-order of our own top-level window without moving or resizing it.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

const MENU_END_TASK: usize = 1;
const MENU_OPEN_LOCATION: usize = 2;
const MENU_GO_TO_DETAILS: usize = 3;
const MENU_TOGGLE_GROUP: usize = 4;
const MENU_EFFICIENCY_MODE: usize = 5;
const MENU_STARTUP_ENABLE: usize = 10;
const MENU_STARTUP_DISABLE: usize = 11;
const MENU_STARTUP_OPEN_LOCATION: usize = 12;
const MENU_STARTUP_PROPERTIES: usize = 13;
const MENU_SVC_START: usize = 20;
const MENU_SVC_STOP: usize = 21;
const MENU_SVC_RESTART: usize = 22;
const MENU_SVC_GO_TO_DETAILS: usize = 23;
const MENU_SVC_SEARCH_ONLINE: usize = 24;
const MENU_MORE_REFRESH: usize = 30;
const MENU_MORE_TOPMOST: usize = 31;
const MENU_MORE_SETTINGS: usize = 32;
const MENU_MORE_RESMON: usize = 33;
const MENU_MORE_PERF_4MIN: usize = 34;
const MENU_MORE_PERF_60S: usize = 35;
const MENU_MORE_AH_PACKAGED: usize = 36;
const MENU_MORE_AH_ALL: usize = 37;
const MENU_DETAILS_PROPERTIES: usize = 40;
const MENU_DETAILS_SEARCH_ONLINE: usize = 41;
const MENU_HDR_MEM_VAL: usize = 50;
const MENU_HDR_MEM_PCT: usize = 51;
const MENU_HDR_DISK_VAL: usize = 52;
const MENU_HDR_DISK_PCT: usize = 53;
const MENU_HDR_NET_VAL: usize = 54;
const MENU_HDR_NET_PCT: usize = 55;
const MENU_AFFINITY_ALL: usize = 199;
const MENU_AFFINITY_BASE: usize = 200;
const MENU_PRIORITY_BASE: usize = 100;

const SEARCH_PLACEHOLDER: &str = "Nach Namen, Herausgeber oder PID suchen";
const DEFAULT_WIDTH: i32 = 1264;
const DEFAULT_HEIGHT: i32 = 792;

fn opaque_surface(bg: u32) -> TextSurface {
    TextSurface {
        premultiplied: bg,
        alpha: 255,
        backdrop: bg,
    }
}

/// Snapshot payload sent from the background refresh thread to the UI thread.
struct RefreshPayload {
    summary: SystemSummary,
    mem_details: Option<MemoryDetails>,
    rows: Vec<ProcessRow>,
    perf: Option<PerfSample>,
    gpu_mem: Option<GpuMemInfo>,
    user_sessions: Option<Vec<UserSessionRow>>,
    packaged_exes: Option<HashSet<String>>,
}

/// Thread-safe pending slots so async Startup/Services loads are never clobbered by ticks.
#[derive(Default)]
struct SharedPending {
    snapshot: Option<RefreshPayload>,
    startup_entries: Option<Vec<StartupEntry>>,
    services: Option<Vec<ServiceEntry>>,
    bios_time_ms: Option<Option<u32>>,
}

/// Shared UI-thread mirror read by the COM UIA provider.
#[derive(Clone, Debug)]
struct UiaMirror {
    page: Page,
    nav_collapsed: bool,
    width: i32,
    height: i32,
    rows: Vec<(String, RectKey, bool)>,
}

#[derive(Clone, Copy, Debug)]
struct RectKey {
    rect: DirtyRect,
}

thread_local! {
    static UIA_MIRROR: RefCell<UiaMirror> = const {
        RefCell::new(UiaMirror {
            page: Page::Processes,
            nav_collapsed: false,
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            rows: Vec::new(),
        })
    };
}

fn sync_uia_mirror(state: &TaskMgrState, layout: &Layout) {
    let area = layout.list_area(state.page);
    let mut rows = Vec::new();
    match state.page {
        Page::Processes => {
            let mut y = 0i32;
            for (idx, row) in state.display_rows.iter().enumerate() {
                let h = match row {
                    DisplayRow::CategoryHeader { .. } => theme::PROC_GROUP_H,
                    _ => theme::PROC_ROW_H,
                };
                let sy = area.y + y - state.scroll_px;
                y += h;
                if sy + h <= area.y || sy >= area.bottom() {
                    continue;
                }
                let name = match row {
                    DisplayRow::CategoryHeader { category, count } => {
                        format!("{} ({count})", state::category_label_de(*category))
                    }
                    DisplayRow::GroupHeader { name, count, .. } => format!("{name} ({count})"),
                    DisplayRow::SingleProcess(p) | DisplayRow::ChildProcess(p) => {
                        p.display_name.clone()
                    }
                };
                let selected = state.selected_row == Some(idx);
                rows.push((
                    name,
                    RectKey {
                        rect: (area.x, sy, area.right(), sy + h),
                    },
                    selected,
                ));
                if rows.len() >= 64 {
                    break;
                }
            }
        }
        Page::Details => {
            let first = (state.scroll_px / theme::DETAILS_ROW_H).max(0) as usize;
            let count = (area.h / theme::DETAILS_ROW_H + 2) as usize;
            for (idx, row) in state
                .details_rows
                .iter()
                .enumerate()
                .skip(first)
                .take(count)
            {
                let sy = area.y + idx as i32 * theme::DETAILS_ROW_H - state.scroll_px;
                if sy >= area.bottom() {
                    break;
                }
                rows.push((
                    row.name.clone(),
                    RectKey {
                        rect: (area.x, sy, area.right(), sy + theme::DETAILS_ROW_H),
                    },
                    state.selected_row == Some(idx),
                ));
                if rows.len() >= 64 {
                    break;
                }
            }
        }
        Page::AppHistory => {
            let first = (state.scroll_px / theme::APP_HISTORY_ROW_H).max(0) as usize;
            let count = (area.h / theme::APP_HISTORY_ROW_H + 2) as usize;
            for (idx, row) in state
                .app_history_rows
                .iter()
                .enumerate()
                .skip(first)
                .take(count)
            {
                let sy = area.y + idx as i32 * theme::APP_HISTORY_ROW_H - state.scroll_px;
                if sy >= area.bottom() {
                    break;
                }
                rows.push((
                    row.name.clone(),
                    RectKey {
                        rect: (area.x, sy, area.right(), sy + theme::APP_HISTORY_ROW_H),
                    },
                    state.selected_row == Some(idx),
                ));
                if rows.len() >= 64 {
                    break;
                }
            }
        }
        Page::Startup => {
            let first = (state.scroll_px / theme::STARTUP_ROW_H).max(0) as usize;
            let count = (area.h / theme::STARTUP_ROW_H + 2) as usize;
            for (idx, row) in state
                .startup_rows
                .iter()
                .enumerate()
                .skip(first)
                .take(count)
            {
                let sy = area.y + idx as i32 * theme::STARTUP_ROW_H - state.scroll_px;
                if sy >= area.bottom() {
                    break;
                }
                rows.push((
                    row.name.clone(),
                    RectKey {
                        rect: (area.x, sy, area.right(), sy + theme::STARTUP_ROW_H),
                    },
                    state.selected_row == Some(idx),
                ));
                if rows.len() >= 64 {
                    break;
                }
            }
        }
        Page::Users => {
            let first = (state.scroll_px / theme::USERS_ROW_H).max(0) as usize;
            let count = (area.h / theme::USERS_ROW_H + 2) as usize;
            for (idx, row) in state.user_rows.iter().enumerate().skip(first).take(count) {
                let sy = area.y + idx as i32 * theme::USERS_ROW_H - state.scroll_px;
                if sy >= area.bottom() {
                    break;
                }
                let name = match row {
                    UserDisplayRow::Session {
                        user_name,
                        process_count,
                        ..
                    } => format!("{user_name} ({process_count})"),
                    UserDisplayRow::Process(p) => p.display_name.clone(),
                };
                rows.push((
                    name,
                    RectKey {
                        rect: (area.x, sy, area.right(), sy + theme::USERS_ROW_H),
                    },
                    state.selected_row == Some(idx),
                ));
                if rows.len() >= 64 {
                    break;
                }
            }
        }
        Page::Services => {
            let first = (state.scroll_px / theme::SERVICES_ROW_H).max(0) as usize;
            let count = (area.h / theme::SERVICES_ROW_H + 2) as usize;
            for (idx, row) in state
                .service_rows
                .iter()
                .enumerate()
                .skip(first)
                .take(count)
            {
                let sy = area.y + idx as i32 * theme::SERVICES_ROW_H - state.scroll_px;
                if sy >= area.bottom() {
                    break;
                }
                rows.push((
                    row.name.clone(),
                    RectKey {
                        rect: (area.x, sy, area.right(), sy + theme::SERVICES_ROW_H),
                    },
                    state.selected_row == Some(idx),
                ));
                if rows.len() >= 64 {
                    break;
                }
            }
        }
        _ => {}
    }

    UIA_MIRROR.with(|m| {
        let mut guard = m.borrow_mut();
        guard.page = state.page;
        guard.nav_collapsed = state.nav_collapsed;
        guard.width = layout.width;
        guard.height = layout.height;
        guard.rows = rows;
    });
}

struct TaskMgrUia;

impl Provider for TaskMgrUia {
    fn describe(&self, hwnd: HWND, id: i32) -> Option<NodeInfo> {
        if id == uia::ROOT_ID {
            return uia::root_info(hwnd);
        }
        UIA_MIRROR.with(|m| {
            let guard = m.borrow();
            let layout = Layout::compute(guard.width, guard.height, guard.nav_collapsed);
            if id == 2 {
                return Some(NodeInfo::new(
                    SEARCH_PLACEHOLDER,
                    control::EDIT,
                    "FilterControl_AutoSuggestBox",
                    layout.search_box.to_dirty(),
                ));
            }
            if id == 3 {
                return Some(NodeInfo::new(
                    "Neuen Task ausf\u{00FC}hren",
                    control::BUTTON,
                    "RunNewTaskButton",
                    layout.run_task_btn.to_dirty(),
                ));
            }
            if id == 4 {
                return Some(NodeInfo::new(
                    "Task beenden",
                    control::BUTTON,
                    "EndTaskButton",
                    layout.end_task_btn.to_dirty(),
                ));
            }
            if (10..17).contains(&id) {
                let idx = (id - 10) as usize;
                let page = Page::NAV_ITEMS[idx];
                let mut info = NodeInfo::new(
                    page.label(),
                    control::LIST_ITEM,
                    "NavItem",
                    layout.nav_items[idx].to_dirty(),
                );
                info.selected = Some(guard.page == page);
                info.invokable = true;
                return Some(info);
            }
            if id >= 100 {
                let idx = (id - 100) as usize;
                let (name, rk, selected) = guard.rows.get(idx)?;
                let mut info = NodeInfo::new(
                    name.as_str(),
                    control::LIST_ITEM,
                    "TmViewItemSelector",
                    rk.rect,
                );
                info.selected = Some(*selected);
                return Some(info);
            }
            None
        })
    }

    fn children(&self, _hwnd: HWND, id: i32) -> Vec<i32> {
        if id != uia::ROOT_ID {
            return Vec::new();
        }
        let mut out = vec![2, 3, 4];
        out.extend(10..17);
        UIA_MIRROR.with(|m| {
            let count = m.borrow().rows.len();
            out.extend((0..count).map(|i| 100 + i as i32));
        });
        out
    }

    fn parent(&self, id: i32) -> Option<i32> {
        if id == uia::ROOT_ID {
            None
        } else {
            Some(uia::ROOT_ID)
        }
    }
}

static UIA_PROVIDER: TaskMgrUia = TaskMgrUia;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoverTarget {
    Hamburger,
    Nav(Page),
    MoreMenu,
    RunTask,
    EndTask,
    EfficiencyMode,
    StartupEnable,
    StartupDisable,
    StartupProperties,
    UsersDisconnect,
    UsersManage,
    ServiceStart,
    ServiceStop,
    ServiceRestart,
    OpenServices,
    AppHistoryReset,
    ColHeader(SortColumn),
    AppHistoryHeader(AppHistorySort),
    StartupHeader(StartupSortColumn),
    ServiceHeader(ServiceSortColumn),
    Row(usize),
    PerfCard(PerfKind),
    SettingsCard(usize),
}

struct FontSet {
    text_12: UiText,
    text_14: UiText,
    text_14_semi: UiText,
    classic_11: Classic,
    classic_12: Classic,
    classic_13: Classic,
    classic_16: Classic,
    classic_20: Classic,
    classic_28: Classic,
    glyph_9: Glyphs,
    glyph_10: Glyphs,
    glyph_12: Glyphs,
    glyph_16: Glyphs,
}

impl FontSet {
    fn new() -> Self {
        Self {
            text_12: UiText::new(12, 400),
            text_14: UiText::new(14, 400),
            text_14_semi: UiText::new(14, 600),
            classic_11: Classic::new(11),
            classic_12: Classic::new(12),
            classic_13: Classic::new(13),
            classic_16: Classic::new(16),
            classic_20: Classic::new(20),
            classic_28: Classic::new(28),
            glyph_9: Glyphs::new(9),
            glyph_10: Glyphs::new(10),
            glyph_12: Glyphs::new(12),
            glyph_16: Glyphs::new(16),
        }
    }
}

/// Incremental metadata cache holding PE descriptions, exe paths, owner user name, arch,
/// and UWP/MSIX package status keyed by `(pid, created)`.
#[derive(Clone, Debug)]
struct MetaEntry {
    desc: String,
    exe_path: Option<String>,
    meta: ProcessMeta,
    packaged: bool,
}

type MetaCache = HashMap<(u32, u64), MetaEntry>;

fn cache_names(cache: &MetaCache) -> HashMap<(u32, u64), (String, Option<String>)> {
    cache
        .iter()
        .map(|(&k, v)| (k, (v.desc.clone(), v.exe_path.clone())))
        .collect()
}

fn cache_metas(cache: &MetaCache) -> HashMap<(u32, u64), ProcessMeta> {
    cache.iter().map(|(&k, v)| (k, v.meta.clone())).collect()
}

fn cache_packaged_keys(cache: &MetaCache, snap: &Snapshot) -> HashSet<String> {
    let mut out = HashSet::new();
    for p in &snap.processes {
        if let Some(entry) = cache.get(&(p.pid, p.created))
            && entry.packaged
        {
            if let Some(ref path) = entry.exe_path {
                out.insert(path.to_lowercase());
            }
            out.insert(p.name.to_lowercase());
        }
    }
    out
}

fn logical_cores() -> u32 {
    thread::available_parallelism().map_or(1, |n| n.get()) as u32
}

fn fill_metadata_incremental(snap: &Snapshot, cache: &mut MetaCache, budget: usize) {
    let alive: HashSet<(u32, u64)> = snap.processes.iter().map(|p| (p.pid, p.created)).collect();
    cache.retain(|k, _| alive.contains(k));

    let mut fetched = 0usize;
    for p in &snap.processes {
        if fetched >= budget {
            break;
        }
        let key = (p.pid, p.created);
        if cache.contains_key(&key) {
            continue;
        }
        let exe_path = if p.pid == 0 {
            None
        } else {
            process_exe_path(p.pid)
        };
        let desc = exe_path
            .as_deref()
            .and_then(process_description)
            .unwrap_or_else(|| p.name.clone());
        let user_name =
            process_user_name(p.pid).or_else(|| (p.session == 0).then(|| "SYSTEM".to_string()));
        let arch = process_arch(p.pid);
        let eco_qos = process_eco_qos(p.pid);
        let packaged = sys_ext::is_packaged_app(p.pid);
        cache.insert(
            key,
            MetaEntry {
                desc,
                exe_path,
                meta: ProcessMeta {
                    user_name,
                    arch,
                    eco_qos,
                },
                packaged,
            },
        );
        fetched += 1;
    }
}

fn enrich_rows(rows: &mut [ProcessRow], cache: &MetaCache, perf: Option<&PerfSample>) {
    let metas = cache_metas(cache);
    let empty_net = HashMap::new();
    let empty_gpu = HashMap::new();
    let gpu_map = perf.map(|p| &p.gpu.per_pid).unwrap_or(&empty_gpu);
    let net_map = perf.map(|p| &p.net.per_pid).unwrap_or(&empty_net);
    apply_extra_metrics(rows, gpu_map, net_map, &metas);
}

fn capture_initial_snapshot() -> (
    RefreshPayload,
    Option<Snapshot>,
    Option<CpuTimes>,
    MetaCache,
) {
    let mut buf = Vec::new();
    let snap = snapshot(&mut buf).ok();
    let cpu = cpu_times().ok();
    let mem = memory_status().unwrap_or_default();
    let uptime = uptime_secs();
    let windowed = windowed_pids();
    let cores = logical_cores();
    let cache: MetaCache = HashMap::new();

    let payload = if let Some(ref s) = snap {
        let summary = SystemSummary::from_snapshot(s, 0.0, mem, cores, uptime);
        let mem_det = Some(memory_details(&mem));
        let names = cache_names(&cache);
        let mut rows = compute_rows(None, s, cores, &windowed, &names);
        enrich_rows(&mut rows, &cache, None);
        let wts = list_wts_sessions();
        let mut user_sessions = aggregate_user_sessions(&wts, &rows);
        let self_sam = process_user_name(std::process::id());
        let display = sys_ext::current_user_display_name();
        state::apply_user_display_name(&mut user_sessions, self_sam.as_deref(), display.as_deref());
        RefreshPayload {
            summary,
            mem_details: mem_det,
            rows,
            perf: None,
            gpu_mem: None,
            user_sessions: Some(user_sessions),
            packaged_exes: None,
        }
    } else {
        RefreshPayload {
            summary: SystemSummary {
                memory: mem,
                logical_cores: cores,
                uptime_secs: uptime,
                ..Default::default()
            },
            mem_details: Some(memory_details(&mem)),
            rows: Vec::new(),
            perf: None,
            gpu_mem: None,
            user_sessions: Some(Vec::new()),
            packaged_exes: None,
        }
    };

    (payload, snap, cpu, cache)
}

/// Capture rich data for `--render` (samples ~300 ms apart for live CPU/GPU/Disk/Net + metadata).
fn capture_render_snapshots(meta_budget: usize) -> Vec<RefreshPayload> {
    let mut buf = Vec::new();
    let cores = logical_cores();
    let mut cache: MetaCache = HashMap::new();
    let mut perf_collector = PerfCollector::new();
    let gpu_mem_collector = sys_ext::GpuMemCollector::new();
    let self_sam = process_user_name(std::process::id());
    let display_name = sys_ext::current_user_display_name();
    let mut out = Vec::new();

    let mut prev_snap = snapshot(&mut buf).ok();
    let mut prev_cpu = cpu_times().ok();
    if let Some(ref s) = prev_snap {
        fill_metadata_incremental(s, &mut cache, meta_budget);
    }

    for _ in 0..2 {
        thread::sleep(Duration::from_millis(300));
        let Ok(cur_snap) = snapshot(&mut buf) else {
            break;
        };
        let cur_cpu = cpu_times().ok();
        let cpu_pct = match (prev_cpu, cur_cpu) {
            (Some(a), Some(b)) => system_cpu_percent(a, b),
            _ => 0.0,
        };
        let perf = perf_collector.sample();
        let gpu_mem = gpu_mem_collector.sample();
        let mem = memory_status().unwrap_or_default();
        let uptime = uptime_secs();
        let windowed = windowed_pids();
        let summary = SystemSummary::from_snapshot(&cur_snap, cpu_pct, mem, cores, uptime);
        let mem_det = Some(memory_details(&mem));
        let names = cache_names(&cache);
        let mut rows = compute_rows(prev_snap.as_ref(), &cur_snap, cores, &windowed, &names);
        enrich_rows(&mut rows, &cache, Some(&perf));
        let wts = list_wts_sessions();
        let mut user_sessions = aggregate_user_sessions(&wts, &rows);
        state::apply_user_display_name(
            &mut user_sessions,
            self_sam.as_deref(),
            display_name.as_deref(),
        );
        let packaged_exes = Some(cache_packaged_keys(&cache, &cur_snap));
        out.push(RefreshPayload {
            summary,
            mem_details: mem_det,
            rows,
            perf: Some(perf),
            gpu_mem,
            user_sessions: Some(user_sessions),
            packaged_exes,
        });
        prev_snap = Some(cur_snap);
        prev_cpu = cur_cpu;
    }

    if out.is_empty() {
        let (p, _, _, _) = capture_initial_snapshot();
        out.push(p);
    }
    out
}

struct BackgroundSampler {
    stop: Arc<AtomicBool>,
    interval_ms: Arc<AtomicU64>,
    refresh_startup: Arc<AtomicBool>,
    refresh_services: Arc<AtomicBool>,
    wake_tx: mpsc::Sender<()>,
    handle: Option<JoinHandle<()>>,
}

impl BackgroundSampler {
    fn start(
        hwnd: HWND,
        slot: Arc<Mutex<SharedPending>>,
        mut prev_snap: Option<Snapshot>,
        mut prev_cpu: Option<CpuTimes>,
        mut cache: MetaCache,
        initial_interval_ms: u64,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let interval_ms = Arc::new(AtomicU64::new(initial_interval_ms));
        let interval_bg = Arc::clone(&interval_ms);
        let refresh_startup = Arc::new(AtomicBool::new(true));
        let refresh_startup_bg = Arc::clone(&refresh_startup);
        let refresh_services = Arc::new(AtomicBool::new(true));
        let refresh_services_bg = Arc::clone(&refresh_services);
        let (wake_tx, wake_rx) = mpsc::channel::<()>();
        let hwnd_raw = hwnd.0 as isize;

        let handle = thread::Builder::new()
            .name("reforge-tm-sampler".into())
            .spawn(move || {
                let mut buf = Vec::with_capacity(1 << 20);
                let cores = logical_cores();
                let mut perf_collector = PerfCollector::new();
                let gpu_mem_collector = sys_ext::GpuMemCollector::new();
                let self_sam = process_user_name(std::process::id());
                let display_name = sys_ext::current_user_display_name();
                let mut first_tick = true;
                let mut bios_loaded = false;
                while !stop_bg.load(Ordering::Acquire) {
                    if first_tick {
                        // Brief initial wait so the first refresh shows live CPU/GPU/Disk/Net.
                        let _ = wake_rx.recv_timeout(Duration::from_millis(250));
                        first_tick = false;
                        if stop_bg.load(Ordering::Acquire) {
                            break;
                        }
                    } else {
                        let ms = interval_bg.load(Ordering::Acquire);
                        if ms == 0 {
                            // Paused: block until woken by refresh or interval change.
                            let _ = wake_rx.recv();
                        } else {
                            let _ = wake_rx.recv_timeout(Duration::from_millis(ms));
                        }
                        if stop_bg.load(Ordering::Acquire) {
                            break;
                        }
                    }

                    let bios_time_ms = if !bios_loaded {
                        bios_loaded = true;
                        Some(last_bios_time_ms())
                    } else {
                        None
                    };
                    let startup_entries = if refresh_startup_bg.swap(false, Ordering::AcqRel) {
                        Some(list_startup_apps())
                    } else {
                        None
                    };
                    let services = if refresh_services_bg.swap(false, Ordering::AcqRel) {
                        Some(list_services().unwrap_or_default())
                    } else {
                        None
                    };

                    let snap_payload = if let Ok(cur_snap) = snapshot(&mut buf) {
                        fill_metadata_incremental(&cur_snap, &mut cache, 28);
                        let cur_cpu = cpu_times().ok();
                        let cpu_pct = match (prev_cpu, cur_cpu) {
                            (Some(a), Some(b)) => system_cpu_percent(a, b),
                            _ => 0.0,
                        };
                        let perf = perf_collector.sample();
                        let gpu_mem = gpu_mem_collector.sample();
                        let mem = memory_status().unwrap_or_default();
                        let uptime = uptime_secs();
                        let windowed = windowed_pids();
                        let summary =
                            SystemSummary::from_snapshot(&cur_snap, cpu_pct, mem, cores, uptime);
                        let mem_det = Some(memory_details(&mem));
                        let names = cache_names(&cache);
                        let mut rows =
                            compute_rows(prev_snap.as_ref(), &cur_snap, cores, &windowed, &names);
                        enrich_rows(&mut rows, &cache, Some(&perf));
                        let wts = list_wts_sessions();
                        let mut user_sessions = aggregate_user_sessions(&wts, &rows);
                        state::apply_user_display_name(
                            &mut user_sessions,
                            self_sam.as_deref(),
                            display_name.as_deref(),
                        );
                        let packaged_exes = Some(cache_packaged_keys(&cache, &cur_snap));
                        prev_snap = Some(cur_snap);
                        prev_cpu = cur_cpu;
                        Some(RefreshPayload {
                            summary,
                            mem_details: mem_det,
                            rows,
                            perf: Some(perf),
                            gpu_mem,
                            user_sessions: Some(user_sessions),
                            packaged_exes,
                        })
                    } else {
                        None
                    };

                    if let Ok(mut guard) = slot.lock() {
                        if let Some(p) = snap_payload {
                            guard.snapshot = Some(p);
                        }
                        if let Some(s) = startup_entries {
                            guard.startup_entries = Some(s);
                        }
                        if let Some(sv) = services {
                            guard.services = Some(sv);
                        }
                        if let Some(bt) = bios_time_ms {
                            guard.bios_time_ms = Some(bt);
                        }
                    }
                    let target = HWND(hwnd_raw as *mut _);
                    // SAFETY: posting a custom message to the live UI thread window is safe.
                    unsafe {
                        let _ = PostMessageW(Some(target), WM_REFRESH, WPARAM(0), LPARAM(0));
                    }
                }
            })
            .ok();

        Self {
            stop,
            interval_ms,
            refresh_startup,
            refresh_services,
            wake_tx,
            handle,
        }
    }

    fn set_interval_ms(&self, ms: u64) {
        self.interval_ms.store(ms, Ordering::Release);
        let _ = self.wake_tx.send(());
    }

    fn request_refresh(&self) {
        let _ = self.wake_tx.send(());
    }

    fn request_refresh_all(&self) {
        self.refresh_startup.store(true, Ordering::Release);
        self.refresh_services.store(true, Ordering::Release);
        let _ = self.wake_tx.send(());
    }

    fn request_startup_refresh(&self) {
        self.refresh_startup.store(true, Ordering::Release);
        let _ = self.wake_tx.send(());
    }

    fn request_services_refresh(&self) {
        self.refresh_services.store(true, Ordering::Release);
        let _ = self.wake_tx.send(());
    }

    fn services_refresh_handle(&self) -> (Arc<AtomicBool>, mpsc::Sender<()>) {
        (Arc::clone(&self.refresh_services), self.wake_tx.clone())
    }

    /// Tell the thread to finish without waiting for it. While the window exists its thread must
    /// stay free to answer the sampler, so the join happens when the sampler is dropped.
    fn signal_stop(&self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.wake_tx.send(());
    }

    fn stop(&mut self) {
        self.signal_stop();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for BackgroundSampler {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Cached small (16x16) Windows system icon indices for process rows.
///
/// `SHGetFileInfoW` is only called when warming the cache after a snapshot arrives, never during
/// painting. Unreachable or protected processes fall back to the generic `.exe` icon index.
struct ProcessIcons {
    image_list: Option<HIMAGELIST>,
    default_exe_index: Option<i32>,
    services_index: Option<i32>,
    by_path: HashMap<String, i32>,
    by_pid: HashMap<u32, i32>,
}

impl ProcessIcons {
    fn new() -> Self {
        let mut sfi = SHFILEINFOW::default();
        let ext: Vec<u16> = ".exe\0".encode_utf16().collect();
        // SAFETY: `ext` is NUL-terminated UTF-16 and `sfi` has the documented struct size.
        let himl_raw = unsafe {
            SHGetFileInfoW(
                PCWSTR(ext.as_ptr()),
                FILE_ATTRIBUTE_NORMAL,
                Some(&mut sfi),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES,
            )
        };
        let (image_list, default_exe_index) = if himl_raw != 0 {
            (Some(HIMAGELIST(himl_raw as isize)), Some(sfi.iIcon))
        } else {
            (None, None)
        };
        let mut icons = Self {
            image_list,
            default_exe_index,
            services_index: None,
            by_path: HashMap::new(),
            by_pid: HashMap::new(),
        };
        // Resolved once here so painting never calls into the shell.
        if let Ok(root) = std::env::var("SystemRoot") {
            icons.services_index = icons.resolve_path(&format!("{root}\\System32\\services.msc"));
        }
        icons
    }

    /// Draws the services icon; false when Windows did not provide one.
    fn draw_services(&self, canvas: &Canvas, x: i32, y: i32) -> bool {
        match (self.image_list, self.services_index) {
            (Some(_), Some(index)) if Some(index) != self.default_exe_index => {
                self.draw_index(canvas, index, x, y);
                true
            }
            _ => false,
        }
    }

    fn resolve_path(&mut self, exe_path: &str) -> Option<i32> {
        let key = exe_path.to_ascii_lowercase();
        if let Some(&idx) = self.by_path.get(&key) {
            return Some(idx);
        }
        let path_w: Vec<u16> = exe_path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut sfi = SHFILEINFOW::default();
        // SAFETY: `path_w` is NUL-terminated UTF-16 and `sfi` is initialized with exact size.
        let res = unsafe {
            SHGetFileInfoW(
                PCWSTR(path_w.as_ptr()),
                FILE_ATTRIBUTE_NORMAL,
                Some(&mut sfi),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_SYSICONINDEX | SHGFI_SMALLICON,
            )
        };
        let idx = if res != 0 {
            sfi.iIcon
        } else {
            self.default_exe_index?
        };
        self.by_path.insert(key, idx);
        Some(idx)
    }

    fn warm_from_rows(&mut self, rows: &[ProcessRow]) {
        if self.image_list.is_none() {
            return;
        }
        self.by_pid.clear();
        for row in rows {
            let idx = row
                .exe_path
                .as_deref()
                .and_then(|p| self.resolve_path(p))
                .or(self.default_exe_index);
            if let Some(i) = idx {
                self.by_pid.insert(row.pid, i);
            }
        }
    }

    fn warm_from_startup(&mut self, entries: &[StartupEntry]) {
        if self.image_list.is_none() {
            return;
        }
        for e in entries {
            if let Some(path) = extract_exe_path(&e.command) {
                let _ = self.resolve_path(&path);
            }
        }
    }

    fn draw_index(&self, canvas: &Canvas, index: i32, x: i32, y: i32) {
        const CLR_NONE: u32 = 0xFFFF_FFFF;
        let Some(list) = self.image_list else {
            return;
        };
        let params = IMAGELISTDRAWPARAMS {
            cbSize: std::mem::size_of::<IMAGELISTDRAWPARAMS>() as u32,
            himl: list,
            i: index,
            hdcDst: canvas.hdc(),
            x,
            y,
            cx: 16,
            cy: 16,
            rgbBk: COLORREF(CLR_NONE),
            rgbFg: COLORREF(CLR_NONE),
            fStyle: ILD_TRANSPARENT.0,
            ..Default::default()
        };
        // SAFETY: `list` is the process-wide shell small image list and `canvas.hdc()` is live.
        unsafe {
            let _ = ImageList_DrawIndirect(&params);
        }
    }

    fn draw_for_pid(&self, canvas: &Canvas, pid: u32, x: i32, y: i32) {
        if let Some(index) = self.by_pid.get(&pid).copied().or(self.default_exe_index) {
            self.draw_index(canvas, index, x, y);
        }
    }

    fn draw_for_path(&self, canvas: &Canvas, exe_path: Option<&str>, x: i32, y: i32) {
        let index = exe_path
            .and_then(|p| self.by_path.get(&p.to_ascii_lowercase()).copied())
            .or(self.default_exe_index);
        if let Some(idx) = index {
            self.draw_index(canvas, idx, x, y);
        }
    }
}

enum MenuContext {
    Process {
        pid: u32,
        name: String,
        exe_path: Option<String>,
        group: Option<(String, bool)>,
        affinity: Option<(usize, usize)>,
    },
    ProcessHeader,
    Startup {
        entry: StartupEntry,
        exe_path: Option<String>,
    },
    Service {
        name: String,
        pid: Option<u32>,
    },
    PerfChart,
    More,
}

struct TaskMgrHandler {
    state: TaskMgrState,
    layout: Layout,
    fonts: FontSet,
    icons: ProcessIcons,
    scrollbars: ScrollBarsState,
    drag_timer_active: bool,
    resizing_col: Option<(usize, i32, i32)>,
    pending_refresh: Arc<Mutex<SharedPending>>,
    sampler: Option<BackgroundSampler>,
    last_history_tick: Instant,
    initial_snap: Option<Snapshot>,
    initial_cpu: Option<CpuTimes>,
    initial_cache: MetaCache,
    start_sampler: bool,
    saver: Option<AsyncSaver<TaskMgrSettings>>,
    menu_context: Option<MenuContext>,
    last_payload: String,
}

impl TaskMgrHandler {
    fn new(
        settings: &TaskMgrSettings,
        initial: RefreshPayload,
        initial_snap: Option<Snapshot>,
        initial_cpu: Option<CpuTimes>,
        initial_cache: MetaCache,
        saver: Option<AsyncSaver<TaskMgrSettings>>,
        start_sampler: bool,
    ) -> Self {
        let mut state = TaskMgrState::from_settings(settings);
        let layout = Layout::compute_with_cols(
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            settings.nav_collapsed,
            state.proc_col_widths,
        );
        let vh = layout.list_area(state.page).h;
        state.cpu_hw = sys_ext::query_cpu_hw_info(initial.summary.logical_cores);
        if let Some(det) = initial.mem_details {
            state.mem_details = det;
        }
        if let Some(gm) = initial.gpu_mem {
            state.gpu_mem = Some(gm);
        }
        if let Some(perf) = initial.perf {
            state.apply_perf(perf);
        }
        if let Some(pkgs) = initial.packaged_exes {
            state.set_packaged_exes(pkgs);
        }
        state.apply_snapshot(initial.summary, initial.rows, vh);
        if let Some(sessions) = initial.user_sessions {
            state.set_user_sessions(sessions, vh);
        }
        let mut icons = ProcessIcons::new();
        icons.warm_from_rows(&state.rows);
        sync_uia_mirror(&state, &layout);

        Self {
            state,
            layout,
            fonts: FontSet::new(),
            icons,
            scrollbars: ScrollBarsState::default(),
            drag_timer_active: false,
            resizing_col: None,
            pending_refresh: Arc::new(Mutex::new(SharedPending::default())),
            sampler: None,
            last_history_tick: Instant::now(),
            initial_snap,
            initial_cpu,
            initial_cache,
            start_sampler,
            saver,
            menu_context: None,
            last_payload: String::new(),
        }
    }

    fn save_async(&self, hwnd: HWND) {
        if let Some(saver) = &self.saver {
            saver.save_async(self.state.to_settings(app::window_placement(hwnd)));
        }
    }

    fn recompute_layout(&mut self, w: i32, h: i32) {
        self.layout =
            Layout::compute_with_cols(w, h, self.state.nav_collapsed, self.state.proc_col_widths);
        self.state
            .clamp_scroll(self.layout.list_area(self.state.page).h);
        sync_uia_mirror(&self.state, &self.layout);
    }

    fn run_new_task(&mut self) {
        if let Err(e) = Command::new("explorer.exe")
            .arg("shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}")
            .spawn()
        {
            self.state.status_message =
                Some(format!("Dialog konnte nicht ge\u{00F6}ffnet werden: {e}"));
        }
    }

    fn open_services_msc(&mut self) {
        if let Err(e) = Command::new("cmd")
            .args(["/c", "start", "", "services.msc"])
            .spawn()
        {
            self.state.status_message =
                Some(format!("Dienste konnten nicht ge\u{00F6}ffnet werden: {e}"));
        }
    }

    fn toggle_eco_qos(&mut self, hwnd: HWND, pid: u32) {
        let currently_eco = self
            .state
            .rows
            .iter()
            .find(|r| r.pid == pid)
            .is_some_and(|r| r.eco_qos);
        match set_process_eco_qos(pid, !currently_eco) {
            Ok(()) => {
                if let Some(r) = self.state.rows.iter_mut().find(|r| r.pid == pid) {
                    r.eco_qos = !currently_eco;
                }
                self.state
                    .rebuild_views(self.layout.list_area(self.state.page).h);
                self.state.status_message = None;
                if let Some(sampler) = &self.sampler {
                    sampler.request_refresh();
                }
            }
            Err(e) => {
                self.state.status_message =
                    Some(format!("Effizienzmodus nicht ge\u{00E4}ndert: {e}"));
            }
        }
        app::invalidate(hwnd);
    }

    fn set_priority(&mut self, hwnd: HWND, pid: u32, prio: ProcessPriority) {
        match set_process_priority(pid, prio) {
            Ok(()) => {
                self.state.status_message = None;
            }
            Err(e) => {
                self.state.status_message =
                    Some(format!("Priorit\u{00E4}t nicht ge\u{00E4}ndert: {e}"));
            }
        }
        app::invalidate(hwnd);
    }

    fn open_more_menu(&self, hwnd: HWND) {
        let r = self.layout.more_btn;
        let mut pt = POINT {
            x: r.x,
            y: r.bottom(),
        };
        // SAFETY: converts our own window's client point to screen coordinates.
        unsafe {
            let _ = ClientToScreen(hwnd, &mut pt);
            let _ = PostMessageW(
                Some(hwnd),
                WM_CONTEXTMENU,
                WPARAM(hwnd.0 as usize),
                LPARAM((((pt.y as u16) as isize) << 16) | ((pt.x as u16) as isize)),
            );
        }
    }

    fn open_resource_monitor(&mut self) {
        if let Err(e) = Command::new("perfmon.exe").arg("/res").spawn() {
            self.state.status_message =
                Some(format!("Ressourcenmonitor nicht ge\u{00F6}ffnet: {e}"));
        }
    }

    fn open_user_accounts(&mut self) {
        if let Err(e) = Command::new("control.exe").arg("userpasswords2").spawn() {
            self.state.status_message = Some(format!("Benutzerkonten nicht ge\u{00F6}ffnet: {e}"));
        }
    }

    fn disconnect_selected_user(&mut self, hwnd: HWND) {
        if let Some((sid, _)) = self.state.selected_user_session() {
            if let Err(e) = disconnect_wts_session(sid) {
                self.state.status_message = Some(format!("Trennen fehlgeschlagen: {e}"));
            } else {
                self.state.status_message = None;
                if let Some(sampler) = &self.sampler {
                    sampler.request_refresh();
                }
            }
            app::invalidate(hwnd);
        }
    }

    fn end_task(&mut self, hwnd: HWND, pid: u32) {
        match terminate_process(pid) {
            Ok(()) => {
                self.state.status_message = None;
                if let Some(sampler) = &self.sampler {
                    sampler.request_refresh();
                }
            }
            Err(e) => {
                self.state.status_message = Some(format!("Task {pid} nicht beendet: {e}"));
            }
        }
        app::invalidate(hwnd);
    }

    fn stop_drag_timer(&mut self, hwnd: HWND) {
        if self.drag_timer_active {
            // SAFETY: stops our own scrollbar drag timer.
            unsafe {
                let _ = KillTimer(Some(hwnd), SCROLL_DRAG_TIMER);
            }
            self.drag_timer_active = false;
        }
        self.scrollbars.cancel();
    }

    fn set_startup_state(&mut self, hwnd: HWND, entry: StartupEntry, enabled: bool) {
        if let Err(e) = set_startup_enabled(&entry, enabled) {
            eprintln!(
                "reforge-taskmgr: set_startup_enabled({}, {enabled}) failed: {e}",
                entry.name
            );
            self.state.status_message = Some(format!("Autostart nicht ge\u{00E4}ndert: {e}"));
        } else {
            self.state.status_message = None;
        }
        let entries = list_startup_apps();
        self.icons.warm_from_startup(&entries);
        let vh = self.layout.list_area(Page::Startup).h;
        self.state.set_startup_entries(entries, vh);
        if let Some(pos) = self.state.startup_rows.iter().position(|e| {
            e.reg_scope == entry.reg_scope && e.reg_value_name == entry.reg_value_name
        }) {
            self.state.select_row(pos);
        }
        sync_uia_mirror(&self.state, &self.layout);
        app::invalidate(hwnd);
    }

    fn dispatch_service_action(&mut self, name: String, action: ServiceAction) {
        let refresh = self
            .sampler
            .as_ref()
            .map(BackgroundSampler::services_refresh_handle);
        let _ = thread::Builder::new()
            .name("reforge-tm-svc".into())
            .spawn(move || {
                if let Err(e) = control_service(&name, action) {
                    eprintln!("reforge-taskmgr: control_service({name}, {action:?}) failed: {e}");
                }
                if let Some((flag, tx)) = refresh {
                    flag.store(true, Ordering::Release);
                    let _ = tx.send(());
                }
            });
    }

    fn build_context_menu(&mut self, client_pt: POINT) -> Option<MenuSpec> {
        // Triggered from the command bar `...` MoreButton.
        if self.state.page != Page::Settings {
            let mb = self.layout.more_btn;
            if client_pt.x >= mb.x - 4
                && client_pt.x <= mb.right() + 4
                && client_pt.y >= mb.y
                && client_pt.y <= mb.bottom() + 4
            {
                let mut entries = vec![
                    MenuEntry::item(MENU_MORE_REFRESH, "Aktualisieren").icon('\u{E72C}'),
                    MenuEntry::item(MENU_MORE_RESMON, "Ressourcenmonitor \u{00F6}ffnen")
                        .icon('\u{E9D9}'),
                ];
                if self.state.page == Page::Performance {
                    entries.push(MenuEntry::Separator);
                    entries.push(
                        MenuEntry::item(MENU_MORE_PERF_4MIN, "Diagramm: 4 Minuten")
                            .check(self.state.perf_window == PerfGraphWindow::Minutes4),
                    );
                    entries.push(
                        MenuEntry::item(MENU_MORE_PERF_60S, "Diagramm: 60 Sekunden")
                            .check(self.state.perf_window == PerfGraphWindow::Seconds60),
                    );
                } else if self.state.page == Page::AppHistory {
                    entries.push(MenuEntry::Separator);
                    entries.push(
                        MenuEntry::item(MENU_MORE_AH_PACKAGED, "Nur verpackte Apps")
                            .check(self.state.app_history_only_packaged),
                    );
                    entries.push(
                        MenuEntry::item(MENU_MORE_AH_ALL, "Alle Prozesse")
                            .check(!self.state.app_history_only_packaged),
                    );
                }
                entries.push(MenuEntry::Separator);
                entries.push(
                    MenuEntry::item(MENU_MORE_TOPMOST, "Immer im Vordergrund")
                        .check(self.state.always_on_top),
                );
                entries.push(
                    MenuEntry::item(MENU_MORE_SETTINGS, "Einstellungen \u{00F6}ffnen")
                        .icon('\u{E713}'),
                );
                self.menu_context = Some(MenuContext::More);
                return Some(MenuSpec::new(entries));
            }
        }

        // Right-click on Performance chart switches between 4 Minuten and 60 Sekunden.
        if self.state.page == Page::Performance
            && self.layout.perf_chart.contains(client_pt.x, client_pt.y)
        {
            let entries = vec![
                MenuEntry::item(MENU_MORE_PERF_4MIN, "Zeitraum: 4 Minuten")
                    .check(self.state.perf_window == PerfGraphWindow::Minutes4),
                MenuEntry::item(MENU_MORE_PERF_60S, "Zeitraum: 60 Sekunden")
                    .check(self.state.perf_window == PerfGraphWindow::Seconds60),
                MenuEntry::Separator,
                MenuEntry::item(MENU_MORE_RESMON, "Ressourcenmonitor \u{00F6}ffnen")
                    .icon('\u{E9D9}'),
            ];
            self.menu_context = Some(MenuContext::PerfChart);
            return Some(MenuSpec::new(entries));
        }

        // Right-click on Processes column header opens Ressourcenwerte (Werte / Prozentsätze).
        if self.state.page == Page::Processes
            && self
                .layout
                .proc_header_bar
                .contains(client_pt.x, client_pt.y)
        {
            let res_items = vec![
                MenuEntry::item(MENU_HDR_MEM_VAL, "Arbeitsspeicher: Werte (MB)")
                    .check(!self.state.mem_as_percent),
                MenuEntry::item(MENU_HDR_MEM_PCT, "Arbeitsspeicher: Prozents\u{00E4}tze (%)")
                    .check(self.state.mem_as_percent),
                MenuEntry::Separator,
                MenuEntry::item(MENU_HDR_DISK_VAL, "Datentr\u{00E4}ger: Werte (MB/s)")
                    .check(!self.state.disk_as_percent),
                MenuEntry::item(
                    MENU_HDR_DISK_PCT,
                    "Datentr\u{00E4}ger: Prozents\u{00E4}tze (%)",
                )
                .check(self.state.disk_as_percent),
                MenuEntry::Separator,
                MenuEntry::item(MENU_HDR_NET_VAL, "Netzwerk: Werte (MBit/s)")
                    .check(!self.state.net_as_percent),
                MenuEntry::item(MENU_HDR_NET_PCT, "Netzwerk: Prozents\u{00E4}tze (%)")
                    .check(self.state.net_as_percent),
            ];
            let entries = vec![MenuEntry::item(0, "Ressourcenwerte").submenu(res_items)];
            self.menu_context = Some(MenuContext::ProcessHeader);
            return Some(MenuSpec::new(entries));
        }

        let hit = self.layout.hit_test(&self.state, client_pt.x, client_pt.y);
        let idx = match hit {
            HitTarget::Row(i) | HitTarget::RowChevron(i) => i,
            _ => return None,
        };
        self.state.select_row(idx);

        if self.state.page == Page::Startup {
            let entry = self.state.selected_startup_entry()?.clone();
            let exe_path = extract_exe_path(&entry.command);
            let entries = vec![
                MenuEntry::item(MENU_STARTUP_ENABLE, "Aktivieren")
                    .icon('\u{E73E}')
                    .enabled(entry.status == StartupStatus::Disabled),
                MenuEntry::item(MENU_STARTUP_DISABLE, "Deaktivieren")
                    .icon('\u{E711}')
                    .enabled(entry.status == StartupStatus::Enabled),
                MenuEntry::Separator,
                MenuEntry::item(MENU_STARTUP_OPEN_LOCATION, "Dateipfad \u{00F6}ffnen")
                    .icon('\u{E838}')
                    .enabled(exe_path.is_some()),
                MenuEntry::item(MENU_STARTUP_PROPERTIES, "Eigenschaften")
                    .icon('\u{E946}')
                    .enabled(exe_path.is_some()),
            ];
            self.menu_context = Some(MenuContext::Startup { entry, exe_path });
            return Some(MenuSpec::new(entries));
        }

        if self.state.page == Page::Services {
            let svc = self.state.selected_service()?.clone();
            let can_start = self.state.can_start_service();
            let can_stop = self.state.can_stop_service();
            let can_restart = self.state.can_restart_service();
            let entries = vec![
                MenuEntry::item(MENU_SVC_START, "Starten")
                    .icon('\u{E768}')
                    .enabled(can_start),
                MenuEntry::item(MENU_SVC_STOP, "Beenden")
                    .icon('\u{E71A}')
                    .enabled(can_stop),
                MenuEntry::item(MENU_SVC_RESTART, "Neu starten")
                    .icon('\u{E72C}')
                    .enabled(can_restart),
                MenuEntry::Separator,
                MenuEntry::item(MENU_SVC_GO_TO_DETAILS, "Zu Details wechseln")
                    .icon('\u{E8FD}')
                    .enabled(svc.pid.is_some()),
                MenuEntry::item(MENU_SVC_SEARCH_ONLINE, "Online suchen").icon('\u{E721}'),
            ];
            self.menu_context = Some(MenuContext::Service {
                name: svc.name,
                pid: svc.pid,
            });
            return Some(MenuSpec::new(entries));
        }

        let pid = self.state.selected_process_pid()?;
        let proc_name = self
            .state
            .rows
            .iter()
            .find(|r| r.pid == pid)
            .map(|r| r.name.clone())
            .unwrap_or_default();
        let exe_path = self.state.selected_exe_path();
        let group = self.state.selected_group_key();
        let is_eco = self
            .state
            .rows
            .iter()
            .find(|r| r.pid == pid)
            .is_some_and(|r| r.eco_qos);
        let affinity = if self.state.page == Page::Details {
            sys_ext::get_process_affinity_mask(pid).ok()
        } else {
            None
        };

        let mut entries = Vec::new();
        if let Some((_, expanded)) = &group {
            let label = if *expanded { "Reduzieren" } else { "Erweitern" };
            entries.push(MenuEntry::item(MENU_TOGGLE_GROUP, label));
            entries.push(MenuEntry::Separator);
        }
        entries.push(MenuEntry::item(MENU_END_TASK, "Task beenden").icon('\u{E711}'));
        entries.push(
            MenuEntry::item(MENU_EFFICIENCY_MODE, "Effizienzmodus")
                .icon('\u{E8BE}')
                .check(is_eco),
        );
        if self.state.page == Page::Details {
            let prio_items: Vec<MenuEntry> = ProcessPriority::ALL
                .iter()
                .enumerate()
                .map(|(i, p)| MenuEntry::item(MENU_PRIORITY_BASE + i, p.label_de()))
                .collect();
            entries.push(MenuEntry::item(0, "Priorit\u{00E4}t festlegen").submenu(prio_items));

            let mut aff_items = Vec::new();
            if let Some((proc_mask, sys_mask)) = affinity {
                let all_on = (proc_mask & sys_mask) == sys_mask;
                aff_items
                    .push(MenuEntry::item(MENU_AFFINITY_ALL, "Alle Prozessoren").check(all_on));
                aff_items.push(MenuEntry::Separator);
                let max_bits = (self.state.summary.logical_cores as usize).clamp(1, 32);
                for cpu_i in 0..max_bits {
                    let bit = 1usize << cpu_i;
                    if (sys_mask & bit) != 0 {
                        aff_items.push(
                            MenuEntry::item(MENU_AFFINITY_BASE + cpu_i, format!("CPU {cpu_i}"))
                                .check((proc_mask & bit) != 0),
                        );
                    }
                }
            }
            entries.push(
                MenuEntry::item(0, "Zugeh\u{00F6}rigkeit festlegen")
                    .enabled(!aff_items.is_empty())
                    .submenu(aff_items),
            );
        }
        entries.push(
            MenuEntry::item(MENU_OPEN_LOCATION, "Dateipfad \u{00F6}ffnen")
                .icon('\u{E838}')
                .enabled(exe_path.is_some()),
        );
        if self.state.page == Page::Details {
            entries.push(
                MenuEntry::item(MENU_DETAILS_PROPERTIES, "Eigenschaften")
                    .icon('\u{E946}')
                    .enabled(exe_path.is_some()),
            );
            entries.push(
                MenuEntry::item(MENU_DETAILS_SEARCH_ONLINE, "Online suchen").icon('\u{E721}'),
            );
        }
        if self.state.page == Page::Processes {
            entries.push(MenuEntry::Separator);
            entries
                .push(MenuEntry::item(MENU_GO_TO_DETAILS, "Zu Details wechseln").icon('\u{E8FD}'));
        }

        self.menu_context = Some(MenuContext::Process {
            pid,
            name: proc_name,
            exe_path,
            group,
            affinity,
        });
        Some(MenuSpec::new(entries))
    }

    fn draw_vector_icon(canvas: &mut Canvas, icon: crate::icons::Icon, at: (i32, i32), color: u32) {
        let (w, h, mask) = icon.mask();
        for row in 0..h {
            for col in 0..w {
                let a = mask[(row * w + col) as usize];
                if a > 0 {
                    canvas.blend_pixel(at.0 + col, at.1 + row, color, a);
                }
            }
        }
    }

    fn paint_taskmgr_caption_buttons(
        &self,
        canvas: &mut Canvas,
        width: i32,
        maximized: bool,
        hovered_caption: Option<u32>,
    ) {
        use windows::Win32::UI::WindowsAndMessaging::{HTCLOSE, HTMAXBUTTON, HTMINBUTTON};
        let buttons = app::caption_buttons_for(width);
        let max_glyph = if maximized { "\u{E923}" } else { "\u{E922}" };
        for (hit, rect, glyph, dx) in [
            (HTMINBUTTON, buttons.min, "\u{E921}", 19),
            (HTMAXBUTTON, buttons.max, max_glyph, 18),
            (HTCLOSE, buttons.close, "\u{E8BB}", 18),
        ] {
            let bg = if hovered_caption == Some(hit) {
                if hit == HTCLOSE {
                    0xC42B1C
                } else {
                    theme::BUTTON_HOVER_BG
                }
            } else {
                theme::CHROME_BG
            };
            if hovered_caption == Some(hit) {
                canvas.fill_rect(rect.0, rect.1, rect.2 - rect.0, rect.3 - rect.1, bg);
            }
            let fg = if hovered_caption == Some(hit) {
                theme::TEXT_PRIMARY
            } else {
                theme::TEXT_CAPTION
            };
            if hit == HTMAXBUTTON && !maximized {
                Self::draw_vector_icon(
                    canvas,
                    crate::icons::Icon::CapMax,
                    (rect.0 + dx, rect.1 + 10),
                    fg,
                );
            } else if hit == HTCLOSE {
                Self::draw_vector_icon(
                    canvas,
                    crate::icons::Icon::CapClose,
                    (rect.0 + dx, rect.1 + 10),
                    fg,
                );
            } else {
                self.fonts.glyph_10.draw(
                    canvas,
                    (rect.0 + dx, rect.1 + 11),
                    glyph,
                    fg,
                    255,
                    opaque_surface(bg),
                );
            }
        }
    }

    fn paint_taskmgr_icon(canvas: &mut Canvas, x: i32, y: i32) {
        // 16x12 three-ribbon ridge-shaded wave badge matching stock Taskmgr.exe title bar.
        const TOP_BG: u32 = 0x0664B6;
        const TOP_EDGE: u32 = 0x095EA6;
        const MID_TOP: u32 = 0x28AAE8;
        const MID_BOT: u32 = 0x1795DB;
        const LOW_TOP: u32 = 0xB4E6FF;
        const LOW_BOT: u32 = 0xA8E2FF;
        const ROW10: u32 = 0x89D7FF;
        const BOT_ROW: u32 = 0x7FD3FF;
        const BOT_CORNER: u32 = 0x73BDE3;

        // Smooth crest centers (in pixel rows) measured across columns 0..16.
        const MID_Y: [f32; 16] = [
            4.6, 4.5, 3.2, 1.8, 1.6, 2.9, 3.5, 4.9, 5.6, 4.1, 1.8, 1.5, 2.9, 3.6, 3.6, 3.7,
        ];
        const LOW_Y: [f32; 16] = [
            7.7, 7.6, 7.2, 4.8, 4.3, 6.8, 7.6, 8.1, 8.7, 7.2, 4.8, 4.3, 5.8, 6.5, 6.5, 6.6,
        ];

        for dx in 0..16 {
            let px = x + dx;
            let my = MID_Y[dx as usize];
            let ly = LOW_Y[dx as usize];
            for dy in 0..12 {
                let py = y + dy;
                let col = if dy == 11 {
                    if dx == 0 || dx == 15 {
                        BOT_CORNER
                    } else {
                        BOT_ROW
                    }
                } else if dy == 0 && (dx == 0 || dx == 15) {
                    TOP_EDGE
                } else {
                    let fdy = dy as f32;
                    let dm = fdy - my;
                    let dl = fdy - ly;
                    let t_mid = (dm + 0.5).clamp(0.0, 1.0);
                    let t_low = (dl + 0.5).clamp(0.0, 1.0);
                    let mid_c = blend_rgb(MID_TOP, MID_BOT, (dm / 2.2).clamp(0.0, 1.0));
                    let low_c = blend_rgb(LOW_TOP, LOW_BOT, (dl / 1.5).clamp(0.0, 1.0));
                    let c = blend_rgb(TOP_BG, mid_c, t_mid);
                    let c = blend_rgb(c, low_c, t_low);
                    if dy == 10 {
                        blend_rgb(c, ROW10, 0.7)
                    } else {
                        c
                    }
                };
                canvas.fill_rect(px, py, 1, 1, col);
            }
        }
    }

    fn paint_top_bar(
        &self,
        canvas: &mut Canvas,
        width: i32,
        maximized: bool,
        hovered_caption: Option<u32>,
    ) {
        canvas.fill_rect(0, 0, width, theme::TOP_BAR_H, theme::CHROME_BG);

        Self::paint_taskmgr_icon(canvas, 18, 18);
        self.fonts
            .text_12
            .draw(canvas, 56, 18, "Task-Manager", theme::TEXT_TITLE);

        // Stock hides the title-bar search box on Performance and Settings pages.
        if !matches!(self.state.page, Page::Performance | Page::Settings) {
            let sb = self.layout.search_box;
            // Border: top #353535, sides/bottom #303030.
            hdraw::rounded_rect(canvas, sb.to_dirty(), theme::SEARCH_BG, theme::CHROME_BG);
            canvas.fill_rect(sb.x + 4, sb.y, sb.w - 8, 1, theme::SEARCH_BORDER_TOP);
            canvas.fill_rect(
                sb.x + 3,
                sb.bottom() - 1,
                sb.w - 6,
                1,
                theme::SEARCH_BORDER_SIDE,
            );
            canvas.fill_rect(sb.x, sb.y + 3, 1, sb.h - 6, theme::SEARCH_BORDER_SIDE);
            canvas.fill_rect(
                sb.right() - 1,
                sb.y + 3,
                1,
                sb.h - 6,
                theme::SEARCH_BORDER_SIDE,
            );

            if self.state.search_focused {
                // Subtle bottom accent indicator when search field is focused.
                canvas.fill_rect(sb.x + 4, sb.bottom() - 2, sb.w - 8, 2, theme::ACCENT_BLUE);
            }

            self.fonts.glyph_12.draw(
                canvas,
                (sb.x + 15, sb.y + 10),
                theme::GLYPH_SEARCH,
                theme::TEXT_PLACEHOLDER,
                255,
                opaque_surface(theme::SEARCH_BG),
            );

            let text_x = sb.x + 47;
            let text_y = sb.y + 6;
            let avail = (sb.w - 59).max(20);
            if self.state.filter.is_empty() {
                let shown = self.fonts.text_14.fit(SEARCH_PLACEHOLDER, avail);
                self.fonts
                    .text_14
                    .draw(canvas, text_x, text_y, &shown, theme::TEXT_PLACEHOLDER);
                if self.state.search_focused {
                    canvas.fill_rect(text_x, sb.y + 8, 1, sb.h - 16, theme::TEXT_PRIMARY);
                }
            } else {
                let shown = self.fonts.text_14.fit(&self.state.filter, avail);
                self.fonts
                    .text_14
                    .draw(canvas, text_x, text_y, &shown, theme::TEXT_PRIMARY);
                if self.state.search_focused {
                    let cw = self.fonts.text_14.width(&shown);
                    let cx = (text_x + cw + 1).min(sb.right() - 8);
                    canvas.fill_rect(cx, sb.y + 8, 1, sb.h - 16, theme::TEXT_PRIMARY);
                }
            }
        }

        self.paint_taskmgr_caption_buttons(canvas, width, maximized, hovered_caption);
    }

    fn paint_nav_rail(&self, canvas: &mut Canvas, hover: &HoverEngine<HoverTarget>) {
        let nr = self.layout.nav_rail;
        canvas.fill_rect(nr.x, nr.y, nr.w, nr.h, theme::CHROME_BG);

        // Hamburger toggle button.
        let hb = self.layout.hamburger_btn;
        let h_alpha = hover.alpha_for(HoverTarget::Hamburger);
        let _hb_bg = if h_alpha > 0.0 {
            let fill = blend_rgb(theme::CHROME_BG, theme::NAV_ACTIVE_BG, h_alpha);
            hdraw::rounded_rect(canvas, hb.to_dirty(), fill, theme::CHROME_BG);
            fill
        } else {
            theme::CHROME_BG
        };
        Self::draw_vector_icon(
            canvas,
            crate::icons::Icon::Hamburger,
            (hb.x + 11, hb.y + 10),
            theme::TEXT_PRIMARY,
        );

        // 7 primary navigation items + footer Settings item.
        for (i, page) in Page::NAV_ITEMS.iter().enumerate() {
            self.paint_nav_item(canvas, hover, *page, self.layout.nav_items[i]);
        }
        self.paint_nav_item(canvas, hover, Page::Settings, self.layout.settings_item);
    }

    fn paint_nav_item(
        &self,
        canvas: &mut Canvas,
        hover: &HoverEngine<HoverTarget>,
        page: Page,
        rect: state::Rect,
    ) {
        let active = self.state.page == page;
        let alpha = hover.alpha_for(HoverTarget::Nav(page));
        let bg = if active {
            hdraw::rounded_rect(
                canvas,
                rect.to_dirty(),
                theme::NAV_ACTIVE_BG,
                theme::CHROME_BG,
            );
            // Active 3x16 vertical accent indicator bar with anti-aliased rounded ends.
            let ay = rect.y + (rect.h - theme::NAV_ACCENT_H) / 2;
            let aa_cap = blend_rgb(theme::NAV_ACTIVE_BG, theme::ACCENT_BLUE, 0.25);
            let aa_mid = blend_rgb(theme::NAV_ACTIVE_BG, theme::ACCENT_BLUE, 0.85);
            canvas.fill_rect(
                rect.x,
                ay + 2,
                theme::NAV_ACCENT_W,
                theme::NAV_ACCENT_H - 4,
                theme::ACCENT_BLUE,
            );
            for ey in [ay + 1, ay + theme::NAV_ACCENT_H - 2] {
                canvas.fill_rect(rect.x, ey, 1, 1, aa_mid);
                canvas.fill_rect(rect.x + 1, ey, 1, 1, theme::ACCENT_BLUE);
                canvas.fill_rect(rect.x + 2, ey, 1, 1, aa_mid);
            }
            for ey in [ay, ay + theme::NAV_ACCENT_H - 1] {
                canvas.fill_rect(rect.x, ey, 1, 1, aa_cap);
                canvas.fill_rect(rect.x + 1, ey, 1, 1, aa_mid);
                canvas.fill_rect(rect.x + 2, ey, 1, 1, aa_cap);
            }
            theme::NAV_ACTIVE_BG
        } else if alpha > 0.0 {
            let fill = blend_rgb(theme::CHROME_BG, ROW_HOVER, alpha * 0.25);
            hdraw::rounded_rect(canvas, rect.to_dirty(), fill, theme::CHROME_BG);
            fill
        } else {
            theme::CHROME_BG
        };

        // Stock draws 16 px font glyphs at (16, item top + 10); only the animated gear is a shape.
        if page == Page::Settings {
            Self::draw_vector_icon(
                canvas,
                crate::icons::Icon::Gear,
                (theme::NAV_ITEM_ICON_X - 1, rect.y + 8),
                theme::TEXT_PRIMARY,
            );
        } else {
            self.fonts.glyph_16.draw(
                canvas,
                (theme::NAV_ITEM_ICON_X, rect.y + 10),
                page.glyph(),
                theme::TEXT_PRIMARY,
                255,
                opaque_surface(bg),
            );
        }

        if !self.state.nav_collapsed {
            let avail = (rect.right() - theme::NAV_ITEM_TEXT_X - 8).max(16);
            let shown = self.fonts.text_14.fit(page.label(), avail);
            self.fonts.text_14.draw(
                canvas,
                theme::NAV_ITEM_TEXT_X,
                rect.y + 9,
                &shown,
                theme::TEXT_PRIMARY,
            );
        }
    }

    fn paint_panel_shell(&self, canvas: &mut Canvas) {
        let nav_w = self.layout.nav_rail.w;
        let py = theme::TOP_BAR_H;
        // Fill main panel area including seam edge pixels.
        canvas.fill_rect(
            nav_w,
            py,
            (self.layout.width - nav_w).max(0),
            (self.layout.height - py).max(0),
            theme::PANEL_BG,
        );
        // Subtle 1 px seam on left and top edges matching measured #1D1D1D.
        canvas.fill_rect(
            nav_w,
            py + theme::PANEL_RADIUS,
            1,
            (self.layout.height - py - theme::PANEL_RADIUS).max(0),
            theme::PANEL_CORNER_AA,
        );
        canvas.fill_rect(
            nav_w + theme::PANEL_RADIUS,
            py,
            (self.layout.width - nav_w - theme::PANEL_RADIUS).max(0),
            1,
            theme::PANEL_CORNER_AA,
        );

        // Carve rounded top-left corner at (nav_w, py) with radius 8 px.
        let r = theme::PANEL_RADIUS;
        for dy in 0..r {
            for dx in 0..r {
                let fx = (r as f32) - (dx as f32 + 0.5);
                let fy = (r as f32) - (dy as f32 + 0.5);
                let dist = (fx * fx + fy * fy).sqrt();
                let rad = r as f32;
                if dist > rad + 0.6 {
                    canvas.fill_rect(nav_w + dx, py + dy, 1, 1, theme::CHROME_BG);
                } else if dist > rad - 0.6 {
                    let t = ((rad + 0.6 - dist) / 1.2).clamp(0.0, 1.0);
                    let c = blend_rgb(theme::CHROME_BG, theme::PANEL_CORNER_AA, t);
                    canvas.fill_rect(nav_w + dx, py + dy, 1, 1, c);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_cmd_button(
        &self,
        canvas: &mut Canvas,
        hover: &HoverEngine<HoverTarget>,
        rect: state::Rect,
        target: HoverTarget,
        glyph: &str,
        label: &str,
        enabled: bool,
    ) {
        let alpha = if enabled {
            hover.alpha_for(target)
        } else {
            0.0
        };
        let bg = if alpha > 0.0 {
            let fill = blend_rgb(theme::PANEL_BG, theme::BUTTON_HOVER_BG, alpha);
            hdraw::rounded_rect(
                canvas,
                (rect.x, rect.y + 6, rect.right(), rect.bottom() - 6),
                fill,
                theme::PANEL_BG,
            );
            fill
        } else {
            theme::PANEL_BG
        };
        let fg = if enabled {
            theme::TEXT_PRIMARY
        } else {
            theme::TEXT_DISABLED
        };
        let icon_dx = if rect.w > theme::CMD_ICON_W {
            7
        } else {
            (rect.w - 16) / 2
        };
        if target == HoverTarget::StartupProperties {
            Self::draw_vector_icon(
                canvas,
                crate::icons::Icon::Props,
                (rect.x + icon_dx, rect.y + 16),
                fg,
            );
        } else {
            self.fonts.glyph_16.draw(
                canvas,
                (rect.x + icon_dx, rect.y + 16),
                glyph,
                fg,
                255,
                opaque_surface(bg),
            );
        }
        if rect.w > theme::CMD_ICON_W {
            self.fonts
                .text_12
                .draw(canvas, rect.x + 31, rect.y + 16, label, fg);
        }
    }

    fn paint_command_bar(&self, canvas: &mut Canvas, hover: &HoverEngine<HoverTarget>) {
        let cb = self.layout.cmd_bar;
        self.fonts.text_14_semi.draw(
            canvas,
            cb.x + 16,
            cb.y + 15,
            self.state.page.label(),
            theme::TEXT_PRIMARY,
        );

        if self.state.page != Page::Settings {
            // "Neuen Task ausführen" button (always enabled on primary tabs).
            let run_r = self.layout.run_task_rect(self.state.page);
            self.paint_cmd_button(
                canvas,
                hover,
                run_r,
                HoverTarget::RunTask,
                theme::GLYPH_RUN_TASK,
                "Neuen Task ausf\u{00FC}hren",
                true,
            );
            // Stock draws a subtle 1 px vertical divider after "Neuen Task ausführen".
            let div_x = run_r.right() + 3;
            canvas.fill_rect(div_x, cb.y + 8, 1, 1, theme::CMD_DIVIDER_TIP);
            canvas.fill_rect(div_x, cb.y + 9, 1, cb.h - 18, theme::CMD_DIVIDER);
            canvas.fill_rect(div_x, cb.bottom() - 9, 1, 1, theme::CMD_DIVIDER_TIP);

            // "..." overflow button on all 7 primary tabs.
            let mb = self.layout.more_btn;
            let m_alpha = hover.alpha_for(HoverTarget::MoreMenu);
            let m_bg = if m_alpha > 0.0 {
                let fill = blend_rgb(theme::PANEL_BG, theme::BUTTON_HOVER_BG, m_alpha);
                hdraw::rounded_rect(
                    canvas,
                    (mb.x, mb.y + 6, mb.right(), mb.bottom() - 6),
                    fill,
                    theme::PANEL_BG,
                );
                fill
            } else {
                theme::PANEL_BG
            };
            let _ = m_bg;
            Self::draw_vector_icon(
                canvas,
                crate::icons::Icon::More,
                (mb.x + 9, mb.y + 21),
                theme::TEXT_PRIMARY,
            );
        }

        // Startup command bar buttons: Aktivieren / Deaktivieren / Eigenschaften.
        if self.state.page == Page::Startup {
            self.paint_cmd_button(
                canvas,
                hover,
                self.layout.startup_enable_btn,
                HoverTarget::StartupEnable,
                theme::GLYPH_ENABLE,
                "Aktivieren",
                self.state.can_enable_startup(),
            );
            self.paint_cmd_button(
                canvas,
                hover,
                self.layout.startup_disable_btn,
                HoverTarget::StartupDisable,
                theme::GLYPH_END_TASK,
                "Deaktivieren",
                self.state.can_disable_startup(),
            );
            let has_path = self
                .state
                .selected_startup_entry()
                .and_then(|e| extract_exe_path(&e.command))
                .is_some();
            self.paint_cmd_button(
                canvas,
                hover,
                self.layout.startup_props_btn,
                HoverTarget::StartupProperties,
                theme::GLYPH_PROPERTIES,
                "Eigenschaften",
                has_path,
            );
        }

        // Users command bar buttons: Trennen / Benutzerkonten verwalten.
        if self.state.page == Page::Users {
            let can_disc = self.state.selected_user_session().is_some();
            self.paint_cmd_button(
                canvas,
                hover,
                self.layout.users_disconnect_btn,
                HoverTarget::UsersDisconnect,
                theme::GLYPH_DISCONNECT,
                "Trennen",
                can_disc,
            );
            let div_x = self.layout.users_manage_btn.right() + 3;
            canvas.fill_rect(div_x, cb.y + 8, 1, 1, theme::CMD_DIVIDER_TIP);
            canvas.fill_rect(div_x, cb.y + 9, 1, cb.h - 18, theme::CMD_DIVIDER);
            canvas.fill_rect(div_x, cb.bottom() - 9, 1, 1, theme::CMD_DIVIDER_TIP);
            self.paint_cmd_button(
                canvas,
                hover,
                self.layout.users_manage_btn,
                HoverTarget::UsersManage,
                theme::GLYPH_MANAGE_USERS,
                "Benutzerkonten verwalten",
                true,
            );
        }

        // Services command bar buttons: Starten / Beenden / Neu starten / Dienste öffnen.
        if self.state.page == Page::Services {
            self.paint_cmd_button(
                canvas,
                hover,
                self.layout.svc_start_btn,
                HoverTarget::ServiceStart,
                theme::GLYPH_START,
                "Starten",
                self.state.can_start_service(),
            );
            self.paint_cmd_button(
                canvas,
                hover,
                self.layout.svc_stop_btn,
                HoverTarget::ServiceStop,
                theme::GLYPH_STOP,
                "Beenden",
                self.state.can_stop_service(),
            );
            self.paint_cmd_button(
                canvas,
                hover,
                self.layout.svc_restart_btn,
                HoverTarget::ServiceRestart,
                theme::GLYPH_RESTART,
                "Neu starten",
                self.state.can_restart_service(),
            );
            let div_x = self.layout.open_services_btn.x - 8;
            canvas.fill_rect(div_x, cb.y + 8, 1, 1, theme::CMD_DIVIDER_TIP);
            canvas.fill_rect(div_x, cb.y + 9, 1, cb.h - 18, theme::CMD_DIVIDER);
            canvas.fill_rect(div_x, cb.bottom() - 9, 1, 1, theme::CMD_DIVIDER_TIP);
            self.paint_cmd_button(
                canvas,
                hover,
                self.layout.open_services_btn,
                HoverTarget::OpenServices,
                theme::GLYPH_OPEN_SERVICES,
                "Dienste \u{00F6}ffnen",
                true,
            );
        }

        // "Task beenden" (+ "Effizienzmodus" on Processes).
        if matches!(self.state.page, Page::Processes | Page::Details) {
            let has_pid = self.state.selected_process_pid().is_some();
            self.paint_cmd_button(
                canvas,
                hover,
                self.layout.end_task_rect(self.state.page),
                HoverTarget::EndTask,
                if self.state.page == Page::Details {
                    theme::GLYPH_END_TASK_DETAILS
                } else {
                    theme::GLYPH_END_TASK
                },
                "Task beenden",
                has_pid,
            );
            if self.state.page == Page::Processes {
                self.paint_cmd_button(
                    canvas,
                    hover,
                    self.layout.eff_mode_btn,
                    HoverTarget::EfficiencyMode,
                    theme::GLYPH_EFFICIENCY,
                    "Effizienzmodus",
                    has_pid,
                );
            }
        }

        // Measured command bar / header divider: stock draws the line at y 102 and the softer row
        // below it, one pixel under the command bar.
        canvas.fill_rect(cb.x, cb.bottom(), cb.w, 1, theme::PANEL_BG);
        canvas.fill_rect(cb.x, cb.bottom() + 1, cb.w, 1, theme::CMD_DIVIDER);
        canvas.fill_rect(cb.x, cb.bottom() + 2, cb.w, 1, theme::CMD_DIVIDER_SHADOW);
    }

    fn paint_processes_view(&self, canvas: &mut Canvas, hover: &HoverEngine<HoverTarget>) {
        let hdr = self.layout.proc_header_bar;
        let sort = self.state.sort_processes;

        // Column summary percentages for GPU, CPU, RAM, Disk, Network.
        let summary_owned: [String; 7] = [
            String::new(),
            String::new(),
            state::format_header_pct(self.state.perf.gpu.total_percent),
            state::format_header_pct(self.state.summary.cpu_percent),
            format!("{}%", self.state.summary.memory.load_percent),
            state::format_header_pct(self.state.perf.disk.busy_percent),
            state::format_header_pct(state::net_util_percent(self.state.perf.net.bytes_per_sec)),
        ];

        for (i, (sort_col, rect)) in self.layout.proc_cols.iter().enumerate() {
            let is_sorted = sort_col.is_some_and(|c| c == sort.column);
            let h_alpha = sort_col
                .map(|c| hover.alpha_for(HoverTarget::ColHeader(c)))
                .unwrap_or(0.0);
            let bg = if is_sorted {
                theme::HEADER_ACTIVE_BG
            } else if h_alpha > 0.0 {
                blend_rgb(theme::PANEL_BG, theme::HEADER_ACTIVE_BG, h_alpha)
            } else {
                theme::PANEL_BG
            };
            canvas.fill_rect(rect.x, rect.y, rect.w, rect.h, bg);

            if is_sorted {
                let arrow = if sort.ascending {
                    theme::GLYPH_CHEVRON_UP
                } else {
                    theme::GLYPH_CHEVRON_DOWN
                };
                self.fonts.glyph_9.draw(
                    canvas,
                    (rect.x + rect.w / 2 - 10, rect.y + 6),
                    arrow,
                    theme::TEXT_MUTED,
                    255,
                    opaque_surface(bg),
                );
            }

            if i >= 2 {
                // Numeric column: summary percentage right-aligned on top, label right-aligned below.
                let pct = &summary_owned[i];
                self.fonts.classic_16.draw_right(
                    canvas,
                    rect.right() - 7,
                    rect.y + 6,
                    pct,
                    theme::TEXT_PRIMARY,
                );
                let label = self
                    .fonts
                    .classic_12
                    .fit(theme::PROC_COL_LABELS[i], rect.w - 16);
                self.fonts.classic_12.draw_right(
                    canvas,
                    rect.right() - 7,
                    rect.y + 32,
                    &label,
                    theme::TEXT_MUTED,
                );
            } else {
                let label = self
                    .fonts
                    .classic_12
                    .fit(theme::PROC_COL_LABELS[i], rect.w - 12);
                let inset = if i == 0 { 15 } else { 6 };
                self.fonts.classic_12.draw(
                    canvas,
                    rect.x + inset,
                    rect.y + 32,
                    &label,
                    theme::TEXT_MUTED,
                );
            }

            // Column vertical divider (crisp #636363 header ticks matching stock).
            if i < 6 {
                canvas.fill_rect(
                    rect.right() - 1,
                    rect.y,
                    1,
                    rect.h,
                    theme::DETAILS_HEADER_DIVIDER,
                );
            }
            if is_sorted {
                canvas.stroke_rect(
                    rect.x,
                    rect.y + 1,
                    rect.w,
                    rect.h - 1,
                    theme::HEADER_FOCUS_BORDER,
                );
            }
        }

        // Bottom divider under column header.
        canvas.fill_rect(hdr.x, hdr.bottom(), hdr.w, 1, theme::TABLE_DIVIDER);

        // Virtualized row rendering.
        let area = self.layout.proc_list_area;
        let max_s = self.state.max_scroll(area.h);
        let scrollbar_w = if max_s > 0 { theme::SCROLLBAR_W } else { 0 };
        let content_right = area.right() - scrollbar_w;
        let total_mem = self.state.summary.memory.total_phys;

        let mut y_content = 0i32;
        for (idx, row) in self.state.display_rows.iter().enumerate() {
            let row_h = match row {
                DisplayRow::CategoryHeader { .. } => theme::PROC_GROUP_H,
                _ => theme::PROC_ROW_H,
            };
            let sy = area.y + y_content - self.state.scroll_px;
            y_content += row_h;

            if sy + row_h <= area.y {
                continue;
            }
            if sy >= area.bottom() {
                break;
            }

            match row {
                DisplayRow::CategoryHeader { category, count } => {
                    let text = format!("{} ({count})", state::category_label_de(*category));
                    let ty = sy + 10;
                    if ty + 14 > area.y && ty < area.bottom() {
                        self.fonts.classic_16.draw(
                            canvas,
                            area.x + 16,
                            ty,
                            &text,
                            theme::TEXT_PRIMARY,
                        );
                    }
                }
                DisplayRow::GroupHeader {
                    name,
                    count,
                    expanded,
                    pid,
                    gpu_percent,
                    cpu_percent,
                    memory_bytes,
                    disk_bytes_per_sec,
                    net_bytes_per_sec,
                    ..
                } => {
                    let eco_qos = self
                        .state
                        .rows
                        .iter()
                        .find(|r| r.pid == *pid)
                        .is_some_and(|r| r.eco_qos);
                    let label = format!("{name} ({count})");
                    self.paint_proc_row(
                        canvas,
                        hover,
                        idx,
                        sy,
                        row_h,
                        content_right,
                        *pid,
                        &label,
                        true,
                        *expanded,
                        false,
                        eco_qos,
                        *gpu_percent,
                        *cpu_percent,
                        *memory_bytes,
                        *disk_bytes_per_sec,
                        *net_bytes_per_sec,
                        total_mem,
                    );
                }
                DisplayRow::SingleProcess(p) => {
                    let label = state::proc_display_label(&p.display_name, p.arch);
                    self.paint_proc_row(
                        canvas,
                        hover,
                        idx,
                        sy,
                        row_h,
                        content_right,
                        p.pid,
                        &label,
                        false,
                        false,
                        false,
                        p.eco_qos,
                        p.gpu_percent,
                        p.cpu_percent,
                        p.memory_bytes,
                        p.disk_bytes_per_sec,
                        p.net_bytes_per_sec,
                        total_mem,
                    );
                }
                DisplayRow::ChildProcess(p) => {
                    let label = state::proc_display_label(&p.display_name, p.arch);
                    self.paint_proc_row(
                        canvas,
                        hover,
                        idx,
                        sy,
                        row_h,
                        content_right,
                        p.pid,
                        &label,
                        false,
                        false,
                        true,
                        p.eco_qos,
                        p.gpu_percent,
                        p.cpu_percent,
                        p.memory_bytes,
                        p.disk_bytes_per_sec,
                        p.net_bytes_per_sec,
                        total_mem,
                    );
                }
            }
        }

        // Scrollbar if overflowing.
        if let Some(track) = self.layout.scrollbar_track(Page::Processes, max_s)
            && let Some(geom) = scrollbar::compute_thumb(
                track,
                Orientation::Vertical,
                self.state.scroll_px,
                max_s,
                area.h,
                self.scrollbars.is_expanded(BarId::ListV),
            )
        {
            scrollbar::paint_scrollbar(
                canvas,
                &geom,
                self.scrollbars.hover_for(BarId::ListV),
                self.scrollbars.is_dragging_bar(BarId::ListV),
            );
        }

        // Optional transient status message in bottom right of panel header if error happened.
        if let Some(ref msg) = self.state.status_message {
            let shown = self.fonts.classic_12.fit(msg, 280);
            let mw = self.fonts.classic_12.width(&shown);
            self.fonts.classic_12.draw(
                canvas,
                content_right - mw - 12,
                area.bottom() - 22,
                &shown,
                theme::ACCENT_BLUE,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_proc_row(
        &self,
        canvas: &mut Canvas,
        hover: &HoverEngine<HoverTarget>,
        idx: usize,
        sy: i32,
        row_h: i32,
        content_right: i32,
        pid: u32,
        name: &str,
        is_group: bool,
        expanded: bool,
        is_child: bool,
        eco_qos: bool,
        gpu: f32,
        cpu: f32,
        mem: u64,
        disk: f64,
        net: f64,
        total_mem: u64,
    ) {
        let area = self.layout.proc_list_area;
        let vis_top = sy.max(area.y);
        let vis_bot = (sy + row_h).min(area.bottom());
        if vis_top >= vis_bot {
            return;
        }

        let selected = self.state.selected_row == Some(idx);
        let h_alpha = hover.alpha_for(HoverTarget::Row(idx));
        let name_bg = if selected {
            theme::ROW_SELECTED_BG
        } else if h_alpha > 0.0 {
            blend_rgb(theme::PANEL_BG, ROW_HOVER, h_alpha * 0.25)
        } else {
            theme::PANEL_BG
        };

        let col_name = self.layout.proc_cols[0].1;
        let col_status = self.layout.proc_cols[1].1;
        canvas.fill_rect(
            col_name.x,
            vis_top,
            (col_status.right() - col_name.x)
                .min(content_right - col_name.x)
                .max(0),
            vis_bot - vis_top,
            name_bg,
        );
        if selected {
            canvas.fill_rect(
                col_name.x,
                vis_top + 4,
                3,
                (vis_bot - vis_top - 8).max(2),
                theme::ACCENT_BLUE,
            );
        }

        // Draw chevron for expandable group rows.
        if is_group && sy + 8 >= area.y && sy + 20 <= area.bottom() {
            let glyph = if expanded {
                theme::GLYPH_CHEVRON_DOWN
            } else {
                theme::GLYPH_CHEVRON_RIGHT
            };
            self.fonts.glyph_10.draw(
                canvas,
                (col_name.x + 17, sy + 9),
                glyph,
                theme::TEXT_MUTED,
                255,
                opaque_surface(name_bg),
            );
        }

        // Real 16x16 Windows process icon aligned with measured icon slot (x=278).
        let indent = if is_child { 16 } else { 0 };
        let icon_x = col_name.x + 36 + indent;
        if sy + 6 >= area.y && sy + 22 <= area.bottom() {
            self.icons.draw_for_pid(canvas, pid, icon_x, sy + 6);
        }

        let text_x = icon_x + 22;
        let avail = (col_name.right() - text_x - 8).max(16);
        let text_y = sy + 6;
        if text_y >= area.y && text_y + 14 <= area.bottom() {
            let shown = self.fonts.classic_12.fit(name, avail);
            self.fonts
                .classic_12
                .draw(canvas, text_x, text_y, &shown, theme::TEXT_PRIMARY);
        }

        // EcoQoS (#6CCB5F leaf badge) in the Status column.
        if eco_qos && sy + 7 >= area.y && sy + 21 <= area.bottom() {
            self.fonts.glyph_12.draw(
                canvas,
                (col_status.right() - 24, sy + 8),
                theme::GLYPH_EFFICIENCY,
                theme::EFFICIENCY_LEAF,
                255,
                opaque_surface(name_bg),
            );
        }

        // Vertical dividers between Name/Status and Status/GPU.
        if col_name.right() - 1 < content_right {
            canvas.fill_rect(
                col_name.right() - 1,
                vis_top,
                1,
                vis_bot - vis_top,
                theme::TABLE_DIVIDER,
            );
        }
        if col_status.right() - 1 < content_right {
            canvas.fill_rect(
                col_status.right() - 1,
                vis_top,
                1,
                vis_bot - vis_top,
                theme::TABLE_DIVIDER,
            );
        }

        // Heatmap cells: GPU, CPU, Arbeitsspeicher, Datenträger, Netzwerk.
        let heat_levels = [
            heat_level_gpu(gpu),
            heat_level_cpu(cpu),
            heat_level_memory(mem, total_mem),
            heat_level_disk(disk),
            heat_level_net(net),
        ];
        let heat_texts = [
            state::format_row_pct_de(gpu),
            state::format_row_pct_de(cpu),
            state::format_proc_mem(mem, total_mem, self.state.mem_as_percent),
            state::format_proc_disk(
                disk,
                self.state.perf.disk.bytes_per_sec,
                self.state.perf.disk.busy_percent,
                self.state.disk_as_percent,
            ),
            state::format_proc_net(net, self.state.net_as_percent),
        ];

        for j in 0..5 {
            let col_rect = self.layout.proc_cols[2 + j].1;
            let base_bg = theme::heat_color(heat_levels[j]);
            let cell_bg = if selected {
                blend_rgb(base_bg, theme::TEXT_PRIMARY, 0.08)
            } else if h_alpha > 0.0 {
                blend_rgb(base_bg, theme::TEXT_PRIMARY, h_alpha * 0.06)
            } else {
                base_bg
            };
            let cell_w = (col_rect.w - 1).min(content_right - col_rect.x).max(0);
            if cell_w > 0 {
                canvas.fill_rect(col_rect.x, vis_top, cell_w, vis_bot - vis_top, cell_bg);
            }
            if col_rect.right() - 1 < content_right {
                canvas.fill_rect(
                    col_rect.right() - 1,
                    vis_top,
                    1,
                    vis_bot - vis_top,
                    theme::HEATMAP_DIVIDER,
                );
            }
            if text_y >= area.y && text_y + 14 <= area.bottom() && cell_w > 12 {
                let s = &heat_texts[j];
                let sw = self.fonts.classic_12.width(s);
                self.fonts.classic_12.draw(
                    canvas,
                    col_rect.right() - 7 - sw,
                    text_y,
                    s,
                    theme::TEXT_PRIMARY,
                );
            }
        }
    }

    fn paint_details_view(&self, canvas: &mut Canvas, hover: &HoverEngine<HoverTarget>) {
        let sort = self.state.sort_details;

        for (i, (sort_col, rect)) in self.layout.details_cols.iter().enumerate() {
            let is_sorted = sort_col.is_some_and(|c| c == sort.column);
            let h_alpha = sort_col
                .map(|c| hover.alpha_for(HoverTarget::ColHeader(c)))
                .unwrap_or(0.0);
            // Stock's list view marks the sorted column only with a chevron at its top centre.
            let bg = if h_alpha > 0.0 {
                blend_rgb(theme::PANEL_BG, theme::HEADER_ACTIVE_BG, h_alpha)
            } else {
                theme::PANEL_BG
            };
            canvas.fill_rect(rect.x, rect.y, rect.w, rect.h, bg);
            let label = self
                .fonts
                .classic_12
                .fit(theme::DETAILS_COL_LABELS[i], rect.w - 10);
            let inset = match i {
                0 => 10,
                4 => 11,
                5 => 7,
                _ => 6,
            };
            self.fonts.classic_12.draw(
                canvas,
                rect.x + inset,
                rect.y + 6,
                &label,
                theme::TEXT_PRIMARY,
            );
            if is_sorted {
                let arrow = if sort.ascending {
                    theme::GLYPH_CHEVRON_UP
                } else {
                    theme::GLYPH_CHEVRON_DOWN
                };
                self.fonts.glyph_9.draw(
                    canvas,
                    (rect.x + rect.w / 2 - 4, rect.y),
                    arrow,
                    theme::TEXT_MUTED,
                    255,
                    opaque_surface(bg),
                );
            }
            if i < 8 {
                canvas.fill_rect(
                    rect.right() - 1,
                    rect.y + 2,
                    1,
                    rect.h,
                    theme::DETAILS_HEADER_DIVIDER,
                );
            }
        }

        let area = self.layout.details_list_area;
        let max_s = self.state.max_scroll(area.h);
        let scrollbar_w = if max_s > 0 { theme::SCROLLBAR_W } else { 0 };
        let content_right = area.right() - scrollbar_w;
        let first = (self.state.scroll_px / theme::DETAILS_ROW_H).max(0) as usize;
        let vis_count = (area.h / theme::DETAILS_ROW_H + 2) as usize;

        for (idx, row) in self
            .state
            .details_rows
            .iter()
            .enumerate()
            .skip(first)
            .take(vis_count)
        {
            let sy = area.y + idx as i32 * theme::DETAILS_ROW_H - self.state.scroll_px;
            let vis_top = sy.max(area.y);
            let vis_bot = (sy + theme::DETAILS_ROW_H).min(area.bottom());
            if vis_top >= vis_bot {
                continue;
            }
            let selected = self.state.selected_row == Some(idx);
            let h_alpha = hover.alpha_for(HoverTarget::Row(idx));
            let bg = if selected {
                theme::ROW_SELECTED_BG
            } else if h_alpha > 0.0 {
                blend_rgb(theme::PANEL_BG, ROW_HOVER, h_alpha * 0.25)
            } else {
                theme::PANEL_BG
            };
            canvas.fill_rect(
                area.x,
                vis_top,
                (content_right - area.x).max(0),
                vis_bot - vis_top,
                bg,
            );
            if selected {
                canvas.fill_rect(
                    area.x,
                    vis_top + 3,
                    3,
                    (vis_bot - vis_top - 6).max(2),
                    theme::ACCENT_BLUE,
                );
            }

            let ty = sy + 5;
            if ty < area.y || ty + 14 > area.bottom() {
                continue;
            }

            let cols = &self.layout.details_cols;
            // Icon + Name
            if sy + 4 >= area.y && sy + 20 <= area.bottom() {
                self.icons
                    .draw_for_pid(canvas, row.pid, cols[0].1.x + 8, sy + 4);
            }
            let name_s = self.fonts.classic_12.fit(&row.name, cols[0].1.w - 34);
            self.fonts
                .classic_12
                .draw(canvas, cols[0].1.x + 30, ty, &name_s, theme::TEXT_PRIMARY);
            // PID (left-aligned like stock's list view).
            self.fonts.classic_12.draw(
                canvas,
                cols[1].1.x + 6,
                ty,
                &row.pid.to_string(),
                theme::TEXT_PRIMARY,
            );
            // Status
            let status_label = if row.suspended {
                "Angehalten"
            } else {
                "Wird ausgef\u{00FC}hrt"
            };
            let status_s = self.fonts.classic_12.fit(status_label, cols[2].1.w - 8);
            self.fonts
                .classic_12
                .draw(canvas, cols[2].1.x + 6, ty, &status_s, theme::TEXT_PRIMARY);
            // Benutzername (real owner name, fallback SYSTEM for session 0).
            let user_s = match row.user_name.as_deref() {
                Some(u) if !u.is_empty() => u,
                _ if row.session == 0 => "SYSTEM",
                _ => "",
            };
            let user_fit = self.fonts.classic_12.fit(user_s, cols[3].1.w - 8);
            self.fonts
                .classic_12
                .draw(canvas, cols[3].1.x + 6, ty, &user_fit, theme::TEXT_PRIMARY);
            // CPU (right-aligned 2-digit)
            let cpu_s = state::format_details_cpu(row.cpu_percent);
            let cw = self.fonts.classic_12.width(&cpu_s);
            self.fonts.classic_12.draw(
                canvas,
                cols[4].1.right() - 11 - cw,
                ty,
                &cpu_s,
                theme::TEXT_PRIMARY,
            );
            // Arbeitsspeicher (K)
            let mem_s = state::format_memory_k_de(row.memory_bytes);
            let mw = self.fonts.classic_12.width(&mem_s);
            self.fonts.classic_12.draw(
                canvas,
                cols[5].1.right() - 7 - mw,
                ty,
                &mem_s,
                theme::TEXT_PRIMARY,
            );
            // Architektur (`x64`, `x86`, etc.)
            let arch_s = row.arch.unwrap_or("");
            let arch_fit = self.fonts.classic_12.fit(arch_s, cols[6].1.w - 8);
            self.fonts
                .classic_12
                .draw(canvas, cols[6].1.x + 6, ty, &arch_fit, theme::TEXT_PRIMARY);
            // Beschreibung
            let desc_s = self.fonts.classic_12.fit(
                &row.display_name,
                (content_right - cols[7].1.x - 10).max(20),
            );
            self.fonts
                .classic_12
                .draw(canvas, cols[7].1.x + 6, ty, &desc_s, theme::TEXT_PRIMARY);

            // Classic list view 2 px vertical body divider pair (#3B3B3B, #17202A).
            for (_, rect) in cols {
                let x = rect.right() - 1;
                if x < content_right {
                    canvas.fill_rect(x - 1, vis_top, 1, vis_bot - vis_top, 0x3B3B3B);
                    canvas.fill_rect(x, vis_top, 1, vis_bot - vis_top, 0x17202A);
                }
            }
        }

        if let Some(track) = self.layout.scrollbar_track(Page::Details, max_s)
            && let Some(geom) = scrollbar::compute_thumb(
                track,
                Orientation::Vertical,
                self.state.scroll_px,
                max_s,
                area.h,
                self.scrollbars.is_expanded(BarId::ListV),
            )
        {
            scrollbar::paint_scrollbar(
                canvas,
                &geom,
                self.scrollbars.hover_for(BarId::ListV),
                self.scrollbars.is_dragging_bar(BarId::ListV),
            );
        }
    }

    fn paint_performance_view(&self, canvas: &mut Canvas, hover: &HoverEngine<HoverTarget>) {
        let s = &self.state.summary;
        let det = &self.state.mem_details;
        let perf = &self.state.perf;
        let used_gb = state::format_memory_gb_de(s.memory.used_phys);
        let total_gb = state::format_memory_gb_de(s.memory.total_phys);
        let avail_gb = state::format_memory_gb_de(s.memory.avail_phys);
        let compressed_b = self.state.compressed_memory_bytes();

        let cpu_samples_all = self.state.cpu_history.to_vec();
        let mem_samples_all = self.state.mem_history.to_vec();
        let disk_fallback_all = self.state.disk_history.to_vec();
        let net_samples_all = self.state.net_history.to_vec();
        let gpu_samples_all = self.state.gpu_history.to_vec();
        let win_cap = self.state.perf_window.samples();
        let cpu_samples = state::slice_for_window(&cpu_samples_all, self.state.perf_window);
        let mem_samples = state::slice_for_window(&mem_samples_all, self.state.perf_window);
        let disk_fallback_samples =
            state::slice_for_window(&disk_fallback_all, self.state.perf_window);
        let net_samples = state::slice_for_window(&net_samples_all, self.state.perf_window);
        let gpu_samples = state::slice_for_window(&gpu_samples_all, self.state.perf_window);

        let net_peak = net_samples.iter().copied().fold(1.0f32, f32::max).max(1.0);
        let net_scale_max = if net_peak <= 1.0 {
            1.0
        } else if net_peak <= 10.0 {
            10.0
        } else if net_peak <= 100.0 {
            100.0
        } else {
            (net_peak * 1.2).ceil()
        };
        let net_adapter = if perf.net.adapter_name.is_empty() {
            "Ethernet"
        } else {
            perf.net.adapter_name.as_str()
        };
        let gpu_adapter = if perf.gpu.adapter_name.is_empty() {
            "GPU 0"
        } else {
            perf.gpu.adapter_name.as_str()
        };

        let cpu_sub = match perf.cpu_ghz {
            // Stock puts two spaces between the load and the clock.
            Some(ghz) => format!(
                "{}  {}",
                state::format_header_pct(s.cpu_percent),
                state::format_ghz_de(ghz)
            ),
            None => state::format_header_pct(s.cpu_percent),
        };
        let mem_sub = format!(
            "{}/{total_gb} ({}%)",
            used_gb.trim_end_matches(" GB"),
            s.memory.load_percent
        );
        let net_sub_line1 = net_adapter.to_string();
        let net_sub_line2 = format!(
            "Ges.: {} Empf.: {}",
            state::format_net_rate_de(perf.net.send_bytes_per_sec)
                .replace(" MBit/s", "")
                .replace(" GBit/s", "G"),
            state::format_net_rate_de(perf.net.recv_bytes_per_sec)
        );
        let gpu_line2 = match perf.gpu.temperature_c {
            Some(t) => format!(
                "{} ({t} \u{00B0}C)",
                state::format_header_pct(perf.gpu.total_percent)
            ),
            None => state::format_header_pct(perf.gpu.total_percent),
        };

        let card_rects = self.layout.perf_card_rects(self.state.disk_cards.len());
        for (kind, rect) in &card_rects {
            match *kind {
                PerfKind::Cpu => self.paint_perf_card(
                    canvas,
                    hover,
                    *rect,
                    *kind,
                    "CPU",
                    &cpu_sub,
                    None,
                    cpu_samples,
                    win_cap,
                    100.0,
                    theme::PERF_STROKE,
                    theme::PERF_FILL,
                ),
                PerfKind::Memory => self.paint_perf_card(
                    canvas,
                    hover,
                    *rect,
                    *kind,
                    "Arbeitsspeicher",
                    &mem_sub,
                    None,
                    mem_samples,
                    win_cap,
                    100.0,
                    theme::PERF_STROKE,
                    theme::PERF_FILL,
                ),
                PerfKind::Disk(di) => {
                    if let Some(dc) = self.state.disk_cards.get(di) {
                        let ds_all = dc.history.to_vec();
                        let ds = state::slice_for_window(&ds_all, self.state.perf_window);
                        let pct = state::format_header_pct(dc.busy_percent);
                        self.paint_perf_card(
                            canvas,
                            hover,
                            *rect,
                            *kind,
                            &dc.label,
                            &dc.kind,
                            Some(&pct),
                            ds,
                            win_cap,
                            100.0,
                            theme::PERF_STROKE,
                            theme::PERF_FILL,
                        );
                    } else {
                        let pct = state::format_header_pct(perf.disk.busy_percent);
                        self.paint_perf_card(
                            canvas,
                            hover,
                            *rect,
                            *kind,
                            "Datentr\u{00E4}ger",
                            "SSD",
                            Some(&pct),
                            disk_fallback_samples,
                            win_cap,
                            100.0,
                            theme::PERF_STROKE,
                            theme::PERF_FILL,
                        );
                    }
                }
                PerfKind::Network => self.paint_perf_card(
                    canvas,
                    hover,
                    *rect,
                    *kind,
                    "Ethernet",
                    &net_sub_line1,
                    Some(&net_sub_line2),
                    net_samples,
                    win_cap,
                    net_scale_max,
                    theme::PERF_NET_STROKE,
                    theme::PERF_NET_FILL,
                ),
                PerfKind::Gpu => self.paint_perf_card(
                    canvas,
                    hover,
                    *rect,
                    *kind,
                    "GPU 0",
                    gpu_adapter,
                    Some(&gpu_line2),
                    gpu_samples,
                    win_cap,
                    100.0,
                    theme::PERF_STROKE,
                    theme::PERF_FILL,
                ),
            }
        }

        let chart = self.layout.perf_chart;
        let net_scale_label = format!("{net_scale_max:.0} MBit/s");
        let installed_header = if det.installed_bytes > 0 {
            let gb = state::format_memory_gb_de(det.installed_bytes);
            if let Some(ref ty) = det.mem_type {
                format!("{gb} {ty}")
            } else {
                gb
            }
        } else {
            total_gb.clone()
        };

        let disk_owned_samples: Vec<f32>;
        let (heading, subtitle, top_right, scale_top, samples, max_val, stroke, fill): (
            String,
            &str,
            String,
            String,
            &[f32],
            f32,
            u32,
            u32,
        ) = match self.state.perf_kind {
            PerfKind::Cpu => {
                let right = match perf.cpu_ghz {
                    Some(ghz) => {
                        format!(
                            "{} Kerne | {}",
                            self.state.cpu_hw.physical_cores.max(1),
                            state::format_ghz_de(ghz)
                        )
                    }
                    None => format!("{} logische Kerne", s.logical_cores),
                };
                (
                    "CPU".to_string(),
                    "% Auslastung",
                    right,
                    "100 %".to_string(),
                    cpu_samples,
                    100.0,
                    theme::PERF_STROKE,
                    theme::PERF_FILL,
                )
            }
            PerfKind::Memory => (
                "Arbeitsspeicher".to_string(),
                "Speicherauslastung",
                installed_header,
                total_gb.clone(),
                mem_samples,
                100.0,
                theme::PERF_STROKE,
                theme::PERF_FILL,
            ),
            PerfKind::Disk(di) => {
                if let Some(dc) = self.state.disk_cards.get(di) {
                    disk_owned_samples = dc.history.to_vec();
                    let ds = state::slice_for_window(&disk_owned_samples, self.state.perf_window);
                    (
                        dc.label.clone(),
                        "Aktive Zeit",
                        dc.kind.clone(),
                        "100 %".to_string(),
                        ds,
                        100.0,
                        theme::PERF_STROKE,
                        theme::PERF_FILL,
                    )
                } else {
                    (
                        "Datentr\u{00E4}ger".to_string(),
                        "Aktive Zeit",
                        state::format_disk_de(perf.disk.bytes_per_sec),
                        "100 %".to_string(),
                        disk_fallback_samples,
                        100.0,
                        theme::PERF_STROKE,
                        theme::PERF_FILL,
                    )
                }
            }
            PerfKind::Network => (
                "Ethernet".to_string(),
                "Durchsatz",
                net_adapter.to_string(),
                net_scale_label,
                net_samples,
                net_scale_max,
                theme::PERF_NET_STROKE,
                theme::PERF_NET_FILL,
            ),
            PerfKind::Gpu => (
                "GPU 0".to_string(),
                "Auslastung",
                gpu_adapter.to_string(),
                "100 %".to_string(),
                gpu_samples,
                100.0,
                theme::PERF_STROKE,
                theme::PERF_FILL,
            ),
        };

        let f = &self.fonts;
        f.classic_28.draw(
            canvas,
            chart.x - 2,
            chart.y - 59,
            &heading,
            theme::TEXT_PRIMARY,
        );
        let tr_fit = f.classic_16.fit(&top_right, (chart.w / 2).max(80));
        f.classic_16.draw_right(
            canvas,
            chart.right(),
            chart.y - 45,
            &tr_fit,
            theme::TEXT_PRIMARY,
        );
        f.classic_11
            .draw(canvas, chart.x, chart.y - 16, subtitle, theme::TEXT_MUTED);
        f.classic_11.draw_right(
            canvas,
            chart.right(),
            chart.y - 16,
            &scale_top,
            theme::TEXT_MUTED,
        );

        self.paint_area_chart(
            canvas, chart, samples, win_cap, max_val, 20, 10, stroke, fill,
        );

        self.fonts.classic_11.draw(
            canvas,
            chart.x,
            chart.bottom() + 2,
            self.state.perf_window.axis_label(self.state.refresh_speed),
            theme::TEXT_MUTED,
        );
        self.fonts.classic_11.draw_right(
            canvas,
            chart.right(),
            chart.bottom() + 2,
            "0",
            theme::TEXT_MUTED,
        );

        if self.state.perf_kind == PerfKind::Memory {
            // Speicherzusammensetzung horizontal stacked bar (exact stock dark-de-performance layout).
            let comp_label_y = chart.bottom() + 21;
            self.fonts.classic_11.draw(
                canvas,
                chart.x,
                comp_label_y,
                "Speicherzusammensetzung",
                theme::TEXT_MUTED,
            );
            let bar_y = comp_label_y + 18;
            let bar_h = 52;
            let bar_w = chart.w.max(60);
            let total_f = s.memory.total_phys.max(1) as f64;
            let used_w = ((s.memory.used_phys as f64 / total_f) * bar_w as f64)
                .round()
                .clamp(2.0, (bar_w - 4) as f64) as i32;
            let standby_b = det.cached_bytes.min(s.memory.avail_phys);
            let standby_w = ((standby_b as f64 / total_f) * bar_w as f64)
                .round()
                .clamp(0.0, (bar_w - used_w - 2).max(0) as f64) as i32;

            // In Verwendung segment (blue stroke + fill) + Standby/Free segment (crisp muted border).
            let _ = standby_w;
            canvas.fill_rect(chart.x, bar_y, used_w, bar_h, theme::PERF_FILL);
            canvas.stroke_rect(chart.x, bar_y, used_w, bar_h, theme::PERF_STROKE);
            let rest_x = chart.x + used_w + 3;
            let rest_w = (bar_w - used_w - 3).max(0);
            if rest_w > 4 {
                canvas.fill_rect(rest_x, bar_y, rest_w, bar_h, theme::PANEL_BG);
                canvas.stroke_rect(rest_x, bar_y, rest_w, bar_h, theme::PERF_STROKE);
            }

            // Two stat columns (stock label tops y=627, 678, 729; values 15 px below). The second
            // item of each row starts 20 px after the wider of the first label and value.
            let sy = bar_y + bar_h + 24;
            let in_use_val = if compressed_b > 0 {
                format!(
                    "{used_gb} ({})",
                    state::format_mem_mb_or_gb_de(compressed_b)
                )
            } else {
                used_gb
            };
            let committed_val = if det.commit_limit_bytes > 0 {
                format!(
                    "{}/{}",
                    state::format_memory_gb_de(det.committed_bytes).replace(" GB", ""),
                    state::format_memory_gb_de(det.commit_limit_bytes)
                )
            } else {
                "-".to_string()
            };
            let left_col1 = [
                ("In Verwendung (komprimiert)", in_use_val),
                ("Zugesichert", committed_val),
                (
                    "Ausgelagerter Pool",
                    state::format_memory_gb_de(det.paged_pool_bytes),
                ),
            ];
            let left_col2 = [
                ("Verf\u{00FC}gbar", avail_gb),
                ("Im Cache", state::format_memory_gb_de(det.cached_bytes)),
                (
                    "Nicht ausgelagerter Pool",
                    state::format_memory_gb_de(det.non_paged_pool_bytes),
                ),
            ];
            let f = &self.fonts;
            for (row, ((label, val), (label2, val2))) in
                left_col1.iter().zip(left_col2.iter()).enumerate()
            {
                let y = sy + row as i32 * 51;
                f.classic_12
                    .draw(canvas, chart.x, y, label, theme::TEXT_MUTED);
                f.classic_20
                    .draw(canvas, chart.x, y + 15, val, theme::TEXT_PRIMARY);
                let x2 = chart.x + f.classic_12.width(label).max(f.classic_20.width(val)) + 20;
                f.classic_12.draw(canvas, x2, y, label2, theme::TEXT_MUTED);
                f.classic_20
                    .draw(canvas, x2, y + 15, val2, theme::TEXT_PRIMARY);
            }

            // Right SMBIOS hardware specs table (stock label x=741, pitch 18 px).
            let rx = chart.x + 262;
            if rx + 180 <= chart.right() + 20 {
                let speed_s = det
                    .speed_mt_s
                    .map_or_else(|| "-".to_string(), |m| format!("{m} MT/s"));
                let slots_s = match (det.slots_used, det.slots_total) {
                    (Some(u), Some(t)) => format!("{u} von {t}"),
                    _ => "-".to_string(),
                };
                let form_s = det.form_factor.as_deref().unwrap_or("-").to_string();
                let hw_res_s = state::format_mem_mb_or_gb_de(det.hardware_reserved_bytes);
                let specs = [
                    ("Geschwindigkeit:", speed_s),
                    ("Steckpl\u{00E4}tze verwendet:", slots_s),
                    ("Formfaktor:", form_s),
                    ("F\u{00FC}r Hardware reserviert:", hw_res_s),
                ];
                for (row, (label, val)) in specs.iter().enumerate() {
                    let y = sy + row as i32 * 18;
                    self.fonts
                        .classic_12
                        .draw(canvas, rx, y, label, theme::TEXT_MUTED);
                    self.fonts
                        .classic_12
                        .draw(canvas, rx + 139, y, val, theme::TEXT_PRIMARY);
                }
            }
            return;
        }

        // Summary stats grid below the chart for CPU, Disk, Network, and GPU.
        let sy = chart.bottom() + 34;
        // Three columns as stock has them; they narrow with the chart so none leaves the window.
        let col_gap = (chart.w / 3).clamp(96, 160);
        let stats: Vec<(&str, String)> = match self.state.perf_kind {
            PerfKind::Cpu => {
                let virt = if self.state.cpu_hw.virtualization {
                    "Aktiviert"
                } else {
                    "Deaktiviert"
                };
                vec![
                    ("Auslastung", state::format_header_pct(s.cpu_percent)),
                    (
                        "Geschwindigkeit",
                        perf.cpu_ghz
                            .map_or_else(|| "-".to_string(), state::format_ghz_de),
                    ),
                    ("Prozesse", s.processes.to_string()),
                    ("Threads", state::format_int_de(s.threads)),
                    ("Handles", state::format_int_de(s.handles)),
                    ("Betriebszeit", format_uptime(s.uptime_secs)),
                    ("Kerne", self.state.cpu_hw.physical_cores.max(1).to_string()),
                    (
                        "Logische Prozessoren",
                        self.state
                            .cpu_hw
                            .logical_cores
                            .max(s.logical_cores)
                            .to_string(),
                    ),
                    ("Virtualisierung", virt.to_string()),
                ]
            }
            PerfKind::Disk(di) => {
                let (busy, bps, kind) = self
                    .state
                    .disk_cards
                    .get(di)
                    .map(|d| (d.busy_percent, d.bytes_per_sec, d.kind.as_str()))
                    .unwrap_or((perf.disk.busy_percent, perf.disk.bytes_per_sec, "SSD"));
                vec![
                    ("Aktive Zeit", state::format_header_pct(busy)),
                    ("\u{00DC}bertragungsrate", state::format_disk_de(bps)),
                    ("Typ", kind.to_string()),
                    ("Betriebszeit", format_uptime(s.uptime_secs)),
                ]
            }
            PerfKind::Network => vec![
                (
                    "Senden",
                    state::format_net_rate_de(perf.net.send_bytes_per_sec),
                ),
                (
                    "Empfangen",
                    state::format_net_rate_de(perf.net.recv_bytes_per_sec),
                ),
                ("Gesamt", state::format_net_rate_de(perf.net.bytes_per_sec)),
                ("Adapter", net_adapter.to_string()),
            ],
            PerfKind::Gpu => {
                let temp_s = perf
                    .gpu
                    .temperature_c
                    .map_or_else(|| "-".to_string(), |t| format!("{t} \u{00B0}C"));
                let (ded_s, shr_s) = match self.state.gpu_mem {
                    Some(gm) => (
                        state::format_mem_mb_or_gb_de(gm.dedicated_used_bytes),
                        state::format_mem_mb_or_gb_de(gm.shared_used_bytes),
                    ),
                    None => ("-".to_string(), "-".to_string()),
                };
                vec![
                    (
                        "Auslastung",
                        state::format_header_pct(perf.gpu.total_percent),
                    ),
                    ("GPU-Temperatur", temp_s),
                    ("Aktive PIDs", perf.gpu.per_pid.len().to_string()),
                    ("Dedizierter GPU-Speicher", ded_s),
                    ("Freigegebener GPU-Speicher", shr_s),
                    ("Adapter", gpu_adapter.to_string()),
                ]
            }
            PerfKind::Memory => unreachable!(),
        };
        for (i, (label, value)) in stats.iter().enumerate() {
            let col = (i % 3) as i32;
            let row = (i / 3) as i32;
            let x = chart.x + col * col_gap;
            let y = sy + row * 54;
            let lbl_fit = self.fonts.classic_12.fit(label, col_gap - 8);
            self.fonts
                .classic_12
                .draw(canvas, x, y, &lbl_fit, theme::TEXT_MUTED);
            let val_fit = self.fonts.classic_20.fit(value, col_gap - 8);
            self.fonts
                .classic_20
                .draw(canvas, x, y + 15, &val_fit, theme::TEXT_PRIMARY);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_perf_card(
        &self,
        canvas: &mut Canvas,
        hover: &HoverEngine<HoverTarget>,
        rect: state::Rect,
        kind: PerfKind,
        title: &str,
        sub1: &str,
        sub2: Option<&str>,
        samples: &[f32],
        capacity: usize,
        max_val: f32,
        stroke: u32,
        fill: u32,
    ) {
        let active = self.state.perf_kind == kind;
        let h_alpha = hover.alpha_for(HoverTarget::PerfCard(kind));
        // Stock's selected card is a square-cornered fill.
        if active {
            canvas.fill_rect(rect.x, rect.y, rect.w, rect.h, theme::PERF_CARD_ACTIVE);
        } else if h_alpha > 0.0 {
            let bg = blend_rgb(theme::PANEL_BG, theme::PERF_CARD_ACTIVE, h_alpha * 0.7);
            canvas.fill_rect(rect.x, rect.y, rect.w, rect.h, bg);
        }
        let thumb_h = if sub2.is_some() { 46 } else { 40 };
        let thumb = state::Rect::new(rect.x + 10, rect.y + 10, 60, thumb_h);
        self.paint_area_chart(
            canvas, thumb, samples, capacity, max_val, 0, 0, stroke, fill,
        );
        let text_x = thumb.right() + 10;
        let avail = (rect.right() - text_x - 6).max(30);
        let f = &self.fonts;
        // Stock lets titles run to the card edge but cuts the adapter line a little earlier.
        let title_fit = f.classic_16.fit(title, avail + 6);
        f.classic_16
            .draw(canvas, text_x, rect.y + 5, &title_fit, theme::TEXT_PRIMARY);
        let s1_fit = f.classic_12.fit(sub1, avail - 10);
        f.classic_12
            .draw(canvas, text_x, rect.y + 26, &s1_fit, theme::TEXT_MUTED);
        if let Some(s2) = sub2 {
            let s2_fit = f.classic_12.fit(s2, avail + 6);
            f.classic_12
                .draw(canvas, text_x, rect.y + 41, &s2_fit, theme::TEXT_MUTED);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_area_chart(
        &self,
        canvas: &mut Canvas,
        rect: state::Rect,
        samples: &[f32],
        capacity: usize,
        max_val: f32,
        grid_cols: i32,
        grid_rows: i32,
        stroke_color: u32,
        fill_color: u32,
    ) {
        if rect.w <= 2 || rect.h <= 2 {
            return;
        }
        let box_bg = if grid_cols == 0 {
            theme::PERF_THUMB_BG
        } else {
            theme::PANEL_BG
        };
        canvas.fill_rect(rect.x, rect.y, rect.w, rect.h, box_bg);

        // Internal grid lines, placed as measured on stock (38.65 x 33.9 px pitch here; stock's
        // vertical lines scroll with time, this is the phase of the reference capture).
        if grid_cols > 0 {
            for i in 1..grid_cols {
                let gx = rect.x + (i * (rect.w + 12) + 9) / grid_cols;
                canvas.fill_rect(gx, rect.y + 1, 1, rect.h - 2, theme::PERF_GRID);
            }
        }
        if grid_rows > 0 {
            for i in 1..grid_rows {
                let gy = rect.y + (i * (rect.h * 10 - 1) + 50) / (grid_rows * 10);
                canvas.fill_rect(rect.x + 1, gy, rect.w - 2, 1, theme::PERF_GRID);
            }
        }

        // Plot right-aligned history matching the active window (60 or 240 samples).
        let scale = if max_val.is_finite() && max_val > 0.0 {
            max_val
        } else {
            100.0
        };
        let capacity = capacity.max(2);
        if !samples.is_empty() {
            let inner_h = (rect.h - 2).max(1) as f32;
            let inner_w = (rect.w - 2).max(1) as f32;
            let start_slot = capacity.saturating_sub(samples.len());
            let mut prev_y: Option<f32> = None;
            let mut first_drawn = false;

            for px_i in 0..(rect.w - 2) {
                let t = px_i as f32 / inner_w;
                let pos = t * (capacity - 1) as f32;
                if pos + 0.001 < start_slot as f32 {
                    continue;
                }
                let idx_f = (pos - start_slot as f32).clamp(0.0, (samples.len() - 1) as f32);
                let i0 = idx_f.floor() as usize;
                let i1 = (i0 + 1).min(samples.len() - 1);
                let frac = idx_f - i0 as f32;
                let raw = samples[i0] * (1.0 - frac) + samples[i1] * frac;
                let val = (raw / scale).clamp(0.0, 1.0);
                let yf = (rect.bottom() - 2) as f32 - val * inner_h;
                let yi = yf.round() as i32;
                let x = rect.x + 1 + px_i;

                // Sloped leading edge matching stock Task Manager when history starts mid-chart.
                if !first_drawn && start_slot > 0 && px_i > 0 {
                    let slope_w = (rect.w / 60).clamp(4, 12);
                    let base_y = (rect.bottom() - 2) as f32;
                    for step in 1..=slope_w {
                        let sx = x - step;
                        if sx <= rect.x {
                            break;
                        }
                        let st = 1.0 - step as f32 / slope_w as f32;
                        let sy = (base_y + (yf - base_y) * st).round() as i32;
                        let fill_top = sy.clamp(rect.y + 1, rect.bottom() - 1);
                        let fill_h = (rect.bottom() - 1) - fill_top;
                        if fill_h > 0 {
                            canvas.fill_rect(sx, fill_top, 1, fill_h, fill_color);
                        }
                        let next_st = (1.0 - (step - 1) as f32 / slope_w as f32).clamp(0.0, 1.0);
                        let next_sy = (base_y + (yf - base_y) * next_st).round() as i32;
                        let (slo, shi) = if sy <= next_sy {
                            (sy, next_sy)
                        } else {
                            (next_sy, sy)
                        };
                        for y in slo.max(rect.y + 1)..=shi.min(rect.bottom() - 2) {
                            canvas.fill_rect(sx, y, 1, 1, stroke_color);
                        }
                    }
                }
                first_drawn = true;

                // Area fill beneath the curve.
                let fill_top = yi.clamp(rect.y + 1, rect.bottom() - 1);
                let fill_h = (rect.bottom() - 1) - fill_top;
                if fill_h > 0 {
                    canvas.fill_rect(x, fill_top, 1, fill_h, fill_color);
                }

                // Continuous stroke connecting adjacent columns cleanly.
                let y0 = prev_y.map(|p| p.round() as i32).unwrap_or(yi);
                let (lo, hi) = if y0 <= yi { (y0, yi) } else { (yi, y0) };
                for y in lo.max(rect.y + 1)..=hi.min(rect.bottom() - 2) {
                    canvas.fill_rect(x, y, 1, 1, stroke_color);
                }
                prev_y = Some(yf);
            }
        }

        // Muted gray 1 px outline around the graph box matching stock dark-de-performance.png.
        canvas.stroke_rect(rect.x, rect.y, rect.w, rect.h, theme::PERF_BORDER);
    }

    fn paint_app_history_view(&self, canvas: &mut Canvas, hover: &HoverEngine<HoverTarget>) {
        // Banner above header matching dark-de-apphistory.png.
        let banner_y = self.layout.cmd_bar.bottom() + 2;
        let text_x = self.layout.panel.x + 16;
        self.fonts.classic_12.draw(
            canvas,
            text_x,
            banner_y + 13,
            "Ressourcenauslastung dieser Sitzung f\u{00FC}r aktuelle Apps.",
            theme::TEXT_PRIMARY,
        );
        let link_alpha = hover.alpha_for(HoverTarget::AppHistoryReset);
        let link_color = if link_alpha > 0.0 {
            blend_rgb(theme::HYPERLINK_BLUE, theme::TEXT_PRIMARY, link_alpha * 0.4)
        } else {
            theme::HYPERLINK_BLUE
        };
        let reset_label = "Auslastungsverlauf l\u{00F6}schen";
        self.fonts
            .classic_12
            .draw(canvas, text_x, banner_y + 30, reset_label, link_color);

        let hdr = self.layout.app_history_header_bar;
        let sort_col_active = self.state.sort_app_history;
        let sort_asc = self.state.sort_app_history_asc;

        for (i, (sort_col, rect)) in self.layout.app_history_cols.iter().enumerate() {
            let is_sorted = sort_col.is_some_and(|c| c == sort_col_active);
            let h_alpha = sort_col
                .map(|c| hover.alpha_for(HoverTarget::AppHistoryHeader(c)))
                .unwrap_or(0.0);
            let bg = if is_sorted {
                theme::HEADER_ACTIVE_BG
            } else if h_alpha > 0.0 {
                blend_rgb(theme::PANEL_BG, theme::HEADER_ACTIVE_BG, h_alpha)
            } else {
                theme::PANEL_BG
            };
            canvas.fill_rect(rect.x, rect.y, rect.w, rect.h, bg);
            if is_sorted {
                let arrow = if sort_asc {
                    theme::GLYPH_CHEVRON_UP
                } else {
                    theme::GLYPH_CHEVRON_DOWN
                };
                self.fonts.glyph_9.draw(
                    canvas,
                    (rect.x + rect.w / 2 - 10, rect.y + 5),
                    arrow,
                    theme::TEXT_MUTED,
                    255,
                    opaque_surface(bg),
                );
            }
            let label = self
                .fonts
                .classic_12
                .fit(theme::APP_HISTORY_COL_LABELS[i], rect.w - 16);
            if i == 0 {
                self.fonts.classic_12.draw(
                    canvas,
                    rect.x + 16,
                    rect.y + 15,
                    &label,
                    theme::TEXT_MUTED,
                );
            } else {
                self.fonts.classic_12.draw_right(
                    canvas,
                    rect.right() - 7,
                    rect.y + 15,
                    &label,
                    theme::TEXT_MUTED,
                );
            }
            canvas.fill_rect(rect.right() - 1, rect.y, 1, rect.h, theme::TABLE_DIVIDER);
            if is_sorted {
                canvas.stroke_rect(rect.x, rect.y, rect.w, rect.h, theme::HEADER_FOCUS_BORDER);
            }
        }
        canvas.fill_rect(hdr.x, hdr.bottom(), hdr.w, 1, theme::TABLE_DIVIDER);

        let area = self.layout.app_history_list_area;
        let max_s = self.state.max_scroll(area.h);
        let scrollbar_w = if max_s > 0 { theme::SCROLLBAR_W } else { 0 };
        let content_right = area.right() - scrollbar_w;
        let first = (self.state.scroll_px / theme::APP_HISTORY_ROW_H).max(0) as usize;
        let vis_count = (area.h / theme::APP_HISTORY_ROW_H + 2) as usize;
        let cols = &self.layout.app_history_cols;

        for (idx, row) in self
            .state
            .app_history_rows
            .iter()
            .enumerate()
            .skip(first)
            .take(vis_count)
        {
            let sy = area.y + idx as i32 * theme::APP_HISTORY_ROW_H - self.state.scroll_px;
            let vis_top = sy.max(area.y);
            let vis_bot = (sy + theme::APP_HISTORY_ROW_H).min(area.bottom());
            if vis_top >= vis_bot {
                continue;
            }
            let selected = self.state.selected_row == Some(idx);
            let h_alpha = hover.alpha_for(HoverTarget::Row(idx));
            let name_bg = if selected {
                theme::ROW_SELECTED_BG
            } else if h_alpha > 0.0 {
                blend_rgb(theme::PANEL_BG, ROW_HOVER, h_alpha * 0.25)
            } else {
                theme::PANEL_BG
            };
            canvas.fill_rect(
                cols[0].1.x,
                vis_top,
                (cols[0].1.w - 1).min(content_right - cols[0].1.x).max(0),
                vis_bot - vis_top,
                name_bg,
            );
            if selected {
                canvas.fill_rect(
                    cols[0].1.x,
                    vis_top + 4,
                    3,
                    (vis_bot - vis_top - 8).max(2),
                    theme::ACCENT_BLUE,
                );
            }
            if cols[0].1.right() - 1 < content_right {
                canvas.fill_rect(
                    cols[0].1.right() - 1,
                    vis_top,
                    1,
                    vis_bot - vis_top,
                    theme::TABLE_DIVIDER,
                );
            }

            let ty = sy + 6;
            if sy + 6 >= area.y && sy + 22 <= area.bottom() {
                self.icons
                    .draw_for_path(canvas, row.exe_path.as_deref(), cols[0].1.x + 36, sy + 6);
            }
            if ty >= area.y && ty + 14 <= area.bottom() {
                let name_fit = self.fonts.classic_12.fit(&row.name, cols[0].1.w - 64);
                self.fonts.classic_12.draw(
                    canvas,
                    cols[0].1.x + 58,
                    ty,
                    &name_fit,
                    theme::TEXT_PRIMARY,
                );
            }

            let values = [
                format_cpu_duration(row.cpu_time_secs),
                format_mb_int_de(row.net_bytes),
                format!("{} MB", row.notifications),
            ];
            for j in 0..3 {
                let col_rect = cols[1 + j].1;
                let base_heat = theme::HEATMAP_LEVEL_0;
                let cell_bg = if selected {
                    blend_rgb(base_heat, theme::TEXT_PRIMARY, 0.08)
                } else if h_alpha > 0.0 {
                    blend_rgb(base_heat, theme::TEXT_PRIMARY, h_alpha * 0.06)
                } else {
                    base_heat
                };
                let cell_w = (col_rect.w - 1).min(content_right - col_rect.x).max(0);
                if cell_w > 0 {
                    canvas.fill_rect(col_rect.x, vis_top, cell_w, vis_bot - vis_top, cell_bg);
                }
                if col_rect.right() - 1 < content_right {
                    canvas.fill_rect(
                        col_rect.right() - 1,
                        vis_top,
                        1,
                        vis_bot - vis_top,
                        theme::HEATMAP_DIVIDER,
                    );
                }
                if ty >= area.y && ty + 14 <= area.bottom() && cell_w > 12 {
                    let s = &values[j];
                    let sw = self.fonts.classic_12.width(s);
                    self.fonts.classic_12.draw(
                        canvas,
                        col_rect.right() - 7 - sw,
                        ty,
                        s,
                        theme::TEXT_PRIMARY,
                    );
                }
            }
        }

        if let Some(track) = self.layout.scrollbar_track(Page::AppHistory, max_s)
            && let Some(geom) = scrollbar::compute_thumb(
                track,
                Orientation::Vertical,
                self.state.scroll_px,
                max_s,
                area.h,
                self.scrollbars.is_expanded(BarId::ListV),
            )
        {
            scrollbar::paint_scrollbar(
                canvas,
                &geom,
                self.scrollbars.hover_for(BarId::ListV),
                self.scrollbars.is_dragging_bar(BarId::ListV),
            );
        }
    }

    fn paint_startup_view(&self, canvas: &mut Canvas, hover: &HoverEngine<HoverTarget>) {
        // Right-aligned BIOS time banner matching dark-de-startup.png (`y=120`).
        if let Some(bios_ms) = self.state.bios_time_ms {
            let banner_y = self.layout.cmd_bar.bottom() + 2;
            // Stock puts the value one pixel further than two spaces would.
            const LABEL: &str = "Letzte BIOS-Zeit:  ";
            let value = format_bios_time_de(bios_ms);
            let gap = self.fonts.classic_12.width(LABEL);
            let tw = gap + self.fonts.classic_12.width(&value);
            let tx = (self.layout.panel.right() - 19 - tw).max(self.layout.panel.x + 12);
            let ty = banner_y + 17;
            self.fonts
                .classic_12
                .draw(canvas, tx, ty, LABEL, theme::TEXT_PRIMARY);
            self.fonts
                .classic_12
                .draw(canvas, tx + gap + 1, ty, &value, theme::TEXT_PRIMARY);
        }

        let hdr = self.layout.startup_header_bar;
        let sort = self.state.sort_startup;

        for (i, (sort_col, rect)) in self.layout.startup_cols.iter().enumerate() {
            let is_sorted = sort_col.is_some_and(|c| c == sort.column);
            let h_alpha = sort_col
                .map(|c| hover.alpha_for(HoverTarget::StartupHeader(c)))
                .unwrap_or(0.0);
            let bg = if is_sorted {
                theme::HEADER_ACTIVE_BG
            } else if h_alpha > 0.0 {
                blend_rgb(theme::PANEL_BG, theme::HEADER_ACTIVE_BG, h_alpha)
            } else {
                theme::PANEL_BG
            };
            canvas.fill_rect(rect.x, rect.y, rect.w, rect.h, bg);
            if is_sorted {
                let arrow = if sort.ascending {
                    theme::GLYPH_CHEVRON_UP
                } else {
                    theme::GLYPH_CHEVRON_DOWN
                };
                self.fonts.glyph_9.draw(
                    canvas,
                    (rect.x + rect.w / 2 - 9, rect.y + 5),
                    arrow,
                    theme::TEXT_MUTED,
                    255,
                    opaque_surface(bg),
                );
            }
            let label = self
                .fonts
                .classic_12
                .fit(theme::STARTUP_COL_LABELS[i], rect.w - 12);
            let label_x = rect.x + if i == 0 { 15 } else { 7 };
            self.fonts
                .classic_12
                .draw(canvas, label_x, rect.y + 14, &label, theme::TEXT_MUTED);
            canvas.fill_rect(
                rect.right() - if is_sorted { 2 } else { 1 },
                rect.y,
                1,
                rect.h,
                theme::TABLE_DIVIDER,
            );
            if is_sorted {
                canvas.stroke_rect(rect.x, rect.y, rect.w, rect.h, theme::HEADER_FOCUS_BORDER);
            }
        }
        canvas.fill_rect(hdr.x, hdr.bottom(), hdr.w, 1, theme::TABLE_DIVIDER);

        let area = self.layout.startup_list_area;
        let max_s = self.state.max_scroll(area.h);
        let scrollbar_w = if max_s > 0 { theme::SCROLLBAR_W } else { 0 };
        let content_right = area.right() - scrollbar_w;
        let first = (self.state.scroll_px / theme::STARTUP_ROW_H).max(0) as usize;
        let vis_count = (area.h / theme::STARTUP_ROW_H + 2) as usize;
        let cols = &self.layout.startup_cols;

        for (idx, entry) in self
            .state
            .startup_rows
            .iter()
            .enumerate()
            .skip(first)
            .take(vis_count)
        {
            let sy = area.y + idx as i32 * theme::STARTUP_ROW_H - self.state.scroll_px;
            let vis_top = sy.max(area.y);
            let vis_bot = (sy + theme::STARTUP_ROW_H).min(area.bottom());
            if vis_top >= vis_bot {
                continue;
            }
            let selected = self.state.selected_row == Some(idx);
            let h_alpha = hover.alpha_for(HoverTarget::Row(idx));
            let bg = if selected {
                theme::ROW_SELECTED_BG
            } else if h_alpha > 0.0 {
                blend_rgb(theme::PANEL_BG, ROW_HOVER, h_alpha * 0.25)
            } else {
                theme::PANEL_BG
            };
            canvas.fill_rect(
                area.x,
                vis_top,
                (content_right - area.x).max(0),
                vis_bot - vis_top,
                bg,
            );
            if selected {
                canvas.fill_rect(
                    area.x,
                    vis_top + 4,
                    3,
                    (vis_bot - vis_top - 8).max(2),
                    theme::ACCENT_BLUE,
                );
            }

            let ty = sy + 6;
            if ty >= area.y && ty + 14 <= area.bottom() {
                let exe = extract_exe_path(&entry.command);
                if sy + 6 >= area.y && sy + 22 <= area.bottom() {
                    self.icons
                        .draw_for_path(canvas, exe.as_deref(), cols[0].1.x + 36, sy + 6);
                }
                let name_fit = self.fonts.classic_12.fit(&entry.name, cols[0].1.w - 64);
                self.fonts.classic_12.draw(
                    canvas,
                    cols[0].1.x + 58,
                    ty,
                    &name_fit,
                    theme::TEXT_PRIMARY,
                );
                let pub_fit = self
                    .fonts
                    .classic_12
                    .fit(&entry.publisher, cols[1].1.w - 12);
                self.fonts.classic_12.draw(
                    canvas,
                    cols[1].1.x + 6,
                    ty,
                    &pub_fit,
                    theme::TEXT_PRIMARY,
                );
                let status_fit = self
                    .fonts
                    .classic_12
                    .fit(entry.status.label_de(), cols[2].1.w - 12);
                self.fonts.classic_12.draw(
                    canvas,
                    cols[2].1.x + 6,
                    ty,
                    &status_fit,
                    theme::TEXT_PRIMARY,
                );
                let impact_fit = self.fonts.classic_12.fit(&entry.impact, cols[3].1.w - 12);
                self.fonts.classic_12.draw(
                    canvas,
                    cols[3].1.x + 6,
                    ty,
                    &impact_fit,
                    theme::TEXT_PRIMARY,
                );
            }
            for (_, rect) in cols {
                if rect.right() - 1 < content_right {
                    canvas.fill_rect(
                        rect.right() - 1,
                        vis_top,
                        1,
                        vis_bot - vis_top,
                        theme::TABLE_DIVIDER,
                    );
                }
            }
        }

        if let Some(track) = self.layout.scrollbar_track(Page::Startup, max_s)
            && let Some(geom) = scrollbar::compute_thumb(
                track,
                Orientation::Vertical,
                self.state.scroll_px,
                max_s,
                area.h,
                self.scrollbars.is_expanded(BarId::ListV),
            )
        {
            scrollbar::paint_scrollbar(
                canvas,
                &geom,
                self.scrollbars.hover_for(BarId::ListV),
                self.scrollbars.is_dragging_bar(BarId::ListV),
            );
        }
    }

    fn paint_users_view(&self, canvas: &mut Canvas, hover: &HoverEngine<HoverTarget>) {
        let hdr = self.layout.users_header_bar;
        let summary_owned: [String; 6] = [
            String::new(),
            String::new(),
            state::format_header_pct(self.state.summary.cpu_percent),
            format!("{}%", self.state.summary.memory.load_percent),
            state::format_header_pct(self.state.perf.disk.busy_percent),
            state::format_header_pct(state::net_util_percent(self.state.perf.net.bytes_per_sec)),
        ];

        for (i, rect) in self.layout.users_cols.iter().enumerate() {
            let bg = if i == 0 {
                theme::HEADER_ACTIVE_BG
            } else {
                theme::PANEL_BG
            };
            canvas.fill_rect(rect.x, rect.y, rect.w, rect.h, bg);
            if i == 0 {
                self.fonts.glyph_9.draw(
                    canvas,
                    (rect.x + rect.w / 2 - 10, rect.y + 6),
                    theme::GLYPH_CHEVRON_UP,
                    theme::TEXT_MUTED,
                    255,
                    opaque_surface(bg),
                );
            }
            if i >= 2 {
                let pct = &summary_owned[i];
                self.fonts.classic_16.draw_right(
                    canvas,
                    rect.right() - 7,
                    rect.y + 6,
                    pct,
                    theme::TEXT_PRIMARY,
                );
                let label = self
                    .fonts
                    .classic_12
                    .fit(theme::USERS_COL_LABELS[i], rect.w - 16);
                self.fonts.classic_12.draw_right(
                    canvas,
                    rect.right() - 7,
                    rect.y + 30,
                    &label,
                    theme::TEXT_MUTED,
                );
            } else {
                let label = self
                    .fonts
                    .classic_12
                    .fit(theme::USERS_COL_LABELS[i], rect.w - 12);
                self.fonts.classic_12.draw(
                    canvas,
                    rect.x + if i == 0 { 16 } else { 6 },
                    rect.y + 29,
                    &label,
                    theme::TEXT_MUTED,
                );
            }
            canvas.fill_rect(
                rect.right() - if i == 0 { 2 } else { 1 },
                rect.y,
                1,
                rect.h,
                theme::TABLE_DIVIDER,
            );
            if i == 0 {
                canvas.stroke_rect(
                    rect.x,
                    rect.y + 1,
                    rect.w,
                    rect.h - 1,
                    theme::HEADER_FOCUS_BORDER,
                );
            }
        }
        canvas.fill_rect(hdr.x, hdr.bottom(), hdr.w, 1, theme::TABLE_DIVIDER);

        let area = self.layout.users_list_area;
        let max_s = self.state.max_scroll(area.h);
        let scrollbar_w = if max_s > 0 { theme::SCROLLBAR_W } else { 0 };
        let content_right = area.right() - scrollbar_w;
        let total_mem = self.state.summary.memory.total_phys;
        let first = (self.state.scroll_px / theme::USERS_ROW_H).max(0) as usize;
        let vis_count = (area.h / theme::USERS_ROW_H + 2) as usize;
        let cols = &self.layout.users_cols;

        for (idx, row) in self
            .state
            .user_rows
            .iter()
            .enumerate()
            .skip(first)
            .take(vis_count)
        {
            let sy = area.y + idx as i32 * theme::USERS_ROW_H - self.state.scroll_px;
            let vis_top = sy.max(area.y);
            let vis_bot = (sy + theme::USERS_ROW_H).min(area.bottom());
            if vis_top >= vis_bot {
                continue;
            }
            let selected = self.state.selected_row == Some(idx);
            let h_alpha = hover.alpha_for(HoverTarget::Row(idx));
            let base_bg = if selected {
                theme::ROW_SELECTED_BG
            } else if h_alpha > 0.0 {
                blend_rgb(theme::PANEL_BG, ROW_HOVER, h_alpha * 0.25)
            } else {
                theme::PANEL_BG
            };
            canvas.fill_rect(
                cols[0].x,
                vis_top,
                (cols[1].right() - cols[0].x)
                    .min(content_right - cols[0].x)
                    .max(0),
                vis_bot - vis_top,
                base_bg,
            );
            if selected {
                canvas.fill_rect(
                    cols[0].x,
                    vis_top + 4,
                    3,
                    (vis_bot - vis_top - 8).max(2),
                    theme::ACCENT_BLUE,
                );
            }

            let ty = sy + 6;
            let (cpu, mem, disk, net) = match row {
                UserDisplayRow::Session {
                    user_name,
                    status,
                    process_count,
                    expanded,
                    cpu_percent,
                    memory_bytes,
                    disk_bytes_per_sec,
                    net_bytes_per_sec,
                    ..
                } => {
                    if sy + 8 >= area.y && sy + 20 <= area.bottom() {
                        let glyph = if *expanded {
                            theme::GLYPH_CHEVRON_DOWN
                        } else {
                            theme::GLYPH_CHEVRON_RIGHT
                        };
                        self.fonts.glyph_10.draw(
                            canvas,
                            (cols[0].x + 17, sy + 9),
                            glyph,
                            theme::TEXT_MUTED,
                            255,
                            opaque_surface(base_bg),
                        );
                    }
                    if sy + 7 >= area.y && sy + 21 <= area.bottom() {
                        self.fonts.glyph_12.draw(
                            canvas,
                            (cols[0].x + 36, sy + 8),
                            theme::GLYPH_USERS,
                            theme::TEXT_PRIMARY,
                            255,
                            opaque_surface(base_bg),
                        );
                    }
                    if ty >= area.y && ty + 14 <= area.bottom() {
                        let label = format!("{user_name} ({process_count})");
                        let fit = self.fonts.classic_12.fit(&label, cols[0].w - 64);
                        self.fonts.classic_12.draw(
                            canvas,
                            cols[0].x + 58,
                            ty,
                            &fit,
                            theme::TEXT_PRIMARY,
                        );
                        let display_status = if status == "Aktiv" {
                            ""
                        } else {
                            status.as_str()
                        };
                        if !display_status.is_empty() {
                            let st_fit = self.fonts.classic_12.fit(display_status, cols[1].w - 12);
                            self.fonts.classic_12.draw(
                                canvas,
                                cols[1].x + 6,
                                ty,
                                &st_fit,
                                theme::TEXT_MUTED,
                            );
                        }
                    }
                    (
                        *cpu_percent,
                        *memory_bytes,
                        *disk_bytes_per_sec,
                        *net_bytes_per_sec,
                    )
                }
                UserDisplayRow::Process(p) => {
                    let icon_x = cols[0].x + 50;
                    if sy + 6 >= area.y && sy + 22 <= area.bottom() {
                        self.icons.draw_for_pid(canvas, p.pid, icon_x, sy + 6);
                    }
                    if ty >= area.y && ty + 14 <= area.bottom() {
                        let fit = self
                            .fonts
                            .classic_12
                            .fit(&p.display_name, cols[0].right() - icon_x - 28);
                        self.fonts.classic_12.draw(
                            canvas,
                            icon_x + 22,
                            ty,
                            &fit,
                            theme::TEXT_PRIMARY,
                        );
                    }
                    (
                        p.cpu_percent,
                        p.memory_bytes,
                        p.disk_bytes_per_sec,
                        p.net_bytes_per_sec,
                    )
                }
            };

            if cols[0].right() - 1 < content_right {
                canvas.fill_rect(
                    cols[0].right() - 1,
                    vis_top,
                    1,
                    vis_bot - vis_top,
                    theme::TABLE_DIVIDER,
                );
            }
            if cols[1].right() - 1 < content_right {
                canvas.fill_rect(
                    cols[1].right() - 1,
                    vis_top,
                    1,
                    vis_bot - vis_top,
                    theme::TABLE_DIVIDER,
                );
            }

            let heat_levels = [
                heat_level_cpu(cpu),
                heat_level_memory(mem, total_mem),
                heat_level_disk(disk),
                heat_level_net(net),
            ];
            let heat_texts = [
                state::format_row_pct_de(cpu),
                state::format_memory_mb_de(mem),
                state::format_disk_de(disk),
                format_net_mbps_de(net),
            ];
            for j in 0..4 {
                let col_rect = cols[2 + j];
                let base_heat = theme::heat_color(heat_levels[j]);
                let cell_bg = if selected {
                    blend_rgb(base_heat, theme::TEXT_PRIMARY, 0.08)
                } else if h_alpha > 0.0 {
                    blend_rgb(base_heat, theme::TEXT_PRIMARY, h_alpha * 0.06)
                } else {
                    base_heat
                };
                let cell_w = (col_rect.w - 1).min(content_right - col_rect.x).max(0);
                if cell_w > 0 {
                    canvas.fill_rect(col_rect.x, vis_top, cell_w, vis_bot - vis_top, cell_bg);
                }
                if col_rect.right() - 1 < content_right {
                    let divider = if heat_levels[j] >= 1 {
                        theme::USERS_HEATMAP_DIVIDER_L1
                    } else {
                        theme::HEATMAP_DIVIDER
                    };
                    canvas.fill_rect(col_rect.right() - 1, vis_top, 1, vis_bot - vis_top, divider);
                }
                if ty >= area.y && ty + 14 <= area.bottom() && cell_w > 12 {
                    let s = &heat_texts[j];
                    let sw = self.fonts.classic_12.width(s);
                    self.fonts.classic_12.draw(
                        canvas,
                        col_rect.right() - 7 - sw,
                        ty,
                        s,
                        theme::TEXT_PRIMARY,
                    );
                }
            }
        }

        if let Some(track) = self.layout.scrollbar_track(Page::Users, max_s)
            && let Some(geom) = scrollbar::compute_thumb(
                track,
                Orientation::Vertical,
                self.state.scroll_px,
                max_s,
                area.h,
                self.scrollbars.is_expanded(BarId::ListV),
            )
        {
            scrollbar::paint_scrollbar(
                canvas,
                &geom,
                self.scrollbars.hover_for(BarId::ListV),
                self.scrollbars.is_dragging_bar(BarId::ListV),
            );
        }
    }

    fn paint_services_view(&self, canvas: &mut Canvas, hover: &HoverEngine<HoverTarget>) {
        let sort = self.state.sort_services;

        for (i, (sort_col, rect)) in self.layout.services_cols.iter().enumerate() {
            let is_sorted = sort_col.is_some_and(|c| c == sort.column);
            let h_alpha = sort_col
                .map(|c| hover.alpha_for(HoverTarget::ServiceHeader(c)))
                .unwrap_or(0.0);
            // Stock's list view marks the sorted column only with a chevron at its top centre.
            let bg = if h_alpha > 0.0 {
                blend_rgb(theme::PANEL_BG, theme::HEADER_ACTIVE_BG, h_alpha)
            } else {
                theme::PANEL_BG
            };
            canvas.fill_rect(rect.x, rect.y, rect.w, rect.h, bg);
            let label = self
                .fonts
                .classic_13
                .fit(theme::SERVICES_COL_LABELS[i], rect.w - 10);
            self.fonts
                .classic_13
                .draw(canvas, rect.x + 6, rect.y + 4, &label, theme::TEXT_PRIMARY);
            if is_sorted {
                let arrow = if sort.ascending {
                    theme::GLYPH_CHEVRON_UP
                } else {
                    theme::GLYPH_CHEVRON_DOWN
                };
                self.fonts.glyph_9.draw(
                    canvas,
                    (rect.x + rect.w / 2 - 4, rect.y - 1),
                    arrow,
                    theme::TEXT_MUTED,
                    255,
                    opaque_surface(bg),
                );
            }
            canvas.fill_rect(
                rect.right() - 1,
                rect.y + 1,
                1,
                rect.h,
                theme::DETAILS_HEADER_DIVIDER,
            );
        }

        let area = self.layout.services_list_area;
        let max_s = self.state.max_scroll(area.h);
        let scrollbar_w = if max_s > 0 { theme::SCROLLBAR_W } else { 0 };
        let content_right = area.right() - scrollbar_w;
        let first = (self.state.scroll_px / theme::SERVICES_ROW_H).max(0) as usize;
        let vis_count = (area.h / theme::SERVICES_ROW_H + 2) as usize;
        let cols = &self.layout.services_cols;

        for (idx, svc) in self
            .state
            .service_rows
            .iter()
            .enumerate()
            .skip(first)
            .take(vis_count)
        {
            let sy = area.y + idx as i32 * theme::SERVICES_ROW_H - self.state.scroll_px;
            let vis_top = sy.max(area.y);
            let vis_bot = (sy + theme::SERVICES_ROW_H).min(area.bottom());
            if vis_top >= vis_bot {
                continue;
            }
            let selected = self.state.selected_row == Some(idx);
            let h_alpha = hover.alpha_for(HoverTarget::Row(idx));
            let bg = if selected {
                theme::ROW_SELECTED_BG
            } else if h_alpha > 0.0 {
                blend_rgb(theme::PANEL_BG, ROW_HOVER, h_alpha * 0.25)
            } else {
                theme::PANEL_BG
            };
            canvas.fill_rect(
                area.x,
                vis_top,
                (content_right - area.x).max(0),
                vis_bot - vis_top,
                bg,
            );
            if selected {
                canvas.fill_rect(
                    area.x,
                    vis_top + 3,
                    3,
                    (vis_bot - vis_top - 6).max(2),
                    theme::ACCENT_BLUE,
                );
            }

            let ty = sy + 4;
            if ty >= area.y && ty + 14 <= area.bottom() {
                if sy + 6 >= area.y && sy + 19 <= area.bottom() {
                    // The stock gear pair is the icon of services.msc, taken from Windows.
                    if !self.icons.draw_services(canvas, cols[0].1.x + 8, sy + 4) {
                        self.fonts.glyph_12.draw(
                            canvas,
                            (cols[0].1.x + 10, sy + 6),
                            theme::GLYPH_SERVICES,
                            theme::TEXT_MUTED,
                            255,
                            opaque_surface(bg),
                        );
                    }
                }
                let name_fit = self.fonts.classic_13.fit(&svc.name, cols[0].1.w - 34);
                self.fonts.classic_13.draw(
                    canvas,
                    cols[0].1.x + 30,
                    ty,
                    &name_fit,
                    theme::TEXT_PRIMARY,
                );
                if let Some(pid) = svc.pid {
                    let pid_s = pid.to_string();
                    self.fonts.classic_13.draw(
                        canvas,
                        cols[1].1.x + 6,
                        ty,
                        &pid_s,
                        theme::TEXT_PRIMARY,
                    );
                }
                let desc_fit = self
                    .fonts
                    .classic_13
                    .fit(&svc.description, cols[2].1.w - 12);
                self.fonts.classic_13.draw(
                    canvas,
                    cols[2].1.x + 6,
                    ty,
                    &desc_fit,
                    theme::TEXT_PRIMARY,
                );
                let st_fit = self
                    .fonts
                    .classic_13
                    .fit(svc.status.label_de(), cols[3].1.w - 16);
                self.fonts.classic_13.draw(
                    canvas,
                    cols[3].1.x + 6,
                    ty,
                    &st_fit,
                    theme::TEXT_PRIMARY,
                );
                let grp_fit = self.fonts.classic_13.fit(&svc.group, cols[4].1.w - 16);
                self.fonts.classic_13.draw(
                    canvas,
                    cols[4].1.x + 6,
                    ty,
                    &grp_fit,
                    theme::TEXT_PRIMARY,
                );
            }

            // Classic SysListView32 2 px vertical body divider pair (#3B3B3B, #17202A).
            for (_, rect) in cols.iter() {
                let x = rect.right() - 1;
                if x < content_right {
                    canvas.fill_rect(
                        x - 1,
                        vis_top,
                        1,
                        vis_bot - vis_top,
                        theme::SERVICES_BODY_DIVIDER_L,
                    );
                    canvas.fill_rect(
                        x,
                        vis_top,
                        1,
                        vis_bot - vis_top,
                        theme::SERVICES_BODY_DIVIDER_R,
                    );
                }
            }
        }

        if let Some(track) = self.layout.scrollbar_track(Page::Services, max_s)
            && let Some(geom) = scrollbar::compute_thumb(
                track,
                Orientation::Vertical,
                self.state.scroll_px,
                max_s,
                area.h,
                self.scrollbars.is_expanded(BarId::ListV),
            )
        {
            scrollbar::paint_scrollbar(
                canvas,
                &geom,
                self.scrollbars.hover_for(BarId::ListV),
                self.scrollbars.is_dragging_bar(BarId::ListV),
            );
        }
    }

    fn paint_settings_view(&self, canvas: &mut Canvas, hover: &HoverEngine<HoverTarget>) {
        let cards = &self.layout.settings_cards;
        let defs: [(&str, &str, &str, &str); 4] = [
            (
                "\u{E80F}",
                "Standardstartseite",
                "Legt die Seite fest, die beim Starten des Task-Managers ge\u{00F6}ffnet wird.",
                self.state.default_page.label(),
            ),
            (
                "\u{EC4A}",
                "Aktualisierungsgeschwindigkeit in Echtzeit",
                "Steuert, wie h\u{00E4}ufig Prozess- und Leistungsdaten aktualisiert werden.",
                self.state.refresh_speed.label_de(),
            ),
            (
                "\u{E718}",
                "Immer im Vordergrund",
                "Fensterverwaltung: H\u{00E4}lt den Task-Manager \u{00FC}ber anderen Fenstern.",
                if self.state.always_on_top {
                    "Ein"
                } else {
                    "Aus"
                },
            ),
            (
                "\u{E9D9}",
                "Leistungsdiagramm-Zeitraum",
                "W\u{00E4}hlt die Verlaufsl\u{00E4}nge der Leistungsdiagramme (4 Minuten oder 60 Sekunden).",
                self.state.perf_window.label_de(),
            ),
        ];

        for (i, (glyph, title, desc, value)) in defs.iter().enumerate() {
            let r = cards[i];
            let h_alpha = hover.alpha_for(HoverTarget::SettingsCard(i));
            let bg = if h_alpha > 0.0 {
                blend_rgb(theme::SETTINGS_CARD_BG, theme::BUTTON_HOVER_BG, h_alpha)
            } else {
                theme::SETTINGS_CARD_BG
            };
            hdraw::rounded_rect(canvas, r.to_dirty(), bg, theme::PANEL_BG);
            canvas.stroke_rect(r.x, r.y, r.w, r.h, theme::SETTINGS_CARD_BORDER);

            self.fonts.glyph_16.draw(
                canvas,
                (r.x + 18, r.y + 28),
                glyph,
                theme::TEXT_PRIMARY,
                255,
                opaque_surface(bg),
            );
            self.fonts
                .text_14
                .draw(canvas, r.x + 50, r.y + 16, title, theme::TEXT_PRIMARY);
            let desc_fit = self.fonts.text_12.fit(desc, (r.w - 260).max(80));
            self.fonts
                .text_12
                .draw(canvas, r.x + 50, r.y + 39, &desc_fit, theme::TEXT_MUTED);

            if i == 2 {
                // Win11 pill toggle switch for Immer im Vordergrund.
                let label_w = self.fonts.text_12.width(value);
                self.fonts.text_12.draw(
                    canvas,
                    r.right() - 72 - label_w,
                    r.y + 28,
                    value,
                    theme::TEXT_PRIMARY,
                );
                let sw = state::Rect::new(r.right() - 62, r.y + 26, 44, 20);
                let track = if self.state.always_on_top {
                    theme::ACCENT_BLUE
                } else {
                    theme::SETTINGS_TOGGLE_OFF
                };
                hdraw::rounded_rect(canvas, sw.to_dirty(), track, bg);
                let kx = if self.state.always_on_top {
                    sw.right() - 16
                } else {
                    sw.x + 4
                };
                hdraw::rounded_rect(
                    canvas,
                    (kx, sw.y + 4, kx + 12, sw.y + 16),
                    if self.state.always_on_top {
                        0x101010
                    } else {
                        theme::TEXT_PRIMARY
                    },
                    track,
                );
            } else {
                // Dropdown-style value pill on the right.
                let pill_w = 186;
                let pill = state::Rect::new(r.right() - pill_w - 18, r.y + 20, pill_w, 32);
                hdraw::rounded_rect(canvas, pill.to_dirty(), theme::SEARCH_BG, bg);
                canvas.stroke_rect(pill.x, pill.y, pill.w, pill.h, theme::SETTINGS_CARD_BORDER);
                let vfit = self.fonts.text_12.fit(value, pill.w - 34);
                self.fonts.text_12.draw(
                    canvas,
                    pill.x + 12,
                    pill.y + 8,
                    &vfit,
                    theme::TEXT_PRIMARY,
                );
                self.fonts.glyph_10.draw(
                    canvas,
                    (pill.right() - 18, pill.y + 11),
                    theme::GLYPH_CHEVRON_DOWN,
                    theme::TEXT_MUTED,
                    255,
                    opaque_surface(theme::SEARCH_BG),
                );
            }
        }

        let foot_y = cards[3].bottom() + 18;
        self.fonts.text_12.draw(
            canvas,
            cards[0].x,
            foot_y,
            self.state.page.placeholder_text(),
            theme::TEXT_MUTED,
        );
    }

    fn start_scroll_drag(&mut self, hwnd: HWND, x: i32, y: i32) {
        let area = self.layout.list_area(self.state.page);
        let max_s = self.state.max_scroll(area.h);
        let Some(track) = self.layout.scrollbar_track(self.state.page, max_s) else {
            return;
        };
        let Some(geom) = scrollbar::compute_thumb(
            track,
            Orientation::Vertical,
            self.state.scroll_px,
            max_s,
            area.h,
            true,
        ) else {
            return;
        };
        match scrollbar::hit_test(&geom, x, y) {
            scrollbar::HitPart::Thumb => {
                self.scrollbars.drag = Some(scrollbar::begin_drag(BarId::ListV, &geom, x, y));
                if !self.drag_timer_active {
                    // SAFETY: starts a short-lived timer solely while dragging the scrollbar thumb.
                    unsafe {
                        let _ = SetTimer(Some(hwnd), SCROLL_DRAG_TIMER, 16, None);
                    }
                    self.drag_timer_active = true;
                }
                app::invalidate(hwnd);
            }
            scrollbar::HitPart::TrackBefore => {
                self.state.scroll_px =
                    scrollbar::page_scroll(self.state.scroll_px, max_s, area.h, true);
                app::invalidate(hwnd);
            }
            scrollbar::HitPart::TrackAfter => {
                self.state.scroll_px =
                    scrollbar::page_scroll(self.state.scroll_px, max_s, area.h, false);
                app::invalidate(hwnd);
            }
            scrollbar::HitPart::None => {}
        }
    }
}

impl AppHandler for TaskMgrHandler {
    type HoverTarget = HoverTarget;

    fn on_create(&mut self, hwnd: HWND) {
        if self.state.always_on_top {
            apply_topmost(hwnd, true);
        }
        if self.start_sampler {
            let slot = Arc::clone(&self.pending_refresh);
            let snap = self.initial_snap.take();
            let cpu = self.initial_cpu.take();
            let cache = std::mem::take(&mut self.initial_cache);
            let ms = self.state.refresh_speed.interval_ms().unwrap_or(0);
            self.sampler = Some(BackgroundSampler::start(hwnd, slot, snap, cpu, cache, ms));
        }
    }

    fn on_resize(&mut self, _hwnd: HWND, width: i32, height: i32) {
        self.recompute_layout(width, height);
    }

    fn paint(&mut self, ctx: &mut PaintCtx<'_, HoverTarget>) {
        if ctx.width != self.layout.width || ctx.height != self.layout.height {
            self.recompute_layout(ctx.width, ctx.height);
        }
        let canvas = &mut *ctx.canvas;
        let hover = ctx.hover;
        self.paint_top_bar(canvas, ctx.width, ctx.maximized, ctx.hovered_caption);
        self.paint_nav_rail(canvas, hover);
        self.paint_panel_shell(canvas);
        self.paint_command_bar(canvas, hover);

        match self.state.page {
            Page::Processes => self.paint_processes_view(canvas, hover),
            Page::Details => self.paint_details_view(canvas, hover),
            Page::Performance => self.paint_performance_view(canvas, hover),
            Page::AppHistory => self.paint_app_history_view(canvas, hover),
            Page::Startup => self.paint_startup_view(canvas, hover),
            Page::Users => self.paint_users_view(canvas, hover),
            Page::Services => self.paint_services_view(canvas, hover),
            Page::Settings => self.paint_settings_view(canvas, hover),
        }
    }

    fn is_caption_drag(&self, x: i32, y: i32) -> bool {
        let on_search = !matches!(self.state.page, Page::Performance | Page::Settings)
            && self.layout.search_box.contains(x, y);
        (0..theme::TOP_BAR_H).contains(&y)
            && !on_search
            && app::caption_buttons_for(self.layout.width)
                .hit(x, y)
                .is_none()
    }

    fn hover_at(&self, x: i32, y: i32) -> Option<(HoverTarget, DirtyRect)> {
        match self.layout.hit_test(&self.state, x, y) {
            HitTarget::Hamburger => {
                Some((HoverTarget::Hamburger, self.layout.hamburger_btn.to_dirty()))
            }
            HitTarget::Nav(page) => {
                let rect = if page == Page::Settings {
                    self.layout.settings_item
                } else {
                    let i = Page::NAV_ITEMS.iter().position(|&p| p == page)?;
                    self.layout.nav_items[i]
                };
                Some((HoverTarget::Nav(page), rect.to_dirty()))
            }
            HitTarget::MoreMenu => Some((HoverTarget::MoreMenu, self.layout.more_btn.to_dirty())),
            HitTarget::RunTask => Some((
                HoverTarget::RunTask,
                self.layout.run_task_rect(self.state.page).to_dirty(),
            )),
            HitTarget::EndTask if self.state.selected_process_pid().is_some() => Some((
                HoverTarget::EndTask,
                self.layout.end_task_rect(self.state.page).to_dirty(),
            )),
            HitTarget::EfficiencyMode if self.state.selected_process_pid().is_some() => Some((
                HoverTarget::EfficiencyMode,
                self.layout.eff_mode_btn.to_dirty(),
            )),
            HitTarget::StartupEnable if self.state.can_enable_startup() => Some((
                HoverTarget::StartupEnable,
                self.layout.startup_enable_btn.to_dirty(),
            )),
            HitTarget::StartupDisable if self.state.can_disable_startup() => Some((
                HoverTarget::StartupDisable,
                self.layout.startup_disable_btn.to_dirty(),
            )),
            HitTarget::StartupProperties
                if self
                    .state
                    .selected_startup_entry()
                    .and_then(|e| extract_exe_path(&e.command))
                    .is_some() =>
            {
                Some((
                    HoverTarget::StartupProperties,
                    self.layout.startup_props_btn.to_dirty(),
                ))
            }
            HitTarget::UsersDisconnect if self.state.selected_user_session().is_some() => Some((
                HoverTarget::UsersDisconnect,
                self.layout.users_disconnect_btn.to_dirty(),
            )),
            HitTarget::UsersManage => Some((
                HoverTarget::UsersManage,
                self.layout.users_manage_btn.to_dirty(),
            )),
            HitTarget::ServiceStart if self.state.can_start_service() => Some((
                HoverTarget::ServiceStart,
                self.layout.svc_start_btn.to_dirty(),
            )),
            HitTarget::ServiceStop if self.state.can_stop_service() => Some((
                HoverTarget::ServiceStop,
                self.layout.svc_stop_btn.to_dirty(),
            )),
            HitTarget::ServiceRestart if self.state.can_restart_service() => Some((
                HoverTarget::ServiceRestart,
                self.layout.svc_restart_btn.to_dirty(),
            )),
            HitTarget::OpenServices => Some((
                HoverTarget::OpenServices,
                self.layout.open_services_btn.to_dirty(),
            )),
            HitTarget::AppHistoryReset => Some((
                HoverTarget::AppHistoryReset,
                self.layout.app_history_reset_link.to_dirty(),
            )),
            HitTarget::ColumnHeader(col) => {
                let cols = match self.state.page {
                    Page::Details => &self.layout.details_cols[..],
                    _ => &self.layout.proc_cols[..],
                };
                let (_, rect) = cols.iter().find(|(c, _)| *c == Some(col))?;
                Some((HoverTarget::ColHeader(col), rect.to_dirty()))
            }
            HitTarget::AppHistoryHeader(col) => {
                let (_, rect) = self
                    .layout
                    .app_history_cols
                    .iter()
                    .find(|(c, _)| *c == Some(col))?;
                Some((HoverTarget::AppHistoryHeader(col), rect.to_dirty()))
            }
            HitTarget::StartupHeader(col) => {
                let (_, rect) = self
                    .layout
                    .startup_cols
                    .iter()
                    .find(|(c, _)| *c == Some(col))?;
                Some((HoverTarget::StartupHeader(col), rect.to_dirty()))
            }
            HitTarget::ServiceHeader(col) => {
                let (_, rect) = self
                    .layout
                    .services_cols
                    .iter()
                    .find(|(c, _)| *c == Some(col))?;
                Some((HoverTarget::ServiceHeader(col), rect.to_dirty()))
            }
            HitTarget::Row(idx) | HitTarget::RowChevron(idx) => {
                let area = self.layout.list_area(self.state.page);
                let (y0, y1) = self.state.row_y_span(idx)?;
                let sy0 = (area.y + y0 - self.state.scroll_px).max(area.y);
                let sy1 = (area.y + y1 - self.state.scroll_px).min(area.bottom());
                if sy0 < sy1 {
                    Some((HoverTarget::Row(idx), (area.x, sy0, area.right(), sy1)))
                } else {
                    None
                }
            }
            HitTarget::PerfCard(kind) => {
                let r = self
                    .layout
                    .perf_card_rect(kind, self.state.disk_cards.len());
                Some((HoverTarget::PerfCard(kind), r.to_dirty()))
            }
            HitTarget::SettingsDefaultPage => Some((
                HoverTarget::SettingsCard(0),
                self.layout.settings_cards[0].to_dirty(),
            )),
            HitTarget::SettingsRefreshSpeed => Some((
                HoverTarget::SettingsCard(1),
                self.layout.settings_cards[1].to_dirty(),
            )),
            HitTarget::SettingsAlwaysOnTop => Some((
                HoverTarget::SettingsCard(2),
                self.layout.settings_cards[2].to_dirty(),
            )),
            HitTarget::SettingsPerfWindow => Some((
                HoverTarget::SettingsCard(3),
                self.layout.settings_cards[3].to_dirty(),
            )),
            _ => None,
        }
    }

    fn tooltip_at(&self, x: i32, y: i32) -> Option<(usize, Vec<String>, TooltipStyle)> {
        match self.layout.hit_test(&self.state, x, y) {
            HitTarget::Nav(page) if self.state.nav_collapsed => Some((
                100 + page as usize,
                vec![page.label().to_string()],
                TooltipStyle::Chrome,
            )),
            HitTarget::RunTask => Some((
                201,
                vec!["Neuen Task ausf\u{00FC}hren".to_string()],
                TooltipStyle::Chrome,
            )),
            HitTarget::EndTask => {
                Some((202, vec!["Task beenden".to_string()], TooltipStyle::Chrome))
            }
            HitTarget::OpenServices => Some((
                203,
                vec!["Dienste \u{00F6}ffnen".to_string()],
                TooltipStyle::Chrome,
            )),
            HitTarget::Row(idx) | HitTarget::RowChevron(idx) => {
                let text = match self.state.page {
                    Page::Processes => match self.state.display_rows.get(idx)? {
                        DisplayRow::SingleProcess(p) | DisplayRow::ChildProcess(p) => {
                            format!("{} (PID {})", p.display_name, p.pid)
                        }
                        DisplayRow::GroupHeader { name, count, .. } => {
                            format!("{name} ({count} Prozesse)")
                        }
                        DisplayRow::CategoryHeader { .. } => return None,
                    },
                    Page::Details => {
                        let p = self.state.details_rows.get(idx)?;
                        format!("{} (PID {})", p.name, p.pid)
                    }
                    Page::AppHistory => {
                        let r = self.state.app_history_rows.get(idx)?;
                        format!("{} (CPU {})", r.name, format_cpu_duration(r.cpu_time_secs))
                    }
                    Page::Startup => {
                        let s = self.state.startup_rows.get(idx)?;
                        format!("{} ({})", s.name, s.status.label_de())
                    }
                    Page::Users => match self.state.user_rows.get(idx)? {
                        UserDisplayRow::Session {
                            user_name,
                            process_count,
                            ..
                        } => format!("{user_name} ({process_count} Prozesse)"),
                        UserDisplayRow::Process(p) => format!("{} (PID {})", p.display_name, p.pid),
                    },
                    Page::Services => {
                        let s = self.state.service_rows.get(idx)?;
                        format!("{} ({})", s.name, s.status.label_de())
                    }
                    _ => return None,
                };
                Some((1000 + idx, vec![text], TooltipStyle::Chrome))
            }
            _ => None,
        }
    }

    fn on_click(&mut self, hwnd: HWND, x: i32, y: i32, double: bool) {
        if self.state.page == Page::Processes
            && !double
            && let Some(col_idx) = self.layout.proc_col_resize_hit(x, y)
        {
            let start_w = self.state.proc_col_widths[col_idx];
            self.resizing_col = Some((col_idx, x, start_w));
            // SAFETY: captures mouse input on our own window for the duration of the column drag.
            unsafe {
                let _ = SetCapture(hwnd);
            }
            return;
        }
        let hit = self.layout.hit_test(&self.state, x, y);
        self.state.search_focused = matches!(hit, HitTarget::Search);

        match hit {
            HitTarget::Search => {}
            HitTarget::Hamburger => {
                self.state.nav_collapsed = !self.state.nav_collapsed;
                self.recompute_layout(self.layout.width, self.layout.height);
                self.save_async(hwnd);
            }
            HitTarget::Nav(page) => {
                let vh = self.layout.list_area(page).h;
                self.state.set_page(page, vh);
                if page == Page::Startup
                    && self.state.startup_entries.is_empty()
                    && let Some(sampler) = &self.sampler
                {
                    sampler.request_startup_refresh();
                } else if page == Page::Services
                    && self.state.services.is_empty()
                    && let Some(sampler) = &self.sampler
                {
                    sampler.request_services_refresh();
                }
                sync_uia_mirror(&self.state, &self.layout);
                self.save_async(hwnd);
            }
            HitTarget::MoreMenu => {
                self.open_more_menu(hwnd);
                return;
            }
            HitTarget::RunTask => {
                self.run_new_task();
            }
            HitTarget::EndTask => {
                if let Some(pid) = self.state.selected_process_pid() {
                    self.end_task(hwnd, pid);
                }
            }
            HitTarget::EfficiencyMode => {
                if let Some(pid) = self.state.selected_process_pid() {
                    self.toggle_eco_qos(hwnd, pid);
                }
            }
            HitTarget::StartupEnable => {
                if self.state.can_enable_startup()
                    && let Some(entry) = self.state.selected_startup_entry().cloned()
                {
                    self.set_startup_state(hwnd, entry, true);
                    return;
                }
            }
            HitTarget::StartupDisable => {
                if self.state.can_disable_startup()
                    && let Some(entry) = self.state.selected_startup_entry().cloned()
                {
                    self.set_startup_state(hwnd, entry, false);
                    return;
                }
            }
            HitTarget::StartupProperties => {
                if let Some(path) = self
                    .state
                    .selected_startup_entry()
                    .and_then(|e| extract_exe_path(&e.command))
                    && let Err(e) = open_file_properties(&path)
                {
                    self.state.status_message = Some(format!("Eigenschaften fehlgeschlagen: {e}"));
                }
            }
            HitTarget::UsersDisconnect => {
                self.disconnect_selected_user(hwnd);
                return;
            }
            HitTarget::UsersManage => {
                self.open_user_accounts();
            }
            HitTarget::ServiceStart => {
                if self.state.can_start_service()
                    && let Some(svc) = self.state.selected_service()
                {
                    self.dispatch_service_action(svc.name.clone(), ServiceAction::Start);
                }
            }
            HitTarget::ServiceStop => {
                if self.state.can_stop_service()
                    && let Some(svc) = self.state.selected_service()
                {
                    self.dispatch_service_action(svc.name.clone(), ServiceAction::Stop);
                }
            }
            HitTarget::ServiceRestart => {
                if self.state.can_restart_service()
                    && let Some(svc) = self.state.selected_service()
                {
                    self.dispatch_service_action(svc.name.clone(), ServiceAction::Restart);
                }
            }
            HitTarget::OpenServices => {
                self.open_services_msc();
            }
            HitTarget::AppHistoryReset => {
                let vh = self.layout.list_area(Page::AppHistory).h;
                self.state.reset_app_history(vh);
                sync_uia_mirror(&self.state, &self.layout);
            }
            HitTarget::ColumnHeader(col) => {
                let vh = self.layout.list_area(self.state.page).h;
                self.state.toggle_sort(col, vh);
                sync_uia_mirror(&self.state, &self.layout);
                self.save_async(hwnd);
            }
            HitTarget::AppHistoryHeader(col) => {
                let vh = self.layout.list_area(Page::AppHistory).h;
                self.state.toggle_app_history_sort(col, vh);
                sync_uia_mirror(&self.state, &self.layout);
            }
            HitTarget::StartupHeader(col) => {
                let vh = self.layout.list_area(Page::Startup).h;
                self.state.toggle_startup_sort(col, vh);
                sync_uia_mirror(&self.state, &self.layout);
            }
            HitTarget::ServiceHeader(col) => {
                let vh = self.layout.list_area(Page::Services).h;
                self.state.toggle_service_sort(col, vh);
                sync_uia_mirror(&self.state, &self.layout);
            }
            HitTarget::RowChevron(idx) => {
                self.state.select_row(idx);
                let vh = self.layout.list_area(self.state.page).h;
                if let Some((key, _)) = self.state.selected_group_key() {
                    self.state.toggle_group(&key, vh);
                    sync_uia_mirror(&self.state, &self.layout);
                } else if let Some((sid, _)) = self.state.selected_user_session() {
                    self.state.toggle_user_session(sid, vh);
                    sync_uia_mirror(&self.state, &self.layout);
                }
            }
            HitTarget::Row(idx) => {
                self.state.select_row(idx);
                if double {
                    let vh = self.layout.list_area(self.state.page).h;
                    if let Some((key, _)) = self.state.selected_group_key() {
                        self.state.toggle_group(&key, vh);
                    } else if let Some((sid, _)) = self.state.selected_user_session() {
                        self.state.toggle_user_session(sid, vh);
                    }
                }
                sync_uia_mirror(&self.state, &self.layout);
            }
            HitTarget::PerfCard(kind) => {
                self.state.perf_kind = kind;
            }
            HitTarget::SettingsDefaultPage => {
                self.state.cycle_default_page();
                self.save_async(hwnd);
            }
            HitTarget::SettingsRefreshSpeed => {
                self.state.refresh_speed = self.state.refresh_speed.next();
                if let Some(sampler) = &self.sampler {
                    sampler.set_interval_ms(self.state.refresh_speed.interval_ms().unwrap_or(0));
                }
                self.save_async(hwnd);
            }
            HitTarget::SettingsAlwaysOnTop => {
                self.state.always_on_top = !self.state.always_on_top;
                apply_topmost(hwnd, self.state.always_on_top);
                self.save_async(hwnd);
            }
            HitTarget::SettingsPerfWindow => {
                self.state.perf_window = self.state.perf_window.toggle();
                self.save_async(hwnd);
            }
            HitTarget::Scrollbar => {
                self.start_scroll_drag(hwnd, x, y);
                return;
            }
            HitTarget::None => {}
        }
        app::invalidate(hwnd);
    }

    fn on_mouse_move(&mut self, hwnd: HWND, x: i32, y: i32) {
        if let Some((col_idx, start_x, start_w)) = self.resizing_col {
            // SAFETY: read-only button state check.
            let left_down = unsafe { (GetKeyState(i32::from(VK_LBUTTON.0)) as u16 & 0x8000) != 0 };
            if !left_down {
                self.resizing_col = None;
                // SAFETY: releases mouse capture taken during column resize.
                unsafe {
                    let _ = ReleaseCapture();
                }
                self.save_async(hwnd);
                return;
            }
            let next_w =
                (start_w + (x - start_x)).clamp(theme::PROC_COL_MIN_W, theme::PROC_COL_MAX_W);
            if self.state.proc_col_widths[col_idx] != next_w {
                self.state.proc_col_widths[col_idx] = next_w;
                self.recompute_layout(self.layout.width, self.layout.height);
                app::invalidate(hwnd);
            }
        } else if self.state.page == Page::Processes
            && self.layout.proc_col_resize_hit(x, y).is_some()
        {
            // SAFETY: loads the standard horizontal resize system cursor for our window.
            unsafe {
                if let Ok(cur) = LoadCursorW(None, IDC_SIZEWE) {
                    let _ = SetCursor(Some(cur));
                }
            }
        }
    }

    fn context_menu(&mut self, hwnd: HWND, screen_pt: POINT) -> Option<MenuSpec> {
        let client_pt = reforge_win::frame::client_point(hwnd, screen_pt);
        self.build_context_menu(client_pt)
    }

    fn on_menu_choice(&mut self, hwnd: HWND, id: usize) {
        let Some(ctx) = self.menu_context.take() else {
            return;
        };
        let vh = self.layout.list_area(self.state.page).h;
        match ctx {
            MenuContext::Process {
                pid,
                name,
                exe_path,
                group,
                affinity,
            } => match id {
                MENU_TOGGLE_GROUP => {
                    if let Some((key, _)) = group {
                        self.state.toggle_group(&key, vh);
                        sync_uia_mirror(&self.state, &self.layout);
                    }
                }
                MENU_END_TASK => {
                    self.end_task(hwnd, pid);
                }
                MENU_EFFICIENCY_MODE => {
                    self.toggle_eco_qos(hwnd, pid);
                }
                MENU_OPEN_LOCATION => {
                    if let Some(path) = exe_path
                        && let Err(e) = open_file_location(&path)
                    {
                        self.state.status_message =
                            Some(format!("Pfad nicht ge\u{00F6}ffnet: {e}"));
                    }
                }
                MENU_DETAILS_PROPERTIES => {
                    if let Some(path) = exe_path
                        && let Err(e) = open_file_properties(&path)
                    {
                        self.state.status_message =
                            Some(format!("Eigenschaften fehlgeschlagen: {e}"));
                    }
                }
                MENU_DETAILS_SEARCH_ONLINE => {
                    if let Err(e) = sys_ext::open_online_search(&name) {
                        self.state.status_message = Some(e);
                    }
                }
                MENU_GO_TO_DETAILS => {
                    self.state
                        .jump_to_details(pid, self.layout.details_list_area.h);
                    sync_uia_mirror(&self.state, &self.layout);
                    self.save_async(hwnd);
                }
                MENU_AFFINITY_ALL => {
                    if let Some((_, sys_mask)) = affinity
                        && let Err(e) = sys_ext::set_process_affinity_mask(pid, sys_mask)
                    {
                        self.state.status_message = Some(e);
                    }
                }
                x if (MENU_AFFINITY_BASE..MENU_AFFINITY_BASE + 32).contains(&x) => {
                    if let Some((proc_mask, sys_mask)) = affinity {
                        let cpu_idx = x - MENU_AFFINITY_BASE;
                        if let Some(next_mask) =
                            state::toggle_affinity_bit(proc_mask, cpu_idx, sys_mask)
                        {
                            if let Err(e) = sys_ext::set_process_affinity_mask(pid, next_mask) {
                                self.state.status_message = Some(e);
                            }
                        } else {
                            self.state.status_message =
                                Some("Mindestens ein Prozessor muss aktiv sein".to_string());
                        }
                    }
                }
                x if (MENU_PRIORITY_BASE..MENU_PRIORITY_BASE + ProcessPriority::ALL.len())
                    .contains(&x) =>
                {
                    let prio = ProcessPriority::ALL[x - MENU_PRIORITY_BASE];
                    self.set_priority(hwnd, pid, prio);
                }
                _ => {}
            },
            MenuContext::ProcessHeader => match id {
                MENU_HDR_MEM_VAL => {
                    self.state.mem_as_percent = false;
                    self.save_async(hwnd);
                }
                MENU_HDR_MEM_PCT => {
                    self.state.mem_as_percent = true;
                    self.save_async(hwnd);
                }
                MENU_HDR_DISK_VAL => {
                    self.state.disk_as_percent = false;
                    self.save_async(hwnd);
                }
                MENU_HDR_DISK_PCT => {
                    self.state.disk_as_percent = true;
                    self.save_async(hwnd);
                }
                MENU_HDR_NET_VAL => {
                    self.state.net_as_percent = false;
                    self.save_async(hwnd);
                }
                MENU_HDR_NET_PCT => {
                    self.state.net_as_percent = true;
                    self.save_async(hwnd);
                }
                _ => {}
            },
            MenuContext::Startup { entry, exe_path } => match id {
                MENU_STARTUP_ENABLE => {
                    self.set_startup_state(hwnd, entry, true);
                    return;
                }
                MENU_STARTUP_DISABLE => {
                    self.set_startup_state(hwnd, entry, false);
                    return;
                }
                MENU_STARTUP_OPEN_LOCATION => {
                    if let Some(path) = exe_path
                        && let Err(e) = open_file_location(&path)
                    {
                        self.state.status_message =
                            Some(format!("Pfad nicht ge\u{00F6}ffnet: {e}"));
                    }
                }
                MENU_STARTUP_PROPERTIES => {
                    if let Some(path) = exe_path
                        && let Err(e) = open_file_properties(&path)
                    {
                        self.state.status_message =
                            Some(format!("Eigenschaften fehlgeschlagen: {e}"));
                    }
                }
                _ => {}
            },
            MenuContext::Service { name, pid } => match id {
                MENU_SVC_START => {
                    self.dispatch_service_action(name, ServiceAction::Start);
                }
                MENU_SVC_STOP => {
                    self.dispatch_service_action(name, ServiceAction::Stop);
                }
                MENU_SVC_RESTART => {
                    self.dispatch_service_action(name, ServiceAction::Restart);
                }
                MENU_SVC_GO_TO_DETAILS => {
                    if let Some(p) = pid {
                        self.state
                            .jump_to_details(p, self.layout.details_list_area.h);
                        sync_uia_mirror(&self.state, &self.layout);
                        self.save_async(hwnd);
                    }
                }
                MENU_SVC_SEARCH_ONLINE => {
                    let q = format!("{name} windows service");
                    if let Err(e) = sys_ext::open_online_search(&q) {
                        self.state.status_message = Some(e);
                    }
                }
                _ => {}
            },
            MenuContext::PerfChart => match id {
                MENU_MORE_PERF_4MIN => {
                    self.state.perf_window = PerfGraphWindow::Minutes4;
                    self.save_async(hwnd);
                }
                MENU_MORE_PERF_60S => {
                    self.state.perf_window = PerfGraphWindow::Seconds60;
                    self.save_async(hwnd);
                }
                MENU_MORE_RESMON => {
                    self.open_resource_monitor();
                }
                _ => {}
            },
            MenuContext::More => match id {
                MENU_MORE_REFRESH => {
                    if let Some(sampler) = &self.sampler {
                        sampler.request_refresh_all();
                    }
                }
                MENU_MORE_RESMON => {
                    self.open_resource_monitor();
                }
                MENU_MORE_PERF_4MIN => {
                    self.state.perf_window = PerfGraphWindow::Minutes4;
                    self.save_async(hwnd);
                }
                MENU_MORE_PERF_60S => {
                    self.state.perf_window = PerfGraphWindow::Seconds60;
                    self.save_async(hwnd);
                }
                MENU_MORE_AH_PACKAGED => {
                    self.state
                        .set_app_history_only_packaged(true, self.layout.app_history_list_area.h);
                    sync_uia_mirror(&self.state, &self.layout);
                    self.save_async(hwnd);
                }
                MENU_MORE_AH_ALL => {
                    self.state
                        .set_app_history_only_packaged(false, self.layout.app_history_list_area.h);
                    sync_uia_mirror(&self.state, &self.layout);
                    self.save_async(hwnd);
                }
                MENU_MORE_TOPMOST => {
                    self.state.always_on_top = !self.state.always_on_top;
                    apply_topmost(hwnd, self.state.always_on_top);
                    self.save_async(hwnd);
                }
                MENU_MORE_SETTINGS => {
                    self.state
                        .set_page(Page::Settings, self.layout.list_area(Page::Settings).h);
                    sync_uia_mirror(&self.state, &self.layout);
                    self.save_async(hwnd);
                }
                _ => {}
            },
        }
        app::invalidate(hwnd);
    }

    fn on_key(&mut self, hwnd: HWND, vk: u16, ctrl: bool, shift: bool, alt: bool) -> bool {
        const VK_F5: u16 = 0x74;
        if vk == VK_F5 && !alt {
            if let Some(sampler) = &self.sampler {
                sampler.request_refresh_all();
            }
            return true;
        }
        let vh = self.layout.list_area(self.state.page).h;
        match self.state.handle_key(vk, ctrl, shift, alt, vh) {
            KeyAction::None => false,
            KeyAction::Repaint => {
                sync_uia_mirror(&self.state, &self.layout);
                app::invalidate(hwnd);
                true
            }
            KeyAction::EndSelectedTask => {
                if let Some(pid) = self.state.selected_process_pid() {
                    self.end_task(hwnd, pid);
                }
                true
            }
        }
    }

    fn on_wheel(&mut self, hwnd: HWND, delta: i32, _ctrl: bool, _shift: bool) {
        if !matches!(
            self.state.page,
            Page::Processes
                | Page::Details
                | Page::AppHistory
                | Page::Startup
                | Page::Users
                | Page::Services
        ) {
            return;
        }
        let step = self.state.row_height() * 3;
        let notches = (delta as f32 / 120.0).round() as i32;
        let scroll_delta = -notches.signum() * step * notches.abs().max(1);
        let vh = self.layout.list_area(self.state.page).h;
        self.state.scroll_by(scroll_delta, vh);
        sync_uia_mirror(&self.state, &self.layout);
        app::invalidate(hwnd);
    }

    fn on_copy_data(&mut self, hwnd: HWND, payload: &str) -> bool {
        self.last_payload = payload.to_string();
        if let Some(tab) = payload.strip_prefix("page:")
            && let Some(page) = Page::from_cli(tab)
        {
            self.state.set_page(page, self.layout.list_area(page).h);
            sync_uia_mirror(&self.state, &self.layout);
        }
        app::invalidate(hwnd);
        true
    }

    fn on_close(&mut self, hwnd: HWND, placement: Option<WindowRect>) {
        self.stop_drag_timer(hwnd);
        if let Some(sampler) = &self.sampler {
            sampler.signal_stop();
        }
        if let Some(saver) = &self.saver {
            saver.flush_save(self.state.to_settings(placement));
        }
    }

    fn on_user_message(
        &mut self,
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        _lp: LPARAM,
    ) -> Option<LRESULT> {
        match msg {
            WM_REFRESH => {
                let pending = self
                    .pending_refresh
                    .lock()
                    .ok()
                    .map(|mut g| std::mem::take(&mut *g));
                if let Some(pending) = pending {
                    let mut changed = false;
                    let vh = self.layout.list_area(self.state.page).h;
                    if let Some(p) = pending.snapshot {
                        let now = Instant::now();
                        let dt = now
                            .saturating_duration_since(self.last_history_tick)
                            .as_secs_f64();
                        self.last_history_tick = now;
                        if let Some(det) = p.mem_details {
                            self.state.mem_details = det;
                        }
                        if let Some(gm) = p.gpu_mem {
                            self.state.gpu_mem = Some(gm);
                        }
                        if let Some(perf) = p.perf {
                            self.state.apply_perf(perf);
                        }
                        if let Some(pkgs) = p.packaged_exes {
                            self.state.set_packaged_exes(pkgs);
                        }
                        self.state.apply_snapshot(p.summary, p.rows, vh);
                        self.state.record_app_history(
                            &self.state.rows.clone(),
                            self.state.summary.logical_cores,
                            dt,
                        );
                        if let Some(sessions) = p.user_sessions {
                            self.state.set_user_sessions(sessions, vh);
                        }
                        self.icons.warm_from_rows(&self.state.rows);
                        changed = true;
                    }
                    if let Some(bios_ms) = pending.bios_time_ms {
                        self.state.bios_time_ms = bios_ms;
                        changed = true;
                    }
                    if let Some(entries) = pending.startup_entries {
                        self.icons.warm_from_startup(&entries);
                        self.state
                            .set_startup_entries(entries, self.layout.list_area(self.state.page).h);
                        changed = true;
                    }
                    if let Some(services) = pending.services {
                        self.state
                            .set_services(services, self.layout.list_area(self.state.page).h);
                        changed = true;
                    }
                    if changed {
                        sync_uia_mirror(&self.state, &self.layout);
                        app::invalidate(hwnd);
                    }
                }
                Some(LRESULT(0))
            }
            WM_CHAR if self.state.search_focused => {
                if let Some(ch) = char::from_u32(wp.0 as u32)
                    && state::is_printable_filter_char(ch)
                {
                    let vh = self.layout.list_area(self.state.page).h;
                    self.state.push_filter_char(ch, vh);
                    sync_uia_mirror(&self.state, &self.layout);
                    app::invalidate(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP if self.resizing_col.is_some() => {
                self.resizing_col = None;
                // SAFETY: releases mouse capture taken during column resize drag.
                unsafe {
                    let _ = ReleaseCapture();
                }
                self.save_async(hwnd);
                app::invalidate(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP if self.scrollbars.drag.is_some() => {
                self.stop_drag_timer(hwnd);
                app::invalidate(hwnd);
                Some(LRESULT(0))
            }
            WM_TIMER if wp.0 == SCROLL_DRAG_TIMER => {
                // SAFETY: read-only button state check.
                let left_down =
                    unsafe { (GetKeyState(i32::from(VK_LBUTTON.0)) as u16 & 0x8000) != 0 };
                if !left_down {
                    self.stop_drag_timer(hwnd);
                    app::invalidate(hwnd);
                    return Some(LRESULT(0));
                }
                if let Some(drag) = self.scrollbars.drag {
                    let mut pt = POINT::default();
                    // SAFETY: queries current cursor screen position into initialized stack `POINT`.
                    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                        let c = reforge_win::frame::client_point(hwnd, pt);
                        let new_scroll = scrollbar::scroll_for_drag(drag, c.x, c.y);
                        if new_scroll != self.state.scroll_px {
                            self.state.scroll_px = new_scroll;
                            sync_uia_mirror(&self.state, &self.layout);
                            app::invalidate(hwnd);
                        }
                    }
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

fn build_config(placement: Option<WindowRect>, visible: bool) -> WindowConfig {
    let mut cfg = WindowConfig::new(CLASS_NAME, "Task-Manager", DEFAULT_WIDTH, DEFAULT_HEIGHT);
    cfg.placement = placement;
    cfg.visible = visible;
    cfg.single_instance_magic = Some(SINGLE_MAGIC);
    cfg.uia_provider = Some(&UIA_PROVIDER);
    cfg.custom_titlebar_h = Some(theme::TOP_BAR_H);
    cfg
}

fn require(cond: bool, what: &str) -> R<()> {
    if cond { Ok(()) } else { Err(what.into()) }
}

fn pack_pt(x: i32, y: i32) -> LPARAM {
    LPARAM((((y as u16) as isize) << 16) | ((x as u16) as isize))
}

fn save_png(canvas: &Canvas, path: &str) -> R<()> {
    let mut rgb = Vec::with_capacity(canvas.pixels().len() * 3);
    for p in canvas.pixels() {
        rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, canvas.width as u32, canvas.height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&rgb)?;
    Ok(())
}

fn send_via_child(payload: &str) -> R<(Option<i32>, Duration)> {
    let exe = std::env::current_exe()?;
    let mut child = Command::new(exe)
        .args(["--send", payload])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    loop {
        app::pump_messages();
        if let Some(status) = child.try_wait()? {
            return Ok((status.code(), start.elapsed()));
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            return Err("single-instance child did not exit within 10 s".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// Diagnostic overrides for `--render`: client size, Performance card and search text.
#[derive(Default)]
struct RenderOptions {
    size: Option<(i32, i32)>,
    card: Option<state::PerfKind>,
    filter: Option<String>,
}

impl RenderOptions {
    fn parse(args: &[String]) -> R<Self> {
        let value = |flag: &str| -> Option<&str> {
            let i = args.iter().position(|a| a == flag)?;
            args.get(i + 1).map(String::as_str)
        };
        let size = match value("--size") {
            Some(v) => Some(
                v.split_once('x')
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                    .ok_or("--size needs WIDTHxHEIGHT")?,
            ),
            None => None,
        };
        let card = match value("--card") {
            Some("cpu") => Some(state::PerfKind::Cpu),
            Some("memory") => Some(state::PerfKind::Memory),
            Some("disk") => Some(state::PerfKind::Disk(0)),
            Some("network") => Some(state::PerfKind::Network),
            Some("gpu") => Some(state::PerfKind::Gpu),
            Some(other) => return Err(format!("unknown --card {other}").into()),
            None => None,
        };
        Ok(Self {
            size,
            card,
            filter: value("--filter").map(str::to_string),
        })
    }
}

fn render(path: &str, tab: Page, options: &RenderOptions) -> R<()> {
    let samples = capture_render_snapshots(500);
    let startup_entries = if tab == Page::Startup {
        Some(list_startup_apps())
    } else {
        None
    };
    let bios_time_ms = if tab == Page::Startup {
        Some(last_bios_time_ms())
    } else {
        None
    };
    let services = if tab == Page::Services {
        Some(list_services().unwrap_or_default())
    } else {
        None
    };
    let first = RefreshPayload {
        summary: samples[0].summary,
        mem_details: samples[0].mem_details.clone(),
        rows: samples[0].rows.clone(),
        perf: samples[0].perf.clone(),
        gpu_mem: samples[0].gpu_mem,
        user_sessions: samples[0].user_sessions.clone(),
        packaged_exes: samples[0].packaged_exes.clone(),
    };
    let settings = TaskMgrSettings {
        page: tab,
        ..Default::default()
    };
    let handler = TaskMgrHandler::new(&settings, first, None, None, HashMap::new(), None, false);
    let mut config = build_config(None, false);
    if let Some((w, h)) = options.size {
        config.width = w;
        config.height = h;
    }
    let win = AppWindow::create(config, handler)?;

    // Feed all captured samples so Performance graph and live headers show real readings.
    win.with_handler(|h| {
        let vh = h.layout.list_area(h.state.page).h;
        for sample in samples {
            if let Some(det) = sample.mem_details {
                h.state.mem_details = det;
            }
            if let Some(gm) = sample.gpu_mem {
                h.state.gpu_mem = Some(gm);
            }
            if let Some(perf) = sample.perf {
                h.state.apply_perf(perf);
            }
            if let Some(pkgs) = sample.packaged_exes {
                h.state.set_packaged_exes(pkgs);
            }
            let cores = sample.summary.logical_cores;
            h.state.apply_snapshot(sample.summary, sample.rows, vh);
            if tab == Page::AppHistory {
                h.state
                    .record_app_history(&h.state.rows.clone(), cores, 0.3);
            }
            if let Some(sessions) = sample.user_sessions {
                h.state.set_user_sessions(sessions, vh);
            }
        }
        if let Some(bt) = bios_time_ms {
            h.state.bios_time_ms = bt;
        }
        if let Some(entries) = startup_entries {
            h.icons.warm_from_startup(&entries);
            h.state.set_startup_entries(entries, vh);
        }
        if let Some(svcs) = services {
            h.state.set_services(svcs, vh);
        }
        h.icons.warm_from_rows(&h.state.rows);
        if let Some(card) = options.card {
            h.state.perf_kind = card;
        }
        if let Some(filter) = &options.filter {
            h.state.set_filter(filter.clone(), vh);
        }
        sync_uia_mirror(&h.state, &h.layout);
    });

    let (w, h, pixels) = win.paint_and_snapshot();
    win.destroy();
    let mut canvas = Canvas::new(w, h)?;
    canvas.pixels_mut().copy_from_slice(&pixels);
    save_png(&canvas, path)?;
    println!("wrote {path} ({w}x{h}, tab={})", tab.label());
    Ok(())
}

fn selftest() -> R<()> {
    let temp_dir = std::env::temp_dir().join(format!("reforge-taskmgr-{}", std::process::id()));
    let settings_path = temp_dir.join("taskmgr.json");

    let (initial, snap, cpu, cache) = capture_initial_snapshot();
    let proc_count = initial.rows.len();
    require(
        proc_count > 30,
        &format!("expected > 30 live processes, got {proc_count}"),
    )?;

    let saver = AsyncSaver::<TaskMgrSettings>::start_json("tm-save", settings_path.clone());
    let win = AppWindow::create(
        build_config(None, false),
        TaskMgrHandler::new(
            &TaskMgrSettings::default(),
            initial,
            snap,
            cpu,
            cache,
            Some(saver),
            false,
        ),
    )?;
    let hwnd = win.hwnd();

    // 1. Live Processes paint + measured colors.
    let (w, h, pixels) = win.paint_and_snapshot();
    let px = |buf: &[u32], x: i32, y: i32| buf[(y * w + x) as usize] & 0x00FF_FFFF;
    let has_color = |buf: &[u32], rgb: u32| buf.iter().any(|p| (*p & 0x00FF_FFFF) == rgb);
    require(
        px(&pixels, 4, 4) == theme::CHROME_BG,
        "top bar background should be #202020",
    )?;
    require(
        has_color(&pixels, theme::PANEL_BG),
        "main panel should contain #191919",
    )?;
    require(
        has_color(&pixels, theme::SEARCH_BG),
        "search box should contain #2D2D2D",
    )?;
    require(
        has_color(&pixels, theme::ACCENT_BLUE),
        "active nav item should show #4CC2FF accent bar",
    )?;
    require(
        has_color(&pixels, theme::HEATMAP_LEVEL_0) || has_color(&pixels, theme::HEATMAP_LEVEL_1),
        "Processes heatmap should contain #11243E or #08336E",
    )?;
    println!(
        "PASS Processes paint ({w}x{h}): {proc_count} live processes, measured colors verified"
    );

    // 2. Details paint + real system icon list + name sort order.
    let icons_ok = win.with_handler(|hd| {
        hd.state
            .set_page(Page::Details, hd.layout.details_list_area.h);
        sync_uia_mirror(&hd.state, &hd.layout);
        // Verify case-insensitive Windows-like image-name sorting (ignoring `_` / `-`).
        let norm = |s: &str| {
            s.chars()
                .filter(|c| !matches!(c, '_' | '-'))
                .flat_map(char::to_lowercase)
                .collect::<String>()
        };
        let ordered = hd
            .state
            .details_rows
            .windows(2)
            .all(|w| norm(&w[0].name) <= norm(&w[1].name));
        assert!(ordered, "Details rows should be sorted by image name");
        hd.icons.image_list.is_some() && hd.icons.default_exe_index.is_some()
    });
    require(icons_ok, "ProcessIcons should load system small image list")?;
    let (_, _, det_pixels) = win.paint_and_snapshot();
    require(
        has_color(&det_pixels, theme::DETAILS_HEADER_DIVIDER),
        "Details header should draw #636363 column dividers",
    )?;
    println!(
        "PASS Details paint: real system icons, image-name sort and #636363 dividers verified"
    );

    // 3. Performance paint + hidden title-bar search box check.
    let sb = win.with_handler(|hd| {
        let vh = hd.layout.list_area(Page::Performance).h;
        hd.state.set_page(Page::Performance, vh);
        hd.state.cpu_history.push(18.0);
        hd.state.cpu_history.push(24.0);
        hd.state.mem_history.push(42.0);
        hd.state.mem_history.push(45.0);
        hd.layout.search_box
    });
    let (_, _, perf_pixels) = win.paint_and_snapshot();
    require(
        px(&perf_pixels, sb.x + 20, sb.y + sb.h / 2) == theme::CHROME_BG,
        "Performance view must hide the title-bar search box",
    )?;
    require(
        has_color(&perf_pixels, theme::PERF_CARD_ACTIVE),
        "Performance view should draw #272727 active card",
    )?;
    require(
        has_color(&perf_pixels, theme::PERF_GRID),
        "Performance view should draw #2C2C2C grid",
    )?;
    require(
        has_color(&perf_pixels, theme::PERF_STROKE),
        "Performance view should draw #5C9EFA stroke",
    )?;
    require(
        has_color(&perf_pixels, theme::PERF_BORDER),
        "Performance view should draw #757575 muted chart border",
    )?;
    require(
        has_color(&perf_pixels, theme::PERF_FILL),
        "Performance view should draw #0F1D34 area fill",
    )?;
    println!(
        "PASS Performance paint: hidden search box, card, grid, muted border, stroke and fill verified"
    );

    // 3b. Real Settings page paint (replaces placeholder view).
    win.with_handler(|hd| {
        hd.state
            .set_page(Page::Settings, hd.layout.list_area(Page::Settings).h);
    });
    let (_, _, set_pixels) = win.paint_and_snapshot();
    require(
        px(&set_pixels, sb.x + 20, sb.y + sb.h / 2) == theme::CHROME_BG,
        "Settings view must hide the title-bar search box",
    )?;
    require(
        has_color(&set_pixels, theme::SETTINGS_CARD_BG)
            && has_color(&set_pixels, theme::SETTINGS_CARD_BORDER),
        "Settings view should draw real dark Settings cards",
    )?;
    println!("PASS Settings paint: hidden search box and Win11 Settings cards verified");

    // 4. Sort toggle, filter typing, group expand/collapse.
    win.with_handler(|hd| {
        let vh = hd.layout.list_area(Page::Processes).h;
        hd.state.set_page(Page::Processes, vh);
        hd.state.toggle_sort(SortColumn::Cpu, vh);
        let after_sort = hd.state.sort_processes;
        assert_eq!(after_sort.column, SortColumn::Cpu);
        assert!(!after_sort.ascending);

        let full_count = hd.state.display_rows.len();
        hd.state.set_filter("svchost".to_string(), vh);
        let filtered_count = hd.state.display_rows.len();
        assert!(filtered_count <= full_count);
        hd.state.set_filter(String::new(), vh);
        assert_eq!(hd.state.display_rows.len(), full_count);

        if let Some(group_key) = hd.state.display_rows.iter().find_map(|r| match r {
            DisplayRow::GroupHeader { group_key, .. } => Some(group_key.clone()),
            _ => None,
        }) {
            let before = hd.state.display_rows.len();
            hd.state.toggle_group(&group_key, vh);
            assert!(hd.state.display_rows.len() > before);
            hd.state.toggle_group(&group_key, vh);
            assert_eq!(hd.state.display_rows.len(), before);
        }
        hd.state.toggle_sort(SortColumn::Name, vh);
        sync_uia_mirror(&hd.state, &hd.layout);
    });
    println!("PASS interactive state: sort toggle, filter, group expand/collapse");

    // 5. Hover fade + idle timer stop.
    let (hx, hy) = win.with_handler(|hd| {
        let r = hd.layout.nav_items[1];
        (r.x + 80, r.y + r.h / 2)
    });
    // SAFETY: sends mouse-move and hover timer messages only to our own hidden window.
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(pack_pt(hx, hy)));
    }
    require(win.hover_timer_active(), "hover timer should start on move")?;
    for _ in 0..8 {
        thread::sleep(Duration::from_millis(16));
        // SAFETY: advances our own hover timer.
        unsafe {
            SendMessageW(hwnd, WM_TIMER, Some(WPARAM(HOVER_TIMER)), Some(LPARAM(0)));
        }
    }
    let alpha = win.hover_alpha(HoverTarget::Nav(Page::Performance));
    require(alpha > 0.9, &format!("hover alpha too low: {alpha}"))?;
    // SAFETY: sends mouse-leave and timer ticks only to our own hidden window.
    unsafe {
        SendMessageW(hwnd, WM_MOUSELEAVE, Some(WPARAM(0)), Some(LPARAM(0)));
    }
    for _ in 0..14 {
        thread::sleep(Duration::from_millis(16));
        // SAFETY: advances hover fade-out timer.
        unsafe {
            SendMessageW(hwnd, WM_TIMER, Some(WPARAM(HOVER_TIMER)), Some(LPARAM(0)));
        }
    }
    require(!win.hover_timer_active(), "hover timer must stop when idle")?;
    println!("PASS hover engine: alpha={alpha:.2}, timer stopped cleanly at idle");

    // 6. Dark Fluent context menu offscreen render.
    let menu = MenuSpec::new(vec![
        MenuEntry::item(MENU_END_TASK, "Task beenden").icon('\u{E711}'),
        MenuEntry::item(MENU_OPEN_LOCATION, "Dateipfad \u{00F6}ffnen").icon('\u{E838}'),
        MenuEntry::Separator,
        MenuEntry::item(MENU_GO_TO_DETAILS, "Zu Details wechseln").icon('\u{E8FD}'),
    ]);
    let menu_canvas =
        flyout_menu::render_offscreen(&menu, None).ok_or("context menu failed to render")?;
    let mbg = menu_canvas.pixels()[(2 * menu_canvas.width + 2) as usize] & 0x00FF_FFFF;
    require(
        mbg == flyout_menu::BG && menu_canvas.width >= 160 && menu_canvas.height > 70,
        &format!(
            "unexpected menu: {}x{} bg #{mbg:06x}",
            menu_canvas.width, menu_canvas.height
        ),
    )?;
    println!(
        "PASS dark Fluent context menu: {}x{}, bg #{mbg:06x}",
        menu_canvas.width, menu_canvas.height
    );

    // 7. UI Automation WM_GETOBJECT.
    // SAFETY: queries UIA root provider on our own hidden window.
    let uia_res = unsafe {
        SendMessageW(
            hwnd,
            WM_GETOBJECT,
            Some(WPARAM(0)),
            Some(LPARAM(uia::UIA_ROOT_OBJECT_ID as isize)),
        )
    };
    let kids = UIA_PROVIDER.children(hwnd, uia::ROOT_ID);
    require(
        uia_res.0 != 0 && kids.len() > 10,
        &format!(
            "unexpected UIA response: res={}, kids={}",
            uia_res.0,
            kids.len()
        ),
    )?;
    println!(
        "PASS UI Automation: WM_GETOBJECT non-zero, {} children",
        kids.len()
    );

    // 8. Cross-process single-instance handoff.
    let payload = "page:details";
    let (code, took) = send_via_child(payload)?;
    let (received, active_page) = win.with_handler(|hd| (hd.last_payload.clone(), hd.state.page));
    require(
        code == Some(0) && received == payload && active_page == Page::Details,
        &format!(
            "single-instance failed: code={code:?} received={received:?} page={active_page:?}"
        ),
    )?;
    println!("PASS single-instance handoff: child exited 0 in {took:?}, switched to Details");

    // 9. Atomic settings persistence round-trip.
    win.with_handler(|hd| {
        hd.state.nav_collapsed = true;
        if let Some(saver) = &hd.saver {
            saver.flush_save(hd.state.to_settings(app::window_placement(hwnd)));
        }
    });
    let reloaded: TaskMgrSettings = settings::load_json_or_default(&settings_path);
    require(
        reloaded.nav_collapsed && reloaded.page == Page::Details && reloaded.window.is_some(),
        &format!("reloaded settings mismatch: {reloaded:?}"),
    )?;
    println!(
        "PASS atomic settings round-trip: page={:?}, nav_collapsed=true",
        reloaded.page
    );

    // 10. Real terminate_process check on a self-spawned dummy ping.exe child.
    let mut dummy = Command::new("ping.exe")
        .args(["-n", "30", "127.0.0.1"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let dummy_pid = dummy.id();
    thread::sleep(Duration::from_millis(120));
    terminate_process(dummy_pid)?;
    let wait_start = Instant::now();
    let exited = loop {
        if let Some(status) = dummy.try_wait()? {
            break Some(status);
        }
        if wait_start.elapsed() > Duration::from_secs(5) {
            let _ = dummy.kill();
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };
    require(
        exited.is_some(),
        &format!("dummy ping.exe (PID {dummy_pid}) did not terminate"),
    )?;
    println!("PASS terminate_process: terminated dummy ping.exe (PID {dummy_pid}) cleanly");

    // The sampler reads every window's title on its own thread. For this process that must not
    // wait for the window's thread: Task Manager froze when closed during a refresh. The test
    // window has to be visible to be read at all.
    // SAFETY: shows our own live test window without activating it.
    let _ = unsafe {
        windows::Win32::UI::WindowsAndMessaging::ShowWindow(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE,
        )
    };
    app::pump_messages();
    let (send, receive) = mpsc::channel();
    let reader = thread::spawn(move || {
        let _ = send.send(windowed_pids().contains(&std::process::id()));
    });
    // No message is handled while waiting here, as during a close.
    let found = receive.recv_timeout(Duration::from_secs(5));
    if found.is_err() {
        app::pump_messages();
    }
    let _ = reader.join();
    require(
        found == Ok(true),
        &format!("reading the window list: {found:?} (a timeout means it waited for this thread)"),
    )?;
    println!("PASS window list is read without waiting for this window's thread");

    // 11. PerfCollector real GPU adapter name + per-process TCP collector sanity check.
    let mut perf_collector = PerfCollector::new();
    let mut net_procs_collector = PerProcNetCollector::new();
    thread::sleep(Duration::from_millis(250));
    let sample = perf_collector.sample();
    let mem_det = memory_details(&memory_status().unwrap_or_default());
    let tcp_pids = net_procs_collector.sample(Instant::now());
    let tcp_denied = net_procs_collector.is_denied();
    require(
        !sample.gpu.adapter_name.is_empty(),
        "PerfCollector should report a non-empty GPU adapter name",
    )?;
    println!(
        "PASS PerfCollector: gpu='{}' ({:.1}%, temp={:?}C), cpu_ghz={:?}, disks={} ({:?}), disk={:.1}% ({:.1} MB/s), net='{}' ({:.1} MBit/s), mem_smbios={:?}/{:?}MT/s/{:?}/{:?}of{:?}/hwres={}MB, tcp_pids={} (sample={}, denied={tcp_denied})",
        sample.gpu.adapter_name,
        sample.gpu.total_percent,
        sample.gpu.temperature_c,
        sample.cpu_ghz,
        sample.disks.len(),
        sample
            .disks
            .iter()
            .map(|d| format!("{} [{}]", d.label, d.kind))
            .collect::<Vec<_>>(),
        sample.disk.busy_percent,
        sample.disk.bytes_per_sec / (1024.0 * 1024.0),
        sample.net.adapter_name,
        sample.net.bytes_per_sec * 8.0 / 1_000_000.0,
        mem_det.mem_type,
        mem_det.speed_mt_s,
        mem_det.form_factor,
        mem_det.slots_used,
        mem_det.slots_total,
        mem_det.hardware_reserved_bytes / (1024 * 1024),
        tcp_pids.len(),
        sample.net.per_pid.len(),
    );

    // 12. Real process_user_name + process_arch resolved on live processes.
    let my_pid = std::process::id();
    let my_user = process_user_name(my_pid);
    let my_arch = process_arch(my_pid);
    let sys_user = process_user_name(0);
    require(
        my_user.as_deref().is_some_and(|u| !u.is_empty())
            && my_arch.is_some()
            && sys_user.as_deref() == Some("SYSTEM"),
        &format!("unexpected user/arch: user={my_user:?} arch={my_arch:?} sys={sys_user:?}"),
    )?;
    println!(
        "PASS process metadata: self pid={my_pid} user={my_user:?} arch={my_arch:?} sys={sys_user:?}"
    );

    // 13. Startup (with BIOS time), Users, Services (with groups), and App-Verlauf tabs.
    let bios_ms = last_bios_time_ms();
    require(
        bios_ms.is_some_and(|ms| ms > 0),
        &format!("expected last_bios_time_ms() == Some(>0), got {bios_ms:?}"),
    )?;
    let startup = list_startup_apps();
    let startup_count = startup.len();
    require(
        startup_count > 0,
        &format!("expected > 0 startup entries, got {startup_count}"),
    )?;
    let services = list_services()?;
    let service_count = services.len();
    let grouped_services = services.iter().filter(|s| !s.group.is_empty()).count();
    require(
        service_count > 50 && grouped_services > 10,
        &format!(
            "expected > 50 services and > 10 with non-empty group, got {service_count} / {grouped_services}"
        ),
    )?;
    let wts = list_wts_sessions();
    let users_count = win.with_handler(|hd| {
        let vh = hd.layout.list_area(Page::Startup).h;
        hd.state.bios_time_ms = bios_ms;
        hd.icons.warm_from_startup(&startup);
        hd.state.set_startup_entries(startup, vh);
        hd.state.set_page(Page::Startup, vh);
        sync_uia_mirror(&hd.state, &hd.layout);
        hd.state
            .set_services(services, hd.layout.list_area(Page::Services).h);
        let sess = aggregate_user_sessions(&wts, &hd.state.rows);
        let n = sess.len();
        hd.state
            .set_user_sessions(sess, hd.layout.list_area(Page::Users).h);
        n
    });
    let (_, _, st_px) = win.paint_and_snapshot();
    require(
        has_color(&st_px, theme::PANEL_BG) && has_color(&st_px, theme::TABLE_DIVIDER),
        "Startup tab failed to paint panel/dividers",
    )?;
    win.with_handler(|hd| {
        hd.state
            .set_page(Page::Users, hd.layout.list_area(Page::Users).h);
        sync_uia_mirror(&hd.state, &hd.layout);
    });
    require(
        users_count >= 1,
        &format!("expected >= 1 WTS user session, got {users_count}"),
    )?;
    let (_, _, usr_px) = win.paint_and_snapshot();
    require(
        has_color(&usr_px, theme::HEATMAP_LEVEL_0) || has_color(&usr_px, theme::HEATMAP_LEVEL_1),
        "Users tab failed to paint heatmap cells",
    )?;
    win.with_handler(|hd| {
        hd.state
            .set_page(Page::Services, hd.layout.list_area(Page::Services).h);
        sync_uia_mirror(&hd.state, &hd.layout);
    });
    let (_, _, svc_px) = win.paint_and_snapshot();
    require(
        has_color(&svc_px, theme::DETAILS_HEADER_DIVIDER)
            && has_color(&svc_px, theme::SERVICES_BODY_DIVIDER_L),
        "Services tab failed to paint classic ListView dividers",
    )?;

    // 14. App-Verlauf tab paints cleanly and resets rows to 0.
    let ah_before = win.with_handler(|hd| {
        let vh = hd.layout.list_area(Page::AppHistory).h;
        hd.state.set_page(Page::AppHistory, vh);
        hd.state
            .record_app_history(&hd.state.rows.clone(), hd.state.summary.logical_cores, 1.0);
        sync_uia_mirror(&hd.state, &hd.layout);
        hd.state.app_history_rows.len()
    });
    require(
        ah_before > 0,
        &format!("expected > 0 App-Verlauf rows after tick, got {ah_before}"),
    )?;
    let (_, _, ah_px) = win.paint_and_snapshot();
    require(
        has_color(&ah_px, theme::HYPERLINK_BLUE)
            && has_color(&ah_px, theme::HEATMAP_LEVEL_0)
            && has_color(&ah_px, theme::HEATMAP_DIVIDER),
        "App-Verlauf tab failed to paint #99EBFF link, #11243E heatmap, or #29323F dividers",
    )?;
    let ah_after = win.with_handler(|hd| {
        let vh = hd.layout.list_area(Page::AppHistory).h;
        hd.state.reset_app_history(vh);
        hd.state.app_history_rows.len()
    });
    require(
        ah_after == 0,
        &format!("expected 0 App-Verlauf rows after reset, got {ah_after}"),
    )?;
    println!(
        "PASS remaining tabs: bios={} startup={startup_count}, users={users_count}, services={service_count} (grouped={grouped_services}), apphistory={ah_before}->0 painted cleanly",
        format_bios_time_de(bios_ms.unwrap_or(0)),
    );

    // 15. Custom title bar WM_NCHITTEST checks.
    let (sb_cx, sb_cy) = win.with_handler(|hd| {
        (
            hd.layout.search_box.x + 20,
            hd.layout.search_box.y + hd.layout.search_box.h / 2,
        )
    });
    let hit_caption = reforge_win::frame::test_hit(hwnd, 260, 20).0 as u32;
    let hit_search = reforge_win::frame::test_hit(hwnd, sb_cx, sb_cy).0 as u32;
    let hit_min = reforge_win::frame::test_hit(hwnd, w - 115, 16).0 as u32;
    let hit_max = reforge_win::frame::test_hit(hwnd, w - 69, 16).0 as u32;
    let hit_close = reforge_win::frame::test_hit(hwnd, w - 23, 16).0 as u32;
    require(
        hit_caption == HTCAPTION
            && hit_search == HTCLIENT
            && hit_min == HTMINBUTTON
            && hit_max == HTMAXBUTTON
            && hit_close == HTCLOSE,
        &format!(
            "unexpected WM_NCHITTEST hits: caption={hit_caption} (want {HTCAPTION}), search={hit_search} (want {HTCLIENT}), min={hit_min} (want {HTMINBUTTON}), max={hit_max} (want {HTMAXBUTTON}), close={hit_close} (want {HTCLOSE})"
        ),
    )?;
    println!(
        "PASS custom title bar hit-test: caption=HTCAPTION, search=HTCLIENT, min/max/close verified ({w}x{h})"
    );

    // 16. Performance 4 Minuten default window (240 samples) + toggle to 60 Sekunden.
    let (default_win, toggled_win) = win.with_handler(|hd| {
        let d = hd.state.perf_window;
        hd.state.perf_window = d.toggle();
        let t = hd.state.perf_window;
        hd.state.perf_window = PerfGraphWindow::Minutes4;
        (d, t)
    });
    require(
        default_win == PerfGraphWindow::Minutes4
            && default_win.samples() == 240
            && toggled_win == PerfGraphWindow::Seconds60
            && toggled_win.samples() == 60,
        &format!("unexpected perf windows: default={default_win:?} toggled={toggled_win:?}"),
    )?;
    println!("PASS Performance window: default=4 Minuten (240), toggle=60 Sekunden (60)");

    // 17. Processes column resize + clamping + persistence.
    let (resize_hit, clamped_w) = win.with_handler(|hd| {
        hd.state
            .set_page(Page::Processes, hd.layout.proc_list_area.h);
        let hit = hd.layout.proc_col_resize_hit(
            hd.layout.proc_cols[0].1.right(),
            hd.layout.proc_header_bar.y + 8,
        );
        hd.state.proc_col_widths[0] = 280;
        hd.recompute_layout(hd.layout.width, hd.layout.height);
        let w0 = hd.layout.proc_cols[0].1.w;
        if let Some(saver) = &hd.saver {
            saver.flush_save(hd.state.to_settings(app::window_placement(hwnd)));
        }
        (hit, w0)
    });
    let re2: TaskMgrSettings = settings::load_json_or_default(&settings_path);
    require(
        resize_hit == Some(0)
            && clamped_w == 280
            && re2.proc_col_widths.is_some_and(|c| c[0] == 280),
        &format!(
            "column resize failed: hit={resize_hit:?} w={clamped_w} saved={:?}",
            re2.proc_col_widths
        ),
    )?;
    println!("PASS Processes column resize: border hit=Some(0), width=280 persisted");

    // 18. Processes resource value % vs value toggles.
    let (mem_pct, disk_pct, net_pct) = win.with_handler(|hd| {
        hd.state.mem_as_percent = true;
        hd.state.disk_as_percent = true;
        hd.state.net_as_percent = true;
        if let Some(saver) = &hd.saver {
            saver.flush_save(hd.state.to_settings(app::window_placement(hwnd)));
        }
        (
            state::format_proc_mem(1024 * 1024 * 1024, 4 * 1024 * 1024 * 1024, true),
            state::format_proc_disk(5_000_000.0, 10_000_000.0, 40.0, true),
            state::format_proc_net(12_500_000.0, true),
        )
    });
    let re3: TaskMgrSettings = settings::load_json_or_default(&settings_path);
    require(
        mem_pct == "25,0%"
            && disk_pct == "20,0%"
            && net_pct == "10,0%"
            && re3.mem_as_percent
            && re3.disk_as_percent
            && re3.net_as_percent,
        &format!("resource % toggle failed: mem={mem_pct} disk={disk_pct} net={net_pct}"),
    )?;
    println!(
        "PASS Processes Ressourcenwerte toggles: mem={mem_pct}, disk={disk_pct}, net={net_pct}"
    );

    // 19. App-Verlauf packaged UWP/MSIX filter (`GetPackageFullName`).
    let (pkg_check_self, ah_all_n, ah_pkg_n) = win.with_handler(|hd| {
        let self_pkg = sys_ext::is_packaged_app(std::process::id());
        let vh = hd.layout.app_history_list_area.h;
        hd.state.set_page(Page::AppHistory, vh);
        hd.state.reset_app_history(vh);
        let sample_rows = hd.state.rows.clone();
        hd.state
            .record_app_history(&sample_rows, hd.state.summary.logical_cores, 1.0);
        hd.state.set_app_history_only_packaged(false, vh);
        let all_n = hd.state.app_history_rows.len();
        let mut fake_pkg = HashSet::new();
        if let Some(first) = hd.state.app_history_rows.first() {
            fake_pkg.insert(first.exe_name.to_lowercase());
        }
        hd.state.set_packaged_exes(fake_pkg);
        hd.state.set_app_history_only_packaged(true, vh);
        let pkg_n = hd.state.app_history_rows.len();
        hd.state.set_app_history_only_packaged(false, vh);
        (self_pkg, all_n, pkg_n)
    });
    require(
        !pkg_check_self && ah_all_n > 0 && ah_pkg_n == 1,
        &format!(
            "App-Verlauf filter failed: self_pkg={pkg_check_self} all={ah_all_n} pkg={ah_pkg_n}"
        ),
    )?;
    println!(
        "PASS App-Verlauf packaged filter: self_packaged={pkg_check_self}, all={ah_all_n}, filtered={ah_pkg_n}"
    );

    // 20. Services -> Details jump selects PID AND scrolls row into view.
    let (svc_pid, det_sel_pid, det_scroll_ok) = win.with_handler(|hd| {
        hd.state
            .set_page(Page::Services, hd.layout.services_list_area.h);
        let target_pid = hd
            .state
            .service_rows
            .iter()
            .rev()
            .find_map(|s| s.pid)
            .unwrap_or(0);
        let det_vh = hd.layout.details_list_area.h;
        hd.state.jump_to_details(target_pid, det_vh);
        let sel_pid = hd.state.selected_process_pid();
        let visible = hd.state.selected_row.and_then(|idx| {
            hd.state
                .row_y_span(idx)
                .map(|(y0, y1)| y0 >= hd.state.scroll_px && y1 <= hd.state.scroll_px + det_vh)
        });
        (target_pid, sel_pid, visible == Some(true))
    });
    require(
        svc_pid > 0 && det_sel_pid == Some(svc_pid) && det_scroll_ok,
        &format!(
            "Services->Details jump failed: svc_pid={svc_pid} sel={det_sel_pid:?} vis={det_scroll_ok}"
        ),
    )?;
    println!("PASS Services -> Details jump: PID {svc_pid} selected and scrolled into view");

    // 21. Details CPU Affinity round-trip on spawned dummy ping.exe + online search URL.
    let mut aff_child = Command::new("ping.exe")
        .args(["-n", "30", "127.0.0.1"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let aff_pid = aff_child.id();
    thread::sleep(Duration::from_millis(80));
    let (orig_mask, sys_mask) = sys_ext::get_process_affinity_mask(aff_pid)?;
    let toggled_ok = if sys_mask.count_ones() >= 2 {
        let single_cpu = 1usize << sys_mask.trailing_zeros();
        sys_ext::set_process_affinity_mask(aff_pid, single_cpu)?;
        let (after_mask, _) = sys_ext::get_process_affinity_mask(aff_pid)?;
        sys_ext::set_process_affinity_mask(aff_pid, orig_mask)?;
        after_mask == single_cpu
    } else {
        true
    };
    let _ = terminate_process(aff_pid);
    let _ = aff_child.wait();
    let search_url = state::online_search_url("svchost.exe");
    require(
        toggled_ok && sys_mask > 0 && search_url.contains("svchost.exe"),
        &format!(
            "Affinity/Search check failed: ok={toggled_ok} sys={sys_mask:#x} url={search_url}"
        ),
    )?;
    println!(
        "PASS Details Affinity & Search: dummy PID {aff_pid} mask={orig_mask:#x}/{sys_mask:#x}, url ok"
    );

    // 22. CPU hardware info, User display name query, and GPU mem probe (non-fatal).
    let cpu_hw = sys_ext::query_cpu_hw_info(logical_cores());
    let disp_user = sys_ext::current_user_display_name();
    let gmc = sys_ext::GpuMemCollector::new();
    let gmem = gmc.sample();
    require(
        cpu_hw.physical_cores >= 1 && cpu_hw.logical_cores >= cpu_hw.physical_cores,
        &format!("unexpected cpu_hw: {cpu_hw:?}"),
    )?;
    println!(
        "PASS hardware/user probes: cores={} physical / {} logical, virt={}, user_display={disp_user:?}, gpu_mem={gmem:?}",
        cpu_hw.physical_cores, cpu_hw.logical_cores, cpu_hw.virtualization
    );

    // 23. Typed search with no result, Esc clear, Umlaut input and rapid page switching.
    let full_count = win.with_handler(|hd| {
        let vh = hd.layout.list_area(Page::Processes).h;
        hd.state.set_page(Page::Processes, vh);
        hd.state.set_filter(String::new(), vh);
        hd.state.search_focused = true;
        hd.state.display_rows.len()
    });
    let send = |msg: u32, value: usize| {
        // SAFETY: sends keyboard messages only to our own hidden window.
        unsafe {
            SendMessageW(hwnd, msg, Some(WPARAM(value)), Some(LPARAM(0)));
        }
    };
    for unit in "zz\u{00FC}\u{00DF}qq".encode_utf16() {
        send(WM_CHAR, unit as usize);
    }
    let (typed, empty_rows) =
        win.with_handler(|hd| (hd.state.filter.clone(), hd.state.row_count()));
    require(
        typed == "zz\u{00FC}\u{00DF}qq" && empty_rows == 0,
        &format!("typed search: filter {typed:?}, rows {empty_rows}"),
    )?;
    win.paint_and_snapshot();
    send(WM_KEYDOWN, 0x1B);
    let (cleared, restored) =
        win.with_handler(|hd| (hd.state.filter.is_empty(), hd.state.display_rows.len()));
    require(
        cleared && restored == full_count,
        &format!("Esc should clear the search: {restored} of {full_count} rows"),
    )?;
    println!("PASS typed search: no-result view paints, Esc restores {restored} rows");

    let pages = [
        Page::Processes,
        Page::Performance,
        Page::AppHistory,
        Page::Startup,
        Page::Users,
        Page::Details,
        Page::Services,
        Page::Settings,
    ];
    let mut slowest = Duration::ZERO;
    for i in 0..80 {
        let page = pages[(i * 3 + 1) % pages.len()];
        win.with_handler(|hd| {
            let vh = hd.layout.list_area(page).h;
            hd.state.set_page(page, vh);
        });
        let started = std::time::Instant::now();
        win.paint_and_snapshot();
        slowest = slowest.max(started.elapsed());
    }
    println!(
        "PASS rapid page switching: 80 switches painted, slowest paint and copy {:.1} ms",
        slowest.as_secs_f64() * 1000.0
    );

    win.destroy();
    let _ = std::fs::remove_dir_all(&temp_dir);
    Ok(())
}

fn run_window(settings_override: Option<&Path>) -> R<()> {
    let path = settings::resolve_path(
        settings_override,
        "REFORGE_TASKMGR_SETTINGS",
        "taskmgr.json",
    );
    let mut loaded: TaskMgrSettings = path
        .as_deref()
        .map(settings::load_json_or_default)
        .unwrap_or_default();
    if matches!(loaded.default_page, Page::Settings) {
        loaded.default_page = Page::Processes;
    }
    loaded.page = loaded.default_page;
    let saver = path.map(|p| AsyncSaver::start_json("tm-save", p));
    let (initial, snap, cpu, cache) = capture_initial_snapshot();
    let win = AppWindow::create(
        build_config(loaded.window, true),
        TaskMgrHandler::new(&loaded, initial, snap, cpu, cache, saver, true),
    )?;
    win.run();
    Ok(())
}

pub fn run(args: &[String]) -> R<()> {
    app::init_com();
    reforge_kit::uitext::warm_up();

    if let Some(i) = args.iter().position(|a| a == "--send") {
        let payload = args.get(i + 1).map(String::as_str).unwrap_or("");
        return if single::forward(CLASS_NAME, SINGLE_MAGIC, payload) {
            Ok(())
        } else {
            Err("no running ReforgeTaskManager window accepted the handoff".into())
        };
    }

    if let Some(i) = args.iter().position(|a| a == "--render") {
        reforge_kit::diagnostic::diagnostic_mode();
        let out = args.get(i + 1).ok_or("--render needs a file name")?;
        let tab = args
            .iter()
            .position(|a| a == "--tab")
            .and_then(|t| args.get(t + 1))
            .and_then(|s| Page::from_cli(s))
            .unwrap_or(Page::Processes);
        render(out, tab, &RenderOptions::parse(args)?)
    } else if args.iter().any(|a| a == "--selftest") {
        reforge_kit::diagnostic::diagnostic_mode();
        selftest()
    } else {
        if single::forward(CLASS_NAME, SINGLE_MAGIC, "") {
            return Ok(());
        }
        let settings_override = args
            .iter()
            .position(|a| a == "--settings")
            .and_then(|i| args.get(i + 1))
            .map(PathBuf::from);
        run_window(settings_override.as_deref())
    }
}
