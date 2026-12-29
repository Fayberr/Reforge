//! Generic UI Automation (UIA) server-side provider scaffolding.
//!
//! Reforge windows draw their own controls onto one bitmap, so screen readers, voice control and
//! automated tests need a UIA provider to see the control tree. A program implements [`Provider`]
//! to describe its controls by integer id (`i32`, with [`ROOT_ID`] for the top-level window) and
//! forwards `WM_GETOBJECT` / `WM_DESTROY` here.

/// Default runtime id code reserved for the root window fragment.
pub const ROOT_ID: i32 = 1;

/// `UiaRootObjectId`: the `WM_GETOBJECT` request for the window's own provider.
pub const UIA_ROOT_OBJECT_ID: i32 = -25;

/// First integer of every fragment runtime id returned by `GetRuntimeId`.
pub const RUNTIME_ID_PREFIX: i32 = 3;

/// Description of one control in the UIA tree.
///
/// For the root window (`id == provider.root_id()`), `rect` is in screen coordinates (as returned
/// by [`root_info`]). For every descendant, `rect` is in window coordinates before subtracting
/// `provider.client_x_offset()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeInfo {
    pub name: String,
    pub control_type: i32,
    pub automation_id: &'static str,
    pub rect: (i32, i32, i32, i32),
    pub enabled: bool,
    pub selected: Option<bool>,
    pub value: Option<String>,
    pub invokable: bool,
    pub focusable: bool,
    pub offscreen: bool,
    pub read_only: bool,
}

impl NodeInfo {
    pub fn new(
        name: impl Into<String>,
        control_type: i32,
        automation_id: &'static str,
        rect: (i32, i32, i32, i32),
    ) -> Self {
        Self {
            name: name.into(),
            control_type,
            automation_id,
            rect,
            enabled: true,
            selected: None,
            value: None,
            invokable: false,
            focusable: false,
            offscreen: false,
            read_only: true,
        }
    }
}

/// Bounding box enclosing every rectangle in `rects`.
pub fn union_rects(rects: impl Iterator<Item = (i32, i32, i32, i32)>) -> (i32, i32, i32, i32) {
    rects.fold((i32::MAX, i32::MAX, i32::MIN, i32::MIN), |a, r| {
        (a.0.min(r.0), a.1.min(r.1), a.2.max(r.2), a.3.max(r.3))
    })
}

