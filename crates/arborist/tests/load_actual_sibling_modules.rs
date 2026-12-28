//! npm/cli workspaces/arborist/test/arborist/load-actual.js:52.
//! Construct the sibling layout from fixtures/index.js under one tempdir.
use modpkg_arborist::{shrinkwrap::LockfileEditor, Arborist, Flags, Tree};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn package(dir: &Path, manifest: &Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
}

fn link(target: &Path, path: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, path).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target, path).unwrap();
}

fn check_flags(tree: &Tree) {
    for (location, flags) in tree.calc_dep_flags(Flags::default()) {
        if location.is_empty() {
            assert_eq!(flags, Flags::default());
        } else {
            assert!(flags.extraneous && flags.dev && flags.optional && flags.peer);
        }
    }
}

#[test]
fn symlinked_node_modules_example() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    for (dir, name) in [
        ("example", "example"),
        ("linked-node-modules/foo", "foo"),
        ("bar", "bar"),
    ] {
        package(&base.join(dir), &json!({"name":name,"version":"1.0.0"}));
    }
    let root = base.join("example");
    let shared = base.join("linked-node-modules");
    link(&base.join("bar"), &shared.join("bar"));
    link(&shared, &root.join("node_modules"));

    let arb = Arborist::new(&root);
    let denied = "EINVALIDLOCATION";
    assert_eq!(arb.load_actual().unwrap_err().code, denied);
    assert_eq!(arb.load_actual_for_diff().unwrap_err().code, denied);
    let modules = "../linked-node-modules";
    let foo = "../linked-node-modules/foo";
    let bar = "../bar";
    for subset in [[foo, bar], [modules, bar], [modules, foo]] {
        let err = arb.load_actual_with_external_packages(base, &subset);
        assert_eq!(err.unwrap_err().code, denied);
    }
    let tree = arb
        .load_actual_with_external_packages(base, &[modules, foo, bar])
        .unwrap();
    // Full public lock snapshot from shrinkwrap.js:1367.
    let locks: Value =
        serde_json::from_str(include_str!("fixtures/shrinkwrap-links.json")).unwrap();
    let editor = LockfileEditor::load(&root).unwrap();
    assert_eq!(
        editor.commit_actual(&tree).unwrap(),
        locks["symlinked-node-modules/example"]
    );
    assert_eq!(tree.inventory.iter().len(), 5);
    assert_eq!(tree.root().unwrap().name, "example");
    for (name, target) in [("foo", foo), ("bar", bar)] {
        let child = tree.link(&format!("node_modules/{name}")).unwrap();
        assert_eq!(child.target().location, target);
        assert_eq!(child.target().name, name);
        assert_eq!(child.resolved().unwrap(), format!("file:../{target}"));
    }
    for (_, node) in tree.inventory.iter() {
        assert_eq!(node.version.as_deref(), Some("1.0.0"));
        assert!(node.errors.is_empty());
        assert!(node.edges_out.is_empty() && node.edges_in.is_empty());
    }
    check_flags(&tree);
}

#[test]
fn other() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let root = base.join("other");
    fs::create_dir_all(root.join("node_modules")).unwrap();
    let fixture: Value = serde_json::from_str(include_str!("fixtures/load-actual.json")).unwrap();
    let glob = "node_modules/@scope/x/node_modules/glob";
    let mut locations = Vec::new();
    for (path, pkg) in fixture["root"]["manifests"].as_object().unwrap() {
        if Path::new(path).starts_with(glob) {
            package(&base.join("root").join(path), pkg);
            locations.push(format!("../root/{path}"));
        }
    }
    link(
        &base.join("root").join(glob),
        &root.join("node_modules/glob"),
    );
    let approved: Vec<_> = locations.iter().map(String::as_str).collect();
    let tree = Arborist::new(&root)
        .load_actual_with_external_packages(base, &approved)
        .unwrap();
    assert_eq!(tree.inventory.iter().len(), 9);
    assert_eq!(tree.root().unwrap().name, "other");
    assert_eq!(tree.root().unwrap().errors[0].code, "ENOENT");
    let child = tree.link("node_modules/glob").unwrap();
    assert_eq!(child.resolved().unwrap(), format!("file:../../root/{glob}"));
    assert_eq!(child.target().location, format!("../root/{glob}"));
    assert_eq!(child.version(), "4.0.5");
    assert!(child.node().edges_out.is_empty());
    assert_eq!(child.target().edges_out.len(), 4);
    let deps = format!("../root/{glob}/node_modules");
    let nested = format!("{deps}/minimatch");
    let subdeps = format!("{nested}/node_modules");
    for (from, name, version, parent) in [
        ("glob", "graceful-fs", "3.0.2", &deps),
        ("glob", "inherits", "2.0.1", &deps),
        ("glob", "minimatch", "1.0.0", &deps),
        ("glob", "once", "1.3.0", &deps),
        ("minimatch", "once", "1.3.0", &deps),
        ("minimatch", "lru-cache", "2.5.0", &subdeps),
        ("minimatch", "sigmund", "1.0.0", &subdeps),
    ] {
        let owner = if from == "glob" {
            child.target()
        } else {
            tree.inventory.get(&nested).unwrap()
        };
        let edge = &owner.edges_out[name];
        assert_eq!(edge.kind.as_str(), "prod");
        assert!(matches!(edge.raw_spec.as_str(), "" | "*"));
        assert_eq!(edge.to.as_ref().unwrap(), &format!("{parent}/{name}"));
        let node = tree.inventory.get(edge.to.as_deref().unwrap()).unwrap();
        assert_eq!(node.version.as_deref(), Some(version));
        assert_eq!(
            node.edges_out.len(),
            if name == "minimatch" { 3 } else { 0 }
        );
        assert_eq!(node.edges_in.len(), if name == "once" { 2 } else { 1 });
        let incoming = (owner.location.clone(), name.to_owned());
        assert!(node.edges_in.contains(&incoming));
    }
    check_flags(&tree);
}
