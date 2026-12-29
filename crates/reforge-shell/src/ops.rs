//! File operations and clipboard data owned by the Windows shell.
//! Call on an OLE-initialized STA thread. Normal operations keep Windows UI enabled.
use std::{
    marker::PhantomData,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
};
use windows::{
    Win32::{
        Foundation::{CLIPBRD_E_CANT_OPEN, E_ABORT, E_FAIL, E_INVALIDARG, GlobalFree, HWND},
        Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY,
        System::{
            Com::*,
            DataExchange::{GetClipboardSequenceNumber, RegisterClipboardFormatW},
            Memory::*,
            Ole::*,
        },
        UI::Shell::*,
    },
    core::{Error, HRESULT, PCWSTR, Ref, Result, implement, w},
};

#[path = "namespace_ops.rs"]
mod namespace_ops;

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Balances this thread's OLE initialization and keeps clipboard objects alive through the loop.
/// Deliberately neither Send nor Sync: OLE apartments belong to their creating thread.
pub struct Apartment(PhantomData<Rc<()>>);
impl Apartment {
    pub fn new() -> Result<Self> {
        // SAFETY: initializes OLE on the calling thread, balanced in Drop on that same thread.
        unsafe {
            OleInitialize(None)?;
        }
        Ok(Self(PhantomData))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: balances the successful initialization in new, on the same thread.
        unsafe {
            OleUninitialize();
        }
    }
}

/// True when `path` lives directly in `dir` (Windows paths compare without regard to case).
fn is_directly_in(path: &Path, dir: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    path.parent()
        .is_some_and(|parent| norm(parent) == norm(dir))
}
pub(crate) fn item(path: &Path) -> Result<IShellItem> {
    reforge_win::namespace::shell_item_from_path(path)
}

pub(crate) fn item_path(item: &IShellItem) -> Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    // SAFETY: COM returns an allocated, NUL-terminated name owned by the caller.
    unsafe {
        let name = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = PathBuf::from(std::ffi::OsString::from_wide(name.as_wide()));
        CoTaskMemFree(Some(name.0.cast()));
        Ok(path)
    }
}

#[derive(Default)]
struct Outcome {
    paths: Vec<PathBuf>,
    error: Option<HRESULT>,
}
#[implement(IFileOperationProgressSink)]
struct Progress(Arc<Mutex<Outcome>>);
impl Progress_Impl {
    fn record(&self, hr: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        let mut outcome = self.0.lock().map_err(|_| Error::from(E_FAIL))?;
        if hr.is_err() {
            outcome.error = Some(hr);
        }
        if hr.is_ok()
            && let Some(new) = new.as_ref()
            && let Ok(path) = item_path(new)
        {
            outcome.paths.push(path);
        }
        Ok(())
    }
}

#[allow(non_snake_case, unused_variables)]
impl IFileOperationProgressSink_Impl for Progress_Impl {
    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, hrresult: HRESULT) -> Result<()> {
        self.record(hrresult, Ref::<IShellItem>::default())
    }
    fn PreRenameItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        psznewname: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        psznewname: &PCWSTR,
        hrrename: HRESULT,
        psinewlycreated: Ref<IShellItem>,
    ) -> Result<()> {
        self.record(hrrename, psinewlycreated)
    }
    fn PreMoveItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        psidestinationfolder: Ref<IShellItem>,
        psznewname: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        psidestinationfolder: Ref<IShellItem>,
        psznewname: &PCWSTR,
        hrmove: HRESULT,
        psinewlycreated: Ref<IShellItem>,
    ) -> Result<()> {
        self.record(hrmove, psinewlycreated)
    }
    fn PreCopyItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        psidestinationfolder: Ref<IShellItem>,
        psznewname: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        psidestinationfolder: Ref<IShellItem>,
        psznewname: &PCWSTR,
        hrcopy: HRESULT,
        psinewlycreated: Ref<IShellItem>,
    ) -> Result<()> {
        self.record(hrcopy, psinewlycreated)
    }
    fn PreDeleteItem(&self, dwflags: u32, psiitem: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        hrdelete: HRESULT,
        psinewlycreated: Ref<IShellItem>,
    ) -> Result<()> {
        self.record(hrdelete, psinewlycreated)
    }
    fn PreNewItem(
        &self,
        dwflags: u32,
        psidestinationfolder: Ref<IShellItem>,
        psznewname: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        dwflags: u32,
        psidestinationfolder: Ref<IShellItem>,
        psznewname: &PCWSTR,
        psztemplatename: &PCWSTR,
        dwfileattributes: u32,
        hrnew: HRESULT,
        psinewitem: Ref<IShellItem>,
    ) -> Result<()> {
        self.record(hrnew, psinewitem)
    }
    fn UpdateProgress(&self, iworktotal: u32, iworksofar: u32) -> Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> Result<()> {
        Ok(())
    }
}

