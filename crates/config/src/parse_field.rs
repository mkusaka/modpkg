use crate::env_replace;
use std::{collections::BTreeMap, path::Path};

/// Scalar and list values are represented as text. Only path and empty boolean coercions
/// happen here. Consumers parse numbers and dates according to the requested option.
pub(crate) fn parse_field(
    key: &str,
    value: &str,
    env: &BTreeMap<String, String>,
    home: &Path,
    cwd: &Path,
) -> String {
    let value = env_replace(value.trim(), env);
    match key {
        "cafile" if value.is_empty() => value,
        "userconfig" | "globalconfig" | "prefix" | "cache" | "cafile" | "logs-dir"
        | "init-module" | "init.module" | "global-ignore-file" | "extension-file"
        | "provenance-file" => {
            let path = if let Some(v) = value
                .strip_prefix("~/")
                .or_else(|| value.strip_prefix("~\\").filter(|_| cfg!(windows)))
            {
                home.join(v)
            } else {
                cwd.join(value)
            };
            path.to_string_lossy().into_owned()
        }
        "offline" | "prefer-offline" | "prefer-online" | "ignore-scripts" | "audit" | "fund"
        | "global"
            if value.is_empty() =>
        {
            "true".into()
        }
        _ => value,
    }
}

// Port of the flat key/value portion of ini/lib/ini.js (see LICENSE.ini).
pub(crate) fn unquote(s: &str) -> String {
    let s = s.trim();
    if let Some(v) = s.strip_prefix('\'').and_then(|p| p.strip_suffix('\'')) {
        return v.into();
    }
    if s.starts_with('"') && s.ends_with('"') {
        return serde_json::from_str::<String>(s).unwrap_or_else(|_| s.into());
    }
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ';' | '#' => break,
            '\\' if matches!(chars.peek(), Some('\\' | ';' | '#')) => {
                out.push(chars.next().unwrap())
            }
            c => out.push(c),
        }
    }
    out.trim().into()
}
