//! Translated @npmcli/package-json v8.0.0 test/normalize.js and test/fix.js.
use modpkg_package_json::PackageJson;
use serde_json::{Value, json};
use std::path::Path;

fn fixture(data: Value) -> PackageJson {
    let mut pkg = PackageJson::create(Path::new("."));
    pkg.content = data;
    pkg
}

fn normalize(data: Value) -> Value {
    let mut pkg = fixture(data);
    pkg.normalize().unwrap();
    pkg.content
}

#[test]
fn cleanup_bundle_dependencies() {
    for (input, expected) in [
        (json!({"bundledDependencies":[]}), json!([])),
        (json!({"bundleDependencies":["a"]}), json!(["a"])),
        (
            json!({"bundledDependencies":true,"dependencies":{"a":"1.2.3"}}),
            json!(["a"]),
        ),
        (
            json!({"bundleDependencies":true,"dependencies":{"a":"1.2.3"}}),
            json!(["a"]),
        ),
        (json!({"bundleDependencies":true}), json!([])),
        (
            json!({"bundleDependencies":false,"dependencies":{"a":"1.2.3"}}),
            json!([]),
        ),
        (
            json!({"bundleDependencies":{"a":"1.2.3"},"dependencies":{"a":"1.2.3"}}),
            json!(["a"]),
        ),
    ] {
        let result = normalize(input);
        assert_eq!(result["bundleDependencies"], expected);
        assert!(result.get("bundledDependencies").is_none());
    }
}

#[test]
fn cleanup_overrides() {
    let valid = json!({"overrides":{"foo":"1.0.0"}});
    assert_eq!(normalize(valid.clone()), valid);
    for bad in [
        json!({}),
        json!(null),
        json!("abc"),
        json!([]),
        json!(false),
    ] {
        assert_eq!(normalize(json!({"overrides":bad})), json!({}));
    }
}

#[test]
fn cleanup_scripts_funding_and_bins() {
    for (before, after) in [
        (json!({"scripts":1234}), json!({})),
        (
            json!({"scripts":{"foo":"bar","bar":["baz"],"baz":{"bar":{"foo":"barbaz"}}}}),
            json!({"scripts":{"foo":"bar"}}),
        ),
        (
            json!({"funding":"hello"}),
            json!({"funding":{"url":"hello"}}),
        ),
        (
            json!({"name":"x","bin":"y"}),
            json!({"name":"x","bin":{"x":"y"}}),
        ),
        (json!({"bin":"y"}), json!({})),
        (json!({"bin":1234}), json!({})),
        (json!({"bin":false}), json!({})),
        (
            json!({"bin":{"x":"y","y":1234,"z":{"a":"b"}}}),
            json!({"bin":{"x":"y"}}),
        ),
    ] {
        assert_eq!(normalize(before), after)
    }
}

#[test]
fn expand_bin_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let mut pkg = PackageJson::create(tmp.path());
    pkg.content = json!({"name":"bin-test","directories":{"bin":"./bin"}});
    std::fs::create_dir(tmp.path().join("bin")).unwrap();
    std::fs::write(
        tmp.path().join("bin/echo"),
        "#!/bin/sh\n\necho \"hello world\"",
    )
    .unwrap();
    pkg.normalize().unwrap();
    assert_eq!(pkg.content["bin"], json!({"echo":"bin/echo"}));
    pkg.content = json!({"directories":{"bin":"../"}});
    assert!(pkg.normalize().is_err());
}

#[test]
fn dedupe_optional_and_set_id() {
    assert_eq!(
        normalize(json!({"dependencies":{"a":"1"},"optionalDependencies":{"a":"2"}})),
        json!({"optionalDependencies":{"a":"2"}})
    );
    assert_eq!(
        normalize(json!({"dependencies":{"a":"1","b":"3"},"optionalDependencies":{"a":"2"}})),
        json!({"dependencies":{"b":"3"},"optionalDependencies":{"a":"2"}})
    );
    let mut pkg =
        fixture(json!({"name":"@npmcli/test","version":"1.0.0-sync","_integrity":"something"}));
    pkg.sync_normalize().unwrap();
    assert_eq!(pkg.content["_id"], "@npmcli/test@1.0.0-sync");
    assert_eq!(pkg.content["_integrity"], "something");
    pkg.normalize().unwrap();
    assert!(pkg.content.get("_integrity").is_none());
}

#[test]
fn fix_name_and_version() {
    for name in [
        "@npmcli/test-package/extra",
        ".@npmcli/test-package",
        "node_modules",
        "favicon.ico",
        "@npmcli%2ftest-package",
    ] {
        assert!(
            fixture(json!({"name":name}))
                .fix()
                .unwrap_err()
                .contains("Invalid name")
        );
    }
    assert!(
        fixture(json!({"name":["foo"]}))
            .fix()
            .unwrap_err()
            .contains("string")
    );
    for name in ["@npmcli/test-package ", "npmcli-test-package "] {
        let mut pkg = fixture(json!({"name":name,"version":"v1.0.0"}));
        pkg.fix().unwrap();
        assert_eq!(pkg.content["name"], name.trim());
        assert_eq!(pkg.content["version"], "1.0.0");
    }
}

#[test]
fn fix_repository_and_dependencies() {
    for repo in ["npm/cli", "https://github.com/npm/cli"] {
        let mut pkg = fixture(json!({"repository":repo}));
        pkg.fix().unwrap();
        assert_eq!(
            pkg.content["repository"],
            json!({"type":"git","url":"git+https://github.com/npm/cli.git"})
        );
    }
    for (before, after) in [
        (json!("npm@1.0.0"), json!({"npm":"1.0.0"})),
        (json!(["npm@1.0.0", true]), json!({"npm":"1.0.0"})),
        (
            json!({"npm":"github/npm"}),
            json!({"npm":"github:github/npm"}),
        ),
    ] {
        let mut pkg = fixture(json!({"dependencies":before}));
        pkg.fix().unwrap();
        assert_eq!(pkg.content["dependencies"], after);
    }
    for bad in [json!(false), json!({"npm":true})] {
        let mut pkg = fixture(json!({"dependencies":bad}));
        pkg.fix().unwrap();
        assert!(pkg.content.get("dependencies").is_none());
    }
}