/// Owner and UI policy for one shell operation. Quiet policy is private to the scratch selftest.
#[derive(Clone, Copy)]
pub struct FileOps {
    owner: HWND,
    quiet: bool,
    /// Write successful operations to the undo journal (`crate::undo`).
    journal: bool,
}
impl FileOps {
    pub fn new(owner: HWND) -> Self {
        Self {
            owner,
            quiet: false,
            journal: true,
        }
    }
    pub fn for_diagnostics(owner: HWND) -> Self {
        Self {
            owner,
            quiet: true,
            journal: true,
        }
    }
    /// Operations that are themselves an undo: they must not be journalled again.
    pub(crate) fn unrecorded(owner: HWND, quiet: bool) -> Self {
        Self {
            owner,
            quiet,
            journal: false,
        }
    }

    fn operation(&self, permanent: bool) -> Result<(IFileOperation, Arc<Mutex<Outcome>>)> {
        self.operation_with(permanent, false)
    }
    /// `rename_on_collision` gives an item a new name when its target name is taken, which is
    /// what Explorer does when files are pasted into the folder they are already in.
    fn operation_with(
        &self,
        permanent: bool,
        rename_on_collision: bool,
    ) -> Result<(IFileOperation, Arc<Mutex<Outcome>>)> {
        let outcome = Arc::new(Mutex::new(Outcome::default()));
        let sink: IFileOperationProgressSink = Progress(outcome.clone()).into();
        let mut flags = FOF_NOCONFIRMMKDIR;
        if rename_on_collision {
            flags |= FOF_RENAMEONCOLLISION;
        }
        if permanent && !self.quiet {
            flags |= FOF_WANTNUKEWARNING;
        }
        if !permanent {
            flags |= FOF_ALLOWUNDO | FOFX_ADDUNDORECORD | FOFX_RECYCLEONDELETE;
        }
        if self.quiet {
            flags |= FOF_NO_UI | FOFX_EARLYFAILURE;
        }
        // SAFETY: shell COM class in this STA; owner belongs to the calling UI thread (or is null
        // for the quiet test). COM retains the sink until the operation is released.
        unsafe {
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
            op.SetOwnerWindow(self.owner)
                .inspect_err(|e| eprintln!("SetOwnerWindow {:?}: {e}", self.owner))?;
            op.SetOperationFlags(flags)
                .inspect_err(|e| eprintln!("SetOperationFlags {flags:?}: {e}"))?;
            op.Advise(&sink)?;
            Ok((op, outcome))
        }
    }
    fn finish(&self, op: IFileOperation, outcome: Arc<Mutex<Outcome>>) -> Result<Vec<PathBuf>> {
        // SAFETY: all queued shell items and the sink are retained by op for the synchronous run.
        unsafe {
            if let Err(error) = op.PerformOperations() {
                // The native confirmation dialog reports COPYENGINE_E_USER_CANCELLED. Treat
                // this as cancellation rather than showing an error after the user chose No.
                if matches!(error.code().0 as u32, 0x80270000 | 0x80270001 | 0x800704c7) {
                    return Err(E_ABORT.into());
                }
                return Err(error);
            }
            if op.GetAnyOperationsAborted()?.as_bool() {
                return Err(E_ABORT.into());
            }
        }
        let mut result = outcome.lock().map_err(|_| Error::from(E_FAIL))?;
        if let Some(hr) = result.error {
            return Err(hr.into());
        }
        Ok(std::mem::take(&mut result.paths))
    }
    fn transfer(&self, paths: &[PathBuf], dest: &Path, cut: bool) -> Result<Vec<PathBuf>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let destination = item(dest)?;
        let destination_path = item_path(&destination)?;
        // Moving an item into the folder it is already in does nothing in Explorer.
        let paths: Vec<&PathBuf> = paths
            .iter()
            .filter(|p| !(cut && is_directly_in(p, &destination_path)))
            .collect();
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        // Copying into the folder an item is already in names the copy "<name> - Kopie"
        // instead of raising a conflict dialog, so those items get their own operation.
        let (same_folder, elsewhere): (Vec<&PathBuf>, Vec<&PathBuf>) = if cut {
            (Vec::new(), paths.clone())
        } else {
            paths
                .iter()
                .partition(|p| is_directly_in(p, &destination_path))
        };
        let mut arrived: Vec<PathBuf> = Vec::new();
        let mut copy_pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
        for (group, rename) in [(&elsewhere, false), (&same_folder, true)] {
            if group.is_empty() {
                continue;
            }
            // Resolve every source before queuing any operation.
            let sources = group.iter().map(|p| item(p)).collect::<Result<Vec<_>>>()?;
            let (op, outcome) = self.operation_with(false, rename)?;
            for source in sources {
                // SAFETY: COM objects are live and op retains queued arguments; null names preserve names.
                unsafe {
                    if cut {
                        op.MoveItem(&source, &destination, PCWSTR::null(), None)?;
                    } else {
                        op.CopyItem(&source, &destination, PCWSTR::null(), None)?;
                    }
                }
            }
            // Recursive copy callbacks also include descendants. The window selects only the
            // operation's destination children, using the actual collision-resolved shell paths.
            let batch: Vec<PathBuf> = self
                .finish(op, outcome)?
                .into_iter()
                .filter(|p| p.parent() == Some(destination_path.as_path()))
                .collect();
            if !cut && batch.len() == group.len() {
                copy_pairs.extend(
                    group
                        .iter()
                        .map(|p| (*p).clone())
                        .zip(batch.iter().cloned()),
                );
            }
            arrived.extend(batch);
        }
        if self.journal && !arrived.is_empty() {
            if !cut {
                let sources = if copy_pairs.len() == arrived.len() {
                    copy_pairs
                } else {
                    Vec::new()
                };
                crate::undo::record(crate::undo::UndoAction::Copy {
                    created: arrived.clone(),
                    sources,
                });
            } else if arrived.len() == paths.len() {
                crate::undo::record(crate::undo::UndoAction::Move {
                    pairs: paths
                        .iter()
                        .map(|p| (*p).clone())
                        .zip(arrived.iter().cloned())
                        .collect(),
                });
            }
        }
        Ok(arrived)
    }
    pub fn copy_items(&self, paths: &[PathBuf], dest: &Path) -> Result<Vec<PathBuf>> {
        self.transfer(paths, dest, false)
    }
    pub fn move_items(&self, paths: &[PathBuf], dest: &Path) -> Result<Vec<PathBuf>> {
        self.transfer(paths, dest, true)
    }
    pub fn delete_items(&self, paths: &[PathBuf], permanent: bool) -> Result<Vec<PathBuf>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let sources = paths.iter().map(|p| item(p)).collect::<Result<Vec<_>>>()?;
        let (op, outcome) = self.operation(permanent)?;
        for source in sources {
            // SAFETY: source is a live shell item, retained by op; no per-item sink is needed.
            unsafe {
                op.DeleteItem(&source, None)?;
            }
        }
        let recycled = self.finish(op, outcome)?;
        if self.journal && !permanent && !recycled.is_empty() {
            crate::undo::record(crate::undo::UndoAction::Delete {
                originals: if recycled.len() == paths.len() {
                    paths.to_vec()
                } else {
                    Vec::new()
                },
                recycled: recycled.clone(),
            });
        }
        Ok(recycled)
    }

    pub fn rename_item(&self, path: &Path, new_name: &str) -> Result<PathBuf> {
        if new_name.is_empty()
            || new_name.contains(['\\', '/', '\0'])
            || [".", ".."].contains(&new_name)
        {
            return Err(E_INVALIDARG.into());
        }
        let source = item(path)?;
        let name = wide(new_name);
        let (op, outcome) = self.operation(false)?;
        // SAFETY: source and NUL-terminated new leaf name are live through the call and retained by op.
        unsafe {
            op.RenameItem(&source, PCWSTR(name.as_ptr()), None)?;
        }
        let renamed: PathBuf = self
            .finish(op, outcome)?
            .into_iter()
            .next()
            .ok_or_else(|| Error::from(E_ABORT))?;
        if self.journal && renamed != path {
            crate::undo::record(crate::undo::UndoAction::Rename {
                from: path.to_path_buf(),
                to: renamed.clone(),
            });
        }
        Ok(renamed)
    }
    pub fn new_folder(&self, dir: &Path) -> Result<PathBuf> {
        let base = new_folder_name()?;
        let name = crate::unique_name(&base, |n| dir.join(n).exists());
        self.create_folder_named(dir, &name)
    }
    pub(crate) fn create_folder_named(&self, dir: &Path, name: &str) -> Result<PathBuf> {
        let name = wide(name);
        let destination = item(dir)?;
        let (op, outcome) = self.operation(false)?;
        // SAFETY: live shell destination and UTF-16 leaf name; shell creates the directory and
        // owns conflict handling if another process wins the race after the collision scan.
        unsafe {
            op.NewItem(
                &destination,
                FILE_ATTRIBUTE_DIRECTORY.0,
                PCWSTR(name.as_ptr()),
                PCWSTR::null(),
                None,
            )?;
        }
        let created: PathBuf = self
            .finish(op, outcome)?
            .into_iter()
            .next()
            .ok_or_else(|| Error::from(E_ABORT))?;
        if self.journal {
            crate::undo::record(crate::undo::UndoAction::NewFolder {
                path: created.clone(),
            });
        }
        Ok(created)
    }
    pub fn clipboard_paste_into(&self, dest: &Path) -> Result<Vec<PathBuf>> {
        // SAFETY: OLE initialized on this thread; the returned object is retained across the run.
        let data = get_clipboard()?;
        // SAFETY: clipboard sequence reads have no preconditions.
        let sequence = unsafe { GetClipboardSequenceNumber() };
        let paths = data_paths(&data).ok();
        let cut = get_effect(&data).unwrap_or(DROPEFFECT_COPY.0) & DROPEFFECT_MOVE.0 != 0;
        let created = if let Some(paths) = &paths {
            self.transfer(paths, dest, cut)?
        } else {
            self.transfer_namespace_data(&data, dest, cut)?
        };
        // Report the completed effect to Explorer. Consume a cut only after every source moved.
        let effect = if cut {
            DROPEFFECT_MOVE.0
        } else {
            DROPEFFECT_COPY.0
        };
        let _ = set_dword(&data, w!("Performed DropEffect"), effect);
        if cut
            && paths
                .as_ref()
                .is_some_and(|paths| paths.iter().all(|p| !p.exists()))
        {
            let _ = set_dword(&data, w!("Paste Succeeded"), effect);
            // Do not clear clipboard content another program supplied while the shell ran.
            // SAFETY: sequence read and OLE clear occur on this initialized UI thread.
            if unsafe { GetClipboardSequenceNumber() } == sequence {
                // SAFETY: this STA owns the unchanged clipboard operation.
                let _ = clipboard_retry(|| unsafe { OleSetClipboard(None) });
            }
        }
        Ok(created)
    }
}

