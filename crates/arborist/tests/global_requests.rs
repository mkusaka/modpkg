//! Global requests from npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js.
use modpkg_arborist::{Arborist, Edge, Error};
use serde_json::{Value, json};
use std::{fs, path::Path};

#[test]
fn reject_global_workspaces() {
    let dir = tempfile::tempdir().unwrap();
    let workspaces = ["a", "b", "c"].map(String::from);
    let err = Arborist::new_global(dir.path(), &workspaces).unwrap_err();
    assert_eq!(err.message, "Cannot operate on workspaces in global mode");
}

fn package(dir: &Path, value: Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), value.to_string()).unwrap();
}

const SCOPED: &str = "@isaacs/testing-dev-optional-flags";

fn scoped() -> Value {
    json!({
        "name":SCOPED,"version":"1.0.0",
        "dependencies":{"wrappy":"^1.0.2","own-or":"^1.0.0"}
    })
}

fn once(version: &str) -> Value {
    json!({"name":"once","version":version,"dependencies":{"wrappy":"1"}})
}

fn registry(edge: &Edge) -> Result<Value, Error> {
    Ok(match edge.name.as_str() {
        SCOPED => scoped(),
        "once" => once("1.4.0"),
        "own-or" => json!({"name":"own-or","version":"1.0.0"}),
        "wrappy" => json!({"name":"wrappy","version":"1.0.2"}),
        other => panic!("unexpected registry request: {other}"),
    })
}

#[test]
fn update_global() {
    let dir = tempfile::tempdir().unwrap();
    let modules = dir.path().join("node_modules");
    let scope = modules.join(SCOPED);
    package(&scope, scoped());
    package(
        &scope.join("node_modules/own-or"),
        json!({"name":"own-or","version":"1.0.0"}),
    );
    package(
        &scope.join("node_modules/wrappy"),
        json!({"name":"wrappy","version":"1.0.0"}),
    );
    package(&modules.join("once"), once("1.3.1"));
    package(
        &modules.join("once/node_modules/wrappy"),
        json!({"name":"wrappy","version":"1.0.1"}),
    );
    let arb = Arborist::new_global(dir.path(), &[]).unwrap();
    for invalid in [
        "once@1.4.0",
        "once@next",
        "once@^1.0.0",
        "once@>=2.0.0",
        "once@2",
    ] {
        let result = arb.build_global_update(&[invalid.into()], registry);
        assert_eq!(result.unwrap_err().code, "EUPDATEARGS", "{invalid}");
    }
    // The missing and nested names do not select any top-level package.
    // Even so, the invalid wrappy under the scoped package must be repaired.
    for (name, once_version, wrappy_version) in [
        (Some("abbrev"), "1.3.1", "1.0.1"),
        (Some("wrappy"), "1.3.1", "1.0.1"),
        (Some("once"), "1.4.0", "1.0.1"),
        (None, "1.4.0", "1.0.2"),
    ] {
        let names: Vec<_> = name.into_iter().map(String::from).collect();
        let tree = arb.build_global_update(&names, registry).unwrap();
        assert_eq!(tree.inventory.iter().len(), 6, "{name:?}");
        for (location, version) in [
            (SCOPED.into(), "1.0.0"),
            (format!("{SCOPED}/node_modules/own-or"), "1.0.0"),
            (format!("{SCOPED}/node_modules/wrappy"), "1.0.2"),
            ("once".into(), once_version),
            ("once/node_modules/wrappy".into(), wrappy_version),
        ] {
            let path = format!("node_modules/{location}");
            let node = tree.inventory.get(&path).unwrap();
            assert_eq!(node.version.as_deref(), Some(version), "{name:?}: {path}");
        }
    }
}
