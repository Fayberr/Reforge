//! The window icon of Reforge Explorer: Windows' own File Explorer icon, read from `explorer.exe` at
//! run time, so nothing is bundled and it follows Windows. `explorer.exe`, icon 0 is the location
//! stock's own File Explorer shortcuts (taskbar pin, Start menu) use.
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::{
            Shell::SHDefExtractIconW,
            WindowsAndMessaging::{
                GetSystemMetrics, HICON, ICON_BIG, ICON_SMALL, SM_CXICON, SM_CXSMICON,
                SendMessageW, WM_SETICON,
            },
        },
    },
    core::PCWSTR,
};

/// `%SystemRoot%\explorer.exe` as a null-terminated wide string.
fn explorer_exe() -> Vec<u16> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut path = std::path::PathBuf::from(root);
    path.push("explorer.exe");
    path.to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

/// Gives `hwnd` the File Explorer icon in both sizes (title bar and taskbar). Returns false when
/// Windows could not hand the icon out; the window then keeps the generic one.
pub fn set_file_explorer_icon(hwnd: HWND) -> bool {
    let path = explorer_exe();
    // SAFETY: GetSystemMetrics has no preconditions.
    let (big, small) = unsafe { (GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CXSMICON)) };
    // SHDefExtractIconW takes the large size in the low word and the small size in the high word.
    let sizes = (big.clamp(16, 256) as u32) | ((small.clamp(16, 256) as u32) << 16);
    let (mut large, mut little) = (HICON::default(), HICON::default());
    // SAFETY: `path` is a live null-terminated string and both out pointers are to live locals.
    let extracted = unsafe {
        SHDefExtractIconW(
            PCWSTR(path.as_ptr()),
            0,
            0,
            Some(&mut large),
            Some(&mut little),
            sizes,
        )
    };
    if extracted.is_err() || (large.is_invalid() && little.is_invalid()) {
        return false;
    }
    // SAFETY: `hwnd` is a window of this thread; the icons stay alive for the window's life
    // (they are freed when the process ends), and WM_SETICON takes an HICON in LPARAM.
    unsafe {
        for (kind, icon) in [(ICON_BIG, large), (ICON_SMALL, little)] {
            if icon.is_invalid() {
                continue;
            }
            SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(kind as usize)),
                Some(LPARAM(icon.0 as isize)),
            );
        }
    }
    true
}

#[cfg(test)]
mod tests {
    #[test]
    fn explorer_exe_path_is_null_terminated_and_ends_in_explorer() {
        let path = super::explorer_exe();
        assert_eq!(path.last(), Some(&0));
        let text = String::from_utf16_lossy(&path[..path.len() - 1]).to_lowercase();
        assert!(text.ends_with("explorer.exe"), "{text}");
    }
}
