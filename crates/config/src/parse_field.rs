use crate::env_replace;
use std::{collections::BTreeMap, path::Path};

/// Scalar and list values are represented as text. Consumers parse numbers
/// and dates according to the requested option.
pub(crate) fn parse_field(
    key: &str,
    value: &str,
    env: &BTreeMap<String, String>,
    home: &Path,
    cwd: &Path,
) -> String {
    // parse-field.js trims the raw string before expanding variables.
    // Keep the text layer consistent with typed_field::Field.
    let value = env_replace(value.trim_matches(crate::typed_field::js_space), env);
    match key {
        "cafile" if value.is_empty() => value,
        _ if crate::typed_field::npm_path(key) => crate::type_defs::resolve_path(&value, home, cwd)
            .to_string_lossy()
            .into_owned(),
        "init-version" | "init.version" => modpkg_node_semver::valid(&value).unwrap_or(value),
        // parse-field.js makes a bare boolean true. nopt then coerces
        // numeric strings by value and other non-empty strings to true.
        "init-private" => {
            let enabled = match value.as_str() {
                "" => true,
                "false" | "null" => false,
                raw => crate::typed_field::number(raw).and_then(|n| n.as_f64()) != Some(0.0),
            };
            enabled.to_string()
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

// ini.unsafe strips single quotes before trying JSON.parse. It retains
// double quotes during parsing, so "17" decodes to a string and '17' to
// a number. Bare 17 is not parsed as JSON either.
pub(crate) fn is_ini_literal(raw: &str, decoded: &str) -> bool {
    if matches!(decoded, "true" | "false" | "null") {
        return true;
    }
    let Some(inner) = raw
        .trim()
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
    else {
        return false;
    };
    serde_json::from_str::<serde_json::Number>(inner).is_ok()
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

// npm/cli 7acc3775 workspaces/config/lib/parse-field.js parseField.
#[test]
fn scalar_whitespace_is_trimmed_before_expansion_only() {
    let root = Path::new(".");
    let env = BTreeMap::from([("KIND".to_owned(), " module ".to_owned())]);
    let parse = |raw| parse_field("init-type", raw, &env, root, root);
    assert_eq!(parse("\u{feff}module\u{feff}"), "module");
    assert_eq!(parse("\u{85}module\u{85}"), "\u{85}module\u{85}");
    assert_eq!(parse("\u{feff}${KIND} "), " module ");
}
