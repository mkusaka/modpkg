//! npm/package-json v8.0.0 test/update-{dependencies,scripts,workspaces}.js.
//! The JSON tables contain the inputs and strictSame expectations, including
//! the alphabetical dependency order from the committed TAP snapshot.
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};
use std::path::Path;

fn check(fixtures: &str, fields: &[&str]) {
    let cases: Vec<Value> = serde_json::from_str(fixtures).unwrap();
    for case in cases {
        let name = &case["name"];
        let mut pkg = PackageJson::create(Path::new("."));
        if let Some(original) = case.get("originalContent") {
            pkg.content = original.clone();
        }
        let original = pkg.content.clone();
        // Exercise one update step at a time, as in the upstream modules.
        let mut changes = json!({});
        for field in fields {
            if let Some(value) = case["content"].get(field) {
                changes[field] = value.clone();
            }
        }
        let result = pkg.update(&changes);
        if let Some(code) = case["code"].as_str() {
            assert!(result.unwrap_err().starts_with(code), "{name}");
            assert_eq!(pkg.content, original, "{name}");
        } else {
            result.unwrap();
            assert_eq!(pkg.content, case["expected"], "{name}");
            if name == "deps are alphabetized" {
                assert_eq!(pkg.content.to_string(), case["expected"].to_string());
            }
        }
    }
}
#[test]
fn update_dependencies() {
    check(
        include_str!("update-dependencies.json"),
        &[
            "dependencies",
            "devDependencies",
            "optionalDependencies",
            "peerDependencies",
        ],
    );
}
#[test]
fn update_scripts() {
    check(include_str!("update-scripts.json"), &["scripts"]);
}
// npm/package-json v8.0.0 lib/update-scripts.js validates Object.entries
// and copies enumerable keys, including those of non-object inputs.
#[test]
fn update_scripts_spreads_indexed_entries_before_validation() {
    let old = json!({"scripts":{"a":"old"}});
    for (input, expected) in [
        (json!(["one", "two"]), json!({"0":"one","1":"two"})),
        (json!("ab"), json!({"0":"a","1":"b"})),
        (json!([]), json!({})),
        (json!(42), json!({})),
        (json!(0), json!({"a":"old"})),
    ] {
        let mut pkg = PackageJson::from_content(old.clone()).unwrap();
        pkg.update(&json!({"scripts":input})).unwrap();
        assert_eq!(pkg.content["scripts"], expected);
    }
    let mut pkg = PackageJson::from_content(old.clone()).unwrap();
    let invalid = json!({"scripts":["one",false]});
    let error = pkg.update(&invalid).unwrap_err();
    assert!(error.starts_with("ESCRIPTSINVALID"));
    assert_eq!(pkg.content, old);
}

// npm/package-json v8.0.0 lib/index.js update applies specialized
// updates before ordinary fields. A full edit still runs the same steps.
#[test]
fn full_edits_keep_new_custom_fields_and_discard_removed_ones() {
    let mut pkg = PackageJson::from_content(json!({"removed":true})).unwrap();
    let edited = json!({
        "custom":{"nested":[1,2]},
        "dependencies":{"a":"1","b":"2"},
        "optionalDependencies":{"a":"3"}
    });
    pkg.replace(edited).unwrap();
    assert_eq!(pkg.content["custom"], json!({"nested":[1,2]}));
    assert_eq!(pkg.content["dependencies"], json!({"b":"2"}));
    assert!(pkg.content.get("removed").is_none());
    let before = pkg.content.clone();
    assert!(pkg.replace(json!({"workspaces":[]})).is_err());
    assert_eq!(pkg.content, before);
}

#[test]
fn update_workspaces() {
    check(include_str!("update-workspaces.json"), &["workspaces"]);
}
