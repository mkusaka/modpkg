//! Ports of npm/cli workspaces/arborist/test/place-dep.js:371,516.
use super::*;
use crate::{Arborist, Shrinkwrap};
use serde_json::{json, Value};

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn update_y(tree: &mut Tree) {
    let edge = tree.inventory.nodes["node_modules/x"].edges_out["y"].clone();
    let dep = tree.inventory.nodes["node_modules/y"].clone();
    // A non-update must leave the valid locked edge alone.
    assert_eq!(
        tree.place_dep(&edge, &dep).unwrap(),
        "node_modules/x/node_modules/y"
    );
    // Named updates enter placement even when the old edge is valid.
    let mut requests = Requests::default();
    let location = tree
        .place_dep_request(
            &edge,
            &dep,
            CanPlaceDep::default(),
            &mut requests,
            &[],
            InstallStrategy::Hoisted,
        )
        .unwrap();
    assert_eq!(location, "node_modules/y");
}

#[test]
fn keep_but_dedupe() {
    let mut tree = graph(json!({
        "":{"dependencies":{"x":"","y":"1","z":"file:z"}},
        "node_modules/y":{"version":"1.1.2"},
        "node_modules/x":{"version":"1.0.0","dependencies":{"y":"1.1"}},
        "node_modules/x/node_modules/y":{"version":"1.1.0"},
        "z":{"version":"1.2.3","dependencies":{"y":"1"}},
        "z/node_modules/y":{"version":"1.1.2"}
    }));
    update_y(&mut tree);
    let y = &tree.inventory.nodes["node_modules/y"];
    assert_eq!(y.version.as_deref(), Some("1.1.2"));
    for owner in ["node_modules/x", "z"] {
        let edge = &tree.inventory.nodes[owner].edges_out["y"];
        assert_eq!(edge.to.as_deref(), Some("node_modules/y"));
        assert!(tree.edge_valid(edge));
    }
    assert_eq!(y.edges_in.len(), 3);
    assert_eq!(tree.inventory.query("name", Some("y")).count(), 1);
}

#[test]
fn replace_higher_up_and_dedupe_descendants() {
    let mut tree = graph(json!({
        "":{"dependencies":{"a":"1","b":""}},
        "node_modules/a":{"version":"1.0.0"},
        "node_modules/b":{"version":"1.0.0","dependencies":{"c":"file:c","a":"1.1"}},
        "node_modules/b/c":{"version":"1.0.0","dependencies":{"a":"1.1.1"}},
        "node_modules/b/c/node_modules/a":{"version":"1.1.1"}
    }));
    let edge = tree.inventory.nodes["node_modules/b"].edges_out["a"].clone();
    let dep = Node::new("node_modules/a", json!({"version":"1.1.1"})).unwrap();
    assert_eq!(tree.place_dep(&edge, &dep).unwrap(), "node_modules/a");
    let copies: Vec<_> = tree
        .inventory
        .query("name", Some("a"))
        .map(|n| n.location.as_str())
        .collect();
    assert_eq!(copies, ["node_modules/a"]);
    let edge = &tree.inventory.nodes["node_modules/b/c"].edges_out["a"];
    assert_eq!(edge.to.as_deref(), Some("node_modules/a"));
    assert!(tree.edge_valid(edge));
}

#[test]
fn keep_private_pins_and_link_targets() {
    let mut tree = graph(json!({
        "":{"dependencies":{"x":"","y":"1"}},
        "node_modules/y":{"version":"1.1.2","resolved":"https://example.org/y.tgz"},
        "node_modules/x":{"version":"1.0.0","dependencies":{"y":"1.1"}},
        "node_modules/x/node_modules/y":{"version":"1.1.0"},
        "exact":{"dependencies":{"y":"1.1.0"}},
        "exact/node_modules/y":{"version":"1.1.0"},
        "pinned":{"dependencies":{"y":"1"}},
        "pinned/node_modules/y":{"version":"1.1.2","resolved":"https://example.org/other.tgz"},
        "linked":{"dependencies":{"y":"1"}},
        "linked/node_modules/y":{"version":"1.1.0"},
        "node_modules/alias":{"link":true,"resolved":"linked/node_modules/y"}
    }));
    update_y(&mut tree);
    assert!(tree
        .inventory
        .get("node_modules/x/node_modules/y")
        .is_none());
    for owner in ["exact", "pinned", "linked"] {
        let nested = format!("{owner}/node_modules/y");
        let edge = &tree.inventory.nodes[owner].edges_out["y"];
        assert_eq!(edge.to.as_deref(), Some(nested.as_str()));
        assert!(tree.edge_valid(edge));
    }
}
