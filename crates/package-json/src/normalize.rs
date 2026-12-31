//! @npmcli/package-json/lib/normalize.js. Apply only the steps selected by
//! normalizeSteps or fixSteps. Raw load / save never implicitly rewrites fields.
use crate::PackageJson;
use modpkg_hosted_git_info::from_url;
use modpkg_node_semver::{Options, SemVer};
#[cfg(test)]
use serde_json::json;
use serde_json::{Map, Value};
use std::path::{Component, Path};

const NORMALIZE_STEPS: &[&str] = &[
    "_attributes",
    "_id",
    "bundledDependencies",
    "bundleDependencies",
    "overrides",
    "optionalDedupe",
    "scripts",
    "funding",
    "bin",
    "binDir",
];
const SYNC_STEPS: &[&str] = &[
    "_id",
    "bundledDependencies",
    "bundleDependencies",
    "overrides",
    "optionalDedupe",
    "scripts",
    "funding",
];

macro_rules! change {
    ($changes:expr, $($args:tt)*) => {
        if let Some(log)=$changes.as_deref_mut(){log.push(format!($($args)*));}
    };
}

#[path = "normalize_data.rs"]
mod normalize_data;
pub(crate) use normalize_data::{
    description, indexed_length, normalize_keywords, normalize_people, present,
};
fn bin_directory(data: &Value) -> Result<Option<&str>, String> {
    let dir = &data["directories"]["bin"];
    if present(&data["bin"]) || !present(dir) {
        return Ok(None);
    }
    let dir = dir.as_str().ok_or("ref.replace is not a function")?;
    Ok(Some(dir))
}

