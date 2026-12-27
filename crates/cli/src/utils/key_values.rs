//! Port of npm/cli lib/utils/key-values.js (ISC).
use serde_json::{Map, Value};

fn text(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string())
}

pub fn default_predicate(_key: &str, value: &Value) -> Option<String> {
    (!value.is_null()).then(|| text(value))
}

pub fn object(
    values: &Value,
    json: bool,
    color: bool,
    mut predicate: impl FnMut(&str, &Value) -> Option<String>,
) -> String {
    if json {
        return format!("{values:#}");
    }
    values
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            let rendered = predicate(key, value)?.replace(char::is_control, "");
            let key = key.replace(char::is_control, "");
            Some(if color {
                format!("\x1b[36m{key}\x1b[39m: \x1b[32m{rendered}\x1b[39m")
            } else {
                format!("{key}: {rendered}")
            })
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn stage_item(item: &Value, json: bool, color: bool) -> String {
    if json {
        return object(item, true, color, default_predicate);
    }
    let Some(mut fields) = item.as_object().cloned() else {
        return String::new();
    };
    let kind = fields.shift_remove("actorType");
    let mut ordered = Map::new();
    for (key, label) in [
        ("id", "id"),
        ("packageName", "package name"),
        ("version", "version"),
        ("status", "status"),
        ("tag", "tag"),
        ("createdAt", "date staged"),
        ("actor", "staged by"),
        ("shasum", "shasum"),
    ] {
        if let Some(mut value) = fields.shift_remove(key) {
            if key == "actor"
                && !value.is_null()
                && let Some(t) = kind
                    .as_ref()
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            {
                value = Value::String(format!("{} ({t})", text(&value)));
            }
            ordered.insert(label.to_string(), value);
        }
    }
    ordered.extend(fields);
    object(&Value::Object(ordered), false, color, default_predicate)
}
