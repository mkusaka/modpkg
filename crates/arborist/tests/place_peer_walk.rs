//! Peer conflicts and replacements in npm/cli workspaces/arborist/test/place-dep.js.
use modpkg_arborist::{Arborist, Placement, Shrinkwrap, Tree};
use serde_json::{json, Value};
use std::path::Path;

const A: &str = "node_modules/a";
const B: &str = "node_modules/b";
const C: &str = "node_modules/c";
const D: &str = "node_modules/d";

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

const E: &str = "node_modules/e";
const P: &str = "node_modules/p";

fn expected(key: &str) -> Value {
    let data: Value = serde_json::from_str(include_str!("fixtures/peer-walk.json")).unwrap();
    data[key].clone()
}

// place-dep.js:1180
#[test]
fn replacement_preserves_satisfying_provider() {
    let mut packages = json!({
        "":{"name":"project","version":"1.2.3","dependencies":{"a":"1.x","d":"1.x"}},
        (A):{"name":"a","version":"1.0.1","dependencies":{"bb":"1"},"peerDependencies":{"c":"*"}},
        "node_modules/bb":{
            "name":"bb","version":"1.0.1","dependencies":{"cc":"1"},"peerDependencies":{"c":"*"}
        },
        "node_modules/cc":{
            "name":"cc","version":"1.0.1","dependencies":{"dd":"1"},"peerDependencies":{"c":"*"}
        },
        "node_modules/dd":{"name":"dd","version":"1.0.1","peerDependencies":{"c":"1"}},
        (C):{"name":"c","version":"1.0.1"},
        (D):{"name":"d","version":"1.1.1","peerDependencies":{"c":"1"}}
    });
    let mut tree = graph(packages.clone());
    let b = json!({"name":"b","version":"2.2.2","peerDependencies":{"c":"1"}});
    let d = json!({"name":"d","version":"1.2.2","peerDependencies":{"b":"2"}});
    let group = graph(json!({
        "":packages[""], (B):b, (D):d, (C):{"name":"c","version":"1.2.2"}
    }));
    let entry = tree.root().unwrap().edges_out["d"].clone();
    let placements = tree
        .replace_root_peer_set(
            &entry,
            &group,
            Path::new("/some/path"),
            |owner| panic!("unexpected re-evaluation {owner}"),
            |warning| panic!("unexpected warning {warning}"),
        )
        .unwrap();
    assert_eq!(placements.len(), 2);
    for ((path, report), (slot, action)) in placements
        .iter()
        .zip([(D, Placement::Replace), (B, Placement::Ok)])
    {
        assert_eq!(path, slot);
        assert_eq!(report.own, action);
        assert_eq!(report.placement, action);
        assert!(report.conflicts.is_empty());
    }
    packages[B] = b;
    packages[D] = d;
    assert_graph(&tree, packages);
}

// place-dep.js:1228
#[test]
fn peer_conflict_outside_project_ownership() {
    const OWNER: &str = "node_modules/b/node_modules/c";
    const LOCAL: &str = "node_modules/b/node_modules/c/node_modules/d";
    let mut packages = json!({
        "":{"dependencies":{"a":""}},
        (A):{
            "name":"a","version":"1.0.0","dependencies":{"b":"","c":""},"peerDependencies":{"p":""}
        },
        (B):{
            "name":"b","version":"1.0.0","dependencies":{"c":"1","d":"2"},"peerDependencies":{"p":""}
        },
        (OWNER):{"name":"c","version":"1.0.0","dependencies":{"d":"1"},"peerDependencies":{"p":""}},
        (P):{"name":"p","version":"2.0.0"},
        (C):{"name":"c","version":"2.0.0","peerDependencies":{"p":""}},
        (D):{"name":"d","version":"2.0.0","peerDependencies":{"p":"2"}}
    });
    let mut tree = graph(packages.clone());
    let dep = json!({"name":"d","version":"1.0.0","peerDependencies":{"p":"1"}});
    let group = graph(json!({
        "":packages[OWNER], (D):dep, (P):{"name":"p","version":"1.0.0"}
    }));
    let edge = tree.inventory.get(OWNER).unwrap().edges_out["d"].clone();
    let mut warnings = Vec::new();
    let base = Path::new("/some/path");
    let placements = tree
        .place_transitive_peer_conflict(&edge, &group, base, |peer, warning| {
            assert_eq!(peer.from, LOCAL);
            assert_eq!(peer.to.as_deref(), Some(P));
            warnings.push(warning);
        })
        .unwrap();
    assert_eq!(placements.len(), 1);
    let (path, report) = &placements[0];
    assert_eq!(path, LOCAL);
    assert_eq!(report.placement, Placement::Conflict);
    assert_eq!(report.own, Placement::Ok);
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(report.conflicts[0].edge.name, "p");
    let mut wanted = expected("transitive");
    wanted[0][2]["dep"]["whileInstalling"]["path"] = json!(Path::new("/some/path").join(OWNER));
    assert_eq!(json!(warnings), wanted);
    packages[LOCAL] = dep;
    assert_graph(&tree, packages);
}

fn cycle(a: &str, b: &str) -> Value {
    let mut packages = json!({"":{"dependencies":{"a":a,"b":b}}});
    for (name, peer) in [("a", "b"), ("b", "c"), ("c", "d"), ("d", "e"), ("e", "a")] {
        let version = if name == "a" { a } else { b };
        packages[format!("node_modules/{name}")] = json!({
            "name":name,"version":format!("{version}.0.0"),"peerDependencies":{(peer):version}
        });
    }
    packages
}

// place-dep.js:1314
#[test]
fn peer_cycle_stops_at_project_constraint() {
    let packages = cycle("1", "2");
    let mut tree = graph(packages.clone());
    let mut incoming = cycle("2", "2");
    incoming[""] = packages[E].clone();
    let group = graph(incoming);
    let edge = tree.inventory.get(E).unwrap().edges_out["a"].clone();
    let mut warnings = Vec::new();
    let result = tree
        .place_blocked_peer_set(
            &edge,
            &group,
            Path::new("/some/path"),
            true,
            false,
            |peer, warning| {
                assert_eq!(peer, &edge);
                warnings.push(warning);
            },
        )
        .unwrap();
    assert!(result.is_none());
    let mut wanted = expected("fixed");
    let path = Path::new("/some/path").join(E);
    wanted[0][2]["dep"]["whileInstalling"]["path"] = json!(path);
    wanted[0][2]["peerConflict"]["peer"]["whileInstalling"]["path"] = json!(path);
    assert_eq!(json!(warnings), wanted);
    assert_graph(&tree, packages);
}
