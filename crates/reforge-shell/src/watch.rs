//! Nonblocking directory notifications with the names that changed. No directory enumeration or
//! worker thread while idle: one overlapped `ReadDirectoryChangesW` that the UI timer polls.
use crate::live::{Change, WatchArm};
use std::{marker::PhantomData, rc::Rc};
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_NOT_FOUND, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Storage::FileSystem::*,
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Threading::{CreateEventW, ResetEvent, WaitForSingleObject},
        },
    },
    core::{PCWSTR, Result},
};

const BUFFER_WORDS: usize = 16 * 1024;

pub struct FolderWatch {
    handle: HANDLE,
    event: HANDLE,
    /// The kernel writes into these while a read is armed, so they never move.
    overlapped: Box<OVERLAPPED>,
    buffer: Box<[u32]>,
    pub dir: String,
    pending: Vec<Change>,
    overflow: bool,
    old_name: Option<String>,
    arm: WatchArm,
    _thread: PhantomData<Rc<()>>,
}
impl FolderWatch {
    pub fn new(dir: &str) -> Result<Self> {
        let name: Vec<u16> = crate::namespace_path::extended_path(dir)
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // SAFETY: NUL-terminated folder path outlives the call; the handle is owned by the watch.
        let handle = unsafe {
            CreateFileW(
                PCWSTR(name.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                None,
            )?
        };
        // SAFETY: a manual-reset event owned by the watch.
        let event = match unsafe { CreateEventW(None, true, false, PCWSTR::null()) } {
            Ok(e) => e,
            Err(e) => {
                // SAFETY: closes the handle opened above exactly once.
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err(e);
            }
        };
        let mut watch = Self {
            handle,
            event,
            overlapped: Box::new(OVERLAPPED::default()),
            buffer: vec![0u32; BUFFER_WORDS].into_boxed_slice(),
            dir: dir.to_owned(),
            pending: Vec::new(),
            overflow: false,
            old_name: None,
            arm: WatchArm::new(),
            _thread: PhantomData,
        };
        watch.arm()?;
        Ok(watch)
    }

    pub fn is_armed(&self) -> bool {
        self.arm.is_armed()
    }

    fn arm(&mut self) -> Result<()> {
        self.arm.record_arm(false);
        *self.overlapped = OVERLAPPED {
            hEvent: self.event,
            ..OVERLAPPED::default()
        };
        // SAFETY: the buffer and the OVERLAPPED are boxed, live as long as the handle (Drop
        // cancels and waits before freeing them) and are not touched while the read is armed.
        let res = unsafe {
            ReadDirectoryChangesW(
                self.handle,
                self.buffer.as_mut_ptr().cast(),
                (BUFFER_WORDS * 4) as u32,
                false,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_SIZE
                    | FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_ATTRIBUTES,
                None,
                Some(&mut *self.overlapped),
                None,
            )
        };
        self.arm.record_arm(res.is_ok());
        res
    }

    pub fn changed(&mut self) -> Result<bool> {
        let mut changed = false;
        // The first completed read may contain one event even for a burst. The next read
        // drains events queued by the kernel while the first one was complete.
        for _ in 0..8 {
            if !self.read_ready()? {
                break;
            }
            changed = true;
        }
        Ok(changed)
    }

    fn read_ready(&mut self) -> Result<bool> {
        if !self.arm.is_armed() {
            return Ok(false);
        }
        // SAFETY: live event handle; zero timeout never blocks the UI thread.
        match unsafe { WaitForSingleObject(self.event, 0) } {
            WAIT_TIMEOUT => Ok(false),
            WAIT_OBJECT_0 => {
                let mut bytes = 0u32;
                // SAFETY: the read armed on this handle has completed (the event is signaled).
                let done = unsafe {
                    GetOverlappedResult(self.handle, &*self.overlapped, &mut bytes, false)
                };
                self.arm.on_completed();
                if done.is_err() || bytes == 0 {
                    self.overflow = true;
                } else {
                    self.parse(bytes as usize);
                }
                // SAFETY: the signaled event is ours; re-arm right away so nothing is missed.
                unsafe {
                    let _ = ResetEvent(self.event);
                }
                self.arm()?;
                Ok(true)
            }
            _ => Err(windows::core::Error::from_thread()),
        }
    }

    fn parse(&mut self, bytes: usize) {
        let base = self.buffer.as_ptr().cast::<u8>();
        let mut at = 0usize;
        if bytes > BUFFER_WORDS * 4 {
            self.overflow = true;
            return;
        }
        loop {
            if bytes - at < 12 {
                self.overflow = true;
                return;
            }
            // SAFETY: `at` stays inside the bytes the kernel reported and every record starts on a
            // 4 byte boundary, as FILE_NOTIFY_INFORMATION requires; the name is `len` bytes of
            // UTF-16 right behind the 12 byte header.
            let (next, action, name) = unsafe {
                let p = base.add(at).cast::<u32>();
                let len = p.add(2).read() as usize;
                if !len.is_multiple_of(2) || len > bytes - at - 12 {
                    self.overflow = true;
                    return;
                }
                let chars = std::slice::from_raw_parts(base.add(at + 12).cast::<u16>(), len / 2);
                (
                    p.read() as usize,
                    p.add(1).read(),
                    String::from_utf16_lossy(chars),
                )
            };
            match action {
                1 => self.pending.push(Change::Added(name)),
                2 => self.pending.push(Change::Removed(name)),
                3 => self.pending.push(Change::Modified(name)),
                4 => self.old_name = Some(name),
                5 => {
                    if let Some(old) = self.old_name.take() {
                        self.pending.push(Change::Renamed(old, name));
                    } else {
                        self.pending.push(Change::Added(name));
                    }
                }
                _ => {}
            }
            if next == 0 {
                break;
            }
            if !next.is_multiple_of(4) || next < 12 || next >= bytes - at {
                self.overflow = true;
                return;
            }
            at += next;
        }
    }

    /// What changed since the last call, in the order it happened. `None` when the system lost
    /// track (buffer overflow): the folder has to be read and sorted again.
    pub fn take_changes(&mut self) -> Option<Vec<Change>> {
        let changes = std::mem::take(&mut self.pending);
        if std::mem::take(&mut self.overflow) {
            self.old_name = None;
            None
        } else {
            Some(changes)
        }
    }
}
impl Drop for FolderWatch {
    fn drop(&mut self) {
        // SAFETY: owns the directory and event handles, closed once. Only cancel and wait when
        // an overlapped read is actually armed; waiting after a failed re-arm (non-signaled
        // event, no pending I/O) blocks forever on the UI thread.
        unsafe {
            if self.arm.should_cancel_on_drop() {
                let cancel = CancelIoEx(self.handle, Some(&*self.overlapped));
                let not_found = cancel
                    .err()
                    .is_some_and(|e| e.code() == ERROR_NOT_FOUND.to_hresult());
                if self.arm.should_wait_on_drop(not_found) {
                    let mut bytes = 0u32;
                    let _ = GetOverlappedResult(self.handle, &*self.overlapped, &mut bytes, true);
                }
            }
            let _ = CloseHandle(self.handle);
            let _ = CloseHandle(self.event);
        }
    }
}
