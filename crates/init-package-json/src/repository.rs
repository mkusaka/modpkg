//! Local origin discovery from default-input.js. Do not invoke Git or
//! propagate credentials from checkout URLs into the generated manifest.
use modpkg_package_json::PackageJson;
use serde_json::Value;
use std::{fs, path::Path};

pub(super) fn origin(root: &Path) -> Option<String> {
    let dir = root.join(".git");
    let path = dir.join("config");
    if !dir.symlink_metadata().ok()?.is_dir() || !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let raw = fs::read_to_string(path).ok()?;
    let mut origin = false;
    for line in raw.lines().map(str::trim) {
        if line.starts_with('[') {
            origin = line == r#"[remote "origin"]"#;
        } else if origin
            && let Some((key, url)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("url")
        {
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
            return Some(url);
        }
    }
    None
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
