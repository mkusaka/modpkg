//! Ports from npm/cli workspaces/arborist/test/arborist/rebuild.js.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::fs;

fn fixture(mut manifest: Value) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("node_modules/dep");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        temp.path().join("package.json"),
        r#"{"name":"project","dependencies":{"dep":"1"}}"#,
    )
    .unwrap();
    manifest["name"] = json!("dep");
    manifest["version"] = json!("1.0.0");
    fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    temp
}

fn strict() -> ReifyOptions {
    ReifyOptions {
        strict_allow_scripts: true,
        ..Default::default()
    }
}

#[test]
fn synthetic_node_gyp_install_needs_review() {
    let temp = fixture(json!({}));
    fs::write(temp.path().join("node_modules/dep/binding.gyp"), "{}").unwrap();
    let arb = Arborist::new(temp.path());
    let err = arb.rebuild(strict(), &[]).unwrap_err();
    assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
    assert!(err
        .message
        .contains("dep@1.0.0 (install: node-gyp rebuild)"));
    let report = arb.rebuild(Default::default(), &[]).unwrap();
    assert!(report.scripts_run.is_empty());
    assert_eq!(report.unreviewed, ["node_modules/dep"]);
}

#[test]
fn prepare_only_registry_dependency_needs_no_review() {
    let temp = fixture(json!({"scripts":{"prepare":"echo unused > marker"}}));
    let report = Arborist::new(temp.path()).rebuild(strict(), &[]).unwrap();
    assert!(report.scripts_run.is_empty());
    assert!(!temp.path().join("node_modules/dep/marker").exists());
}

#[test]
fn strict_rebuild_preserves_bin_links() {
    let temp = fixture(json!({"bin":{"dep":"cli.js"}}));
    fs::write(
        temp.path().join("node_modules/dep/cli.js"),
        "module.exports = true\n",
    )
    .unwrap();
    Arborist::new(temp.path()).rebuild(strict(), &[]).unwrap();
    assert!(temp.path().join("node_modules/.bin/dep").is_file());
}
