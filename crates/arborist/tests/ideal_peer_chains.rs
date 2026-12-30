//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js, "more peer dep conflicts".
//! Registry inputs come from test/fixtures/registry-mocks/content/isaacs/*.min.json.
//! Expected locations, versions, peer flags and invalid edges are projections
//! of TAP's force snapshots. The default and strict snapshots use the same
//! projection when present. No snapshot is used to select a package.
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
            if case["error"] == true && !force || strict && case["strictError"] == true {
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
fn forced_peer_cycle_does_not_mask_intersecting_ranges() {
    // Both ranges can accept a@3, so a@1 is not a forced winner. The
    // fixture deliberately has no a@3 that could repair the conflict.
    let dir = tempfile::tempdir().unwrap();
    let result = Arborist::new(dir.path())
        .with_force_peer_deps(true)
        .build_ideal_tree_at(
            json!({"dependencies":{"a":"1 || 3","b":"1"}}),
            None,
            &[],
            |edge| {
                let (name, spec) = match edge.name.as_str() {
                    "a" => ("b", "1"),
                    "b" => ("c", "1"),
                    "c" => ("a", "2 || 3"),
                    _ => panic!("{edge:?}"),
                };
                let version = if edge.spec == "2 || 3" {
                    "2.0.0"
                } else {
                    "1.0.0"
                };
                Ok(json!({
                    "name":edge.name,"version":version,
                    "peerDependencies":{(name):spec}
                }))
            },
        );
    assert_eq!(result.err().unwrap().code, "ERESOLVE");
}

// Registry mocks content/test/{a,b}.json. @test/a@1.2.0 initially satisfies
// the dev request. @test/b@1.1.0 requires a replacement at the same path,
// retiring the previous version's optional peers along with it.
#[test]
fn detached_top_level_peer_replacement() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/ideal-peer-chains.json")).unwrap();
    for (strict, force) in [(true, false), (false, true), (false, false)] {
        let dir = tempfile::tempdir().unwrap();
        let root = json!({"devDependencies":{"@test/a":"^1.1.0","@test/b":"1.1.0"}});
        let mut requested = vec![];
        let tree = Arborist::new(dir.path())
            .with_strict_peer_deps(strict)
            .with_force_peer_deps(force)
            .build_ideal_tree_at(root, None, &[], |edge| {
                let pkg = fixture["registry"][&edge.name]
                    .as_array()
                    .unwrap()
                    .iter()
                    .rev()
                    .find(|pkg| satisfies(pkg["version"].as_str().unwrap(), &edge.spec))
                    .unwrap();
                if edge.name == "@test/a" {
                    requested.push(pkg["version"].as_str().unwrap().to_owned());
                }
                Ok(pkg.clone())
            })
            .unwrap();
        assert_eq!(requested.first().unwrap(), "1.2.0");
        assert_eq!(requested.last().unwrap(), "1.1.0");
        assert_eq!(tree.inventory.iter().len(), 3);
        assert_eq!(tree.peer_overrides().count(), 0);
        let flags = tree.calc_dep_flags(Flags::default());
        for loc in ["node_modules/@test/a", "node_modules/@test/b"] {
            let node = tree.inventory.get(loc).unwrap();
            assert_eq!(node.version(), "1.1.0");
            assert!(flags[loc].dev && !flags[loc].peer);
            for edge in node.edges_out.values() {
                assert!(tree.edge_valid(edge), "{edge:?}");
            }
        }
        let a = tree.inventory.get("node_modules/@test/a").unwrap();
        assert!(!a.edges_out.contains_key("underscore"));
        assert_eq!(a.edges_out["uniq"].spec, "^1.0.0");
        assert_eq!(a.edges_out["lodash"].spec, "^4.17.0");
        assert_eq!(a.edges_out["@test/b"].spec, "1.1.0");
        assert_eq!(a.edges_out["@test/c"].spec, "1.1.0");
    }
}

// The self dependency is the project, never the same-name registry package.
// npm's two forced trees contain D -> E -> (self A) and A -> B -> C -> (self D).
#[test]
fn conflict_on_root_edge() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/ideal-peer-chains.json")).unwrap();
    for (own, chain) in [("a", &["d", "e"][..]), ("d", &["a", "b", "c"][..])] {
        let name = format!("{PREFIX}{own}");
        let direct = format!("{PREFIX}{}", chain[0]);
        let root = json!({
            "name":name,"version":"2.3.4",
            "dependencies":{(name.clone()):"file:.",(direct):"1"}
        });
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("package.json"), root.to_string()).unwrap();
        for (strict, force) in [(true, false), (false, true), (false, false)] {
            let result = Arborist::new(dir.path())
                .with_strict_peer_deps(strict)
                .with_force_peer_deps(force)
                .build_ideal_tree_from_disk(&[], |edge| {
                    assert_ne!(edge.name, name, "must not replace the project");
                    assert_eq!(edge.spec, "1");
                    Ok(fixture["registry"][&edge.name][0].clone())
                });
            if !force {
                assert_eq!(result.err().unwrap().code, "ERESOLVE");
                continue;
            }
            let tree = result.unwrap();
            let flags = tree.calc_dep_flags(Flags::default());
            assert_eq!(tree.inventory.iter().len(), chain.len() + 2);
            let own_path = location(own);
            let link = tree.inventory.get(&own_path).unwrap();
            assert_eq!(link.target.as_deref(), Some(""));
            assert_eq!(link.version(), "2.3.4");
            let mut previous = String::new();
            for (index, part) in chain.iter().enumerate() {
                let loc = location(part);
                let node = tree.inventory.get(&loc).unwrap();
                assert_eq!(node.version(), "1.0.0");
                assert_eq!(flags[loc.as_str()].peer, index > 0);
                let incoming = &tree.inventory.get(&previous).unwrap().edges_out[&node.name];
                assert_eq!(incoming.to.as_ref(), Some(&loc));
                assert!(tree.edge_valid(incoming));
                previous = loc;
            }
            let conflict = &tree.inventory.get(&previous).unwrap().edges_out[&name];
            assert!(!tree.edge_valid(conflict));
            assert_eq!(conflict.to.as_ref(), Some(&own_path));
            assert_eq!(tree.peer_overrides().count(), 1);
        }
    }
}

