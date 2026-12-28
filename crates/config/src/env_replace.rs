//! Expansion used on npmrc keys and values. A question mark makes an unresolved value optional.
use std::collections::BTreeMap;

fn lookup<'a>(env: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
    if let Some(value) = env.get(name) {
        return Some(value);
    }
    if cfg!(windows) {
        return env
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str());
    }
    None
}

// Keep the unresolved variable name separate from any expanded values.
// A value that merely looks like a placeholder after expansion is not one.
pub(crate) fn unresolved_variable(raw: &str, env: &BTreeMap<String, String>) -> Option<String> {
    let name = raw.strip_prefix("${")?.strip_suffix('}')?;
    let mut chars = name.chars();
    let first = chars.next()?;
    if !(first.is_ascii_alphabetic() || first == '_')
        || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        || lookup(env, name).is_some()
    {
        return None;
    }
    Some(name.to_owned())
}

pub fn env_replace(text: &str, env: &BTreeMap<String, String>) -> String {
    let mut out = String::new();
    let mut tail = text;
    while let Some((prefix, rest)) = tail.split_once("${") {
        let Some(end) = rest.find(['$', '{', '}']) else {
            break;
        };
        let key = &rest[..end];
        let name = key.strip_suffix('?').unwrap_or(key);
        if !rest[end..].starts_with('}') || name.is_empty() || name.contains('?') {
            out.push_str(prefix);
            out.push_str("${");
            tail = rest;
            continue;
        }
        let literal = prefix.trim_end_matches('\\');
        let slashes = prefix.len() - literal.len();
        out.push_str(literal);
        out.push_str(&prefix[literal.len()..literal.len() + slashes / 2]);
        if slashes % 2 == 1 {
            out.push_str("${");
            out.push_str(key);
            out.push('}');
        } else if let Some(v) = lookup(env, name) {
            out.push_str(v);
        } else if name == key {
            out.push_str("${");
            out.push_str(key);
            out.push('}');
        }
        tail = &rest[end + 1..];
    }
    out.push_str(tail);
    out
}