#[cfg(windows)]
mod native {
    use windows::{
        Win32::{
            Foundation::{E_FAIL, E_INVALIDARG, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
            Graphics::Gdi::ClientToScreen,
            System::{
                Com::SAFEARRAY,
                Ole::{SafeArrayAccessData, SafeArrayCreateVector, SafeArrayUnaccessData},
                Variant::{VARIANT, VT_I4},
            },
            UI::{
                Accessibility::{
                    IInvokeProvider, IInvokeProvider_Impl, IRawElementProviderFragment,
                    IRawElementProviderFragment_Impl, IRawElementProviderFragmentRoot,
                    IRawElementProviderFragmentRoot_Impl, IRawElementProviderSimple,
                    IRawElementProviderSimple_Impl, ISelectionItemProvider,
                    ISelectionItemProvider_Impl, IValueProvider, IValueProvider_Impl,
                    NavigateDirection, NavigateDirection_FirstChild, NavigateDirection_LastChild,
                    NavigateDirection_NextSibling, NavigateDirection_Parent,
                    NavigateDirection_PreviousSibling, ProviderOptions,
                    ProviderOptions_ServerSideProvider, ProviderOptions_UseComThreading,
                    UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId, UIA_InvokePatternId,
                    UIA_IsEnabledPropertyId, UIA_IsKeyboardFocusablePropertyId,
                    UIA_IsOffscreenPropertyId, UIA_NamePropertyId, UIA_PATTERN_ID, UIA_PROPERTY_ID,
                    UIA_SelectionItemIsSelectedPropertyId, UIA_SelectionItemPatternId,
                    UIA_ValueIsReadOnlyPropertyId, UIA_ValuePatternId, UIA_ValueValuePropertyId,
                    UIA_WindowControlTypeId, UiaHostProviderFromHwnd, UiaRect,
                    UiaReturnRawElementProvider,
                },
                WindowsAndMessaging::{GetWindowRect, GetWindowTextW},
            },
        },
        core::{BSTR, ComObject, Error, IUnknown, IUnknownImpl, PCWSTR, Result, implement},
    };

    use super::{NodeInfo, ROOT_ID, RUNTIME_ID_PREFIX, UIA_ROOT_OBJECT_ID};

    /// Common UIA control type ids re-exported as plain `i32` values for [`NodeInfo::control_type`].
    pub mod control {
        use windows::Win32::UI::Accessibility::*;

        pub const WINDOW: i32 = UIA_WindowControlTypeId.0;
        pub const BUTTON: i32 = UIA_ButtonControlTypeId.0;
        pub const CHECKBOX: i32 = UIA_CheckBoxControlTypeId.0;
        pub const EDIT: i32 = UIA_EditControlTypeId.0;
        pub const HEADER: i32 = UIA_HeaderControlTypeId.0;
        pub const HEADER_ITEM: i32 = UIA_HeaderItemControlTypeId.0;
        pub const LIST: i32 = UIA_ListControlTypeId.0;
        pub const LIST_ITEM: i32 = UIA_ListItemControlTypeId.0;
        pub const PANE: i32 = UIA_PaneControlTypeId.0;
        pub const RADIO_BUTTON: i32 = UIA_RadioButtonControlTypeId.0;
        pub const STATUS_BAR: i32 = UIA_StatusBarControlTypeId.0;
        pub const TAB: i32 = UIA_TabControlTypeId.0;
        pub const TAB_ITEM: i32 = UIA_TabItemControlTypeId.0;
        pub const TEXT: i32 = UIA_TextControlTypeId.0;
        pub const TOOLBAR: i32 = UIA_ToolBarControlTypeId.0;
    }

    /// Application-specific tree and actions behind the COM UIA provider.
    ///
    /// UI Automation calls every method on the window's own thread (`UseComThreading`).
    pub trait Provider: Send + Sync + 'static {
        fn describe(&self, hwnd: HWND, id: i32) -> Option<NodeInfo>;
        fn children(&self, hwnd: HWND, id: i32) -> Vec<i32>;
        fn parent(&self, id: i32) -> Option<i32>;

        fn root_id(&self) -> i32 {
            ROOT_ID
        }

        /// Horizontal offset subtracted from child `rect` coordinates before `ClientToScreen`.
        fn client_x_offset(&self) -> i32 {
            0
        }

        fn focus_id(&self, _hwnd: HWND) -> i32 {
            self.root_id()
        }

        fn invoke(&self, _hwnd: HWND, _id: i32) -> Result<()> {
            Err(Error::from(E_FAIL))
        }

        fn select(&self, _hwnd: HWND, _id: i32) -> Result<()> {
            Err(Error::from(E_INVALIDARG))
        }

        fn add_to_selection(&self, _hwnd: HWND, _id: i32) -> Result<()> {
            Err(Error::from(E_INVALIDARG))
        }

        fn remove_from_selection(&self, _hwnd: HWND, _id: i32) -> Result<()> {
            Err(Error::from(E_INVALIDARG))
        }

        fn selection_container(&self, _hwnd: HWND, _id: i32) -> i32 {
            self.root_id()
        }
    }

    /// Read the top-level window title.
    pub fn window_title(hwnd: HWND) -> String {
        let mut buffer = [0u16; 512];
        // SAFETY: `buffer` outlives the call and `hwnd` is our own live window.
        let len = unsafe { GetWindowTextW(hwnd, &mut buffer) };
        String::from_utf16_lossy(&buffer[..len.max(0) as usize])
    }

