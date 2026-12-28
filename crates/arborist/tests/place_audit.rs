//! npm/cli workspaces/arborist/test/place-dep.js, runTest at lines 487-506.
use modpkg_arborist::{Arborist, Node, Placement, Shrinkwrap, Tree};
use serde_json::{json, Value};

const SLOT: &str = "node_modules/a";

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn project(version: &str) -> Tree {
    graph(json!({
        "":{"name":"project","version":"1.0.0","dependencies":{"a":"^1.0.0"}},
        "node_modules/a":{"name":"a","version":version}
    }))
}

fn vulnerable(node: &Node) -> bool {
    node.name == "a" && node.version.as_deref() == Some("1.2.0")
}

#[test]
fn audit_replaces_vulnerable_dependency_with_older_safe_version() {
    let mut tree = project("1.2.0");
    let group = project("1.1.0");
    let edge = tree.root().unwrap().edges_out["a"].clone();
    let root = tree.root().unwrap().clone();
    let mut expected = tree.inventory.get(SLOT).unwrap().clone();
    expected.version = Some("1.1.0".into());
    expected.package["version"] = "1.1.0".into();

    let report = tree.place_audit_leaf(&edge, &group, vulnerable).unwrap();
    assert_eq!(report.placement, Placement::Replace);
    assert_eq!(report.own, Placement::Replace);
    assert!(report.conflicts.is_empty());
    assert_eq!(tree.root().unwrap(), &root);
    assert_eq!(tree.inventory.iter().len(), 2);
    assert_eq!(tree.inventory.get(SLOT).unwrap(), &expected);
    assert!(tree.edge_valid(&edge));
}

#[test]
fn audit_preserves_all_surviving_consumers() {
    for (range, action, version) in [
        ("^1.1.0", Placement::Replace, "1.1.0"),
        ("^1.2.0", Placement::Keep, "1.2.0"),
    ] {
        let mut tree = graph(json!({
            "":{"dependencies":{"a":"^1.0.0","b":"1"}},
            "node_modules/a":{"version":"1.2.0"},
            "node_modules/b":{"version":"1.0.0","dependencies":{"a":range}}
        }));
        let edge = tree.root().unwrap().edges_out["a"].clone();
        let other = tree.inventory.get("node_modules/b").unwrap().clone();
        let group = project("1.1.0");
        let report = tree.place_audit_leaf(&edge, &group, vulnerable).unwrap();
        assert_eq!(report.placement, action);
        assert_eq!(tree.inventory.get("node_modules/b").unwrap(), &other);
        let provider = tree.inventory.get(SLOT).unwrap();
        assert_eq!(provider.version.as_deref(), Some(version));
        assert_eq!(provider.edges_in.len(), 2);
        assert!(tree.edge_valid(&edge));
        assert!(tree.edge_valid(&other.edges_out["a"]));
    }
}

#[test]
fn audit_requires_a_live_edge_and_an_eligible_candidate() {
    let mut tree = project("1.2.0");
    let group = project("1.1.0");
    let mut edge = tree.root().unwrap().edges_out["a"].clone();
    let before = tree.inventory.get(SLOT).unwrap().clone();
    for affected in [false, true] {
        let report = tree.place_audit_leaf(&edge, &group, |_| affected).unwrap();
        assert_eq!(report.placement, Placement::Keep);
    }
    let other = graph(json!({
        "":{"dependencies":{"a":"2"}},
        "node_modules/a":{"version":"2.0.0"}
    }));
    assert!(tree.place_audit_leaf(&edge, &other, vulnerable).is_err());
    edge.spec = "*".into();
    assert!(tree.place_audit_leaf(&edge, &group, vulnerable).is_err());
    assert_eq!(tree.inventory.get(SLOT).unwrap(), &before);
}
