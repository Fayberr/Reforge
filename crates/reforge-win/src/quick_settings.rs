//! Windows Quick Settings backend: read-only system snapshots and interactive controls.
//!
//! Portable data types and pure helper functions compile and are unit-tested on every host.
//! On Windows, `query_snapshot()` reads audio endpoints and per-app sessions (WASAPI),
//! network adapters and airplane mode (IP Helper + Registry), Bluetooth radio/devices
//! (dynamically loaded `BluetoothAPIs.dll`), power/battery/scheme status, display topology
//! (`QueryDisplayConfig`), Night Light (CloudStore registry), and work area.
//! Optional monitor brightness probing (`dxva2.dll` DDC/CI) is exposed separately via
//! `query_monitor_brightness()` so callers can keep flyout opening latency independent of
//! slow external monitor I2C buses.

/// An active audio render endpoint (speakers, headphones, HDMI monitor, etc.).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// An active per-application audio session on the default render endpoint.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioSession {
    pub pid: u32,
    pub name: String,
    pub volume_pct: u8,
    pub muted: bool,
    pub is_system: bool,
}

/// Audio subsystem snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioSnapshot {
    pub volume_pct: u8,
    pub muted: bool,
    pub default_device_name: String,
    pub devices: Vec<AudioDevice>,
    pub sessions: Vec<AudioSession>,
    pub available: bool,
}

/// Broad classification of a network adapter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NetKind {
    Ethernet,
    Wifi,
    #[default]
    Other,
}

/// Metadata for a single physical/non-virtual network adapter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetAdapterInfo {
    pub name: String,
    pub description: String,
    pub kind: NetKind,
    pub connected: bool,
    pub link_mbps: u64,
    pub ipv4: String,
}

/// Network subsystem snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkSnapshot {
    pub connected: bool,
    pub primary_label: String,
    pub primary_kind: NetKind,
    pub airplane_mode: bool,
    pub adapters: Vec<NetAdapterInfo>,
}

/// Paired or connected Bluetooth device metadata.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BluetoothDeviceInfo {
    pub name: String,
    pub connected: bool,
    pub remembered: bool,
}

/// Bluetooth subsystem snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BluetoothSnapshot {
    pub radio_present: bool,
    pub radio_on: bool,
    pub devices: Vec<BluetoothDeviceInfo>,
}

/// Windows power scheme classification.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PowerMode {
    BestEfficiency,
    #[default]
    Balanced,
    BestPerformance,
    Custom(String),
}

/// Power, battery, and active scheme snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PowerSnapshot {
    pub has_battery: bool,
    pub battery_pct: Option<u8>,
    pub on_ac: bool,
    pub energy_saver: bool,
    pub mode: PowerMode,
    pub scheme_name: String,
}

/// Active multi-monitor projection topology.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DisplayTopology {
    PcScreenOnly,
    Duplicate,
    Extend,
    SecondScreenOnly,
    #[default]
    Unknown,
}

/// Display, topology, brightness, and Night Light snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplaySnapshot {
    pub monitor_count: u32,
    pub topology: DisplayTopology,
    pub brightness_pct: Option<u8>,
    pub night_light_on: bool,
}

/// Combined snapshot rendered by the Quick Settings flyout.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuickSettingsSnapshot {
    pub audio: AudioSnapshot,
    pub network: NetworkSnapshot,
    pub bluetooth: BluetoothSnapshot,
    pub power: PowerSnapshot,
    pub display: DisplaySnapshot,
    /// Work area `(left, top, right, bottom)` in virtual screen pixels.
    pub work_area: (i32, i32, i32, i32),
}

// Known Windows power scheme GUIDs (lowercase, hyphenated).
const GUID_POWER_SAVER: &str = "a1841308-3541-4fab-bc81-f71556f20b4a";
const GUID_BALANCED: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
const GUID_HIGH_PERF: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
const GUID_ULTIMATE_PERF: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";

// IANA interface types (matching Win32 IF_TYPE_* constants).
const IF_TYPE_ETHERNET_CSMACD: u32 = 6;
const IF_TYPE_IEEE80211: u32 = 71;

/// Compute the bottom-right anchored rectangle `(left, top, right, bottom)` for a flyout inside
/// `work_area = (wa_left, wa_top, wa_right, wa_bottom)` with `margin` pixels of inset.
///
/// If the requested flyout size exceeds the available work area minus margins, the top-left edge
/// is clamped inside the work area so the flyout title and upper controls remain reachable.
pub fn anchor_flyout_rect(
    work_area: (i32, i32, i32, i32),
    flyout_w: i32,
    flyout_h: i32,
    margin: i32,
) -> (i32, i32, i32, i32) {
    let (wa_left, wa_top, wa_right, wa_bottom) = work_area;
    let w = flyout_w.max(0);
    let h = flyout_h.max(0);
    let m = margin.max(0);

    let max_right = wa_right.saturating_sub(m);
    let max_bottom = wa_bottom.saturating_sub(m);

    let min_left = wa_left.saturating_add(m).min(wa_right);
    let min_top = wa_top.saturating_add(m).min(wa_bottom);

    let left = max_right.saturating_sub(w).max(min_left);
    let top = max_bottom.saturating_sub(h).max(min_top);
    let right = left.saturating_add(w).min(wa_right);
    let bottom = top.saturating_add(h).min(wa_bottom);

    (left, top, right, bottom)
}

/// Return the Segoe Fluent Icons glyph matching the current volume level and mute state.
pub fn volume_glyph(pct: u8, muted: bool) -> &'static str {
    if muted || pct == 0 {
        "\u{E74F}" // Mute
    } else if pct <= 33 {
        "\u{E993}" // Volume1
    } else if pct <= 66 {
        "\u{E994}" // Volume2
    } else {
        "\u{E995}" // Volume3
    }
}

/// Parse the Windows 10/11 CloudStore `bluelightreductionstate` `Data` binary value.
///
/// In the documented Windows 10/11 format, when Night Light is active the payload includes the
/// two-byte enable marker `0x10 0x00` at bytes `23..25` (with `bytes.len() >= 25`). When disabled,
/// those two bytes are absent/shifted and the state blob is shorter.
pub fn parse_night_light_cloudstore(bytes: &[u8]) -> bool {
    bytes.len() >= 25 && bytes[23] == 0x10 && bytes[24] == 0x00
}

/// Format a network link speed given in bits per second as a concise localized rate string.
/// Returns an empty string for `0` or `u64::MAX` (Windows' sentinel for unknown speed).
pub fn format_link_speed(bps: u64) -> String {
    if bps == 0 || bps == u64::MAX {
        return String::new();
    }
    if bps >= 1_000_000_000 {
        let gbps_tenths = (bps + 50_000_000) / 100_000_000;
        let whole = gbps_tenths / 10;
        let frac = gbps_tenths % 10;
        if frac == 0 {
            format!("{whole} Gbit/s")
        } else {
            format!("{whole},{frac} Gbit/s")
        }
    } else if bps >= 1_000_000 {
        let mbps = (bps + 500_000) / 1_000_000;
        format!("{mbps} Mbit/s")
    } else if bps >= 1_000 {
        let kbps = (bps + 500) / 1_000;
        format!("{kbps} Kbit/s")
    } else {
        format!("{bps} bit/s")
    }
}

/// Classify a network adapter into `Ethernet`, `Wifi`, or `Other` using its IANA `IfType` and
/// driver description.
pub fn classify_adapter(if_type: u32, desc: &str) -> NetKind {
    let lower = desc.to_ascii_lowercase();
    let looks_wifi = lower.contains("wi-fi")
        || lower.contains("wifi")
        || lower.contains("wireless")
        || lower.contains("wlan")
        || lower.contains("802.11");

    match if_type {
        IF_TYPE_IEEE80211 => NetKind::Wifi,
        IF_TYPE_ETHERNET_CSMACD => {
            if looks_wifi {
                NetKind::Wifi
            } else {
                NetKind::Ethernet
            }
        }
        _ => {
            if looks_wifi {
                NetKind::Wifi
            } else if lower.contains("ethernet") || lower.contains("gigabit") {
                NetKind::Ethernet
            } else {
                NetKind::Other
            }
        }
    }
}

