//! Change detection and native Windows Search support for background search workers.
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_TIMEOUT},
        Storage::FileSystem::*,
        System::Threading::WaitForSingleObject,
    },
    core::PCWSTR,
};

/// An unarmed or signalled watch must never authorize reuse. Keep the notification
/// latched until the entire snapshot is dropped. Windows allows cross-thread waits.
pub struct ChangeWatch(isize);

impl ChangeWatch {
    pub fn start(root: &str, recursive: bool) -> Option<Self> {
        let path: Vec<u16> = root.encode_utf16().chain([0]).collect();
        let mask = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_ATTRIBUTES
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_SECURITY;
        // SAFETY: path is terminated and lives through the call. We own the returned handle.
        let handle =
            unsafe { FindFirstChangeNotificationW(PCWSTR(path.as_ptr()), recursive, mask) }.ok()?;
        Some(Self(handle.0 as isize))
    }
    pub fn unchanged(&self) -> bool {
        // SAFETY: the watch is alive for this entire non-blocking wait.
        unsafe { WaitForSingleObject(HANDLE(self.0 as _), 0) == WAIT_TIMEOUT }
    }
}

impl Drop for ChangeWatch {
    fn drop(&mut self) {
        // SAFETY: this is the unique owner of the handle from FindFirstChangeNotificationW.
        let _ = unsafe { FindCloseChangeNotification(HANDLE(self.0 as _)) };
    }
}

use windows::{
    Storage::{
        Search::{FolderDepth, IndexerOption, QueryOptions},
        StorageFolder,
    },
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::{HSTRING, Result},
};

/// Bind COM/WinRT only on the background thread using it.
pub fn in_apartment<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: this guard only exists after a successful call on this thread.
            unsafe { RoUninitialize() };
        }
    }
    // SAFETY: worker thread, paired with RoUninitialize via the local guard.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _guard = Apartment;
    work()
}

fn folder(root: &str) -> Result<StorageFolder> {
    let path = if root.len() > 3 {
        root.trim_end_matches('\\')
    } else {
        root
    };
    StorageFolder::GetFolderFromPathAsync(&HSTRING::from(path))?.join()
}

/// Query the Windows storage provider in the user's own language. Passing user text to the
/// structured query parser keeps it separate from the folder scope and avoids SQL quoting.
pub fn search_paths(
    root: &str,
    text: &str,
    recursive: bool,
    index_only: bool,
    cancel: &std::sync::atomic::AtomicBool,
    mut visit: impl FnMut(String) -> bool,
) -> Result<()> {
    let source = folder(root)?;
    let options = QueryOptions::new()?;
    options.SetFolderDepth(if recursive {
        FolderDepth::Deep
    } else {
        FolderDepth::Shallow
    })?;
    options.SetIndexerOption(if index_only {
        IndexerOption::OnlyUseIndexer
    } else {
        IndexerOption::UseIndexerWhenAvailable
    })?;
    options.SetUserSearchFilter(&HSTRING::from(text))?;
    let result = source.CreateItemQueryWithOptions(&options)?;
    let mut at = 0;
    loop {
        use std::{
            sync::{atomic::Ordering, mpsc},
            time::Duration,
        };
        use windows_future::{AsyncOperationCompletedHandler, AsyncStatus};
        if cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        let operation = result.GetItemsAsync(at, 128)?;
        if operation.Status()? == AsyncStatus::Started {
            let (tx, rx) = mpsc::channel();
            operation.SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
                let _ = tx.send(());
                Ok(())
            }))?;
            while let Err(mpsc::RecvTimeoutError::Timeout) =
                rx.recv_timeout(Duration::from_millis(20))
            {
                if cancel.load(Ordering::Relaxed) {
                    let _ = operation.Cancel();
                    return Ok(());
                }
            }
        }
        let page = operation.GetResults()?;
        let n = page.Size()?;
        for i in 0..n {
            if let Ok(path) = page.GetAt(i).and_then(|item| item.Path())
                && !visit(path.to_string_lossy())
            {
                return Ok(());
            }
        }
        if n < 128 {
            return Ok(());
        }
        at += n;
    }
}

/// Ask the crawl scope manager directly so an unindexed folder does not need to
/// initialize a storage query just to decide whether to use the index.
pub fn crawl_scope(root: &str) -> Result<bool> {
    use windows::Win32::System::{
        Com::{CLSCTX_ALL, CoCreateInstance},
        Search::{CSearchManager, ISearchManager},
    };
    let url: Vec<u16> = format!("file:///{}", root.replace('\\', "/"))
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: this runs inside in_apartment. The catalog interfaces stay on this thread
    // and both strings are terminated and live through their calls.
    unsafe {
        let manager: ISearchManager = CoCreateInstance(&CSearchManager, None, CLSCTX_ALL)?;
        let catalog = manager.GetCatalog(windows::core::w!("SystemIndex"))?;
        Ok(catalog
            .GetCrawlScopeManager()?
            .IncludedInCrawlScope(PCWSTR(url.as_ptr()))?
            .as_bool())
    }
}

/// Explorer search commands and help strings share the shell32 string table.
pub fn shell_text(id: u32) -> Option<String> {
    module_text(windows::core::w!("shell32.dll"), id)
}

/// A localized string of the window buttons (900 minimize, 903 restore, 905 close).
pub fn user_text(id: u32) -> Option<String> {
    module_text(windows::core::w!("user32.dll"), id)
}

fn module_text(dll: windows::core::PCWSTR, id: u32) -> Option<String> {
    use windows::Win32::{
        System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::LoadStringW,
    };
    let mut buffer = [0u16; 512];
    // SAFETY: both libraries are linked for the lifetime of the process. The output buffer
    // remains live and the count is in UTF-16 code units.
    let len = unsafe {
        let module = GetModuleHandleW(dll).ok()?;
        LoadStringW(
            Some(module.into()),
            id,
            windows::core::PWSTR(buffer.as_mut_ptr()),
            buffer.len() as i32,
        )
    };
    (len > 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]))
}
