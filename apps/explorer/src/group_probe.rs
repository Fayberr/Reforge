//! `--groups-describe <property>` and `--groups-classify`: what Windows says about group ranges.

#[cfg(windows)]
pub fn describe(property: &str) -> Result<(), Box<dyn std::error::Error>> {
    for line in reforge_win::groups::describe(property) {
        println!("{line}");
    }
    Ok(())
}

/// `--groups-classify <property> <value>...`: values are FILETIME ticks (date), bytes (size) or
/// names (text); prints the range label of each.
#[cfg(windows)]
pub fn classify(property: &str, values: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use reforge_win::groups::Value;
    let parsed: Vec<Value> = values
        .iter()
        .map(|v| match (property, v.parse::<u64>()) {
            ("System.DateModified", Ok(t)) => Value::Time(t),
            ("System.Size", Ok(s)) => Value::Size(s),
            _ => Value::Text(v.as_str()),
        })
        .collect();
    let result = reforge_win::groups::classify(property, &parsed).ok_or("no ranges")?;
    for (v, i) in values.iter().zip(&result.index) {
        let label = i
            .map(|i| result.labels[i as usize].as_str())
            .unwrap_or("(none)");
        println!("{v}\t{i:?}\t{label}");
    }
    Ok(())
}

/// `--groups-library <location>`: the folders Windows lists for a library.
#[cfg(windows)]
pub fn library(location: &str) -> Result<(), Box<dyn std::error::Error>> {
    let folders = reforge_win::groups::library_folders(location).ok_or("not a library")?;
    for f in folders {
        println!("{:?} | {:?} | {:?}", f.name, f.path, f.location);
    }
    Ok(())
}

/// `--groups-names <name>...`: which name range each name falls into.
#[cfg(windows)]
pub fn names(values: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let ranges = reforge_win::groups::name_ranges().ok_or("no name ranges")?;
    for v in values {
        let i = ranges.index(v);
        println!("{v}\t{i}\t{}", ranges.labels[i]);
    }
    Ok(())
}
