//! Local origin discovery from default-input.js. Do not invoke Git or
//! propagate credentials from checkout URLs into the generated manifest.
use modpkg_package_json::PackageJson;
use serde_json::Value;
use std::{fs, path::Path};

pub(super) fn origin(root: &Path) -> Result<Option<String>, String> {
    let dir = root.join(".git");
    let path = dir.join("config");
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir())
        || !path.symlink_metadata().is_ok_and(|m| m.is_file())
    {
        return Ok(None);
    }
    let Ok(raw) = fs::read_to_string(path) else {
        return Ok(None);
    };
    // default-input.js uses the first exact origin header and at most
    // two following lines. A final newline contributes an empty line.
    let mut lines = raw.split('\n').map(|s| s.strip_suffix('\r').unwrap_or(s));
    if !lines.any(|line| line == r#"[remote "origin"]"#) {
        return Ok(None);
    }
    let missing = "Cannot read properties of undefined (reading 'match')";
    for _ in 0..2 {
        let line = lines.next().ok_or(missing)?;
        let line = line.trim_start_matches(super::input_whitespace);
        if line.starts_with('[') {
            break;
        }
        if let Some(value) = line.strip_prefix("url =") {
            return Ok(value.strip_prefix(' ').and_then(safe_origin));
        }
    }
    Ok(None)
}

fn safe_origin(url: &str) -> Option<String> {
    let url = url.trim().trim_matches('"');
    let url = url
        .strip_prefix("git@github.com:")
        .map(|p| format!("https://github.com/{p}"))
        .unwrap_or_else(|| url.to_owned());
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .or_else(|| url.strip_prefix("git://"))?;
    if rest.is_empty()
        || rest.contains(['@', '?', '#', '\\'])
        || rest.chars().any(char::is_whitespace)
    {
        return None;
    }
    Some(url)
}

pub(super) fn normalize(dir: &Path, data: &mut Value) -> Result<(), String> {
    const FIELDS: [&str; 4] = ["repositories", "repository", "bugs", "homepage"];
    if FIELDS.iter().all(|key| data.get(*key).is_none()) {
        return Ok(());
    }
    // normalizeData derives missing links from a hosted repository. Limit
    // repairs to these fields and keep existing keys in their original order.
    let mut partial = PackageJson::create(dir);
    for key in FIELDS {
        if let Some(value) = data.get(key) {
            partial.content[key] = value.clone();
        }
    }
    partial.normalize_steps(&["normalizeData"], None)?;
    let fields = data.as_object_mut().ok_or("Expected a package object")?;
    for key in FIELDS {
        if let Some(value) = partial.content.get_mut(key) {
            fields.insert(key.into(), value.take());
        } else {
            fields.shift_remove(key);
        }
    }
    Ok(())
}
