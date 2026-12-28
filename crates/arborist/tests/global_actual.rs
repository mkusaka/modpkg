//! npm/cli workspaces/arborist/test/arborist/load-actual.js
use modpkg_arborist::Arborist;
use serde_json::json;
use std::{fs, path::Path};

fn package(path: &Path, name: &str, version: &str) {
    fs::create_dir_all(path).unwrap();
    fs::write(
        path.join("package.json"),
        json!({"name":name,"version":version}).to_string(),
    )
    .unwrap();
}

#[test]
fn global_space_with_links() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    package(&root.join("target"), "foo", "1.2.3");
    package(&root.join("node_modules/bar"), "bar", "2.3.4");
    let source = root.join("target");
    let dest = root.join("node_modules/foo");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&source, dest).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&source, dest).unwrap();
    let tree = Arborist::new(&root).load_global_actual(|_| true).unwrap();
    let file = format!("file:{}", source.display());
    assert_eq!(
        tree.root().unwrap().package,
        json!({"dependencies":{"foo":file,"bar":"*"}})
    );
    let edge = &tree.root().unwrap().edges_out["foo"];
    assert_eq!(tree.edge_error(edge), None);
    let mut other = edge.clone();
    other.spec = format!("file:{}", root.join("unrelated/target").display());
    other.raw_spec.clone_from(&other.spec);
    assert_eq!(tree.edge_error(&other), Some("INVALID"));
}

#[test]
fn global_filter_only_applies_to_top_level() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{").unwrap();
    package(&root.join("node_modules/@s/tool"), "@s/tool", "1.0.0");
    let parent = root.join("node_modules/semver");
    package(&parent, "semver", "7.0.0");
    package(&parent.join("node_modules/nested"), "nested", "1.0.0");
    let tree = Arborist::new(root)
        .load_global_actual(|name| name == "semver")
        .unwrap();
    let top = tree.root().unwrap();
    assert!(top.errors.is_empty());
    assert_eq!(top.package, json!({"dependencies":{"semver":"*"}}));
    assert_eq!(tree.inventory.iter().len(), 3);
    assert!(tree.inventory.get("node_modules/@s/tool").is_none());
    let child = "node_modules/semver/node_modules/nested";
    assert!(tree.inventory.get(child).is_some());
}
