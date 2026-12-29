//! Which folders have a view of their own that Windows must draw.
//!
//! Reforge handles ordinary folders and their display modes itself. The folders listed here
//! need Windows-specific content such as links, a Fonts gallery or a Network information bar.
//! Classification uses the existing shell identity and never creates a view to test a folder.
//! The measured cases are recorded in docs/experiments/hosted-views-2026-12-25.md.

/// A folder whose view Windows draws inside a Reforge window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostKind {
    /// All Control Panel items and every page below it.
    ControlPanel,
    /// `C:\Windows\Fonts`, the font gallery.
    Fonts,
    /// Network Connections (`shell:ConnectionsFolder`).
    Connections,
    /// Printers (`shell:PrintersFolder`) and Devices and Printers.
    Printers,
    /// Network (`shell:NetworkPlacesFolder`), with its information bar.
    Network,
}

impl HostKind {
    /// Reforge hides its own navigation pane on these pages (measured 2026-12-25 on the Control
    /// Panel, Fonts and Network Connections windows; Network hosts `IExplorerBrowser`'s own
    /// `EP_NavPane` so its info bar spans the full window width above both panes). Printers keeps
    /// Reforge's navigation pane.
    pub fn hides_nav_pane(self) -> bool {
        matches!(
            self,
            HostKind::ControlPanel | HostKind::Fonts | HostKind::Connections | HostKind::Network
        )
    }

    /// Reforge suppresses its own status strip on all hosted pages because `IExplorerBrowser`
    /// with `EBO_SHOWFRAMES` renders its own bottom area or status bar (Connections and Network
    /// previously showed two stacked status bars).
    pub fn keeps_status_bar(self) -> bool {
        false
    }

    /// The shell draws this page light unless told, while stock shows it dark. Connections is
    /// light in stock too (its frame is the old one), and the other pages are dark by themselves.
    pub fn needs_dark_nudge(self) -> bool {
        matches!(self, HostKind::Printers)
    }

    /// Stock shows the browser's own details pane (folder icon and item count) at the bottom of
    /// the Fonts page only.
    pub fn has_details_pane(self) -> bool {
        matches!(self, HostKind::Fonts)
    }

    /// Network enables `IExplorerBrowser`'s own navigation pane so its cream notice bar spans
    /// the full window width above both panes, matching stock Explorer.
    pub fn has_nav_pane(self) -> bool {
        matches!(self, HostKind::Network)
    }
}

const FONTS_CLSID: &str = "bd84b380-8ca2-1069-ab1d-08000948f534";

/// CLSIDs associated with the pages whose Windows content was captured.
const BY_CLSID: &[(&str, HostKind)] = &[
    // Network Connections
    (
        "7007acc7-3202-11d1-aad2-00805fc1270e",
        HostKind::Connections,
    ),
    // Fonts
    (FONTS_CLSID, HostKind::Fonts),
    // Printers
    ("2227a280-3aea-1069-a2de-08002b30309d", HostKind::Printers),
    // Network
    ("f02c1a0d-be21-4350-88b0-7367fc96ef3c", HostKind::Network),
    // Control Panel: the category root and both all-items identifiers
    (
        "5399e694-6ce5-4d6c-8fce-1d8870fdcba0",
        HostKind::ControlPanel,
    ),
    (
        "26ee0668-a00a-44d7-9371-beb064c98683",
        HostKind::ControlPanel,
    ),
    (
        "21ec2020-3aea-1069-a2dd-08002b30309d",
        HostKind::ControlPanel,
    ),
];

/// The kind of view a folder needs, from its desktop-absolute parsing name (`C:\Windows\Fonts`,
/// `::{26EE0668-...}\0`, `::{20D04FE0-...}\::{...}`), or `None` for a folder Reforge lists itself.
/// `fonts_dir` is `%WINDIR%\Fonts`.
pub fn classify(parsing: &str, fonts_dir: &str) -> Option<HostKind> {
    if is_fonts_path(parsing, fonts_dir) || parsing.eq_ignore_ascii_case("shell:Fonts") {
        return Some(HostKind::Fonts);
    }
    for (alias, kind) in [
        ("shell:ControlPanelFolder", HostKind::ControlPanel),
        ("shell:ConnectionsFolder", HostKind::Connections),
        ("shell:PrintersFolder", HostKind::Printers),
        ("shell:NetworkPlacesFolder", HostKind::Network),
    ] {
        if parsing.eq_ignore_ascii_case(alias) {
            return Some(kind);
        }
    }

    let parsing = parsing
        .strip_prefix("shell:")
        .unwrap_or(parsing)
        .trim_end_matches('\\');
    if !parsing.starts_with("::{") {
        return None;
    }
    let mut ids = parsing
        .split('\\')
        .filter_map(|part| part.strip_prefix("::{")?.strip_suffix('}'));
    let first = ids.next()?;
    let mut last = first;
    let mut control_ancestor = is_control_panel(first);
    for id in ids {
        last = id;
        control_ancestor |= is_control_panel(id);
    }
    BY_CLSID
        .iter()
        .find(|(clsid, kind)| {
            last.eq_ignore_ascii_case(clsid)
                && (*kind != HostKind::Network
                    || parsing.rsplit('\\').next().is_some_and(|leaf| {
                        leaf.strip_prefix("::{")
                            .and_then(|id| id.strip_suffix('}'))
                            .is_some_and(|id| id.eq_ignore_ascii_case(clsid))
                    }))
        })
        .map(|&(_, kind)| kind)
        .or_else(|| {
            if first.eq_ignore_ascii_case(FONTS_CLSID) {
                Some(HostKind::Fonts)
            } else {
                control_ancestor.then_some(HostKind::ControlPanel)
            }
        })
}