    /// Standard [`NodeInfo`] for the root window (`GetWindowRect` + `GetWindowTextW`).
    pub fn root_info(hwnd: HWND) -> Option<NodeInfo> {
        let mut rect = RECT::default();
        // SAFETY: our own live window and a local out structure.
        unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
        Some(NodeInfo::new(
            window_title(hwnd),
            UIA_WindowControlTypeId.0,
            "",
            (rect.left, rect.top, rect.right, rect.bottom),
        ))
    }

    /// Convert a node's rectangle into screen pixels for UIA.
    pub fn screen_rect(
        hwnd: HWND,
        is_root: bool,
        client_x_offset: i32,
        rect: (i32, i32, i32, i32),
    ) -> UiaRect {
        let (l, t, r, b) = if is_root {
            rect
        } else {
            let mut origin = POINT { x: 0, y: 0 };
            // SAFETY: our own live window and a local point.
            let _ = unsafe { ClientToScreen(hwnd, &mut origin) };
            (
                rect.0 - client_x_offset + origin.x,
                rect.1 + origin.y,
                rect.2 - client_x_offset + origin.x,
                rect.3 + origin.y,
            )
        };
        UiaRect {
            left: f64::from(l),
            top: f64::from(t),
            width: f64::from((r - l).max(0)),
            height: f64::from((b - t).max(0)),
        }
    }

    fn runtime_id(code: i32) -> Result<*mut SAFEARRAY> {
        // SAFETY: creates a two-element 32-bit integer SAFEARRAY, writes both slots, and hands
        // ownership to the COM caller.
        unsafe {
            let array = SafeArrayCreateVector(VT_I4, 0, 2);
            if array.is_null() {
                return Err(Error::from(E_FAIL));
            }
            let mut data = std::ptr::null_mut();
            SafeArrayAccessData(array, &mut data)?;
            let values = data.cast::<i32>();
            values.write(RUNTIME_ID_PREFIX);
            values.add(1).write(code);
            SafeArrayUnaccessData(array)?;
            Ok(array)
        }
    }

