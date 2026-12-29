//! OLE source and target bridge. All entry points run on the owning OLE STA.
//! File operations, format probing and volume queries happen only in drag callbacks.
use super::*;
use crate::drag_policy as policy;
use std::{cell::RefCell, collections::BTreeSet};
use windows::{
    Win32::{
        Foundation::{
            DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, E_POINTER, POINT,
            POINTL, S_OK,
        },
        Storage::FileSystem::{GetVolumeNameForVolumeMountPointW, GetVolumePathNameW},
        System::SystemServices::MODIFIERKEYS_FLAGS,
    },
    core::{BOOL, GUID},
};

pub const ALL_EFFECTS: DROPEFFECT = DROPEFFECT(policy::ALL);

#[implement(IDropSource)]
struct Source;
#[allow(non_snake_case)]
impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & policy::LEFT == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}
pub fn source() -> IDropSource {
    Source.into()
}

/// The shell creates the drag image and localized drop-description text when no explicit image
/// is attached. The caller may initialize IDragSourceHelper first with already painted pixels.
pub fn drag(owner: HWND, data: &IDataObject) -> Result<DROPEFFECT> {
    let source = source();
    // SAFETY: initialized OLE STA; live owner, data and source for the complete modal loop.
    unsafe { SHDoDragDrop(Some(owner), data, &source, ALL_EFFECTS) }
}

/// Identity of the actual volume, including mounted volumes, rather than a drive-letter guess.
/// UNC paths fall back to their server/share root if no volume GUID is available.
fn volume(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut root = [0u16; 32768];
    let mut name = [0u16; 128];
    // SAFETY: NUL-terminated input and bounded, writable output slices.
    unsafe {
        GetVolumePathNameW(PCWSTR(path.as_ptr()), &mut root).ok()?;
        if GetVolumeNameForVolumeMountPointW(PCWSTR(root.as_ptr()), &mut name).is_ok() {
            Some(
                String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0)?])
                    .to_lowercase(),
            )
        } else {
            Some(
                String::from_utf16_lossy(&root[..root.iter().position(|c| *c == 0)?])
                    .to_lowercase(),
            )
        }
    }
}

/// Callbacks never run while a target-state borrow is held. The UI can repaint and receive
/// nested messages during native shell work without borrowing its App across a modal call.
pub trait Site {
    fn destination(&self, screen: POINTL, scrolling: bool) -> Option<PathBuf>;
    fn highlight(&self, enabled: bool);
    fn completed(&self, destination: &Path, paths: &[PathBuf]);
}

#[derive(Clone)]
struct Offer {
    paths: Vec<PathBuf>,
    volumes: Vec<Option<String>>,
    acceptable: bool,
}
#[derive(Default)]
struct State {
    offer: Option<Offer>,
    volume: Option<(PathBuf, Option<String>)>,
}
struct NativeTarget {
    owner: HWND,
    site: Box<dyn Site>,
    state: RefCell<State>,
    helper: RefCell<Option<IDropTargetHelper>>,
    images: bool,
    quiet: bool,
}

/// Shell arrays use CIDA. Some sources (including simple native applications) offer only
/// CF_HDROP, so decode that standard format with the shell's own DragQueryFileW fallback.
fn offered_paths(data: &IDataObject) -> Result<Vec<PathBuf>> {
    if let Ok(paths) = data_paths(data)
        && !paths.is_empty()
    {
        return Ok(paths);
    }
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    // SAFETY: GetData returns an owned storage medium. Validate its kind and header size before
    // passing the handle to the shell, use bounded output slices and release on every branch.
    unsafe {
        let mut medium = data.GetData(&format(15))?;
        let result = (|| {
            if medium.tymed != TYMED_HGLOBAL.0 as u32 || GlobalSize(medium.u.hGlobal) < 20 {
                return Err(E_FAIL.into());
            }
            let drop = HDROP(medium.u.hGlobal.0);
            let count = DragQueryFileW(drop, u32::MAX, None);
            if count == 0 {
                return Err(E_FAIL.into());
            }
            (0..count)
                .map(|i| {
                    let len = DragQueryFileW(drop, i, None);
                    if len == 0 || len > 32767 {
                        return Err(E_INVALIDARG.into());
                    }
                    let mut name = vec![0u16; len as usize + 1];
                    let actual = DragQueryFileW(drop, i, Some(&mut name));
                    if actual != len {
                        return Err(E_FAIL.into());
                    }
                    Ok(PathBuf::from(OsString::from_wide(&name[..len as usize])))
                })
                .collect()
        })();
        ReleaseStgMedium(&mut medium);
        result
    }
}