fn is_control_panel(id: &str) -> bool {
    BY_CLSID
        .iter()
        .any(|(clsid, kind)| *kind == HostKind::ControlPanel && id.eq_ignore_ascii_case(clsid))
}

/// Whether this is the system Fonts directory. A font family is a shell item identified by
/// the Fonts CLSID above. Ordinary files and paths below Fonts do not become hosted folders.
pub fn is_fonts_path(path: &str, fonts_dir: &str) -> bool {
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    path.trim_end_matches('\\')
        .eq_ignore_ascii_case(fonts_dir.trim_end_matches('\\'))
}

#[cfg(test)]
mod tests {
    use super::*;
    const FONTS: &str = "C:\\Windows\\Fonts";

    #[test]
    fn ordinary_paths_are_not_hosted() {
        assert_eq!(classify("C:\\Users\\a", FONTS), None);
        assert_eq!(
            classify("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", FONTS),
            None
        );
        assert_eq!(classify("\\\\localhost\\c$", FONTS), None);
    }

    #[test]
    fn fonts_folder_by_path_and_clsid() {
        assert_eq!(
            classify("c:\\windows\\fonts\\", FONTS),
            Some(HostKind::Fonts)
        );
        assert_eq!(
            classify("::{BD84B380-8CA2-1069-AB1D-08000948F534}", FONTS),
            Some(HostKind::Fonts)
        );
        assert_eq!(classify("C:\\Windows\\Fonts\\Arial", FONTS), None);
        assert_eq!(classify("C:\\Windows\\FontsX", FONTS), None);
    }

    #[test]
    fn specific_folders_win_over_the_control_panel() {
        let connections =
            "::{26EE0668-A00A-44D7-9371-BEB064C98683}\\3\\::{7007ACC7-3202-11D1-AAD2-00805FC1270E}";
        assert_eq!(classify(connections, FONTS), Some(HostKind::Connections));
        let page =
            "::{26EE0668-A00A-44D7-9371-BEB064C98683}\\0\\::{7B81BE6A-CE2B-4676-A29E-EB907A5126C5}";
        assert_eq!(classify(page, FONTS), Some(HostKind::ControlPanel));
        assert_eq!(
            classify("::{21EC2020-3AEA-1069-A2DD-08002B30309D}", FONTS),
            Some(HostKind::ControlPanel)
        );
        assert_eq!(
            classify("::{5399E694-6CE5-4D6C-8FCE-1D8870FDCBA0}", FONTS),
            Some(HostKind::ControlPanel)
        );
    }

    #[test]
    fn nav_pane_and_status_follow_the_measurements() {
        assert!(HostKind::ControlPanel.hides_nav_pane());
        assert!(HostKind::Network.hides_nav_pane());
        assert!(HostKind::Network.has_nav_pane());
        assert!(!HostKind::Printers.hides_nav_pane());
        assert!(!HostKind::Printers.has_nav_pane());
        assert!(HostKind::Fonts.has_details_pane());
        assert!(!HostKind::Network.has_details_pane());
        assert!(!HostKind::Connections.keeps_status_bar());
        assert!(!HostKind::Network.keeps_status_bar());
        assert!(!HostKind::ControlPanel.keeps_status_bar());
        assert!(!HostKind::Fonts.keeps_status_bar());
        assert!(!HostKind::Printers.keeps_status_bar());
    }

    #[test]
    fn aliases_and_nested_pidl_parsing_names() {
        assert_eq!(
            classify("shell:printersfolder", FONTS),
            Some(HostKind::Printers)
        );
        assert_eq!(
            classify("shell:ConnectionsFolder", FONTS),
            Some(HostKind::Connections)
        );
        assert_eq!(
            classify("shell:NetworkPlacesFolder", FONTS),
            Some(HostKind::Network)
        );
        assert_eq!(classify("shell:Fonts", FONTS), Some(HostKind::Fonts));
        let network_child = r"::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}\server\share";
        assert_eq!(classify(network_child, FONTS), None);
        let font = r"::{BD84B380-8CA2-1069-AB1D-08000948F534}\Arial";
        assert_eq!(classify(font, FONTS), Some(HostKind::Fonts));
        assert_eq!(
            classify(r"C:\x\::{bd84b380-8ca2-1069-ab1d-08000948f534}", FONTS),
            None
        );
    }

    #[test]
    fn fonts_path_compare_ignores_case_and_slash() {
        assert!(is_fonts_path("c:\\WINDOWS\\fonts\\", FONTS));
        assert!(!is_fonts_path("C:\\Windows\\Font", FONTS));
    }
}
