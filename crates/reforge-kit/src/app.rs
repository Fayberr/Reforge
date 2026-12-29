//! Shared Win32 program skeleton: window creation, dark Mica frame, single-bitmap paint loop,
//! idle-free 60 Hz hover fades, dwell tooltips, single-instance handoff and UI Automation hookup.
//!
//! New Reforge programs (Task Manager, image viewer, video player, Reforge Center) implement
//! [`AppHandler`] and let [`AppWindow`] own the Win32 boilerplate.

use std::{cell::RefCell, ffi::c_void, rc::Rc, time::Instant};

use reforge_ui::{Canvas, TextSurface};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{
            BeginPaint, ClientToScreen, EndPaint, InvalidateRect, PAINTSTRUCT, RDW_INVALIDATE,
            RDW_UPDATENOW, RedrawWindow,
        },
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
            LibraryLoader::GetModuleHandleW,
        },
        UI::{
            Controls::WM_MOUSELEAVE,
            Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT},
            WindowsAndMessaging::*,
        },
    },
    core::PCWSTR,
};

use crate::{
    color::DirtyRect,
    flyout_menu::{self, MenuSpec},
    glyphs::Glyphs,
    hover::HoverEngine,
    settings::{WindowRect, clamp_to_monitors},
    single,
    tooltip::{DWELL_MS, Dwell, TIMER as TOOLTIP_TIMER, TooltipPopup, TooltipStyle, is_suppressed},
    uia,
};

/// Standard Windows 11 top-right caption button geometry (each `46 x 32` px).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptionButtons {
    pub min: DirtyRect,
    pub max: DirtyRect,
    pub close: DirtyRect,
}

impl CaptionButtons {
    /// Return `HTMINBUTTON`, `HTMAXBUTTON`, or `HTCLOSE` if `(x, y)` lies inside a caption button.
    pub fn hit(&self, x: i32, y: i32) -> Option<u32> {
        let inside = |r: DirtyRect| x >= r.0 && x < r.2 && y >= r.1 && y < r.3;
        if inside(self.close) {
            Some(HTCLOSE)
        } else if inside(self.max) {
            Some(HTMAXBUTTON)
        } else if inside(self.min) {
            Some(HTMINBUTTON)
        } else {
            None
        }
    }

    /// Bounding rectangle covering all three caption buttons.
    pub fn bounds(&self) -> DirtyRect {
        (self.min.0, self.min.1, self.close.2, self.close.3)
    }
}

/// Compute the top-right Windows 11 caption button rectangles for a client width of `width` px.
pub fn caption_buttons_for(width: i32) -> CaptionButtons {
    let w = width.max(0);
    CaptionButtons {
        close: (w - 46, 0, w, 32),
        max: (w - 92, 0, w - 46, 32),
        min: (w - 138, 0, w - 92, 32),
    }
}

/// Paint Windows 11 caption buttons (minimize, maximize/restore, close) using grayscale Segoe
/// Fluent Icons glyphs with `#2d2d2d` hover for min/max and `#c42b1c` hover for close.
pub fn paint_caption_buttons(
    canvas: &mut Canvas,
    width: i32,
    maximized: bool,
    hovered: Option<u32>,
    bg: u32,
) {
    thread_local! {
        static CAPTION_GLYPHS: Glyphs = Glyphs::new(10);
    }
    const HOVER_BG: u32 = 0x2d2d2d;
    const CLOSE_HOVER_BG: u32 = 0xc42b1c;
    const GLYPH_COLOR: u32 = 0xFFFFFF;

    let buttons = caption_buttons_for(width);
    let specs = [
        (HTMINBUTTON, buttons.min, "\u{E921}", 19, 10),
        (
            HTMAXBUTTON,
            buttons.max,
            if maximized { "\u{E923}" } else { "\u{E922}" },
            18,
            10,
        ),
        (HTCLOSE, buttons.close, "\u{E8BB}", 18, 10),
    ];

    CAPTION_GLYPHS.with(|glyphs| {
        for (hit, rect, ch, dx, dy) in specs {
            let fill = if hovered == Some(hit) {
                if hit == HTCLOSE {
                    CLOSE_HOVER_BG
                } else {
                    HOVER_BG
                }
            } else {
                bg
            };
            let w = (rect.2 - rect.0).max(0);
            let h = (rect.3 - rect.1).max(0);
            if w > 0 && h > 0 {
                canvas.fill_rect(rect.0, rect.1, w, h, fill);
            }
            let surface = TextSurface {
                premultiplied: fill,
                alpha: 255,
                backdrop: fill,
            };
            glyphs.draw(
                canvas,
                (rect.0 + dx, rect.1 + dy),
                ch,
                GLYPH_COLOR,
                255,
                surface,
            );
        }
    });
}

/// Win32 timer id used by [`AppWindow`] for 60 Hz hover fades.
pub const HOVER_TIMER: usize = 0xF01A;
const HOVER_TIMER_MS: u32 = 16;

