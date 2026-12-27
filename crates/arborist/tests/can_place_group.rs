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
