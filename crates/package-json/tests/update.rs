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
#[test]
fn update_workspaces() {
    check(include_str!("update-workspaces.json"), &["workspaces"]);
}
