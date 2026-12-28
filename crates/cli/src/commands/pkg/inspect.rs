//! JSON subset of Node's util.inspect for npm pkg get.
use super::inspect_string;
use serde_json::Value;

fn property(key: &str) -> String {
    if key == "__proto__" {
        "['__proto__']".into()
    } else if !key.is_empty()
        && !key.starts_with(|c: char| c.is_ascii_digit())
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        key.into()
    } else {
        inspect_string(key)
    }
}

/// A single field goes through util.format's default inspection depth.
/// Multiple projections explicitly request depth five in commands/pkg.js.
pub(super) fn render(value: &Value, limit: Option<usize>) -> String {
    format_value(value, limit, 0, &mut 0)
}

fn format_value(value: &Value, limit: Option<usize>, depth: usize, current: &mut usize) -> String {
    let indent = depth * 2;
    let (open, close) = match value {
        Value::Array(items) if !items.is_empty() => ('[', ']'),
        Value::Object(fields) if !fields.is_empty() => ('{', '}'),
        Value::String(text) => {
            if limit.is_some()
                && text.contains('\n')
                && text.encode_utf16().count() + indent + 4 > 80
            {
                return text
                    .split_inclusive('\n')
                    .map(inspect_string)
                    .collect::<Vec<_>>()
                    .join(&format!(" +\n{}", " ".repeat(indent + 2)));
            }
            return inspect_string(text);
        }
        _ => return value.to_string(),
    };
    if limit.is_some_and(|max| depth > max) {
        return if value.is_array() {
            "[Array]".into()
        } else {
            "[Object]".into()
        };
    }

    *current = depth + 1;
    let mut child = |item: &Value| format_value(item, limit, depth + 1, current);
    let entries: Vec<String> = match value {
        Value::Array(items) => items.iter().map(child).collect(),
        Value::Object(fields) => fields
            .iter()
            .map(|(key, item)| format!("{}: {}", property(key), child(item)))
            .collect(),
        _ => unreachable!(),
    };

    // reduceToSingleString reserves two separators per field, indentation,
    // the opening delimiter and ten more UTF-16 units of headroom.
    let size: usize = entries.iter().map(|s| s.encode_utf16().count()).sum();
    let compact = *current - depth <= 3
        && entries.iter().all(|entry| !entry.contains('\n'))
        && size + 2 * entries.len() + indent + 11 <= 80;
    if limit.is_none() || compact {
        format!("{open} {} {close}", entries.join(", "))
    } else {
        let pad = " ".repeat(indent);
        let lines = entries.join(&format!(",\n{pad}  "));
        format!("{open}\n{pad}  {lines}\n{pad}{close}")
    }
}
