//! Translated from @npmcli/package-json v8.0.0 test/index.js and test/normalize.js.
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};
use std::fs;
#[test]
fn missing_and_malformed() {
    let dir = tempfile::tempdir().unwrap();
    let load = || PackageJson::load(dir.path()).and_then(|mut pkg| pkg.normalize());
    let error = load().unwrap_err();
    assert!(error.contains("package.json") && error.contains("ENOENT"));
    fs::write(dir.path().join("package.json"), "this is not json").unwrap();
    assert!(load().unwrap_err().contains("EJSONPARSE"));
}
#[test]
fn load_or_create() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("package.json");
    PackageJson::load_or_create(dir.path())
        .unwrap()
        .save()
        .unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "{}\n");
    let text = r#"{"name":"test-package"}"#;
    fs::write(&path, text).unwrap();
    PackageJson::load_or_create(dir.path())
        .unwrap()
        .save()
        .unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    fs::write(&path, "{this is[not json!").unwrap();
    assert!(
        PackageJson::load_or_create(dir.path())
            .unwrap_err()
            .contains("Invalid package.json")
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "{this is[not json!");
}
#[test]
fn detached_manifest() {
    let mut pkg = PackageJson::default();
    assert!(pkg.filename.as_os_str().is_empty());
    assert!(
        pkg.update(&json!({}))
            .unwrap_err()
            .contains("Can not update without content")
    );
    let mut pkg = PackageJson::from_content(json!({"data":1})).unwrap();
    assert_eq!(pkg.content, json!({"data":1}));
    assert!(
        pkg.save()
            .unwrap_err()
            .to_string()
            .contains("No package.json to save to")
    );
    assert!(PackageJson::from_content(json!("not an object")).is_err());
}
#[test]
fn detached_bin_directory() {
    let mut pkg = PackageJson::from_content(
        json!({"name":"registry-test","version":"1.0.0","directories":{"bin":"./bin"}}),
    )
    .unwrap();
    pkg.normalize().unwrap();
    assert!(pkg.content.get("bin").is_none());
    assert_eq!(pkg.content["directories"]["bin"], "./bin");
}

#[test]
fn sort_on_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("package.json");
    let sorted = |input: &Value| {
        fs::write(&path, serde_json::to_string_pretty(input).unwrap()).unwrap();
        let mut pkg = PackageJson::load(dir.path()).unwrap();
        pkg.save_sorted().unwrap();
        assert_eq!(pkg.content.to_string(), input.to_string());
        PackageJson::load(dir.path()).unwrap().content
    };
    let all: Value =
        serde_json::from_str(include_str!("fixtures/all-fields-populated.json")).unwrap();
    let canonical = sorted(&all);
    assert_eq!(canonical, all);
    let mut reordered = all.clone();
    let name = reordered
        .as_object_mut()
        .unwrap()
        .shift_remove("name")
        .unwrap();
    reordered["name"] = name;
    assert_ne!(reordered.to_string(), canonical.to_string());
    assert_eq!(sorted(&reordered).to_string(), canonical.to_string());
    let mut extra = json!({"meow":true,"custom":null});
    extra
        .as_object_mut()
        .unwrap()
        .extend(reordered.as_object().unwrap().clone());
    let mut wanted = canonical;
    wanted["meow"] = true.into();
    wanted["custom"] = Value::Null;
    assert_eq!(sorted(&extra).to_string(), wanted.to_string());
    assert_eq!(sorted(&json!({})), json!({}));
}
