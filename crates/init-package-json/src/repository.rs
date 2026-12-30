//! Local origin discovery from default-input.js. Do not invoke Git or
//! propagate credentials from checkout URLs into the generated manifest.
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
