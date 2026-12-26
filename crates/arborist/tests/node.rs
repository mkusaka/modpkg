// Translated from workspaces/arborist/test/node.js, dependency priority cases.
use modpkg_arborist::{EdgeType, Node};
use serde_json::{json, Value};

fn check(pkg: Value, kind: EdgeType) {
    let n = Node::new("", pkg).unwrap();
    assert_eq!(n.edges_out["foo"].kind, kind);
    assert_eq!(n.edges_out["foo"].spec, "1.x");
}

#[test]
fn prefer_prod_over_peer() {
    check(
        json!({"dependencies":{"foo":"1.x"},"peerDependencies":{"foo":">=1"}}),
        EdgeType::Prod,
    );
}

#[test]
fn prefer_dev_over_peer() {
    check(
        json!({"devDependencies":{"foo":"1.x"},"peerDependencies":{"foo":">=1"}}),
        EdgeType::Dev,
    );
}

#[test]
fn prefer_prod_over_dev() {
    // The upstream test title says prod but the assertion expects dev.
    check(
        json!({"devDependencies":{"foo":"1.x"},"dependencies":{"foo":">=1"}}),
        EdgeType::Dev,
    );
}

#[test]
fn if_in_all_three_use_dev() {
    check(
        json!({"devDependencies":{"foo":"1.x"},"dependencies":{"foo":"2"},"peerDependencies":{"foo":">=1"}}),
        EdgeType::Dev,
    );
}