fn validate_bin_array(data: &Value, changes: Option<&mut Vec<String>>) -> Result<(), String> {
    if let Some(invalid) = data["bin"]
        .as_array()
        .and_then(|paths| paths.iter().find(|path| !path.is_string()))
    {
        // normalize.js reduces the entire array with path.basename before
        // assigning the result. Unlike object entries, a bad element aborts
        // the conversion and leaves the original array in the manifest.
        if let Some(log) = changes {
            log.push(r#""bin" was converted to an object"#.into());
        }
        let received = match invalid {
            Value::Null => "null".to_owned(),
            Value::Bool(b) => format!("type boolean ({b})"),
            Value::Number(n) => {
                // Node inspects an invalid path argument, retaining -0.
                let value = n.as_f64().unwrap();
                if value == 0.0 && value.is_sign_negative() {
                    "type number (-0)".to_owned()
                } else {
                    format!("type number ({})", field_label(invalid)?)
                }
            }
            Value::Array(_) => "an instance of Array".to_owned(),
            Value::Object(_) => "an instance of Object".to_owned(),
            Value::String(_) => unreachable!(),
        };
        return Err(format!(
            r#"The "path" argument must be of type string. Received {received}"#
        ));
    }
    Ok(())
}

pub(super) fn normalize_bin(
    data: &mut Value,
    root: Option<&Path>,
    changes: Option<&mut Vec<String>>,
) -> Result<(), String> {
    if let Some(root) = root
        && let Some(dir) = bin_directory(data)?
    {
        let mut prefix = crate::prepare::relative(dir);
        if !prefix.is_empty() && dir.ends_with(['/', '\\', ':']) {
            prefix.push('/');
        }
        let mut path = root.to_owned();
        for component in Path::new(&prefix).components() {
            match component {
                Component::CurDir => continue,
                Component::Normal(part) => path.push(part),
                _ => return Err("Invalid directories.bin".into()),
            }
            if path.is_symlink() {
                return Err("Refusing symlinked directories.bin".into());
            }
        }
        let mut result = Map::new();
        if path.is_dir() {
            let walk = walkdir::WalkDir::new(&path)
                .min_depth(1)
                .sort_by(|a, b| b.file_name().cmp(a.file_name()))
                .into_iter()
                .filter_entry(|e| {
                    e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.')
                });
            let mut entries = Vec::new();
            for item in walk {
                let item = item.map_err(|e| e.to_string())?;
                // npm's glob("**") includes nested directories as well as files.
                let name = item.file_name().to_string_lossy();
                if item.file_type().is_symlink() || name == "__proto__" {
                    continue;
                }
                let file = item.path().strip_prefix(&path).map_err(|e| e.to_string())?;
                let target = crate::prepare::relative(&file.to_string_lossy());
                entries.push((item.depth(), name.into_owned(), target));
            }
            // glob emits immediate matches before nested ones. A later
            // basename replaces its target without moving the original key.
            entries.sort_by_key(|entry| entry.0);
            for (_, name, target) in entries {
                result.insert(name, format!("{prefix}/{target}").into());
            }
        }
        data["bin"] = ordered_object(result);
    } else if data.get("bin").is_some() {
        let mut changes = changes;
        validate_bin_array(data, changes.as_deref_mut())?;
        normalize_bin_field(data, changes)?;
    }
    Ok(())
}

// Object.keys enumerates canonical array indices before other keys.
// Use the maximum u32 as the stable group for non-index names.
pub(super) fn object_key_index(key: &str) -> u32 {
    if key.starts_with('+') || (key.len() > 1 && key.starts_with('0')) {
        return u32::MAX;
    }
    key.parse().unwrap_or(u32::MAX)
}

// lib/normalize.js mutates the bin object as it enumerates the original
// keys. A renamed entry may replace a value that has not been visited yet.
fn normalize_bin_field(
    data: &mut Value,
    mut changes: Option<&mut Vec<String>>,
) -> Result<(), String> {
    use crate::prepare::relative;

    // The computed property key is coerced before assigning the new bin
    // object. An invalid conversion leaves the original string untouched.
    let name = if data["bin"].as_str().is_some_and(|s| !s.is_empty()) && present(&data["name"]) {
        Some(field_label(&data["name"])?.into_owned())
    } else {
        None
    };
    let raw = data["bin"].take();
    let mut bins = match (raw, name) {
        (Value::Object(map), _) => map,
        (Value::String(path), Some(name)) => {
            change!(changes, r#""bin" was converted to an object"#);
            let mut map = Map::new();
            map.insert(name, path.into());
            map
        }
        (Value::Array(paths), _) => {
            change!(changes, r#""bin" was converted to an object"#);
            let mut map = Map::with_capacity(paths.len());
            for value in paths {
                let Value::String(path) = value else {
                    continue;
                };
                let sep = |c| c == '/' || (cfg!(windows) && c == '\\');
                // Node's win32 basename skips an initial drive letter
                // during the array reduction, before key sanitization.
                let source = match path.as_bytes() {
                    [d, b':', ..] if cfg!(windows) && d.is_ascii_alphabetic() => &path[2..],
                    _ => path.as_str(),
                };
                let key = source
                    .trim_end_matches(sep)
                    .rsplit(sep)
                    .next()
                    .unwrap_or("");
                map.insert(key.into(), Value::String(path));
            }
            map
        }
        _ => {
            data.as_object_mut().unwrap().shift_remove("bin");
            return Ok(());
        }
    };
    // Already normalized bins need neither a snapshot of every key
    // nor new strings for each script. Numeric names still sort first.
    if !bins.is_empty()
        && bins.iter().all(|(key, value)| {
            !matches!(key.as_str(), "" | "." | ".." | "__proto__")
                && !key.contains(['/', '\\', ':'])
                && value.as_str().is_some_and(|path| {
                    !path.contains(['\\', ':'])
                        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
                })
        })
    {
        data["bin"] = ordered_object(bins);
        return Ok(());
    }
    let mut keys: Vec<_> = bins.keys().cloned().collect();
    keys.sort_by_key(|k| object_key_index(k));
    for key in keys {
        let clean = relative(&key);
        let base = clean.rsplit('/').next().unwrap_or("");
        let raw = bins[key.as_str()].as_str().unwrap_or("");
        let mut target = relative(raw);
        if matches!(base, "" | "__proto__") || target.is_empty() {
            bins.shift_remove(&key);
            change!(changes, r#"removed invalid "bin[{key}]""#);
            continue;
        }
        if raw.ends_with(['/', '\\', ':']) {
            target.push('/');
        }
        let changed = target != raw;
        if base != key {
            bins.shift_remove(&key);
            change!(changes, r#""bin[{key}]" was renamed to "bin[{base}]""#);
        }
        if base != key || changed {
            change!(
                changes,
                r#""bin[{base}]" script name {target} was invalid and removed"#
            );
            bins.insert(base.into(), target.into());
        }
    }
    if bins.is_empty() {
        change!(changes, r#"empty "bin" was removed"#);
        data.as_object_mut().unwrap().shift_remove("bin");
    } else {
        data["bin"] = ordered_object(bins);
    }
    Ok(())
}

// npm/package-json v8.0.0 lib/normalize.js normalizePackageBin uses
// secureAndUnixifyPath, where a colon also separates target components.
#[test]
fn unchanged_bins_keep_numeric_order_and_skip_change_events() {
    let mut data = json!({"bin":{"tool":"bin/main","10":"tools/a","2":"tools/b"}});
    let mut changes = Vec::new();
    normalize_bin_field(&mut data, Some(&mut changes)).unwrap();
    let expected = r#"{"2":"tools/b","10":"tools/a","tool":"bin/main"}"#;
    assert_eq!(data["bin"].to_string(), expected);
    assert!(changes.is_empty());
    data["bin"]["tool"] = "bin:sub:..:main".into();
    normalize_bin_field(&mut data, Some(&mut changes)).unwrap();
    assert_eq!(data["bin"].to_string(), expected);
    assert_eq!(changes.len(), 1);
}

// npm/package-json v8.0.0 lib/normalize.js normalizePackageBin reduces
// duplicate basenames to the last path, retaining the first key's place.
#[test]
fn bin_array_reuses_the_winning_unmodified_target() {
    let mut data = json!({"bin":["old/tool","bin/other","bin/tool"]});
    let storage = data["bin"][2].as_str().unwrap().as_ptr();
    normalize_bin_field(&mut data, None).unwrap();
    assert_eq!(data["bin"]["tool"], "bin/tool");
    assert_eq!(data["bin"]["tool"].as_str().unwrap().as_ptr(), storage);
    let bins = data["bin"].as_object().unwrap();
    let keys: Vec<_> = bins.keys().map(String::as_str).collect();
    assert_eq!(keys, ["tool", "other"]);
}

// npm/package-json v8.0.0 lib/normalize.js normalizePackageBin uses
// path.basename before secureAndUnixifyPath. Only ASCII letters name drives.
#[test]
fn bin_arrays_resolve_windows_drive_aliases_before_sanitizing_keys() {
    let drive = if cfg!(windows) { "dir/bin" } else { "C/bin" };
    for (target, expected) in [("C:bin", drive), ("1:bin", "1/bin")] {
        let mut data = json!({"bin":["bin",target,"dir/bin"]});
        normalize_bin_field(&mut data, None).unwrap();
        assert_eq!(data["bin"], json!({"bin":expected}));
    }
}

fn ordered_object(mut object: Map<String, Value>) -> Value {
    if !object.keys().is_sorted_by_key(|k| object_key_index(k)) {
        let mut entries: Vec<_> = object.into_iter().collect();
        entries.sort_by_key(|(key, _)| object_key_index(key));
        object = entries.into_iter().collect();
    }
    Value::Object(object)
}

fn dependency_keys(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::Object(m) => Some(m.keys().cloned().collect()),
        // Both normalization steps run before fixDependencies converts legacy arrays.
        Value::Array(a) => Some((0..a.len()).map(|i| i.to_string()).collect()),
        _ => None,
    }
}

// Return whether Object.keys(dependencies) is empty after optionalDedupe.
fn dedupe_optional(
    deps: &mut Value,
    mut names: Vec<String>,
    changes: Option<&mut Vec<String>>,
) -> bool {
    if let Some(log) = changes {
        names.sort_by_key(|name| object_key_index(name));
        for name in &names {
            log.push(format!(r#"optionalDependencies."{name}" was removed"#));
        }
    }
    // For many removals, scan the ordered map once instead of shifting
    // its remaining entries on every deletion. Preserve survivor order.
    if names.len() > 8
        && let Value::Object(map) = deps
    {
        let remove: std::collections::HashSet<_> = names.into_iter().collect();
        map.retain(|key, _| !remove.contains(key));
        return map.is_empty();
    }
    let mut deleted = 0;
    for name in names {
        match deps {
            Value::Object(map) => {
                map.shift_remove(&name);
            }
            Value::Array(items) => {
                // JS delete leaves a hole. Count distinct deleted indices,
                // since an original null still counts as an enumerable key.
                if let Some(item) = items.get_mut(object_key_index(&name) as usize) {
                    *item = Value::Null;
                    deleted += 1;
                }
            }
            _ => {}
        }
    }
    match deps {
        Value::Object(map) => map.is_empty(),
        Value::Array(items) => deleted == items.len(),
        // Nonempty strings expose enumerable, non-configurable indices.
        // The delete attempts are logged but cannot empty the string.
        Value::String(text) => text.is_empty(),
        _ => true,
    }
}

fn bundles(
    data: &mut Map<String, Value>,
    delete_false: bool,
    mut changes: Option<&mut Vec<String>>,
) {
    let Some(bundle) = data.get_mut("bundleDependencies") else {
        return;
    };
    let mut deps: Vec<String> = match bundle {
        Value::Bool(false) if !delete_false => {
            change!(
                changes,
                r#""bundleDependencies" was changed from "false" to "[]""#
            );
            vec![]
        }
        Value::Bool(true) => {
            change!(
                changes,
                r#""bundleDependencies" was auto-populated from "dependencies""#
            );
            // Object.keys also enumerates the UTF-16 indices of a legacy string.
            match data.get("dependencies") {
                Some(Value::String(raw)) => raw
                    .encode_utf16()
                    .enumerate()
                    .map(|(index, _)| index.to_string())
                    .collect(),
                Some(other) => dependency_keys(other).unwrap_or_default(),
                None => vec![],
            }
        }
        Value::Object(map) => {
            change!(
                changes,
                r#""bundleDependencies" was changed from an object to an array"#
            );
            std::mem::take(map)
                .into_iter()
                .map(|(key, _)| key)
                .collect()
        }
        Value::Array(_) => return,
        _ => {
            change!(changes, r#""bundleDependencies" was removed"#);
            data.shift_remove("bundleDependencies");
            return;
        }
    };
    if !deps.iter().is_sorted_by_key(|name| object_key_index(name)) {
        deps.sort_by_key(|name| object_key_index(name));
    }
    let values = deps.into_iter().map(Value::String).collect();
    data.insert("bundleDependencies".into(), Value::Array(values));
}

fn clean_string_fields(
    map: &mut Map<String, Value>,
    report: bool,
    mut clean: impl FnMut(&str, &mut Value) -> bool,
) {
    if report && map.keys().any(|key| object_key_index(key) != u32::MAX) {
        // Enumerate in JS order for diagnostics without reordering the manifest.
        let mut entries = map.iter_mut().collect::<Vec<_>>();
        entries.sort_by_key(|(key, _)| object_key_index(key));
        for (key, value) in entries {
            clean(key, value);
        }
        map.retain(|_, value| value.is_string());
    } else {
        map.retain(|key, value| clean(key, value));
    }
}

fn scripts(data: &mut Map<String, Value>, fix: bool, mut changes: Option<&mut Vec<String>>) {
    let report = changes.is_some();
    let mut clean = |key: &str, v: &mut Value| {
        let Some(s) = v.as_str() else {
            change!(changes, r#"Invalid scripts."{key}" was removed"#);
            return false;
        };
        if fix {
            let path = s
                .strip_prefix("./")
                .or_else(|| s.strip_prefix(".\\"))
                .unwrap_or(s);
            if let Some(rest) = path
                .strip_prefix("node_modules")
                .and_then(|s| s.strip_prefix(['/', '\\']))
                // normalize.js uses an unescaped dot here. Keep the
                // directory literal so e.g. xbin/tool is never changed
                // into a different command resolved through PATH.
                .and_then(|s| s.strip_prefix(".bin"))
                .and_then(|s| s.strip_prefix(['/', '\\']))
            {
                change!(
                    changes,
                    r#"scripts entry "{key}" was fixed to remove node_modules/.bin reference"#
                );
                *v = rest.into()
            }
        }
        true
    };
    match data.get_mut("scripts") {
        None | Some(Value::Null) => {}
        Some(Value::Object(map)) => clean_string_fields(map, report, clean),
        Some(Value::Array(items)) => {
            // normalize.js deletes invalid array properties. JSON.stringify
            // represents the resulting holes as null without shifting indices.
            for (index, value) in items.iter_mut().enumerate() {
                if !clean(&index.to_string(), value) {
                    *value = Value::Null;
                }
            }
        }
        Some(_) => {
            data.shift_remove("scripts");
            change!(changes, r#"Removed invalid "scripts""#);
        }
    }
}

fn valid_name(name: &str) -> bool {
    let encoded = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b))
    };
    if let Some((scope, pkg)) = name.strip_prefix('@').and_then(|s| s.split_once('/')) {
        return !scope.is_empty() && !pkg.is_empty() && encoded(scope) && encoded(pkg);
    }
    !name.starts_with('.')
        && encoded(name)
        && !name.eq_ignore_ascii_case("node_modules")
        && !name.eq_ignore_ascii_case("favicon.ico")
}

fn repository(data: &mut Value, mut changes: Option<&mut Vec<String>>) -> Result<(), String> {
    if present(&data["repositories"]) {
        // normalize.js reads repositories[0] even when the collection
        // is empty. Undefined is omitted when the manifest is serialized.
        let first = match &data["repositories"] {
            Value::Array(list) => list.first().cloned(),
            Value::Object(map) => map.get("0").cloned(),
            Value::String(s) => s.chars().next().map(|c| Value::String(c.to_string())),
            _ => None,
        };
        if let Some(log) = changes.as_deref_mut() {
            let previous = match data.get("repository") {
                None => "undefined".into(),
                Some(Value::Null) => "null".into(),
                Some(value) => field_label(value)?,
            };
            log.push(format!(
                r#""repository" was set to the first entry in "repositories" ({previous})"#
            ));
        }
        if let Some(value) = first {
            data["repository"] = value;
        } else {
            data.as_object_mut().unwrap().shift_remove("repository");
        }
    }
    if data["repository"].as_str().is_some_and(|s| !s.is_empty()) {
        change!(
            changes,
            r#""repository" was changed from a string to an object"#
        );
        let mut repo = Map::with_capacity(2);
        repo.insert("type".into(), "git".into());
        repo.insert("url".into(), data["repository"].take());
        data["repository"] = repo.into();
    }
    if let Some(host) = data["repository"]["url"].as_str().and_then(from_url) {
        let rendered = if host.representation == "shortcut" {
            host.render("https", false, false)
        } else {
            host.to_string()
        };
        if data["repository"]["url"] != rendered {
            change!(
                changes,
                r#""repository.url" was normalized to "{rendered}""#
            );
            data["repository"]["url"] = rendered.into();
        }
    }
    Ok(())
}

// ECMAScript String.trim and regexp \s include BOM but exclude NEXT LINE.
pub(super) fn js_space(c: char) -> bool {
    match c {
        '\u{feff}' => true,
        '\u{85}' => false,
        _ => c.is_whitespace(),
    }
}

fn legacy_dependency(out: &mut Map<String, Value>, raw: &str) {
    let s = raw.trim_matches(js_space);
    let split = s
        .char_indices()
        .find(|&(i, c)| js_space(c) || matches!(c, '<' | '>' | '=') || (i > 0 && c == '@'))
        // normalize.js captures an optional colon with the
        // separator, so it belongs to the version text.
        .map_or(s.len(), |(i, _)| i - usize::from(s[..i].ends_with(':')));
    let (name, spec) = s.split_at(split);
    // Assignment of a string to {}.__proto__ adds no own key.
    if name == "__proto__" {
        return;
    }
    let spec = spec.strip_prefix('@').unwrap_or(spec);
    out.insert(name.into(), spec.trim_matches(js_space).into());
}

fn dependencies(data: &mut Map<String, Value>, mut changes: Option<&mut Vec<String>>) {
    for kind in ["dependencies", "devDependencies", "optionalDependencies"] {
        let Some(deps) = data.get_mut(kind) else {
            continue;
        };
        let mut out = Map::new();
        if let Some(a) = deps.as_array() {
            change!(
                changes,
                r#""{kind}" was converted from an array into an object"#
            );
            for raw in a.iter().filter_map(Value::as_str) {
                legacy_dependency(&mut out, raw);
            }
        } else if let Some(s) = deps.as_str().filter(|s| !s.is_empty()) {
            change!(
                changes,
                r#""{kind}" was converted from a string into an object"#
            );
            // trim().split(/[\s,]+/) retains empty boundary fields.
            // A run between two names counts as only one separator.
            let separator = |c| c == ',' || js_space(c);
            let mut rest = s.trim_matches(js_space);
            while let Some((name, tail)) = rest.split_once(separator) {
                legacy_dependency(&mut out, name);
                rest = tail.trim_start_matches(separator);
            }
            legacy_dependency(&mut out, rest);
        } else {
            continue;
        }
        *deps = ordered_object(out);
    }
    for kind in ["dependencies", "devDependencies"] {
        let Some(deps) = data.get_mut(kind) else {
            continue;
        };
        let Some(map) = deps.as_object_mut() else {
            change!(changes, r#"Removed invalid "{kind}""#);
            data.shift_remove(kind);
            continue;
        };
        clean_string_fields(map, changes.is_some(), |key, v| {
            let Some(raw) = v.as_str() else {
                change!(changes, r#"Removed invalid "{kind}.{key}""#);
                return false;
            };
            let Some(host) = from_url(raw) else {
                return true;
            };
            let rendered = host.to_string();
            if !rendered.is_empty() && rendered != raw {
                change!(changes, r#"Normalized git reference to "{kind}.{key}""#);
                *v = rendered.into();
            }
            true
        });
        if map.is_empty() {
            data.shift_remove(kind);
        }
    }
}

fn warn_builtin(data: &Value, id: &str, mut warn: impl FnMut(&str, String)) {
    if let Some(name) = data["name"].as_str()
        && modpkg_validate_npm_package_name::is_builtin_module(name)
    {
        let message =
            format!(r#"Package name "{name}" conflicts with a Node.js built-in module name"#);
        warn(id, message);
    }
}

fn fix_name(
    next: &mut Value,
    strict: bool,
    allow_legacy_case: bool,
    mut changes: Option<&mut Vec<String>>,
) -> Result<(), String> {
    let name = match &next["name"] {
        Value::String(s) if strict => s,
        Value::String(s) => s.trim_matches(js_space),
        Value::Null | Value::Bool(false) if !strict => "",
        Value::Number(n) if !strict && n.as_f64() == Some(0.0) => "",
        _ => return Err("name field must be a string.".into()),
    };
    // valid_name already rejects every non-ASCII character.
    let bad_case = strict && !allow_legacy_case && name.bytes().any(|c| c.is_ascii_uppercase());
    let invalid = !valid_name(name) || bad_case;
    let changed = next["name"] != name;
    if !strict && next["name"].as_str().is_none_or(str::is_empty) {
        change!(
            changes,
            r#"Missing "name" field was set to an empty string"#
        );
    } else if changed {
        change!(changes, r#"Whitespace was trimmed from "name""#);
    }
    // syncSteps records and applies whitespace trimming before reporting
    // a validation error, quoting the resulting name with JSON.stringify.
    if changed {
        next["name"] = name.into();
    }
    if invalid {
        return Err(format!("Invalid name: {}", next["name"]));
    }
    Ok(())
}

// npm/package-json v8.0.0 lib/normalize.js fixNameField, strict
// allowLegacyCase never bypasses the reserved-name or encoding checks.
#[test]
fn unchanged_package_names_retain_their_buffer_in_both_modes() {
    for (name, strict, legacy) in [
        ("@org/tool", true, false),
        ("@org/Tool", true, true),
        ("Tool", false, false),
    ] {
        let mut data = json!({"name":name});
        let original = data["name"].as_str().unwrap().as_ptr();
        fix_name(&mut data, strict, legacy, None).unwrap();
        assert_eq!(data["name"].as_str().unwrap().as_ptr(), original);
    }
    for name in ["NODE_MODULES", "Favicon.ICO", "Kit", "@org/É"] {
        let mut data = json!({"name":name});
        assert!(fix_name(&mut data, true, true, None).is_err());
    }
}

// Both normalization passes interpolate pkgId even when _id is not
// requested. Only structured JSON values can fail that conversion.
fn check_id_fields(data: &Value) -> Result<(), String> {
    for field in ["name", "version"] {
        let value = &data[field];
        if value.is_object() || value.is_array() {
            let _ = field_label(value)?;
        }
    }
    Ok(())
}

pub(super) fn package_id(data: &Value) -> Result<String, String> {
    let name = field_label(&data["name"])?;
    let version = field_label(&data["version"])?;
    Ok(format!("{name}@{version}"))
}

// Array.prototype.join emits separators even for null and empty arrays.
fn append_array_label(items: &[Value], out: &mut String) -> Result<(), String> {
    for (index, item) in items.iter().enumerate() {
        if index != 0 {
            out.push(',');
        }
        match item {
            Value::Array(nested) => append_array_label(nested, out)?,
            Value::Number(n) => {
                out.push_str(ryu_js::Buffer::new().format_finite(n.as_f64().unwrap()));
            }
            _ => out.push_str(&field_label(item)?),
        }
    }
    Ok(())
}

/// JavaScript template interpolation for manifest fields such as pkgId.
/// Null fields and null elements of arrays contribute empty strings.
pub fn field_label(value: &Value) -> Result<std::borrow::Cow<'_, str>, String> {
    Ok(match value {
        Value::Object(obj) if obj.contains_key("toString") => {
            return Err("Cannot convert object to primitive value".into());
        }
        Value::Object(_) => "[object Object]".into(),
        Value::Array(items) => {
            let mut text = String::new();
            append_array_label(items, &mut text)?;
            text.into()
        }
        Value::Null => "".into(),
        Value::String(text) => text.as_str().into(),
        Value::Number(n) => {
            let v = n.as_f64().unwrap();
            ryu_js::Buffer::new().format_finite(v).to_owned().into()
        }
        Value::Bool(true) => "true".into(),
        Value::Bool(false) => "false".into(),
    })
}

fn fix_version(
    next: &mut Value,
    strict: bool,
    mut changes: Option<&mut Vec<String>>,
) -> Result<(), String> {
    let version = match &next["version"] {
        Value::Null | Value::Bool(false) => String::new(),
        Value::Number(n) if n.as_f64() == Some(0.0) => String::new(),
        Value::String(s) if s.is_empty() => String::new(),
        Value::String(s) => SemVer::parse_with(
            s,
            Options {
                loose: !strict,
                ..Default::default()
            },
        )
        .map_err(|_| format!(r#"Invalid version: "{s}""#))?
        .to_string(),
        v => return Err(format!("Invalid version: \"{}\"", field_label(v)?)),
    };
    if next["version"] == version {
        return Ok(());
    }
    if !version.is_empty() {
        change!(changes, r#""version" was cleaned and set to "{version}""#);
    }
    next["version"] = version.into();
    Ok(())
}

// npm/package-json v8.0.0 lib/normalize.js syncSteps wraps string URLs
// once and logs only versions whose cleaned value differs.
#[test]
fn repeated_steps_reuse_urls_and_an_already_clean_version() {
    let source = json!({
        "funding":"https://example.org/fund",
        "repository":"https://example.org/repo",
        "version":"1.2.3-beta.1"
    });
    let mut pkg = PackageJson::from_content(source).unwrap();
    let ptr = |v: &Value| v.as_str().unwrap().as_ptr();
    let funding = ptr(&pkg.content["funding"]);
    let repo = ptr(&pkg.content["repository"]);
    let version = ptr(&pkg.content["version"]);
    let steps = ["funding", "fixRepositoryField", "fixVersionField"];
    let mut changes = Vec::new();
    pkg.normalize_steps(&steps, Some(&mut changes)).unwrap();
    assert_eq!(changes.len(), 2);
    changes.clear();
    pkg.normalize_steps(&steps, Some(&mut changes)).unwrap();
    assert!(changes.is_empty());
    assert_eq!(ptr(&pkg.content["funding"]["url"]), funding);
    assert_eq!(ptr(&pkg.content["repository"]["url"]), repo);
    assert_eq!(ptr(&pkg.content["version"]), version);
    assert_eq!(pkg.content["repository"]["type"], "git");
}

// npm/package-json v8.0.0 test/fix.js fixVersionField "strict" and
// lib/normalize.js interpolate invalid versions directly into the message.
#[test]
fn invalid_version_text_keeps_quotes_and_backslashes() {
    for version in [r#"1.0.0 "preview""#, r"bad\spec", "bad\u{a0}spec"] {
        let mut pkg = PackageJson::from_content(json!({"name":"demo","version":version})).unwrap();
        let expected = format!(r#"Invalid version: "{version}""#);
        let error = pkg.normalize_steps(&["fixVersionField"], None).unwrap_err();
        assert_eq!(error, expected);
        assert_eq!(pkg.fix_with(true, false).unwrap_err(), expected);
    }
}

impl PackageJson {
    /// Validate path arguments before committing a batch. Preserve raw fields
    /// and leave directory traversal to the requested normalization step.
    pub fn validate_bin_declarations(data: &Value) -> Result<(), String> {
        if bin_directory(data)?.is_some() {
            return Ok(());
        }
        validate_bin_array(data, None)
    }

    /// Property key used by pacote when synthesizing a local packument.
    /// This is JavaScript string coercion, independent of semver validation.
    pub fn version_key(content: &Value) -> Result<std::borrow::Cow<'_, str>, String> {
        match content.get("version") {
            None => Ok("undefined".into()),
            Some(Value::Null) => Ok("null".into()),
            Some(value) => field_label(value),
        }
    }

    /// The synchronous normalization path preserves upstream metadata.
    pub fn sync_normalize(&mut self) -> Result<(), String> {
        self.normalize_steps(SYNC_STEPS, None)
    }
    pub fn sync_normalize_with_changes(&mut self, changes: &mut Vec<String>) -> Result<(), String> {
        self.normalize_steps(SYNC_STEPS, Some(changes))
    }
    pub fn normalize(&mut self) -> Result<(), String> {
        self.normalize_steps(NORMALIZE_STEPS, None)
    }
    pub fn normalize_with_changes(&mut self, changes: &mut Vec<String>) -> Result<(), String> {
        self.normalize_steps(NORMALIZE_STEPS, Some(changes))
    }
    pub fn normalize_steps(
        &mut self,
        steps: &[&str],
        changes: Option<&mut Vec<String>>,
    ) -> Result<(), String> {
        self.normalize_steps_with_warnings(steps, changes, |_, _| {})
    }
    pub fn normalize_steps_with_warnings(
        &mut self,
        steps: &[&str],
        mut changes: Option<&mut Vec<String>>,
        mut warn: impl FnMut(&str, String),
    ) -> Result<(), String> {
        let has = |name: &str| steps.contains(&name);
        if !self.content.is_object() {
            return Err("Can not normalize without content".into());
        }
        // syncSteps captures pkgId before fixing the fields, then checks
        // whether the resulting name and version are still present.
        let id = if has("_id") || has("fixName") || has("binRefs") {
            Some(package_id(&self.content)?)
        } else {
            check_id_fields(&self.content)?;
            None
        };
        // asyncSteps normalizes bins before any synchronous field fixes.
        // A string bin uses the original name, even when fixName trims it.
        if has("bin") || has("binDir") || has("binRefs") {
            let root = self.filename.parent().filter(|_| has("binDir"));
            // Rebuild must reject a directory outside the package before
            // normalize.js can rebase it onto an unrelated local directory.
            if root.is_some()
                && !present(&self.content["bin"])
                && let Some(dir) = self.content["directories"]["bin"].as_str()
            {
                let mut depth = 0;
                for part in dir.split(['/', '\\', ':']) {
                    match part {
                        "" | "." => {}
                        ".." if depth == 0 => return Err("Invalid directories.bin".into()),
                        ".." => depth -= 1,
                        _ => depth += 1,
                    }
                }
                if Path::new(dir).has_root() {
                    return Err("Invalid directories.bin".into());
                }
            }
            normalize_bin(&mut self.content, root, changes.as_deref_mut())?;
            if has("binRefs")
                && let Some(root) = self.filename.parent()
                && let Some(id) = id.as_deref()
            {
                super::prepare::warn_bin_refs(root, &self.content, id, &mut warn);
            }
        }
        let full = has("normalizeData");
        if full || has("fixName") || has("fixNameField") {
            fix_name(&mut self.content, false, false, changes.as_deref_mut())?;
        }
        if has("fixName")
            && let Some(id) = id.as_deref()
        {
            warn_builtin(&self.content, id, warn);
        }
        if full || has("fixVersionField") {
            fix_version(&mut self.content, false, changes.as_deref_mut())?;
        }
        let data = self
            .content
            .as_object_mut()
            .ok_or("Can not normalize without content")?;
        if has("_attributes") {
            data.retain(|key, _| {
                if key.starts_with('_') {
                    change!(changes, r#""{key}" was removed"#);
                    false
                } else {
                    true
                }
            });
        }
        if has("_id")
            && let Some(id) = id
            && data.get("name").is_some_and(present)
            && data.get("version").is_some_and(present)
        {
            change!(changes, r#""_id" was set to {id}"#);
            data.insert("_id".into(), id.into());
        }
        if has("bundledDependencies")
            && let Some(value) = data.shift_remove("bundledDependencies")
            && !data.contains_key("bundleDependencies")
        {
            change!(changes, r#"Deleted incorrect "bundledDependencies""#);
            data.insert("bundleDependencies".into(), value);
        }
        if has("bundleDependencies") {
            // prepare applies this modifier after resolving the legacy
            // spelling, and only when the bundle step itself is selected.
            bundles(
                data,
                has("bundleDependenciesDeleteFalse"),
                changes.as_deref_mut(),
            );
        }
        if has("overrides")
            && let Some(value) = data.get("overrides")
            && !value.as_object().is_some_and(|v| !v.is_empty())
        {
            if value.is_object() {
                change!(changes, r#"Empty "overrides" was removed"#);
            } else {
                change!(changes, r#""overrides" was removed (must be an object)"#);
            }
            data.shift_remove("overrides");
        }
        if has("optionalDedupe")
            && let Some(names) = data.get("optionalDependencies").and_then(dependency_keys)
            && let Some(deps) = data.get_mut("dependencies")
            && present(deps)
            && dedupe_optional(deps, names, changes.as_deref_mut())
        {
            change!(changes, r#"Empty "optionalDependencies" was removed"#);
            data.shift_remove("dependencies");
        }
        if has("scripts") || has("scriptpath") {
            scripts(data, has("scriptpath"), changes.as_deref_mut());
        }
        if has("funding")
            && let Some(value) = data.get_mut("funding")
            && value.as_str().is_some_and(|s| !s.is_empty())
        {
            change!(
                changes,
                r#""funding" was changed to an object with a url attribute"#
            );
            let mut field = Map::with_capacity(1);
            field.insert("url".into(), value.take());
            *value = field.into();
        }
        if full || has("fixRepositoryField") {
            repository(&mut self.content, changes.as_deref_mut())?;
        }
        if full || has("fixDependencies") {
            let fields = self.content.as_object_mut().unwrap();
            dependencies(fields, changes.as_deref_mut());
            if full {
                normalize_data::normalize_data(fields, changes)?;
            }
        }
        Ok(())
    }

    pub fn fix(&mut self) -> Result<(), String> {
        self.fix_with(false, false)
    }
    pub fn fix_with(&mut self, strict: bool, allow_legacy_case: bool) -> Result<(), String> {
        self.fix_with_changes(strict, allow_legacy_case, None)
    }

    pub fn fix_with_changes(
        &mut self,
        strict: bool,
        allow_legacy_case: bool,
        changes: Option<&mut Vec<String>>,
    ) -> Result<(), String> {
        self.fix_with_warnings(strict, allow_legacy_case, changes, |_, _| {})
    }
    pub fn fix_with_warnings(
        &mut self,
        strict: bool,
        allow_legacy_case: bool,
        mut changes: Option<&mut Vec<String>>,
        mut warn: impl FnMut(&str, String),
    ) -> Result<(), String> {
        let mut next = self.content.clone();
        if !next.is_object() {
            return Err("Can not normalize without content".into());
        }
        let id = package_id(&next)?;
        normalize_bin(&mut next, None, changes.as_deref_mut())?;
        if let Some(root) = self.filename.parent() {
            super::prepare::warn_bin_refs(root, &next, &id, &mut warn);
        }
        fix_name(&mut next, strict, allow_legacy_case, changes.as_deref_mut())?;
        warn_builtin(&next, &id, warn);
        fix_version(&mut next, strict, changes.as_deref_mut())?;
        let data = next.as_object_mut().unwrap();
        bundles(data, false, changes.as_deref_mut());
        scripts(data, true, changes.as_deref_mut());
        repository(&mut next, changes.as_deref_mut())?;
        dependencies(next.as_object_mut().unwrap(), changes);
        self.content = next;
        Ok(())
    }
}

// npm/package-json v8.0.0 test/fix.js "repositories array" and
// lib/normalize.js fixRepositoryField. Null and absent first entries differ.
#[test]
fn repositories_replace_the_previous_field_even_when_empty() {
    for repositories in [json!([]), json!({}), json!({"1":"other"})] {
        let mut pkg = PackageJson::from_content(json!({
            "repository":{"type":"git","url":"old"},
            "repositories":repositories
        }))
        .unwrap();
        pkg.normalize_steps(&["fixRepositoryField"], None).unwrap();
        assert!(pkg.content.get("repository").is_none());
    }
    for (repositories, expected) in [
        (json!([null]), Value::Null),
        (json!({"0":"next"}), json!({"type":"git","url":"next"})),
        (json!("first"), json!({"type":"git","url":"f"})),
        (json!(false), json!({"type":"git","url":"old"})),
    ] {
        let mut pkg = PackageJson::from_content(json!({
            "repository":"old", "repositories":repositories
        }))
        .unwrap();
        pkg.normalize_steps(&["fixRepositoryField"], None).unwrap();
        assert_eq!(pkg.content.get("repository"), Some(&expected));
    }
}

// npm/package-json v8.0.0 test/fix.js "repositories array", extended to
// the change log emitted by lib/normalize.js fixRepositoryField.
#[test]
fn repository_changes_use_the_previous_property_value() {
    let label = r#""repository" was set to the first entry in "repositories""#;
    for (old, expected) in [
        (json!("old"), "old"),
        (Value::Null, "null"),
        (json!(false), "false"),
        (json!(1.2), "1.2"),
        (json!(["a", null, "c"]), "a,,c"),
        (json!({}), "[object Object]"),
    ] {
        let mut data = json!({"repository":old,"repositories":["next"]});
        let mut changes = Vec::new();
        repository(&mut data, Some(&mut changes)).unwrap();
        assert_eq!(changes[0], format!("{label} ({expected})"));
        assert_eq!(data["repository"]["url"], "next");
    }
    let mut data = json!({"repository":{"toString":1},"repositories":["next"]});
    let mut changes = Vec::new();
    let error = repository(&mut data, Some(&mut changes)).unwrap_err();
    assert_eq!(error, "Cannot convert object to primitive value");
    assert!(changes.is_empty());
    repository(&mut data, None).unwrap();
    assert_eq!(data["repository"]["url"], "next");
}

// npm/package-json v8.0.0 test/fix.js "should reject invalid package name"
// with characters whose JSON escapes differ from Rust Debug output.
#[test]
fn invalid_package_names_are_quoted_as_json() {
    for (name, quoted) in [
        ("a\0b", r#""a\u0000b""#),
        ("a\u{1f}b", r#""a\u001fb""#),
        ("a\u{08}b", r#""a\bb""#),
        ("a\u{0c}b", r#""a\fb""#),
    ] {
        for step in ["fixName", "fixNameField", "normalizeData"] {
            let mut pkg = PackageJson::from_content(json!({"name":name})).unwrap();
            let err = pkg.normalize_steps(&[step], None).unwrap_err();
            assert_eq!(err, format!("Invalid name: {quoted}"));
        }
    }
}

// npm/package-json v8.0.0 test/normalize.js "fixNameField unscoped
// package name with whitespace", extended to invalid trimmed names.
#[test]
fn name_trimming_precedes_validation_errors() {
    for step in ["fixName", "fixNameField", "normalizeData"] {
        for name in ["a b", ".demo", "NODE_MODULES"] {
            let data = json!({"name":format!(" {name} ")});
            let mut pkg = PackageJson::from_content(data).unwrap();
            let mut changes = Vec::new();
            let error = pkg
                .normalize_steps(&[step], Some(&mut changes))
                .unwrap_err();
            assert_eq!(error, format!(r#"Invalid name: "{name}""#));
            assert_eq!(pkg.content["name"], name);
            assert_eq!(changes, [r#"Whitespace was trimmed from "name""#]);
        }
    }
}

// Extend npm/package-json v8.0.0 test/normalize.js:254-284.
#[test]
fn optional_dedupe_reports_integer_keys_in_javascript_order() {
    let optional = json!({
        "z": "2", "10": "2", "01": "2", "2": "2",
        "4294967295": "2", "4294967294": "2"
    });
    let mut pkg = PackageJson::from_content(json!({
        "dependencies": {"keep":"1","10":"1","2":"1","01":"1","z":"1"},
        "optionalDependencies": optional
    }))
    .unwrap();
    let mut changes = Vec::new();
    pkg.normalize_steps(&["optionalDedupe"], Some(&mut changes))
        .unwrap();
    assert_eq!(pkg.content["dependencies"], json!({"keep":"1"}));
    assert_eq!(pkg.content["optionalDependencies"], optional);
    let expected = ["2", "10", "4294967294", "z", "01", "4294967295"]
        .map(|name| format!(r#"optionalDependencies."{name}" was removed"#));
    assert_eq!(changes, expected);
}

// npm/package-json v8.0.0 test/normalize.js, "set _id if name and version set".
// pkgId and pacote's version map both stringify the parsed JS number.
#[test]
fn numeric_version_labels_use_javascript_rounding() {
    for (raw, expected) in [
        ("-91179136796924.62", "-91179136796924.62"),
        ("1353719557120253.2", "1353719557120253.2"),
        ("2.6453208367454332e-90", "2.6453208367454332e-90"),
        ("5e-324", "5e-324"),
        ("18446744073709551615", "18446744073709552000"),
        ("1e21", "1e+21"),
    ] {
        let version: Value = serde_json::from_str(raw).unwrap();
        let data = json!({"name":"a","version":version});
        assert_eq!(PackageJson::version_key(&data).unwrap(), expected);
        let mut pkg = PackageJson::from_content(data).unwrap();
        pkg.normalize_steps(&["_id"], None).unwrap();
        assert_eq!(pkg.content["_id"], format!("a@{expected}"));
    }
}

// Extend npm/package-json v8.0.0 test/normalize.js: set _id if name and version set.
#[test]
fn id_step_stringifies_truthy_fields_without_fixing_versions() {
    for (version, expected) in [
        (json!("1.2.3"), "a@1.2.3"),
        (json!(2), "a@2"),
        (json!(true), "a@true"),
        (json!(["1", null, "2"]), "a@1,,2"),
        (json!([[true, null], [], [false, 2]]), "a@true,,,false,2"),
        (json!({}), "a@[object Object]"),
        (json!([1e21, 1e-7, -0.0]), "a@1e+21,1e-7,0"),
    ] {
        let mut pkg = PackageJson::from_content(json!({"name":"a","version":version})).unwrap();
        let mut changes = Vec::new();
        pkg.normalize_steps(&["_id"], Some(&mut changes)).unwrap();
        assert_eq!(pkg.content["_id"], expected);
        assert_eq!(pkg.content["version"], version);
        assert_eq!(changes, [format!(r#""_id" was set to {expected}"#)]);
    }
    for version in [json!(0), json!(false), json!(""), Value::Null] {
        let mut pkg = PackageJson::from_content(json!({"name":"a","version":version})).unwrap();
        let mut changes = Vec::new();
        pkg.normalize_steps(&["_id"], Some(&mut changes)).unwrap();
        assert!(pkg.content.get("_id").is_none());
        assert!(changes.is_empty());
    }
    let data = json!({"name":"a","version":{"toString":"x"}});
    let mut pkg = PackageJson::from_content(data).unwrap();
    assert_eq!(
        pkg.normalize_steps(&["_id"], None).unwrap_err(),
        "Cannot convert object to primitive value"
    );
}

// npm/package-json v8.0.0 lib/normalize.js syncSteps and asyncSteps
// capture pkgId before applying the steps from test/normalize.js.
#[test]
fn id_conversion_errors_precede_selected_steps_and_bin_changes() {
    for key in ["name", "version"] {
        for field in [json!({"toString":1}), json!([{"toString":true}])] {
            let data = json!({(key):field,"bin":["./tool"],"_keep":true});
            for step in ["fixName", "fixVersionField", "bin", "_attributes"] {
                let mut pkg = PackageJson::from_content(data.clone()).unwrap();
                let mut changes = Vec::new();
                let error = pkg
                    .normalize_steps(&[step], Some(&mut changes))
                    .unwrap_err();
                assert_eq!(error, "Cannot convert object to primitive value");
                assert_eq!(pkg.content, data);
                assert!(changes.is_empty());
            }
            let mut pkg = PackageJson::from_content(data.clone()).unwrap();
            let mut changes = Vec::new();
            let result = pkg.fix_with_changes(false, false, Some(&mut changes));
            let error = result.unwrap_err();
            assert_eq!(error, "Cannot convert object to primitive value");
            assert_eq!(pkg.content, data);
            assert!(changes.is_empty());
        }
    }
}

// npm/package-json v8.0.0 lib/normalize.js, Object.keys(bd).
#[test]
fn object_bundle_dependencies_reuse_keys_in_javascript_order() {
    let mut data = json!({"bundleDependencies": {"z": 0, "10": false, "2": null, "a": 1}});
    let fields = data.as_object_mut().unwrap();
    let map = fields["bundleDependencies"].as_object().unwrap();
    let first = map.keys().next().unwrap().as_ptr();
    bundles(fields, false, None);
    let names = &fields["bundleDependencies"];
    assert_eq!(names, &json!(["2", "10", "z", "a"]));
    assert_eq!(names[2].as_str().unwrap().as_ptr(), first);
}

// Extend npm/package-json v8.0.0 test/normalize.js, "handle bundleDependencies: true".
#[test]
fn bundle_dependencies_uses_legacy_array_indices_before_fixing_dependencies() {
    let mut pkg = PackageJson::from_content(json!({
        "bundleDependencies": true,
        "dependencies": ["alpha@1", "beta@2"]
    }))
    .unwrap();
    let mut changes = Vec::new();
    pkg.normalize_steps(&["bundleDependencies"], Some(&mut changes))
        .unwrap();
    assert_eq!(pkg.content["bundleDependencies"], json!(["0", "1"]));
    assert_eq!(pkg.content["dependencies"], json!(["alpha@1", "beta@2"]));
    assert_eq!(
        changes,
        [r#""bundleDependencies" was auto-populated from "dependencies""#]
    );
}

// npm/package-json v8.0.0 "handle bundleDependencies: true" and
// test/fix.js "string dependencies", before legacy dependency conversion.
#[test]
fn bundle_dependencies_enumerates_javascript_string_indices() {
    for (raw, expected) in [
        ("x@1", json!(["0", "1", "2"])),
        ("a😀", json!(["0", "1", "2"])),
        ("", json!([])),
    ] {
        let mut pkg = PackageJson::from_content(json!({
            "bundleDependencies":true,
            "dependencies":raw,
            "optionalDependencies":"x"
        }))
        .unwrap();
        let steps = ["bundleDependencies", "optionalDedupe"];
        let mut changes = Vec::new();
        pkg.normalize_steps(&steps, Some(&mut changes)).unwrap();
        assert_eq!(pkg.content["bundleDependencies"], expected);
        assert_eq!(pkg.content["dependencies"], raw);
        assert_eq!(changes.len(), 1);
    }
}

// npm/package-json v8.0.0 test/fix.js "array dependencies" and
// "string dependencies". Object assignment sorts integer keys first.
#[test]
fn converted_dependencies_keep_js_key_order_and_the_last_version() {
    let raw = "foo@1,42@2,2@3,bar@4,042@5,42@6,4294967295@7,4294967294@8";
    let items = raw.split(',').collect::<Vec<_>>();
    let mut pkg = PackageJson::from_content(json!({
        "dependencies":items,
        "devDependencies":raw,
        "optionalDependencies":items
    }))
    .unwrap();
    pkg.normalize_steps(&["fixDependencies"], None).unwrap();
    for key in ["dependencies", "devDependencies", "optionalDependencies"] {
        let deps = pkg.content[key].as_object().unwrap();
        let keys = deps.keys().map(String::as_str).collect::<Vec<_>>();
        let expected = ["2", "42", "4294967294", "foo", "bar", "042", "4294967295"];
        assert_eq!(keys, expected);
        assert_eq!(deps["42"], "6");
    }
}

// npm/package-json v8.0.0 test/fix.js "array dependencies", extended
// to include a leading comparator before any package name.
#[test]
fn legacy_dependency_comparators_can_start_at_offset_zero() {
    let mut pkg = PackageJson::from_content(json!({
        "dependencies": [">1.0.0"],
        "devDependencies": ["=2.0.0"],
        "optionalDependencies": ["<=3.0.0"]
    }))
    .unwrap();
    pkg.normalize_steps(&["fixDependencies"], None).unwrap();
    assert_eq!(pkg.content["dependencies"], json!({"":">1.0.0"}));
    assert_eq!(pkg.content["devDependencies"], json!({"":"=2.0.0"}));
    assert_eq!(pkg.content["optionalDependencies"], json!({"":"<=3.0.0"}));
}

// npm/package-json v8.0.0 lib/normalize.js optionalDedupe, extended
// from test/fix.js "string dependencies" before legacy conversion.
#[test]
fn optional_dedupe_logs_attempts_on_legacy_dependency_strings() {
    let mut pkg = PackageJson::from_content(json!({
        "dependencies": "x@1",
        "optionalDependencies": {"foo":"*", "0":"1"}
    }))
    .unwrap();
    let mut changes = Vec::new();
    pkg.normalize_steps(&["optionalDedupe"], Some(&mut changes))
        .unwrap();
    assert_eq!(pkg.content["dependencies"], "x@1");
    assert_eq!(
        changes,
        [
            r#"optionalDependencies."0" was removed"#,
            r#"optionalDependencies."foo" was removed"#,
        ]
    );
}

// npm/package-json v8.0.0 test/fix.js, "string dependencies" and
// "false dependencies": an empty string skips the legacy string conversion.
#[test]
fn empty_dependency_strings_follow_the_falsy_field_rules() {
    let mut pkg = PackageJson::from_content(json!({
        "dependencies": "",
        "devDependencies": "",
        "optionalDependencies": ""
    }))
    .unwrap();
    let mut changes = Vec::new();
    pkg.normalize_steps(&["fixDependencies"], Some(&mut changes))
        .unwrap();
    assert!(pkg.content.get("dependencies").is_none());
    assert!(pkg.content.get("devDependencies").is_none());
    assert_eq!(pkg.content["optionalDependencies"], "");
    assert_eq!(
        changes,
        [
            r#"Removed invalid "dependencies""#,
            r#"Removed invalid "devDependencies""#,
        ]
    );
}

// npm/package-json v8.0.0 test/fix.js, "string dependencies" and "array dependencies".
#[test]
fn legacy_dependency_colons_and_ordinary_object_keys() {
    let mut pkg = PackageJson::from_content(json!({
        "dependencies": "x:@1,y:>=2,z::>=3,a:b@1",
        "devDependencies": ["__proto__@1", "ok@2", "constructor@3"],
        "optionalDependencies": ["left: >=4"]
    }))
    .unwrap();
    pkg.normalize_steps(&["fixDependencies"], None).unwrap();
    assert_eq!(
        pkg.content["dependencies"],
        json!({"x":":@1","y":":>=2","z:":":>=3","a:b":"1"})
    );
    assert_eq!(
        pkg.content["devDependencies"],
        json!({"ok":"2","constructor":"3"})
    );
    assert_eq!(pkg.content["optionalDependencies"], json!({"left":": >=4"}));
}

// npm/package-json v8.0.0 test/fix.js, "string dependencies" and "array dependencies".
#[test]
fn duplicate_legacy_dependency_names_keep_the_first_position_and_last_value() {
    let mut pkg = PackageJson::from_content(json!({
        "dependencies": "x@1,, y@2, x@3",
        "devDependencies": ["x@1", null, "y@2", "x@3"]
    }))
    .unwrap();
    pkg.normalize_steps(&["fixDependencies"], None).unwrap();
    for key in ["dependencies", "devDependencies"] {
        let deps = pkg.content[key].as_object().unwrap();
        assert_eq!(deps["x"], "3");
        assert_eq!(deps["y"], "2");
        assert!(deps.keys().map(String::as_str).eq(["x", "y"]));
    }
}

// npm/package-json v8.0.0 test/fix.js "string dependencies", extended
// to runs of separators and a nonempty input that trims to nothing.
#[test]
fn legacy_dependency_strings_keep_boundary_fields_only() {
    let mut pkg = PackageJson::from_content(json!({
        "dependencies":" ,x@1,, , y@2, ",
        "devDependencies":" \t ",
        "optionalDependencies":"\u{feff}x@1 , , y@2\u{feff}"
    }))
    .unwrap();
    pkg.normalize_steps(&["fixDependencies"], None).unwrap();
    assert_eq!(pkg.content["dependencies"], json!({"":"","x":"1","y":"2"}));
    assert_eq!(pkg.content["devDependencies"], json!({"":""}));
    let optional = json!({"x":"1","y":"2"});
    assert_eq!(pkg.content["optionalDependencies"], optional);
}

// npm/package-json v8.0.0 test/fix.js, "string dependencies" and "array dependencies".
#[test]
fn legacy_dependency_tokens_follow_javascript_separators() {
    let mut pkg = PackageJson::from_content(json!({
        "dependencies": "\u{feff}npm@1.0.0\u{feff}cli@2",
        "devDependencies": ["\u{feff}alpha\u{feff}>=1\u{feff}", "beta@@latest", "x\u{85}y@3"]
    }))
    .unwrap();
    pkg.normalize_steps(&["fixDependencies"], None).unwrap();
    assert_eq!(
        pkg.content["dependencies"],
        json!({"npm":"1.0.0","cli":"2"})
    );
    assert_eq!(
        pkg.content["devDependencies"],
        json!({"alpha":">=1","beta":"@latest","x\u{85}y":"3"})
    );
}

// npm/package-json v8.0.0 test/normalize.js, "dedupe optional deps out of regular deps".
#[test]
fn legacy_optional_arrays_dedupe_numeric_keys_only() {
    let mut pkg = PackageJson::from_content(json!({
        "dependencies": {"0":"zero", "1":"one", "a":"1"},
        "optionalDependencies": ["a", "b"]
    }))
    .unwrap();
    let mut changes = Vec::new();
    pkg.normalize_steps(&["optionalDedupe"], Some(&mut changes))
        .unwrap();
    assert_eq!(pkg.content["dependencies"], json!({"a":"1"}));
    assert_eq!(pkg.content["optionalDependencies"], json!(["a", "b"]));
    assert_eq!(
        changes,
        [
            r#"optionalDependencies."0" was removed"#,
            r#"optionalDependencies."1" was removed"#,
        ]
    );
}

// npm/package-json v8.0.0 test/normalize.js, "delete non-string script targets".
#[test]
fn script_changes_follow_javascript_property_order() {
    let mut pkg = PackageJson::from_content(json!({
        "scripts": {"z":false, "10":{}, "2":"node_modules/.bin/tool", "01":false}
    }))
    .unwrap();
    let mut changes = Vec::new();
    pkg.normalize_steps(&["scripts", "scriptpath"], Some(&mut changes))
        .unwrap();
    assert_eq!(pkg.content["scripts"], json!({"2":"tool"}));
    assert_eq!(
        changes,
        [
            r#"scripts entry "2" was fixed to remove node_modules/.bin reference"#,
            r#"Invalid scripts."10" was removed"#,
            r#"Invalid scripts."z" was removed"#,
            r#"Invalid scripts."01" was removed"#,
        ]
    );
}

// npm/package-json v8.0.0 lib/normalize.js, fixDependencies hosted references.
#[test]
fn git_dependency_changes_only_report_modified_references() {
    let mut pkg = PackageJson::from_content(json!({
        "dependencies": {"cli": "npm/cli"},
        "devDependencies": {"cli": "github:npm/cli", "npm": "github/npm"},
        "optionalDependencies": {"cli": "npm/cli"}
    }))
    .unwrap();
    let mut changes = Vec::new();
    pkg.normalize_steps(&["fixDependencies"], Some(&mut changes))
        .unwrap();
    assert_eq!(pkg.content["dependencies"]["cli"], "github:npm/cli");
    assert_eq!(pkg.content["devDependencies"]["cli"], "github:npm/cli");
    assert_eq!(pkg.content["devDependencies"]["npm"], "github:github/npm");
    assert_eq!(pkg.content["optionalDependencies"]["cli"], "npm/cli");
    assert_eq!(
        changes,
        [
            r#"Normalized git reference to "dependencies.cli""#,
            r#"Normalized git reference to "devDependencies.npm""#,
        ]
    );
}

// npm/package-json v8.0.0 test/fix.js, "array dependencies" and "string dependencies".
// lib/normalize.js converts all dependency fields before validating individual entries.
#[test]
fn dependency_changes_follow_conversion_then_property_order() {
    let mut pkg = PackageJson::from_content(json!({
        "dependencies": {"z":null, "3":0, "2":1, "keep":"*"},
        "devDependencies": ["a@1", true],
        "optionalDependencies": "b@2"
    }))
    .unwrap();
    let mut changes = Vec::new();
    pkg.normalize_steps(&["fixDependencies"], Some(&mut changes))
        .unwrap();
    assert_eq!(pkg.content["dependencies"], json!({"keep":"*"}));
    assert_eq!(pkg.content["devDependencies"], json!({"a":"1"}));
    assert_eq!(pkg.content["optionalDependencies"], json!({"b":"2"}));
    assert_eq!(
        changes,
        [
            r#""devDependencies" was converted from an array into an object"#,
            r#""optionalDependencies" was converted from a string into an object"#,
            r#"Removed invalid "dependencies.2""#,
            r#"Removed invalid "dependencies.3""#,
            r#"Removed invalid "dependencies.z""#,
        ]
    );
}

// npm/package-json v8.0.0 test/normalize.js "dedupe optional deps out of regular deps".
#[test]
fn optional_dedupe_preserves_survivors_and_reports_every_attempt_in_key_order() {
    let input = json!({
        "dependencies":{"z":"0","a":"1","b":"2","x":"3","c":"4","d":"5","y":"6"},
        "optionalDependencies":{
            "b":"*","10":"*","d":"*","c":"*","e":"*","a":"*","2":"*","f":"*","g":"*"
        }
    });
    let mut pkg = PackageJson::from_content(input).unwrap();
    let mut changes = Vec::new();
    pkg.normalize_steps(&["optionalDedupe"], Some(&mut changes))
        .unwrap();
    let deps = pkg.content["dependencies"].as_object().unwrap();
    let keys: Vec<_> = deps.keys().map(String::as_str).collect();
    assert_eq!(keys, ["z", "x", "y"]);
    let expected = ["2", "10", "b", "d", "c", "e", "a", "f", "g"]
        .map(|name| format!(r#"optionalDependencies."{name}" was removed"#));
    assert_eq!(changes, expected);
}

// npm/package-json v8.0.0 test/normalize.js, "dedupe optional deps out of regular deps".
#[test]
fn optional_dedupe_leaves_holes_in_legacy_dependency_arrays() {
    let mut pkg = PackageJson::from_content(json!({
        "dependencies": ["a@1", "b@2", "c@3"],
        "optionalDependencies": {"0":"a", "01":"b", "2":"c"}
    }))
    .unwrap();
    pkg.normalize_steps(&["optionalDedupe"], None).unwrap();
    assert_eq!(pkg.content["dependencies"], json!([null, "b@2", null]));
    pkg.normalize_steps(&["fixDependencies"], None).unwrap();
    assert_eq!(pkg.content["dependencies"], json!({"b":"2"}));

    for deps in [json!([]), json!(["a"]), json!(true), json!(1)] {
        pkg.content["dependencies"] = deps;
        pkg.normalize_steps(&["optionalDedupe"], None).unwrap();
        assert!(pkg.content.get("dependencies").is_none());
    }
    pkg.content["dependencies"] = json!([null, null]);
    pkg.normalize_steps(&["optionalDedupe"], None).unwrap();
    assert_eq!(pkg.content["dependencies"], json!([null, null]));
}

// npm/package-json v8.0.0 test/normalize.js "cleanup bins", extended to
// computed property keys before fixName validates the package name.
#[test]
fn string_bins_use_javascript_property_keys() {
    for (name, key) in [
        (json!(true), "true"),
        (json!(123), "123"),
        (json!({}), "[object Object]"),
        (json!(["@scoped/tool"]), "tool"),
    ] {
        let mut data = json!({"name":name,"bin":"./bin/run"});
        normalize_bin(&mut data, None, None).unwrap();
        assert_eq!(data["bin"], json!({(key):"bin/run"}));
    }
    for name in [json!(false), Value::Null, json!(""), json!([])] {
        let mut data = json!({"name":name,"bin":"./bin/run"});
        normalize_bin(&mut data, None, None).unwrap();
        assert!(data.get("bin").is_none());
    }
    let mut data = json!({"name":{"toString":0},"bin":"./bin/run"});
    let error = normalize_bin(&mut data, None, None).unwrap_err();
    assert_eq!(error, "Cannot convert object to primitive value");
    assert_eq!(data["bin"], "./bin/run");
}

// npm/package-json v8.0.0 test/normalize.js "cleanup bins" and
// lib/normalize.js: asyncSteps reports bin conversion before syncSteps.
#[test]
fn a_string_bin_uses_the_original_name_before_synchronous_fixes() {
    for fix in [false, true] {
        let input = json!({"name":" demo ","version":"1.0.0","bin":"./missing"});
        let mut pkg = PackageJson::from_content(input).unwrap();
        let mut changes = Vec::new();
        if fix {
            pkg.fix_with_changes(false, false, Some(&mut changes))
                .unwrap();
        } else {
            let steps = ["fixName", "bin"];
            pkg.normalize_steps(&steps, Some(&mut changes)).unwrap();
        }
        assert_eq!(pkg.content["name"], "demo");
        assert_eq!(pkg.content["bin"], json!({" demo ":"missing"}));
        assert_eq!(
            changes,
            [
                r#""bin" was converted to an object"#,
                r#""bin[ demo ]" script name missing was invalid and removed"#,
                r#"Whitespace was trimmed from "name""#,
            ]
        );
    }
}
