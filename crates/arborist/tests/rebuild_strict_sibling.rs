//! npm/cli workspaces/arborist/test/arborist/rebuild.js:624 (ISC).
#![cfg(unix)]

use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::json;
use std::{fs, os::unix::fs::symlink};

#[test]
fn strict_rebuild_checks_sibling_before_approved_registry_scripts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let allowed = root.join("node_modules/allowed");
    let local = tmp.path().join("local");
    fs::create_dir_all(&allowed).unwrap();
    fs::create_dir(&local).unwrap();
    let project = json!({
        "name":"project","dependencies":{"allowed":"1","local":"file:../local"}
    });
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    fs::write(
        allowed.join("package.json"),
        json!({"name":"allowed","version":"1.0.0","scripts":{"install":"echo ok > ran"}})
            .to_string(),
    )
    .unwrap();
    fs::write(
        local.join("package.json"),
        json!({"name":"local","version":"1.0.0","scripts":{"postinstall":"echo review > ran"}})
            .to_string(),
    )
    .unwrap();
    symlink("../../local", root.join("node_modules/local")).unwrap();
    // The native rebuild policy requires a lock identity as well as approval.
    let lock = json!({
        "name":"project","lockfileVersion":3,"packages":{
            "":project,
            "node_modules/allowed":{
                "version":"1.0.0",
                "resolved":"https://registry.npmjs.org/allowed/-/allowed-1.0.0.tgz",
                "integrity":"sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=="
            }
        }
    });
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let arb = Arborist::new(&root)
        .with_script_policy(json!({"allowed":true}))
        .with_rebuild_sibling(local.canonicalize().unwrap());
    let options = ReifyOptions {
        strict_allow_scripts: true,
        ..Default::default()
    };
    let error = arb.rebuild(options, &[]).unwrap_err();
    assert_eq!(error.code, "ESTRICTALLOWSCRIPTS");
    assert!(
        error.message.contains("postinstall: echo review > ran"),
        "{error}"
    );
    assert!(!error.message.contains("echo ok"), "{error}");
    assert!(!allowed.join("ran").exists());
    assert!(!local.join("ran").exists());

    // Prove the allowed task was executable and was blocked only by the
    // unreviewed sibling, not by an invalid lock or the fixture shell.
    arb.rebuild(options, &["allowed".to_owned()]).unwrap();
    assert!(allowed.join("ran").is_file());
    assert!(!local.join("ran").exists());
}
