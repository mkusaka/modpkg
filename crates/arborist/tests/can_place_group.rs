//! Inputs and conflict snapshots translated from npm/cli at 7acc37758c66,
//! workspaces/arborist/test/can-place-dep.js (basic placement check tests).
use modpkg_arborist::{Arborist, CanPlaceDep, EdgeType, Error, Shrinkwrap, Tree};
use serde_json::{json, Value};

fn tree(packages: &Value) -> Tree {
    let data = json!({"lockfileVersion":3,"packages":packages});
    let lock = Shrinkwrap::from_json(data).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn placement_matrix() {
    let source = include_str!("fixtures/can-place-dep.json");
    let cases: Vec<Value> = serde_json::from_str(source).unwrap();
    assert_eq!(cases.len(), 50);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let installed = tree(&case["tree"]);
        let target = case["target"].as_str().unwrap();
        let from = case["from"].as_str().unwrap();
        let entry = case["entry"].as_str().unwrap();
        let parent = installed.inventory.get(from).unwrap();
        let target = installed.inventory.get(target).unwrap();
        let edge = &parent.edges_out[entry];

        let mut packages = case["group"].clone();
        packages[""] = parent.package.clone();
        let mut group = tree(&packages);
        if case["error"] == true {
            let location = format!("node_modules/{entry}");
            let mut dep = group.inventory.get(&location).unwrap().clone();
            dep.errors.push(Error::new("EFETCH", "uh oh"));
            group.inventory.add(dep);
        }
        let policy = CanPlaceDep {
            prefer_dedupe: case["dedupe"] == true,
            explicit_request: case["explicit"] == true,
            force_peer_deps: false,
        };
        let report = policy
            .check_group(&installed, target, edge, &group, |candidate| {
                case["vulnerable"].as_array().is_some_and(|ids| {
                    let id = format!("{}@{}", candidate.name, candidate.version());
                    ids.iter().any(|item| item.as_str() == Some(id.as_str()))
                })
            })
            .unwrap();
        assert_eq!(case["expect"], report.placement.description(), "{name}");
        if let Some(own) = case["self"].as_str() {
            assert_eq!(own, report.own.description(), "{name}");
        }
        let mut conflicts = Vec::new();
        for conflict in report.conflicts {
            let edge = conflict.edge;
            assert_eq!(edge.kind, EdgeType::Peer, "{name}");
            conflicts.push(json!([
                "CONFLICT",
                conflict.own.description(),
                edge.name,
                conflict.version,
                edge.from,
                "peer",
                edge.name,
                edge.spec
            ]));
        }
        assert_eq!(Value::Array(conflicts), case["conflicts"], "{name}");
    }
}

// npm/cli 7acc3775 test/can-place-dep.js "cycle of peers hanging off
// entry node" + "peer all the way down, conflict but not ours".
// Two paths conflict below the first level, flanking a direct conflict.
#[test]
fn conflict_children_follow_breadth_first_peer_order() {
    use modpkg_arborist::Placement::{Conflict, Ok};
    let installed = tree(&json!({
        "":{"name":"project","dependencies":{"a":"1","c":"1","x":"1","y":"1"}}
    }));
    let target = installed.inventory.get("").unwrap();
    let edge = &target.edges_out["a"];
    for cycle in [false, true] {
        for reverse in [false, true] {
            let peers = if reverse {
                json!({"d":"1","c":"2","b":"1"})
            } else {
                json!({"b":"1","c":"2","d":"1"})
            };
            let mut packages = json!({
                "":{"name":"group"},
                "node_modules/a":{"version":"1.0.0","peerDependencies":peers},
                "node_modules/b":{"version":"1.0.0","peerDependencies":{"x":"2"}},
                "node_modules/c":{"version":"2.0.0"},
                "node_modules/d":{"version":"1.0.0","peerDependencies":{"y":"2"}},
                "node_modules/x":{"version":"2.0.0"},
                "node_modules/y":{"version":"2.0.0"}
            });
            if cycle {
                packages["node_modules/b"]["peerDependencies"]["a"] = json!("1");
            }
            let group = tree(&packages);
            let report = CanPlaceDep::default()
                .check_group(&installed, target, edge, &group, |_| false)
                .unwrap();
            assert_eq!(report.placement, Conflict);
            assert_eq!(report.own, Ok);
            let names: Vec<_> = report
                .conflicts
                .iter()
                .map(|conflict| conflict.edge.name.as_str())
                .collect();
            if reverse {
                assert_eq!(names, ["d", "c", "b", "y", "x"]);
            } else {
                assert_eq!(names, ["b", "c", "d", "x", "y"]);
            }
            let own: Vec<_> = report.conflicts.iter().map(|item| item.own).collect();
            assert_eq!(own, [Ok, Conflict, Ok, Conflict, Conflict]);
        }
    }
}

// npm/cli 7acc3775 lib/can-place-dep.js checkCanPlace exempts the
// requesting edge from the target constraint. Keep this identity on clone.
#[test]
fn owned_entry_preserves_the_target_edge_exception() {
    use modpkg_arborist::Placement::{Conflict, Ok};
    let installed = tree(&json!({
        "":{"dependencies":{"leaf":"1","owner":"1"}},
        "node_modules/owner":{"version":"1.0.0","dependencies":{"leaf":"2"}}
    }));
    let group = tree(&json!({"":{},"node_modules/leaf":{"version":"2.0.0"}}));
    let target = installed.root().unwrap();
    for (from, expected) in [("", Ok), ("node_modules/owner", Conflict)] {
        let owner = installed.inventory.get(from).unwrap();
        let request = &owner.edges_out["leaf"];
        let owned = request.clone();
        for edge in [request, &owned] {
            let report = CanPlaceDep::default()
                .check_group(&installed, target, edge, &group, |_| false)
                .unwrap();
            assert_eq!(report.placement, expected);
            assert_eq!(report.own, expected);
        }
    }
}
