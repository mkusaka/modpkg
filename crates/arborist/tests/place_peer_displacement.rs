//! Nested peer displacement in npm/cli workspaces/arborist/test/place-dep.js.
use modpkg_arborist::{Arborist, CanPlaceDep, Placement, Shrinkwrap, Tree};
use serde_json::{json, Value};
use std::path::Path;

const A: &str = "node_modules/a";
const B: &str = "node_modules/b";
const J: &str = "node_modules/j";
const K: &str = "node_modules/k";
const L: &str = "node_modules/l";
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

fn project_placement(
    tree: &mut Tree,
    owner: &str,
    name: &str,
    incoming: Value,
    actions: &[(&str, Placement)],
    owners: &[&str],
) {
    let entry = tree.inventory.get(owner).unwrap().edges_out[name].clone();
    let mut revisit = Vec::new();
    let placed = tree
        .place_project_group(
            &entry,
            &graph(incoming),
            Path::new("/some/path"),
            owner.is_empty(),
            |path| revisit.push(path.to_owned()),
            |warning| panic!("unexpected warning {warning}"),
        )
        .unwrap();
    assert_eq!(placed.len(), actions.len());
    for ((slot, report), &(path, action)) in placed.iter().zip(actions) {
        assert_eq!(slot, path);
        assert_eq!(report.own, action);
        assert_eq!(report.placement, action);
        assert!(report.conflicts.is_empty());
    }
    assert_eq!(revisit, owners);
    for owner in revisit {
        assert_eq!(tree.inventory.get(&owner).unwrap().version(), "1.0.0");
    }
}

fn previous() -> Value {
    json!({
        "":{"dependencies":{"a":"1","x":"2"}},
        (A):{"name":"a","version":"1.0.0","dependencies":{"b":"1"}},
        (B):{"name":"b","version":"1.0.0","peerDependencies":{"y":"1"}},
        (Y):{"name":"y","version":"1.0.0"}
    })
}

fn consumer() -> Value {
    json!({"name":"x","version":"2.0.0","peerDependencies":{"y":"2"}})
}

fn provider() -> Value {
    json!({"name":"y","version":"2.0.0"})
}

fn displace(peer: bool, second: bool) {
    let mut packages = previous();
    if !peer {
        packages[B] = json!({"name":"b","version":"1.0.0","dependencies":{"y":"1"}});
    }
    if second {
        packages[X] = consumer();
    }
    let mut tree = graph(packages.clone());
    if second {
        let incoming = json!({"":packages[X], (Y):provider()});
        let owners: &[&str] = if peer { &[A] } else { &[] };
        let actions = [(Y, Placement::Replace)];
        project_placement(&mut tree, X, "y", incoming, &actions, owners);
    } else {
        project_placement(
            &mut tree,
            "",
            "x",
            json!({"":packages[""], (X):consumer(), (Y):provider()}),
            &[(X, Placement::Ok), (Y, Placement::Replace)],
            &[],
        );
    }
    packages[X] = consumer();
    packages[Y] = provider();
    if peer {
        packages.as_object_mut().unwrap().shift_remove(B);
    }
    assert_graph(&tree, packages);
}

// place-dep.js:1804
#[test]
fn displace_peer_for_project_dep() {
    displace(true, false);
}

// place-dep.js:1823
#[test]
fn revisit_displaced_peer_owner() {
    displace(true, true);
}

// place-dep.js:1840
#[test]
fn displace_regular_dep_for_project_peer() {
    displace(false, false);
}

// place-dep.js:1859
#[test]
fn revisit_regular_dep_after_peer_placement() {
    displace(false, true);
}

fn nested(second: bool) {
    const LOCAL_X: &str = "node_modules/k/node_modules/x";
    const LOCAL_Y: &str = "node_modules/k/node_modules/y";
    let mut packages = previous();
    packages[""] = json!({"dependencies":{"a":"1","k":"2"}});
    packages[K] = json!({"name":"k","version":"2.0.0","dependencies":{"x":"2"}});
    if second {
        packages[LOCAL_X] = consumer();
    }
    let mut tree = graph(packages.clone());
    let group = if second {
        graph(json!({"":consumer(), (Y):provider()}))
    } else {
        graph(json!({"":packages[K], (X):consumer(), (Y):provider()}))
    };
    let mut requests = vec![(LOCAL_X, "y", Y, LOCAL_Y)];
    if !second {
        requests.insert(0, (K, "x", X, LOCAL_X));
    }
    for (from, name, slot, destination) in requests {
        let entry = tree.inventory.get(from).unwrap().edges_out[name].clone();
        let policy = CanPlaceDep::default();
        let local = tree.inventory.get(K).unwrap();
        let check = policy
            .check_group(&tree, local, &entry, &group, |_| false)
            .unwrap();
        assert_eq!(check.own, Placement::Ok);
        assert_eq!(check.placement, Placement::Ok);
        let higher = policy
            .check_group(&tree, tree.root().unwrap(), &entry, &group, |_| false)
            .unwrap();
        assert_eq!(higher.placement, Placement::Conflict);
        if name == "x" {
            assert_eq!(higher.own, Placement::Ok);
            assert_eq!(higher.conflicts.len(), 1);
            assert_eq!(higher.conflicts[0].edge.name, "y");
        } else {
            assert_eq!(higher.own, Placement::Conflict);
        }
        let dep = group.inventory.get(slot).unwrap();
        assert_eq!(tree.place_dep(&entry, dep).unwrap(), destination);
    }
    let local = tree.inventory.get(K).unwrap();
    assert_eq!(local.edges_out["x"].to.as_deref(), Some(LOCAL_X));
    let x = tree.inventory.get(LOCAL_X).unwrap();
    assert_eq!(x.edges_out["y"].to.as_deref(), Some(LOCAL_Y));
    packages[LOCAL_X] = consumer();
    packages[LOCAL_Y] = provider();
    assert_graph(&tree, packages);
}

