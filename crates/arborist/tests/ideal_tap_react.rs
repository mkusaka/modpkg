//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js:210.
//! The complete v1 seed is test/fixtures/tap-react15-collision-legacy-sw.
//! Peer declarations, URLs and integrity values were taken independently
//! from registry-mocks/content/*.min.json for the locked versions.
use modpkg_arborist::{Arborist, Error, Flags};
use serde_json::{json, Value};
use std::fs;

#[test]
fn tap_react_legacy() {
    let dir = tempfile::tempdir().unwrap();
    let root = json!({
        "name":"tap-14.7-react-15-peerdep-collision",
        "version":"1.2.3",
        "dependencies":{"react":"15"},
        "devDependencies":{"tap":"unbundled"}
    });
    let lock = include_str!("fixtures/tap-react15-v1.json");
    let metadata = include_str!("fixtures/tap-react15-peer-metadata.json");
    let registry: Value = serde_json::from_str(metadata).unwrap();
    fs::write(dir.path().join("package.json"), root.to_string()).unwrap();
    fs::write(dir.path().join("package-lock.json"), lock).unwrap();
    let arb = Arborist::new(dir.path());
    let prior = arb.load_virtual().unwrap();
    let tree = arb
        .preview_ideal_tree(root, Some(&prior), &[], |edge| {
            let pkg = &registry[&edge.name];
            if pkg.is_null() {
                return Err(Error::new("ENOTCACHED", "no supplemental metadata"));
            }
            assert_eq!(pkg["version"], edge.spec);
            Ok(pkg.clone())
        })
        .unwrap();

    // npm retains all 385 placements, including the invalid peer providers.
    assert_eq!(prior.inventory.iter().len(), 386);
    assert_eq!(tree.inventory.iter().len(), 386);
    let flags = tree.calc_dep_flags(Flags::default());
    let mut errors = Vec::new();
    let mut peers = 0;
    for (location, old) in prior.inventory.iter() {
        let node = tree.inventory.get(location).unwrap();
        assert_eq!(node.version, old.version, "{location}");
        assert_eq!(node.package["resolved"], old.package["resolved"]);
        let dev = old.package["dev"] == true;
        assert_eq!(flags[location].dev, dev, "{location}");
        for edge in node.edges_out.values() {
            if edge.peer() {
                peers += 1;
            }
            if let Some(error) = tree.edge_error(edge) {
                errors.push((node.name.as_str(), edge.name.as_str(), error));
            }
        }
    }
    errors.sort_unstable();
    assert_eq!(peers, 11);
    assert_eq!(
        errors,
        [
            ("ink", "@types/react", "MISSING"),
            ("ink", "react", "INVALID"),
            ("react-reconciler", "react", "INVALID"),
            ("treport", "react", "INVALID"),
        ]
    );
    let react = tree.inventory.get("node_modules/react").unwrap();
    assert_eq!(react.version.as_deref(), Some("15.6.2"));
    let nested = tree
        .inventory
        .get("node_modules/tap/node_modules/react")
        .unwrap();
    assert_eq!(nested.version.as_deref(), Some("16.12.0"));
    assert!(!dir.path().join("node_modules").exists());
}

#[test]
fn mismatched_legacy_peer_source_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let root = json!({"name":"test","dependencies":{"consumer":"1"}});
    let lock = json!({"lockfileVersion":1,"requires":true,"dependencies":{
        "consumer":{"version":"1.0.0","integrity":"sha512-locked"}
    }});
    fs::write(dir.path().join("package.json"), root.to_string()).unwrap();
    fs::write(dir.path().join("package-lock.json"), lock.to_string()).unwrap();
    let arb = Arborist::new(dir.path());
    let prior = arb.load_virtual().unwrap();
    let mut requests = 0;
    let tree = arb
        .preview_ideal_tree(root, Some(&prior), &[], |_| {
            requests += 1;
            Ok(json!({
                "name":"consumer","version":"1.0.0","integrity":"sha512-other",
                "peerDependencies":{"unrelated":"1"}
            }))
        })
        .unwrap();
    assert_eq!(requests, 1);
    let node = tree.inventory.get("node_modules/consumer").unwrap();
    assert!(node.edges_out.is_empty());
}