    #[implement(
        IRawElementProviderSimple,
        IRawElementProviderFragment,
        IRawElementProviderFragmentRoot,
        IInvokeProvider,
        ISelectionItemProvider,
        IValueProvider,
        Agile = false
    )]
    struct Element {
        hwnd: isize,
        id: i32,
        provider: &'static dyn Provider,
    }

    impl Element {
        fn fragment(
            hwnd: HWND,
            id: i32,
            provider: &'static dyn Provider,
        ) -> IRawElementProviderFragment {
            ComObject::new(Element {
                hwnd: hwnd.0 as isize,
                id,
                provider,
            })
            .to_interface()
        }

        fn simple(
            hwnd: HWND,
            id: i32,
            provider: &'static dyn Provider,
        ) -> IRawElementProviderSimple {
            ComObject::new(Element {
                hwnd: hwnd.0 as isize,
                id,
                provider,
            })
            .to_interface()
        }

        fn window(&self) -> HWND {
            HWND(self.hwnd as *mut std::ffi::c_void)
        }

        fn is_root(&self) -> bool {
            self.id == self.provider.root_id()
        }

        fn info(&self) -> Result<NodeInfo> {
            self.provider
                .describe(self.window(), self.id)
                .ok_or_else(|| Error::from(E_FAIL))
        }
    }

    #[allow(non_snake_case)]
    impl IRawElementProviderSimple_Impl for Element_Impl {
        fn ProviderOptions(&self) -> Result<ProviderOptions> {
            Ok(ProviderOptions(
                ProviderOptions_ServerSideProvider.0 | ProviderOptions_UseComThreading.0,
            ))
        }

        fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
            let info = self.info()?;
            let object: ComObject<Element> = self.to_object();
            let found: Option<IUnknown> = if pattern == UIA_InvokePatternId && info.invokable {
                Some(object.to_interface::<IInvokeProvider>().into())
            } else if pattern == UIA_SelectionItemPatternId && info.selected.is_some() {
                Some(object.to_interface::<ISelectionItemProvider>().into())
            } else if pattern == UIA_ValuePatternId && info.value.is_some() {
                Some(object.to_interface::<IValueProvider>().into())
            } else {
                None
            };
            found.ok_or_else(Error::empty)
        }

        fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
            let info = self.info()?;
            Ok(match property {
                p if p == UIA_NamePropertyId => VARIANT::from(BSTR::from(info.name.as_str())),
                p if p == UIA_ControlTypePropertyId => VARIANT::from(info.control_type),
                p if p == UIA_AutomationIdPropertyId => {
                    VARIANT::from(BSTR::from(info.automation_id))
                }
                p if p == UIA_IsEnabledPropertyId => VARIANT::from(info.enabled),
                p if p == UIA_IsKeyboardFocusablePropertyId => VARIANT::from(info.focusable),
                p if p == UIA_IsOffscreenPropertyId => VARIANT::from(info.offscreen),
                p if p == UIA_SelectionItemIsSelectedPropertyId => {
                    VARIANT::from(info.selected.unwrap_or(false))
                }
                p if p == UIA_ValueValuePropertyId => match &info.value {
                    Some(value) => VARIANT::from(BSTR::from(value.as_str())),
                    None => VARIANT::default(),
                },
                p if p == UIA_ValueIsReadOnlyPropertyId => VARIANT::from(info.read_only),
                _ => VARIANT::default(),
            })
        }

        fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
            if self.is_root() {
                // SAFETY: our own live window.
                unsafe { UiaHostProviderFromHwnd(self.window()) }
            } else {
                Err(Error::empty())
            }
        }
    }

    #[allow(non_snake_case)]
    impl IRawElementProviderFragment_Impl for Element_Impl {
        fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
            let hwnd = self.window();
            let target = match direction {
                d if d == NavigateDirection_Parent => self.provider.parent(self.id),
                d if d == NavigateDirection_FirstChild => {
                    self.provider.children(hwnd, self.id).first().copied()
                }
                d if d == NavigateDirection_LastChild => {
                    self.provider.children(hwnd, self.id).last().copied()
                }
                d if d == NavigateDirection_NextSibling
                    || d == NavigateDirection_PreviousSibling =>
                {
                    let siblings = self
                        .provider
                        .parent(self.id)
                        .map(|p| self.provider.children(hwnd, p))
                        .unwrap_or_default();
                    let at = siblings.iter().position(|&s| s == self.id);
                    match (at, d == NavigateDirection_NextSibling) {
                        (Some(i), true) => siblings.get(i + 1).copied(),
                        (Some(i), false) => i.checked_sub(1).and_then(|j| siblings.get(j).copied()),
                        _ => None,
                    }
                }
                _ => None,
            };
            target
                .map(|id| Element::fragment(hwnd, id, self.provider))
                .ok_or_else(Error::empty)
        }

        fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
            if self.is_root() {
                return Err(Error::empty());
            }
            runtime_id(self.id)
        }

        fn BoundingRectangle(&self) -> Result<UiaRect> {
            let info = self.info()?;
            Ok(screen_rect(
                self.window(),
                self.is_root(),
                self.provider.client_x_offset(),
                info.rect,
            ))
        }

        fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
            Err(Error::empty())
        }

        fn SetFocus(&self) -> Result<()> {
            Ok(())
        }

        fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
            Ok(ComObject::new(Element {
                hwnd: self.hwnd,
                id: self.provider.root_id(),
                provider: self.provider,
            })
            .to_interface())
        }
    }

    #[allow(non_snake_case)]
    impl IRawElementProviderFragmentRoot_Impl for Element_Impl {
        fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
            let hwnd = self.window();
            let offset = self.provider.client_x_offset();
            let root = self.provider.root_id();
            let mut found = root;
            'down: loop {
                for child in self.provider.children(hwnd, found) {
                    let Some(info) = self.provider.describe(hwnd, child) else {
                        continue;
                    };
                    let rect = screen_rect(hwnd, child == root, offset, info.rect);
                    if x >= rect.left
                        && x < rect.left + rect.width
                        && y >= rect.top
                        && y < rect.top + rect.height
                    {
                        found = child;
                        continue 'down;
                    }
                }
                break;
            }
            Ok(Element::fragment(hwnd, found, self.provider))
        }

        fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
            let hwnd = self.window();
            Ok(Element::fragment(
                hwnd,
                self.provider.focus_id(hwnd),
                self.provider,
            ))
        }
    }

    #[allow(non_snake_case)]
    impl IInvokeProvider_Impl for Element_Impl {
        fn Invoke(&self) -> Result<()> {
            self.provider.invoke(self.window(), self.id)
        }
    }

    #[allow(non_snake_case)]
    impl ISelectionItemProvider_Impl for Element_Impl {
        fn Select(&self) -> Result<()> {
            self.provider.select(self.window(), self.id)
        }

        fn AddToSelection(&self) -> Result<()> {
            self.provider.add_to_selection(self.window(), self.id)
        }

        fn RemoveFromSelection(&self) -> Result<()> {
            self.provider.remove_from_selection(self.window(), self.id)
        }

        fn IsSelected(&self) -> Result<windows::core::BOOL> {
            Ok(self.info()?.selected.unwrap_or(false).into())
        }

        fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
            let container = self.provider.selection_container(self.window(), self.id);
            Ok(Element::simple(self.window(), container, self.provider))
        }
    }

    #[allow(non_snake_case)]
    impl IValueProvider_Impl for Element_Impl {
        fn SetValue(&self, _value: &PCWSTR) -> Result<()> {
            Err(Error::from(E_FAIL))
        }

        fn Value(&self) -> Result<BSTR> {
            Ok(BSTR::from(self.info()?.value.unwrap_or_default().as_str()))
        }

        fn IsReadOnly(&self) -> Result<windows::core::BOOL> {
            Ok(self.info()?.read_only.into())
        }
    }

    /// `WM_GETOBJECT`: hand UI Automation the window's provider. `None` leaves the message to
    /// `DefWindowProcW` for non-UIA object ids.
    pub fn on_get_object(
        hwnd: HWND,
        wparam: WPARAM,
        lparam: LPARAM,
        provider: &'static dyn Provider,
    ) -> Option<LRESULT> {
        if lparam.0 as i32 != UIA_ROOT_OBJECT_ID {
            return None;
        }
        let root = Element::simple(hwnd, provider.root_id(), provider);
        // SAFETY: our own live window; UI Automation takes its own COM reference.
        Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &root) })
    }

    /// Disconnect the window's UIA providers before destruction (`WM_DESTROY`).
    pub fn on_destroy(hwnd: HWND) {
        // SAFETY: documented way to disconnect UIA providers for a closing window.
        unsafe {
            let _ = UiaReturnRawElementProvider(
                hwnd,
                WPARAM(0),
                LPARAM(0),
                None::<&IRawElementProviderSimple>,
            );
        }
    }
}

#[cfg(windows)]
pub use native::{
    Provider, control, on_destroy, on_get_object, root_info, screen_rect, window_title,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn union_rects_combines_bounds() {
        assert_eq!(
            union_rects([(1, 2, 5, 6), (0, 3, 4, 9)].into_iter()),
            (0, 2, 5, 9)
        );
    }

    #[test]
    fn node_info_defaults() {
        let n = NodeInfo::new("Button", 50000, "btn", (0, 0, 80, 28));
        assert!(n.enabled);
        assert!(n.read_only);
        assert!(!n.invokable);
        assert_eq!(n.selected, None);
    }
}
