//! Background namespace navigation. Included as window::places to share the window's helpers.

use super::*;
use reforge_win::namespace::{NamespaceListing, Target};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

#[path = "shell_test.rs"]
mod shell_test;
pub(crate) use shell_test::{extended_selftest, probe, selftest, zip as test_zip};

pub(crate) struct Pending {
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Result<NamespaceListing, i32>>,
    /// The folder's view as Windows opens it (None when it is not asked for).
    view_rx: Option<mpsc::Receiver<Option<reforge_win::folder_view::FolderViewInfo>>>,
    /// The result, once it arrived and while the view is still being read.
    held: Option<Result<NamespaceListing, i32>>,
    history: History,
    select: Option<String>,
    explicit: bool,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

pub(crate) struct NamespaceView {
    pub data: NamespaceListing,
    /// Listing sort permutation. PIDLs and metadata remain stable in data.items.
    pub tags: Vec<u32>,
}

impl NamespaceView {
    pub fn new(data: NamespaceListing) -> Self {
        Self {
            tags: (0..data.items.len() as u32).collect(),
            data,
        }
    }
    pub fn row(&self, i: usize) -> &reforge_win::namespace::NamespaceItem {
        &self.data.items[self.tags[i] as usize]
    }
}

/// Locations whose view Windows decides. Not the places with a view of their own here: the
/// Desktop, Start, Gallery and the Recycle Bin.
fn wants_view(parsing: &str) -> bool {
    let lower = parsing.to_ascii_lowercase();
    !(nav::is_desktop_root(parsing)
        || lower.contains("e88865ea-0e1c-4e20-9aa6-edcd0212c87c")
        || lower == "shell:gallery"
        || lower.contains("f874310e-b6b7-47dc-bc84-b9e6b38f5903")
        || lower == "shell:home"
        || reforge_win::namespace::is_recycle_bin_id(parsing))
}

fn location(target: &Target) -> Location {
    // The Desktop namespace root reports the user's Desktop folder as its path, but stock goes to
    // the root itself, which also lists Start, This PC, the Recycle Bin and so on.
    if nav::is_desktop_root(&target.id) {
        return Location::Shell(target.id.clone());
    }
    target
        .filesystem
        .as_ref()
        .and_then(|p| nav::parse_typed(p, &str::to_string))
        .unwrap_or_else(|| Location::Shell(target.id.clone()))
}

pub(super) fn navigate(hwnd: HWND, loc: Location, select: Option<String>, push: bool) -> bool {
    let Some(mut history) = with_app(|app| app.tabs[app.active].history.clone()) else {
        return false;
    };
    if push {
        history.go(loc.clone());
    }
    show(hwnd, loc, select, history, true)
}

/// Show `loc` as the first location of a window: the history starts there, so Back stays disabled
/// like in stock when it is opened directly on a ZIP, This PC or Start.
pub(super) fn start_at(hwnd: HWND, loc: Location, select: Option<String>) -> bool {
    let history = History::new(loc.clone());
    show(hwnd, loc, select, history, true)
}

fn show(
    hwnd: HWND,
    loc: Location,
    select: Option<String>,
    history: History,
    explicit: bool,
) -> bool {
    show_with_fallback(hwnd, loc, select, history, explicit, None)
}

fn show_with_fallback(
    hwnd: HWND,
    loc: Location,
    select: Option<String>,
    history: History,
    explicit: bool,
    fallback: Option<String>,
) -> bool {
    close_edit(hwnd);
    search::close_edit(hwnd);
    // Drop the previous request first. Its late result has no receiver and cannot change the view.
    with_app(|app| {
        app.type_ahead.reset();
        app.view_mut().shell_pending = None;
    });
    // The Fonts folder is a file system path, but a shell folder with a view of its own.
    let shell_target = fallback.as_ref().or(match &loc {
        Location::Shell(parsing) => Some(parsing),
        Location::Folder(path) if reforge_win::namespace::is_fonts_path(path) => Some(path),
        _ => None,
    });
    if let Some(parsing) = shell_target {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (tx, rx) = mpsc::channel();
        let parsing = parsing.clone();
        let notify = icon_notifier();
        // Windows decides the view (Tiles, columns) in parallel with the listing; both are applied
        // together so the list never shows in the wrong view first.
        let read_view = fallback.is_none()
            && reforge_win::namespace::hosted_kind(&parsing).is_none()
            && wants_view(&parsing);
        let view_rx = read_view.then(|| {
            let (vtx, vrx) = mpsc::channel();
            let (name, flag, notify) = (parsing.clone(), cancel.clone(), icon_notifier());
            let _ = std::thread::Builder::new()
                .name("reforge-shell-view".into())
                .spawn(move || {
                    let info = reforge_win::folder_view::read_cached(&name).ok();
                    if !flag.load(Ordering::Acquire) {
                        let _ = vtx.send(info);
                        notify();
                    }
                });
            vrx
        });
        let spawned = std::thread::Builder::new()
            .name("reforge-shell-folder".into())
            .spawn(move || {
                let result = if fallback.is_some() {
                    reforge_win::namespace::enumerate_hosted_fallback(&parsing, &flag)
                } else {
                    reforge_win::namespace::enumerate(&parsing, &flag)
                }
                .map_err(|e| e.code().0);
                if !flag.load(Ordering::Acquire) {
                    let _ = tx.send(result);
                    notify();
                }
            });
        if spawned.is_err() {
            return false;
        }
        with_app(|app| {
            app.view_mut().shell_pending = Some(Pending {
                cancel,
                rx,
                view_rx,
                held: None,
                history,
                select,
                explicit,
            });
        });
        invalidate(hwnd);
        return true;
    }
    let mut error = None;
    let title = with_app(|app| {
        match &loc {
            Location::ThisPc => {
                app.tabs[app.active].search = None;
                app.view_mut().show_this_pc();
            }
            Location::Folder(path) => {
                if let Err(e) = app.view_mut().navigate(path) {
                    error = Some(e.raw_os_error().unwrap_or(1));
                    return None;
                }
                app.tabs[app.active].search = None;
            }
            Location::Search { root, query } => search::start_tab_search(hwnd, app, root, query),
            Location::Shell(_) => unreachable!(),
        }
        app.tabs[app.active].history = history;
        let layout = app.layout;
        if let Some(name) = select {
            app.view_mut().select_by_name(&name, layout);
        }
        let title = app.frame.tab_title(&loc);
        app.tabs[app.active].title = title.clone();
        app.tabs[app.active].icon = None;
        Some(title)
    })
    .flatten();
    if let Some(name) = title {
        set_title(hwnd, &name);
        invalidate(hwnd);
        true
    } else {
        if explicit && let Some(code) = error {
            if let Location::Folder(path) = &loc
                && let Some((title, message)) = nav::address_not_found_dialog(path, code as u32)
            {
                reforge_win::namespace::show_error_dialog(hwnd, title, &message);
            } else {
                reforge_win::namespace::show_error(hwnd, (0x80070000u32 | code as u32) as i32);
            }
        }
        false
    }
}

/// If the browser fails, use the regular namespace listing at the same history entry.
pub(super) fn fallback_hosted(hwnd: HWND, target: &str) {
    let history = with_app(|app| {
        let tab = &mut app.tabs[app.active];
        let data = &mut tab.view.namespace.as_mut()?.data;
        if data.target.id != target {
            return None;
        }
        data.hosted = None;
        // A newer location already owns this tab. Let it finish without retrying the failed view.
        tab.view
            .shell_pending
            .is_none()
            .then(|| tab.history.clone())
    })
    .flatten();
    if let Some(history) = history {
        let location = history.current().clone();
        show_with_fallback(hwnd, location, None, history, false, Some(target.into()));
    }
    invalidate(hwnd);
}

/// Called for posted worker notifications. No blocking receive or shell query on this thread.
pub(super) fn poll(hwnd: HWND) {
    let mut errors = Vec::new();
    let mut new_title = None;
    let changed = with_app(|app| {
        let mut changed = false;
        for i in 0..app.tabs.len() {
            let Some(waiting) = app.tabs[i].view.shell_pending.as_mut() else {
                continue;
            };
            if waiting.held.is_none() {
                match waiting.rx.try_recv() {
                    Ok(result) => waiting.held = Some(result),
                    Err(_) => continue,
                }
            }
            // A listing waits for the view Windows opens the folder in; an error does not.
            let mut view = None;
            if matches!(&waiting.held, Some(Ok(data)) if data.hosted.is_none())
                && let Some(view_rx) = &waiting.view_rx
            {
                match view_rx.try_recv() {
                    Ok(info) => view = info,
                    Err(mpsc::TryRecvError::Empty) => continue,
                    Err(mpsc::TryRecvError::Disconnected) => {}
                }
            }
            let Some(result) = waiting.held.take() else {
                continue;
            };
            let pending = app.tabs[i].view.shell_pending.take().unwrap();
            match result {
                Ok(data) => {
                    app.tabs[i].search = None;
                    let loc = pending.history.current().clone();
                    let name = data.target.name.clone();
                    app.frame.cache_shell(&loc, &data);
                    app.tabs[i].view.apply_namespace(data, view.as_ref());
                    app.tabs[i].history = pending.history.clone();
                    // Stock scrolls the pane to the marked place when a location is opened.
                    app.tabs[i].nav_reveal = true;
                    app.tabs[i].title = name.clone();
                    app.tabs[i].icon = None;
                    if let Some(select) = &pending.select {
                        app.tabs[i].view.select_by_name(select, app.layout);
                    }
                    if i == app.active {
                        app.watch = None;
                        new_title = Some(name);
                        if app.hosted_kind().is_some() {
                            hosted_view::note_navigated();
                        }
                    }
                }
                Err(code) => {
                    eprintln!("shell navigation failed: HRESULT 0x{:08x}", code as u32);
                    if pending.explicit && i == app.active {
                        errors.push(code);
                    }
                }
            }
            changed = true;
        }
        changed
    })
    .unwrap_or(false);
    if let Some(title) = new_title {
        set_title(hwnd, &title);
    }
    if changed {
        invalidate(hwnd);
    }
    for code in errors {
        reforge_win::namespace::show_error(hwnd, code);
    }
}

pub(super) fn back(hwnd: HWND, forward: bool) {
    let step = with_app(|app| {
        let mut h = app.tabs[app.active].history.clone();
        let loc = if forward { h.forward() } else { h.back() }?.clone();
        Some((loc, h))
    })
    .flatten();
    if let Some((loc, history)) = step {
        show(hwnd, loc, None, history, true);
    }
}

pub(super) fn parent_location(app: &App) -> Option<Location> {
    if let Some(shell) = &app.view().namespace {
        return shell.data.parent.as_ref().map(location);
    }
    app.tabs[app.active].history.current().parent()
}

pub(super) fn up(hwnd: HWND) {
    let step = with_app(|app| {
        let parent = parent_location(app)?;
        let name = app.tabs[app.active].title.clone();
        Some((parent, name))
    })
    .flatten();
    if let Some((loc, name)) = step {
        navigate(hwnd, loc, Some(name), true);
    }
}

/// Show the current tab's own location (used by a freshly added tab).
pub(super) fn show_current(hwnd: HWND) {
    let step = with_app(|app| {
        (
            app.tabs[app.active].history.current().clone(),
            app.tabs[app.active].history.clone(),
        )
    });
    if let Some((loc, history)) = step {
        show(hwnd, loc, None, history, true);
    }
}

pub(crate) fn refresh(hwnd: HWND, explicit: bool) -> bool {
    let step = with_app(|app| {
        app.view().namespace.as_ref()?;
        Some((
            app.tabs[app.active].history.current().clone(),
            app.tabs[app.active].history.clone(),
        ))
    })
    .flatten();
    if let Some((loc, history)) = step {
        show(hwnd, loc, None, history, explicit);
        true
    } else {
        false
    }
}

/// "Alle Elemente wiederherstellen", or the selected items when something is selected. All of
/// them at once asks first: it puts files back all over the disk.
pub(crate) fn restore_from_bin(hwnd: HWND) {
    let Some((folder, ids, all)) = with_app(|app| {
        let view = app.view();
        let shell = view.namespace.as_ref()?;
        if !reforge_win::namespace::is_recycle_bin_id(&shell.data.target.id) {
            return None;
        }
        let all = view.selection.rows.is_empty();
        let ids: Vec<String> = if all {
            (0..view.listing.len())
                .map(|i| shell.row(i).id.clone())
                .collect()
        } else {
            view.selection
                .rows
                .iter()
                .map(|&i| shell.row(i).id.clone())
                .collect()
        };
        Some((shell.data.target.id.clone(), ids, all))
    })
    .flatten() else {
        return;
    };
    if ids.is_empty() || crate::filework::is_diagnostic() {
        return;
    }
    if all
        && !reforge_win::namespace::confirm(
            hwnd,
            &format!(
                "Möchten Sie alle {} Elemente aus dem Papierkorb wiederherstellen?",
                ids.len()
            ),
            "Papierkorb",
        )
    {
        return;
    }
    if let Err(e) = reforge_win::namespace::invoke_verb(hwnd, &folder, &ids, "undelete") {
        reforge_win::namespace::show_error(hwnd, e.code().0);
    }
    super::refresh_after(hwnd, &[]);
}

/// The ID of the focused row when the view is the Recycle Bin, where "open" means properties.
fn recycled_item(app: &App) -> Option<String> {
    let view = app.view();
    let shell = view.namespace.as_ref()?;
    if !reforge_win::namespace::is_recycle_bin_id(&shell.data.target.id) {
        return None;
    }
    let i = view.selection.focus?;
    view.selection
        .rows
        .contains(&i)
        .then(|| shell.row(i).id.clone())
}

pub(crate) fn open(hwnd: HWND) {
    if let Some(id) = with_app(|app| recycled_item(app)).flatten() {
        if let Err(e) = reforge_win::explorer_prefs::shell_item_properties(hwnd, &id) {
            reforge_win::namespace::show_error(hwnd, e.code().0);
        }
        return;
    }
    let selected = with_app(|app| app.view().open_selected()).flatten();
    match selected {
        Some(Open::Folder(path)) => {
            let loc =
                nav::parse_typed(&path, &expand_env).unwrap_or_else(|| Location::folder(&path));
            navigate(hwnd, loc, None, true);
        }
        Some(Open::File(id)) if id.starts_with("pidl:") => {
            if let Err(e) = reforge_win::namespace::open_item(hwnd, &id) {
                reforge_win::namespace::show_error(hwnd, e.code().0);
            }
        }
        Some(Open::File(path)) => {
            if reforge_shell::namespace_path::is_shell_location(&path) {
                navigate(hwnd, Location::Shell(path), None, true);
            } else {
                shell_open(hwnd, &path);
            }
        }
        None => {}
    }
}

fn selection(app: &App) -> Option<(String, Vec<String>, Option<String>)> {
    let view = app.view();
    let shell = view.namespace.as_ref()?;
    let ids = view
        .selection
        .rows
        .iter()
        .map(|&i| shell.row(i).id.clone())
        .collect();
    Some((
        shell.data.target.id.clone(),
        ids,
        shell.data.writable_path.clone(),
    ))
}

pub(super) fn command_state(app: &App, state: &mut CommandBarState) {
    if let Some(shell) = &app.view().namespace {
        // "Neu" is on where the folder has a New menu of its own (libraries, ordinary folders) and
        // inside an archive's folders, which make a plain folder; off in the archive's top level,
        // in Recent, Printers and Applications.
        let can_new = match &app.view().ns_new {
            Some(entries) => !entries.is_empty() || in_archive_folder(&shell.data),
            None => shell.data.writable_path.is_some(),
        };
        state.is_search = !can_new;
        let caps = app
            .view()
            .selection
            .rows
            .iter()
            .fold(u32::MAX, |caps, &i| caps & shell.row(i).capabilities);
        state.shell_capabilities = Some(if app.view().selection.rows.is_empty() {
            0
        } else {
            caps
        });
    }
}

pub(crate) fn rename_identity(row: Option<usize>) -> Option<(String, bool)> {
    with_app(|app| {
        let view = app.view();
        let shell = view.namespace.as_ref()?;
        let i = row.or_else(|| view.selection.rows.first().copied())?;
        if i >= view.listing.len() {
            return None;
        }
        Some((shell.row(i).id.clone(), !view.listing.entry(i).is_dir()))
    })
    .flatten()
}

pub(crate) fn perform(hwnd: HWND, action: filework::Action, permanent: bool) -> bool {
    let Some((folder, ids, path)) = with_app(|app| selection(app)).flatten() else {
        return false;
    };
    use filework::Action;
    if action == Action::Rename {
        filework::start_rename(hwnd);
        return true;
    }
    // Filesystem-backed known folders can use the existing native folder operations.
    if matches!(action, Action::NewFolder | Action::Paste)
        && let Some(path) = path
    {
        let path = std::path::PathBuf::from(path);
        let result = if action == Action::NewFolder {
            reforge_shell::ops::FileOps::new(hwnd)
                .new_folder(&path)
                .map(|p| vec![p])
        } else {
            reforge_shell::ops::FileOps::new(hwnd).clipboard_paste_into(&path)
        };
        if let Err(e) = result {
            reforge_win::namespace::show_error(hwnd, e.code().0);
        }
        refresh(hwnd, false);
        return true;
    }
    if ids.is_empty() {
        return true;
    }
    let result = match action {
        Action::Copy | Action::Cut => {
            reforge_win::namespace::copy_to_clipboard(hwnd, &folder, &ids, action == Action::Cut)
        }
        Action::Delete => reforge_shell::ops::FileOps::new(hwnd)
            .delete_namespace_items(&ids, permanent)
            .map(|_| ()),
        Action::Rename | Action::NewFolder | Action::Paste => return true,
    };
    if let Err(e) = result {
        reforge_win::namespace::show_error(hwnd, e.code().0);
    }
    refresh(hwnd, false);
    true
}

pub(crate) fn menu(hwnd: HWND, client: Option<(i32, i32)>) -> bool {
    if !with_app(|app| app.view().namespace.is_some()).unwrap_or(false) {
        return false;
    }
    // Reuse the existing selection hit testing, but discard its path snapshot.
    let Some((_, _, mut point)) = menu_snapshot(client) else {
        return true;
    };
    let Some((folder, ids, _)) = with_app(|app| selection(app)).flatten() else {
        return true;
    };
    point = reforge_win::namespace::screen_point(hwnd, point);
    match reforge_shell::context_menu::show_namespace_menu(hwnd, &folder, &ids, point) {
        Ok(reforge_shell::context_menu::MenuAction::Cancelled) => {}
        Ok(reforge_shell::context_menu::MenuAction::Rename) => filework::start_rename(hwnd),
        Ok(_) => {
            refresh(hwnd, false);
        }
        Err(e) if ids.is_empty() && matches!(e.code().0 as u32, 0x80004002 | 0x80004001) => {
            // Virtual namespaces like Home ("Start") do not provide a background IContextMenu
            // (E_NOINTERFACE / E_NOTIMPL); offer a clean dark fallback instead of an error box.
            show_namespace_background_fallback(hwnd, point);
        }
        Err(e) => reforge_win::namespace::show_error(hwnd, e.code().0),
    }
    true
}

fn show_namespace_background_fallback(hwnd: HWND, point: POINT) {
    use crate::flyout_menu::{self, MenuEntry, MenuSpec};
    const ID_REFRESH: usize = 1;
    const ID_NEW_WINDOW: usize = 2;
    let spec = MenuSpec::new(vec![
        MenuEntry::item(ID_REFRESH, "Aktualisieren")
            .shortcut("F5")
            .icon('\u{E72C}'),
        MenuEntry::Separator,
        MenuEntry::item(ID_NEW_WINDOW, "Neues Fenster")
            .shortcut("Strg+N")
            .icon('\u{E8A7}'),
    ])
    .min_width(180);
    if let Ok(Some(cmd)) = flyout_menu::show(hwnd, point, false, spec) {
        match cmd {
            ID_REFRESH => {
                refresh(hwnd, false);
            }
            ID_NEW_WINDOW => polish::more_action(hwnd, &polish::More::NewWindow),
            _ => {}
        }
    }
}

/// ZIP extraction belongs to the archive item's provider menu, not to an arbitrary child.
/// The `.zip` file whose inside is shown (the archive itself or a folder in it): the id of its
/// parent folder and its own id.
fn current_archive(app: &App) -> Option<(String, Vec<String>)> {
    let data = &app.view().namespace.as_ref()?.data;
    let at = data.breadcrumbs.iter().position(|t| {
        t.filesystem
            .as_ref()
            .is_some_and(|p| p.to_ascii_lowercase().ends_with(".zip"))
    })?;
    let parent = at.checked_sub(1).and_then(|i| data.breadcrumbs.get(i))?;
    Some((parent.id.clone(), vec![data.breadcrumbs[at].id.clone()]))
}

/// A folder inside a .zip archive (not the archive's top level).
pub(crate) fn in_archive_folder(data: &NamespaceListing) -> bool {
    data.target
        .filesystem
        .as_ref()
        .is_some_and(|p| p.to_ascii_lowercase().contains(".zip\\"))
}

/// The list shows the inside of a .zip archive.
pub(super) fn in_archive(app: &App) -> bool {
    current_archive(app).is_some()
}

/// "Alle extrahieren": the archive provider's own extraction wizard.
pub(super) fn extract_all(hwnd: HWND) {
    // A `.zip` file that is only selected in its folder: the shell's own extract verb on it.
    if let Some((zip, dir)) = with_app(|app| {
        let zip = app.selected_zip()?;
        let dir = zip.parent()?.to_path_buf();
        Some((zip, dir))
    })
    .flatten()
    {
        if let Err(e) = reforge_shell::context_menu::invoke_verb(
            hwnd,
            std::slice::from_ref(&zip),
            &dir,
            "extract",
        ) {
            reforge_win::namespace::show_error(hwnd, e.code().0);
        }
        return;
    }
    if let Some((folder, ids)) = with_app(|app| current_archive(app)).flatten()
        && let Err(e) =
            reforge_shell::context_menu::invoke_namespace_verb(hwnd, &folder, &ids, "extract")
    {
        reforge_win::namespace::show_error(hwnd, e.code().0);
    }
}

pub(super) fn archive_menu(hwnd: HWND) {
    let archive = with_app(|app| current_archive(app)).flatten();
    if let Some((folder, ids)) = archive {
        let point = reforge_win::namespace::screen_point(
            hwnd,
            POINT {
                x: 650 - CONTENT_X,
                y: 134,
            },
        );
        match reforge_shell::context_menu::show_namespace_menu(hwnd, &folder, &ids, point) {
            Ok(reforge_shell::context_menu::MenuAction::Cancelled) => {}
            Ok(_) => {
                refresh(hwnd, false);
            }
            Err(e) => reforge_win::namespace::show_error(hwnd, e.code().0),
        }
    }
}