/// Shell's localized default folder name, loaded from its own MUI resource. Resource 16888 is
/// verified by the selftest on the reference Windows build; no translated label is bundled.
pub fn new_folder_name() -> Result<String> {
    let mut buffer = [0u16; 512];
    // SAFETY: indirect resource string is static and buffer has its stated size.
    unsafe {
        SHLoadIndirectString(w!("@shell32.dll,-16888"), &mut buffer, None)?;
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    if end == 0 {
        return Err(E_FAIL.into());
    }
    Ok(String::from_utf16_lossy(&buffer[..end]))
}

pub(crate) struct Pidl(pub *mut Common::ITEMIDLIST);
impl Pidl {
    pub(crate) fn parse(path: &Path) -> Result<Self> {
        let shell_item = item(path)?;
        // SAFETY: obtains an owned absolute PIDL from the live shell item.
        unsafe { Ok(Self(SHGetIDListFromObject(&shell_item)?)) }
    }
}
impl Drop for Pidl {
    fn drop(&mut self) {
        // SAFETY: the PIDL was allocated by the shell and is freed exactly once.
        unsafe {
            CoTaskMemFree(Some(self.0.cast()));
        }
    }
}

pub fn data_object(paths: &[PathBuf]) -> Result<IDataObject> {
    if paths.is_empty() {
        return Err(E_INVALIDARG.into());
    }
    let ids = paths
        .iter()
        .map(|p| Pidl::parse(p))
        .collect::<Result<Vec<_>>>()?;
    let ptrs: Vec<_> = ids.iter().map(|p| p.0.cast_const()).collect();
    // SAFETY: shell copies the live absolute PIDLs into the array; the native data handler
    // supplies CF_HDROP and Shell IDList Array, including installed shell provider formats.
    unsafe {
        let array = SHCreateShellItemArrayFromIDLists(&ptrs)?;
        array.BindToHandler(None, &BHID_DataObject)
    }
}

pub fn clipboard_set(paths: &[PathBuf], cut: bool) -> Result<()> {
    let data = data_object(paths)?;
    set_dword(
        &data,
        w!("Preferred DropEffect"),
        if cut {
            DROPEFFECT_MOVE.0
        } else {
            DROPEFFECT_COPY.0
        },
    )?;
    // SAFETY: OLE initialized; OLE retains data after this call. Render formats before exit so
    // real Explorer can paste even after this process exits.
    unsafe {
        clipboard_retry(|| OleSetClipboard(&data))?;
        clipboard_retry(|| OleFlushClipboard())
    }
}

fn format(id: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: id,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}
fn set_dword(data: &IDataObject, name: PCWSTR, value: u32) -> Result<()> {
    // SAFETY: registered format name is static; a movable, locked allocation holds one DWORD.
    // SetData takes ownership only on success, otherwise ReleaseStgMedium frees it here.
    unsafe {
        let id = RegisterClipboardFormatW(name);
        if id == 0 {
            return Err(Error::from_thread());
        }
        let h = GlobalAlloc(GMEM_MOVEABLE, 4)?;
        let ptr = GlobalLock(h);
        if ptr.is_null() {
            let _ = GlobalFree(Some(h));
            return Err(E_FAIL.into());
        }
        ptr.cast::<u32>().write(value);
        let _ = GlobalUnlock(h);
        let mut medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: h },
            ..Default::default()
        };
        let result = data.SetData(&format(id as u16), &medium, true);
        if result.is_err() {
            ReleaseStgMedium(&mut medium);
        }
        result
    }
}
fn get_effect(data: &IDataObject) -> Result<u32> {
    // SAFETY: GetData returns an owned medium. Validate type and size before reading; release
    // it on every branch, and unlock only a successfully locked allocation.
    unsafe {
        let id = RegisterClipboardFormatW(w!("Preferred DropEffect"));
        let mut medium = clipboard_retry(|| data.GetData(&format(id as u16)))?;
        let result = if medium.tymed == TYMED_HGLOBAL.0 as u32 && GlobalSize(medium.u.hGlobal) >= 4
        {
            let ptr = GlobalLock(medium.u.hGlobal);
            if ptr.is_null() {
                Err(E_FAIL.into())
            } else {
                let effect = ptr.cast::<u32>().read();
                let _ = GlobalUnlock(medium.u.hGlobal);
                Ok(effect)
            }
        } else {
            Err(E_FAIL.into())
        };
        ReleaseStgMedium(&mut medium);
        result
    }
}
fn data_paths(data: &IDataObject) -> Result<Vec<PathBuf>> {
    // OleGetClipboard returns a proxy whose GetData can itself encounter a busy clipboard,
    // even after OleGetClipboard succeeded. Retry the extraction, not just OLE acquisition.
    // SAFETY: shell accepts native CIDA or CF_HDROP and returns a typed, owned array.
    clipboard_retry(|| unsafe {
        let array: IShellItemArray = SHCreateShellItemArrayFromDataObject(data)?;
        (0..array.GetCount()?)
            .map(|i| item_path(&array.GetItemAt(i)?))
            .collect()
    })
}

