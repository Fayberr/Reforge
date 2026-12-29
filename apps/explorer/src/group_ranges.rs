//! Group ranges from Windows: labels and boundaries come from the property system, so they are
//! right in every language and follow later Windows changes. See `reforge_win::groups`.

use crate::grouping::{GroupBy, GroupItem, Ranges};

/// FILETIME of 1980-01-01 00:00 UTC. The shell shows no date (and groups under "Nicht
/// angegeben") for anything older: the test fixture `dates\d10.txt` has a blank date in stock.
const FIRST_VALID_TIME: u64 = 119_600_064_000_000_000;

/// Place `items` into the ranges of the property `group_by` stands for. `None` for Type (it has
/// no ranges, see `grouping::build_type_groups`) and when Windows gives no range list.
pub fn ranges_for(group_by: GroupBy, items: &[GroupItem]) -> Option<Ranges> {
    use reforge_win::groups::{Value, classify, name_ranges, unspecified_label};
    let unspecified = unspecified_label().unwrap_or_else(|| "Unspecified".to_string());
    match group_by {
        GroupBy::Modified | GroupBy::Created => {
            let (prop, timestamps): (&str, Vec<u64>) = if group_by == GroupBy::Created {
                (
                    "System.DateCreated",
                    items.iter().map(|i| i.created).collect(),
                )
            } else {
                (
                    "System.DateModified",
                    items.iter().map(|i| i.modified).collect(),
                )
            };
            let values: Vec<Value> = timestamps.iter().map(|&t| Value::Time(t)).collect();
            let valid: Vec<usize> = (0..items.len())
                .filter(|&i| timestamps[i] >= FIRST_VALID_TIME)
                .collect();
            let placed = classify(prop, &valid.iter().map(|&i| values[i]).collect::<Vec<_>>())?;
            let mut index = vec![None; items.len()];
            for (slot, &i) in valid.iter().enumerate() {
                index[i] = placed.index[slot];
            }
            Some(Ranges {
                labels: placed.labels,
                index,
                unspecified,
            })
        }
        GroupBy::Size => {
            let files: Vec<usize> = (0..items.len()).filter(|&i| !items[i].is_dir).collect();
            let placed = classify(
                "System.Size",
                &files
                    .iter()
                    .map(|&i| Value::Size(items[i].size))
                    .collect::<Vec<_>>(),
            )?;
            let mut index = vec![None; items.len()];
            for (slot, &i) in files.iter().enumerate() {
                index[i] = placed.index[slot];
            }
            Some(Ranges {
                labels: placed.labels,
                index,
                unspecified,
            })
        }
        GroupBy::Name => {
            let ranges = name_ranges()?;
            let last = (ranges.labels.len() - 1) as u32;
            // The two "Weitere" ranges (before the digits, after the letters) are one group in
            // stock, placed after the letters.
            let index = items
                .iter()
                .map(|i| {
                    let r = ranges.index(crate::grouping::name_for_ranges(&i.name)) as u32;
                    Some(if r == 0 { last } else { r })
                })
                .collect();
            Some(Ranges {
                labels: ranges.labels,
                index,
                unspecified,
            })
        }
        GroupBy::Type
        | GroupBy::Authors
        | GroupBy::Tags
        | GroupBy::Title
        | GroupBy::None
        | GroupBy::Folder => None,
    }
}
