//! npm-normalize-package-bin v6.0.0. ISC, Copyright (c) npm, Inc.
use serde_json::Value;

// Object.keys enumerates array indices before other strings. The largest
// u32 is not an index, so it also serves as the stable non-index sort key.
fn index(key: &str) -> u32 {
    if key.starts_with('+') || (key.starts_with('0') && key.len() > 1) {
        return u32::MAX;
    }
    key.parse().unwrap_or(u32::MAX)
}

/// Apply npm's key ordering and last-write semantics. A consumer can
/// reject a target before it displaces an earlier valid entry.
pub fn entries<T>(
    pkg: &Value,
    windows: bool,
    mut target: impl FnMut(&str) -> Option<T>,
) -> Vec<(String, T)> {
    let mut bins = Vec::<(String, T)>::new();
    let mut insert = |key: &str, value: &str| {
        let name = key
            .trim_end_matches(['/', '\\', ':'])
            .rsplit(['/', '\\', ':'])
            .next()
            .unwrap_or_default();
        if matches!(name, "" | "." | ".." | "__proto__") {
            return;
        }
        let Some(path) = target(value) else {
            return;
        };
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
                let separator = |c| c == '/' || (windows && c == '\\');
                // path.win32.basename strips a drive prefix before the
                // array reduction. Keep the original target for validation.
                let path = match value.as_bytes() {
                    [drive, b':', ..] if windows && drive.is_ascii_alphabetic() => &value[2..],
                    _ => value,
                };
                let basename = path.trim_end_matches(separator);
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

// Use slash-separated metadata on every host. Filesystem consumers
// supply a native path conversion with their own platform checks.
fn portable(value: &str) -> Option<Value> {
    let mut parts = Vec::new();
    for part in value.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    if parts.is_empty() {
        return None;
    }
    let mut path = parts.join("/");
    if value.ends_with(['/', '\\']) {
        path.push('/');
    }
    Some(Value::String(path))
}

// npm/npm-normalize-package-bin v6.0.0 lib/index.js normalizeArray
// resolves duplicate basenames before normalizeObject sanitizes key colons.
#[test]
fn windows_array_basenames_drop_drive_prefixes_before_duplicate_resolution() {
    for (target, windows, expected) in [
        ("C:bin", true, "dir/bin"),
        ("x:bin", true, "dir/bin"),
        ("1:bin", true, "1:bin"),
        ("C:bin", false, "C:bin"),
    ] {
        let pkg = serde_json::json!({"bin":["bin", target, "dir/bin"]});
        let bins = entries(&pkg, windows, |s| Some(s.to_owned()));
        assert_eq!(bins, [("bin".to_owned(), expected.to_owned())]);
    }
}

/// Normalize in place without changing the position of the bin field.
pub fn normalize(pkg: &mut Value) {
    if pkg.get("bin").is_none() {
        return;
    }
    let bins = entries(pkg, cfg!(windows), portable);
    if let Some(obj) = pkg.as_object_mut() {
        if bins.is_empty() {
            obj.shift_remove("bin");
        } else {
            obj.insert("bin".into(), Value::Object(bins.into_iter().collect()));
        }
    }
}
