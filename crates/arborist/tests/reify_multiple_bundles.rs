//! npm/cli workspaces/arborist/test/arborist/reify.js, two-bundled-deps.
//! Keep the v2 package table (the redundant v1 dependency tree is omitted).
//! Peer manifests are reconstructed from the corresponding npm snapshot.
use modpkg_arborist::{Arborist, Flags, ReifyOptions};
use serde_json::{json, Value};
use std::{fs, path::Path};

const BUNDLE: &str = "node_modules/@isaacs/testing-bundledeps";
const TAP: &str = "node_modules/tap";

fn manifest(path: &Path, location: &str, record: &Value, peers: &Value) {
    let mut pkg = record.clone();
    let name = location.rsplit("node_modules/").next().unwrap();
    pkg["name"] = json!(name);
    if let Some(missing) = peers[location].as_object() {
        pkg.as_object_mut().unwrap().extend(missing.clone());
    }
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
}

#[test]
fn multiple_bundles_at_the_same_level() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let arb = Arborist::new(dir);
    let root = json!({
        "name":"two-bundled-deps","version":"1.0.0","license":"ISC",
        "dependencies":{"@isaacs/testing-bundledeps":"^1.0.0"},
        "devDependencies":{"tap":"^14.10.5"},
        "optionalDependencies":{"abbrev":"^1.1.1"}
    });
    let lock = include_str!("fixtures/two-bundled-deps.json");
    let input: Value = serde_json::from_str(lock).unwrap();
    let table = input["packages"].as_object().unwrap();
    let peers: Value =
        serde_json::from_str(include_str!("fixtures/two-bundled-deps-peers.json")).unwrap();
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    fs::write(dir.join("package-lock.json"), lock).unwrap();
    let old = arb.load_virtual().unwrap();
    let ideal = arb
        .build_ideal_tree_at(root, Some(&old), &[], |edge| {
            panic!("unexpected fetch of {}", edge.name)
        })
        .unwrap();
    let mut fetched = 0;
    let tree = arb
        .reify_tree(ideal, ReifyOptions::default(), |node, dest| {
            fetched += 1;
            assert_ne!(node.package["inBundle"], true);
            manifest(dest, &node.location, &node.package, &peers);
            if matches!(node.location.as_str(), TAP | BUNDLE) {
                let prefix = format!("{}/", node.location);
                for (location, record) in table {
                    if record["inBundle"] != true {
                        continue;
                    }
                    if let Some(relative) = location.strip_prefix(&prefix) {
                        manifest(&dest.join(relative), location, record, &peers);
                    }
                }
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(fetched, 292);
    assert_eq!(tree.inventory.iter().len(), 422);
    let flags = tree.calc_dep_flags(Flags::default());
    let mut members = 0;
    let mut edges = 0;
    for (loc, record) in table {
        let node = tree.inventory.get(loc).unwrap();
        assert_eq!(node.package["version"], record["version"], "{loc}");
        assert_eq!(node.package["resolved"], record["resolved"], "{loc}");
        assert_eq!(flags[loc.as_str()].dev, record["dev"] == true, "{loc}");
        assert_eq!(
            flags[loc.as_str()].optional,
            record["optional"] == true,
            "{loc}"
        );
        assert_eq!(tree.is_archive_member(node), record["inBundle"] == true);
        if tree.is_archive_member(node) {
            members += 1;
        }
        assert!(dir.join(loc).join("package.json").is_file());
        for (from, name) in &node.edges_in {
            let edge = &tree.inventory.get(from).unwrap().edges_out[name];
            assert_eq!(edge.to.as_ref(), Some(loc));
            assert!(tree.edge_valid(edge), "{from} -> {loc}");
            if edge.peer() {
                assert_eq!(peers[from]["peerDependencies"][name], edge.raw_spec);
            }
            edges += 1;
        }
    }
    assert_eq!(members, 129);
    assert_eq!(edges, 595);
}

#[test]
fn archive_peers_must_already_resolve_and_ci_does_not_repair_them() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let arb = Arborist::new(dir);
    let root = json!({"dependencies":{"owner":"1"}});
    let lock = json!({"lockfileVersion":2,"packages":{
        "":root,
        "node_modules/owner":{
            "version":"1.0.0","resolved":"https://registry.npmjs.org/owner/-/owner-1.0.0.tgz",
            "integrity":"sha512-fixture","dependencies":{"child":"*"},"bundleDependencies":["child"]
        },
        "node_modules/owner/node_modules/child":{"version":"1.0.0","inBundle":true}
    }});
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
    let extract = |node: &modpkg_arborist::Node, dest: &Path| {
        manifest(dest, &node.location, &node.package, &Value::Null);
        manifest(
            &dest.join("node_modules/child"),
            "node_modules/child",
            &json!({"version":"1.0.0","peerDependencies":{"missing":"*"}}),
            &Value::Null,
        );
        Ok(())
    };
    let error = arb.reify(extract).unwrap_err();
    assert_eq!(error.code, "EINVALIDPACKAGEDATA");
    let ideal = arb.load_virtual().unwrap();
    let error = arb
        .reify_tree(ideal, ReifyOptions::default(), extract)
        .unwrap_err();
    assert_eq!(error.code, "EINVALIDBUNDLE");
    assert!(!dir.join("node_modules").exists());
}
