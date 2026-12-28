use serde_json::Value;
use std::collections::BTreeMap;

// npm/run-script v11.0.0 lib/package-envs.js uses String(val), including
// JavaScript's conversion of JSON integers to binary64 before formatting.
fn number_text(n: f64) -> String {
    if n == 0.0 {
        return "0".into();
    }
    if n.abs() >= 1e21 {
        return format!("{n:e}").replace('e', "e+");
    }
    if n.abs() < 1e-6 {
        return format!("{n:e}");
    }
    n.to_string()
}

fn flatten(value: &Value, key: &str, env: &mut BTreeMap<String, String>) {
    match value {
        Value::Array(array) => {
            for (i, item) in array.iter().enumerate() {
                flatten(item, &format!("{key}_{i}"), env);
            }
        }
        Value::Object(object) => {
            for (k, item) in object {
                flatten(item, &format!("{key}_{k}"), env);
            }
        }
        _ => {
            let text = match value {
                Value::Null | Value::Bool(false) => String::new(),
                Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), number_text),
                Value::String(s) => s.clone(),
                _ => value.to_string(),
            };
            env.insert(key.into(), text);
        }
    }
}

pub fn package_envs(pkg: &Value) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for field in ["name", "version", "config", "engines", "bin"] {
        if let Some(value) = pkg.get(field) {
            flatten(value, &format!("npm_package_{field}"), &mut env);
        }
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_numbers_use_javascript_string_conversion() {
        let pkg = serde_json::json!({
            "config": {"values": [1.0, -0.0, 1e-6, 1e-7, 1e20, -1e21, 9007199254740993_u64]}
        });
        let env = package_envs(&pkg);
        let expected = [
            "1",
            "0",
            "0.000001",
            "1e-7",
            "100000000000000000000",
            "-1e+21",
            "9007199254740992",
        ];
        assert_eq!(env.len(), expected.len());
        for (i, value) in expected.iter().enumerate() {
            assert_eq!(env[&format!("npm_package_config_values_{i}")], *value);
        }
    }
}
