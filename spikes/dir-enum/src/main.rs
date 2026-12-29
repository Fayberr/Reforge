//! Experiment: how fast can a big folder be read and name-sorted?
//!
//! Usage (Windows only):
//!   dir-enum create <dir> <count>   make <count> empty files with mixed names
//!   dir-enum bench <dir>            time the ways of reading, then sorting, the folder
//!   dir-enum delete <dir>           remove the fixture folder again
//!
//! Sorting uses `StrCmpLogicalW`, the natural-number comparison Explorer uses for names, with
//! folders first. The parallel sort uses the same comparison, so the result is identical.
//!
//! Throw-away spike: relaxes the workspace's unsafe rules. Real code must not.
#![allow(clippy::undocumented_unsafe_blocks, unsafe_op_in_unsafe_fn)]

#[cfg(not(windows))]
fn main() {
    eprintln!("dir-enum runs on Windows only");
}

#[cfg(windows)]
fn main() {
    if let Err(e) = app::run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod app {
    use rayon::prelude::*;
    use std::{fs, path::Path, time::Instant};
    use windows::{
        Win32::{
            Foundation::{CloseHandle, HANDLE, HWND, LPARAM},
            Storage::FileSystem::*,
            System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
            UI::Shell::{
                Common::{ITEMIDLIST, STRRET},
                IEnumIDList, IShellFolder, SHCONTF_FOLDERS, SHCONTF_INCLUDEHIDDEN,
                SHCONTF_NONFOLDERS, SHGDN_FORPARSING, SHGDN_INFOLDER, SHGDNF, SHGetDesktopFolder,
                StrCmpLogicalW, StrRetToBufW,
            },
        },
        core::PCWSTR,
    };

    type R<T> = Result<T, Box<dyn std::error::Error>>;

    #[derive(Clone, Copy)]
    #[allow(dead_code)]
    struct E {
        off: u32,
        len: u32,
        attrs: u32,
        size: u64,
        mtime: u64,
    }

    #[derive(Default)]
    struct Listing {
        /// All names back to back, each followed by a NUL so `StrCmpLogicalW` can read it in place.
        arena: Vec<u16>,
        entries: Vec<E>,
    }

    impl Listing {
        fn push(&mut self, name: &[u16], attrs: u32, size: u64, mtime: u64) {
            let off = self.arena.len() as u32;
            self.arena.extend_from_slice(name);
            self.arena.push(0);
            self.entries.push(E {
                off,
                len: name.len() as u32,
                attrs,
                size,
                mtime,
            });
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    // ---- reading: three ways -------------------------------------------------------------

    /// What a plain Rust program does.
    fn read_std(dir: &str) -> R<Listing> {
        let mut l = Listing::default();
        for e in fs::read_dir(dir)? {
            let e = e?;
            let m = e.metadata()?;
            let name: Vec<u16> = e.file_name().to_string_lossy().encode_utf16().collect();
            let attrs = if m.is_dir() { 0x10 } else { 0x20 };
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            l.push(&name, attrs, m.len(), mtime);
        }
        Ok(l)
    }

    /// FindFirstFileEx without the short-name lookup, with the large fetch buffer.
    unsafe fn read_find(dir: &str) -> R<Listing> {
        let mut l = Listing::default();
        let pattern = wide(&format!("{dir}\\*"));
        let mut fd = WIN32_FIND_DATAW::default();
        let h = FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            &mut fd as *mut _ as *mut _,
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )?;
        loop {
            let n = fd.cFileName.iter().position(|&c| c == 0).unwrap_or(260);
            let name = &fd.cFileName[..n];
            if name != [b'.' as u16] && name != [b'.' as u16, b'.' as u16] {
                let size = (fd.nFileSizeHigh as u64) << 32 | fd.nFileSizeLow as u64;
                let mt = (fd.ftLastWriteTime.dwHighDateTime as u64) << 32
                    | fd.ftLastWriteTime.dwLowDateTime as u64;
                l.push(name, fd.dwFileAttributes, size, mt);
            }
            if FindNextFileW(h, &mut fd).is_err() {
                break;
            }
        }
        let _ = FindClose(h);
        Ok(l)
    }

    /// Ask the file system for many entries per call with one big buffer.
    unsafe fn read_bulk(dir: &str, buf_bytes: usize) -> R<Listing> {
        let path = wide(dir);
        let h: HANDLE = CreateFileW(
            PCWSTR(path.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )?;
        let mut buf = vec![0u8; buf_bytes];
        let mut l = Listing::default();
        let mut class = FileFullDirectoryRestartInfo;
        loop {
            if GetFileInformationByHandleEx(h, class, buf.as_mut_ptr() as *mut _, buf.len() as u32)
                .is_err()
            {
                break; // ERROR_NO_MORE_FILES
            }
            class = FileFullDirectoryInfo;
            let mut p = buf.as_ptr();
            loop {
                let info = &*(p as *const FILE_FULL_DIR_INFO);
                let n = info.FileNameLength as usize / 2;
                let name = std::slice::from_raw_parts(info.FileName.as_ptr(), n);
                if name != [b'.' as u16] && name != [b'.' as u16, b'.' as u16] {
                    l.push(
                        name,
                        info.FileAttributes,
                        info.EndOfFile as u64,
                        info.LastWriteTime as u64,
                    );
                }
                if info.NextEntryOffset == 0 {
                    break;
                }
                p = p.add(info.NextEntryOffset as usize);
            }
        }
        let _ = CloseHandle(h);
        Ok(l)
    }

    // ---- sorting -------------------------------------------------------------------------

    fn cmp_entries(arena: &[u16], a: &E, b: &E) -> std::cmp::Ordering {
        // folders first, then natural name order
        let (da, db) = (a.attrs & 0x10 != 0, b.attrs & 0x10 != 0);
        if da != db {
            return db.cmp(&da);
        }
        let r = unsafe {
            StrCmpLogicalW(
                PCWSTR(arena.as_ptr().add(a.off as usize)),
                PCWSTR(arena.as_ptr().add(b.off as usize)),
            )
        };
        r.cmp(&0)
    }

    fn sort_seq(l: &mut Listing) {
        let arena = &l.arena;
        l.entries.sort_by(|a, b| cmp_entries(arena, a, b));
    }

    fn sort_par(l: &mut Listing) {
        let arena = &l.arena;
        l.entries.par_sort_by(|a, b| cmp_entries(arena, a, b));
    }

    fn names(l: &Listing) -> Vec<&[u16]> {
        l.entries
            .iter()
            .map(|e| &l.arena[e.off as usize..(e.off + e.len) as usize])
            .collect()
    }

    /// What stock Explorer's data path does without any window: enumerate the folder through the
    /// shell namespace and sort the items with the shell's own comparison.
    unsafe fn shell_baseline(dir: &str) -> R<(f64, f64, usize)> {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let desktop: IShellFolder = SHGetDesktopFolder()?;
        let path = wide(dir);
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        desktop.ParseDisplayName(
            HWND::default(),
            None,
            PCWSTR(path.as_ptr()),
            None,
            &mut pidl,
            std::ptr::null_mut(),
        )?;
        let folder: IShellFolder = desktop.BindToObject(pidl, None)?;
        let t = Instant::now();
        let mut en: Option<IEnumIDList> = None;
        let flags = (SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0 | SHCONTF_INCLUDEHIDDEN.0) as u32;
        folder.EnumObjects(HWND::default(), flags, &mut en).ok()?;
        let en = en.ok_or("no enumerator")?;
        let mut items: Vec<*mut ITEMIDLIST> = Vec::new();
        loop {
            let mut batch = [std::ptr::null_mut::<ITEMIDLIST>(); 1024];
            let mut fetched = 0u32;
            let _ = en.Next(&mut batch, Some(&mut fetched));
            if fetched == 0 {
                break;
            }
            items.extend_from_slice(&batch[..fetched as usize]);
        }
        let enum_ms = t.elapsed().as_secs_f64() * 1000.0;
        let t = Instant::now();
        items.sort_by(|a, b| {
            let hr = folder.CompareIDs(LPARAM(0), *a, *b);
            ((hr.0 & 0xffff) as i16).cmp(&0)
        });
        let sort_ms = t.elapsed().as_secs_f64() * 1000.0;
        Ok((enum_ms, sort_ms, items.len()))
    }

    /// Do the shell's sort and ours give exactly the same order of names?
    unsafe fn verify_order(dir: &str) -> R<()> {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let desktop: IShellFolder = SHGetDesktopFolder()?;
        let path = wide(dir);
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        desktop.ParseDisplayName(
            HWND::default(),
            None,
            PCWSTR(path.as_ptr()),
            None,
            &mut pidl,
            std::ptr::null_mut(),
        )?;
        let folder: IShellFolder = desktop.BindToObject(pidl, None)?;
        let mut en: Option<IEnumIDList> = None;
        let flags = (SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0 | SHCONTF_INCLUDEHIDDEN.0) as u32;
        folder.EnumObjects(HWND::default(), flags, &mut en).ok()?;
        let en = en.ok_or("no enumerator")?;
        let mut items: Vec<*mut ITEMIDLIST> = Vec::new();
        loop {
            let mut batch = [std::ptr::null_mut::<ITEMIDLIST>(); 1024];
            let mut fetched = 0u32;
            let _ = en.Next(&mut batch, Some(&mut fetched));
            if fetched == 0 {
                break;
            }
            items.extend_from_slice(&batch[..fetched as usize]);
        }
        items.sort_by(|a, b| ((folder.CompareIDs(LPARAM(0), *a, *b).0 & 0xffff) as i16).cmp(&0));
        let mut shell_names: Vec<String> = Vec::with_capacity(items.len());
        for it in &items {
            let mut sr = STRRET::default();
            folder.GetDisplayNameOf(*it, SHGDNF(SHGDN_FORPARSING.0 | SHGDN_INFOLDER.0), &mut sr)?;
            let mut buf = [0u16; 520];
            StrRetToBufW(&mut sr, Some(*it), &mut buf)?;
            let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            shell_names.push(String::from_utf16_lossy(&buf[..n]));
        }
        let mut ours = read_bulk(dir, 1 << 20)?;
        sort_par(&mut ours);
        let our_names: Vec<String> = names(&ours)
            .iter()
            .map(|n| String::from_utf16_lossy(n))
            .collect();
        println!(
            "shell order: {} names, ours: {} names",
            shell_names.len(),
            our_names.len()
        );
        let first_diff = shell_names.iter().zip(&our_names).position(|(a, b)| a != b);
        match first_diff {
            None => println!("ORDER IDENTICAL for all {} items", shell_names.len()),
            Some(i) => {
                let n = shell_names
                    .iter()
                    .zip(&our_names)
                    .filter(|(a, b)| a != b)
                    .count();
                println!("ORDER DIFFERS: {n} positions differ, first at {i}");
                for k in i.saturating_sub(2)..(i + 6).min(shell_names.len()) {
                    println!("   #{k}: shell {:24} ours {}", shell_names[k], our_names[k]);
                }
            }
        }
        Ok(())
    }

    // ---- driver --------------------------------------------------------------------------

    fn median(mut v: Vec<f64>) -> f64 {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[v.len() / 2]
    }

    fn time<T>(runs: usize, mut f: impl FnMut() -> R<T>) -> R<(f64, T)> {
        let mut ms = Vec::new();
        let mut last = None;
        for _ in 0..runs {
            let t = Instant::now();
            let r = f()?;
            ms.push(t.elapsed().as_secs_f64() * 1000.0);
            last = Some(r);
        }
        Ok((median(ms), last.unwrap()))
    }

    fn create(dir: &str, count: usize) -> R<()> {
        fs::create_dir_all(dir)?;
        let words = [
            "Backups",
            "Learning",
            "Playground",
            "report",
            "IMG",
            "Vortex",
            "swr-wt",
            "Tools",
        ];
        let exts = ["txt", "ps1", "md", "rs", "png", "docx"];
        let t = Instant::now();
        (0..count)
            .into_par_iter()
            .try_for_each(|i| -> std::io::Result<()> {
                let name = format!("{}{}.{}", words[i % 8], (i * 7919) % 100_003, exts[i % 6]);
                let p = Path::new(dir).join(name);
                fs::File::create(p)?;
                Ok(())
            })?;
        for d in 0..20 {
            fs::create_dir_all(Path::new(dir).join(format!("folder {}", d * 3)))?;
        }
        println!(
            "created {count} files and 20 folders in {dir} in {:.1} s",
            t.elapsed().as_secs_f64()
        );
        Ok(())
    }

    pub fn run() -> R<()> {
        let args: Vec<String> = std::env::args().collect();
        let cmd = args.get(1).map(String::as_str).unwrap_or("");
        let dir = args
            .get(2)
            .ok_or("usage: dir-enum <create|bench|delete> <dir> [count]")?
            .clone();
        match cmd {
            "create" => create(
                &dir,
                args.get(3).and_then(|s| s.parse().ok()).unwrap_or(100_000),
            ),
            "shell" => unsafe {
                for run in 1..=3 {
                    let (e, so, n) = shell_baseline(&dir)?;
                    println!(
                        "shell run {run}: {n} items, enumerate {e:.1} ms, sort by name (CompareIDs) {so:.1} ms, total {:.1} ms",
                        e + so
                    );
                }
                Ok(())
            },
            "verify" => unsafe { verify_order(&dir) },
            "delete" => {
                fs::remove_dir_all(&dir)?;
                println!("deleted {dir}");
                Ok(())
            }
            "bench" => unsafe {
                println!(
                    "threads available to rayon: {}",
                    rayon::current_num_threads()
                );
                let runs = 7;
                // warm the file system cache once so every variant sees the same state
                let _ = read_find(&dir)?;
                println!("\n-- reading (median of {runs} runs, warm cache) --");
                let (t_std, l_std) = time(runs, || read_std(&dir))?;
                println!(
                    "  std::fs::read_dir + metadata        {t_std:8.1} ms  ({} entries)",
                    l_std.entries.len()
                );
                let (t_find, _) = time(runs, || read_find(&dir))?;
                println!("  FindFirstFileEx (basic, large fetch) {t_find:8.1} ms");
                for kb in [64usize, 1024, 4096] {
                    let (t, l) = time(runs, || read_bulk(&dir, kb * 1024))?;
                    println!(
                        "  bulk GetFileInformationByHandleEx {kb:4} KB {t:6.1} ms  ({} entries)",
                        l.entries.len()
                    );
                }
                println!("\n-- sorting by name, folders first (median of {runs} runs) --");
                let base = read_bulk(&dir, 1 << 20)?;
                let (t_seq, sorted_seq) = time(runs, || {
                    let mut l = Listing {
                        arena: base.arena.clone(),
                        entries: base.entries.clone(),
                    };
                    sort_seq(&mut l);
                    Ok(l)
                })?;
                println!("  StrCmpLogicalW, one thread          {t_seq:8.1} ms");
                let (t_par, sorted_par) = time(runs, || {
                    let mut l = Listing {
                        arena: base.arena.clone(),
                        entries: base.entries.clone(),
                    };
                    sort_par(&mut l);
                    Ok(l)
                })?;
                println!("  StrCmpLogicalW, all threads         {t_par:8.1} ms");
                let same = names(&sorted_seq) == names(&sorted_par);
                println!("  same order from both sorts: {same}");
                println!("\n-- whole open (read + sort) --");
                println!(
                    "  plain Rust, one thread sort         {:8.1} ms",
                    t_std + t_seq
                );
                println!("  bulk read + parallel sort           {:8.1} ms", {
                    let (t, _) = time(runs, || read_bulk(&dir, 1 << 20))?;
                    t + t_par
                });
                Ok(())
            },
            _ => Err("usage: dir-enum <create|bench|delete> <dir> [count]".into()),
        }
    }
}
