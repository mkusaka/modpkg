use serde_json::Value;

/// Match the short, depth-limited objects in npm's terminal and debug logs.
pub fn inspect(value: Option<&Value>) -> String {
    match value {
        None => "undefined".into(),
        Some(Value::String(text)) => text.clone(),
        Some(value) => nested(value, 0),
    }
}

/// Inspect an object with a constructor name, wrapping long property lists
/// at Node's default break length. The class name contributes to the width.
pub fn inspect_named(name: &str, value: &Value) -> String {
    let compact = format!("{name} {}", nested(value, 0));
    let Some(fields) = value.as_object() else {
        return compact;
    };
    if fields.is_empty() || compact.encode_utf16().count() <= 80 {
        return compact;
    }
    let lines = fields
        .iter()
        .map(|(key, v)| format!("  {key}: {}", nested(v, 1)))
        .collect::<Vec<_>>();
    format!("{name} {{\n{}\n}}", lines.join(",\n"))
}

fn nested(value: &Value, depth: usize) -> String {
    match value {
        Value::Array(items) if items.is_empty() => "[]".into(),
        Value::Array(_) if depth > 2 => "[Array]".into(),
        Value::Array(items) => {
            let parts = items
                .iter()
                .map(|v| nested(v, depth + 1))
                .collect::<Vec<_>>();
            format!("[ {} ]", parts.join(", "))
        }
        Value::Object(items) if items.is_empty() => "{}".into(),
        Value::Object(_) if depth > 2 => "[Object]".into(),
        Value::Object(items) => {
            let parts = items
                .iter()
                .map(|(k, v)| format!("{k}: {}", nested(v, depth + 1)))
                .collect::<Vec<_>>();
            format!("{{ {} }}", parts.join(", "))
        }
        Value::String(text) => {
            use std::fmt::Write;
            let mut out = String::from("'");
            for c in text.chars() {
                match c {
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '\\' | '\'' => {
                        out.push('\\');
                        out.push(c);
                    }
                    c if c.is_control() => write!(out, "\\x{:02x}", c as u32).unwrap(),
                    _ => out.push(c),
                }
            }
            out.push('\'');
            out
        }
        _ => value.to_string(),
    }
}

pub(super) fn redact_ids(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c.is_ascii_hexdigit()
            && let Some(id) = rest.as_bytes().get(..36)
            && id.iter().enumerate().all(|(i, byte)| match i {
                8 | 13 | 18 | 23 => *byte == b'-',
                _ => byte.is_ascii_hexdigit(),
            })
        {
            out.push_str("***");
            rest = &rest[36..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}
