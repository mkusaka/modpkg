//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js (ISC).
//! Sibling packages are explicit caller permissions, never lockfile authority.
use modpkg_arborist::{Arborist, Tree};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn package(dir: &Path, pkg: Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    fs::write(dir.join("index.js"), "module.exports = 1").unwrap();
}

fn build(arb: &Arborist) -> Tree {
    arb.build_ideal_tree_from_disk(&[], |_| panic!("unexpected registry request"))
        .unwrap()
}

fn check(tree: &Tree, name: &str, target: Option<&str>) {
    let node = tree.inventory.get(&format!("node_modules/{name}")).unwrap();
    assert_eq!(node.target.as_deref(), target, "{name}");
}

#[test]
fn external_directory_follows_install_links() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    package(
        &root,
        json!({"name":"test-project","version":"1.0.0","dependencies":{"external-lib":"file:../external-lib"}}),
    );
    package(
        &tmp.path().join("external-lib"),
        json!({"name":"external-lib","version":"1.0.0"}),
    );
    for copy in [true, false] {
        let mut arb = Arborist::new(&root).with_install_links(copy);
        arb.authorize_directory("file:../external-lib").unwrap();
        let tree = build(&arb);
        check(&tree, "external-lib", (!copy).then_some("../external-lib"));
        let handoff = Arborist::new(&root).with_ideal_directories(Some(&tree));
        let (_, pkg) = handoff.local_package("file:../external-lib").unwrap();
        assert_eq!(pkg["name"], "external-lib");
    }
}

#[test]
fn mixed_internal_and_external_directories() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    package(
        &root,
        json!({"name":"mixed-test","version":"1.0.0","dependencies":{
            "internal-pkg":"file:./lib/internal-pkg","external-dep":"file:../external-dep"
        }}),
    );
    package(
        &root.join("lib/internal-pkg"),
        json!({"name":"internal-pkg","version":"1.0.0","dependencies":{"internal-shared":"file:../internal-shared"}}),
    );
    package(
        &root.join("lib/internal-shared"),
        json!({"name":"internal-shared","version":"1.0.0"}),
    );
    package(
        &tmp.path().join("external-dep"),
        json!({"name":"external-dep","version":"1.0.0"}),
    );
    let mut arb = Arborist::new(&root).with_install_links(true);
    arb.authorize_directory("file:../external-dep").unwrap();
    let tree = build(&arb);
    check(&tree, "internal-pkg", Some("lib/internal-pkg"));
    check(&tree, "internal-shared", Some("lib/internal-shared"));
    check(&tree, "external-dep", None);
}

#[test]
fn current_directory_and_parent_sibling_are_links() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    package(
        &root,
        json!({"name":"coverage-test","version":"1.0.0","dependencies":{
            "current-dir-dep":"file:./current-dir-dep","parent-dir-external":"file:../parent-dir-external"
        }}),
    );
    package(
        &root.join("current-dir-dep"),
        json!({"name":"current-dir-dep","version":"1.0.0"}),
    );
    package(
        &tmp.path().join("parent-dir-external"),
        json!({"name":"parent-dir-external","version":"1.0.0"}),
    );
    let mut arb = Arborist::new(&root).with_install_links(false);
    arb.authorize_directory("file:../parent-dir-external")
        .unwrap();
    let tree = build(&arb);
    check(&tree, "current-dir-dep", Some("current-dir-dep"));
    check(&tree, "parent-dir-external", Some("../parent-dir-external"));
    let node = tree.inventory.get("node_modules/current-dir-dep").unwrap();
    let target = root
        .join(node.target.as_ref().unwrap())
        .canonicalize()
        .unwrap();
    assert!(target.starts_with(root.canonicalize().unwrap()));
}

#[test]
fn transitive_external_copies_resolve_from_the_source() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("mainpkg");
    package(&root, json!({}));
    package(&tmp.path().join("a"), json!({"name":"a","main":"index.js"}));
    let b = tmp.path().join("b");
    package(
        &b,
        json!({"name":"b","main":"index.js","dependencies":{"a":"file:../a"}}),
    );
    let mut arb = Arborist::new(&root).with_install_links(true);
    let add = [format!("file:{}", b.display())];
    arb.authorize_directory(&add[0]).unwrap();
    let blocked = arb
        .build_ideal_tree_from_disk(&add, |_| panic!("unexpected registry request"))
        .unwrap_err();
    assert_eq!(blocked.code, "EINVALIDLOCATION");
    arb.authorize_directory("file:../a").unwrap();
    let tree = arb
        .build_ideal_tree_from_disk(&add, |_| panic!("unexpected registry request"))
        .unwrap();
    check(&tree, "a", None);
    check(&tree, "b", None);
    let a = tree.inventory.get("node_modules/a").unwrap();
    let b = tree.inventory.get("node_modules/b").unwrap();
    assert_eq!(a.package["resolved"], "file:../a");
    assert_eq!(b.package["resolved"], "file:../b");
    let edge = &b.edges_out["a"];
    assert!(tree.edge_valid(edge));
    assert_eq!(edge.to.as_ref(), Some(&a.location));
}

#[test]
fn sibling_permissions_are_exact_and_scoped_to_the_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    package(&root, json!({}));
    package(&tmp.path().join("good"), json!({"name":"good"}));
    package(&tmp.path().join("other"), json!({"name":"other"}));
    let mut arb = Arborist::new(&root);
    assert!(arb.local_package("file:../good").is_err());
    for spec in [
        "file:../good/../other",
        "file:../../good",
        "file:../node_modules",
    ] {
        assert!(arb.authorize_directory(spec).is_err());
    }
    arb.authorize_directory("file:../good").unwrap();
    assert!(arb.local_package("file:../good").is_ok());
    assert!(arb.local_package("file:../other").is_err());
    arb.path = tmp.path().join("other");
    assert!(arb.local_package("file:../good").is_err());
}

#[cfg(unix)]
#[test]
fn replacing_an_authorized_directory_with_a_link_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let source = tmp.path().join("source");
    let moved = tmp.path().join("moved");
    package(&root, json!({}));
    package(&source, json!({"name":"demo"}));
    let mut arb = Arborist::new(&root);
    arb.authorize_directory("file:../source").unwrap();
    fs::rename(&source, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &source).unwrap();
    assert!(arb.local_package("file:../source").is_err());
    assert!(arb.authorize_directory("file:../source").is_err());
}

// npm/cli 7acc3775 lib/shrinkwrap.js metaFromNode checks both the
// request name and the folder name. npm 11.21.3 buildIdealTree + commit.
#[test]
fn external_link_retains_a_package_name_different_from_the_folder() {
    for folder in ["lib", "source"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("project");
        let target = format!("../{folder}");
        let spec = format!("file:{target}");
        package(&root, json!({"name":"root","dependencies":{"lib":spec}}));
        package(
            &tmp.path().join(folder),
            json!({"name":"lib","version":"1.0.0"}),
        );
        let mut arb = Arborist::new(&root).with_install_links(false);
        arb.authorize_directory(&spec).unwrap();
        let tree = build(&arb);
        check(&tree, "lib", Some(&target));
        for lock in [tree.lockfile_v3().unwrap(), tree.hidden_lockfile().unwrap()] {
            let row = &lock["packages"][&target];
            let expected = (folder != "lib").then_some("lib");
            assert_eq!(row.get("name").and_then(Value::as_str), expected);
            assert_eq!(row["version"], "1.0.0");
        }
    }
}
