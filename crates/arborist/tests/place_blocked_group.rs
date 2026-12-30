//! Blocked root peer sets in npm/cli workspaces/arborist/test/place-dep.js.
use modpkg_arborist::{Arborist, CanPlaceDep, Placement, Shrinkwrap, Tree};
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

fn assert_graph(tree: &Tree, packages: Value, legacy: bool) {
    let expected = graph(packages);
    assert_eq!(tree.inventory.iter().len(), expected.inventory.iter().len());
    for (location, node) in expected.inventory.iter() {
        let mut actual = tree.inventory.get(location).unwrap().clone();
        let mut wanted = node.clone();
        if legacy && location == D {
            // Only the replacement was created in legacy mode. Its mode
            // must persist if the graph later reloads the declarations.
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,
                "packages":{"":expected.root().unwrap().package,(D):node.package}
            }))
            .unwrap();
            let legacy_tree = Arborist::new(".")
                .with_legacy_peer_deps(true)
                .load_inspection_tree(lock, None)
                .unwrap();
            wanted = legacy_tree.inventory.get(D).unwrap().clone();
            assert!(wanted.edges_out.is_empty());
        }
        actual.edges_in.sort();
        wanted.edges_in.sort();
        assert_eq!(actual, wanted, "node {location}");
    }
}

fn snapshots() -> Value {
    let path = Path::new("/some/path").join(A);
    let fixture = include_str!("fixtures/blocked-peers.json");
    let mut data: Value = serde_json::from_str(fixture).unwrap();
    for key in ["direct", "warnings"] {
        let details = if key == "direct" {
            &mut data[key]
        } else {
            &mut data[key][0][2]
        };
        details["dep"]["whileInstalling"]["path"] = json!(path);
        details["peerConflict"]["peer"]["whileInstalling"]["path"] = json!(path);
    }
    data
}

fn check_error(tree: &mut Tree, owner: &str, name: &str, group: &Tree, snapshot: &str) {
    let edge = tree.inventory.get(owner).unwrap().edges_out[name].clone();
    let mut messages = Vec::new();
    let error = tree
        .place_blocked_peer_set(
            &edge,
            group,
            Path::new("/some/path"),
            false,
            false,
            |request, message| {
                assert_eq!(request, &edge);
                messages.push(message);
            },
        )
        .unwrap_err();
    assert_eq!(error.code, "ERESOLVE");
    assert_eq!(error.message, "could not resolve");
    assert_eq!(messages, [snapshots()[snapshot].clone()]);
}

// place-dep.js:1036 is a peer request, so the harness skips legacy mode.
#[test]
fn existing_and_incoming_peers_are_fixed_at_root() {
    let packages = json!({
        "":{"name":"project","version":"1.2.3","dependencies":{"a":"1.x","d":"2.x"}},
        (A):{"name":"a","version":"1.0.1","peerDependencies":{"b":"1"}},
        (D):{"name":"d","version":"2.2.2","peerDependencies":{"b":"2"}},
        (B):{"name":"b","version":"2.2.2","peerDependencies":{"c":"2"}},
        (C):{"name":"c","version":"2.2.2"}
    });
    let mut tree = graph(packages.clone());
    let group = graph(json!({
        "":packages[A],
        (B):{"name":"b","version":"1.0.1","peerDependencies":{"c":"1"}},
        (C):{"name":"c","version":"1.0.1"}
    }));
    check_error(&mut tree, A, "b", &group, "direct");
    assert_graph(&tree, packages.clone(), false);
    let edge = tree.inventory.get(A).unwrap().edges_out["b"].clone();
    let policy = CanPlaceDep {
        explicit_request: true,
        ..Default::default()
    };
    let check = policy
        .check_group(&tree, tree.root().unwrap(), &edge, &group, |_| false)
        .unwrap();
    assert_eq!(check.placement, Placement::Conflict);
    assert_eq!(check.own, Placement::Conflict);
    let mut overridden = Vec::new();
    let mut warnings = Vec::new();
    let result = tree
        .place_blocked_peer_set(
            &edge,
            &group,
            Path::new("/some/path"),
            true,
            false,
            |request, warning| {
                overridden.push(request.clone());
                warnings.push(warning);
            },
        )
        .unwrap();
    assert!(result.is_none());
    assert_eq!(tree.edge_error(&edge), Some("INVALID"));
    assert_eq!(overridden, [edge]);
    assert_eq!(json!(warnings), snapshots()["warnings"]);
    assert_graph(&tree, packages, false);
}