/// Returns `true` for virtual, loopback, tunnel, or diagnostic adapters that should be hidden
/// from the Quick Settings network summary.
pub fn is_virtual_adapter(desc: &str, friendly_name: &str) -> bool {
    let d = desc.to_ascii_lowercase();
    let n = friendly_name.to_ascii_lowercase();
    const SKIP_DESC: &[&str] = &[
        "virtual",
        "hyper-v",
        "vethernet",
        "vmware",
        "vbox",
        "tap-windows",
        "wintun",
        "wireguard",
        "loopback",
        "teredo",
        "isatap",
        "6to4",
        "wan miniport",
        "bluetooth device (personal area network)",
        "kernel debug",
        "npcap",
    ];
    if SKIP_DESC.iter().any(|needle| d.contains(needle)) {
        return true;
    }
    n.contains("vethernet") || n.contains("wsl") || n.contains("loopback")
}

/// Resolve a clean user-facing label for an audio session from its optional display name,
/// process executable stem, and system-sound flag. Resource strings starting with `@` are ignored.
pub fn clean_session_label(display_name: &str, exe_stem: Option<&str>, is_system: bool) -> String {
    let trimmed = display_name.trim();
    if !trimmed.is_empty() && !trimmed.starts_with('@') {
        return trimmed.to_string();
    }
    if is_system {
        return "Systemsounds".to_string();
    }
    if let Some(stem) = exe_stem.map(str::trim).filter(|s| !s.is_empty()) {
        return stem.to_string();
    }
    "Unbekannte App".to_string()
}

/// Map a power scheme GUID (case-insensitive) and fallback friendly name to `(PowerMode, label)`.
pub fn classify_power_scheme(guid_str: &str, friendly_name: &str) -> (PowerMode, String) {
    let lower = guid_str
        .trim()
        .trim_matches(['{', '}'])
        .to_ascii_lowercase();
    match lower.as_str() {
        GUID_POWER_SAVER => (PowerMode::BestEfficiency, "Energiesparen".to_string()),
        GUID_BALANCED => (PowerMode::Balanced, "Ausbalanciert".to_string()),
        GUID_HIGH_PERF => (PowerMode::BestPerformance, "Höchstleistung".to_string()),
        GUID_ULTIMATE_PERF => (
            PowerMode::BestPerformance,
            "Ultimative Leistung".to_string(),
        ),
        _ => {
            let label = {
                let t = friendly_name.trim();
                if t.is_empty() {
                    lower.clone()
                } else {
                    t.to_string()
                }
            };
            (PowerMode::Custom(label.clone()), label)
        }
    }
}

/// Pick the primary network display label and kind from collected adapters.
pub fn summarize_primary_network(
    adapters: &[NetAdapterInfo],
    airplane_mode: bool,
) -> (bool, String, NetKind) {
    if airplane_mode {
        return (false, "Flugzeugmodus".to_string(), NetKind::Other);
    }
    if let Some(active) = adapters
        .iter()
        .find(|a| a.connected && a.kind == NetKind::Ethernet)
        .or_else(|| {
            adapters
                .iter()
                .find(|a| a.connected && a.kind == NetKind::Wifi)
        })
        .or_else(|| adapters.iter().find(|a| a.connected))
    {
        let label = if !active.name.is_empty() {
            active.name.clone()
        } else {
            active.description.clone()
        };
        return (true, label, active.kind);
    }
    (false, "Nicht verbunden".to_string(), NetKind::Other)
}