/// Configuration for a top-level Reforge window.
pub struct WindowConfig {
    pub class_name: &'static str,
    pub title: String,
    pub width: i32,
    pub height: i32,
    pub placement: Option<WindowRect>,
    pub visible: bool,
    /// When set, `WM_COPYDATA` messages carrying this magic are decoded and passed to
    /// [`AppHandler::on_copy_data`].
    pub single_instance_magic: Option<usize>,
    /// When set, `WM_GETOBJECT` exposes this UI Automation tree and `WM_DESTROY` disconnects it.
    pub uia_provider: Option<&'static dyn uia::Provider>,
    /// When set, enables a custom Mica title bar of the given height in client pixels.
    pub custom_titlebar_h: Option<i32>,
    /// When `true`, creates a borderless topmost tool popup (`WS_POPUP | WS_CLIPCHILDREN`,
    /// `WS_EX_TOOLWINDOW | WS_EX_TOPMOST`) with rounded DWM corners, `#3d3d3d` border, no
    /// title-bar inset, and auto-dismiss on deactivation when enabled by the handler.
    pub popup_flyout: bool,
}

impl WindowConfig {
    pub fn new(
        class_name: &'static str,
        title: impl Into<String>,
        width: i32,
        height: i32,
    ) -> Self {
        Self {
            class_name,
            title: title.into(),
            width,
            height,
            placement: None,
            visible: true,
            single_instance_magic: None,
            uia_provider: None,
            custom_titlebar_h: None,
            popup_flyout: false,
        }
    }
}

/// Paint context passed into [`AppHandler::paint`].
pub struct PaintCtx<'a, T: Copy + Eq> {
    pub canvas: &'a mut Canvas,
    pub width: i32,
    pub height: i32,
    pub hover: &'a HoverEngine<T>,
    pub dirty: Option<DirtyRect>,
    /// Currently hovered caption button hit code (`HTMINBUTTON`, `HTMAXBUTTON`, or `HTCLOSE`).
    pub hovered_caption: Option<u32>,
    /// Whether the window is currently maximized.
    pub maximized: bool,
}

/// Application callbacks hosted by [`AppWindow`].
pub trait AppHandler: 'static {
    type HoverTarget: Copy + Eq + 'static;

    fn paint(&mut self, ctx: &mut PaintCtx<'_, Self::HoverTarget>);

    fn on_create(&mut self, _hwnd: HWND) {}

    fn on_resize(&mut self, _hwnd: HWND, _width: i32, _height: i32) {}

    fn hover_at(&self, _x: i32, _y: i32) -> Option<(Self::HoverTarget, DirtyRect)> {
        None
    }

    /// Return `true` for points inside `0..custom_titlebar_h` (outside caption buttons) that
    /// should act as draggable title-bar chrome (`HTCAPTION`).
    fn is_caption_drag(&self, _x: i32, _y: i32) -> bool {
        false
    }

    /// Return `(stable_key, lines, style)` for the control under `(x, y)` to show a dwell tooltip.
    fn tooltip_at(&self, _x: i32, _y: i32) -> Option<(usize, Vec<String>, TooltipStyle)> {
        None
    }

    fn on_click(&mut self, _hwnd: HWND, _x: i32, _y: i32, _double: bool) {}

    /// Called on pointer motion in client coordinates (used for smooth slider dragging).
    fn on_mouse_move(&mut self, _hwnd: HWND, _x: i32, _y: i32) {}

    /// Build a dark Fluent context menu for `WM_CONTEXTMENU`. Returning `Some` opens the menu
    /// after releasing all state borrows, then delivers the chosen item id to [`on_menu_choice`].
    fn context_menu(&mut self, _hwnd: HWND, _screen_pt: POINT) -> Option<MenuSpec> {
        None
    }

    fn on_menu_choice(&mut self, _hwnd: HWND, _id: usize) {}

    /// Return `true` when the key was handled.
    fn on_key(&mut self, _hwnd: HWND, _vk: u16, _ctrl: bool, _shift: bool, _alt: bool) -> bool {
        false
    }

    fn on_wheel(&mut self, _hwnd: HWND, _delta: i32, _ctrl: bool, _shift: bool) {}

    /// Called when a second instance sends a `WM_COPYDATA` payload matching
    /// [`WindowConfig::single_instance_magic`]. Returning `true` acknowledges the handoff and
    /// brings the window to the front.
    fn on_copy_data(&mut self, _hwnd: HWND, _payload: &str) -> bool {
        false
    }

    fn on_close(&mut self, _hwnd: HWND, _placement: Option<WindowRect>) {}

    /// For `popup_flyout` windows, controls whether `WM_ACTIVATE(WA_INACTIVE)` closes the flyout.
    fn dismiss_on_deactivate(&self) -> bool {
        true
    }

    fn on_user_message(
        &mut self,
        _hwnd: HWND,
        _msg: u32,
        _wp: WPARAM,
        _lp: LPARAM,
    ) -> Option<LRESULT> {
        None
    }
}