fn check_indirect_conflict(deep: bool) {
    let mut packages = json!({
        "":{"name":"project","version":"1.2.3","dependencies":{"a":"1.x","d":"1.x"}},
        (A):{"name":"a","version":"1.0.1","dependencies":{"bb":"1"},"peerDependencies":{"c":"*"}},
        "node_modules/bb":{"name":"bb","version":"1.0.1","peerDependencies":{"c":"1"}}
    });
    if deep {
        packages["node_modules/bb"] = json!({
            "name":"bb","version":"1.0.1","dependencies":{"cc":"1"},"peerDependencies":{"c":"*"}
        });
        packages["node_modules/cc"] = json!({
            "name":"cc","version":"1.0.1","peerDependencies":{"dd":"1"}
        });
        packages["node_modules/dd"] = json!({
            "name":"dd","version":"1.0.1","peerDependencies":{"c":"1"}
        });
    }
    packages[C] = json!({"name":"c","version":"1.0.1"});
    packages[D] = json!({"name":"d","version":"1.1.1","peerDependencies":{"c":"1"}});
    let mut tree = graph(packages.clone());
    let dep = json!({"name":"d","version":"1.2.2","peerDependencies":{"b":"2"}});
    let group = graph(json!({
        "":packages[""], (D):dep,
        (B):{"name":"b","version":"2.2.2","peerDependencies":{"c":"2"}},
        (C):{"name":"c","version":"2.2.2"}
    }));
    let snapshot = if deep { "deep" } else { "indirect" };
    check_error(&mut tree, "", "d", &group, snapshot);
    assert_graph(&tree, packages.clone(), false);

    // The upstream runner reuses the tree mutated by force in the legacy case.
    let single = graph(json!({"":packages[""], (D):dep}));
    packages[D] = dep;
    for (candidate, legacy) in [(&group, false), (&single, true)] {
        let edge = tree.root().unwrap().edges_out["d"].clone();
        let (path, report) = tree
            .place_blocked_peer_set(
                &edge,
                candidate,
                Path::new("/some/path"),
                !legacy,
                legacy,
                |_, message| panic!("unexpected diagnostic {message}"),
            )
            .unwrap()
            .unwrap();
        assert_eq!(path, D);
        assert_eq!(report.placement, Placement::Replace);
        assert_eq!(report.own, Placement::Replace);
        assert!(report.conflicts.is_empty());
        assert_graph(&tree, packages.clone(), legacy);
        if !legacy {
            let missing = &tree.inventory.get(D).unwrap().edges_out["b"];
            assert_eq!(tree.edge_error(missing), Some("MISSING"));
        }
    }
}

// place-dep.js:1080
#[test]
fn conflict_on_indirect_peer() {
    check_indirect_conflict(false);
}

// place-dep.js:1146
#[test]
fn conflict_on_deep_peer() {
    check_indirect_conflict(true);
}

// npm/cli 7acc3775 lib/place-dep.js passes legacyPeerDeps to the newly
// placed Node. The virtual candidate already skipped the invalid peer spec.
#[test]
fn legacy_placement_skips_peer_validation_on_the_new_node() {
    let root = json!({"name":"project","dependencies":{"d":"1"}});
    let mut tree = graph(json!({"":root}));
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{
            "":root,
            (D):{"name":"d","version":"1.2.2","peerDependencies":{"b":31}}
        }
    }))
    .unwrap();
    let group = Arborist::new(".")
        .with_legacy_peer_deps(true)
        .load_inspection_tree(lock, None)
        .unwrap();
    let edge = tree.root().unwrap().edges_out["d"].clone();
    let (path, report) = tree
        .place_blocked_peer_set(
            &edge,
            &group,
            Path::new("/some/path"),
            false,
            true,
            |_, message| panic!("unexpected diagnostic {message}"),
        )
        .unwrap()
        .unwrap();
    assert_eq!(path, D);
    assert_eq!(report.placement, Placement::Ok);
    let node = tree.inventory.get(D).unwrap();
    assert_eq!(node.package["peerDependencies"]["b"], 31);
    assert!(node.edges_out.is_empty());
}
