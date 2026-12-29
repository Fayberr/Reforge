//! Scratch-only direct OLE calls. Never starts the real modal drag loop or injects mouse input.
use super::*;
use crate::view::ROW_H;
use std::{
    fs,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, S_OK},
    System::{Ole::*, SystemServices::MODIFIERKEYS_FLAGS},
};

fn assert_that(value: bool, message: &str) -> R<()> {
    if value { Ok(()) } else { Err(message.into()) }
}
fn check(label: &str, action: impl FnOnce() -> R<()>) -> R<()> {
    action().map_err(|e| format!("FAIL {label}: {e}"))?;
    println!("PASS {label}");
    Ok(())
}

fn screen(hwnd: HWND, client: (i32, i32)) -> POINTL {
    let p = reforge_win::drag::screen_point(
        hwnd,
        POINT {
            x: client.0,
            y: client.1,
        },
    );
    POINTL { x: p.x, y: p.y }
}
fn background(hwnd: HWND) -> POINTL {
    screen(hwnd, (800 - CONTENT_X, 700))
}
fn folder(hwnd: HWND, name: &str) -> R<POINTL> {
    let row = with_app(|app| {
        (0..app.view().listing.len())
            .find(|i| app.view().listing.name(*i) == name)
            .map(|i| crate::view::ROWS_TOP + i as i32 * ROW_H - app.view().scroll_px + 10)
    })
    .flatten()
    .ok_or("test folder row missing")?;
    Ok(screen(hwnd, (330 - CONTENT_X, row)))
}
fn drop_at(
    target: &IDropTarget,
    data: &IDataObject,
    point: POINTL,
    keys: u32,
    expected: u32,
) -> R<()> {
    let mut effect = dragdrop::ALL_EFFECTS;
    // SAFETY: direct calls to our STA target with owned real shell data, local points and valid
    // writable effect pointers. No DoDragDrop, real mouse input, menu or user-desktop dialog.
    unsafe {
        target.DragEnter(
            data,
            MODIFIERKEYS_FLAGS(keys | policy::LEFT),
            point,
            &mut effect,
        )?;
        assert_that(
            effect.0 == expected,
            &format!("DragEnter effect {}, expected {expected}", effect.0),
        )?;
        effect = dragdrop::ALL_EFFECTS;
        target.DragOver(MODIFIERKEYS_FLAGS(keys | policy::LEFT), point, &mut effect)?;
        assert_that(effect.0 == expected, "DragOver effect differs")?;
        effect = dragdrop::ALL_EFFECTS;
        target.Drop(data, MODIFIERKEYS_FLAGS(keys), point, &mut effect)?;
        let returned = if expected == policy::MOVE {
            0
        } else {
            expected
        };
        assert_that(
            effect.0 == returned,
            &format!(
                "Drop effect {}, expected {returned} (logical {expected})",
                effect.0
            ),
        )?;
        if expected == policy::MOVE {
            dragdrop::assert_optimized_move(data)?;
        }
    }
    Ok(())
}

