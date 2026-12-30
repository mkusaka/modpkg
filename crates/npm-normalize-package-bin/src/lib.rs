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

// Both array reduction and the final clean object keep the original
// position of a replaced key. Index larger inputs without paying for a
// hash table in the usual single-command case.
fn reduce<'a, T>(fields: impl IntoIterator<Item = (&'a str, T)>) -> Vec<(&'a str, T)> {
    let mut out = Vec::<(&str, T)>::new();
    let mut positions = std::collections::HashMap::new();
    for (name, value) in fields {
        let pos = if out.len() < 16 {
            out.iter().position(|(key, _)| *key == name)
        } else {
            if positions.is_empty() {
                positions.extend(out.iter().enumerate().map(|(i, (key, _))| (*key, i)));
            }
            let i = *positions.entry(name).or_insert(out.len());
            (i < out.len()).then_some(i)
        };
        if let Some(i) = pos {
            out[i].1 = value;
        } else {
            out.push((name, value));
        }
    }
    out.sort_by_key(|(key, _)| index(key));
    out
}

fn bin_name(key: &str) -> Option<&str> {
    let name = key
        .trim_end_matches(['/', '\\', ':'])
        .rsplit(['/', '\\', ':'])
        .next()?;
    (!matches!(name, "" | "." | ".." | "__proto__")).then_some(name)
}

/// Apply npm's key ordering and last-write semantics. A consumer can
/// reject a target before it displaces an earlier valid entry.
pub fn entries<T>(
    pkg: &Value,
    windows: bool,
    mut target: impl FnMut(&str) -> Option<T>,
) -> Vec<(String, T)> {
    let raw = match &pkg["bin"] {
        Value::String(v) if v.is_empty() => return Vec::new(),
        Value::String(v) => {
            return match pkg["name"].as_str().and_then(bin_name) {
                Some(name) => target(v)
                    .map(|path| vec![(name.to_owned(), path)])
                    .unwrap_or_default(),
                None => Vec::new(),
            };
        }
        Value::Object(o) if canonical_keys(o) => {
            // Unique, already-clean keys cannot collide. Validate each
            // target exactly once, in Object.keys order, without a second
            // names vector or hash table.
            return o
                .iter()
                .filter_map(|(name, value)| {
                    let path = target(value.as_str()?)?;
                    Some((name.clone(), path))
                })
                .collect();
        }
        Value::Object(o) => {
            // Sort before basename collisions, then enumerate the clean
            // object again below. A later alias may replace a numeric key.
            let mut entries: Vec<_> = o
                .iter()
                .filter_map(|(key, value)| Some((key.as_str(), value.as_str()?)))
                .collect();
            entries.sort_by_key(|(key, _)| index(key));
            entries
        }
        Value::Array(a) => reduce(a.iter().filter_map(Value::as_str).map(|value| {
            let separator = |c| c == '/' || (windows && c == '\\');
            // path.win32.basename strips a drive prefix before the
            // array reduction. Keep the original target for validation.
            let path = match value.as_bytes() {
                [drive, b':', ..] if windows && drive.is_ascii_alphabetic() => &value[2..],
                _ => value,
            };
            let basename = path.trim_end_matches(separator);
            let key = basename.rsplit(separator).next().unwrap_or_default();
            (key, value)
        })),
        _ => return Vec::new(),
    };
    let clean = raw.into_iter().filter_map(|(key, value)| {
        let name = bin_name(key)?;
        Some((name, target(value)?))
    });
    reduce(clean)
        .into_iter()
        .map(|(name, path)| (name.to_owned(), path))
        .collect()
}

// Use slash-separated metadata on every host. Filesystem consumers
// supply a native path conversion with their own platform checks.
fn portable(value: &str) -> Option<Value> {
    let mut path = String::with_capacity(value.len());
    for part in value.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                path.truncate(path.rfind('/').unwrap_or(0));
            }
            p => {
                if !path.is_empty() {
                    path.push('/');
                }
                path.push_str(p);
            }
        }
    }
    if path.is_empty() {
        return None;
    }
    if value.ends_with(['/', '\\']) {
        path.push('/');
    }
    Some(Value::String(path))
}

