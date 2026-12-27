//! npm/cli workspaces/arborist/test/arborist/index.js configuration and lockfileString.
use modpkg_arborist::{Arborist, Edge, Error, InstallStrategy};
use serde_json::{json, Value};
use std::fs;

fn offline(edge: &Edge) -> Result<Value, Error> {
    panic!("unexpected registry request: {}", edge.name)
}

fn project(name: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let pkg = json!({"name":name,"version":"1.0.0"});
    fs::write(tmp.path().join("package.json"), pkg.to_string()).unwrap();
    tmp
}

#[test]
fn lockfile_version() {
    assert_eq!(Arborist::new(".").lockfile_version(), None);
    for n in [None, Some(1), Some(2), Some(3)] {
        let arb = Arborist::from_options(".", &json!({"lockfileVersion":n})).unwrap();
        assert_eq!(arb.lockfile_version(), n);
    }
    for (value, text) in [(json!(1.2), "1.2"), (json!("banana"), "banana")] {
        let opts = json!({"lockfileVersion":value});
        let err = Arborist::from_options(".", &opts).unwrap_err();
        assert_eq!(
            err.message,
            format!("Invalid lockfileVersion config: {text}")
        );
    }
}

#[test]
fn registry_host() {
    let default = "registry.npmjs.org";
    assert_eq!(Arborist::new(".").replace_registry_host(), default);
    for (host, expected) in [
        ("npmjs", default),
        ("registry.garbage.com", "registry.garbage.com"),
        ("always", "always"),
        ("never", "never"),
    ] {
        let opts = json!({"replaceRegistryHost":host});
        let arb = Arborist::from_options(".", &opts).unwrap();
        assert_eq!(arb.replace_registry_host(), expected);
    }
}

#[test]
fn install_strategies() {
    use InstallStrategy::{Hoisted, Shallow};
    for (opts, expected) in [
        (json!({"global":true}), Shallow),
        (json!({"global":false}), Hoisted),
        (json!({}), Hoisted),
        (json!({"installStrategy":"hoisted"}), Hoisted),
        (json!({"global":true,"installStrategy":"nested"}), Shallow),
    ] {
        let arb = Arborist::from_options(".", &opts).unwrap();
        assert_eq!(arb.install_strategy(), expected);
    }
}

#[test]
fn without_writing() {
    let dir = project("lockfile-string-test");
    let arb = Arborist::new(dir.path());
    let text = arb.lockfile_string(None, offline).unwrap();
    let lock: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(lock["name"], "lockfile-string-test");
    assert_eq!(lock["lockfileVersion"], 3);
    assert!(lock["packages"].is_object());
    assert!(!dir.path().join("package-lock.json").exists());
}

#[test]
fn reuse_ideal_tree() {
    let dir = project("lockfile-string-reuse");
    let arb = Arborist::new(dir.path());
    let file = dir.path().join("package.json");
    let pkg = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let tree = arb.build_ideal_tree_at(pkg, None, &[], offline).unwrap();
    fs::remove_file(file).unwrap();
    let text = arb.lockfile_string(Some(&tree), offline).unwrap();
    let lock: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(lock["name"], "lockfile-string-reuse");
}

#[test]
fn respects_version() {
    let dir = project("lockfile-string-version");
    let arb = Arborist::from_options(dir.path(), &json!({"lockfileVersion":2})).unwrap();
    let text = arb.lockfile_string(None, offline).unwrap();
    let lock: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(lock["lockfileVersion"], 2);
}

#[test]
fn preserves_existing_lock() {
    let fixtures = include_str!("fixtures/edit-package-json.json");
    let cases: Vec<Value> = serde_json::from_str(fixtures).unwrap();
    let ws = cases.iter().find(|c| c["id"] == "wsv").unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (member, pkg) in [
        ("", &ws["manifest"]),
        ("a", &ws["lock"]["packages"]["a"]),
        ("b", &ws["lock"]["packages"]["b"]),
    ] {
        fs::create_dir_all(root.join(member)).unwrap();
        let manifest = root.join(member).join("package.json");
        fs::write(manifest, pkg.to_string()).unwrap();
    }
    let before = ws["lock"].to_string();
    let path = root.join("package-lock.json");
    fs::write(&path, &before).unwrap();
    let text = Arborist::new(root).lockfile_string(None, offline).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), before);
    let lock: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(lock["name"], "workspace-simple");
}
