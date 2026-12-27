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

#[test]
fn prefer_workspace_version() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("foo")).unwrap();
    std::fs::write(
        tmp.path().join("foo/package.json"),
        r#"{"name":"foo","version":"1.0.0"}"#,
    )
    .unwrap();
    let manifest =
        json!({"name":"bar","version":"1.2.3","workspaces":["foo"],"dependencies":{"foo":"2.3.4"}});
    let ideal = modpkg_arborist::Arborist::new(tmp.path())
        .build_ideal_tree_at(manifest, None, &[], |_| panic!("expected workspace"))
        .unwrap();
    let edge = &ideal.inventory.get("").unwrap().edges_out["foo"];
    assert_eq!(edge.kind, EdgeType::Workspace);
    assert_eq!(edge.spec, "file:foo");
    assert!(ideal.edge_valid(edge));
}
