//! Ported from npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js
//! and test/place-dep.js. Fixture inputs from the pinned npm/cli revision.
use modpkg_arborist::{Arborist, Tree};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn fixture(scenario: &str) -> Tree {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/test-conflicted-optional-peer-dep");
    let read = |name: &str| {
        serde_json::from_slice::<Value>(&fs::read(base.join(name).join("package.json")).unwrap())
            .unwrap()
    };
    let registry = [
        "meta-peer",
        "meta-peer-optional",
        "has-peer",
        "has-peer-optional",
        "peer/1",
        "peer/2",
    ]
    .map(read);
    Arborist::build_ideal_tree(read(scenario), |edge| {
        Ok(registry
            .iter()
            .find(|pkg| {
                pkg["name"] == edge.name
                    && modpkg_node_semver::satisfies(pkg["version"].as_str().unwrap(), &edge.spec)
            })
            .unwrap()
            .clone())
    })
    .unwrap()
}

#[test]
fn nest_when_peer_optional_conflicts() {
    let tree = fixture("nest-peer-optional");
    let name = "@isaacs/test-conflicted-optional-peer-dep-peer";
    let required = "@isaacs/test-conflicted-optional-peer-dep-has-peer";
    let optional = "@isaacs/test-conflicted-optional-peer-dep-has-peer-optional";
    let meta = "@isaacs/test-conflicted-optional-peer-dep-meta-peer-optional";
    assert_eq!(tree.inventory.query("name", Some(name)).count(), 2);
    for (prefix, consumer, version) in [
        ("node_modules/".to_owned(), required, "1.0.0"),
        (
            format!("node_modules/{meta}/node_modules/"),
            optional,
            "2.0.0",
        ),
    ] {
        let host = tree.inventory.get(&format!("{prefix}{consumer}")).unwrap();
        let peer = tree.inventory.get(&format!("{prefix}{name}")).unwrap();
        assert_eq!(host.edges_out[name].to.as_ref(), Some(&peer.location));
        assert_eq!(peer.version.as_deref(), Some(version));
    }
    assert!(tree
        .inventory
        .get(&format!("node_modules/{optional}"))
        .is_none());
}

#[test]
fn omit_peer_optional_when_not_needed() {
    let tree = fixture("omit-peer-optional");
    assert_eq!(
        tree.inventory
            .query(
                "name",
                Some("@isaacs/test-conflicted-optional-peer-dep-peer")
            )
            .count(),
        0
    );
}

#[test]
fn nest_peer_set_of_non_root_dep() {
    let tree = Arborist::build_ideal_tree(json!({"dependencies":{"a":"1","k":"2"}}), |edge| {
        Ok(match edge.name.as_str() {
            "a" => json!({"name":"a","version":"1.0.0","dependencies":{"b":"1"}}),
            "b" => json!({"name":"b","version":"1.0.0","peerDependencies":{"y":"1"}}),
            "k" => json!({"name":"k","version":"2.0.0","dependencies":{"x":"2"}}),
            "x" => json!({"name":"x","version":"2.0.0","peerDependencies":{"y":"2"}}),
            "y" => json!({"name":"y","version":format!("{}.0.0",edge.spec)}),
            _ => panic!("unexpected dependency"),
        })
    })
    .unwrap();
    assert_eq!(
        tree.inventory
            .get("node_modules/y")
            .unwrap()
            .version
            .as_deref(),
        Some("1.0.0")
    );
    let x = tree.inventory.get("node_modules/k/node_modules/x").unwrap();
    assert_eq!(
        x.edges_out["y"].to.as_deref(),
        Some("node_modules/k/node_modules/y")
    );
}
