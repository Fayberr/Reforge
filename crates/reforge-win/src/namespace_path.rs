//! Split an absolute UTF-16 path for component-wise shell parsing, without MAX_PATH buffers.
pub fn components(path: &[u16]) -> Option<Vec<Vec<u16>>> {
    if path.contains(&0) {
        return None;
    }
    let unc_prefix: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
    let prefix: Vec<u16> = r"\\?\".encode_utf16().collect();
    let unc;
    let path = if path.starts_with(&unc_prefix) {
        unc = [vec![92, 92], path[8..].to_vec()].concat();
        &unc
    } else {
        path.strip_prefix(prefix.as_slice()).unwrap_or(path)
    };
    let root_end = if path.get(1..3) == Some(&[58, 92]) {
        3
    } else if path.starts_with(&[92, 92]) {
        let server_end = path[2..].iter().position(|&c| c == 92)? + 2;
        path[server_end + 1..]
            .iter()
            .position(|&c| c == 92)
            .map(|i| server_end + 2 + i)
            .unwrap_or(path.len())
    } else {
        return None;
    };
    let mut root = path[..root_end].to_vec();
    if root.last() != Some(&92) {
        root.push(92);
    }
    let mut out = vec![root];
    for component in path[root_end..]
        .split(|&c| c == 92)
        .filter(|p| !p.is_empty())
    {
        if component == [46] {
            continue;
        }
        if component == [46, 46] {
            if out.len() > 1 {
                out.pop();
            }
        } else {
            out.push(component.to_vec());
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drive_unc_extended_and_dot_segments() {
        for (path, want) in [
            (r"C:\a\b", vec!["C:\\", "a", "b"]),
            (r"\\?\C:\a\..\b", vec!["C:\\", "b"]),
            (r"\\server\share\a", vec![r"\\server\share\", "a"]),
            (r"\\?\UNC\server\share\a", vec![r"\\server\share\", "a"]),
        ] {
            let parts = components(&path.encode_utf16().collect::<Vec<_>>()).unwrap();
            assert_eq!(
                parts
                    .into_iter()
                    .map(|p| String::from_utf16(&p).unwrap())
                    .collect::<Vec<_>>(),
                want
            );
        }
    }
    #[test]
    fn preserves_non_unicode_and_rejects_non_paths() {
        assert_eq!(components(&[67, 58, 92, 0xd800]).unwrap()[1], [0xd800]);
        assert!(components(&[67, 58, 92, 0]).is_none());
        assert!(components(&[97, 98]).is_none());
    }
}
