//! Windows' own folder view hosted in a child window (`IExplorerBrowser`).
//!
//! Used for the few shell folders whose view is not the default list (see `hosted_kind`). The
//! browser sits inside the caller's window. Navigation through the browser is reported as an
//! `Event::Requested` for the caller's address bar and history. External shell verbs remain with
//! Windows.
//!
//! Everything here runs on the window's STA thread. Do not call into the browser while holding a
//! borrow that a message handler needs: browsing and sizing pump messages.
use crate::{item_id::ItemId, namespace};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use windows::{
    Win32::{
        Foundation::{E_FAIL, E_INVALIDARG, E_NOINTERFACE, HWND, LPARAM, RECT, S_OK, WPARAM},
        Graphics::Gdi::{RDW_ALLCHILDREN, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, CoCreateInstance, IServiceProvider, IServiceProvider_Impl,
            },
            Ole::{IObjectWithSite, OleInitialize, OleUninitialize},
        },
        UI::{
            Input::KeyboardAndMouse::{GetFocus, SetFocus},
            Shell::{
                Common::ITEMIDLIST, EBO_ALWAYSNAVIGATE, EBO_NOBORDER, EBO_NOPERSISTVIEWSTATE,
                EBO_NOTRAVELLOG, EBO_SHOWFRAMES, EP_DetailsPane, EP_NavPane, EPS_DEFAULT_OFF,
                EPS_DEFAULT_ON, EPS_FORCE, ExplorerBrowser, FOLDERSETTINGS, FVM_AUTO,
                FWF_NOCLIENTEDGE, FWF_NOHEADERINALLVIEWS, IExplorerBrowser, IExplorerBrowserEvents,
                IExplorerBrowserEvents_Impl, IExplorerPaneVisibility, IExplorerPaneVisibility_Impl,
                IFolderView, IInputObject, ILGetSize, IShellView, SBSP_ABSOLUTE, SVGIO_ALLVIEW,
            },
            WindowsAndMessaging::{FindWindowExW, IsChild, MSG, PostMessageW},
        },
    },
    core::{GUID, IUnknownImpl, Interface, Ref, Result, implement, w},
};

/// What the hosted view did that the caller has to act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The view wants to go to another folder. The navigation was cancelled; the caller decides.
    Requested {
        /// The folder as an encoded item ID (`pidl:...`).
        id: String,
        /// Its file system path, when it has one.
        filesystem: Option<String>,
    },
    /// The view finished loading a folder we asked for.
    Complete,
    /// The view could not open the folder.
    Failed,
}

struct Shared {
    /// Set while the caller itself browses, so its own navigation is not cancelled.
    allow: AtomicBool,
    /// The folder we asked for (encoded ID). The shell may start the same navigation again by
    /// itself while it builds some views (the Control Panel does); that is not a request.
    target: Mutex<String>,
    events: Mutex<Vec<Event>>,
    /// The caller's window, as an integer so the object is `Send + Sync` as COM objects must be.
    notify: isize,
    message: u32,
}

