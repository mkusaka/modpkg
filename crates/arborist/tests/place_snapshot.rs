//! Graph and placement snapshots from npm/cli workspaces/arborist/test/place-dep.js.
//! Both "replace higher up" entries share the same TAP title. The snapshot
//! suffix distinguishes the audit fixture (1) from the filesystem child (2).
use modpkg_arborist::{Arborist, CanPlaceDep, Edge, Node, Placement, Shrinkwrap, Tree};
use serde_json::{json, Value};

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn request(tree: &Tree, parent: &str, name: &str) -> Edge {
    tree.inventory.get(parent).unwrap().edges_out[name].clone()
}

// Match the snapshot's checks map, including both canPlace and canPlaceSelf.
fn checks(
    tree: &Tree,
    edge: &Edge,
    candidate: Value,
    expected: [Placement; 2],
    vulnerable: impl Fn(&Node) -> bool,
) -> Node {
    let source = tree.inventory.get(&edge.from).unwrap();
    let slot = format!("node_modules/{}", edge.name);
    let group = graph(json!({"":source.package, (slot.clone()):candidate}));
    assert!(edge.prod());
    for (target, action) in [source, tree.root().unwrap()].into_iter().zip(expected) {
        let report = CanPlaceDep::default()
            .check_group(tree, target, edge, &group, &vulnerable)
            .unwrap();
        assert_eq!(report.placement, action, "target {}", target.location);
        assert_eq!(report.own, action);
        assert!(report.conflicts.is_empty());
    }
    group.inventory.get(&slot).unwrap().clone()
}

// The TAP diff renders incoming edges as sets. Compare all surviving nodes,
// including every outgoing edge and its destination, independent of set order.
fn assert_graph(tree: &Tree, packages: Value) {
    let expected = graph(packages);
    assert_eq!(tree.inventory.iter().len(), expected.inventory.iter().len());
    for (path, node) in expected.inventory.iter() {
        let mut actual = tree.inventory.get(path).unwrap().clone();
        let mut wanted = node.clone();
        actual.edges_in.sort();
        wanted.edges_in.sort();
        assert_eq!(actual, wanted, "node {path}");
    }
}

fn assert_provider(tree: &Tree, owners: &[&str], name: &str) {
    let location = format!("node_modules/{name}");
    let provider = tree.inventory.get(&location).unwrap();
    assert_eq!(provider.edges_in.len(), owners.len());
    for owner in owners {
        let node = tree.inventory.get(owner).unwrap();
        let edge = &node.edges_out[name];
        assert_eq!(edge.to.as_ref(), Some(&location));
        assert!(tree.edge_valid(edge));
    }
}

// place-dep.js:371, keep, but dedupe
#[test]
fn keep_but_dedupe_snapshot() {
    let mut packages = json!({
        "":{"dependencies":{"x":"","y":"1","z":"file:z"}},
        "node_modules/y":{"name":"y","version":"1.1.2"},
        "node_modules/x":{"name":"x","version":"1.0.0","dependencies":{"y":"1.1"}},
        "node_modules/x/node_modules/y":{"name":"y","version":"1.1.0"},
        "z":{"name":"z","version":"1.2.3","dependencies":{"y":"1"}},
        "z/node_modules/y":{"name":"y","version":"1.1.2"}
    });
    let mut tree = graph(packages.clone());
    let edge = request(&tree, "node_modules/x", "y");
    let dep = checks(
        &tree,
        &edge,
        json!({"name":"y","version":"1.1.2"}),
        [Placement::Replace, Placement::Keep],
        |_| false,
    );
    let placed = tree.place_updated_dep(&edge, &dep).unwrap();
    assert_eq!(placed, "node_modules/y");
    assert_provider(&tree, &["", "node_modules/x", "z"], "y");
    let rows = packages.as_object_mut().unwrap();
    rows.shift_remove("node_modules/x/node_modules/y");
    rows.shift_remove("z/node_modules/y");
    assert_graph(&tree, packages);
}

