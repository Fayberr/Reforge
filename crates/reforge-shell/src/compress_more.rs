//! "Komprimieren in > Weitere Optionen": Windows' own compress command (`CLSID_CompressToCommand`,
//! the explorer command behind the "Komprimieren in" menu row) lists ZIP, 7z, TAR and a last
//! entry that opens its "Archiv erstellen" dialog. This asks that command for its last sub
//! command and invokes it, so the dialog, its texts and its remembered settings are Windows' own.
use crate::ops::Pidl;
use std::path::PathBuf;
use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, E_NOTIMPL},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::Shell::{IExplorerCommand, SHCreateShellItemArrayFromIDLists},
    },
    core::{GUID, Result},
};

/// `{7AE6900F-6EB0-44A2-9CA1-DB2F7EF352AF}`, registered as "CLSID_CompressToCommand".
const CLSID_COMPRESS_TO_COMMAND: GUID = GUID::from_u128(0x7ae6900f_6eb0_44a2_9ca1_db2f7ef352af);

/// Open Windows' archive dialog for these items. Must run on the thread with the window.
pub fn open_archive_dialog(paths: &[PathBuf]) -> Result<()> {
    if paths.is_empty() {
        return Err(E_INVALIDARG.into());
    }
    let ids = paths
        .iter()
        .map(|p| Pidl::parse(p))
        .collect::<Result<Vec<_>>>()?;
    let ptrs: Vec<_> = ids.iter().map(|p| p.0.cast_const()).collect();
    // SAFETY: the shell copies the live absolute PIDLs into the array; the command is an
    // in-process COM object used on this thread only and released when it goes out of scope.
    unsafe {
        let items = SHCreateShellItemArrayFromIDLists(&ptrs)?;
        let command: IExplorerCommand =
            CoCreateInstance(&CLSID_COMPRESS_TO_COMMAND, None, CLSCTX_INPROC_SERVER)?;
        let subs = command.EnumSubCommands()?;
        let mut last = None;
        loop {
            let mut one = [None];
            let mut fetched = 0u32;
            let _ = subs.Next(&mut one, Some(&mut fetched));
            if fetched == 0 {
                break;
            }
            last = one[0].take();
        }
        let Some(more) = last else {
            return Err(E_NOTIMPL.into());
        };
        more.Invoke(&items, None)
    }
}
