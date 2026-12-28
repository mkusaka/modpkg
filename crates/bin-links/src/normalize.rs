//! npm-normalize-package-bin v6.0.0. ISC, Copyright (c) npm, Inc.
use crate::Platform;
use serde_json::Value;
use std::path::PathBuf;

// Object.keys enumerates array indices before other strings. The largest
// u32 is not an index, so it also serves as the stable non-index sort key.
fn index(key: &str) -> u32 {
    if key.starts_with('+') || (key.starts_with('0') && key.len() > 1) {
        return u32::MAX;
    }
    key.parse().unwrap_or(u32::MAX)
}

pub fn bins(pkg: &Value) -> Vec<(String, PathBuf)> {
    bins_for(pkg, Platform::native())
}

pub(crate) fn bins_for(pkg: &Value, platform: Platform) -> Vec<(String, PathBuf)> {
    let mut bins = Vec::<(String, PathBuf)>::new();
    let mut insert = |key: &str, value: &str| {
        let name = key
            .trim_end_matches(['/', '\\', ':'])
            .rsplit(['/', '\\', ':'])
            .next()
            .unwrap_or_default();
        if matches!(name, "" | "." | ".." | "__proto__") {
            return;
        }
        let mut path = PathBuf::new();
        for part in value.split(['/', '\\']) {
            match part {
                "." | "" => (),
                ".." => {
                    path.pop();
                }
                _ if part.contains(':') && platform.is_windows() => return,
                _ => path.push(part),
            }
        }
        if path.as_os_str().is_empty() {
            return;
        }
        if let Some((_, target)) = bins.iter_mut().find(|(k, _)| k == name) {
            *target = path;
        } else {
            bins.push((name.to_owned(), path));
        }
    };
    match &pkg["bin"] {
        Value::String(v) => {
            if let Some(key) = pkg["name"].as_str() {
                insert(key, v);
            }
        }
        Value::Object(o) => {
            // Sort before basename collisions, then enumerate the clean
            // object again below. A later alias may replace a numeric key.
            let mut entries: Vec<_> = o.iter().collect();
            entries.sort_by_key(|(key, _)| index(key));
            for (key, value) in entries {
                if let Some(value) = value.as_str() {
                    insert(key, value);
                }
            }
        }
        Value::Array(a) => {
            let mut entries = Vec::<(&str, &str)>::new();
            for value in a.iter().filter_map(Value::as_str) {
                let separator = |c| c == '/' || (platform.is_windows() && c == '\\');
                let basename = value.trim_end_matches(separator);
                let key = basename.rsplit(separator).next().unwrap_or_default();
                if let Some((_, target)) = entries.iter_mut().find(|(name, _)| *name == key) {
                    *target = value;
                } else {
                    entries.push((key, value));
                }
            }
            entries.sort_by_key(|(key, _)| index(key));
            for (key, value) in entries {
                insert(key, value);
            }
        }
        _ => (),
    }
    bins.sort_by_key(|(key, _)| index(key));
    bins
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // npm-normalize-package-bin v6.0.0 lib/index.js normalizeObject.
    #[test]
    fn numeric_bins_are_ordered_before_and_after_basename_collisions() {
        let pkg = json!({"bin": {
            "z": "z", "dir/2": "nested", "2": "two", "10": "ten", "01": "zero",
            "0": "zero", "4294967295": "big", "4294967294": "index", "dir/__proto__": "no"
        }});
        let expected = [
            ("0", "zero"),
            ("2", "nested"),
            ("10", "ten"),
            ("4294967294", "index"),
            ("z", "z"),
            ("01", "zero"),
            ("4294967295", "big"),
        ];
        assert_eq!(
            bins(&pkg),
            expected.map(|(name, file)| (name.to_owned(), PathBuf::from(file)))
        );
    }

    #[test]
    fn array_bins_keep_the_last_target_for_each_name() {
        let pkg = json!({"bin": ["a/10", "b/2", "x/10", "a/01", "x/1", "z/0"]});
        let entries = bins(&pkg);
        let names: Vec<_> = entries.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["0", "1", "2", "10", "01"]);
        assert_eq!(entries[3].1, PathBuf::from("x").join("10"));
    }
}
