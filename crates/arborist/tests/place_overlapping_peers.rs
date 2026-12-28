//! Overlapping groups in npm/cli workspaces/arborist/test/place-dep.js.
use modpkg_arborist::Placement::{Ok, Replace};
use modpkg_arborist::{Arborist, Placement, Shrinkwrap, Tree};
use serde_json::{json, Value};
use std::path::Path;

const A: &str = "node_modules/a";
const B: &str = "node_modules/b";
const C: &str = "node_modules/c";
const D: &str = "node_modules/d";
const E: &str = "node_modules/e";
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

fn check(
    packages: Value,
    name: &str,
    incoming: Value,
    expected: Value,
    actions: &[(&str, Placement)],
    warnings: Value,
) {
    let mut tree = graph(packages);
    let group = graph(incoming);
    let entry = tree.root().unwrap().edges_out[name].clone();
    let mut emitted = Vec::new();
    let placed = tree
        .place_project_group(
            &entry,
            &group,
            Path::new("/some/path"),
            false,
            |owner| panic!("unexpected re-evaluation {owner}"),
            |warning| emitted.push(warning),
        )
        .unwrap();
    assert_eq!(placed.len(), actions.len());
    for ((slot, report), &(path, action)) in placed.iter().zip(actions) {
        assert_eq!(slot, path);
        assert_eq!(report.placement, action);
        assert_eq!(report.own, action);
        assert!(report.conflicts.is_empty());
    }
    assert_eq!(json!(emitted), warnings);
    assert_graph(&tree, expected);
}

// place-dep.js:1411
#[test]
fn replacement_for_conflicted_entry() {
    let chain = |major: &str| {
        let version = format!("{major}.0.0");
        json!({
            "":{"dependencies":{"a":"2","c":"1||2"}},
            (A):{"name":"a","version":version,"peerDependencies":{"b":major}},
            (B):{"name":"b","version":version,"peerDependencies":{"c":major}},
            (C):{"name":"c","version":version,"peerDependencies":{"d":major}},
            (D):{"name":"d","version":version}
        })
    };
    check(
        chain("1"),
        "a",
        chain("2"),
        chain("2"),
        &[(A, Replace), (B, Ok), (C, Replace), (D, Ok)],
        json!([]),
    );
}

fn ring(packages: &mut Value, names: &[&str], major: &str) {
    for (index, name) in names.iter().enumerate() {
        let peer = names[(index + 1) % names.len()];
        packages[format!("node_modules/{name}")] = json!({
            "name":name,"version":format!("{major}.0.0"),"peerDependencies":{(peer):major}
        });
    }
}

const FULL: &[&str] = &["a", "b", "c", "d", "e"];
const PART: &[&str] = &["a", "c", "e"];

fn overlap(old: &[&str], new: &[&str], actions: &[(&str, Placement)], warning: Option<&str>) {
    let mut packages = json!({
        "":{"dependencies":{"v":"4","y":"1"}},
        "node_modules/v":{
            "name":"v","version":"4.0.0","peerDependencies":{"a":"1||2","x":"2"},
            "peerDependenciesMeta":{"x":{"optional":true}}
        }
    });
    let mut expected = packages.clone();
    let mut incoming = json!({
        "":packages[""], (Y):{"name":"y","version":"1.0.0","peerDependencies":{"d":"1"}}
    });
    ring(&mut packages, old, "2");
    ring(&mut incoming, new, "1");
    expected[Y] = incoming[Y].clone();
    if new.contains(&"d") {
        ring(&mut expected, new, "1");
    } else {
        // The subset has no provider of the requested peer. Its other
        // candidates are unreachable and the existing group stays intact.
        ring(&mut expected, old, "2");
    }
    let data = include_str!("fixtures/overlapping-peers.json");
    let snapshots: Value = serde_json::from_str(data).unwrap();
    let warnings = warning.map_or_else(|| json!([]), |key| snapshots[key].clone());
    check(packages, "y", incoming, expected, actions, warnings);
}

// place-dep.js:1455
#[test]
fn replace_overlapping_sets() {
    overlap(
        FULL,
        FULL,
        &[
            (Y, Ok),
            (D, Replace),
            (E, Ok),
            (A, Replace),
            (B, Ok),
            (C, Ok),
        ],
        Some("full"),
    );
}

// place-dep.js:1509
#[test]
fn replace_with_subset() {
    overlap(FULL, PART, &[(Y, Ok)], None);
}

// place-dep.js:1559
#[test]
fn replace_with_superset() {
    overlap(
        PART,
        FULL,
        &[
            (Y, Ok),
            (D, Ok),
            (E, Replace),
            (A, Replace),
            (B, Ok),
            (C, Ok),
        ],
        Some("superset"),
    );
}

// place-dep.js:1606
#[test]
fn replace_divergent_sets() {
    const W: &str = "node_modules/w";
    const J: &str = "node_modules/j";
    let packages = json!({
        "":{"dependencies":{"v":"","w":""}},
        "node_modules/v":{"name":"v","version":"1.0.0","peerDependencies":{"a":"1||2","x":"1"}},
        (A):{"name":"a","version":"2.0.0","peerDependencies":{"c":"2","e":"1"}},
        (C):{"name":"c","version":"2.0.0"},
        (E):{"name":"e","version":"1.0.0"},
        "node_modules/x":{"name":"x","version":"1.0.0","peerDependencies":{"y":"1"}},
        (Y):{"name":"y","version":"1.0.0","peerDependencies":{"a":"1||2"}}
    });
    let incoming = json!({
        "":packages[""], (Y):packages[Y],
        (W):{"name":"w","version":"1.0.0","peerDependencies":{"a":"1","j":"1"}},
        (A):{"name":"a","version":"1.0.0","peerDependencies":{"c":"1","d":"1"}},
        (J):{"name":"j","version":"1.0.0","peerDependencies":{"y":"1"}},
        (C):{"name":"c","version":"1.0.0"},
        (D):{"name":"d","version":"1.0.0"}
    });
    let mut expected = packages.clone();
    expected.as_object_mut().unwrap().shift_remove(E);
    for slot in [A, C, D, J, W] {
        expected[slot] = incoming[slot].clone();
    }
    check(
        packages,
        "w",
        incoming,
        expected,
        &[(W, Ok), (A, Replace), (J, Ok), (C, Ok), (D, Ok)],
        json!([]),
    );
}