/// Changes whenever anything on the clipboard changes (cheap, no clipboard access).
pub fn clipboard_sequence() -> u32 {
    // SAFETY: plain query without arguments.
    unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() }
}

/// The files on the clipboard when they were CUT (Ctrl+X): they are dimmed until pasted or cleared.
pub fn clipboard_cut_paths() -> Result<Vec<PathBuf>> {
    // Only a clipboard that is busy is worth asking again. Anything else (no data object, a cut
    // without file paths) is "nothing cut"; the caller remembers that and stops asking until the
    // clipboard changes, instead of calling into the clipboard's owner on every timer tick.
    let data = match get_clipboard() {
        Ok(data) => data,
        Err(e) if e.code() == CLIPBRD_E_CANT_OPEN => return Err(e),
        Err(_) => return Ok(Vec::new()),
    };
    match get_effect(&data) {
        Ok(effect) if effect & DROPEFFECT_MOVE.0 != 0 => match data_paths(&data) {
            Err(e) if e.code() == CLIPBRD_E_CANT_OPEN => Err(e),
            Err(_) => Ok(Vec::new()),
            paths => paths,
        },
        Err(e) if e.code() == CLIPBRD_E_CANT_OPEN => Err(e),
        _ => Ok(Vec::new()),
    }
}

