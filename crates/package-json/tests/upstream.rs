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

#[test]
fn load_and_edit_preserving_format() {
    for (input, expected) in [
        (
            r#"{"name":"@npmcli/test","version":"1.0.0"}"#,
            r#"{"name":"@npmcli/test","version":"1.0.1","description":"Lorem ipsum dolor"}"#,
        ),
        (
            "{\n        \"name\": \"@npmcli/test\",\n        \"version\": \"1.0.0\"\n}",
            "{\n        \"name\": \"@npmcli/test\",\n        \"version\": \"1.0.1\",\n        \"description\": \"Lorem ipsum dolor\"\n}\n",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("package.json");
        fs::write(&path, input).unwrap();
        let mut pkg = PackageJson::load(dir.path()).unwrap();
        assert_eq!(
            pkg.content,
            json!({"name":"@npmcli/test","version":"1.0.0"})
        );
        pkg.update(&json!({"version":"1.0.1","description":"Lorem ipsum dolor"}))
            .unwrap();
        pkg.save().unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
    }
}

#[test]
fn preserve_eof_and_save_reversions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("package.json");
    let unchanged = "{\n  \"name\": \"@npmcli/test\"\n}";
    fs::write(&path, unchanged).unwrap();
    PackageJson::load(dir.path()).unwrap().save().unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), unchanged);
    fs::write(&path, r#"{"name":"@npmcli/test","version":"1.0.0"}"#).unwrap();
    let mut pkg = PackageJson::load(dir.path()).unwrap();
    for version in ["2.0.0", "1.0.0"] {
        pkg.update(&json!({"version":version})).unwrap();
        pkg.save().unwrap();
        assert_eq!(
            PackageJson::load(dir.path()).unwrap().content,
            json!({"name":"@npmcli/test","version":version})
        );
    }
}
#[test]
fn create_with_and_without_data() {
    for (data, expected) in [
        (json!({}), "{}\n"),
        (
            json!({"name":"create-test"}),
            "{\n  \"name\": \"create-test\"\n}\n",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut pkg = PackageJson::create(dir.path());
        if data.get("name").is_some() {
            pkg.update(&data).unwrap();
        }
        pkg.save().unwrap();
        assert_eq!(fs::read_to_string(&pkg.filename).unwrap(), expected);
    }
}

#[test]
fn update_long_manifest() {
    // Inputs and saved bytes from npm/package-json v8.0.0 test/index.js
    // and tap-snapshots/test/index.js.test.cjs. Restore JSON quote escapes
    // in preversion that the TAP path normalizer converted to slashes.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("package.json");
    fs::write(&path, include_str!("fixtures/long.json")).unwrap();
    let mut pkg = PackageJson::load(dir.path()).unwrap();
    let mut changes = json!({
        "dependencies":pkg.content["dependencies"],
        "optionalDependencies":{"ntl":"^5.1.0"},
        "devDependencies":pkg.content["devDependencies"],
        "scripts":pkg.content["scripts"],
        "workspaces":pkg.content["workspaces"]
    });
    changes["dependencies"]["ntl"] = "^5.1.0".into();
    changes["devDependencies"]["tap"] = "^32.0.0".into();
    changes["scripts"]["new-script"] = "touch something".into();
    changes["workspaces"]
        .as_array_mut()
        .unwrap()
        .push(json!("./new-workspace"));
    pkg.update(&changes).unwrap();
    pkg.save().unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        include_str!("fixtures/first.json")
    );
    let mut scripts = pkg.content["scripts"].clone();
    scripts["new-foo"] = "touch foo".into();
    pkg.update(&json!({"scripts":scripts})).unwrap();
    pkg.save().unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        include_str!("fixtures/second.json")
    );
}

#[test]
fn from_content_object_and_string() {
    let dir = tempfile::tempdir().unwrap();
    let mut pkg = PackageJson::create(dir.path());
    let data = json!({"name":"@npmcli/test","version":"1.0.0-fromContent"});
    pkg.replace(data.clone()).unwrap();
    assert_eq!(pkg.content, data);
    assert!(pkg.replace(json!("a string")).is_err());
    assert_eq!(pkg.content, data);
}
