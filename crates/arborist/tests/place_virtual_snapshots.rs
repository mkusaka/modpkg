//! Placement snapshots from npm/cli workspaces/arborist/test/place-dep.js.
use modpkg_arborist::{Arborist, CanPlaceDep, Edge, InstallStrategy, Placement, Shrinkwrap, Tree};
use serde_json::{json, Value};

const A: &str = "node_modules/a";
const B: &str = "node_modules/b";
const C: &str = "node_modules/c";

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

// place-dep.js:638
#[test]
fn pathologically_nested_cycle() {
    const INNER: &str = "node_modules/b/node_modules/b";
    const REQUEST: &str = "node_modules/b/node_modules/b/node_modules/a";
    const LINK: &str = "node_modules/b/node_modules/b/node_modules/b";
    let mut packages = json!({
        "":{"dependencies":{"a":"1"}},
        (A):{"name":"a","version":"1.0.0","dependencies":{"b":"1"}},
        (B):{"name":"b","version":"1.0.0","dependencies":{"a":"2"}},
        "node_modules/b/node_modules/a":{"name":"a","version":"2.0.0","dependencies":{"b":"2"}},
        (INNER):{"name":"b","version":"2.0.0","dependencies":{"a":"1"}},
        (REQUEST):{"name":"a","version":"1.0.0","dependencies":{"b":"1"}}
    });
    let mut tree = graph(packages.clone());
    let edge = request(&tree, REQUEST, "b");
    assert_eq!(tree.edge_error(&edge), Some("INVALID"));
    let group = graph(json!({"":packages[REQUEST], (B):packages[B]}));
    for (path, action) in [
        (REQUEST, Placement::Ok),
        (INNER, Placement::Ok),
        (B, Placement::Conflict),
    ] {
        let target = tree.inventory.get(path).unwrap();
        let report = CanPlaceDep::default()
            .check_group(&tree, target, &edge, &group, |_| false)
            .unwrap();
        assert_eq!(report.placement, action);
        assert_eq!(report.own, action);
        assert!(report.conflicts.is_empty());
    }
    let candidate = group.inventory.get(B).unwrap();
    assert_eq!(tree.place_dep(&edge, candidate).unwrap(), LINK);
    assert!(tree.edge_valid(&request(&tree, REQUEST, "b")));
    packages[LINK] = json!({"link":true,"resolved":B});
    assert_graph(&tree, packages);
}

// place-dep.js:680
#[test]
fn bounce_off_newer_provider() {
    let mut packages = json!({
        "":{"name":"project","version":"1.2.3","dependencies":{"a":"1","c":"2.0.0"}},
        (B):{"name":"b","version":"2.3.4"},
        (C):{"name":"c","version":"2.0.0","dependencies":{"b":"2.0.0"}},
        (A):{"name":"a","version":"1.2.3","dependencies":{"b":"2"}}
    });
    let mut tree = graph(packages.clone());
    let b = json!({"name":"b","version":"2.0.0","peerDependencies":{"a":"3"}});
    let a = json!({"name":"a","version":"3.0.0"});
    let group = graph(json!({"":packages[C], (B):b, (A):a}));
    let policy = CanPlaceDep {
        prefer_dedupe: true,
        ..Default::default()
    };
    let nested = "node_modules/c/node_modules/b";
    let peer = "node_modules/c/node_modules/a";
    // place-dep.js:160 reads pd.checks (the parent) for every child.
    // The child's own canPlaceSelf still comes from its local decision.
    let mut parent_checks = None;
    for (owner, name, location, destination) in [(C, "b", B, nested), (nested, "a", A, peer)] {
        let edge = request(&tree, owner, name);
        assert_eq!(tree.edge_error(&edge), Some("INVALID"));
        let target = tree.inventory.get(C).unwrap();
        let local = policy
            .check_group(&tree, target, &edge, &group, |_| false)
            .unwrap();
        assert_eq!(local.placement, Placement::Ok);
        assert_eq!(local.own, Placement::Ok);
        assert!(local.conflicts.is_empty());
        let root = tree.root().unwrap();
        let higher = policy
            .check_group(&tree, root, &edge, &group, |_| false)
            .unwrap();
        assert_eq!(higher.placement, Placement::Conflict);
        if name == "b" {
            assert_eq!(higher.own, Placement::Replace);
            assert_eq!(higher.conflicts.len(), 1);
            assert_eq!(higher.conflicts[0].edge.name, "a");
            parent_checks = Some([
                (local.placement, local.own),
                (higher.placement, higher.own),
            ]);
        }
        assert_eq!(
            parent_checks,
            Some([
                (Placement::Ok, Placement::Ok),
                (Placement::Conflict, Placement::Replace),
            ])
        );
        let dep = group.inventory.get(location).unwrap();
        let placed = tree
            .place_dep_with_options(&edge, dep, policy, InstallStrategy::Hoisted)
            .unwrap();
        assert_eq!(placed, destination);
    }
    packages[nested] = b;
    packages[peer] = a;
    assert_graph(&tree, packages);
}

