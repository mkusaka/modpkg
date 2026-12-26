use serde_json::Value;
use std::collections::BTreeMap;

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
