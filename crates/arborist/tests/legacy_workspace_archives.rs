//! Directory links with local archives in npm/cli shrinkwrap.js
//! #buildLegacyLockfile. The v1 version belongs to the requesting directory,
//! while the v2 package record uses the project-relative archive location.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::{json, Value};
use std::fs;

fn legacy(request: &str, pin: &str) -> Value {
    json!({
        "name":"app","version":"1.0.0","lockfileVersion":1,"requires":true,
        "dependencies":{
            "child":{"version":pin,"integrity":"sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="},
            "demo":{"version":"file:packages/demo","requires":{"child":request}}
        }
    })
}

#[test]
fn archive_versions_remain_relative_to_the_workspace() {
    for (request, path) in [
        (
            "file:vendor/child-1.0.0.tgz",
            "packages/demo/vendor/child-1.0.0.tgz",
        ),
        ("file:../../child-1.0.0.tgz", "child-1.0.0.tgz"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let member = root.join("packages/demo");
        fs::create_dir_all(member.join("vendor")).unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"name":"app","version":"1.0.0","workspaces":["packages/demo"]}"#,
        )
        .unwrap();
        let pkg = json!({"name":"demo","version":"1.0.0","dependencies":{"child":request}});
        fs::write(member.join("package.json"), pkg.to_string()).unwrap();
        // Frozen tree validation checks the path without extracting payloads.
        fs::write(root.join(path), "fixture").unwrap();
        let file = root.join("package-lock.json");
        let original = legacy(request, request);
        fs::write(&file, original.to_string()).unwrap();
        let arb = Arborist::new(root);
        let tree = arb.frozen_tree().unwrap();
        let two = tree.lockfile_with_version(Some(2)).unwrap();
        assert_eq!(two["dependencies"], original["dependencies"]);
        let child = &two["packages"]["node_modules/child"];
        assert_eq!(child["resolved"], format!("file:{path}"));
        assert_eq!(child["version"], "1.0.0");
        let pin = &original["dependencies"]["child"];
        assert_eq!(child["integrity"], pin["integrity"]);
        let member_deps = &two["packages"]["packages/demo"]["dependencies"];
        assert_eq!(member_deps["child"], request);
        fs::write(&file, two.to_string()).unwrap();
        let replay = arb.frozen_tree().unwrap();
        let one = replay.lockfile_with_version(Some(1)).unwrap();
        assert_eq!(one["dependencies"], original["dependencies"]);
    }
}

#[test]
fn different_archive_pin_cannot_be_rebased() {
    let lock = legacy("file:vendor/child-1.0.0.tgz", "file:other/child-1.0.0.tgz");
    assert_eq!(
        Shrinkwrap::from_json(lock).unwrap_err().code,
        "EINVALIDLOCK"
    );
}
