//! Deep peer conflicts in npm/cli workspaces/arborist/test/place-dep.js.
use modpkg_arborist::{Arborist, Placement, Shrinkwrap, Tree};
use serde_json::{json, Value};
use std::path::Path;

const A: &str = "node_modules/a";
const B: &str = "node_modules/b";
const C: &str = "node_modules/c";
const K: &str = "node_modules/k";
const V: &str = "node_modules/v";
const X: &str = "node_modules/x";
const Y: &str = "node_modules/y";

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn assert_graph(tree: &Tree, packages: Value) {
    let expected = graph(packages);
    assert_eq!(tree.inventory.iter().len(), expected.inventory.iter().len());
    for (location, node) in expected.inventory.iter() {
        let mut actual = tree.inventory.get(location).unwrap().clone();
        let mut wanted = node.clone();
        actual.edges_in.sort();
        wanted.edges_in.sort();
        assert_eq!(actual, wanted, "node {location}");
    }
}

fn snapshots() -> Value {
    serde_json::from_str(include_str!("fixtures/deep-peers.json")).unwrap()
}

fn source(transitive: bool) -> Value {
    let mut packages = if transitive {
        json!({
            "":{"dependencies":{"v":""}},
            (V):{
                "name":"v","version":"1.0.0","dependencies":{"a":"1","b":"2"},
                "peerDependencies":{"y":""}
            }
        })
    } else {
        json!({"":{"dependencies":{"a":"1","b":"2"}}})
    };
    packages[A] = json!({"name":"a","version":"1.0.0","peerDependencies":{"x":"1"}});
    packages[X] = json!({"name":"x","version":"1.0.0","peerDependencies":{"y":"1"}});
    packages[Y] = json!({"name":"y","version":"1.0.0"});
    packages
}

fn incoming(root: &Value) -> Value {
    json!({
        "":root,
        (B):{"name":"b","version":"2.0.0","peerDependencies":{"k":"2"}},
        (K):{"name":"k","version":"2.0.0","peerDependencies":{"y":"2"}},
        (Y):{"name":"y","version":"2.0.0"}
    })
}

// place-dep.js:1648 with recursive force and legacyPeerDeps registrations.
#[test]
fn project_rejects_deep_peer_conflict() {
    let mut packages = source(false);
    let mut tree = graph(packages.clone());
    let peers = incoming(&packages[""]);
    let group = graph(peers.clone());
    let entry = tree.root().unwrap().edges_out["b"].clone();
    let base = Path::new("/some/path");
    let mut errors = Vec::new();
    let error = tree
        .place_blocked_peer_set(&entry, &group, base, false, false, |request, value| {
            assert_eq!(request, &entry);
            errors.push(value);
        })
        .unwrap_err();
    assert_eq!(error.code, "ERESOLVE");
    assert_eq!(error.message, "could not resolve");
    assert_eq!(errors, [snapshots()["error"].clone()]);
    assert_graph(&tree, packages.clone());

    // The legacy registration reattaches the shared candidate without
    // children before the recursive force callback runs.
    let retry = graph(json!({"":packages[""], (B):peers[B]}));
    let (path, report) = tree
        .place_blocked_peer_set(&entry, &retry, base, true, false, |_, value| {
            panic!("unexpected diagnostic {value}")
        })
        .unwrap()
        .unwrap();
    assert_eq!(path, B);
    assert_eq!(report.placement, Placement::Ok);
    assert_eq!(report.own, Placement::Ok);
    packages[B] = peers[B].clone();
    assert_graph(&tree, packages.clone());
    let edge = tree.root().unwrap().edges_out["b"].clone();
    let skipped = tree
        .place_project_group(
            &edge,
            &retry,
            base,
            false,
            |_| panic!("unexpected owner"),
            |value| panic!("unexpected diagnostic {value}"),
        )
        .unwrap();
    assert!(skipped.is_empty());
    assert_graph(&tree, packages);
}