struct ShellState<T: Copy + Eq> {
    canvas: Canvas,
    client: (i32, i32),
    hover: HoverEngine<T>,
    hover_timer_active: bool,
    hover_last_tick: Option<Instant>,
    mouse_tracked: bool,
    dwell: Dwell,
    tooltip_pt: (i32, i32),
    tooltip: TooltipPopup,
    single_instance_magic: Option<usize>,
    uia_provider: Option<&'static dyn uia::Provider>,
    custom_titlebar_h: Option<i32>,
    popup_flyout: bool,
    hovered_caption: Option<u32>,
    pressed_caption: Option<u32>,
    nc_mouse_tracked: bool,
    quit_on_destroy: bool,
}

struct WindowInner<H: AppHandler> {
    handler: RefCell<H>,
    shell: RefCell<ShellState<H::HoverTarget>>,
}

/// Owned handle to a Win32 window running the shared Reforge skeleton.
pub struct AppWindow<H: AppHandler> {
    hwnd: HWND,
    inner: Rc<WindowInner<H>>,
}

impl<H: AppHandler> AppWindow<H> {
    /// Register the window class, create the window with dark Mica framing, and wire up the
    /// shared paint, hover, tooltip, single-instance and UIA handlers.
    pub fn create(config: WindowConfig, handler: H) -> windows::core::Result<Self> {
        reforge_win::dark_mode::enable_dark_menus();
        let initial_w = config.width.max(1);
        let initial_h = config.height.max(1);
        let canvas = Canvas::new(initial_w, initial_h)?;

        let inner = Rc::new(WindowInner {
            handler: RefCell::new(handler),
            shell: RefCell::new(ShellState {
                canvas,
                client: (initial_w, initial_h),
                hover: HoverEngine::new(),
                hover_timer_active: false,
                hover_last_tick: None,
                mouse_tracked: false,
                dwell: Dwell::default(),
                tooltip_pt: (0, 0),
                tooltip: TooltipPopup::default(),
                single_instance_magic: config.single_instance_magic,
                uia_provider: config.uia_provider,
                custom_titlebar_h: config.custom_titlebar_h,
                popup_flyout: config.popup_flyout,
                hovered_caption: None,
                pressed_caption: None,
                nc_mouse_tracked: false,
                quit_on_destroy: config.visible,
            }),
        });

        let class_wide = wide(config.class_name);
        let title_wide = wide(&config.title);
        // Leak one Rc clone into GWLP_USERDATA; WM_NCDESTROY reclaims it via Rc::from_raw.
        let user_ptr = Rc::into_raw(Rc::clone(&inner)) as *mut c_void;

        // SAFETY: registers a process-local class and creates one top-level window on this thread.
        let hwnd = unsafe {
            let hinst = GetModuleHandleW(None)?;
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_DBLCLKS,
                lpfnWndProc: Some(wndproc::<H>),
                hInstance: hinst.into(),
                lpszClassName: PCWSTR(class_wide.as_ptr()),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            RegisterClassExW(&wc);

            let (ex_style, style, wx, wy, ww, wh, show_cmd) = if config.popup_flyout {
                let (x, y, w, h) = if let Some(wr) = config.placement {
                    (wr.x, wr.y, wr.width.max(1), wr.height.max(1))
                } else {
                    (0, 0, initial_w, initial_h)
                };
                (
                    WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                    WS_POPUP | WS_CLIPCHILDREN,
                    x,
                    y,
                    w,
                    h,
                    SW_SHOWNORMAL,
                )
            } else if let Some(wr) = config.placement {
                let (cx, cy, cw, ch) = clamp_to_monitors(wr.x, wr.y, wr.width, wr.height);
                (
                    WINDOW_EX_STYLE(0),
                    WS_OVERLAPPEDWINDOW,
                    cx,
                    cy,
                    cw,
                    ch,
                    if wr.maximized {
                        SW_SHOWMAXIMIZED
                    } else {
                        SW_SHOWNORMAL
                    },
                )
            } else {
                let mut rc = RECT {
                    left: 0,
                    top: 0,
                    right: initial_w,
                    bottom: initial_h,
                };
                let _ = AdjustWindowRect(&mut rc, WS_OVERLAPPEDWINDOW, false);
                if config.custom_titlebar_h.is_some() {
                    rc.top = 0;
                }
                (
                    WINDOW_EX_STYLE(0),
                    WS_OVERLAPPEDWINDOW,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    rc.right - rc.left,
                    rc.bottom - rc.top,
                    SW_SHOWNORMAL,
                )
            };

            let created = CreateWindowExW(
                ex_style,
                PCWSTR(class_wide.as_ptr()),
                PCWSTR(title_wide.as_ptr()),
                style,
                wx,
                wy,
                ww,
                wh,
                None,
                None,
                Some(hinst.into()),
                Some(user_ptr),
            );
            let hwnd = match created {
                Ok(h) => h,
                Err(e) => {
                    // Window creation failed before WM_NCCREATE attached user_ptr; reclaim it.
                    let _ = Rc::from_raw(user_ptr as *const WindowInner<H>);
                    return Err(e);
                }
            };
            if config.popup_flyout {
                reforge_win::dark_mode::configure_flyout(hwnd, 0x003d_3d3d);
            } else {
                reforge_win::frame::configure_opaque_dark(hwnd);
                if config.custom_titlebar_h.is_some() {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
                    );
                }
                reforge_win::dark_mode::allow_dark_window(hwnd);
            }
            let mut rc = RECT::default();
            if GetClientRect(hwnd, &mut rc).is_ok() {
                let w = (rc.right - rc.left).max(1);
                let h = (rc.bottom - rc.top).max(1);
                if let Ok(mut shell) = inner.shell.try_borrow_mut() {
                    shell.client = (w, h);
                    if let Ok(c) = Canvas::new(w, h) {
                        shell.canvas = c;
                    }
                }
            }
            if let Ok(mut handler) = inner.handler.try_borrow_mut() {
                handler.on_create(hwnd);
            }
            if config.visible {
                let _ = ShowWindow(hwnd, show_cmd);
                if config.popup_flyout {
                    let _ = SetForegroundWindow(hwnd);
                }
            }
            hwnd
        };