/// Clear a cut, provided the clipboard still contains the payload inspected by the caller.
pub fn clipboard_clear_if_unchanged(sequence: u32) -> Result<bool> {
    clipboard_retry(|| {
        if clipboard_sequence() != sequence {
            return Ok(false);
        }
        // SAFETY: OLE initialized on this thread; a null data object empties the clipboard.
        unsafe { OleSetClipboard(None)? };
        Ok(true)
    })
}

pub fn clipboard_has_files() -> bool {
    // SAFETY: OLE initialized on this thread; data's lifetime spans the query.
    get_clipboard().is_ok_and(|d| {
        reforge_win::namespace::clipboard_supported(&d)
            || data_paths(&d).is_ok_and(|p| !p.is_empty())
    })
}

pub fn copy_items(owner: HWND, paths: &[PathBuf], dest: &Path) -> Result<Vec<PathBuf>> {
    FileOps::new(owner).copy_items(paths, dest)
}
pub fn move_items(owner: HWND, paths: &[PathBuf], dest: &Path) -> Result<Vec<PathBuf>> {
    FileOps::new(owner).move_items(paths, dest)
}
pub fn delete_items(owner: HWND, paths: &[PathBuf], permanent: bool) -> Result<Vec<PathBuf>> {
    FileOps::new(owner).delete_items(paths, permanent)
}
pub fn rename_item(owner: HWND, path: &Path, new_name: &str) -> Result<PathBuf> {
    FileOps::new(owner).rename_item(path, new_name)
}
pub fn new_folder(owner: HWND, dir: &Path) -> Result<PathBuf> {
    FileOps::new(owner).new_folder(dir)
}
pub fn clipboard_paste_into(owner: HWND, dest: &Path) -> Result<Vec<PathBuf>> {
    FileOps::new(owner).clipboard_paste_into(dest)
}

