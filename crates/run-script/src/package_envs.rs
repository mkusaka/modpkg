use serde_json::Value;
use std::collections::BTreeMap;

/// JS object keys that sort as array indices rather than by insertion.
pub fn array_index(key: &str) -> Option<u32> {
    if key.starts_with('+') || (key.starts_with('0') && key.len() > 1) {
        return None;
    }
    key.parse::<u32>().ok().filter(|&n| n != u32::MAX)
}

pub(super) fn number_text(n: &serde_json::Number) -> String {
    n.as_f64().map_or_else(
        || n.to_string(),
        |number| ryu_js::Buffer::new().format_finite(number).to_owned(),
    )
}

fn flatten(value: &Value, key: &str, env: &mut BTreeMap<String, String>) {
    match value {
        Value::Array(array) => {
            for (i, item) in array.iter().enumerate() {
                flatten(item, &format!("{key}_{i}"), env);
            }
        }
        Value::Object(object) => {
            // Object.entries visits array indices before other keys. Distinct
            // indices cannot collide after flattening, so no sort is needed.
            // A later string key like "0_mode" can replace a nested "0.mode".
            for (k, item) in object {
                if array_index(k).is_some() {
                    flatten(item, &format!("{key}_{k}"), env);
                }
            }
            for (k, item) in object {
                if array_index(k).is_none() {
                    flatten(item, &format!("{key}_{k}"), env);
                }
            }
        }
        _ => {
            let text = match value {
                Value::Null | Value::Bool(false) => String::new(),
                // npm uses String(val) after converting JSON numbers to binary64.
                Value::Number(n) => number_text(n),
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
    fn flattened_collisions_follow_javascript_property_order() {
        let pkg: Value = serde_json::from_str(
            r#"{"config":{
                "0_mode":"flat","0":{"mode":"nested"},
                "01_mode":"flat","01":{"mode":"nested"},
                "4294967294_mode":"flat","4294967294":{"mode":"nested"},
                "4294967295_mode":"flat","4294967295":{"mode":"nested"},
                "other":{"1_0":false,"1":["nested"]}
            }}"#,
        )
        .unwrap();
        let env = package_envs(&pkg);
        assert_eq!(env["npm_package_config_0_mode"], "flat");
        assert_eq!(env["npm_package_config_01_mode"], "nested");
        assert_eq!(env["npm_package_config_4294967294_mode"], "flat");
        assert_eq!(env["npm_package_config_4294967295_mode"], "nested");
        assert_eq!(env["npm_package_config_other_1_0"], "");
    }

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

    #[test]
    fn parsed_numbers_use_ecmascript_rounding_and_shortest_ties() {
        let pkg: Value = serde_json::from_str(
            r#"{"config":[-91179136796924.62,1353719557120253.2,2.6453208367454332e-90,5e-324,18446744073709551615]}"#,
        ).unwrap();
        let env = package_envs(&pkg);
        assert_eq!(env["npm_package_config_0"], "-91179136796924.62");
        assert_eq!(env["npm_package_config_1"], "1353719557120253.2");
        assert_eq!(env["npm_package_config_2"], "2.6453208367454332e-90");
        assert_eq!(env["npm_package_config_3"], "5e-324");
        assert_eq!(env["npm_package_config_4"], "18446744073709552000");
    }
}
