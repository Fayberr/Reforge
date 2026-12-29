//! `--undo-selftest <scratch>`: every operation Explorer can undo is done through the real file
//! operation layer on scratch files and then undone with the same code Ctrl+Z uses. Only files
//! inside a fresh folder under the scratch directory are touched. The Recycle Bin gets one item
//! (a deleted file) which the test restores itself.

use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use reforge_shell::{ops::FileOps, undo};

use crate::window;

type R<T> = Result<T, Box<dyn std::error::Error>>;

fn require(cond: bool, msg: &str) -> R<()> {
    if cond { Ok(()) } else { Err(msg.into()) }
}

fn undo_one() -> R<reforge_shell::undo::Undone> {
    let hwnd = windows::Win32::Foundation::HWND::default();
    undo::undo_last_for_selftest(hwnd)?.ok_or_else(|| "nothing to undo".into())
}

fn redo_one() -> R<reforge_shell::undo::Undone> {
    let hwnd = windows::Win32::Foundation::HWND::default();
    undo::redo_last_for_selftest(hwnd)?.ok_or_else(|| "nothing to redo".into())
}

pub fn run(scratch: &Path) -> R<()> {
    let root = std::path::absolute(scratch)?.join(format!(
        "undo-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    let _scratch = crate::polish_test::Scratch::create(root.clone())?;
    let sub = root.join("sub");
    fs::create_dir(&sub)?;
    let a = root.join("a.txt");
    fs::write(&a, b"content of a")?;
    let hwnd = window::test_window(&root.to_string_lossy())?;
    let result: R<()> = (|| {
        let ops = FileOps::quiet_for_selftest(hwnd);
        undo::clear();
        require(
            undo::undo_last_for_selftest(hwnd)?.is_none(),
            "an empty journal must undo nothing",
        )?;
        require(
            undo::redo_last_for_selftest(hwnd)?.is_none(),
            "an empty journal must redo nothing",
        )?;

        // Rename.
        let b = ops.rename_item(&a, "b.txt")?;
        require(b.exists() && !a.exists(), "rename did not happen")?;
        let done = undo_one()?;
        require(
            done.what == "rename" && a.exists() && !b.exists(),
            "undo rename failed",
        )?;
        let redone = redo_one()?;
        require(
            redone.what == "rename" && b.exists() && !a.exists(),
            "redo rename failed",
        )?;
        undo_one()?;
        require(a.exists() && !b.exists(), "second undo rename failed")?;
        println!("PASS undo/redo rename");

        // Move.
        let moved = ops.move_items(std::slice::from_ref(&a), &sub)?;
        require(
            moved.len() == 1 && sub.join("a.txt").exists() && !a.exists(),
            "move did not happen",
        )?;
        let done = undo_one()?;
        require(
            done.what == "move" && a.exists() && !sub.join("a.txt").exists(),
            "undo move failed",
        )?;
        require(
            fs::read(&a)? == b"content of a",
            "the moved back file changed",
        )?;
        let redone = redo_one()?;
        require(
            redone.what == "move" && sub.join("a.txt").exists() && !a.exists(),
            "redo move failed",
        )?;
        undo_one()?;
        require(
            a.exists() && !sub.join("a.txt").exists(),
            "second undo move failed",
        )?;
        println!("PASS undo/redo move");

        // Move that the shell renames on arrival ("a (2).txt" would need a prompt, so use a name
        // that is free but make the destination name differ through an earlier undo order).
        // Copy.
        let copied = ops.copy_items(std::slice::from_ref(&a), &sub)?;
        require(
            copied.len() == 1 && copied[0].exists(),
            "copy did not happen",
        )?;
        let done = undo_one()?;
        require(
            done.what == "copy" && !copied[0].exists() && a.exists(),
            "undo copy failed",
        )?;
        let redone = redo_one()?;
        require(
            redone.what == "copy" && copied[0].exists() && a.exists(),
            "redo copy failed",
        )?;
        undo_one()?;
        require(!copied[0].exists() && a.exists(), "second undo copy failed")?;
        println!("PASS undo/redo copy (the original stays)");

        // New folder.
        let folder = ops.new_folder(&root)?;
        require(folder.is_dir(), "new folder did not happen")?;
        let done = undo_one()?;
        require(
            done.what == "new folder" && !folder.exists(),
            "undo new folder failed",
        )?;
        let redone = redo_one()?;
        require(
            redone.what == "new folder" && folder.is_dir(),
            "redo new folder failed",
        )?;
        undo_one()?;
        require(!folder.exists(), "second undo new folder failed")?;
        println!("PASS undo/redo new folder");

        // Delete to the Recycle Bin, then restore with the Recycle Bin's own command.
        let recycled = ops.delete_items(std::slice::from_ref(&a), false)?;
        require(
            recycled.len() == 1 && !a.exists(),
            "delete to the Recycle Bin did not happen",
        )?;
        let done = undo_one()?;
        require(
            done.what == "delete" && a.exists() && done.paths == vec![a.clone()],
            "undo delete failed",
        )?;
        require(
            fs::read(&a)? == b"content of a",
            "the restored file has other content",
        )?;
        require(
            !undo::can_redo() && undo::redo_last_for_selftest(hwnd)?.is_none(),
            "delete must not be auto-redoable",
        )?;
        println!("PASS undo delete (restored from the Recycle Bin, not auto-redoable)");

        // Several operations come back in reverse order and redo in forward order.
        let b = ops.rename_item(&a, "first.txt")?;
        let c = ops.rename_item(&b, "second.txt")?;
        require(undo::depth() == 2, "two renames must be two entries")?;
        undo_one()?;
        require(
            b.exists() && !c.exists(),
            "the newest rename comes back first",
        )?;
        undo_one()?;
        require(a.exists() && !b.exists(), "then the older one")?;
        require(undo::redo_depth() == 2, "two undone renames can be redone")?;
        redo_one()?;
        require(
            b.exists() && !c.exists(),
            "redo reapplies older rename first",
        )?;
        redo_one()?;
        require(c.exists() && !b.exists(), "then newer rename")?;
        undo_one()?;
        undo_one()?;
        require(a.exists() && !b.exists() && !c.exists(), "undo restored a")?;
        println!("PASS undo/redo order");

        // The same through the keyboard: Ctrl+Z and Ctrl+Y in the window.
        let renamed = ops.rename_item(&a, "by-key.txt")?;
        window::test_paint(hwnd);
        reforge_win::frame::test_key(hwnd, b'Z' as u16, true, false)?;
        require(
            a.exists() && !renamed.exists() && undo::depth() == 0 && undo::can_redo(),
            "Ctrl+Z in the window did not undo the rename",
        )?;
        reforge_win::frame::test_key(hwnd, b'Y' as u16, true, false)?;
        require(
            renamed.exists() && !a.exists() && undo::depth() == 1 && !undo::can_redo(),
            "Ctrl+Y in the window did not redo the rename",
        )?;
        reforge_win::frame::test_key(hwnd, b'Z' as u16, true, false)?;
        require(
            a.exists() && !renamed.exists() && undo::depth() == 0,
            "second Ctrl+Z in the window did not undo the redone rename",
        )?;
        println!("PASS Ctrl+Z and Ctrl+Y in the window undo and redo the last operation");

        // A permanent delete is not journalled.
        let before = undo::depth();
        ops.delete_items(std::slice::from_ref(&a), true)?;
        require(
            undo::depth() == before,
            "a permanent delete has nothing to undo",
        )?;
        println!("PASS a permanent delete is not journalled");
        Ok(())
    })();
    window::test_close(hwnd);
    result
}
