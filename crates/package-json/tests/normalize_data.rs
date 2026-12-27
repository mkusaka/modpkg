//! Inputs and field assertions translated from @npmcli/package-json v8.0.0
//! test/normalize-data.js, including every TAP change-list snapshot.
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};

#[test]
fn normalize_data() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/normalize-data.json")).unwrap();
    assert_eq!(cases.len(), 47);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let mut pkg = PackageJson::from_content(case["input"].clone()).unwrap();
        let mut changes = Vec::new();
        pkg.normalize_steps(&["normalizeData"], Some(&mut changes))
            .unwrap();
        assert_eq!(json!(changes), case["changes"], "{name}");
        for (key, value) in case["expected"].as_object().unwrap() {
            assert_eq!(pkg.content.get(key), Some(value), "{name}: {key}");
        }
        for key in case["absent"].as_array().unwrap() {
            assert!(
                pkg.content.get(key.as_str().unwrap()).is_none(),
                "{name}: {key}"
            );
        }
    }
}