// npm/npm-normalize-package-bin v6.0.0 normalizeObject uses path.join
// rooted at "/" and preserves a final separator on nonempty targets.
#[test]
fn portable_targets_keep_trailing_slashes_and_collapse_parents() {
    for (target, expected) in [
        ("tool", "tool"),
        ("bin/tool", "bin/tool"),
        ("a/../../bin///tool", "bin/tool"),
        ("foo/bar/../", "foo/"),
        ("/foo/bar/..", "foo"),
        (r"bin\nested\..\tool", "bin/tool"),
        ("日本語/a/../b/", "日本語/b/"),
        ("a/.../b", "a/.../b"),
    ] {
        assert_eq!(portable(target), Some(Value::from(expected)));
    }
    for target in ["a/..", "./", "/", "../.."] {
        assert_eq!(portable(target), None);
    }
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

// npm/npm-normalize-package-bin v6.0.0 lib/index.js normalizeArray
// and normalizeObject enumerate numeric keys before aliases at both steps.
#[test]
fn large_bin_lists_keep_the_first_position_and_last_valid_target() {
    let mut paths: Vec<_> = (0..100).map(|i| format!("bin/tool{i}")).collect();
    for path in ["alias:tool2", "another/tool2", "10", "2", "dir/10", "dir/2"] {
        paths.push(path.into());
    }
    let pkg = serde_json::json!({"bin":paths});
    for windows in [false, true] {
        let bins = entries(&pkg, windows, |s| Some(s.to_owned()));
        assert_eq!(bins.len(), 102);
        assert_eq!(bins[0], ("2".to_owned(), "dir/2".to_owned()));
        assert_eq!(bins[1], ("10".to_owned(), "dir/10".to_owned()));
        assert_eq!(bins[4], ("tool2".to_owned(), "alias:tool2".to_owned()));
        let filtered = entries(&pkg, windows, |s| (!s.contains(':')).then(|| s.to_owned()));
        assert_eq!(
            filtered[4],
            ("tool2".to_owned(), "another/tool2".to_owned())
        );
    }
}

// npm/npm-normalize-package-bin v6.0.0 lib/index.js removes a falsy bin
// before normalizeString can derive a name or inspect a target.
#[test]
fn empty_string_shorthand_never_reaches_the_target_consumer() {
    use serde_json::json;

    for bin in [json!(""), json!(false), json!(0), Value::Null] {
        let mut pkg = json!({"name":"demo","bin":bin});
        for windows in [false, true] {
            let bins = entries(&pkg, windows, |target| Some(target.to_owned()));
            assert!(bins.is_empty());
        }
        normalize(&mut pkg);
        assert_eq!(pkg, json!({"name":"demo"}));
    }
}

// npm/npm-normalize-package-bin v6.0.0 normalizeObject skips non-string
// entries and preserves Object.keys order through target filtering.
#[test]
fn direct_object_entries_still_validate_each_string_target_in_order() {
    let pkg = serde_json::json!({"bin":{"2":"first","bad":0,"drop":"skip","z":"last"}});
    let mut calls = Vec::new();
    let bins = entries(&pkg, false, |target| {
        calls.push(target.to_owned());
        (target != "skip").then_some(calls.len())
    });
    assert_eq!(calls, ["first", "skip", "last"]);
    assert_eq!(bins, [("2".to_owned(), 1), ("z".to_owned(), 3)]);
}

fn canonical_keys(bins: &serde_json::Map<String, Value>) -> bool {
    bins.keys().is_sorted_by_key(|key| index(key))
        && bins.keys().all(|key| bin_name(key) == Some(key.as_str()))
}

// Most registry manifests already carry normalized object bins. A
// fast path must still honor Object.keys order and reject every alias
// or target that would be rewritten by the platform-independent pass.
fn canonical(bins: &serde_json::Map<String, Value>) -> bool {
    !bins.is_empty()
        && canonical_keys(bins)
        && bins.values().all(|value| {
            value.as_str().is_some_and(|path| {
                // path.join retains one trailing separator.
                let path = path.strip_suffix('/').unwrap_or(path);
                let normal = |part: &str| !matches!(part, "" | "." | "..");
                !path.contains('\\') && path.split('/').all(normal)
            })
        })
}

// npm/npm-normalize-package-bin v6.0.0 lib/index.js normalizeObject.
#[test]
fn canonical_objects_are_reused_without_skipping_target_or_key_cleanup() {
    use serde_json::json;

    let mut pkg = json!({"bin":{"1":"lib/a","tool":"bin/tool"}});
    let original = pkg["bin"]["tool"].as_str().unwrap().as_ptr();
    normalize(&mut pkg);
    assert_eq!(pkg["bin"]["tool"].as_str().unwrap().as_ptr(), original);

    let mut pkg = json!({"bin":{"tool":"lib/bin/"}});
    let original = pkg["bin"]["tool"].as_str().unwrap().as_ptr();
    normalize(&mut pkg);
    assert_eq!(pkg["bin"]["tool"].as_str().unwrap().as_ptr(), original);
    for path in ["lib//", "./lib/", "/lib/", "lib/a/../"] {
        let mut pkg = json!({"bin":{"tool":path}});
        normalize(&mut pkg);
        assert_eq!(pkg["bin"]["tool"], "lib/", "{path}");
    }

    let mut pkg = json!({"bin":{"tool":"x","2":"lib/b","a:tool":"./bin/../run","bad":0}});
    normalize(&mut pkg);
    assert_eq!(pkg["bin"].to_string(), r#"{"2":"lib/b","tool":"run"}"#);
    for value in [json!({}), json!({"x":""}), json!({"..":"a"})] {
        let mut pkg = json!({"bin":value});
        normalize(&mut pkg);
        assert!(pkg.get("bin").is_none());
    }
}

/// Normalize in place without changing the position of the bin field.
pub fn normalize(pkg: &mut Value) {
    match pkg.get("bin") {
        None => return,
        Some(Value::Object(bins)) if canonical(bins) => return,
        _ => {}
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
