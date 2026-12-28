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
        _ if crate::typed_field::npm_path(key) => crate::type_defs::resolve_path(&value, home, cwd)
            .to_string_lossy()
            .into_owned(),
        "init-version" | "init.version" => modpkg_node_semver::valid(&value).unwrap_or(value),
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
        // ini.unsafe strips single quotes before attempting JSON.parse.
        // A nested JSON string can itself contain escapes or whitespace.
        let inner = v.trim_matches([' ', '\t', '\r', '\n']);
        return match inner {
            "true" | "false" | "null" => inner.into(),
            _ if inner.starts_with('"') => {
                serde_json::from_str::<String>(inner).unwrap_or_else(|_| v.into())
            }
            _ => v.into(),
        };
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
