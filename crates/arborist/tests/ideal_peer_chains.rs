//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js, "more peer dep conflicts".
//! Registry inputs come from test/fixtures/registry-mocks/content/isaacs/*.min.json.
//! Expected locations, versions, peer flags and invalid edges are projections
//! of TAP's force snapshots. Successful default and strict snapshots for these
//! scenarios have the same projection. No snapshot is used to select a package.
use modpkg_arborist::{Arborist, Flags};
use modpkg_node_semver::satisfies;
use serde_json::{json, Value};
use std::fs;

const PREFIX: &str = "@isaacs/testing-peer-dep-conflict-chain-";

fn location(path: &str) -> String {
    path.split('/')
        .map(|name| format!("node_modules/{PREFIX}{name}"))
        .collect::<Vec<_>>()
        .join("/")
}

#[test]
fn overlapping_peer_chains() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/ideal-peer-chains.json")).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let mut root = json!({"dependencies":{}});
        for (name, spec) in case["deps"].as_object().unwrap() {
            root["dependencies"][format!("{PREFIX}{name}")] = spec.clone();
        }
        let add: Vec<_> = case["add"]
            .as_str()
            .map(|request| format!("{PREFIX}{request}"))
            .into_iter()
            .collect();
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("package.json"), root.to_string()).unwrap();
        for (strict, force) in [(true, false), (false, true), (false, false)] {
            let mode = format!("{} strict={strict} force={force}", case["name"]);
            let arb = Arborist::new(dir.path())
                .with_strict_peer_deps(strict)
                .with_force_peer_deps(force);
            let result = arb.build_ideal_tree_from_disk(&add, |edge| {
                let versions = fixture["registry"][&edge.name].as_array().unwrap();
                let pkg = versions
                    .iter()
                    .rev()
                    .find(|pkg| satisfies(pkg["version"].as_str().unwrap(), &edge.spec))
                    .unwrap_or_else(|| panic!("{mode}: {edge:?}"));
                Ok(pkg.clone())
            });
            if case["error"] == true && !force {
                assert_eq!(result.err().unwrap().code, "ERESOLVE", "{mode}");
                continue;
            }
            let tree = result.unwrap_or_else(|e| panic!("{mode}: {e:?}"));
            let flags = tree.calc_dep_flags(Flags::default());
            let expected = case["tree"].as_object().unwrap();
            assert_eq!(tree.inventory.iter().len(), expected.len() + 1, "{mode}");
            let conflicts: usize = expected
                .values()
                .map(|n| n["invalid"].as_array().unwrap().len())
                .sum();
            assert_eq!(tree.peer_overrides().count(), conflicts, "{mode}");
            for (path, meta) in expected {
                let loc = location(path);
                let node = tree
                    .inventory
                    .get(&loc)
                    .unwrap_or_else(|| panic!("{mode}: missing {loc}"));
                assert_eq!(meta["version"], node.version(), "{mode}: {loc}");
                assert_eq!(meta["peer"], flags[loc.as_str()].peer, "{mode}: {loc}");
                let invalid: Vec<_> = node
                    .edges_out
                    .values()
                    .filter(|edge| !tree.edge_valid(edge))
                    .map(|edge| {
                        assert!(edge.peer() && edge.to.is_some(), "{mode}: {edge:?}");
                        edge.name.strip_prefix(PREFIX).unwrap()
                    })
                    .collect();
                assert_eq!(meta["invalid"], json!(invalid), "{mode}: {loc}");
            }
        }
    }
}

#[test]
fn forced_peer_cycle_needs_an_explicit_opening_conflict() {
    // Keep the existing conservative behavior for transitive conflicts
    // without a disjoint pair of project requests. A requires B1 and C1
    // requires A2, but B1 remains compatible.
    let dir = tempfile::tempdir().unwrap();
    let result = Arborist::new(dir.path())
        .with_force_peer_deps(true)
        .build_ideal_tree_at(
            json!({"dependencies":{"a":"1","b":"1"}}),
            None,
            &[],
            |edge| {
                let (name, spec) = match edge.name.as_str() {
                    "a" => ("b", "1"),
                    "b" => ("c", "1"),
                    "c" => ("a", "2"),
                    _ => panic!("{edge:?}"),
                };
                Ok(json!({
                    "name":edge.name,"version":format!("{}.0.0", edge.spec),
                    "peerDependencies":{(name):spec}
                }))
            },
        );
    assert_eq!(result.err().unwrap().code, "ERESOLVE");
}
