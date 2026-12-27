//! npm/cli workspaces/arborist/test/arborist/load-virtual.js:30,60.
//! Compare the location, version, registry identity and resolution projection
//! of both install-types TAP snapshots. File targets are checked separately.
use modpkg_arborist::{Arborist, Tree};
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn fixture(path: &Path) {
    let target = path.join("abbrev-link-target");
    fs::create_dir_all(&target).unwrap();
    fs::write(
        path.join("package.json"),
        include_str!("fixtures/install-types/manifest.json"),
    )
    .unwrap();
    fs::write(
        path.join("package-lock.json"),
        include_str!("fixtures/install-types/lock.json"),
    )
    .unwrap();
    fs::write(
        target.join("package.json"),
        include_str!("fixtures/install-types/target.json"),
    )
    .unwrap();
}

fn check(tree: &Tree) {
    let text = include_str!("fixtures/install-types/expected.json");
    let expected: Value = serde_json::from_str(text).unwrap();
    let records = expected.as_object().unwrap();
    assert_eq!(records.len(), 34);
    assert_eq!(tree.inventory.iter().len(), records.len());
    for (loc, meta) in records {
        let node = tree.inventory.get(loc).unwrap();
        assert_eq!(node.version.as_deref(), meta["version"].as_str(), "{loc}");
        if let Some(name) = meta["packageName"].as_str() {
            assert_eq!(node.package_name(), name, "{loc}");
        }
        if let Some(url) = meta.get("resolved") {
            assert_eq!(node.package["resolved"], *url, "{loc}");
        }
    }
    for (name, target, resolved) in [
        (
            "symlink",
            "abbrev-link-target",
            "file:../abbrev-link-target",
        ),
        ("symlink-in-tree", "node_modules/abbrev", "file:abbrev"),
    ] {
        let loc = format!("node_modules/{name}");
        let link = tree.link(&loc).unwrap();
        assert_eq!(link.target().location, target);
        assert_eq!(link.resolved().as_deref(), Some(resolved));
    }
    let root = tree.root().unwrap();
    assert_eq!(root.edges_out.len(), 10);
    for (name, edge) in &root.edges_out {
        let to = format!("node_modules/{name}");
        assert_eq!(edge.to.as_deref(), Some(to.as_str()));
    }
}

#[test]
fn load_fixture() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("install-types");
    fixture(&dir);
    let arb = Arborist::new(&dir);
    let mut slot = None;
    let tree = arb.load_virtual_cached(&mut slot).unwrap();
    check(tree);
    let identity = std::ptr::from_ref(tree);
    assert!(arb.load_virtual_for_install().is_err());
    fs::remove_file(dir.join("package-lock.json")).unwrap();
    let reused = arb.load_virtual_cached(&mut slot).unwrap();
    assert_eq!(identity, std::ptr::from_ref(reused));
    check(reused);
}

#[test]
fn load_from_cwd() {
    const CHILD: &str = "MODPKG_VIRTUAL_CWD_CHILD";
    if std::env::var_os(CHILD).is_some() {
        check(&Arborist::new(".").load_virtual().unwrap());
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("install-types");
    fixture(&dir);
    let out = Command::new(std::env::current_exe().unwrap())
        .current_dir(dir)
        .env(CHILD, "1")
        .args(["--exact", "load_from_cwd"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("1 passed"));
}