fn conflicted_peers(existing: bool) {
    let mut root = json!({"name":"project","version":"1.2.3","dependencies":{"a":"1.x"}});
    if existing {
        root["dependencies"]["c"] = "2.x".into();
    }
    let c = |version: &str| {
        let peers = json!({"b":"2","a":"2"});
        json!({"name":"c","version":version,"peerDependencies":peers})
    };
    let mut packages = json!({"":root});
    if existing {
        packages[C] = c("2.0.1");
    }
    let mut tree = graph(packages.clone());
    let a = json!({"name":"a","version":"1.2.3","peerDependencies":{"b":"1"}});
    let b = json!({"name":"b","version":"1.2.3","peerDependencies":{"c":"1"}});
    let candidate = c(if existing { "2.2.3" } else { "1.2.3" });
    let group = graph(json!({"":root, (A):a, (B):b, (C):candidate}));
    let edge = request(&tree, "", "a");
    let placed = tree.place_root_peer_set(&edge, &group).unwrap();
    let locations: Vec<_> = placed.iter().map(|(path, _)| path.as_str()).collect();
    if existing {
        assert_eq!(locations, [A, B]);
    } else {
        assert_eq!(locations, [A, B, C]);
        packages[C] = candidate;
    }
    for (_, report) in placed {
        assert_eq!(report.placement, Placement::Ok);
        assert_eq!(report.own, Placement::Ok);
        assert!(report.conflicts.is_empty());
    }
    packages[A] = a;
    packages[B] = b;
    assert_graph(&tree, packages);
    for name in ["a", "b"] {
        assert_eq!(tree.edge_error(&request(&tree, C, name)), Some("INVALID"));
    }
    assert_eq!(tree.edge_valid(&request(&tree, B, "c")), !existing);
}

// place-dep.js:746
#[test]
fn conflicted_virtual_peers() {
    conflicted_peers(false);
}

// place-dep.js:761 and :786 are identical registrations with two snapshots.
#[test]
fn conflict_from_dependent_first() {
    conflicted_peers(true);
}

#[test]
fn conflict_from_dependent_second() {
    conflicted_peers(true);
}

#[test]
fn missing_required_peer_leaves_no_partial_graph() {
    let packages = json!({"":{"dependencies":{"a":"1"}}});
    let mut tree = graph(packages.clone());
    let group = graph(json!({
        "":{"dependencies":{"a":"1"}},
        (A):{"version":"1.0.0","peerDependencies":{"b":"1"}},
        (B):{"version":"1.0.0","peerDependencies":{"c":"1"}}
    }));
    let edge = request(&tree, "", "a");
    let error = tree.place_root_peer_set(&edge, &group).unwrap_err();
    assert_eq!(error.code, "ERESOLVE");
    assert_graph(&tree, packages);
}
