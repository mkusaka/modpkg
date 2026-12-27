//! npm/cli 7acc37758c66bd6c7fb04d80e21b61c2e886a71a, workspaces/arborist.
//! lock.json retains the dependency fields from test/fixtures/carbonium's
//! v2 packages table. Registry manifests come independently from
//! test/fixtures/registry-mocks/content/**/*.min.json (latest tag, or
//! the latest 1.x tslib for tsutils). Only versions.json is an expectation,
//! transcribed from the TAP snapshot of test/arborist/build-ideal-tree.js.
use modpkg_arborist::{Arborist, Flags};
use serde_json::{json, Value};
use std::fs;

#[test]
fn carbonium_eslint_conflicts() {
    let dir = tempfile::tempdir().unwrap();
    let lock = include_str!("fixtures/carbonium/lock.json");
    let registry: Value =
        serde_json::from_str(include_str!("fixtures/carbonium/registry.json")).unwrap();
    let pkg = json!({
        "name":"carbonium",
        "version":"1.0.1",
        "devDependencies":{
            "@typescript-eslint/eslint-plugin":"^3.10.1",
            "@typescript-eslint/parser":"^3.10.1",
            "eslint":"^7"
        }
    });
    fs::write(dir.path().join("package.json"), pkg.to_string()).unwrap();
    fs::write(dir.path().join("package-lock.json"), lock).unwrap();

    let add = [
        "@typescript-eslint/eslint-plugin@4".into(),
        "@typescript-eslint/parser@4".into(),
    ];
    let tree = Arborist::new(dir.path())
        .build_ideal_tree_from_disk(&add, |edge| {
            let manifest = &registry[&edge.name];
            assert!(manifest.is_object(), "unexpected request: {edge:?}");
            assert_eq!(manifest["name"], edge.name);
            Ok(manifest.clone())
        })
        .unwrap();
    let expected: Value =
        serde_json::from_str(include_str!("fixtures/carbonium/versions.json")).unwrap();
    assert_eq!(expected.as_object().unwrap().len(), 145);
    assert_eq!(tree.inventory.iter().len(), 145);
    let flags = tree.calc_dep_flags(Flags::default());
    for (location, node) in tree.inventory.iter() {
        let is_peer = location == "node_modules/typescript";
        assert_eq!(flags[location].peer, is_peer, "{location}");
        assert_eq!(flags[location].dev, !location.is_empty(), "{location}");
        let version = node.version.as_deref().unwrap();
        assert_eq!(expected[location], version, "{location}");
        for edge in node.edges_out.values() {
            assert!(tree.edge_valid(edge), "invalid edge: {edge:?}");
        }
    }
    let root = tree.root().unwrap();
    let plugin_name = "@typescript-eslint/eslint-plugin";
    for name in [plugin_name, "@typescript-eslint/parser"] {
        assert_eq!(root.package["devDependencies"][name], "4");
    }
    assert_eq!(root.package["devDependencies"]["eslint"], "^7");
    let plugin = tree
        .inventory
        .get("node_modules/@typescript-eslint/eslint-plugin")
        .unwrap();
    let peer = &plugin.edges_out["@typescript-eslint/parser"];
    assert!(peer.peer());
    assert_eq!(peer.spec, "^4.0.0");
    assert_eq!(
        peer.to.as_deref(),
        Some("node_modules/@typescript-eslint/parser")
    );
}

#[test]
fn upgrading_a_plugin_keeps_other_consumers_peer_constraints() {
    let dir = tempfile::tempdir().unwrap();
    let mut lock: Value =
        serde_json::from_str(include_str!("fixtures/carbonium/lock.json")).unwrap();
    let registry: Value =
        serde_json::from_str(include_str!("fixtures/carbonium/registry.json")).unwrap();
    lock["packages"][""]["devDependencies"]["other"] = "1.0.0".into();
    lock["packages"]["node_modules/other"] = json!({
        "version":"1.0.0",
        "dev":true,
        "peerDependencies":{"@typescript-eslint/parser":"^3.0.0"}
    });
    let pkg = &lock["packages"][""];
    fs::write(dir.path().join("package.json"), pkg.to_string()).unwrap();
    fs::write(dir.path().join("package-lock.json"), lock.to_string()).unwrap();
    let add = [
        "@typescript-eslint/eslint-plugin@4".into(),
        "@typescript-eslint/parser@4".into(),
    ];
    let err = Arborist::new(dir.path())
        .build_ideal_tree_from_disk(&add, |edge| Ok(registry[&edge.name].clone()))
        .unwrap_err();
    assert_eq!(err.code, "ERESOLVE");
}
