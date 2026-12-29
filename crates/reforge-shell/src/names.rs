//! Explorer-style collision numbering, with the base name supplied by Windows.

pub fn unique_name(base: &str, mut exists: impl FnMut(&str) -> bool) -> String {
    if !exists(base) {
        return base.to_owned();
    }
    for number in 2u64.. {
        let name = format!("{base} ({number})");
        if !exists(&name) {
            return name;
        }
    }
    unreachable!("exhausted folder name suffixes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localized_base_and_collision_gaps() {
        assert_eq!(unique_name("Neuer Ordner", |_| false), "Neuer Ordner");
        assert_eq!(
            unique_name("新しいフォルダー", |s| s == "新しいフォルダー"),
            "新しいフォルダー (2)"
        );
        assert_eq!(
            unique_name("Neuer Ordner", |s| [
                "Neuer Ordner",
                "Neuer Ordner (2)",
                "Neuer Ordner (4)"
            ]
            .contains(&s)),
            "Neuer Ordner (3)"
        );
    }
}
