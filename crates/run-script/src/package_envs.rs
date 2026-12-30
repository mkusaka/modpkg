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

// Keep one UTF-8 prefix for a traversal. Only emitted environment
// entries need their own allocation.
fn flatten(value: &Value, key: &mut String, env: &mut BTreeMap<String, String>) {
    let prefix = key.len();
    match value {
        Value::Array(array) => {
            for (i, item) in array.iter().enumerate() {
                use std::fmt::Write;
                write!(key, "_{i}").expect("writing to String cannot fail");
                flatten(item, key, env);
                key.truncate(prefix);
            }
        }
        Value::Object(object) => {
            // Object.entries visits array indices before other keys. Distinct
            // indices cannot collide after flattening, so no sort is needed.
            // A later string key like "0_mode" can replace a nested "0.mode".
            for indices in [true, false] {
                for (k, item) in object {
                    if array_index(k).is_some() == indices {
                        key.push('_');
                        key.push_str(k);
                        flatten(item, key, env);
                        key.truncate(prefix);
                    }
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
            env.insert(key.clone(), text);
        }
    }
}

pub fn package_envs(pkg: &Value) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    let mut key = String::new();
    for field in ["name", "version", "config", "engines", "bin"] {
        if let Some(value) = pkg.get(field) {
            key.clear();
            key.push_str("npm_package_");
            key.push_str(field);
            flatten(value, &mut key, &mut env);
        }
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    // npm/cli 7acc3775 @npmcli/run-script/lib/package-envs.js:
    // arrays and sibling objects each inherit only their parent prefix.
    #[test]
    fn nested_keys_keep_unicode_prefixes_and_reset_for_siblings() {
        let pkg = serde_json::json!({
            "config":{"日本":[{"a":true},{"b":[1,null]}],"日本_0_a":"flat","c":false},
            "engines":{"node":">=20"},
            "bin":["cli"]
        });
        let env = package_envs(&pkg);
        assert_eq!(env.len(), 6);
        assert_eq!(env["npm_package_config_日本_0_a"], "flat");
        assert_eq!(env["npm_package_config_日本_1_b_0"], "1");
        assert_eq!(env["npm_package_config_日本_1_b_1"], "");
        assert_eq!(env["npm_package_config_c"], "");
        assert_eq!(env["npm_package_engines_node"], ">=20");
        assert_eq!(env["npm_package_bin_0"], "cli");
    }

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