// place-dep.js:1876
#[test]
fn nest_non_root_peer_group() {
    nested(false);
}

// place-dep.js:1902
#[test]
fn nest_peer_next_to_consumer() {
    nested(true);
}

// place-dep.js:1928
#[test]
fn replace_hoisted_non_root_peer() {
    let mut packages = previous();
    packages[""] = json!({"dependencies":{"a":"1","k":"2"}});
    packages[A]["dependencies"]["y"] = json!("1");
    packages[K] = json!({"name":"k","version":"2.0.0","dependencies":{"l":"2"}});
    packages[L] = json!({"name":"l","version":"2.0.0","dependencies":{"x":"2","y":"2"}});
    packages[X] = consumer();
    let mut tree = graph(packages.clone());
    project_placement(
        &mut tree,
        X,
        "y",
        json!({"":consumer(), (Y):provider()}),
        &[(Y, Placement::Replace)],
        &[A],
    );
    assert!(tree
        .inventory
        .get("node_modules/k/node_modules/x")
        .is_none());
    let consumer = tree.inventory.get(L).unwrap();
    assert_eq!(consumer.edges_out["x"].to.as_deref(), Some(X));
    let x = tree.inventory.get(X).unwrap();
    assert_eq!(x.edges_out["y"].to.as_deref(), Some(Y));
    assert_eq!(tree.inventory.get(Y).unwrap().version(), "2.0.0");
    packages.as_object_mut().unwrap().shift_remove(B);
    packages[Y] = provider();
    assert_graph(&tree, packages);
}

fn competing() -> Value {
    json!({
        "":{"dependencies":{"a":""}},
        (A):{"name":"a","version":"1.0.0","dependencies":{"j":"1","x":"","y":""}},
        (J):{"name":"j","version":"1.0.0"},
        (X):{"name":"x","version":"1.0.0","peerDependencies":{"j":"1"}}
    })
}

// place-dep.js:1988
#[test]
fn warn_for_competing_nested_peer() {
    const LOCAL: &str = "node_modules/a/node_modules/y";
    let mut packages = competing();
    let mut tree = graph(packages.clone());
    let y = json!({"name":"y","version":"1.0.0","peerDependencies":{"j":"2"}});
    let group = graph(json!({"":packages[A], (Y):y, (J):{"name":"j","version":"2.0.0"}}));
    let entry = tree.inventory.get(A).unwrap().edges_out["y"].clone();
    let base = Path::new("/some/path");
    let mut warnings = Vec::new();
    let placed = tree
        .place_transitive_peer_conflict(&entry, &group, base, |edge, warning| {
            assert_eq!(edge.from, LOCAL);
            assert_eq!(edge.to.as_deref(), Some(J));
            warnings.push(warning);
        })
        .unwrap();
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].0, LOCAL);
    assert_eq!(placed[0].1.placement, Placement::Conflict);
    assert_eq!(placed[0].1.own, Placement::Ok);
    let fixture = include_str!("fixtures/competing-peer.json");
    let mut expected: Value = serde_json::from_str(fixture).unwrap();
    expected[0][2]["dep"]["whileInstalling"]["path"] = json!(base.join(A));
    assert_eq!(json!(warnings), expected);
    packages[LOCAL] = y;
    assert_graph(&tree, packages);
}

// place-dep.js:2017
#[test]
fn prune_competing_hoisted_peer() {
    let mut packages = competing();
    packages[Y] = json!({"name":"y","version":"1.0.0","peerDependencies":{"j":"2"}});
    let mut tree = graph(packages.clone());
    let dep = json!({"name":"j","version":"2.0.0"});
    project_placement(
        &mut tree,
        Y,
        "j",
        json!({"":packages[Y], (J):dep}),
        &[(J, Placement::Replace)],
        &[A],
    );
    assert!(tree.inventory.get(X).is_none());
    assert_eq!(tree.inventory.get(J).unwrap().version(), "2.0.0");
    packages.as_object_mut().unwrap().shift_remove(X);
    packages[J] = dep;
    assert_graph(&tree, packages);
}
