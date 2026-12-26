//! Expansion used on npmrc keys and values. A question mark makes an unresolved value optional.
use std::collections::BTreeMap;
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
        } else if let Some(v) = env.get(name) {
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