/// Destructive tests affect only a newly created subfolder of scratch and the recycled item
/// returned by that deletion's progress sink. No Recycle Bin enumeration or emptying is done.
pub fn fileops_selftest(scratch: &Path) -> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    let _clipboard_restore = ClipboardGuard::preserve()?;
    fs::create_dir_all(scratch)?;
    if fs::symlink_metadata(scratch)?.file_type().is_symlink() {
        return Err("scratch must not be a link".into());
    }
    let root = scratch.join(format!(
        "run-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    fs::create_dir(&root)?;
    println!("scratch fixture: {}", root.display());
    let ops = FileOps {
        owner: HWND::default(),
        quiet: true,
        journal: true,
    };
    let mut failures = 0;
    let mut check = |label: &str,
                     test: &mut dyn FnMut() -> std::result::Result<
        String,
        Box<dyn std::error::Error>,
    >| {
        match test() {
            Ok(detail) => println!("PASS {label}: {detail}"),
            Err(e) => {
                failures += 1;
                println!("FAIL {label}: {e}");
            }
        }
    };
    let source = root.join("source");
    let copied = root.join("copied");
    let moved = root.join("moved");
    for dir in [&source, &copied, &moved] {
        fs::create_dir(dir)?;
    }
    fs::write(source.join("a.txt"), b"Reforge copy fixture")?;
    fs::create_dir(source.join("tree"))?;
    fs::write(source.join("tree").join("nested.txt"), b"nested fixture")?;
    check("copy files and folders", &mut || {
        let created = ops.copy_items(&[source.join("a.txt"), source.join("tree")], &copied)?;
        if fs::read(copied.join("a.txt"))? != b"Reforge copy fixture"
            || fs::read(copied.join("tree/nested.txt"))? != b"nested fixture"
            || !source.join("a.txt").exists()
            || created.len() != 2
        {
            return Err("copy contents or callbacks differ".into());
        }
        Ok(format!(
            "{} completion paths, original retained",
            created.len()
        ))
    });
    check("copy into the same folder gets a new name", &mut || {
        let original = source.join("a.txt");
        let created = ops.copy_items(std::slice::from_ref(&original), &source)?;
        if created.len() != 1 {
            return Err(format!("expected one new item, got {}", created.len()).into());
        }
        let copy = &created[0];
        let name = copy
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ok = copy != &original
            && copy.parent() == Some(source.as_path())
            && name.starts_with('a')
            && name.ends_with(".txt")
            && fs::read(copy)? == b"Reforge copy fixture"
            && fs::read(&original)? == b"Reforge copy fixture";
        // Keep the shared fixture as it was for the checks that follow.
        fs::remove_file(copy)?;
        if !ok {
            return Err(format!("copy was not renamed correctly: {name:?}").into());
        }
        Ok(format!("copy named {name:?}, original untouched"))
    });
    check("move into the same folder does nothing", &mut || {
        let original = source.join("a.txt");
        let moved_paths = ops.move_items(std::slice::from_ref(&original), &source)?;
        if !moved_paths.is_empty() || fs::read(&original)? != b"Reforge copy fixture" {
            return Err("a move into the same folder changed something".into());
        }
        Ok("nothing moved, original untouched".into())
    });
    check("move", &mut || {
        let created = ops.move_items(&[copied.join("a.txt"), copied.join("tree")], &moved)?;
        if copied.join("a.txt").exists()
            || copied.join("tree").exists()
            || fs::read(moved.join("a.txt"))? != b"Reforge copy fixture"
            || fs::read(moved.join("tree/nested.txt"))? != b"nested fixture"
            || created.len() != 2
        {
            return Err("move did not transfer files and folder".into());
        }
        Ok("two sources removed, destination contents verified".into())
    });
    check("rename", &mut || {
        let path = ops.rename_item(&moved.join("a.txt"), "renamed.txt")?;
        if path != moved.join("renamed.txt")
            || moved.join("a.txt").exists()
            || fs::read(&path)? != b"Reforge copy fixture"
        {
            return Err("rename result differs".into());
        }
        Ok(path.display().to_string())
    });
    check("new folder localized name and collisions", &mut || {
        let base = new_folder_name()?;
        // SAFETY: language query has no preconditions. This independent expected value is a
        // test oracle for the reference PC, never used as UI copy or a localization fallback.
        if unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } == 0x0407
            && base != "Neuer Ordner"
        {
            return Err(format!("wrong German shell default: {base:?}").into());
        }
        let a = ops.new_folder(&root)?;
        let b = ops.new_folder(&root)?;
        let c = ops.new_folder(&root)?;
        if a != root.join(&base)
            || b != root.join(format!("{base} (2)"))
            || c != root.join(format!("{base} (3)"))
            || ![&a, &b, &c].iter().all(|p| p.is_dir())
        {
            return Err("localized name, suffix, or directory missing".into());
        }
        Ok(format!("{base}, {base} (2), {base} (3)"))
    });
    check("delete to Recycle Bin", &mut || {
        let path = root.join("recycle-only-this.txt");
        fs::write(&path, b"own recycle fixture")?;
        let recycled = ops.delete_items(std::slice::from_ref(&path), false)?;
        if path.exists()
            || recycled.len() != 1
            || fs::read(&recycled[0])? != b"own recycle fixture"
            || !recycled[0]
                .to_string_lossy()
                .to_lowercase()
                .contains("$recycle.bin")
        {
            return Err(format!("not verified in Recycle Bin: {recycled:?}").into());
        }
        let detail = format!(
            "original absent, own recycled payload verified at {}",
            recycled[0].display()
        );
        // Retain only our recycled item for inspection, preserving its shell metadata.
        Ok(detail)
    });
    check("permanent delete", &mut || {
        let path = root.join("permanent-only-this.txt");
        fs::write(&path, b"own permanent fixture")?;
        let recycled = ops.delete_items(std::slice::from_ref(&path), true)?;
        if path.exists() || !recycled.is_empty() {
            return Err("permanent deletion returned a recycled item or kept source".into());
        }
        Ok("source absent, no recycled item callback".into())
    });
    check("clipboard copy then paste", &mut || {
        clipboard_set(&[source.join("a.txt")], false)?;
        // SAFETY: the clipboard object is owned for the duration of these format queries.
        let data = get_clipboard()?;
        let cida;
        // SAFETY: static registered name; QueryGetData only inspects format descriptors.
        unsafe {
            cida = RegisterClipboardFormatW(w!("Shell IDList Array"));
            clipboard_retry(|| data.QueryGetData(&format(15)).ok())?;
            clipboard_retry(|| data.QueryGetData(&format(cida as u16)).ok())?;
        }
        let has_files = clipboard_has_files();
        let effect = get_effect(&data)?;
        let offered = data_paths(&data);
        if !has_files || effect != DROPEFFECT_COPY.0 {
            return Err(format!(
                "clipboard mismatch: has_files={has_files}, effect={effect}, offered={offered:?}"
            )
            .into());
        }
        let paths = ops.clipboard_paste_into(&copied)?;
        if paths.len() != 1
            || !source.join("a.txt").exists()
            || fs::read(copied.join("a.txt"))? != b"Reforge copy fixture"
        {
            return Err("clipboard copy differs".into());
        }
        Ok("CF_HDROP + Shell IDList Array, copy effect, destination bytes verified".into())
    });
    check("clipboard cut then paste", &mut || {
        fs::write(copied.join("cut.txt"), b"own cut fixture")?;
        clipboard_set(&[copied.join("cut.txt")], true)?;
        // SAFETY: clipboard access on the initialized STA.
        let data = get_clipboard()?;
        if get_effect(&data)? != DROPEFFECT_MOVE.0 {
            return Err("move effect missing".into());
        }
        let paths = ops.clipboard_paste_into(&moved)?;
        if paths.len() != 1
            || copied.join("cut.txt").exists()
            || fs::read(moved.join("cut.txt"))? != b"own cut fixture"
        {
            return Err("clipboard move differs".into());
        }
        Ok("move effect honored, source removed and bytes verified".into())
    });
    check("context menu selected files", &mut || {
        let count = crate::context_menu::context_menu_item_count(
            HWND::default(),
            &[source.join("a.txt")],
            &source,
        )?;
        if count == 0 {
            return Err("QueryContextMenu returned no items".into());
        }
        Ok(format!(
            "QueryContextMenu returned {count} top-level items; never displayed or invoked"
        ))
    });
    check("context menu folder background", &mut || {
        let count = crate::context_menu::context_menu_item_count(HWND::default(), &[], &source)?;
        if count == 0 {
            return Err("background QueryContextMenu returned no items".into());
        }
        Ok(format!(
            "QueryContextMenu returned {count} top-level items; never displayed or invoked"
        ))
    });
    if failures > 0 {
        return Err(format!(
            "{failures} shell selftest(s) failed; fixture retained at {}",
            root.display()
        )
        .into());
    }
    println!(
        "all shell checks passed; fixture retained at {}",
        root.display()
    );
    Ok(())
}

// Clipboard history and other applications can hold the system clipboard briefly after a
// successful copy. Retry only the explicit busy HRESULT, never hide other COM failures.
fn clipboard_retry<T>(mut call: impl FnMut() -> Result<T>) -> Result<T> {
    for attempt in 0..50 {
        match call() {
            Err(e) if e.code() == CLIPBRD_E_CANT_OPEN && attempt < 49 => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            result => return result,
        }
    }
    unreachable!()
}
fn get_clipboard() -> Result<IDataObject> {
    // SAFETY: caller runs on an OLE-initialized STA; returned COM reference is owned.
    clipboard_retry(|| unsafe { OleGetClipboard() })
}

/// Clears the isolated diagnostic clipboard on exit without feeding a foreign
/// `OleGetClipboard` proxy back into `OleSetClipboard` (which recurses in `ole32.dll`).
pub struct ClipboardGuard;
impl ClipboardGuard {
    pub fn preserve() -> Result<Self> {
        Ok(Self)
    }
}
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: detaches any test data object from the calling STA's private clipboard.
        unsafe {
            let _ = clipboard_retry(|| OleSetClipboard(None));
        }
    }
}

#[path = "dragdrop.rs"]
pub mod dragdrop;