impl Shared {
    fn push(&self, event: Event) {
        if let Ok(mut events) = self.events.lock() {
            events.push(event);
        }
        // SAFETY: posting to the caller's own window; if it is gone the call just fails.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(self.notify as *mut _)),
                self.message,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

// The object only lives on the window's thread: COM must marshal any call from elsewhere.
#[implement(IExplorerBrowserEvents, Agile = false)]
struct Events {
    shared: Arc<Shared>,
}

#[allow(non_snake_case)]
impl IExplorerBrowserEvents_Impl for Events_Impl {
    fn OnNavigationPending(&self, pidlfolder: *const ITEMIDLIST) -> Result<()> {
        if self.shared.allow.load(Ordering::Acquire) {
            return Ok(());
        }
        if let Some(id) = event_id(pidlfolder) {
            let encoded = id.encode();
            if self.shared.target.lock().is_ok_and(|t| *t == encoded) {
                return Ok(());
            }
            let filesystem = namespace::filesystem_path(&id);
            self.shared.push(Event::Requested {
                id: encoded,
                filesystem,
            });
        }
        // A failure code cancels the navigation: the caller browses there itself.
        Err(E_FAIL.into())
    }

    fn OnViewCreated(&self, _view: Ref<IShellView>) -> Result<()> {
        Ok(())
    }

    fn OnNavigationComplete(&self, _pidlfolder: *const ITEMIDLIST) -> Result<()> {
        // Only navigations we started get this far: the view's own were cancelled when pending.
        self.shared.push(Event::Complete);
        Ok(())
    }

    fn OnNavigationFailed(&self, pidlfolder: *const ITEMIDLIST) -> Result<()> {
        let id = event_id(pidlfolder);
        let owns_failure = self.shared.allow.load(Ordering::Acquire)
            || id
                .as_ref()
                .is_some_and(|id| self.shared.target.lock().is_ok_and(|t| *t == id.encode()));
        // A failure for any other destination is the cancellation of a view request.
        if owns_failure {
            self.shared.push(Event::Failed);
        }
        Ok(())
    }
}

fn event_id(pidl: *const ITEMIDLIST) -> Option<ItemId> {
    if pidl.is_null() {
        return None;
    }
    // SAFETY: the browser passes a live PIDL that is copied during its navigation callback.
    let bytes =
        unsafe { std::slice::from_raw_parts(pidl.cast::<u8>(), ILGetSize(Some(pidl)) as usize) };
    ItemId::from_bytes(bytes)
}

/// Supplies the pane choices that let Windows draw its banners and Fonts details pane
/// while Reforge owns the surrounding chrome.
#[implement(IServiceProvider, IExplorerPaneVisibility, Agile = false)]
struct Site {
    details: bool,
    nav_pane: bool,
}

impl IServiceProvider_Impl for Site_Impl {
    fn QueryService(
        &self,
        service: *const GUID,
        iid: *const GUID,
        object: *mut *mut core::ffi::c_void,
    ) -> Result<()> {
        if service.is_null() || iid.is_null() || object.is_null() {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: COM passes live pointers to the service ID, IID and output slot.
        unsafe {
            *object = std::ptr::null_mut();
            if *service != IExplorerPaneVisibility::IID {
                return Err(E_NOINTERFACE.into());
            }
            let panes: IExplorerPaneVisibility = self.to_interface();
            panes.query(iid, object).ok()
        }
    }
}

impl IExplorerPaneVisibility_Impl for Site_Impl {
    fn GetPaneState(&self, ep: *const GUID) -> Result<u32> {
        let wanted = !ep.is_null() && {
            // SAFETY: the browser passes a valid non-null GUID pointer.
            let ep = unsafe { *ep };
            (self.details && ep == EP_DetailsPane) || (self.nav_pane && ep == EP_NavPane)
        };
        let state = if wanted {
            EPS_DEFAULT_ON
        } else {
            EPS_DEFAULT_OFF
        };
        Ok((EPS_FORCE.0 | state.0) as u32)
    }
}

struct OleApartment;

impl OleApartment {
    fn enter() -> Result<Self> {
        // SAFETY: initializes OLE on the caller's STA. Drop balances success (including S_FALSE).
        unsafe { OleInitialize(None)? };
        Ok(Self)
    }
}

impl Drop for OleApartment {
    fn drop(&mut self) {
        // SAFETY: this guard is private to the browser on the thread that initialized OLE.
        unsafe { OleUninitialize() };
    }
}

/// One hosted view. Dropping it unhooks the events and destroys the browser and its window.
pub struct HostedBrowser {
    browser: IExplorerBrowser,
    cookie: Option<u32>,
    shared: Arc<Shared>,
    /// The browser's own child window (class `ExplorerBrowserControl`).
    window: HWND,
    // COM references above are released before this guard uninitializes OLE.
    _ole: OleApartment,
}

impl HostedBrowser {
    /// Create the browser in `parent` at `rect` (parent client coordinates). A message is
    /// posted to that window whenever a browser event is queued.
    pub fn new(
        parent: HWND,
        rect: RECT,
        message: u32,
        details: bool,
        nav_pane: bool,
    ) -> Result<Self> {
        let ole = OleApartment::enter()?;
        // SAFETY: standard in-process creation on the OLE STA.
        let browser: IExplorerBrowser =
            unsafe { CoCreateInstance(&ExplorerBrowser, None, CLSCTX_INPROC_SERVER)? };
        let settings = FOLDERSETTINGS {
            ViewMode: FVM_AUTO.0 as u32,
            fFlags: (FWF_NOCLIENTEDGE | FWF_NOHEADERINALLVIEWS).0 as u32,
        };
        // SAFETY: both settings and rect are live, and parent is the caller's window.
        unsafe { browser.Initialize(parent, &rect, Some(&settings))? };
        let mut hosted = Self {
            browser,
            cookie: None,
            shared: Arc::new(Shared {
                allow: AtomicBool::new(false),
                target: Mutex::new(String::new()),
                events: Mutex::new(Vec::new()),
                notify: parent.0 as isize,
                message,
            }),
            window: HWND::default(),
            _ole: ole,
        };
        hosted.configure(parent, details, nav_pane)?;
        Ok(hosted)
    }

    fn configure(&mut self, parent: HWND, details: bool, nav_pane: bool) -> Result<()> {
        let owner = self.browser.cast::<IObjectWithSite>()?;
        let site: IServiceProvider = Site { details, nav_pane }.into();
        let events: IExplorerBrowserEvents = Events {
            shared: self.shared.clone(),
        }
        .into();
        // SAFETY: the browser has been initialized and retains its own references to both
        // COM objects. Drop clears them and destroys the browser even if setup fails.
        unsafe {
            self.browser.SetOptions(
                EBO_NOBORDER
                    | EBO_NOTRAVELLOG
                    | EBO_ALWAYSNAVIGATE
                    | EBO_NOPERSISTVIEWSTATE
                    | EBO_SHOWFRAMES,
            )?;
            owner.SetSite(&site)?;
            self.cookie = Some(self.browser.Advise(&events)?);
            self.window = FindWindowExW(Some(parent), None, w!("ExplorerBrowserControl"), None)
                .unwrap_or_default();
        }
        Ok(())
    }

    /// Show the folder `location` (a path, `shell:` name, parsing name or encoded ID). The view
    /// is created before this returns; its contents may still arrive afterwards.
    pub fn browse(&self, location: &str) -> Result<()> {
        let id = namespace::resolve(location)?;
        if let Ok(mut target) = self.shared.target.lock() {
            *target = id.encode();
        }
        self.shared.allow.store(true, Ordering::Release);
        // SAFETY: `id` is a validated absolute PIDL that lives through the call.
        let result = unsafe { self.browser.BrowseToIDList(id.as_ptr(), SBSP_ABSOLUTE) };
        self.shared.allow.store(false, Ordering::Release);
        result
    }

    /// Browse the way the view itself does, which is reported as `Event::Requested` and cancelled
    /// (selftests use this to exercise the route a click inside the view takes). Returns the
    /// browser's answer, which is an error when the navigation was cancelled.
    pub fn browse_as_view(&self, location: &str) -> Result<()> {
        let id = namespace::resolve(location)?;
        // SAFETY: `id` is a validated absolute PIDL that lives through the call.
        unsafe { self.browser.BrowseToIDList(id.as_ptr(), SBSP_ABSOLUTE) }
    }

    /// Move and resize to `rect` (client coordinates of the parent).
    pub fn set_rect(&self, rect: RECT) {
        // SAFETY: plain call on the live browser; no deferred window position is used.
        let _ = unsafe { self.browser.SetRect(None, rect) };
    }

    /// The events since the last call.
    pub fn take_events(&self) -> Vec<Event> {
        self.shared
            .events
            .lock()
            .map(|mut e| std::mem::take(&mut *e))
            .unwrap_or_default()
    }

    /// Number of items in the current view.
    pub fn item_count(&self) -> Option<usize> {
        // SAFETY: the view is queried through the live browser and used within this call.
        let view: IFolderView = unsafe { self.browser.GetCurrentView() }.ok()?;
        // SAFETY: live view.
        let n = unsafe { view.ItemCount(SVGIO_ALLVIEW) }.ok()?;
        usize::try_from(n).ok()
    }

    /// Opt the view's windows into the dark theme. The shell's own windows do this for the
    /// folders it knows; some pages (Printers) stay light unless told.
    pub fn apply_dark(&self) {
        use windows::Win32::UI::{
            Controls::SetWindowTheme,
            WindowsAndMessaging::{EnumChildWindows, GetClassNameW, SendMessageW, WM_THEMECHANGED},
        };
        unsafe extern "system" fn each(h: HWND, _: LPARAM) -> windows::core::BOOL {
            crate::dark_mode::allow_dark_window(h);
            let mut name = [0u16; 32];
            // SAFETY: reads the class name of a live window handed out by the enumeration.
            let n = unsafe { GetClassNameW(h, &mut name) }.max(0) as usize;
            let class = String::from_utf16_lossy(&name[..n]);
            let theme = match class.as_str() {
                "SysListView32" | "DirectUIHWND" | "SysHeader32" => Some(w!("DarkMode_ItemsView")),
                "SysTreeView32" | "ScrollBar" => Some(w!("DarkMode_Explorer")),
                _ => None,
            };
            // SAFETY: plain calls on the same live window; the theme names are static.
            unsafe {
                if let Some(theme) = theme {
                    let _ = SetWindowTheme(h, theme, None);
                }
                SendMessageW(h, WM_THEMECHANGED, None, None);
            }
            windows::core::BOOL(1)
        }
        if self.window.0.is_null() {
            return;
        }
        // SAFETY: enumerates the descendants of our own browser window with a plain callback.
        let _ = unsafe { EnumChildWindows(Some(self.window), Some(each), LPARAM(0)) };
    }

    /// Repaint the browser and everything inside it now.
    pub fn redraw(&self) {
        if self.window.0.is_null() {
            return;
        }
        // SAFETY: redraws our own child window and its children.
        let _ = unsafe {
            RedrawWindow(
                Some(self.window),
                None,
                None,
                RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW,
            )
        };
    }

    /// Give the keyboard focus to the view.
    pub fn focus(&self) {
        // SAFETY: a live view of the live browser; its window is ours to focus.
        unsafe {
            if let Ok(view) = self.browser.GetCurrentView::<IShellView>()
                && let Ok(hwnd) = view.GetWindow()
            {
                let _ = SetFocus(Some(hwnd));
            }
        }
    }

    /// Whether the keyboard focus is inside the hosted view.
    pub fn has_focus(&self) -> bool {
        // SAFETY: both calls only read window handles.
        unsafe {
            let focus = GetFocus();
            !focus.0.is_null()
                && !self.window.0.is_null()
                && (focus == self.window || IsChild(self.window, focus).as_bool())
        }
    }

    /// Let the view handle a keyboard message (accelerators, arrow keys). True when it did.
    pub fn translate_accelerator(&self, msg: &MSG) -> bool {
        let Ok(input) = self.browser.cast::<IInputObject>() else {
            return false;
        };
        // SAFETY: calling the live interface's method through its vtable; `msg` is a valid MSG.
        // The wrapper maps S_FALSE to success, so the raw HRESULT is compared.
        unsafe { (Interface::vtable(&input).TranslateAcceleratorIO)(input.as_raw(), msg) == S_OK }
    }

    /// The browser's window.
    pub fn hwnd(&self) -> HWND {
        self.window
    }
}

impl Drop for HostedBrowser {
    fn drop(&mut self) {
        // SAFETY: balances this browser's Initialize and (if it succeeded) Advise.
        unsafe {
            if let Some(cookie) = self.cookie {
                let _ = self.browser.Unadvise(cookie);
            }
            if let Ok(owner) = self.browser.cast::<IObjectWithSite>() {
                let _ = owner.SetSite(None);
            }
            let _ = self.browser.Destroy();
        }
    }
}