        Ok(Self { hwnd, inner })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn with_handler<R>(&self, f: impl FnOnce(&mut H) -> R) -> R {
        f(&mut self.inner.handler.borrow_mut())
    }

    /// Run the standard Win32 message loop until the window closes.
    pub fn run(self) {
        self.inner.shell.borrow_mut().quit_on_destroy = true;
        run_message_loop();
    }

    /// Destroy the window immediately (for hidden-desktop self-tests).
    pub fn destroy(self) {
        self.inner.shell.borrow_mut().quit_on_destroy = false;
        // SAFETY: destroys our own window on its creating thread.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }

    /// Force an immediate `WM_PAINT` (works on hidden windows too) and return `(width, height, pixels)`.
    pub fn paint_and_snapshot(&self) -> (i32, i32, Vec<u32>) {
        // SAFETY: synchronous `WM_PAINT` on our own window, including hidden self-test windows.
        unsafe {
            SendMessageW(self.hwnd, WM_PAINT, None, None);
        }
        let shell = self.inner.shell.borrow();
        (
            shell.canvas.width,
            shell.canvas.height,
            shell.canvas.pixels().to_vec(),
        )
    }

    /// Current eased hover alpha for `target` (useful in self-tests).
    pub fn hover_alpha(&self, target: H::HoverTarget) -> f32 {
        self.inner.shell.borrow().hover.alpha_for(target)
    }

    /// Whether the 60 Hz hover animation timer is currently running.
    pub fn hover_timer_active(&self) -> bool {
        self.inner.shell.borrow().hover_timer_active
    }

    /// Text and size of the currently open tooltip popup, if any.
    pub fn tooltip_showing(&self) -> Option<(String, (i32, i32))> {
        self.inner
            .shell
            .borrow()
            .tooltip
            .showing()
            .map(|(text, size)| (text.to_owned(), size))
    }
}

/// Initialize single-threaded COM on the current thread (needed by DirectWrite, UIA and shell).
pub fn init_com() {
    // SAFETY: standard STA initialization for this UI thread.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

/// Run the Win32 message loop until `WM_QUIT`.
pub fn run_message_loop() {
    let mut msg = MSG::default();
    // SAFETY: standard message loop for the thread that owns the window.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Drain all queued Win32 messages without blocking (for self-tests).
pub fn pump_messages() {
    let mut msg = MSG::default();
    // SAFETY: drains queued messages on this thread.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Request a full repaint of `hwnd`.
pub fn invalidate(hwnd: HWND) {
    // SAFETY: invalidates our own window.
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

/// Request a partial repaint of `dirty` inside `hwnd`.
pub fn invalidate_rect(hwnd: HWND, dirty: DirtyRect) {
    let rc = RECT {
        left: dirty.0,
        top: dirty.1,
        right: dirty.2,
        bottom: dirty.3,
    };
    // SAFETY: invalidates a local rectangle of our own window.
    unsafe {
        let _ = InvalidateRect(Some(hwnd), Some(&rc), false);
    }
}

/// Force a synchronous `WM_PAINT` on `hwnd`.
pub fn paint_now(hwnd: HWND) {
    // SAFETY: repaints our own window immediately.
    unsafe {
        let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_UPDATENOW);
    }
}

/// Read the window's normal position and maximized flag for settings persistence.
pub fn window_placement(hwnd: HWND) -> Option<WindowRect> {
    let mut wp = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: `wp.length` is initialized and `hwnd` is our own live window.
    unsafe {
        GetWindowPlacement(hwnd, &mut wp).ok()?;
    }
    let r = wp.rcNormalPosition;
    Some(WindowRect {
        x: r.left,
        y: r.top,
        width: (r.right - r.left).max(1),
        height: (r.bottom - r.top).max(1),
        maximized: wp.showCmd == SW_SHOWMAXIMIZED.0 as u32,
    })
}

/// Restore if minimized and bring `hwnd` to the foreground.
pub fn bring_to_front(hwnd: HWND) {
    // SAFETY: standard foreground activation on our own window.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn key_down(vk: u16) -> bool {
    // SAFETY: read-only keyboard state query.
    unsafe { (GetKeyState(i32::from(vk)) as u16 & 0x8000) != 0 }
}

fn unpack_pt(lp: LPARAM) -> (i32, i32) {
    (
        (lp.0 & 0xffff) as i16 as i32,
        ((lp.0 >> 16) & 0xffff) as i16 as i32,
    )
}

fn sync_hover_timer<T: Copy + Eq>(hwnd: HWND, shell: &mut ShellState<T>) {
    let want = shell.hover.needs_timer();
    if want && !shell.hover_timer_active {
        // SAFETY: starts a process-local 60 Hz timer on our own window.
        unsafe {
            let _ = SetTimer(Some(hwnd), HOVER_TIMER, HOVER_TIMER_MS, None);
        }
        shell.hover_timer_active = true;
        shell.hover_last_tick = Some(Instant::now());
    } else if !want && shell.hover_timer_active {
        // SAFETY: stops our hover timer so idle CPU returns to 0%.
        unsafe {
            let _ = KillTimer(Some(hwnd), HOVER_TIMER);
        }
        shell.hover_timer_active = false;
        shell.hover_last_tick = None;
    }
}

fn dismiss_tooltip<T: Copy + Eq>(hwnd: HWND, shell: &mut ShellState<T>) {
    reforge_win::popup::stop_timer(hwnd, TOOLTIP_TIMER);
    shell.tooltip.dismiss();
    shell.dwell = Dwell::default();
}

unsafe fn inner_ref<'a, H: AppHandler>(hwnd: HWND) -> Option<&'a WindowInner<H>> {
    // SAFETY: `GWLP_USERDATA` holds either 0 or the raw `Rc<WindowInner<H>>` attached in
    // `WM_NCCREATE` and released in `WM_NCDESTROY`.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const WindowInner<H>;
    if ptr.is_null() {
        None
    } else {
        // SAFETY: pointer remains valid until `WM_NCDESTROY` runs on this same thread.
        Some(unsafe { &*ptr })
    }
}

unsafe extern "system" fn wndproc<H: AppHandler>(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: `lp` points at `CREATESTRUCTW` supplied by `CreateWindowExW`.
        let cs = unsafe { &*(lp.0 as *const CREATESTRUCTW) };
        if !cs.lpCreateParams.is_null() {
            // SAFETY: attaches the `Rc::into_raw` pointer to this window.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            }
        }
        // SAFETY: default non-client creation.
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }

    if msg == WM_NCDESTROY {
        // SAFETY: extracts and clears the attached `Rc` pointer once, then drops it.
        let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *const WindowInner<H>;
        if !ptr.is_null() {
            // SAFETY: balances the `Rc::into_raw` performed in `AppWindow::create`.
            let _ = unsafe { Rc::from_raw(ptr) };
        }
        // SAFETY: default non-client teardown.
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }

    // SAFETY: reads the live `WindowInner<H>` attached to `hwnd`.
    let Some(inner) = (unsafe { inner_ref::<H>(hwnd) }) else {
        // SAFETY: no state attached yet.
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    };

    match msg {
        WM_GETOBJECT => {
            let provider = inner.shell.borrow().uia_provider;
            if let Some(provider) = provider
                && let Some(res) = uia::on_get_object(hwnd, wp, lp, provider)
            {
                return res;
            }
            // SAFETY: non-UIA object ids go to default handling.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_NCCALCSIZE
            if wp.0 != 0 && {
                let s = inner.shell.borrow();
                s.popup_flyout || s.custom_titlebar_h.is_some()
            } =>
        {
            if !inner.shell.borrow().popup_flyout {
                // SAFETY: Windows supplies a live NCCALCSIZE_PARAMS pointer when wParam != 0.
                let params = unsafe { &mut *(lp.0 as *mut NCCALCSIZE_PARAMS) };
                reforge_win::frame::client_rect(hwnd, &mut params.rgrc[0]);
            }
            LRESULT(0)
        }
        WM_ACTIVATE if inner.shell.borrow().popup_flyout => {
            let state = (wp.0 & 0xffff) as u32;
            if state == WA_INACTIVE {
                let dismiss = inner
                    .handler
                    .try_borrow()
                    .ok()
                    .is_some_and(|h| h.dismiss_on_deactivate());
                if dismiss {
                    // SAFETY: posts WM_CLOSE asynchronously to our own flyout window.
                    unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
            }
            LRESULT(0)
        }
        WM_NCACTIVATE if inner.shell.borrow().custom_titlebar_h.is_some() => LRESULT(-1),
        WM_NCHITTEST => {
            let titlebar_h = inner
                .shell
                .try_borrow()
                .ok()
                .and_then(|s| s.custom_titlebar_h);
            if let Some(titlebar_h) = titlebar_h {
                let (sx, sy) = unpack_pt(lp);
                let pt = POINT { x: sx, y: sy };
                if let Some(hit) = reforge_win::frame::resize_hit(hwnd, pt) {
                    return hit;
                }
                let cp = reforge_win::frame::client_point(hwnd, pt);
                let width = inner.shell.try_borrow().ok().map_or(0, |s| s.client.0);
                if let Some(hit) = caption_buttons_for(width).hit(cp.x, cp.y) {
                    return LRESULT(hit as isize);
                }
                if cp.y >= 0
                    && cp.y < titlebar_h
                    && inner
                        .handler
                        .try_borrow()
                        .ok()
                        .is_some_and(|h| h.is_caption_drag(cp.x, cp.y))
                {
                    return LRESULT(HTCAPTION as isize);
                }
                LRESULT(HTCLIENT as isize)
            } else {
                // SAFETY: standard hit-testing for windows without a custom title bar.
                unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
            }
        }
        WM_NCMOUSEMOVE => {
            if inner
                .shell
                .try_borrow()
                .ok()
                .is_some_and(|s| s.custom_titlebar_h.is_some())
            {
                let (sx, sy) = unpack_pt(lp);
                let cp = reforge_win::frame::client_point(hwnd, POINT { x: sx, y: sy });
                let dirty = if let Ok(mut shell) = inner.shell.try_borrow_mut() {
                    if !shell.nc_mouse_tracked {
                        reforge_win::frame::track_leave(hwnd, true);
                        shell.nc_mouse_tracked = true;
                    }
                    let buttons = caption_buttons_for(shell.client.0);
                    let next = buttons.hit(cp.x, cp.y);
                    if shell.hovered_caption != next {
                        shell.hovered_caption = next;
                        Some(buttons.bounds())
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(d) = dirty {
                    invalidate_rect(hwnd, d);
                }
                if matches!(wp.0 as u32, HTMINBUTTON | HTMAXBUTTON | HTCLOSE) {
                    return LRESULT(0);
                }
            }
            // SAFETY: default processing for non-caption non-client motion.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_NCMOUSELEAVE => {
            if inner
                .shell
                .try_borrow()
                .ok()
                .is_some_and(|s| s.custom_titlebar_h.is_some())
            {
                let dirty = if let Ok(mut shell) = inner.shell.try_borrow_mut() {
                    shell.nc_mouse_tracked = false;
                    if shell.hovered_caption.take().is_some() {
                        Some(caption_buttons_for(shell.client.0).bounds())
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(d) = dirty {
                    invalidate_rect(hwnd, d);
                }
                return LRESULT(0);
            }
            // SAFETY: default handling for windows without a custom title bar.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_NCLBUTTONDOWN
            if inner
                .shell
                .try_borrow()
                .ok()
                .is_some_and(|s| s.custom_titlebar_h.is_some())
                && matches!(wp.0 as u32, HTMINBUTTON | HTMAXBUTTON | HTCLOSE) =>
        {
            if let Ok(mut shell) = inner.shell.try_borrow_mut() {
                shell.pressed_caption = Some(wp.0 as u32);
            }
            reforge_win::frame::capture_mouse(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_NCLBUTTONUP => {
            let pressed = inner
                .shell
                .try_borrow_mut()
                .ok()
                .and_then(|mut s| s.pressed_caption.take());
            if let Some(hit) = pressed {
                let (rx, ry) = unpack_pt(lp);
                let cp = if msg == WM_NCLBUTTONUP {
                    reforge_win::frame::client_point(hwnd, POINT { x: rx, y: ry })
                } else {
                    POINT { x: rx, y: ry }
                };
                let width = inner.shell.try_borrow().ok().map_or(0, |s| s.client.0);
                reforge_win::frame::release_mouse();
                if caption_buttons_for(width).hit(cp.x, cp.y) == Some(hit) {
                    reforge_win::frame::caption_action(hwnd, hit);
                }
                return LRESULT(0);
            }
            let custom = inner
                .handler
                .try_borrow_mut()
                .ok()
                .and_then(|mut h| h.on_user_message(hwnd, msg, wp, lp));
            match custom {
                Some(res) => res,
                // SAFETY: default handling when neither caption drag nor handler consumed it.
                None => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
            }
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            let had_pressed = inner
                .shell
                .try_borrow_mut()
                .ok()
                .and_then(|mut s| s.pressed_caption.take())
                .is_some();
            if had_pressed {
                if msg == WM_CANCELMODE {
                    reforge_win::frame::release_mouse();
                }
                return LRESULT(0);
            }
            let custom = inner
                .handler
                .try_borrow_mut()
                .ok()
                .and_then(|mut h| h.on_user_message(hwnd, msg, wp, lp));
            match custom {
                Some(res) => res,
                // SAFETY: default handling for non-caption capture changes.
                None => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
            }
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let w = (lp.0 & 0xffff) as i32;
            let h = ((lp.0 >> 16) & 0xffff) as i32;
            if w > 0 && h > 0 {
                if let Ok(mut shell) = inner.shell.try_borrow_mut() {
                    shell.client = (w, h);
                    if let Ok(c) = Canvas::new(w, h) {
                        shell.canvas = c;
                    }
                    shell.hover.clear();
                    sync_hover_timer(hwnd, &mut shell);
                    dismiss_tooltip(hwnd, &mut shell);
                }
                if let Ok(mut handler) = inner.handler.try_borrow_mut() {
                    handler.on_resize(hwnd, w, h);
                }
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: standard BeginPaint/EndPaint bracket on our own window.
            unsafe {
                let hdc = BeginPaint(hwnd, &mut ps);
                if let (Ok(mut shell), Ok(mut handler)) =
                    (inner.shell.try_borrow_mut(), inner.handler.try_borrow_mut())
                {
                    let (w, h) = shell.client;
                    let pr = ps.rcPaint;
                    let dirty = if pr.left == 0 && pr.top == 0 && pr.right >= w && pr.bottom >= h {
                        None
                    } else if pr.right > pr.left && pr.bottom > pr.top {
                        Some((pr.left, pr.top, pr.right, pr.bottom))
                    } else {
                        None
                    };
                    let ShellState {
                        ref mut canvas,
                        ref hover,
                        hovered_caption,
                        ..
                    } = *shell;
                    let mut ctx = PaintCtx {
                        canvas,
                        width: w,
                        height: h,
                        hover,
                        dirty,
                        hovered_caption,
                        maximized: reforge_win::frame::maximized(hwnd),
                    };
                    handler.paint(&mut ctx);
                    if let Some((x0, y0, x1, y1)) = dirty {
                        shell.canvas.present_rect(hdc, x0, y0, x1 - x0, y1 - y0);
                    } else {
                        shell.canvas.present(hdc);
                    }
                }
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = unpack_pt(lp);
            if let Ok(mut handler) = inner.handler.try_borrow_mut() {
                handler.on_mouse_move(hwnd, x, y);
            }
            let target = inner
                .handler
                .try_borrow()
                .ok()
                .and_then(|h| h.hover_at(x, y));
            let tip_key = inner
                .handler
                .try_borrow()
                .ok()
                .and_then(|h| h.tooltip_at(x, y).map(|(k, _, _)| k));
            if let Ok(mut shell) = inner.shell.try_borrow_mut() {
                if shell.hovered_caption.take().is_some() {
                    invalidate_rect(hwnd, caption_buttons_for(shell.client.0).bounds());
                }
                if !shell.mouse_tracked {
                    reforge_win::frame::track_leave(hwnd, false);
                    shell.mouse_tracked = true;
                }
                let res = shell.hover.set_target(target);
                sync_hover_timer(hwnd, &mut shell);
                if let Some(dirty) = res.dirty {
                    invalidate_rect(hwnd, dirty);
                }
                if is_suppressed() {
                    dismiss_tooltip(hwnd, &mut shell);
                } else {
                    if shell.dwell.current() != tip_key {
                        shell.tooltip.dismiss();
                        reforge_win::popup::stop_timer(hwnd, TOOLTIP_TIMER);
                    }
                    shell.tooltip_pt = (x, y);
                    if shell.dwell.hover(tip_key) {
                        reforge_win::popup::arm_timer(hwnd, TOOLTIP_TIMER, DWELL_MS);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut shell) = inner.shell.try_borrow_mut() {
                shell.mouse_tracked = false;
                let res = shell.hover.set_target(None);
                sync_hover_timer(hwnd, &mut shell);
                if let Some(dirty) = res.dirty {
                    invalidate_rect(hwnd, dirty);
                }
                dismiss_tooltip(hwnd, &mut shell);
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == HOVER_TIMER => {
            let dirty = if let Ok(mut shell) = inner.shell.try_borrow_mut() {
                let now = Instant::now();
                let dt_ms = shell
                    .hover_last_tick
                    .map(|prev| (now.duration_since(prev).as_secs_f32() * 1000.0).clamp(1.0, 50.0))
                    .unwrap_or(HOVER_TIMER_MS as f32);
                shell.hover_last_tick = Some(now);
                let tick = shell.hover.tick(dt_ms);
                if !tick.keep_running {
                    sync_hover_timer(hwnd, &mut shell);
                }
                tick.dirty
            } else {
                None
            };
            if let Some(dirty) = dirty {
                invalidate_rect(hwnd, dirty);
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == TOOLTIP_TIMER => {
            reforge_win::popup::stop_timer(hwnd, TOOLTIP_TIMER);
            let show_req = if let Ok(mut shell) = inner.shell.try_borrow_mut() {
                if is_suppressed() {
                    None
                } else if let Some(key) = shell.dwell.fire() {
                    let (x, y) = shell.tooltip_pt;
                    inner.handler.try_borrow().ok().and_then(|h| {
                        let (cur_key, lines, style) = h.tooltip_at(x, y)?;
                        if cur_key != key {
                            return None;
                        }
                        // Control tooltips go by the pointer itself, the others below it.
                        let mut pt = match style {
                            TooltipStyle::Chrome => POINT { x, y },
                            TooltipStyle::InfoTip | TooltipStyle::Help | TooltipStyle::Caption => {
                                POINT {
                                    x: x + 16,
                                    y: y + 24,
                                }
                            }
                        };
                        // SAFETY: converts local client coordinates of our own window to screen.
                        unsafe {
                            let _ = ClientToScreen(hwnd, &mut pt);
                        }
                        Some((pt, lines, style))
                    })
                } else {
                    None
                }
            } else {
                None
            };
            if let Some((at, lines, style)) = show_req {
                let mut popup = TooltipPopup::default();
                let shown = match style {
                    TooltipStyle::Chrome => popup.show_at_pointer(hwnd, at, &lines, style),
                    TooltipStyle::InfoTip | TooltipStyle::Help | TooltipStyle::Caption => {
                        popup.show(hwnd, at, &lines, style)
                    }
                };
                if shown && let Ok(mut shell) = inner.shell.try_borrow_mut() {
                    shell.tooltip = popup;
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            if let Ok(mut shell) = inner.shell.try_borrow_mut() {
                dismiss_tooltip(hwnd, &mut shell);
            }
            let (x, y) = unpack_pt(lp);
            if let Ok(mut handler) = inner.handler.try_borrow_mut() {
                handler.on_click(hwnd, x, y, msg == WM_LBUTTONDBLCLK);
            }
            LRESULT(0)
        }
        WM_CONTEXTMENU => {
            if let Ok(mut shell) = inner.shell.try_borrow_mut() {
                dismiss_tooltip(hwnd, &mut shell);
            }
            let (x, y) = unpack_pt(lp);
            let pt = POINT { x, y };
            // Borrow handler briefly to build the menu, drop the borrow before pumping modal loop.
            let spec = inner
                .handler
                .try_borrow_mut()
                .ok()
                .and_then(|mut h| h.context_menu(hwnd, pt));
            if let Some(spec) = spec
                && let Ok(Some(id)) = flyout_menu::show(hwnd, pt, false, spec)
                && let Ok(mut handler) = inner.handler.try_borrow_mut()
            {
                handler.on_menu_choice(hwnd, id);
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if let Ok(mut shell) = inner.shell.try_borrow_mut() {
                dismiss_tooltip(hwnd, &mut shell);
            }
            let handled = inner.handler.try_borrow_mut().ok().is_some_and(|mut h| {
                h.on_key(
                    hwnd,
                    wp.0 as u16,
                    key_down(VK_CONTROL.0),
                    key_down(VK_SHIFT.0),
                    key_down(VK_MENU.0),
                )
            });
            if handled {
                LRESULT(0)
            } else {
                // SAFETY: unhandled keys go to default window procedure.
                unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
            }
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) as u16 as i16) as i32;
            if let Ok(mut handler) = inner.handler.try_borrow_mut() {
                handler.on_wheel(hwnd, delta, key_down(VK_CONTROL.0), key_down(VK_SHIFT.0));
            }
            LRESULT(0)
        }
        WM_COPYDATA => {
            let (magic, popup) = {
                let s = inner.shell.borrow();
                (s.single_instance_magic, s.popup_flyout)
            };
            if let Some(magic) = magic
                && let Some(payload) = single::parse_message(lp, magic)
            {
                let accepted = inner
                    .handler
                    .try_borrow_mut()
                    .ok()
                    .is_some_and(|mut h| h.on_copy_data(hwnd, &payload));
                if accepted {
                    // SAFETY: checks whether our own window is still visible before activating it
                    // (a popup flyout handling "toggle" hides itself and posts WM_CLOSE).
                    let should_activate = !popup || unsafe { IsWindowVisible(hwnd).as_bool() };
                    if should_activate {
                        bring_to_front(hwnd);
                    }
                    return LRESULT(1);
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let placement = window_placement(hwnd);
            if let Ok(mut handler) = inner.handler.try_borrow_mut() {
                handler.on_close(hwnd, placement);
            }
            // SAFETY: default WM_CLOSE destroys the window.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_DESTROY => {
            let quit = if let Ok(mut shell) = inner.shell.try_borrow_mut() {
                if shell.hover_timer_active {
                    // SAFETY: stops hover timer on window teardown.
                    unsafe {
                        let _ = KillTimer(Some(hwnd), HOVER_TIMER);
                    }
                    shell.hover_timer_active = false;
                }
                dismiss_tooltip(hwnd, &mut shell);
                if shell.uia_provider.is_some() {
                    uia::on_destroy(hwnd);
                }
                shell.quit_on_destroy
            } else {
                false
            };
            if quit {
                // SAFETY: ends the thread's message loop.
                unsafe { PostQuitMessage(0) };
            }
            LRESULT(0)
        }
        _ => {
            let custom = inner
                .handler
                .try_borrow_mut()
                .ok()
                .and_then(|mut h| h.on_user_message(hwnd, msg, wp, lp));
            match custom {
                Some(res) => res,
                // SAFETY: default handling for every other message.
                None => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
            }
        }
    }
}
