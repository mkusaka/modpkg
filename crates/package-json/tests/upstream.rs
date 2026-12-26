//! Selected load/save/update cases from @npmcli/package-json/test.
use modpkg_package_json::PackageJson;
use serde_json::json;
use std::fs;

#[test]
fn load_update_save() {
    for (source, expected) in [
        (
            "{\"name\":\"foo\"}",
            "{\"name\":\"foo\",\"version\":\"1.0.0\"}",
        ),
        (
            "{\r\n\t\"name\": \"foo\"\r\n}\r\n",
            "{\r\n\t\"name\": \"foo\",\r\n\t\"version\": \"1.0.0\"\r\n}\r\n",
        ),
        (
            "{\n    \"name\": \"foo\"\n}",
            "{\n    \"name\": \"foo\",\n    \"version\": \"1.0.0\"\n}\n",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("package.json");
        fs::write(&file, source).unwrap();
        let mut pkg = PackageJson::load(dir.path()).unwrap();
        pkg.save().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), source);
        pkg.update(&json!({"version":"1.0.0"})).unwrap();
        pkg.save().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), expected);
    }
}

#[test]
fn invalid_existing_json_and_no_clobber() {
    let dir = tempfile::tempdir().unwrap();
    let mut manifest = PackageJson::create(dir.path());
    assert!(PackageJson::load(dir.path()).is_err());
    manifest.save().unwrap();
    assert!(PackageJson::create(dir.path()).save().is_err());
    fs::write(&manifest.filename, "{").unwrap();
    assert!(PackageJson::load(dir.path()).is_err());
    manifest.update(&json!({"name":"test"})).unwrap();
    assert!(manifest.save().is_err());
    assert_eq!(fs::read_to_string(&manifest.filename).unwrap(), "{");
}

#[test]
fn prune_duplicates_and_preserve_peer_dependency() {
    let dir = tempfile::tempdir().unwrap();
    let mut manifest = PackageJson::create(dir.path());
    manifest.update(&json!({"dependencies":{"abbrev":"^1.0.0","foo":"^1","bar":"^1.2.3"},"optionalDependencies":{"abbrev":"^1.0.0"},"peerDependencies":{"foo":"^1"}})).unwrap();
    assert_eq!(
        manifest.content["dependencies"].to_string(),
        r#"{"bar":"^1.2.3","foo":"^1"}"#
    );
    manifest
        .update(&json!({"dependencies":{},"peerDependencies":{"foo":"^2"}}))
        .unwrap();
    assert_eq!(manifest.content["dependencies"], json!({"foo":"^2"}));
}

#[test]
fn script_and_workspace_validation() {
    let dir = tempfile::tempdir().unwrap();
    let mut pkg = PackageJson::create(dir.path());
    for invalid in [
        json!({"scripts":{"test":true}}),
        json!({"workspaces":[]}),
        json!({"workspaces":[false]}),
    ] {
        assert!(pkg.update(&invalid).is_err());
        assert_eq!(pkg.content, json!({}));
    }
}
