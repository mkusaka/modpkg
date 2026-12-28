//! Ports from npm/cli workspaces/arborist/test/arborist/reify.js (ISC).
//! Keep b under the project because local_package rejects external directories.
//! Directory shape, dependency placement and changes of install mode are real.
use modpkg_arborist::{Arborist, Error, Node};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn write(dir: &Path, pkg: Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    fs::write(dir.join("index.js"), "").unwrap();
}

fn project(dependency: bool, workspace: bool) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let mut root = json!({
        "name":"a","version":"1.0.0","main":"index.js","dependencies":{"b":"file:./b"}
    });
    let mut b = json!({"name":"b","version":"1.0.0","main":"index.js"});
    if dependency {
        b["dependencies"] = json!({"abbrev":"^1.0.0"});
    }
    if workspace {
        root["workspaces"] = json!(["./c"]);
        root["dependencies"]["c"] = "^1.0.0".into();
        write(
            &tmp.path().join("c"),
            json!({"name":"c","version":"1.0.0","main":"index.js"}),
        );
    }
    write(tmp.path(), root);
    write(&tmp.path().join("b"), b);
    tmp
}

fn extract(node: &Node, dest: &Path) -> Result<(), Error> {
    assert!(matches!(node.name.as_str(), "b" | "abbrev"));
    write(dest, node.package.clone());
    Ok(())
}

fn install(path: &Path, enabled: bool) {
    let arb = Arborist::new(path).with_install_links(enabled);
    let root = serde_json::from_slice(&fs::read(path.join("package.json")).unwrap()).unwrap();
    let lock = path.join("package-lock.json");
    let previous = lock.exists().then(|| arb.load_virtual().unwrap());
    let ideal = arb
        .build_ideal_tree_at(root, previous.as_ref(), &[], |edge| {
            assert_eq!(edge.name, "abbrev");
            assert_eq!(edge.spec, "^1.0.0");
            Ok(json!({
                "name":"abbrev","version":"1.1.1","integrity":"sha512-fixture",
                "resolved":"https://registry.example/abbrev"
            }))
        })
        .unwrap();
    let next = ideal.lockfile_v3().unwrap();
    arb.reify_incremental(ideal, Default::default(), extract)
        .unwrap();
    fs::write(lock, next.to_string()).unwrap();
    let b = path.join("node_modules/b");
    if enabled {
        assert!(b.symlink_metadata().unwrap().is_dir());
        assert_eq!(next["packages"]["node_modules/b"]["resolved"], "file:b");
        assert!(next["packages"].get("b").is_none());
    } else {
        assert!(b.is_symlink());
        assert_eq!(
            b.canonicalize().unwrap(),
            path.join("b").canonicalize().unwrap()
        );
        assert_eq!(next["packages"]["node_modules/b"]["link"], true);
    }
    assert!(path.join("b/index.js").is_file());
}

#[test]
fn install_links_packs_directory() {
    let tmp = project(false, false);
    install(tmp.path(), true);
}

#[test]
fn default_links_directory() {
    let tmp = project(false, false);
    install(tmp.path(), false);
}

#[test]
fn replaces_link_with_directory() {
    let tmp = project(false, false);
    install(tmp.path(), false);
    install(tmp.path(), true);
}

#[test]
fn replaces_directory_with_link() {
    let tmp = project(false, false);
    install(tmp.path(), true);
    install(tmp.path(), false);
}

#[test]
fn packs_with_dependencies() {
    let tmp = project(true, false);
    install(tmp.path(), true);
    assert!(tmp.path().join("node_modules/abbrev").is_dir());
}

#[test]
fn preserves_workspace_link() {
    let tmp = project(true, true);
    install(tmp.path(), true);
    assert!(tmp.path().join("node_modules/abbrev").is_dir());
    assert!(tmp.path().join("node_modules/c").is_symlink());
}

#[test]
fn rejects_redirected_directory_in_lock_before_extracting() {
    let tmp = project(false, false);
    let path = tmp.path();
    install(path, true);
    let file = path.join("package-lock.json");
    let mut lock: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    lock["packages"]["node_modules/b"]["resolved"] = "file:../other".into();
    fs::write(file, lock.to_string()).unwrap();
    let arb = Arborist::new(path).with_install_links(true);
    let err = arb
        .reify(|_, _| panic!("unexpected extract"))
        .err()
        .unwrap();
    assert_eq!(err.code, "EINVALIDLOCATION");
    assert!(path.join("node_modules/b/index.js").is_file());
}

#[test]
fn unrelated_bundle_markers_do_not_authorize_a_directory_copy() {
    let tmp = project(false, false);
    let path = tmp.path();
    install(path, true);
    let file = path.join("package-lock.json");
    let mut lock: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    lock["packages"]["node_modules/b"]["inBundle"] = true.into();
    for (name, code) in [("other", "EINVALIDLOCATION"), ("b", "EINVALIDBUNDLE")] {
        // Even a forged root declaration in the lock cannot replace the
        // package.json declaration used for the final graph check.
        lock["packages"][""]["bundleDependencies"] = json!([name]);
        fs::write(&file, lock.to_string()).unwrap();
        let arb = Arborist::new(path).with_install_links(true);
        let err = arb
            .reify(|_, _| panic!("unexpected extract"))
            .err()
            .unwrap();
        assert_eq!(err.code, code);
        assert!(path.join("node_modules/b/index.js").is_file());
    }
}