#[test]
fn orphan_cycle_cannot_authorize_a_forced_override() {
    let dir = tempfile::tempdir().unwrap();
    let lock = json!({
        "lockfileVersion":3,
        "packages":{
            "":{"dependencies":{"a":"1"}},
            "node_modules/a":{"version":"1.0.0"},
            "node_modules/b":{"version":"1.0.0","peerDependencies":{"a":"2","c":"1"}},
            "node_modules/c":{"version":"1.0.0","peerDependencies":{"b":"1"}}
        }
    });
    fs::write(dir.path().join("package-lock.json"), lock.to_string()).unwrap();
    let tree = Arborist::new(dir.path()).load_virtual().unwrap();
    let node = tree.inventory.get("node_modules/b").unwrap();
    assert!(!tree.edge_valid(&node.edges_out["a"]));
    assert!(tree.edge_valid(&node.edges_out["c"]));
    assert_eq!(tree.peer_overrides().count(), 0);
}

// npm/cli 7acc3775 build-ideal-tree.js "more peer dep conflicts" and
// lib/dep-valid.js range handling. npm 11.21.3 loadVirtual resolves the
// project link through the target version for ordinary and peer requests.
#[test]
fn explicit_project_link_supplies_compatible_consumers() {
    use modpkg_arborist::Shrinkwrap;

    for field in ["dependencies", "peerDependencies", "optionalDependencies"] {
        for (declared, spec) in [(true, "1"), (true, "2"), (false, "1")] {
            let mut root = json!({
                "name":"root","version":"1.0.0","dependencies":{"plugin":"*"}
            });
            if declared {
                root["dependencies"]["root"] = json!("file:.");
            }
            let lock = Shrinkwrap::from_json(json!({
                "lockfileVersion":3,"packages":{
                    "":root,
                    "node_modules/root":{"link":true,"resolved":""},
                    "node_modules/plugin":{"version":"1.0.0",(field):{"root":spec}}
                }
            }))
            .unwrap();
            let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
            let plugin = tree.inventory.get("node_modules/plugin").unwrap();
            let edge = &plugin.edges_out["root"];
            assert_eq!(edge.to.as_deref(), Some("node_modules/root"));
            // Modpkg additionally requires the root manifest to opt in.
            assert_eq!(tree.edge_valid(edge), declared && spec == "1");
        }
    }
}

// npm/cli 7acc3775 lib/commands/ci.js and build-ideal-tree.js "conflict
// on root edge". npm 11.21.3 ci --dry-run --offline plans exactly two
// additions and never requests a second copy of the root package.
#[test]
fn frozen_project_link_satisfies_the_plugins_request() {
    let tmp = tempfile::tempdir().unwrap();
    let project = json!({
        "name":"root","version":"1.0.0","dependencies":{"root":"file:.","plugin":"*"}
    });
    fs::write(tmp.path().join("package.json"), project.to_string()).unwrap();
    let path = tmp.path().join("package-lock.json");
    for kind in ["dependencies", "peerDependencies", "optionalDependencies"] {
        let lock = json!({
            "lockfileVersion":3,"packages":{
                "":project,
                "node_modules/root":{"link":true,"resolved":""},
                "node_modules/plugin":{
                    "version":"1.0.0",(kind):{"root":"1"},
                    "resolved":"https://registry.npmjs.org/plugin/-/plugin-1.0.0.tgz",
                    "integrity":"sha512-fixture"
                }
            }
        });
        fs::write(&path, lock.to_string()).unwrap();
        let tree = Arborist::new(tmp.path()).frozen_tree().unwrap();
        let plugin = tree.inventory.get("node_modules/plugin").unwrap();
        let link = tree.inventory.get("node_modules/root").unwrap();
        assert_eq!(tree.inventory.iter().len(), 3);
        assert_eq!(link.target.as_deref(), Some(""));
        assert!(tree.edge_valid(&plugin.edges_out["root"]));
        assert_eq!(fs::read_to_string(&path).unwrap(), lock.to_string());
    }
}