// place-dep.js:423, replace higher up, and dedupe descendants, snapshot 1
#[test]
fn audit_replaces_higher_up_snapshot() {
    let mut packages = json!({
        "":{"dependencies":{"y":"1","z":"2","a":"","x":""}},
        "node_modules/a":{"name":"a","version":"1.0.0","dependencies":{"y":"1.0.0","z":"2.0.0"}},
        "node_modules/a/node_modules/z":{"name":"z","version":"2.0.0"},
        "node_modules/a/node_modules/y":{"name":"y","dependencies":{"z":"1"}},
        "node_modules/a/node_modules/y/node_modules/z":{"name":"z","version":"1.0.0"},
        "node_modules/f":{"name":"f","version":"1.0.0","dependencies":{"g":""}},
        "node_modules/g":{"name":"g","version":"1.0.0"},
        "node_modules/y":{"name":"y","version":"1.1.0","dependencies":{"z":"1","f":""}},
        "node_modules/y/node_modules/z":{"name":"z","version":"1.0.0"},
        "node_modules/z":{"name":"z","version":"2.1.0"},
        "node_modules/x":{"name":"x","version":"1.0.0","dependencies":{"y":"1.2","z":"2"}},
        "node_modules/x/node_modules/y":{"name":"y","version":"1.2.0","dependencies":{"z":"1"}},
        "node_modules/x/node_modules/y/node_modules/z":{"name":"z","version":"1.0.0"},
        "k":{"name":"k","dependencies":{"y":"1.2"}},
        "k/node_modules/y":{"name":"y","version":"1.2.0","dependencies":{"z":"1"}},
        "k/node_modules/z":{"name":"z","version":"1.0.0"}
    });
    let mut tree = graph(packages.clone());
    let edge = request(&tree, "node_modules/x", "y");
    let vulnerable = |n: &Node| n.name == "y" && n.version.as_deref() == Some("1.2.0");
    let current = tree.inventory.get(edge.to.as_ref().unwrap()).unwrap();
    assert!(vulnerable(current));
    let candidate = json!({"name":"y","version":"1.2.2","dependencies":{"z":"1"}});
    let dep = checks(
        &tree,
        &edge,
        candidate.clone(),
        [Placement::Replace, Placement::Replace],
        vulnerable,
    );
    let placed = tree.place_updated_dep(&edge, &dep).unwrap();
    assert_eq!(placed, "node_modules/y");
    assert_provider(&tree, &["", "k", "node_modules/x"], "y");
    packages["node_modules/y"] = candidate;
    for path in [
        "k/node_modules/y",
        "k/node_modules/z",
        "node_modules/x/node_modules/y",
        "node_modules/x/node_modules/y/node_modules/z",
        "node_modules/f",
        "node_modules/g",
    ] {
        packages.as_object_mut().unwrap().shift_remove(path);
    }
    assert_graph(&tree, packages);
}

// place-dep.js:516, replace higher up, and dedupe descendants, snapshot 2
#[test]
fn filesystem_child_replacement_snapshot() {
    let mut packages = json!({
        "":{"dependencies":{"a":"1","b":""}},
        "node_modules/a":{"name":"a","version":"1.0.0"},
        "node_modules/b":{"name":"b","version":"1.0.0","dependencies":{"c":"file:c","a":"1.1"}},
        "node_modules/b/c":{"name":"c","version":"1.0.0","dependencies":{"a":"1.1.1"}},
        "node_modules/b/c/node_modules/a":{"name":"a","version":"1.1.1"}
    });
    let mut tree = graph(packages.clone());
    let edge = request(&tree, "node_modules/b", "a");
    assert!(!tree.edge_valid(&edge));
    let candidate = json!({"name":"a","version":"1.1.1"});
    let dep = checks(
        &tree,
        &edge,
        candidate.clone(),
        [Placement::Ok, Placement::Replace],
        |_| false,
    );
    assert_eq!(tree.place_dep(&edge, &dep).unwrap(), "node_modules/a");
    assert_provider(&tree, &["", "node_modules/b", "node_modules/b/c"], "a");
    packages["node_modules/a"] = candidate;
    let rows = packages.as_object_mut().unwrap();
    rows.shift_remove("node_modules/b/c/node_modules/a");
    assert_graph(&tree, packages);
}
