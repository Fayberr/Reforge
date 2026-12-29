//! Scratch-only namespace checks using the real window procedure, never hardware input.
use super::*;
use crate::view::ROW_H;
use reforge_win::namespace_test as input;
use std::{
    fs,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn require(ok: bool, message: &str) -> R<()> {
    if ok { Ok(()) } else { Err(message.into()) }
}

struct Fixture(PathBuf);
impl Fixture {
    fn new(scratch: &Path) -> R<Self> {
        let expected = r"C:\Users\user\AppData\Local\Temp\reforge-w-shell";
        let text = scratch.display().to_string();
        let lower = text.to_ascii_lowercase();
        require(
            lower == expected.to_ascii_lowercase()
                || lower.starts_with(&format!("{}\\", expected.to_ascii_lowercase())),
            "scratch must be inside reforge-w-shell",
        )?;
        require(
            !text.split(['\\', '/']).any(|p| p == ".."),
            "parent traversal refused",
        )?;
        fs::create_dir_all(scratch)?;
        // Check every existing ancestor inside the allowed root, rejecting junctions too.
        let mut ancestor = scratch.to_path_buf();
        loop {
            use std::os::windows::fs::MetadataExt;
            require(
                fs::symlink_metadata(&ancestor)?.file_attributes() & 0x400 == 0,
                "scratch may not be a reparse point",
            )?;
            if ancestor.to_string_lossy().eq_ignore_ascii_case(expected) {
                break;
            }
            require(ancestor.pop(), "scratch ancestor escaped root")?;
        }
        let path = scratch.join(format!(
            "shell-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        fs::create_dir(&path)?;
        println!("created fixture: {}", path.display());
        Ok(Self(path))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        println!("delete own fixture: {}", self.0.display());
        if let Err(e) = fs::remove_dir_all(&self.0) {
            eprintln!("fixture cleanup failed: {e}");
        }
    }
}
struct TestWindow(HWND);
impl Drop for TestWindow {
    fn drop(&mut self) {
        with_app(|app| {
            for tab in &mut app.tabs {
                tab.view.shell_pending = None;
            }
        });
        input::close(self.0);
        ICON_HWND.store(0, Ordering::SeqCst);
        APP.with(|app| {
            app.borrow_mut().take();
        });
        reforge_ui::modern_text::lifetime::release();
    }
}

fn window(dir: &str) -> R<TestWindow> {
    let hwnd = test_window_sized(dir, 1000, 600)?;
    with_app(|a| a.view_mut().enable_async_icons(icon_notifier()));
    icons_window_ready(hwnd);
    test_paint(hwnd);
    Ok(TestWindow(hwnd))
}

fn wait(hwnd: HWND, limit: Duration) -> R<()> {
    let start = Instant::now();
    loop {
        input::pump();
        if with_app(|a| a.view().shell_pending.is_none()).unwrap_or(true) {
            test_paint(hwnd);
            return Ok(());
        }
        if start.elapsed() > limit {
            return Err("shell provider exceeded test time budget".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn address(hwnd: HWND, text: &str) -> R<()> {
    input::key(hwnd, 0x73, false, false)?; // F4 opens the real address EDIT.
    let edit = with_app(|a| a.edit)
        .flatten()
        .ok_or("address edit missing")?;
    input::text(edit, text)?;
    input::key(edit, 13, false, false)?;
    input::pump();
    wait(hwnd, Duration::from_secs(30))?;
    let expected = nav::parse_typed(text, &expand_env).ok_or("parse failed")?;
    require(
        with_app(|a| a.tabs[a.active].history.current() == &expected).unwrap_or(false),
        "address navigation did not commit requested location",
    )
}

fn report(label: &str) -> R<()> {
    with_app(|a| {
        let data = &a
            .view()
            .namespace
            .as_ref()
            .ok_or("expected shell listing")?
            .data;
        println!(
            "PASS {label}: {} items, first item {:?} ms, complete {:.3} ms, title {:?}",
            data.items.len(),
            data.first_item_ms,
            data.complete_ms,
            data.target.name
        );
        Ok(())
    })
    .unwrap_or_else(|| Err("missing app".into()))
}

/// Deterministic stored ZIP with empty entries. No external process, compression or network.
pub(crate) fn zip(path: &Path, names: &[String]) -> R<()> {
    let mut writer = BufWriter::new(fs::File::create(path)?);
    let mut central = Vec::new();
    let mut offset = 0u32;
    for name in names {
        let name = name.as_bytes();
        let mut header = Vec::new();
        header.extend(0x04034b50u32.to_le_bytes());
        for value in [20u16, 0, 0, 0, 0] {
            header.extend(value.to_le_bytes());
        }
        for value in [0u32, 0, 0] {
            header.extend(value.to_le_bytes());
        }
        header.extend((name.len() as u16).to_le_bytes());
        header.extend(0u16.to_le_bytes());
        writer.write_all(&header)?;
        writer.write_all(name)?;
        central.extend(0x02014b50u32.to_le_bytes());
        for value in [20u16, 20, 0, 0, 0, 0] {
            central.extend(value.to_le_bytes());
        }
        for value in [0u32, 0, 0] {
            central.extend(value.to_le_bytes());
        }
        central.extend((name.len() as u16).to_le_bytes());
        for value in [0u16, 0, 0, 0] {
            central.extend(value.to_le_bytes());
        }
        central.extend(0u32.to_le_bytes());
        central.extend(offset.to_le_bytes());
        central.extend(name);
        offset += header.len() as u32 + name.len() as u32;
    }
    writer.write_all(&central)?;
    writer.write_all(&0x06054b50u32.to_le_bytes())?;
    for value in [0u16, 0, names.len() as u16, names.len() as u16] {
        writer.write_all(&value.to_le_bytes())?;
    }
    writer.write_all(&(central.len() as u32).to_le_bytes())?;
    writer.write_all(&offset.to_le_bytes())?;
    writer.write_all(&0u16.to_le_bytes())?;
    writer.flush()?;
    Ok(())
}

pub(crate) fn selftest(scratch: &Path) -> R<()> {
    reforge_win::namespace::suppress_dialogs_for_selftest();
    let _clipboard = reforge_shell::ops::ClipboardGuard::preserve()?;
    let fixture = Fixture::new(scratch)?;
    let root = &fixture.0;
    let original_name = format!(
        "reforge-shell-{}-recycle.txt",
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    );
    let recycled_file = root.join(&original_name);
    fs::write(&recycled_file, b"Reforge shell fixture, owned by this test")?;
    let small_zip = root.join("small.zip");
    zip(
        &small_zip,
        &[
            "folder/".into(),
            "folder/nested.txt".into(),
            "entry.txt".into(),
        ],
    )?;
    let big_zip = root.join("large.zip");
    zip(
        &big_zip,
        &(0..10_000)
            .map(|i| format!("entry{i:05}.txt"))
            .collect::<Vec<_>>(),
    )?;
    let mut deep = root.clone();
    while deep.to_string_lossy().len() < 310 {
        deep.push("abcdefghij");
    }
    fs::create_dir_all(&deep)?;
    fs::write(deep.join("long.txt"), b"long path")?;

    let window = window(&root.to_string_lossy())?;
    let hwnd = window.0;
    let launch = crate::launch::parse(
        &[small_zip.display().to_string()],
        &|_| false,
        &|_| true,
        &str::to_owned,
    )
    .ok_or("ZIP launch parse failed")?;
    require(
        start_at(hwnd, launch.location, launch.select),
        "ZIP startup failed",
    )?;
    wait(hwnd, Duration::from_secs(10))?;
    require(
        test_has_name("entry.txt")
            && with_app(|a| !a.tabs[a.active].history.can_back()) == Some(true),
        "direct ZIP startup should have no parent history",
    )?;
    println!("PASS direct ZIP startup, Back disabled");
    address(hwnd, &root.to_string_lossy())?;
    let ops = reforge_shell::ops::FileOps::quiet_for_selftest(hwnd);
    let own_recycled_payloads = ops.delete_items(std::slice::from_ref(&recycled_file), false)?;
    require(
        own_recycled_payloads.len() == 1 && !recycled_file.exists(),
        "recycle fixture failed",
    )?;
    address(hwnd, "shell:RecycleBinFolder")?;
    report("Recycle Bin enumeration")?;
    let (folder, own_id) = with_app(|a| {
        let data = &a.view().namespace.as_ref()?.data;
        let own = data.items.iter().find(|item| {
            item.name == original_name
                || item.filesystem.as_ref().is_some_and(|p| {
                    own_recycled_payloads
                        .iter()
                        .any(|q| q.to_string_lossy().eq_ignore_ascii_case(p))
                })
        })?;
        Some((data.target.id.clone(), own.id.clone()))
    })
    .flatten()
    .ok_or("own recycled item was not in listing")?;
    let verbs = reforge_win::namespace::menu_verbs(hwnd, &folder, std::slice::from_ref(&own_id))?;
    println!("PASS Recycle Bin own-item menu verbs: {verbs:?}");
    require(
        verbs.iter().any(|v| v == "undelete"),
        "shell restore verb missing",
    )?;
    reforge_win::namespace::invoke_verb(hwnd, &folder, &[own_id], "undelete")?;
    require(
        fs::read(&recycled_file)? == b"Reforge shell fixture, owned by this test",
        "restore contents differ",
    )?;
    println!("PASS restore only the fixture's own recycled item");

    input::key(hwnd, 0x25, true, false)?; // Alt+Left through window procedure.
    wait(hwnd, Duration::from_secs(10))?;
    require(
        with_app(|a| a.view().namespace.is_none()).unwrap_or(false),
        "Back did not return to filesystem",
    )?;
    input::key(hwnd, 0x27, true, false)?;
    wait(hwnd, Duration::from_secs(10))?;
    report("Forward to Recycle Bin")?;
    input::key(hwnd, 0x26, true, false)?; // Alt+Up uses the shell parent's item ID.
    wait(hwnd, Duration::from_secs(10))?;
    require(
        with_app(|a| {
            a.tabs[a.active].history.current() != &Location::Shell("shell:RecycleBinFolder".into())
        })
        .unwrap_or(false),
        "Up did not leave Recycle Bin",
    )?;
    println!("PASS Back, Forward and PIDL parent Up across filesystem and shell");

    address(hwnd, &root.to_string_lossy())?;
    test_select("small.zip");
    input::key(hwnd, 13, false, false)?;
    wait(hwnd, Duration::from_secs(10))?;
    report("Enter ZIP via real list key handler")?;
    require(
        test_has_name("entry.txt") && test_has_name("folder"),
        "ZIP names missing",
    )?;
    let (folder_id, entry_id) = with_app(|a| {
        let data = &a.view().namespace.as_ref()?.data;
        let entry = data.items.iter().find(|item| item.name == "entry.txt")?;
        Some((data.target.id.clone(), entry.id.clone()))
    })
    .flatten()
    .ok_or("zip entry missing")?;
    let menu_count = reforge_shell::context_menu::namespace_menu_item_count(
        hwnd,
        &folder_id,
        std::slice::from_ref(&entry_id),
    )?;
    require(menu_count > 0, "ZIP item menu empty")?;
    println!("PASS real ZIP entry menu: {menu_count} top-level items, not displayed");
    let dest = root.join("extracted");
    fs::create_dir(&dest)?;
    reforge_win::namespace::copy_to_clipboard(hwnd, &folder_id, &[entry_id], false)?;
    ops.clipboard_paste_into(&dest)?;
    require(
        fs::metadata(dest.join("entry.txt"))?.len() == 0,
        "ZIP copy/paste did not extract entry",
    )?;
    println!("PASS ZIP provider clipboard copy and IFileOperation paste extraction");
    test_select("folder");
    let row = with_app(|a| a.view().selection.focus)
        .flatten()
        .ok_or("folder not selected")?;
    input::double_click(
        hwnd,
        330 - CONTENT_X,
        crate::view::ROWS_TOP + row as i32 * ROW_H + 10,
    );
    wait(hwnd, Duration::from_secs(10))?;
    require(
        test_has_name("nested.txt"),
        "double-click ZIP folder did not open",
    )?;
    input::key(hwnd, 0x26, true, false)?;
    wait(hwnd, Duration::from_secs(10))?;
    require(test_has_name("entry.txt"), "Up from ZIP child failed")?;
    input::key(hwnd, 0x26, true, false)?;
    wait(hwnd, Duration::from_secs(10))?;
    require(
        with_app(|a| a.view().namespace.is_none() && a.view().listing.len() >= 3).unwrap_or(false),
        "Up from ZIP did not reach containing folder",
    )?;
    println!("PASS double-click ZIP child, Up inside ZIP, Up from ZIP to containing folder");

    address(hwnd, &deep.to_string_lossy())?;
    require(test_has_name("long.txt"), "long path listing failed")?;
    println!(
        "PASS long filesystem folder: {} UTF-16 units, bulk read and window navigation",
        deep.as_os_str().len()
    );
    address(hwnd, "shell:Downloads")?;
    report("Downloads alias")?;
    let downloads_id = with_app(|a| {
        a.view()
            .namespace
            .as_ref()
            .map(|s| s.data.target.id.clone())
    })
    .flatten()
    .ok_or("Downloads not loaded")?;
    address(hwnd, &downloads_id)?;
    report("encoded absolute PIDL address round trip")?;
    address(hwnd, "shell:Home")?;
    report("Home read-only enumeration")?;
    address(hwnd, "shell:QuickAccess")?;
    report("Quick Access read-only enumeration")?;
    let start = Instant::now();
    address(hwnd, &big_zip.to_string_lossy())?;
    report("ZIP 10000 entries")?;
    require(
        with_app(|a| a.view().listing.len() == 10_000).unwrap_or(false),
        "large ZIP row count differs",
    )?;
    println!(
        "PASS ZIP 10000 request to painted listing: {:.3} ms",
        start.elapsed().as_secs_f64() * 1000.0
    );
    let before = with_app(|a| a.tabs[a.active].history.current().clone()).unwrap();
    let mut history = with_app(|a| a.tabs[a.active].history.clone()).unwrap();
    let missing = Location::Shell(root.join("missing.zip").display().to_string());
    history.go(missing.clone());
    show(hwnd, missing, None, history, false);
    wait(hwnd, Duration::from_secs(10))?;
    require(
        with_app(|a| {
            a.tabs[a.active].history.current() == &before && a.view().listing.len() == 10_000
        })
        .unwrap_or(false),
        "failed navigation replaced old folder/history",
    )?;
    println!(
        "PASS failed shell navigation retains old location, listing and history (no refresh dialog)"
    );
    // Cancel an in-flight namespace request by an immediate filesystem navigation.
    let history = with_app(|a| a.tabs[a.active].history.clone()).unwrap();
    show(
        hwnd,
        Location::Shell(big_zip.display().to_string()),
        None,
        history,
        false,
    );
    address(hwnd, &root.to_string_lossy())?;
    std::thread::sleep(Duration::from_millis(100));
    input::pump();
    require(
        with_app(|a| a.view().namespace.is_none() && a.view().shell_pending.is_none())
            .unwrap_or(false),
        "cancelled worker replaced newer navigation",
    )?;
    println!("PASS cancellation rejects late result after navigation away");
    println!("PASS shell selftest completed; no real user item modified, no menu displayed");
    Ok(())
}

/// Separate short-lived process: discovery is cancelled and the process exits after three seconds.
pub(crate) fn probe(place: &str, scratch: &Path) -> R<()> {
    let fixture = Fixture::new(scratch)?;
    let window = window(&fixture.0.to_string_lossy())?;
    let loc = nav::parse_typed(place, &expand_env).ok_or("invalid probe location")?;
    let mut history = with_app(|a| a.tabs[a.active].history.clone()).unwrap();
    history.go(loc.clone());
    show(window.0, loc.clone(), None, history, false);
    if wait(window.0, Duration::from_secs(3)).is_err() {
        println!("SKIP {place}: provider exceeded 3 seconds, cancel and exit");
        return Ok(());
    }
    if !with_app(|a| a.tabs[a.active].history.current() == &loc).unwrap_or(false) {
        println!("SKIP {place}: provider unavailable, old location retained");
        return Ok(());
    }
    report(place)
}

pub(crate) fn extended_selftest(scratch: &Path) -> R<()> {
    reforge_win::namespace::suppress_dialogs_for_selftest();
    filework::diagnostic_mode();
    let fixture = Fixture::new(scratch)?;
    let root = &fixture.0;
    let window = window(&root.to_string_lossy())?;
    let hwnd = window.0;
    let ops = reforge_shell::ops::FileOps::quiet_for_selftest(hwnd);
    let own_name = format!(
        "reforge-shell-permanent-{}.txt",
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    );
    let own = root.join(&own_name);
    fs::write(&own, b"owned permanent deletion fixture")?;
    let payloads = ops.delete_items(&[own], false)?;
    address(hwnd, "shell:RecycleBinFolder")?;
    let (parent, id) = with_app(|a| {
        let data = &a.view().namespace.as_ref()?.data;
        let item = data.items.iter().find(|r| {
            r.name == own_name
                || r.filesystem.as_ref().is_some_and(|p| {
                    payloads
                        .iter()
                        .any(|q| q.to_string_lossy().eq_ignore_ascii_case(p))
                })
        })?;
        Some((data.target.id.clone(), item.id.clone()))
    })
    .flatten()
    .ok_or("own recycle item missing")?;
    let verbs = reforge_win::namespace::menu_verbs(hwnd, &parent, &[])?;
    println!("PASS Recycle Bin background menu verbs (never invoked): {verbs:?}");
    require(
        with_app(|a| {
            !a.cmdbar_state().is_enabled(CmdButton::New)
                && !a.cmdbar_state().is_enabled(CmdButton::Paste)
        })
        .unwrap_or(false),
        "Recycle Bin permits new folder or paste",
    )?;
    ops.delete_namespace_items(&[id], true)?;
    require(
        payloads.iter().all(|p| !p.exists()),
        "own recycled payload remains after permanent shell deletion",
    )?;
    address(hwnd, "shell:RecycleBinFolder")?;
    require(
        with_app(|a| {
            a.view()
                .namespace
                .as_ref()
                .is_some_and(|s| s.data.items.iter().all(|r| r.name != own_name))
        })
        .unwrap_or(false),
        "own recycle metadata remains after permanent shell deletion",
    )?;
    println!("PASS permanent deletion by PIDL of only this test's own recycled item");

    let mut deep = root.clone();
    while deep.to_string_lossy().len() < 310 {
        deep.push("abcdefghij");
    }
    fs::create_dir_all(&deep)?;
    fs::write(deep.join("long.txt"), b"long path contents")?;
    address(hwnd, &deep.to_string_lossy())?;
    test_watch_tick(hwnd);
    fs::write(deep.join("watch.txt"), b"watch fixture")?;
    std::thread::sleep(Duration::from_millis(30));
    test_watch_tick(hwnd);
    require(
        test_has_name("watch.txt"),
        "long path watcher did not refresh",
    )?;
    let copy = root.join("copied");
    fs::create_dir(&copy)?;
    ops.copy_items(&[deep.join("long.txt")], &copy)?;
    require(
        fs::read(copy.join("long.txt"))? == b"long path contents",
        "long path copy contents differ",
    )?;
    ops.rename_item(&deep.join("long.txt"), "renamed.txt")?;
    require(
        fs::read(deep.join("renamed.txt"))? == b"long path contents",
        "long path rename failed",
    )?;
    println!("PASS long path watcher, copy and rename using extended filesystem paths");

    let loc = Location::Shell(deep.display().to_string());
    let mut history = with_app(|a| a.tabs[a.active].history.clone()).unwrap();
    history.go(loc.clone());
    show(hwnd, loc, None, history, false);
    wait(hwnd, Duration::from_secs(10))?;
    report("long path through shell PIDL backend")?;
    let id = with_app(|a| {
        a.view()
            .namespace
            .as_ref()?
            .data
            .items
            .iter()
            .find(|r| r.name == "renamed.txt")
            .map(|r| r.id.clone())
    })
    .flatten()
    .ok_or("long shell item missing")?;
    require(
        reforge_win::namespace::icon(&id).is_some(),
        "long path shell icon missing",
    )?;
    test_select("renamed.txt");
    input::key(hwnd, 0x71, false, false)?; // F2 goes through the real native editor.
    let edit = input::rename_edit(hwnd)?;
    input::text(edit, "pidl-renamed.txt")?;
    input::key(edit, 13, false, false)?;
    wait(hwnd, Duration::from_secs(10))?;
    require(
        fs::read(deep.join("pidl-renamed.txt"))? == b"long path contents",
        "PIDL rename editor did not commit",
    )?;
    println!("PASS long path SHGFI_PIDL icon and real F2/Enter namespace rename");

    let archive = root.join("commands.zip");
    zip(&archive, &["entry.txt".into()])?;
    address(hwnd, &archive.to_string_lossy())?;
    let (parent, id) = with_app(|a| {
        let data = &a.view().namespace.as_ref()?.data;
        Some((data.parent.as_ref()?.id.clone(), data.target.id.clone()))
    })
    .flatten()
    .ok_or("archive parent missing")?;
    let verbs = reforge_win::namespace::menu_verbs(hwnd, &parent, &[id])?;
    println!("PASS ZIP archive menu verbs (never invoked): {verbs:?}");
    println!("PASS extended shell selftest completed");
    Ok(())
}
