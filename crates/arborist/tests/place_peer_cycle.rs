//! Competing peer cycles in npm/cli workspaces/arborist/test/place-dep.js.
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

fn snapshots() -> Value {
    serde_json::from_str(include_str!("fixtures/peer-cycle.json")).unwrap()
}

fn competing(old: &str, new: &str) -> (Value, Value) {
    let mut packages = cycle(old, old);
    packages[""]["dependencies"]["b"] = json!(new);
    let mut candidates = cycle(new, new);
    candidates[""] = packages[""].clone();
    (packages, candidates)
}

fn check_retry(old: &str, new: &str, key: &str) {
    let (mut packages, candidates) = competing(old, new);
    let mut tree = graph(packages.clone());
    let group = graph(candidates.clone());
    let entry = tree.root().unwrap().edges_out["b"].clone();
    let base = Path::new("/some/path");
    let mut diagnostics = Vec::new();
    let error = tree
        .place_peer_cycle(&entry, &group, base, false, |edge, value| {
            assert_eq!(edge, &entry);
            diagnostics.push(value);
        })
        .unwrap_err();
    assert_eq!(error.code, "ERESOLVE");
    assert_eq!(error.message, "could not resolve");
    assert_eq!(diagnostics, [snapshots()[key]["error"].clone()]);
    assert_graph(&tree, packages.clone());

    // runTest assigns dep.parent before TAP executes the registered case.
    // Registering legacy reattaches the same candidate to an empty virtual
    // root before the recursive force callback runs.
    let retry = graph(json!({"":packages[""], (B):candidates[B]}));
    let mut warnings = Vec::new();
    let placements = tree
        .place_peer_cycle(&entry, &retry, base, true, |edge, warning| {
            assert_eq!(edge.from, A);
            assert_eq!(edge.name, "b");
            warnings.push(warning);
        })
        .unwrap();
    assert_eq!(placements.len(), 1);
    assert_eq!(placements[0].0, B);
    assert_eq!(placements[0].1.own, Placement::Replace);
    assert_eq!(placements[0].1.placement, Placement::Replace);
    assert_eq!(json!(warnings), snapshots()[key]["warnings"]);
    for path in [C, D, E] {
        packages.as_object_mut().unwrap().shift_remove(path);
    }
    packages[B] = candidates[B].clone();
    assert_graph(&tree, packages.clone());

    // The non-explicit legacy retry now has a valid request. Do not
    // replace the node or remove the peer declaration from the prior step.
    let entry = tree.root().unwrap().edges_out["b"].clone();
    let skipped = tree
        .place_peer_cycle(&entry, &retry, base, false, |_, value| {
            panic!("unexpected diagnostic {value}")
        })
        .unwrap();
    assert!(skipped.is_empty());
    assert_graph(&tree, packages);
}

// place-dep.js:1289
#[test]
fn newer_peer_cycle() {
    check_retry("1", "2", "newer");
}

// place-dep.js:1342
#[test]
fn older_peer_cycle() {
    check_retry("2", "1", "older");
}

// place-dep.js:1367 has the same title as the recursive force registration
// above, with a fresh virtual graph and a distinct second snapshot.
#[test]
fn older_peer_cycle_with_complete_group() {
    let (packages, candidates) = competing("2", "1");
    let mut tree = graph(packages);
    let group = graph(candidates);
    let entry = tree.root().unwrap().edges_out["b"].clone();
    let mut warnings = Vec::new();
    let mut overridden = Vec::new();
    let base = Path::new("/some/path");
    let placements = tree
        .place_peer_cycle(&entry, &group, base, true, |edge, warning| {
            overridden.push((edge.from.clone(), edge.name.clone()));
            warnings.push(warning);
        })
        .unwrap();
    assert_eq!(placements.len(), 4);
    for ((path, report), slot) in placements.iter().zip([B, C, D, E]) {
        assert_eq!(path, slot);
        assert_eq!(report.placement, Placement::Conflict);
        let own = if slot == B {
            Placement::Replace
        } else {
            Placement::Ok
        };
        assert_eq!(report.own, own);
    }
    let expected = [
        (A.to_owned(), "b".to_owned()),
        (E.to_owned(), "a".to_owned()),
    ];
    assert_eq!(overridden, expected);
    assert_eq!(json!(warnings), snapshots()["fresh"]);
    assert_graph(&tree, cycle("2", "1"));
}
