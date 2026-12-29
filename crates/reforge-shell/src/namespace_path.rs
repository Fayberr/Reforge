//! String-only shell locations and Win32 long-path conversion.

/// A shell parsing name, namespace ID, archive descendant, or UNC location.
pub fn is_shell_location(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.starts_with("shell:")
        || lower.starts_with("::{")
        || lower.starts_with("pidl:")
        || lower.split('\\').any(|p| p.ends_with(".zip"))
        || (s.starts_with("\\\\") && !s.starts_with("\\\\?\\") && !s.starts_with("\\\\.\\"))
}

/// Prefix only absolute filesystem paths. Shell parsing names never get a file prefix.
pub fn extended_path(path: &str) -> String {
    if path.starts_with("\\\\?\\") || path.starts_with("\\\\.\\") {
        return path.to_string();
    }
    if let Some(unc) = path.strip_prefix("\\\\") {
        return format!("\\\\?\\UNC\\{unc}");
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1..3] == *b":\\" {
        return format!("\\\\?\\{path}");
    }
    path.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_forms_and_archives() {
        for s in [
            "shell:Downloads",
            "shell:RecycleBinFolder",
            "::{123}",
            "shell:::{123}",
            "shell:Gallery",
            "\\\\server",
            "\\\\server\\share",
            "\\\\wsl.localhost",
            "C:\\a.ZIP",
            "C:\\a.zip\\nested",
            "pidl:0000",
        ] {
            assert!(is_shell_location(s), "{s}");
        }
        for s in ["C:\\plain", "C:\\a.zip.txt", "\\\\?\\C:\\plain"] {
            assert!(!is_shell_location(s), "{s}");
        }
    }

    #[test]
    fn long_path_prefix_is_idempotent_and_preserves_namespace_names() {
        for (from, to) in [
            ("C:\\deep\\", "\\\\?\\C:\\deep\\"),
            ("\\\\srv\\share\\a", "\\\\?\\UNC\\srv\\share\\a"),
            ("shell:Downloads", "shell:Downloads"),
            ("relative", "relative"),
        ] {
            assert_eq!(extended_path(from), to);
            assert_eq!(extended_path(to), to);
        }
    }
}
