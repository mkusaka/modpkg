//! Graph projection of npm/cli workspaces/arborist/test/arborist/load-actual.js:52
//! at 7acc37758c66bd6c7fb04d80e21b61c2e886a71a (ISC). Manifest data comes from
//! test/fixtures/link-dep-nested. Expected edges come from the "loaded tree"
//! snapshot; preserve the unresolved dev dependency of the linked package.
#![cfg(unix)]

use modpkg_arborist::{shrinkwrap::LockfileEditor, Arborist, Flags};
use serde_json::{json, Value};
use std::{fs, os::unix::fs::symlink};

#[test]
fn nested_parent_link_reuses_the_physical_target() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/actual-nested-link.json")).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().join("link-dep-nested");
    for (location, pkg) in fixture["manifests"].as_object().unwrap() {
        let path = base.join(location);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    }
    fs::create_dir(base.join("node_modules")).unwrap();
    fs::create_dir(base.join("root/node_modules")).unwrap();
    symlink("../..", base.join("root/node_modules/bork")).unwrap();
    symlink("../once", base.join("node_modules/foo")).unwrap();
    symlink("../once", base.join("node_modules/once")).unwrap();

    let arb = Arborist::new(base.join("root"));
    let locations = [
        "..",
        "../node_modules/foo",
        "../node_modules/once",
        "../once",
        "../once/node_modules/wrappy",
    ];
    // A parent and two link slots grant no permission to read the target.
    let denied = arb.load_actual_with_external_packages(&base, &locations[..3]);
    assert_eq!(denied.unwrap_err().code, "EINVALIDLOCATION");

    let tree = arb
        .load_actual_with_external_packages(&base, &locations)
        .unwrap();
    // Full public lock snapshot from shrinkwrap.js:1367.
    let locks: Value =
        serde_json::from_str(include_str!("fixtures/shrinkwrap-links.json")).unwrap();
    let editor = LockfileEditor::load(&base.join("root")).unwrap();
    assert_eq!(
        editor.commit_actual(&tree).unwrap(),
        locks["link-dep-nested/root"]
    );
    let expected = fixture["expected"].as_object().unwrap();
    let flags = tree.calc_dep_flags(Flags::default());
    assert_eq!(tree.inventory.iter().len(), expected.len());
    for (location, snapshot) in expected {
        let node = tree.inventory.get(location).unwrap();
        assert!(node.errors.is_empty(), "{location}");
        assert_eq!(flags[location.as_str()], Flags::default(), "{location}");
        assert_eq!(node.name, snapshot["name"], "{location}");
        assert_eq!(node.package_name(), snapshot["packageName"], "{location}");
        assert_eq!(
            node.target.as_deref(),
            snapshot["target"].as_str(),
            "{location}"
        );
        assert_eq!(
            node.version.as_deref(),
            snapshot["version"].as_str(),
            "{location}"
        );
        assert_eq!(json!(node.edges_in), snapshot["incoming"], "{location}");
        let mut edges = json!({});
        for (name, edge) in &node.edges_out {
            edges[name] = json!([edge.kind.as_str(), edge.raw_spec, edge.to]);
        }
        assert_eq!(edges, snapshot["edges"], "{location}");
    }
}