// place-dep.js:1682
#[test]
fn place_partial_chain_before_transitive_warning() {
    const LOCAL_B: &str = "node_modules/v/node_modules/b";
    const LOCAL_K: &str = "node_modules/v/node_modules/k";
    let mut packages = source(true);
    let mut tree = graph(packages.clone());
    let peers = incoming(&packages[V]);
    let group = graph(peers.clone());
    let entry = tree.inventory.get(V).unwrap().edges_out["b"].clone();
    let base = Path::new("/some/path");
    let mut warnings = Vec::new();
    let placements = tree
        .place_transitive_peer_conflict(&entry, &group, base, |peer, warning| {
            assert_eq!(peer.from, LOCAL_K);
            assert_eq!(peer.to.as_deref(), Some(Y));
            warnings.push(warning);
        })
        .unwrap();
    assert_eq!(placements.len(), 2);
    for ((slot, report), path) in placements.iter().zip([LOCAL_B, LOCAL_K]) {
        assert_eq!(slot, path);
        assert_eq!(report.placement, Placement::Conflict);
        assert_eq!(report.own, Placement::Ok);
        assert_eq!(report.conflicts.last().unwrap().edge.name, "y");
    }
    let mut expected = snapshots()["nested"].clone();
    expected[0][2]["dep"]["whileInstalling"]["path"] = json!(base.join(V));
    assert_eq!(json!(warnings), expected);
    packages[LOCAL_B] = peers[B].clone();
    packages[LOCAL_K] = peers[K].clone();
    assert_graph(&tree, packages);
}

fn revisit(key: &str, action: Placement, indirect: bool) {
    let mut packages = source(true);
    let peers = incoming(&packages[V]);
    let provider = packages[Y].clone();
    if action == Placement::Ok {
        packages.as_object_mut().unwrap().shift_remove(Y);
        let extra = if indirect {
            json!({"c":"2"})
        } else {
            json!({"y":""})
        };
        packages[B] = json!({
            "name":"b","version":"2.0.0","dependencies":{"k":"2"},"peerDependencies":extra
        });
        if indirect {
            packages[C] = json!({"name":"c","version":"2.0.0","peerDependencies":{"k":"2"}});
        }
    } else {
        packages[B] = peers[B].clone();
    }
    packages[K] = peers[K].clone();
    let mut tree = graph(packages.clone());
    let candidate = if action == Placement::Conflict {
        &peers[Y]
    } else {
        &provider
    };
    let group = graph(json!({"":packages[K], (Y):candidate}));
    let request = tree.inventory.get(K).unwrap().edges_out["y"].clone();
    let mut warnings = Vec::new();
    let base = Path::new("/some/path");
    let report = tree
        .revisit_peer_leaf(&request, &group, base, |edge, warning| {
            assert_eq!(edge.from, K);
            assert_eq!(edge.to.as_deref(), Some(Y));
            warnings.push(warning);
        })
        .unwrap();
    assert_eq!(report.placement, action);
    assert_eq!(report.own, action);
    let mut expected = snapshots()[key].clone();
    let path = json!(base.join(K));
    expected[0][2]["dep"]["whileInstalling"]["path"] = path.clone();
    if action == Placement::Conflict {
        expected[0][2]["peerConflict"]["peer"]["whileInstalling"]["path"] = path;
    }
    assert_eq!(json!(warnings), expected);
    packages[Y] = provider;
    assert_graph(&tree, packages);
    let peer = &tree.inventory.get(K).unwrap().edges_out["y"];
    assert_eq!(tree.edge_error(peer), Some("INVALID"));
}

// place-dep.js:1710
#[test]
fn revisit_deep_peer_conflict() {
    revisit("conflict", Placement::Conflict, false);
}

// place-dep.js:1733
#[test]
fn keep_existing_peer_override() {
    revisit("keep", Placement::Keep, false);
}

// place-dep.js:1756
#[test]
fn add_override_with_two_consumers() {
    revisit("indirect", Placement::Ok, true);
}

// place-dep.js:1780
#[test]
fn add_override_with_one_consumer() {
    revisit("direct", Placement::Ok, false);
}
