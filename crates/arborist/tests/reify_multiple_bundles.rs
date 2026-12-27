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

// The two-bundled-deps fixture contains the same tap@14.10.5 tarball.
// Supply that archive directly, without contacting a registry, and retain
// the original v1 graph from tap-react15-collision-legacy-sw.js.
#[test]
fn update_bundler_without_updating_all_dependencies() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let arb = Arborist::new(dir);
    let mut root = json!({
        "name":"tap-14.7-react-15-peerdep-collision","version":"1.2.3",
        "dependencies":{"react":"15"},"devDependencies":{"tap":"unbundled"}
    });
    let lock = include_str!("fixtures/tap-react15-collision-legacy-sw.json");
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    fs::write(dir.join("package-lock.json"), lock).unwrap();
    let old = arb.load_virtual().unwrap();
    root["devDependencies"]["tap"] = json!("^14.10.5");
    fs::write(dir.join("package.json"), root.to_string()).unwrap();

    let lock = include_str!("fixtures/two-bundled-deps.json");
    let input: Value = serde_json::from_str(lock).unwrap();
    let table = input["packages"].as_object().unwrap();
    let mut peers: Value =
        serde_json::from_str(include_str!("fixtures/two-bundled-deps-peers.json")).unwrap();
    peers["node_modules/ts-node"] = json!({"peerDependencies":{"typescript":">=2.0"}});
    let extract = |node: &modpkg_arborist::Node, dest: &Path| {
        manifest(dest, &node.location, &node.package, &peers);
        if node.location == TAP {
            fs::create_dir_all(dest.join("bin")).unwrap();
            fs::write(dest.join("bin/run.js"), "#!/usr/bin/env node\n").unwrap();
            for (location, record) in table {
                if let Some(relative) = location.strip_prefix("node_modules/tap/") {
                    manifest(&dest.join(relative), location, record, &peers);
                }
            }
        }
        Ok(())
    };
    let ideal = arb
        .build_ideal_tree_with_bundles(
            root,
            Some(&old),
            &["tap".into()],
            |edge| {
                if edge.name != "tap" {
                    // The remaining archives are available only at their
                    // original pins. No packument can resolve a new request.
                    return Err(modpkg_arborist::Error::new("ENOTCACHED", &edge.name));
                }
                let mut tap = table[TAP].clone();
                tap["name"] = json!("tap");
                tap["bin"] = json!({"tap":"bin/run.js"});
                Ok(tap)
            },
            extract,
        )
        .unwrap();
    let updated = ideal.lockfile_v3().unwrap();
    let fsevents = &updated["packages"]["node_modules/fsevents"];
    assert_eq!(fsevents["dev"], true);
    assert_eq!(fsevents["optional"], true);
    fs::write(dir.join("package-lock.json"), updated.to_string()).unwrap();
    let options = ReifyOptions {
        omit: Flags {
            optional: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let tree = arb.reify_tree(ideal, options, extract).unwrap();
    let bin = dir.join("node_modules/.bin/tap");
    #[cfg(windows)]
    assert!(bin.with_extension("cmd").is_file());
    #[cfg(not(windows))]
    assert!(bin.is_symlink());
    let saved: Value =
        serde_json::from_slice(&fs::read(dir.join("package-lock.json")).unwrap()).unwrap();
    assert_eq!(saved["packages"]["node_modules/fsevents"], *fsevents);
    assert!(tree.inventory.get("node_modules/fsevents").is_none());
    assert_eq!(tree.inventory.iter().len(), 420);
    let mut edges = 0;
    let mut members = 0;
    for (loc, node) in tree.inventory.iter() {
        let reference = if loc == TAP || tree.is_archive_member(node) {
            &table[loc]
        } else {
            &old.inventory.get(loc).unwrap().package
        };
        assert_eq!(node.package["version"], reference["version"], "{loc}");
        assert_eq!(node.package["resolved"], reference["resolved"], "{loc}");
        if tree.is_archive_member(node) {
            members += 1;
        }
        for edge in node.edges_out.values() {
            if let Some(target) = &edge.to {
                assert!(tree.edge_valid(edge), "{loc} -> {target}");
                if edge.peer() {
                    assert_eq!(peers[loc]["peerDependencies"][&edge.name], edge.spec);
                }
                edges += 1;
            } else {
                assert!(edge.optional());
            }
        }
    }
    assert_eq!(members, 127);
    assert_eq!(edges, 600);
    assert_eq!(tree.bundled_locations().len(), 128);
    let ink = tree
        .inventory
        .get("node_modules/tap/node_modules/ink")
        .unwrap();
    assert_eq!(
        ink.edges_out["react"].to.as_deref(),
        Some("node_modules/tap/node_modules/react")
    );
}

#[test]
fn legacy_peer_deps_does_not_attach_payload_peers() {
    for legacy in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let arb = Arborist::new(dir).with_legacy_peer_deps(legacy);
        let lock = include_str!("fixtures/once-outdated.json");
        fs::write(dir.join("package-lock.json"), lock).unwrap();
        fs::write(
            dir.join("package.json"),
            r#"{"dependencies":{"once":"^1.3.1"}}"#,
        )
        .unwrap();
        let ideal = arb.load_virtual().unwrap();
        let peers = json!({"node_modules/once":{"peerDependencies":{"absent":"^1"}}});
        let result = arb.reify_tree(ideal, ReifyOptions::default(), |node, dest| {
            manifest(dest, &node.location, &node.package, &peers);
            Ok(())
        });
        if legacy {
            let tree = result.unwrap();
            let once = tree.inventory.get("node_modules/once").unwrap();
            assert!(!once.edges_out.contains_key("absent"));
        } else {
            assert_eq!(result.unwrap_err().code, "EINVALIDPACKAGEDATA");
        }
    }
}