fn has_format(data: &IDataObject, name: PCWSTR) -> bool {
    // SAFETY: static format name and initialized descriptor; query does not request content.
    unsafe {
        data.QueryGetData(&format(RegisterClipboardFormatW(name) as u16))
            .is_ok()
    }
}
impl NativeTarget {
    fn clear(&self) {
        *self.state.borrow_mut() = State::default();
        self.site.highlight(false);
    }
    fn choose(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        pt: POINTL,
        allowed: DROPEFFECT,
        scrolling: bool,
    ) -> (Option<PathBuf>, DROPEFFECT) {
        let Some(dest) = self.site.destination(pt, scrolling) else {
            self.site.highlight(false);
            return (None, DROPEFFECT_NONE);
        };
        let offer = self.state.borrow().offer.clone();
        let Some(offer) = offer.filter(|o| o.acceptable) else {
            self.site.highlight(false);
            return (None, DROPEFFECT_NONE);
        };
        let cached = self.state.borrow().volume.clone();
        let dest_volume = match cached {
            Some((p, v)) if p == dest => v,
            _ => {
                let v = volume(&dest);
                self.state.borrow_mut().volume = Some((dest.clone(), v.clone()));
                v
            }
        };
        let same_volume = !offer.volumes.is_empty()
            && dest_volume.is_some()
            && offer.volumes.iter().all(|v| v == &dest_volume);
        let mut effect = policy::effect(keys.0, same_volume, allowed.0);
        let dest_text = dest.to_string_lossy();
        // A folder cannot be transferred into itself or any of its descendants.
        if offer
            .paths
            .iter()
            .any(|p| policy::recursive(&p.to_string_lossy(), &dest_text))
            || effect == policy::MOVE
                && !offer.paths.is_empty()
                && offer
                    .paths
                    .iter()
                    .all(|p| policy::same_folder(&p.to_string_lossy(), &dest_text))
        {
            effect = 0;
        }
        self.site.highlight(effect != 0);
        (Some(dest), DROPEFFECT(effect))
    }
}

#[allow(non_snake_case)]
impl NativeTarget {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        if effect.is_null() {
            return Err(E_POINTER.into());
        }
        self.clear();
        if self.images && self.helper.borrow().is_none() {
            // SAFETY: lazy shell helper creation on its owning STA, outside first paint.
            *self.helper.borrow_mut() =
                unsafe { CoCreateInstance(&DRAG_DROP_HELPER, None, CLSCTX_INPROC_SERVER).ok() };
        }
        let data = data.ok()?.clone();
        let paths = offered_paths(&data).unwrap_or_default();
        let acceptable = !paths.is_empty()
            || has_format(&data, w!("FileGroupDescriptorW"))
            || has_format(&data, w!("FileGroupDescriptor"));
        let volumes = paths.iter().map(|p| volume(p)).collect();
        self.state.borrow_mut().offer = Some(Offer {
            paths,
            volumes,
            acceptable,
        });
        // SAFETY: OLE supplies a writable effect pointer for the duration of this callback.
        let chosen = self.choose(keys, *pt, unsafe { *effect }, true).1;
        // SAFETY: same OLE out pointer, and helper receives live data and point.
        unsafe {
            *effect = chosen;
            if let Some(helper) = self.helper.borrow().as_ref() {
                let _ = helper.DragEnter(self.owner, &data, &POINT { x: pt.x, y: pt.y }, chosen);
            }
        }
        Ok(())
    }
    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        if effect.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: OLE supplies a writable effect pointer for the duration of this callback.
        let chosen = self.choose(keys, *pt, unsafe { *effect }, true).1;
        // SAFETY: same pointer and live local point for the optional shell helper.
        unsafe {
            *effect = chosen;
            if let Some(helper) = self.helper.borrow().as_ref() {
                let _ = helper.DragOver(&POINT { x: pt.x, y: pt.y }, chosen);
            }
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        self.clear();
        // SAFETY: helper was created in this STA; no pointers supplied.
        unsafe {
            if let Some(helper) = self.helper.borrow().as_ref() {
                let _ = helper.DragLeave();
            }
        }
        Ok(())
    }
    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        if effect.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: OLE supplies a writable effect pointer for the duration of this callback.
        let (destination, chosen) = self.choose(keys, *pt, unsafe { *effect }, false);
        let offer = self.state.borrow().offer.clone();
        // Clear all UI drag state before synchronous shell work starts pumping messages.
        self.clear();
        // SAFETY: same out pointer; helper receives a retained data reference and local point.
        unsafe {
            *effect = DROPEFFECT_NONE;
            if let Some(helper) = self.helper.borrow().as_ref() {
                let _ = helper.Drop(data.as_ref(), &POINT { x: pt.x, y: pt.y }, chosen);
            }
        }
        if chosen == DROPEFFECT_NONE {
            return Ok(());
        }
        let (Some(destination), Some(offer)) = (destination, offer) else {
            return Ok(());
        };
        let data = data.ok()?;
        let ops = FileOps {
            owner: self.owner,
            quiet: self.quiet,
            journal: true,
        };
        match ops.drop_data(data, &offer.paths, &destination, chosen, keys, *pt) {
            Ok((created, performed, feedback)) => {
                // An IFileOperation move already removed the sources. The optimized-move
                // protocol must not ask Explorer or another source to delete them a second time.
                // Preserve the native folder handler's own protocol for links and virtual files.
                if let Some(logical) = feedback {
                    let _ = set_dword(data, w!("Performed DropEffect"), performed.0);
                    let _ = set_dword(data, w!("Logical Performed DropEffect"), logical.0);
                    // Paste Succeeded is the clipboard delete-on-paste protocol. Sending it
                    // during a drag can make a shell data object delete same-folder members.
                }
                self.site.completed(&destination, &created);
                // SAFETY: valid OLE out pointer for this callback.
                unsafe {
                    *effect = performed;
                }
                Ok(())
            }
            Err(e) if e.code() == E_ABORT => Ok(()),
            Err(e) => {
                self.site.completed(&destination, &[]);
                Err(e)
            }
        }
    }
}

