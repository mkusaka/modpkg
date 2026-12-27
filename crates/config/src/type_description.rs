//! Describe npm option types while preserving literal choices and constructor identities.
//! The static declarations come from the pinned definitions.js. Local addresses
//! are supplied at runtime by the caller via definition::local_addresses.
use serde_json::Value;
use std::sync::OnceLock;

fn describe(value: &Value) -> Value {
    match value.get("constructor").and_then(Value::as_str) {
        Some("Boolean") => "boolean value (true or false)".into(),
        Some("Number") => "numeric value".into(),
        Some("path") => "valid filesystem path".into(),
        Some("Date") => "valid Date string".into(),
        Some("url") => "full url with \"http://\"".into(),
        Some("Semver") => "full valid SemVer string".into(),
        Some("Umask") => "octal number in range 0o000..0o777 (0..511)".into(),
        _ => value.clone(),
    }
}

pub fn type_description(input: &Value) -> Vec<Value> {
    match input {
        Value::Array(values) => values.iter().map(describe).collect(),
        _ => vec![describe(input)],
    }
}

pub fn for_key(key: &str) -> Option<Vec<Value>> {
    static TYPES: OnceLock<Value> = OnceLock::new();
    let types = TYPES.get_or_init(|| {
        serde_json::from_str(include_str!("types.json")).expect("valid npm option types")
    });
    types.get(key).map(type_description)
}
