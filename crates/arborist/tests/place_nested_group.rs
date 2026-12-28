//! Placement snapshots from npm/cli workspaces/arborist/test/place-dep.js.
use modpkg_arborist::{Arborist, CanPlaceDep, Edge, InstallStrategy, Placement, Shrinkwrap, Tree};
use serde_json::{json, Value};

const A: &str = "node_modules/a";
const B: &str = "node_modules/b";
const C: &str = "node_modules/c";
const INNER_B: &str = "node_modules/a/node_modules/b";
const INNER_C: &str = "node_modules/a/node_modules/c";

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn request(tree: &Tree, path: &str, name: &str) -> Edge {
    tree.inventory.get(path).unwrap().edges_out[name].clone()
}

fn assert_graph(tree: &Tree, packages: Value) {
    let expected = graph(packages);
    assert_eq!(tree.inventory.iter().len(), expected.inventory.iter().len());
    for (path, node) in expected.inventory.iter() {
        let mut actual = tree.inventory.get(path).unwrap().clone();
        let mut wanted = node.clone();
        actual.edges_in.sort();
        wanted.edges_in.sort();
        assert!(actual.errors.is_empty());
        assert_eq!(actual, wanted, "node {path}");
    }
}

fn fixture(existing: &str, incoming: &str) -> (Value, Value, Value) {
    let packages = json!({
        "":{"name":"project","version":"1.2.3","dependencies":{"a":"1.x","d":"2.x"}},
        (A):{"name":"a","version":"1.0.1","dependencies":{"b":"1"}},
        "node_modules/d":{"name":"d","version":existing,"peerDependencies":{"b":"2"}},
        (B):{"name":"b","version":existing,"peerDependencies":{"c":"2"}},
        (C):{"name":"c","version":existing}
    });
    let b = json!({"name":"b","version":incoming,"peerDependencies":{"c":"1"}});
    let c = json!({"name":"c","version":incoming});
    (packages, b, c)
}

fn check_nested_placement() {
    let (mut packages, b, c) = fixture("2.2.2", "1.0.1");
    let mut tree = graph(packages.clone());
    let group = graph(json!({"":packages[A], (B):b, (C):c}));
    let policy = CanPlaceDep {
        explicit_request: true,
        ..Default::default()
    };
    for (owner, name, candidate, dest) in [(A, "b", B, INNER_B), (INNER_B, "c", C, INNER_C)] {
        let edge = request(&tree, owner, name);
        assert_eq!(edge.to.as_deref(), Some(candidate));
        assert_eq!(tree.edge_error(&edge), Some("INVALID"));
        for (path, action) in [(A, Placement::Ok), ("", Placement::Conflict)] {
            let target = tree.inventory.get(path).unwrap();
            let report = policy
                .check_group(&tree, target, &edge, &group, |_| false)
                .unwrap();
            assert_eq!(report.placement, action);
            assert_eq!(report.own, action);
            assert!(report.conflicts.is_empty());
        }
        let dep = group.inventory.get(candidate).unwrap();
        let placed = tree
            .place_dep_with_options(&edge, dep, policy, InstallStrategy::Hoisted)
            .unwrap();
        assert_eq!(placed, dest);
        assert!(tree.edge_valid(&request(&tree, owner, name)));
    }
    packages[INNER_B] = b;
    packages[INNER_C] = c;
    assert_graph(&tree, packages);
}

// place-dep.js:967
#[test]
fn existing_peer_set_cannot_be_pushed_deeper() {
    check_nested_placement();
}

// place-dep.js:995 repeats the same fixture and all three snapshots.
// Also verify that the ideal builder reaches this graph from the stale lock.
#[test]
fn nest_peer_set_under_dependent_node() {
    check_nested_placement();
    for (existing, incoming) in [("2.2.2", "1.0.1"), ("2.0.0", "1.9.9"), ("2.7.3", "1.0.0")] {
        let (mut packages, b, c) = fixture(existing, incoming);
        let lock = graph(packages.clone());
        let mut fetched = Vec::new();
        let root = packages[""].clone();
        let ideal = Arborist::build_ideal_tree_with_lock(root, Some(&lock), |edge| {
            fetched.push(edge.name.clone());
            match (edge.name.as_str(), edge.spec.as_str()) {
                ("b", "1") => Ok(b.clone()),
                ("c", "1") => Ok(c.clone()),
                _ => panic!("unexpected fetch {edge:?}"),
            }
        })
        .unwrap();
        assert_eq!(fetched, ["b", "c"]);
        packages[INNER_B] = b;
        packages[INNER_C] = c;
        let expected = graph(packages);
        assert_eq!(
            ideal.inventory.iter().len(),
            expected.inventory.iter().len()
        );
        for (path, node) in expected.inventory.iter() {
            let actual = ideal.inventory.get(path).unwrap();
            assert!(actual.errors.is_empty());
            assert_eq!(actual.package, node.package, "manifest {path}");
            assert_eq!(actual.edges_out, node.edges_out, "dependencies {path}");
            for edge in actual.edges_out.values() {
                assert!(ideal.edge_valid(edge));
            }
        }
    }
}