impl FileOps {
    fn drop_data(
        &self,
        data: &IDataObject,
        paths: &[PathBuf],
        destination: &Path,
        effect: DROPEFFECT,
        keys: MODIFIERKEYS_FLAGS,
        pt: POINTL,
    ) -> Result<(Vec<PathBuf>, DROPEFFECT, Option<DROPEFFECT>)> {
        if effect == DROPEFFECT_LINK || paths.is_empty() {
            // Shell's folder drop handler handles shortcuts and virtual-file providers, including
            // FileGroupDescriptor/FileContents streams. No hand-written virtual-file extraction.
            let folder = item(destination)?;
            let before = directory_names(destination);
            // SAFETY: live shell destination, same STA and retained input data. Native folder
            // target handles progress/conflict/elevation UI and owns any provider streams.
            unsafe {
                let target: IDropTarget = folder.BindToHandler(None, &BHID_SFUIObject)?;
                let mut accepted = effect;
                target.DragEnter(
                    data,
                    MODIFIERKEYS_FLAGS(keys.0 | policy::LEFT),
                    pt,
                    &mut accepted,
                )?;
                if accepted == DROPEFFECT_NONE {
                    target.DragLeave()?;
                    return Ok((vec![], accepted, None));
                }
                let result = target.Drop(data, keys, pt, &mut accepted);
                if result.is_err() {
                    let _ = target.DragLeave();
                }
                result?;
                let created = directory_names(destination)
                    .difference(&before)
                    .map(|name| destination.join(name))
                    .collect();
                return Ok((created, accepted, None));
            }
        }
        let sources: Vec<_> = paths
            .iter()
            .filter(|p| {
                effect != DROPEFFECT_MOVE
                    || !policy::same_folder(&p.to_string_lossy(), &destination.to_string_lossy())
            })
            .cloned()
            .collect();
        if sources.is_empty() {
            return Ok((vec![], DROPEFFECT_NONE, None));
        }
        let created = self.transfer(&sources, destination, effect == DROPEFFECT_MOVE)?;
        let returned = if effect == DROPEFFECT_MOVE {
            DROPEFFECT_NONE
        } else {
            effect
        };
        Ok((created, returned, Some(effect)))
    }
}
fn directory_names(dir: &Path) -> BTreeSet<std::ffi::OsString> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.file_name()))
        .collect()
}

/// RAII OLE registration. Keep it alive until before the HWND is destroyed.
pub struct Registration {
    owner: HWND,
    target: IDropTarget,
}
impl Registration {
    pub fn new(owner: HWND, site: Box<dyn Site>) -> Result<Self> {
        let target = target(owner, site, false, true);
        // SAFETY: window and target belong to this OLE STA; OLE retains target until revoke.
        unsafe {
            RegisterDragDrop(owner, &target)?;
        }
        Ok(Self { owner, target })
    }
    pub fn target(&self) -> &IDropTarget {
        &self.target
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: balances RegisterDragDrop on the owning STA while the window still exists.
        unsafe {
            let _ = self.target.DragLeave();
            let _ = RevokeDragDrop(self.owner);
        }
    }
}

/// Quiet direct-call target for the scratch test; helper disabled to avoid any drag-image window.
pub fn test_target(site: Box<dyn Site>) -> IDropTarget {
    target(HWND::default(), site, true, false)
}
// CLSID_DragDropHelper is not exported by this Windows metadata version.
const DRAG_DROP_HELPER: GUID = GUID::from_u128(0x4657278a_411b_11d2_839a_00c04fd918d0);
thread_local! {
    static TARGETS: RefCell<std::collections::HashMap<u64, Rc<NativeTarget>>> = RefCell::new(std::collections::HashMap::new());
}
static NEXT_TARGET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