pub(crate) fn run(scratch: &Path) -> R<()> {
    fs::create_dir_all(scratch)?;
    assert_that(
        !fs::symlink_metadata(scratch)?.file_type().is_symlink(),
        "scratch is a symlink",
    )?;
    let canonical = scratch.canonicalize()?;
    let scratch = PathBuf::from(canonical.to_string_lossy().trim_start_matches(r"\\?\"));
    let root = scratch.join(format!(
        "dnd-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    fs::create_dir(&root)?;
    println!("scratch fixture retained: {}", root.display());
    let source_dir = root.join("source");
    let dest = root.join("destination");
    let child = dest.join("inbox");
    for path in [&source_dir, &dest, &child] {
        fs::create_dir(path)?;
    }
    for name in [
        "copy.txt",
        "move.txt",
        "link.txt",
        "current.txt",
        "default.txt",
        "alt.txt",
        "tab.txt",
    ] {
        fs::write(source_dir.join(name), name.as_bytes())?;
    }
    fs::write(dest.join("noop.txt"), b"no-op")?;
    install(ListView::open(&dest.to_string_lossy())?)?;
    let hwnd = create_window(1100, 850, "Reforge DnD scratch selftest")?;
    icons_window_ready(hwnd);
    paint_now(hwnd);
    register_if_ready(hwnd);
    // Use the very same UI hit testing and completion callbacks, with quiet IFileOperation flags.
    let target = dragdrop::test_target(Box::new(WindowSite(hwnd)));
    let result = (|| -> R<()> {
        check("OLE target registered on UI STA", || {
            assert_that(
                DRAG.with(|s| s.borrow().registration.is_some()),
                "registration absent",
            )
        })?;
        check("source Esc, release, modifiers and cursor feedback", || {
            let source = dragdrop::source();
            // SAFETY: direct source methods with value arguments, never enters a modal drag.
            unsafe {
                assert_that(
                    source.QueryContinueDrag(true, MODIFIERKEYS_FLAGS(policy::LEFT))
                        == DRAGDROP_S_CANCEL,
                    "Esc did not cancel",
                )?;
                assert_that(
                    source.QueryContinueDrag(false, MODIFIERKEYS_FLAGS(0)) == DRAGDROP_S_DROP,
                    "release did not drop",
                )?;
                for keys in [
                    policy::LEFT,
                    policy::LEFT | policy::CTRL,
                    policy::LEFT | policy::SHIFT,
                    policy::LEFT | policy::ALT,
                    policy::LEFT | policy::CTRL | policy::SHIFT,
                ] {
                    assert_that(
                        source.QueryContinueDrag(false, MODIFIERKEYS_FLAGS(keys)) == S_OK,
                        "modifier ended drag",
                    )?;
                }
                assert_that(
                    source.GiveFeedback(DROPEFFECT_COPY) == DRAGDROP_S_USEDEFAULTCURSORS,
                    "default cursors missing",
                )?;
            }
            Ok(())
        })?;
        check(
            "Ctrl copy onto folder row, contents and selected completion",
            || {
                let path = source_dir.join("copy.txt");
                drop_at(
                    &target,
                    &ops::data_object(std::slice::from_ref(&path))?,
                    folder(hwnd, "inbox")?,
                    policy::CTRL,
                    policy::COPY,
                )?;
                assert_that(
                    path.exists() && fs::read(child.join("copy.txt"))? == b"copy.txt",
                    "copy content differs",
                )
            },
        )?;
        check("Shift move onto folder row", || {
            let path = source_dir.join("move.txt");
            drop_at(
                &target,
                &ops::data_object(std::slice::from_ref(&path))?,
                folder(hwnd, "inbox")?,
                policy::SHIFT,
                policy::MOVE,
            )?;
            assert_that(
                !path.exists() && fs::read(child.join("move.txt"))? == b"move.txt",
                "move content differs",
            )
        })?;
        check("Ctrl+Shift creates native shortcut in subfolder", || {
            let path = source_dir.join("link.txt");
            drop_at(
                &target,
                &ops::data_object(std::slice::from_ref(&path))?,
                folder(hwnd, "inbox")?,
                policy::CTRL | policy::SHIFT,
                policy::LINK,
            )?;
            assert_that(
                path.exists() && dragdrop::shortcut_points_to(&child, &path)?,
                "shortcut missing or wrong target",
            )
        })?;
        check("Alt creates native shortcut", || {
            let path = source_dir.join("alt.txt");
            drop_at(
                &target,
                &ops::data_object(std::slice::from_ref(&path))?,
                folder(hwnd, "inbox")?,
                policy::ALT,
                policy::LINK,
            )?;
            assert_that(
                dragdrop::shortcut_points_to(&child, &path)?,
                "Alt shortcut differs",
            )
        })?;
        check("CF_HDROP-only data object", || {
            let path = source_dir.join("hdrop.txt");
            fs::write(&path, b"CF_HDROP only")?;
            let data = dragdrop::fixture::only_format(std::slice::from_ref(&path), None)?;
            drop_at(&target, &data, background(hwnd), policy::CTRL, policy::COPY)?;
            assert_that(
                fs::read(dest.join("hdrop.txt"))? == b"CF_HDROP only",
                "HDROP payload differs",
            )
        })?;
        check("Shell IDList Array-only data object", || {
            let path = source_dir.join("cida.txt");
            fs::write(&path, b"CIDA only")?;
            let data = dragdrop::fixture::only_format(
                std::slice::from_ref(&path),
                Some(w!("Shell IDList Array")),
            )?;
            drop_at(&target, &data, background(hwnd), policy::CTRL, policy::COPY)?;
            assert_that(
                fs::read(dest.join("cida.txt"))? == b"CIDA only",
                "CIDA payload differs",
            )
        })?;
        check(
            "virtual FileGroupDescriptorW plus FileContents stream",
            || {
                let data = dragdrop::fixture::virtual_file("virtual.txt", b"own virtual stream")?;
                drop_at(&target, &data, background(hwnd), policy::CTRL, policy::COPY)?;
                assert_that(
                    fs::read(dest.join("virtual.txt"))? == b"own virtual stream",
                    "virtual payload differs",
                )
            },
        )?;
        check("same-folder move is a no-op", || {
            let path = dest.join("noop.txt");
            drop_at(
                &target,
                &ops::data_object(std::slice::from_ref(&path))?,
                background(hwnd),
                policy::SHIFT,
                0,
            )?;
            assert_that(fs::read(&path)? == b"no-op", "no-op changed source")
        })?;
        check(
            "background copy targets current folder and selects result",
            || {
                let path = source_dir.join("current.txt");
                drop_at(
                    &target,
                    &ops::data_object(std::slice::from_ref(&path))?,
                    background(hwnd),
                    policy::CTRL,
                    policy::COPY,
                )?;
                assert_that(
                    fs::read(dest.join("current.txt"))? == b"current.txt",
                    "background copy missing",
                )?;
                assert_that(
                    selection_snapshot()
                        .is_some_and(|(paths, _)| paths == [dest.join("current.txt")]),
                    "dropped item not selected",
                )
            },
        )?;
        check("same-volume default move", || {
            let path = source_dir.join("default.txt");
            drop_at(
                &target,
                &ops::data_object(std::slice::from_ref(&path))?,
                background(hwnd),
                0,
                policy::MOVE,
            )?;
            assert_that(
                !path.exists() && fs::read(dest.join("default.txt"))? == b"default.txt",
                "default move differs",
            )
        })?;
        check(
            "mixed move preserves same-folder members and uses optimized feedback",
            || {
                let outside = source_dir.join("mixed.txt");
                let inside = dest.join("noop.txt");
                fs::write(&outside, b"mixed move")?;
                let data = ops::data_object(&[inside.clone(), outside.clone()])?;
                drop_at(
                    &target,
                    &data,
                    background(hwnd),
                    policy::SHIFT,
                    policy::MOVE,
                )?;
                assert_that(
                    fs::read(&inside)? == b"no-op"
                        && !outside.exists()
                        && fs::read(dest.join("mixed.txt"))? == b"mixed move",
                    "mixed move changed a no-op member",
                )
            },
        )?;
        check("file-row drop uses current folder", || {
            let path = source_dir.join("copy.txt");
            let point = folder(hwnd, "noop.txt")?;
            drop_at(
                &target,
                &ops::data_object(std::slice::from_ref(&path))?,
                point,
                policy::CTRL,
                policy::COPY,
            )?;
            assert_that(
                fs::read(dest.join("copy.txt"))? == b"copy.txt",
                "file row used wrong destination",
            )
        })?;
        check(
            "drop on tab uses that tab's folder and selects result",
            || {
                tab_action(hwnd, TabHit::Add);
                navigate_to(hwnd, Location::folder(&child.to_string_lossy()), None, true);
                tab_action(hwnd, TabHit::Tab(0));
                paint_now(hwnd);
                let rect = with_app(|app| app.frame.tabs.geometry.tabs[1]).ok_or("tab missing")?;
                let path = source_dir.join("tab.txt");
                drop_at(
                    &target,
                    &ops::data_object(std::slice::from_ref(&path))?,
                    screen(hwnd, (rect.0 + 40 - CONTENT_X, 20)),
                    policy::CTRL,
                    policy::COPY,
                )?;
                assert_that(
                    fs::read(child.join("tab.txt"))? == b"tab.txt",
                    "tab copy missing",
                )?;
                assert_that(
                    with_app(|app| app.tabs[1].view.selected_paths() == [child.join("tab.txt")])
                        .unwrap_or(false),
                    "inactive tab result not selected",
                )
            },
        )?;
        check(
            "selected-row press preserves multiple selection until ordinary release",
            || {
                refresh_after(hwnd, &[]);
                with_app(|app| {
                    let n = app.view().listing.len();
                    app.view_mut().selection.all(n);
                });
                let count = selection_snapshot().ok_or("no view")?.0.len();
                let p = folder(hwnd, "noop.txt")?;
                let p = reforge_win::drag::client_point(hwnd, POINT { x: p.x, y: p.y });
                assert_that(
                    press(hwnd, p.x, p.y, false),
                    "selected-row press was not deferred",
                )?;
                assert_that(
                    selection_snapshot().ok_or("no view")?.0.len() == count,
                    "press collapsed multi-selection",
                )?;
                release(hwnd);
                assert_that(
                    selection_snapshot().ok_or("no view")?.0.len() == 1,
                    "plain release did not select one",
                )
            },
        )?;
        check(
            "shell drag image accepts live cached icons and names",
            || {
                paint_now(hwnd);
                let data = ops::data_object(&[source_dir.join("copy.txt")])?;
                attach_image(&data, (320 - CONTENT_X, crate::view::ROWS_TOP + 10));
                // The helper adds a private DragImageBits format to the shell data object.
                dragdrop::assert_drag_image(&data)?;
                Ok(())
            },
        )?;
        check(
            "cached navigation folder hit testing without external writes",
            || {
                let candidate = with_app(|app| {
                    (142..app.layout.bottom).step_by(32).find_map(|y| {
                        match app.frame.nav_target(70, y + 10) {
                            Some(Location::Folder(dir))
                                if !dir.starts_with("::") && !dir.starts_with("shell:") =>
                            {
                                Some((y + 10, PathBuf::from(dir)))
                            }
                            _ => None,
                        }
                    })
                })
                .flatten()
                .ok_or("navigation rows not ready")?;
                let site = WindowSite(hwnd);
                assert_that(
                    site.destination(screen(hwnd, (70 - CONTENT_X, candidate.0)), false)
                        == Some(candidate.1),
                    "navigation folder target differs",
                )?;
                site.highlight(false);
                Ok(())
            },
        )?;
        check("DragLeave clears target outline", || {
            let data = ops::data_object(&[source_dir.join("copy.txt")])?;
            let mut effect = dragdrop::ALL_EFFECTS;
            // SAFETY: same quiet target and scratch data, writable local effect.
            unsafe {
                target.DragEnter(
                    &data,
                    MODIFIERKEYS_FLAGS(policy::LEFT | policy::CTRL),
                    folder(hwnd, "inbox")?,
                    &mut effect,
                )?;
                target.DragLeave()?;
            }
            assert_that(
                DRAG.with(|s| !s.borrow().highlight && s.borrow().candidate.is_none()),
                "outline retained",
            )
        })?;
        Ok(())
    })();
    drop(target);
    // SAFETY: destroys only our own hidden test window on the current thread.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    result?;
    println!("all drag checks passed; real mouse drag NOT tested");
    Ok(())
}
