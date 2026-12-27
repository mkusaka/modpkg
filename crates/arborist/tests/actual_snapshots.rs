//! npm/cli workspaces/arborist/test/arborist/load-actual.js (ISC).
//! Keep dependency fields from fixtures/{root,global-style/lib} and compare
//! locations, names and edges from tap-snapshots/test/arborist/load-actual.js.test.cjs.
use modpkg_arborist::{Arborist, Tree};
use serde_json::Value;
use std::{fs, path::Path, process::Command};

const ROOT: &str = include_str!("fixtures/load-actual-root.json");
const GLOBAL: &str = include_str!("fixtures/load-actual-global.json");

fn install(root: &Path, fixture: &str) {
    let data: Value = serde_json::from_str(fixture).unwrap();
    for (location, record) in data.as_object().unwrap() {
        let dir = root.join(location);
        fs::create_dir_all(&dir).unwrap();
        if let Some(pkg) = record.get("manifest") {
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
        }
    }
}

fn compare(tree: &Tree, fixture: &str) {
    let data: Value = serde_json::from_str(fixture).unwrap();
    let records = data.as_object().unwrap();
    assert_eq!(tree.inventory.iter().len(), records.len());
    let mut count = 0;
    for (location, record) in records {
        let node = tree.inventory.get(location).unwrap();
        assert!(node.errors.is_empty(), "{location}");
        assert_eq!(record["name"], node.name);
        assert_eq!(record["version"].as_str(), node.version.as_deref());
        let package = record["packageName"].as_str().unwrap_or(&node.name);
        assert_eq!(node.package_name(), package);
        let edges = record["edges"].as_object().unwrap();
        assert_eq!(node.edges_out.len(), edges.len(), "{location}");
        for (name, expected) in edges {
            let edge = &node.edges_out[name];
            let spec = if edge.spec.is_empty() {
                "*"
            } else {
                &edge.spec
            };
            assert_eq!(expected["spec"], spec, "{location} -> {name}");
            assert_eq!(expected["type"], edge.kind.as_str());
            assert_eq!(expected["to"].as_str(), edge.to.as_deref(), "{name}");
            assert_eq!(expected["error"].as_str(), tree.edge_error(edge), "{name}");
            if let Some(to) = &edge.to {
                let target = tree.inventory.get(to).unwrap();
                assert!(target.edges_in.contains(&(location.clone(), name.clone())));
                count += 1;
            }
        }
    }
    let incoming: usize = tree.inventory.iter().map(|(_, n)| n.edges_in.len()).sum();
    assert_eq!(count, incoming);
}

// Isolate cwd changes from other tests in this binary.
fn from_cwd(test: &str, outside: bool) {
    const CHILD: &str = "MODPKG_LOAD_ACTUAL_CWD";
    if std::env::var_os(CHILD).is_some() {
        let arb = if outside {
            Arborist::new("../root")
        } else {
            Arborist::default()
        };
        compare(&arb.load_actual().unwrap(), ROOT);
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    let sibling = temp.path().join("selflink");
    fs::create_dir(&sibling).unwrap();
    install(&root, ROOT);
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .current_dir(if outside { sibling } else { root })
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
}

#[test]
fn looking_outside_of_cwd() {
    from_cwd("looking_outside_of_cwd", true);
}

#[test]
fn cwd_is_default_root() {
    from_cwd("cwd_is_default_root", false);
}

#[test]
fn global_space() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    install(&root, GLOBAL);
    let tree = Arborist::new(root).load_global_actual(|_| true).unwrap();
    compare(&tree, GLOBAL);
}

#[test]
fn global_filtered() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    install(&root, GLOBAL);
    let tree = Arborist::new(root)
        .load_global_actual(|name| name == "semver")
        .unwrap();
    assert_eq!(tree.inventory.iter().len(), 1);
    let root = tree.root().unwrap();
    assert_eq!(root.name, "lib");
    assert!(root.edges_out.is_empty());
    assert!(root.edges_in.is_empty());
}

fn link_root(real: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(real, link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(real, link).unwrap();
}

#[test]
fn global_space_symlink() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let alias = tmp.path().join("lib-link");
    install(&root, GLOBAL);
    link_root(&root, &alias);
    let tree = Arborist::new(alias).load_global_actual(|_| true).unwrap();
    compare(&tree, GLOBAL);
}

// npm/cli workspaces/arborist/test/diff.js:201
#[test]
fn diff_follows_root_target() {
    for global in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("real");
        let alias = tmp.path().join("linked");
        let child = root.join("node_modules/child");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("package.json"), "{}").unwrap();
        link_root(&root, &alias);
        let ideal = Arborist::new(&root).load_actual().unwrap();
        fs::create_dir_all(&child).unwrap();
        fs::write(
            child.join("package.json"),
            r#"{"name":"child","version":"1.2.3"}"#,
        )
        .unwrap();
        let arb = Arborist::new(&alias);
        let actual = if global {
            arb.load_global_actual(|_| true).unwrap()
        } else {
            arb.load_actual().unwrap()
        };
        let diff = modpkg_arborist::FilteredDiff::calculate(&actual, &ideal, &[], &root).unwrap();
        assert_eq!(diff.removed, ["node_modules/child"], "global={global}");
        assert!(diff.added.is_empty());
        assert!(diff.changed.is_empty());
        assert!(diff.unchanged.is_empty());
    }
}