// The COM wrapper contains only a key and an owning thread ID. No STA object is published as
// Send/Sync. Disabling agility makes COM marshal external calls back to the owning apartment.
#[implement(IDropTarget, Agile = false)]
struct Target {
    id: u64,
    thread: std::thread::ThreadId,
}
impl Target_Impl {
    fn on_sta<T>(&self, f: impl FnOnce(&NativeTarget) -> Result<T>) -> Result<T> {
        if self.thread != std::thread::current().id() {
            return Err(HRESULT(0x8001010eu32 as i32).into());
        }
        let native = TARGETS
            .with(|map| map.borrow().get(&self.id).cloned())
            .ok_or_else(|| Error::from(E_FAIL))?;
        f(&native)
    }
}
#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.on_sta(|t| t.DragEnter(data, keys, pt, effect))
    }
    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.on_sta(|t| t.DragOver(keys, pt, effect))
    }
    fn DragLeave(&self) -> Result<()> {
        self.on_sta(|t| t.DragLeave())
    }
    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.on_sta(|t| t.Drop(data, keys, pt, effect))
    }
}
impl Drop for Target {
    fn drop(&mut self) {
        if self.thread == std::thread::current().id() {
            let removed = TARGETS.with(|map| map.borrow_mut().remove(&self.id));
            drop(removed);
        }
        // A final Release on a foreign thread leaves cleanup to STA teardown. It never releases
        // apartment-bound shell objects from that foreign thread. Normal registration revokes here.
    }
}
fn target(owner: HWND, site: Box<dyn Site>, quiet: bool, images: bool) -> IDropTarget {
    let id = NEXT_TARGET.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let native = Rc::new(NativeTarget {
        owner,
        site,
        state: RefCell::new(State::default()),
        helper: RefCell::new(None),
        images,
        quiet,
    });
    TARGETS.with(|map| map.borrow_mut().insert(id, native));
    Target {
        id,
        thread: std::thread::current().id(),
    }
    .into()
}

/// Diagnostics used only with the selftest's own scratch directory.
pub fn shortcut_points_to(dir: &Path, expected: &Path) -> Result<bool> {
    use windows::core::Interface;
    for entry in std::fs::read_dir(dir)
        .map_err(|_| Error::from(E_FAIL))?
        .flatten()
    {
        if entry.path().extension().is_none_or(|e| e != "lnk") {
            continue;
        }
        let name = wide(&entry.path().to_string_lossy());
        let mut path = [0u16; 32768];
        // SAFETY: reads only the test's own shortcut using bounded buffers, never resolves or
        // launches the target. IPersistFile load is read-only and GetPath does not invoke it.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.cast::<IPersistFile>()?
                .Load(PCWSTR(name.as_ptr()), STGM_READ)?;
            link.GetPath(&mut path, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
        }
        let end = path.iter().position(|c| *c == 0).unwrap_or(path.len());
        if PathBuf::from(String::from_utf16_lossy(&path[..end])) == expected {
            return Ok(true);
        }
    }
    Ok(false)
}
pub fn assert_drag_image(data: &IDataObject) -> Result<()> {
    if has_format(data, w!("DragImageBits")) {
        Ok(())
    } else {
        Err(E_FAIL.into())
    }
}

#[path = "dragdrop_fixture.rs"]
pub mod fixture;

/// Verify optimized-move feedback without relying on what a source would subsequently delete.
pub fn assert_optimized_move(data: &IDataObject) -> Result<()> {
    for (name, expected) in [
        (w!("Performed DropEffect"), 0),
        (w!("Logical Performed DropEffect"), DROPEFFECT_MOVE.0),
    ] {
        // SAFETY: static registered name; owned, validated DWORD medium is released on all paths.
        unsafe {
            let id = RegisterClipboardFormatW(name) as u16;
            let mut medium = data.GetData(&format(id))?;
            let valid =
                if medium.tymed == TYMED_HGLOBAL.0 as u32 && GlobalSize(medium.u.hGlobal) >= 4 {
                    let ptr = GlobalLock(medium.u.hGlobal);
                    if ptr.is_null() {
                        false
                    } else {
                        let value = ptr.cast::<u32>().read();
                        let _ = GlobalUnlock(medium.u.hGlobal);
                        value == expected
                    }
                } else {
                    false
                };
            ReleaseStgMedium(&mut medium);
            if !valid {
                return Err(E_FAIL.into());
            }
        }
    }
    Ok(())
}