#[cfg(windows)]
mod win {
    use super::{
        AudioDevice, AudioSession, AudioSnapshot, BluetoothDeviceInfo, BluetoothSnapshot,
        DisplaySnapshot, DisplayTopology, GUID_BALANCED, GUID_HIGH_PERF, GUID_POWER_SAVER,
        NetAdapterInfo, NetKind, NetworkSnapshot, PowerMode, PowerSnapshot, QuickSettingsSnapshot,
        classify_adapter, classify_power_scheme, clean_session_label, is_virtual_adapter,
        parse_night_light_cloudstore, summarize_primary_network,
    };
    use std::collections::HashSet;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::path::Path;
    use windows::Win32::Devices::Display::{
        DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_TOPOLOGY_CLONE,
        DISPLAYCONFIG_TOPOLOGY_EXTEND, DISPLAYCONFIG_TOPOLOGY_EXTERNAL, DISPLAYCONFIG_TOPOLOGY_ID,
        DISPLAYCONFIG_TOPOLOGY_INTERNAL, GetDisplayConfigBufferSizes, QDC_DATABASE_CURRENT,
        QueryDisplayConfig,
    };
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_BUFFER_OVERFLOW, ERROR_MORE_DATA, ERROR_SUCCESS, FreeLibrary, HANDLE,
        HLOCAL, HMODULE, LocalFree, RECT, S_FALSE, S_OK,
    };
    use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        AudioSessionStateActive, DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2,
        IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eConsole, eRender,
    };
    use windows::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_INCLUDE_PREFIX, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
    use windows::Win32::System::Com::StructuredStorage::{
        PropVariantClear, PropVariantToStringAlloc,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize, STGM_READ,
    };
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Power::{
        GetSystemPowerStatus, PowerGetActiveScheme, PowerReadFriendlyName, PowerSetActiveScheme,
        SYSTEM_POWER_STATUS,
    };
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD,
        RegGetValueW,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CMONITORS, SPI_GETWORKAREA, SW_SHOWNORMAL,
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    use windows::core::{BOOL, GUID, Interface, PCWSTR, PWSTR, s, w};

    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
    const IF_TYPE_TUNNEL: u32 = 131;

    const RADIO_STATE_KEY: PCWSTR = w!(r"SYSTEM\CurrentControlSet\Control\RadioManagement");
    const NIGHT_LIGHT_KEY: PCWSTR = w!(
        r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate"
    );

    struct ComGuard {
        should_uninit: bool,
    }

    impl ComGuard {
        fn init() -> Self {
            // SAFETY: CoInitializeEx initializes COM on the calling thread. S_OK/S_FALSE require
            // a matching CoUninitialize; RPC_E_CHANGED_MODE means COM is already active on this
            // thread in another apartment model and must not be uninitialized by us.
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            Self {
                should_uninit: hr == S_OK || hr == S_FALSE,
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                // SAFETY: balances the successful CoInitializeEx call in ComGuard::init.
                unsafe { CoUninitialize() };
            }
        }
    }

    struct LibGuard(HMODULE);

    impl Drop for LibGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: balances the LoadLibraryW call that created this guard.
                let _ = unsafe { FreeLibrary(self.0) };
            }
        }
    }

    struct HandleGuard(HANDLE);

    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0.0.is_null() {
                // SAFETY: balances the handle returned by OpenProcess or BluetoothFindFirstRadio.
                let _ = unsafe { CloseHandle(self.0) };
            }
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    fn take_cotask_string(pw: PWSTR) -> Option<String> {
        if pw.is_null() {
            return None;
        }
        // SAFETY: `pw` is a NUL-terminated UTF-16 string allocated with CoTaskMemAlloc.
        // We copy it out before calling CoTaskMemFree and do not touch `pw` again.
        let s = unsafe { pw.to_string() }.ok();
        // SAFETY: balances the COM task allocator allocation returned by the Win32/COM call.
        unsafe { CoTaskMemFree(Some(pw.0.cast())) };
        s
    }

    fn wide_slice_to_string(buf: &[u16]) -> String {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len])
    }

    fn pwstr_to_string(pw: PWSTR) -> String {
        if pw.is_null() {
            return String::new();
        }
        // SAFETY: Win32 IP Helper strings are valid NUL-terminated UTF-16 pointers while the
        // backing buffer stays alive.
        unsafe { pw.to_string() }.unwrap_or_default()
    }

    fn guid_to_string(g: &GUID) -> String {
        format!(
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            g.data1,
            g.data2,
            g.data3,
            g.data4[0],
            g.data4[1],
            g.data4[2],
            g.data4[3],
            g.data4[4],
            g.data4[5],
            g.data4[6],
            g.data4[7],
        )
    }

    fn parse_guid(s: &str) -> Option<GUID> {
        let t = s.trim().trim_matches(['{', '}']);
        let parts: Vec<&str> = t.split('-').collect();
        if parts.len() != 5 {
            return None;
        }
        let d1 = u32::from_str_radix(parts[0], 16).ok()?;
        let d2 = u16::from_str_radix(parts[1], 16).ok()?;
        let d3 = u16::from_str_radix(parts[2], 16).ok()?;
        let p3 = parts[3];
        let p4 = parts[4];
        if p3.len() != 4 || p4.len() != 12 {
            return None;
        }
        let mut d4 = [0u8; 8];
        d4[0] = u8::from_str_radix(&p3[0..2], 16).ok()?;
        d4[1] = u8::from_str_radix(&p3[2..4], 16).ok()?;
        for i in 0..6 {
            d4[2 + i] = u8::from_str_radix(&p4[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(GUID {
            data1: d1,
            data2: d2,
            data3: d3,
            data4: d4,
        })
    }

    fn read_reg_dword(root: HKEY, subkey: PCWSTR, value: PCWSTR) -> Option<u32> {
        let mut out = 0u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: static NUL-terminated key/value names and a live 4-byte output buffer.
        let status = unsafe {
            RegGetValueW(
                root,
                subkey,
                value,
                RRF_RT_REG_DWORD,
                None,
                Some((&mut out as *mut u32).cast()),
                Some(&mut size),
            )
        };
        (status == ERROR_SUCCESS && size as usize == size_of::<u32>()).then_some(out)
    }

    fn read_reg_binary(root: HKEY, subkey: PCWSTR, value: PCWSTR) -> Option<Vec<u8>> {
        let mut size = 0u32;
        // SAFETY: probing the required byte size with a null data buffer.
        let probe = unsafe {
            RegGetValueW(
                root,
                subkey,
                value,
                RRF_RT_REG_BINARY,
                None,
                None,
                Some(&mut size),
            )
        };
        if (probe != ERROR_SUCCESS && probe != ERROR_MORE_DATA) || size == 0 || size > 64 * 1024 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        // SAFETY: `buf` is allocated with `size` bytes matching the preceding probe.
        let status = unsafe {
            RegGetValueW(
                root,
                subkey,
                value,
                RRF_RT_REG_BINARY,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        buf.truncate(size as usize);
        Some(buf)
    }

    fn process_exe_stem(pid: u32) -> Option<String> {
        if pid == 0 {
            return None;
        }
        // SAFETY: requests read-only limited process information for the given PID.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let guard = HandleGuard(handle);
        let mut buf = vec![0u16; 512];
        let mut len = buf.len() as u32;
        // SAFETY: `guard.0` is a live process handle and `buf` holds `len` UTF-16 code units.
        unsafe {
            QueryFullProcessImageNameW(
                guard.0,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        }
        .ok()?;
        let path_str = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&path_str)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(ToOwned::to_owned)
    }

    fn device_friendly_name(device: &IMMDevice) -> String {
        // SAFETY: opens the device's read-only property store.
        let Ok(store) = (unsafe { device.OpenPropertyStore(STGM_READ) }) else {
            return String::new();
        };
        // SAFETY: queries the standard PKEY_Device_FriendlyName property.
        let Ok(mut pv) = (unsafe { store.GetValue(&PKEY_Device_FriendlyName) }) else {
            return String::new();
        };
        // SAFETY: converts the initialized PROPVARIANT into a task-allocated UTF-16 string.
        let text = unsafe { PropVariantToStringAlloc(&pv) }
            .ok()
            .and_then(take_cotask_string)
            .unwrap_or_default();
        // SAFETY: frees any memory held by the PROPVARIANT returned by GetValue.
        let _ = unsafe { PropVariantClear(&mut pv) };
        text
    }

    fn device_id(device: &IMMDevice) -> String {
        // SAFETY: GetId returns a CoTaskMemAlloc'd UTF-16 endpoint ID string.
        unsafe { device.GetId() }
            .ok()
            .and_then(take_cotask_string)
            .unwrap_or_default()
    }

    fn default_render_device() -> Result<(IMMDeviceEnumerator, IMMDevice), String> {
        // SAFETY: creates the standard MMDeviceEnumerator COM object on an initialized thread.
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                .map_err(|e| format!("MMDeviceEnumerator failed: {e}"))?;
        // SAFETY: queries the default console audio render endpoint.
        let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
            .map_err(|e| format!("GetDefaultAudioEndpoint failed: {e}"))?;
        Ok((enumerator, device))
    }

    fn scalar_to_pct(scalar: f32) -> u8 {
        if !scalar.is_finite() {
            return 0;
        }
        (scalar.clamp(0.0, 1.0) * 100.0).round() as u8
    }

    fn pct_to_scalar(pct: u8) -> f32 {
        f32::from(pct.min(100)) / 100.0
    }

    fn query_audio() -> AudioSnapshot {
        let mut snap = AudioSnapshot::default();
        let Ok((enumerator, default_dev)) = default_render_device() else {
            return snap;
        };
        snap.available = true;
        let default_id = device_id(&default_dev);
        snap.default_device_name = device_friendly_name(&default_dev);

        // SAFETY: activates IAudioEndpointVolume on the live default render endpoint.
        let ep_vol = unsafe { default_dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) };
        if let Ok(ep_vol) = ep_vol {
            // SAFETY: reads master scalar volume (0.0..=1.0).
            if let Ok(level) = unsafe { ep_vol.GetMasterVolumeLevelScalar() } {
                snap.volume_pct = scalar_to_pct(level);
            }
            // SAFETY: reads master mute flag.
            if let Ok(muted) = unsafe { ep_vol.GetMute() } {
                snap.muted = muted.as_bool();
            }
        }

        // SAFETY: enumerates all active render endpoints.
        let collection = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) };
        if let Ok(collection) = collection {
            // SAFETY: queries endpoint count from the live collection.
            let count = unsafe { collection.GetCount() }.unwrap_or(0);
            for i in 0..count {
                // SAFETY: `i` is strictly less than `count`.
                let Ok(dev) = (unsafe { collection.Item(i) }) else {
                    continue;
                };
                let id = device_id(&dev);
                let name = device_friendly_name(&dev);
                if name.is_empty() && id.is_empty() {
                    continue;
                }
                let is_default = !default_id.is_empty() && id == default_id;
                snap.devices.push(AudioDevice {
                    id,
                    name,
                    is_default,
                });
            }
        }
        snap.devices.sort_by(|a, b| {
            b.is_default
                .cmp(&a.is_default)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        // Enumerate active per-app sessions on the default render endpoint.
        // SAFETY: activates IAudioSessionManager2 on the live default render endpoint.
        let mgr = unsafe { default_dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) };
        let session_enum = mgr.ok().and_then(|m| {
            // SAFETY: obtains the session enumerator from the live IAudioSessionManager2.
            unsafe { m.GetSessionEnumerator() }.ok()
        });
        if let Some(session_enum) = session_enum {
            // SAFETY: queries session count from the live enumerator.
            let count = unsafe { session_enum.GetCount() }.unwrap_or(0);
            let mut seen = HashSet::new();
            for i in 0..count {
                // SAFETY: `i` is strictly less than `count`.
                let Ok(ctrl) = (unsafe { session_enum.GetSession(i) }) else {
                    continue;
                };
                // SAFETY: reads session activity state.
                let Ok(state) = (unsafe { ctrl.GetState() }) else {
                    continue;
                };
                if state != AudioSessionStateActive {
                    continue;
                }
                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                // SAFETY: queries whether this is the Windows system sounds session.
                let is_system = unsafe { ctrl2.IsSystemSoundsSession() } == S_OK;
                // SAFETY: queries owning process ID.
                let pid = unsafe { ctrl2.GetProcessId() }.unwrap_or(0);
                if !seen.insert((pid, is_system)) {
                    continue;
                }
                // SAFETY: queries session display name (CoTaskMemAlloc'd UTF-16).
                let display_name = unsafe { ctrl.GetDisplayName() }
                    .ok()
                    .and_then(take_cotask_string)
                    .unwrap_or_default();
                let exe_stem = if is_system {
                    None
                } else {
                    process_exe_stem(pid)
                };
                let name = clean_session_label(&display_name, exe_stem.as_deref(), is_system);

                let (volume_pct, muted) = if let Ok(sv) = ctrl.cast::<ISimpleAudioVolume>() {
                    // SAFETY: reads per-session scalar volume and mute state.
                    let vol = unsafe { sv.GetMasterVolume() }
                        .map(scalar_to_pct)
                        .unwrap_or(100);
                    // SAFETY: reads per-session mute flag.
                    let mute = unsafe { sv.GetMute() }.map(BOOL::as_bool).unwrap_or(false);
                    (vol, mute)
                } else {
                    (100, false)
                };

                snap.sessions.push(AudioSession {
                    pid,
                    name,
                    volume_pct,
                    muted,
                    is_system,
                });
            }
            snap.sessions.sort_by(|a, b| {
                a.is_system
                    .cmp(&b.is_system)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    .then_with(|| a.pid.cmp(&b.pid))
            });
        }

        snap
    }

    /// Capture a fast, read-only network adapter snapshot (IPv4 + airplane mode) without audio,
    /// Bluetooth, display, or COM overhead.
    pub fn query_network() -> NetworkSnapshot {
        let airplane_mode =
            read_reg_dword(HKEY_LOCAL_MACHINE, RADIO_STATE_KEY, w!("SystemRadioState"))
                .is_some_and(|v| v != 0);

        let mut adapters = Vec::new();
        let mut buf_len: u32 = 16 * 1024;
        let mut buf: Vec<u8> = vec![0u8; buf_len as usize];

        let mut attempts = 0;
        let ret = loop {
            attempts += 1;
            // SAFETY: queries IPv4 adapter table into `buf`, retrying if Windows reports
            // ERROR_BUFFER_OVERFLOW with the required size in `buf_len`.
            let rc = unsafe {
                GetAdaptersAddresses(
                    u32::from(AF_INET.0),
                    GAA_FLAG_INCLUDE_PREFIX,
                    None,
                    Some(buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>()),
                    &mut buf_len,
                )
            };
            if rc == ERROR_BUFFER_OVERFLOW.0 && attempts < 3 && buf_len <= 2 * 1024 * 1024 {
                buf.resize(buf_len as usize, 0);
                continue;
            }
            break rc;
        };

        if ret == ERROR_SUCCESS.0 && !buf.is_empty() {
            let mut ptr = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            let mut guard_count = 0usize;
            while !ptr.is_null() && guard_count < 256 {
                guard_count += 1;
                // SAFETY: `ptr` points to a valid IP_ADAPTER_ADDRESSES_LH element within `buf`.
                let row = unsafe { &*ptr };
                ptr = row.Next;

                if row.IfType == IF_TYPE_SOFTWARE_LOOPBACK || row.IfType == IF_TYPE_TUNNEL {
                    continue;
                }
                let description = pwstr_to_string(row.Description);
                let name = pwstr_to_string(row.FriendlyName);
                if is_virtual_adapter(&description, &name) {
                    continue;
                }
                let kind = classify_adapter(row.IfType, &description);
                let connected = row.OperStatus == IfOperStatusUp;
                let link_mbps =
                    if connected && row.TransmitLinkSpeed != 0 && row.TransmitLinkSpeed != u64::MAX
                    {
                        row.TransmitLinkSpeed / 1_000_000
                    } else {
                        0
                    };

                let mut ipv4 = String::new();
                let mut uptr = row.FirstUnicastAddress;
                let mut ucount = 0usize;
                while !uptr.is_null() && ucount < 16 {
                    ucount += 1;
                    // SAFETY: `uptr` points to a valid unicast address node within `buf`.
                    let u = unsafe { &*uptr };
                    uptr = u.Next;
                    if !u.Address.lpSockaddr.is_null()
                        && u.Address.iSockaddrLength as usize >= size_of::<SOCKADDR_IN>()
                    {
                        // SAFETY: checked pointer non-null and length >= sizeof(SOCKADDR_IN).
                        let sin = unsafe { &*u.Address.lpSockaddr.cast::<SOCKADDR_IN>() };
                        if sin.sin_family == AF_INET {
                            // SAFETY: accessing the byte view of IPv4 address IN_ADDR.
                            let b = unsafe { sin.sin_addr.S_un.S_un_b };
                            ipv4 = format!("{}.{}.{}.{}", b.s_b1, b.s_b2, b.s_b3, b.s_b4);
                            break;
                        }
                    }
                }

                adapters.push(NetAdapterInfo {
                    name,
                    description,
                    kind,
                    connected,
                    link_mbps,
                    ipv4,
                });
            }
        }

        adapters.sort_by(|a, b| {
            b.connected
                .cmp(&a.connected)
                .then_with(|| net_kind_rank(a.kind).cmp(&net_kind_rank(b.kind)))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        let (connected, primary_label, primary_kind) =
            summarize_primary_network(&adapters, airplane_mode);

        NetworkSnapshot {
            connected,
            primary_label,
            primary_kind,
            airplane_mode,
            adapters,
        }
    }

    fn net_kind_rank(k: NetKind) -> u8 {
        match k {
            NetKind::Ethernet => 0,
            NetKind::Wifi => 1,
            NetKind::Other => 2,
        }
    }

    // Minimal C-ABI structs matching Windows BluetoothAPIs.dll on x64/x86.
    #[repr(C)]
    struct BluetoothFindRadioParams {
        dw_size: u32,
    }

    #[repr(C)]
    struct BluetoothDeviceSearchParams {
        dw_size: u32,
        f_return_authenticated: i32,
        f_return_remembered: i32,
        f_return_unknown: i32,
        f_return_connected: i32,
        f_issue_inquiry: i32,
        c_timeout_multiplier: u8,
        h_radio: *mut c_void,
    }

    #[repr(C)]
    struct BluetoothDeviceInfoRaw {
        dw_size: u32,
        address: u64,
        ul_class_of_device: u32,
        f_connected: i32,
        f_remembered: i32,
        f_authenticated: i32,
        st_last_seen: [u16; 8],
        st_last_used: [u16; 8],
        sz_name: [u16; 248],
    }

    fn query_bluetooth() -> BluetoothSnapshot {
        let mut snap = BluetoothSnapshot::default();
        // SAFETY: dynamically loads the optional system BluetoothAPIs.dll so hosts without
        // Bluetooth support never fail to start.
        let Ok(module) = (unsafe { LoadLibraryW(w!("BluetoothAPIs.dll")) }) else {
            return snap;
        };
        let _lib = LibGuard(module);

        type FindFirstRadioFn = unsafe extern "system" fn(
            *const BluetoothFindRadioParams,
            *mut *mut c_void,
        ) -> *mut c_void;
        type FindRadioCloseFn = unsafe extern "system" fn(*mut c_void) -> i32;
        type FindFirstDeviceFn = unsafe extern "system" fn(
            *const BluetoothDeviceSearchParams,
            *mut BluetoothDeviceInfoRaw,
        ) -> *mut c_void;
        type FindNextDeviceFn =
            unsafe extern "system" fn(*mut c_void, *mut BluetoothDeviceInfoRaw) -> i32;
        type FindDeviceCloseFn = unsafe extern "system" fn(*mut c_void) -> i32;

        // SAFETY: resolves standard BluetoothAPIs.dll exports with exact documented C signatures.
        let (find_first_radio, find_radio_close, find_first_dev, find_next_dev, find_dev_close) = unsafe {
            let Some(p1) = GetProcAddress(module, s!("BluetoothFindFirstRadio")) else {
                return snap;
            };
            let Some(p2) = GetProcAddress(module, s!("BluetoothFindRadioClose")) else {
                return snap;
            };
            let Some(p3) = GetProcAddress(module, s!("BluetoothFindFirstDevice")) else {
                return snap;
            };
            let Some(p4) = GetProcAddress(module, s!("BluetoothFindNextDevice")) else {
                return snap;
            };
            let Some(p5) = GetProcAddress(module, s!("BluetoothFindDeviceClose")) else {
                return snap;
            };
            type FarProc = unsafe extern "system" fn() -> isize;
            (
                std::mem::transmute::<FarProc, FindFirstRadioFn>(p1),
                std::mem::transmute::<FarProc, FindRadioCloseFn>(p2),
                std::mem::transmute::<FarProc, FindFirstDeviceFn>(p3),
                std::mem::transmute::<FarProc, FindNextDeviceFn>(p4),
                std::mem::transmute::<FarProc, FindDeviceCloseFn>(p5),
            )
        };

        let rparams = BluetoothFindRadioParams {
            dw_size: size_of::<BluetoothFindRadioParams>() as u32,
        };
        let mut h_radio: *mut c_void = std::ptr::null_mut();
        // SAFETY: `rparams.dw_size` is initialized to the struct size and `h_radio` is a valid out ptr.
        let h_radio_find = unsafe { find_first_radio(&rparams, &mut h_radio) };
        if h_radio_find.is_null() {
            return snap;
        }
        snap.radio_present = true;
        snap.radio_on = true;
        let _radio_guard = HandleGuard(HANDLE(h_radio));

        let dparams = BluetoothDeviceSearchParams {
            dw_size: size_of::<BluetoothDeviceSearchParams>() as u32,
            f_return_authenticated: 1,
            f_return_remembered: 1,
            f_return_unknown: 0,
            f_return_connected: 1,
            f_issue_inquiry: 0,
            c_timeout_multiplier: 0,
            h_radio,
        };
        let mut info = BluetoothDeviceInfoRaw {
            dw_size: size_of::<BluetoothDeviceInfoRaw>() as u32,
            address: 0,
            ul_class_of_device: 0,
            f_connected: 0,
            f_remembered: 0,
            f_authenticated: 0,
            st_last_seen: [0; 8],
            st_last_used: [0; 8],
            sz_name: [0; 248],
        };
        // SAFETY: `dparams` and `info` carry exact struct sizes and `h_radio` stays open for the call.
        let h_dev_find = unsafe { find_first_dev(&dparams, &mut info) };
        if !h_dev_find.is_null() {
            let mut seen = HashSet::new();
            loop {
                let name = wide_slice_to_string(&info.sz_name);
                if !name.is_empty() && seen.insert(info.address) {
                    snap.devices.push(BluetoothDeviceInfo {
                        name,
                        connected: info.f_connected != 0,
                        remembered: info.f_remembered != 0,
                    });
                }
                info.dw_size = size_of::<BluetoothDeviceInfoRaw>() as u32;
                // SAFETY: `h_dev_find` is an active Bluetooth device search handle.
                if unsafe { find_next_dev(h_dev_find, &mut info) } == 0 {
                    break;
                }
            }
            // SAFETY: closes the device search handle returned by BluetoothFindFirstDevice.
            let _ = unsafe { find_dev_close(h_dev_find) };
        }
        // SAFETY: closes the radio search handle returned by BluetoothFindFirstRadio.
        let _ = unsafe { find_radio_close(h_radio_find) };

        snap.devices.sort_by(|a, b| {
            b.connected
                .cmp(&a.connected)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        snap
    }

    fn read_power_friendly_name(scheme_guid: &GUID) -> String {
        let mut size = 0u32;
        // SAFETY: probes the byte size of the friendly name for the active power scheme.
        let probe =
            unsafe { PowerReadFriendlyName(None, Some(scheme_guid), None, None, None, &mut size) };
        if (probe != ERROR_SUCCESS && probe != ERROR_MORE_DATA) || !(2..=4096).contains(&size) {
            return String::new();
        }
        let mut buf = vec![0u8; size as usize];
        // SAFETY: `buf` is sized per the preceding probe.
        let status = unsafe {
            PowerReadFriendlyName(
                None,
                Some(scheme_guid),
                None,
                None,
                Some(buf.as_mut_ptr()),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS {
            return String::new();
        }
        let u16s: Vec<u16> = buf
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        wide_slice_to_string(&u16s)
    }

    fn query_power() -> PowerSnapshot {
        let mut status = SYSTEM_POWER_STATUS::default();
        // SAFETY: writes into the local SYSTEM_POWER_STATUS struct.
        let ok = unsafe { GetSystemPowerStatus(&mut status) }.is_ok();
        let (has_battery, battery_pct, on_ac, energy_saver) = if ok {
            // BatteryFlag 128 = no system battery, 255 = unknown.
            let no_battery = (status.BatteryFlag & 128) != 0 || status.BatteryFlag == 255;
            let has_bat = !no_battery;
            let pct = if has_bat && status.BatteryLifePercent <= 100 {
                Some(status.BatteryLifePercent)
            } else {
                None
            };
            let ac = status.ACLineStatus == 1;
            let saver = (status.SystemStatusFlag & 1) != 0;
            (has_bat, pct, ac, saver)
        } else {
            (false, None, true, false)
        };

        let mut scheme_ptr: *mut GUID = std::ptr::null_mut();
        // SAFETY: queries the active power scheme GUID allocated via LocalAlloc.
        let (mode, scheme_name) = if unsafe { PowerGetActiveScheme(None, &mut scheme_ptr) }
            == ERROR_SUCCESS
            && !scheme_ptr.is_null()
        {
            // SAFETY: `scheme_ptr` is non-null and valid until LocalFree is called below.
            let guid = unsafe { *scheme_ptr };
            // SAFETY: frees the GUID buffer allocated by PowerGetActiveScheme.
            let _ = unsafe { LocalFree(Some(HLOCAL(scheme_ptr.cast()))) };
            let guid_str = guid_to_string(&guid);
            let friendly = read_power_friendly_name(&guid);
            classify_power_scheme(&guid_str, &friendly)
        } else {
            (PowerMode::Balanced, "Ausbalanciert".to_string())
        };

        PowerSnapshot {
            has_battery,
            battery_pct,
            on_ac,
            energy_saver,
            mode,
            scheme_name,
        }
    }

    fn query_work_area() -> (i32, i32, i32, i32) {
        let mut rect = RECT::default();
        // SAFETY: writes the primary monitor work area into the local RECT.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&mut rect as *mut RECT).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .is_ok();
        if ok && rect.right > rect.left && rect.bottom > rect.top {
            (rect.left, rect.top, rect.right, rect.bottom)
        } else {
            (0, 0, 1920, 1032)
        }
    }

    fn query_topology() -> DisplayTopology {
        let mut num_paths = 0u32;
        let mut num_modes = 0u32;
        // SAFETY: queries required buffer sizes for the current display database topology.
        if unsafe {
            GetDisplayConfigBufferSizes(QDC_DATABASE_CURRENT, &mut num_paths, &mut num_modes)
        } != ERROR_SUCCESS
        {
            return DisplayTopology::Unknown;
        }
        if num_paths == 0 {
            return DisplayTopology::Unknown;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); num_paths as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); num_modes.max(1) as usize];
        let mut topo = DISPLAYCONFIG_TOPOLOGY_ID(0);
        // SAFETY: `paths` and `modes` are sized according to GetDisplayConfigBufferSizes.
        let status = unsafe {
            QueryDisplayConfig(
                QDC_DATABASE_CURRENT,
                &mut num_paths,
                paths.as_mut_ptr(),
                &mut num_modes,
                modes.as_mut_ptr(),
                Some(&mut topo),
            )
        };
        if status != ERROR_SUCCESS {
            return DisplayTopology::Unknown;
        }
        if topo == DISPLAYCONFIG_TOPOLOGY_INTERNAL {
            DisplayTopology::PcScreenOnly
        } else if topo == DISPLAYCONFIG_TOPOLOGY_CLONE {
            DisplayTopology::Duplicate
        } else if topo == DISPLAYCONFIG_TOPOLOGY_EXTEND {
            DisplayTopology::Extend
        } else if topo == DISPLAYCONFIG_TOPOLOGY_EXTERNAL {
            DisplayTopology::SecondScreenOnly
        } else {
            DisplayTopology::Unknown
        }
    }

    /// Read the raw CloudStore Night Light binary blob (for diagnostics and verification).
    pub fn read_night_light_raw() -> Option<Vec<u8>> {
        read_reg_binary(HKEY_CURRENT_USER, NIGHT_LIGHT_KEY, w!("Data"))
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PhysicalMonitorRaw {
        h_physical_monitor: *mut c_void,
        sz_desc: [u16; 128],
    }

    /// Probe the first monitor supporting DDC/CI brightness via dynamically loaded `dxva2.dll`.
    /// Returns `None` if unsupported or unavailable. Because DDC/CI communicates over display
    /// I2C/AUX and can take tens of milliseconds on some monitors, this is kept separate from
    /// the fast `query_snapshot()` path so callers can refresh brightness asynchronously.
    pub fn query_monitor_brightness() -> Option<u8> {
        // SAFETY: dynamically loads dxva2.dll so missing monitor services never fail startup.
        let module = unsafe { LoadLibraryW(w!("dxva2.dll")) }.ok()?;
        let _lib = LibGuard(module);

        type GetNumFn = unsafe extern "system" fn(HMONITOR, *mut u32) -> i32;
        type GetPhysFn = unsafe extern "system" fn(HMONITOR, u32, *mut PhysicalMonitorRaw) -> i32;
        type GetBrightFn =
            unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32, *mut u32) -> i32;
        type DestroyPhysFn = unsafe extern "system" fn(u32, *const PhysicalMonitorRaw) -> i32;

        // SAFETY: resolves documented dxva2.dll exports with matching C-ABI signatures.
        let (get_num, get_phys, get_bright, destroy_phys) = unsafe {
            let p1 = GetProcAddress(module, s!("GetNumberOfPhysicalMonitorsFromHMONITOR"))?;
            let p2 = GetProcAddress(module, s!("GetPhysicalMonitorsFromHMONITOR"))?;
            let p3 = GetProcAddress(module, s!("GetMonitorBrightness"))?;
            let p4 = GetProcAddress(module, s!("DestroyPhysicalMonitors"))?;
            type FarProc = unsafe extern "system" fn() -> isize;
            (
                std::mem::transmute::<FarProc, GetNumFn>(p1),
                std::mem::transmute::<FarProc, GetPhysFn>(p2),
                std::mem::transmute::<FarProc, GetBrightFn>(p3),
                std::mem::transmute::<FarProc, DestroyPhysFn>(p4),
            )
        };

        let mut monitors: Vec<HMONITOR> = Vec::new();
        unsafe extern "system" fn enum_cb(
            hmon: HMONITOR,
            _hdc: HDC,
            _rc: *mut RECT,
            data: windows::Win32::Foundation::LPARAM,
        ) -> BOOL {
            // SAFETY: `data` points to the live local `Vec<HMONITOR>` in `query_monitor_brightness`.
            let vec = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
            vec.push(hmon);
            BOOL(1)
        }
        // SAFETY: passes a valid callback and pointer to `monitors` that lives for the call duration.
        let _ = unsafe {
            EnumDisplayMonitors(
                None,
                None,
                Some(enum_cb),
                windows::Win32::Foundation::LPARAM(
                    (&mut monitors as *mut Vec<HMONITOR>).cast::<c_void>() as isize,
                ),
            )
        };

        for hmon in monitors {
            let mut count = 0u32;
            // SAFETY: `hmon` came from EnumDisplayMonitors during this call.
            if unsafe { get_num(hmon, &mut count) } == 0 || count == 0 || count > 8 {
                continue;
            }
            let mut phys = vec![
                PhysicalMonitorRaw {
                    h_physical_monitor: std::ptr::null_mut(),
                    sz_desc: [0; 128],
                };
                count as usize
            ];
            // SAFETY: `phys` holds `count` elements matching the preceding count query.
            if unsafe { get_phys(hmon, count, phys.as_mut_ptr()) } == 0 {
                continue;
            }
            let mut found = None;
            for p in &phys {
                let (mut min_b, mut cur_b, mut max_b) = (0u32, 0u32, 0u32);
                // SAFETY: `p.h_physical_monitor` is a valid physical monitor handle until destroyed below.
                if unsafe { get_bright(p.h_physical_monitor, &mut min_b, &mut cur_b, &mut max_b) }
                    != 0
                    && max_b > min_b
                {
                    let pct = ((cur_b.saturating_sub(min_b)) as f32 / (max_b - min_b) as f32
                        * 100.0)
                        .round()
                        .clamp(0.0, 100.0) as u8;
                    found = Some(pct);
                    break;
                }
            }
            // SAFETY: balances the preceding GetPhysicalMonitorsFromHMONITOR call.
            let _ = unsafe { destroy_phys(count, phys.as_ptr()) };
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// Set the brightness (`0..=100`) of the first monitor supporting DDC/CI via dynamically
    /// loaded `dxva2.dll`. Never called during automated tests.
    pub fn set_monitor_brightness(pct: u8) -> Result<(), String> {
        let target_pct = pct.min(100);
        // SAFETY: dynamically loads dxva2.dll so systems without DDC/CI return a clean error.
        let module =
            unsafe { LoadLibraryW(w!("dxva2.dll")) }.map_err(|e| format!("dxva2.dll: {e}"))?;
        let _lib = LibGuard(module);

        type GetNumFn = unsafe extern "system" fn(HMONITOR, *mut u32) -> i32;
        type GetPhysFn = unsafe extern "system" fn(HMONITOR, u32, *mut PhysicalMonitorRaw) -> i32;
        type GetBrightFn =
            unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32, *mut u32) -> i32;
        type SetBrightFn = unsafe extern "system" fn(*mut c_void, u32) -> i32;
        type DestroyPhysFn = unsafe extern "system" fn(u32, *const PhysicalMonitorRaw) -> i32;

        // SAFETY: resolves documented dxva2.dll exports with matching C-ABI signatures.
        let (get_num, get_phys, get_bright, set_bright, destroy_phys) = unsafe {
            let p1 = GetProcAddress(module, s!("GetNumberOfPhysicalMonitorsFromHMONITOR"))
                .ok_or_else(|| "missing GetNumberOfPhysicalMonitorsFromHMONITOR".to_string())?;
            let p2 = GetProcAddress(module, s!("GetPhysicalMonitorsFromHMONITOR"))
                .ok_or_else(|| "missing GetPhysicalMonitorsFromHMONITOR".to_string())?;
            let p3 = GetProcAddress(module, s!("GetMonitorBrightness"))
                .ok_or_else(|| "missing GetMonitorBrightness".to_string())?;
            let p4 = GetProcAddress(module, s!("SetMonitorBrightness"))
                .ok_or_else(|| "missing SetMonitorBrightness".to_string())?;
            let p5 = GetProcAddress(module, s!("DestroyPhysicalMonitors"))
                .ok_or_else(|| "missing DestroyPhysicalMonitors".to_string())?;
            type FarProc = unsafe extern "system" fn() -> isize;
            (
                std::mem::transmute::<FarProc, GetNumFn>(p1),
                std::mem::transmute::<FarProc, GetPhysFn>(p2),
                std::mem::transmute::<FarProc, GetBrightFn>(p3),
                std::mem::transmute::<FarProc, SetBrightFn>(p4),
                std::mem::transmute::<FarProc, DestroyPhysFn>(p5),
            )
        };

        let mut monitors: Vec<HMONITOR> = Vec::new();
        unsafe extern "system" fn enum_cb(
            hmon: HMONITOR,
            _hdc: HDC,
            _rc: *mut RECT,
            data: windows::Win32::Foundation::LPARAM,
        ) -> BOOL {
            // SAFETY: `data` points to the live local `Vec<HMONITOR>` in `set_monitor_brightness`.
            let vec = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
            vec.push(hmon);
            BOOL(1)
        }
        // SAFETY: passes a valid callback and pointer to `monitors` that lives for the call duration.
        let _ = unsafe {
            EnumDisplayMonitors(
                None,
                None,
                Some(enum_cb),
                windows::Win32::Foundation::LPARAM(
                    (&mut monitors as *mut Vec<HMONITOR>).cast::<c_void>() as isize,
                ),
            )
        };

        for hmon in monitors {
            let mut count = 0u32;
            // SAFETY: `hmon` came from EnumDisplayMonitors during this call.
            if unsafe { get_num(hmon, &mut count) } == 0 || count == 0 || count > 8 {
                continue;
            }
            let mut phys = vec![
                PhysicalMonitorRaw {
                    h_physical_monitor: std::ptr::null_mut(),
                    sz_desc: [0; 128],
                };
                count as usize
            ];
            // SAFETY: `phys` holds `count` elements matching the preceding count query.
            if unsafe { get_phys(hmon, count, phys.as_mut_ptr()) } == 0 {
                continue;
            }
            let mut applied: Option<Result<(), String>> = None;
            for p in &phys {
                let (mut min_b, mut cur_b, mut max_b) = (0u32, 0u32, 0u32);
                // SAFETY: `p.h_physical_monitor` is a valid physical monitor handle until destroyed below.
                if unsafe { get_bright(p.h_physical_monitor, &mut min_b, &mut cur_b, &mut max_b) }
                    != 0
                    && max_b > min_b
                {
                    let raw_val = min_b
                        + ((max_b - min_b) as f32 * f32::from(target_pct) / 100.0).round() as u32;
                    let clamped = raw_val.clamp(min_b, max_b);
                    // SAFETY: sets DDC/CI brightness within the monitor's reported [min_b, max_b] range.
                    let ok = unsafe { set_bright(p.h_physical_monitor, clamped) } != 0;
                    applied = Some(if ok {
                        Ok(())
                    } else {
                        Err("SetMonitorBrightness failed".to_string())
                    });
                    break;
                }
            }
            // SAFETY: balances the preceding GetPhysicalMonitorsFromHMONITOR call.
            let _ = unsafe { destroy_phys(count, phys.as_ptr()) };
            if let Some(res) = applied {
                return res;
            }
        }
        Err("Kein Monitor mit DDC/CI-Helligkeitssteuerung gefunden".to_string())
    }

    fn query_display() -> DisplaySnapshot {
        // SAFETY: GetSystemMetrics(SM_CMONITORS) takes a constant index and cannot fail.
        let monitor_count = (unsafe { GetSystemMetrics(SM_CMONITORS) }).max(0) as u32;
        let topology = query_topology();
        let night_light_on = read_night_light_raw()
            .as_deref()
            .is_some_and(parse_night_light_cloudstore);
        DisplaySnapshot {
            monitor_count,
            topology,
            brightness_pct: None,
            night_light_on,
        }
    }

    /// Capture a fast, read-only Quick Settings snapshot of audio, network, Bluetooth, power,
    /// display topology, Night Light, and work area.
    pub fn query_snapshot() -> QuickSettingsSnapshot {
        let _com = ComGuard::init();
        QuickSettingsSnapshot {
            audio: query_audio(),
            network: query_network(),
            bluetooth: query_bluetooth(),
            power: query_power(),
            display: query_display(),
            work_area: query_work_area(),
        }
    }

    /// Set the default render endpoint master volume (`0..=100`).
    pub fn set_master_volume(pct: u8) -> Result<(), String> {
        let _com = ComGuard::init();
        let (_, default_dev) = default_render_device()?;
        // SAFETY: activates IAudioEndpointVolume on the live default render endpoint.
        let ep_vol = unsafe { default_dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }
            .map_err(|e| format!("IAudioEndpointVolume failed: {e}"))?;
        // SAFETY: sets scalar master volume in `[0.0, 1.0]` with no event context GUID.
        unsafe { ep_vol.SetMasterVolumeLevelScalar(pct_to_scalar(pct), std::ptr::null()) }
            .map_err(|e| format!("SetMasterVolumeLevelScalar failed: {e}"))
    }

    /// Set the default render endpoint mute state.
    pub fn set_master_mute(muted: bool) -> Result<(), String> {
        let _com = ComGuard::init();
        let (_, default_dev) = default_render_device()?;
        // SAFETY: activates IAudioEndpointVolume on the live default render endpoint.
        let ep_vol = unsafe { default_dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }
            .map_err(|e| format!("IAudioEndpointVolume failed: {e}"))?;
        // SAFETY: sets mute state with no event context GUID.
        unsafe { ep_vol.SetMute(muted, std::ptr::null()) }
            .map_err(|e| format!("SetMute failed: {e}"))
    }

    fn with_session_volume(
        pid: u32,
        mut apply: impl FnMut(&ISimpleAudioVolume) -> Result<(), String>,
    ) -> Result<(), String> {
        let _com = ComGuard::init();
        let (_, default_dev) = default_render_device()?;
        // SAFETY: activates IAudioSessionManager2 on the live default render endpoint.
        let mgr = unsafe { default_dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) }
            .map_err(|e| format!("IAudioSessionManager2 failed: {e}"))?;
        // SAFETY: retrieves the session enumerator for the active endpoint.
        let session_enum = unsafe { mgr.GetSessionEnumerator() }
            .map_err(|e| format!("GetSessionEnumerator failed: {e}"))?;
        // SAFETY: queries session count.
        let count = unsafe { session_enum.GetCount() }.unwrap_or(0);
        let mut matched = false;
        for i in 0..count {
            // SAFETY: `i` is strictly less than `count`.
            let Ok(ctrl) = (unsafe { session_enum.GetSession(i) }) else {
                continue;
            };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            // SAFETY: queries owning PID of the session.
            let s_pid = unsafe { ctrl2.GetProcessId() }.unwrap_or(0);
            if s_pid == pid {
                let sv = ctrl
                    .cast::<ISimpleAudioVolume>()
                    .map_err(|e| format!("ISimpleAudioVolume cast failed: {e}"))?;
                apply(&sv)?;
                matched = true;
            }
        }
        if matched {
            Ok(())
        } else {
            Err(format!("No audio session found for PID {pid}"))
        }
    }

    /// Set the volume (`0..=100`) of all audio sessions owned by `pid`.
    pub fn set_session_volume(pid: u32, pct: u8) -> Result<(), String> {
        let scalar = pct_to_scalar(pct);
        with_session_volume(pid, |sv| {
            // SAFETY: sets per-session scalar volume in `[0.0, 1.0]` with no event context GUID.
            unsafe { sv.SetMasterVolume(scalar, std::ptr::null()) }
                .map_err(|e| format!("ISimpleAudioVolume::SetMasterVolume failed: {e}"))
        })
    }

    /// Set the mute state of all audio sessions owned by `pid`.
    pub fn set_session_mute(pid: u32, muted: bool) -> Result<(), String> {
        with_session_volume(pid, |sv| {
            // SAFETY: sets per-session mute flag with no event context GUID.
            unsafe { sv.SetMute(muted, std::ptr::null()) }
                .map_err(|e| format!("ISimpleAudioVolume::SetMute failed: {e}"))
        })
    }

    /// Switch the active Windows power scheme to match `mode`.
    pub fn set_power_mode(mode: PowerMode) -> Result<(), String> {
        let guid_str = match mode {
            PowerMode::BestEfficiency => GUID_POWER_SAVER,
            PowerMode::Balanced => GUID_BALANCED,
            PowerMode::BestPerformance => GUID_HIGH_PERF,
            PowerMode::Custom(ref g) => g.as_str(),
        };
        let guid =
            parse_guid(guid_str).ok_or_else(|| format!("Invalid power scheme GUID: {guid_str}"))?;
        // SAFETY: passes a valid initialized GUID to PowerSetActiveScheme.
        let status = unsafe { PowerSetActiveScheme(None, Some(&guid)) };
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("PowerSetActiveScheme failed: {}", status.0))
        }
    }

    /// Switch the display projection topology via `DisplaySwitch.exe`.
    pub fn set_display_topology(topology: DisplayTopology) -> Result<(), String> {
        let flag = match topology {
            DisplayTopology::PcScreenOnly => "/internal",
            DisplayTopology::Duplicate => "/clone",
            DisplayTopology::Extend => "/extend",
            DisplayTopology::SecondScreenOnly => "/external",
            DisplayTopology::Unknown => {
                return Err("Cannot apply DisplayTopology::Unknown".to_string());
            }
        };
        let exe = wide("DisplaySwitch.exe");
        let params = wide(flag);
        // SAFETY: invokes the standard Windows DisplaySwitch.exe binary with a fixed switch flag.
        let res = unsafe {
            ShellExecuteW(
                None,
                PCWSTR::null(),
                PCWSTR(exe.as_ptr()),
                PCWSTR(params.as_ptr()),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if res.0 as isize > 32 {
            Ok(())
        } else {
            Err(format!("DisplaySwitch.exe failed: {}", res.0 as isize))
        }
    }

    /// Open a Windows Settings page (`ms-settings:...`). Rejects non-`ms-settings:` URIs.
    pub fn open_ms_settings(uri: &str) -> Result<(), String> {
        if !uri.starts_with("ms-settings:") {
            return Err(format!("Refusing non-ms-settings URI: {uri}"));
        }
        let target = wide(uri);
        // SAFETY: invokes the shell handler for a validated `ms-settings:` URI.
        let res = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(target.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if res.0 as isize > 32 {
            Ok(())
        } else {
            Err(format!("ShellExecuteW({uri}) failed: {}", res.0 as isize))
        }
    }
}

#[cfg(windows)]
pub use win::{
    open_ms_settings, query_monitor_brightness, query_network, query_snapshot,
    read_night_light_raw, set_display_topology, set_master_mute, set_master_volume,
    set_monitor_brightness, set_power_mode, set_session_mute, set_session_volume,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchor_flyout_rect_standard_bottom_right() {
        let rect = anchor_flyout_rect((0, 0, 1920, 1032), 360, 480, 12);
        assert_eq!(
            rect,
            (1920 - 12 - 360, 1032 - 12 - 480, 1920 - 12, 1032 - 12)
        );
    }

    #[test]
    fn anchor_flyout_rect_nonzero_origin_and_clamps() {
        let rect = anchor_flyout_rect((1920, 40, 2560, 720), 400, 900, 16);
        assert_eq!(rect.0, 2560 - 16 - 400);
        assert_eq!(rect.1, 40 + 16);
        assert_eq!(rect.2, 2560 - 16);
        assert_eq!(rect.3, 720);
    }

    #[test]
    fn volume_glyph_boundaries() {
        assert_eq!(volume_glyph(50, true), "\u{E74F}");
        assert_eq!(volume_glyph(0, false), "\u{E74F}");
        assert_eq!(volume_glyph(1, false), "\u{E993}");
        assert_eq!(volume_glyph(33, false), "\u{E993}");
        assert_eq!(volume_glyph(34, false), "\u{E994}");
        assert_eq!(volume_glyph(66, false), "\u{E994}");
        assert_eq!(volume_glyph(67, false), "\u{E995}");
        assert_eq!(volume_glyph(100, false), "\u{E995}");
    }

    #[test]
    fn night_light_cloudstore_parser() {
        assert!(!parse_night_light_cloudstore(&[]));
        assert!(!parse_night_light_cloudstore(&[0u8; 20]));
        let mut off_blob = vec![0u8; 41];
        off_blob[18] = 0x13;
        off_blob[23] = 0x02;
        off_blob[24] = 0x01;
        assert!(!parse_night_light_cloudstore(&off_blob));

        let mut on_blob = vec![0u8; 43];
        on_blob[18] = 0x15;
        on_blob[23] = 0x10;
        on_blob[24] = 0x00;
        assert!(parse_night_light_cloudstore(&on_blob));
    }

    #[test]
    fn format_link_speed_units() {
        assert_eq!(format_link_speed(0), "");
        assert_eq!(format_link_speed(u64::MAX), "");
        assert_eq!(format_link_speed(500), "500 bit/s");
        assert_eq!(format_link_speed(54_000), "54 Kbit/s");
        assert_eq!(format_link_speed(100_000_000), "100 Mbit/s");
        assert_eq!(format_link_speed(1_000_000_000), "1 Gbit/s");
        assert_eq!(format_link_speed(2_500_000_000), "2,5 Gbit/s");
    }

    #[test]
    fn classify_adapter_types() {
        assert_eq!(
            classify_adapter(
                IF_TYPE_ETHERNET_CSMACD,
                "Realtek PCIe 2.5GbE Family Controller"
            ),
            NetKind::Ethernet
        );
        assert_eq!(
            classify_adapter(IF_TYPE_IEEE80211, "Intel(R) Wi-Fi 6E AX211"),
            NetKind::Wifi
        );
        assert_eq!(
            classify_adapter(IF_TYPE_ETHERNET_CSMACD, "Generic Wireless LAN Adapter"),
            NetKind::Wifi
        );
        assert_eq!(classify_adapter(53, "TAP Interface"), NetKind::Other);
    }

    #[test]
    fn virtual_adapter_filtering() {
        assert!(is_virtual_adapter(
            "Hyper-V Virtual Ethernet Adapter",
            "vEthernet (WSL)"
        ));
        assert!(is_virtual_adapter("WAN Miniport (IPv6)", "WAN Miniport"));
        assert!(is_virtual_adapter(
            "Bluetooth Device (Personal Area Network)",
            "Bluetooth"
        ));
        assert!(!is_virtual_adapter(
            "Realtek PCIe 2.5GbE Family Controller",
            "Ethernet"
        ));
        assert!(!is_virtual_adapter("Intel(R) Wi-Fi 6 AX201", "WLAN"));
    }

    #[test]
    fn clean_session_label_rules() {
        assert_eq!(
            clean_session_label("Spotify", Some("spotify"), false),
            "Spotify"
        );
        assert_eq!(
            clean_session_label("@%SystemRoot%\\System32\\AudioSrv.Dll,-202", None, true),
            "Systemsounds"
        );
        assert_eq!(clean_session_label("", Some("chrome"), false), "chrome");
        assert_eq!(clean_session_label("@res,1", None, false), "Unbekannte App");
    }

    #[test]
    fn classify_power_scheme_known_and_custom() {
        assert_eq!(
            classify_power_scheme(GUID_POWER_SAVER, ""),
            (PowerMode::BestEfficiency, "Energiesparen".to_string())
        );
        assert_eq!(
            classify_power_scheme("{381B4222-F694-41F0-9685-FF5BB260DF2E}", "Balanced"),
            (PowerMode::Balanced, "Ausbalanciert".to_string())
        );
        assert_eq!(
            classify_power_scheme(GUID_HIGH_PERF, ""),
            (PowerMode::BestPerformance, "Höchstleistung".to_string())
        );
        assert_eq!(
            classify_power_scheme("11111111-2222-3333-4444-555555555555", "Gaming"),
            (
                PowerMode::Custom("Gaming".to_string()),
                "Gaming".to_string()
            )
        );
    }

    #[test]
    fn summarize_primary_network_precedence() {
        let wifi = NetAdapterInfo {
            name: "WLAN".to_string(),
            kind: NetKind::Wifi,
            connected: true,
            ..Default::default()
        };
        let eth = NetAdapterInfo {
            name: "Ethernet".to_string(),
            kind: NetKind::Ethernet,
            connected: true,
            ..Default::default()
        };
        assert_eq!(
            summarize_primary_network(std::slice::from_ref(&wifi), true),
            (false, "Flugzeugmodus".to_string(), NetKind::Other)
        );
        assert_eq!(
            summarize_primary_network(&[wifi.clone(), eth], false),
            (true, "Ethernet".to_string(), NetKind::Ethernet)
        );
        assert_eq!(
            summarize_primary_network(&[wifi], false),
            (true, "WLAN".to_string(), NetKind::Wifi)
        );
        assert_eq!(
            summarize_primary_network(&[], false),
            (false, "Nicht verbunden".to_string(), NetKind::Other)
        );
    }

    #[test]
    fn no_em_dashes_in_quick_settings_source() {
        let src = include_str!("quick_settings.rs");
        assert!(
            !src.contains('\u{2014}'),
            "em-dash found in quick_settings.rs"
        );
    }

    #[cfg(windows)]
    #[test]
    fn probe_live_quick_settings_snapshot() {
        let t0 = std::time::Instant::now();
        let snap = query_snapshot();
        let snap_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = std::time::Instant::now();
        let brightness = query_monitor_brightness();
        let bright_ms = t1.elapsed().as_secs_f64() * 1000.0;

        let nl_raw = read_night_light_raw();
        let nl_hex = nl_raw
            .as_ref()
            .map(|b| {
                b.iter()
                    .map(|x| format!("{x:02x}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_else(|| "<none>".to_string());

        println!("=== QUICK SETTINGS READ-ONLY PROBE ===");
        println!("query_snapshot elapsed: {snap_ms:.2} ms");
        println!("query_monitor_brightness elapsed: {bright_ms:.2} ms -> {brightness:?}");
        println!("work_area: {:?}", snap.work_area);
        println!(
            "audio: available={} vol={}% muted={} default={:?}",
            snap.audio.available,
            snap.audio.volume_pct,
            snap.audio.muted,
            snap.audio.default_device_name
        );
        println!("audio devices ({}):", snap.audio.devices.len());
        for d in &snap.audio.devices {
            println!(
                "  - [{}] {} (id={})",
                if d.is_default { "*" } else { " " },
                d.name,
                d.id
            );
        }
        println!("audio sessions ({}):", snap.audio.sessions.len());
        for s in &snap.audio.sessions {
            println!(
                "  - pid={} sys={} vol={}% muted={} name={:?}",
                s.pid, s.is_system, s.volume_pct, s.muted, s.name
            );
        }
        println!(
            "network: connected={} primary={:?} kind={:?} airplane={}",
            snap.network.connected,
            snap.network.primary_label,
            snap.network.primary_kind,
            snap.network.airplane_mode
        );
        for a in &snap.network.adapters {
            println!(
                "  - {:?} up={} {}Mbps ipv4={} name={:?} desc={:?}",
                a.kind, a.connected, a.link_mbps, a.ipv4, a.name, a.description
            );
        }
        println!(
            "bluetooth: radio_present={} radio_on={} devices={}",
            snap.bluetooth.radio_present,
            snap.bluetooth.radio_on,
            snap.bluetooth.devices.len()
        );
        for d in &snap.bluetooth.devices {
            println!(
                "  - connected={} remembered={} name={:?}",
                d.connected, d.remembered, d.name
            );
        }
        println!(
            "power: has_battery={} pct={:?} on_ac={} energy_saver={} mode={:?} scheme={:?}",
            snap.power.has_battery,
            snap.power.battery_pct,
            snap.power.on_ac,
            snap.power.energy_saver,
            snap.power.mode,
            snap.power.scheme_name
        );
        println!(
            "display: monitors={} topology={:?} night_light_on={}",
            snap.display.monitor_count, snap.display.topology, snap.display.night_light_on
        );
        println!(
            "night_light raw ({} bytes): {nl_hex}",
            nl_raw.as_ref().map_or(0, Vec::len)
        );
        println!("=== END PROBE ===");

        assert!(snap.work_area.2 > snap.work_area.0);
        assert!(snap.work_area.3 > snap.work_area.1);
    }
}
