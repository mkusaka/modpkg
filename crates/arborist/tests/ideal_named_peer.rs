//! npm/cli build-ideal-tree.js #queueNamedUpdates and #problemEdges.
//! Update installed providers held exclusively by peers.
use modpkg_arborist::{Arborist, EdgeType, InstallStrategy, Shrinkwrap, Tree};
use serde_json::{json, Value};

const HOST: &str = "node_modules/host";
const PLUGIN: &str = "node_modules/plugin";

fn packages() -> Value {
    json!({
        "":{"name":"app","dependencies":{"plugin":"1"}},
        (PLUGIN):{"version":"1.0.0","peerDependencies":{"host":"^1.0.0"}},
        (HOST):{"version":"1.0.0","peer":true,"resolved":"https://example.org/host-1.0.0.tgz"}
    })
}

fn locked(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"requires":true,"packages":packages
    }))
    .unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn named_update_refreshes_installed_peer_without_nesting_it() {
    let dir = tempfile::tempdir().unwrap();
    let prior = locked(packages());
    let root = prior.root().unwrap().package.clone();
    for strategy in [
        InstallStrategy::Hoisted,
        InstallStrategy::Shallow,
        InstallStrategy::Nested,
    ] {
        for prefer in [false, true] {
            let arb = Arborist::new(dir.path())
                .with_install_strategy(strategy)
                .with_prefer_dedupe(prefer);
            let unchanged = arb
                .build_ideal_tree_at(root.clone(), Some(&prior), &[], |_| unreachable!())
                .unwrap();
            assert_eq!(unchanged.inventory.get(HOST).unwrap().version(), "1.0.0");

            let mut calls = 0;
            let ideal = arb
                .with_named_update(true)
                .build_ideal_tree_at(root.clone(), Some(&prior), &["host".into()], |edge| {
                    calls += 1;
                    assert_eq!(edge.from, PLUGIN);
                    assert_eq!(edge.kind, EdgeType::Peer);
                    assert_eq!(edge.spec, "^1.0.0");
                    Ok(json!({
                        "name":"host","version":"1.2.3",
                        "resolved":"https://example.org/host-1.2.3.tgz"
                    }))
                })
                .unwrap();
            assert_eq!(calls, 1);
            assert_eq!(ideal.inventory.iter().len(), 3);
            let peer = &ideal.inventory.get(PLUGIN).unwrap().edges_out["host"];
            assert_eq!(peer.to.as_deref(), Some(HOST));
            assert!(ideal.edge_valid(peer));
            let lock = ideal.lockfile_v3().unwrap();
            assert_eq!(lock["packages"][HOST]["version"], "1.2.3");
            assert_eq!(lock["packages"][HOST]["peer"], true);
            assert_eq!(
                lock["packages"][HOST]["resolved"],
                "https://example.org/host-1.2.3.tgz"
            );
        }
    }
}

#[test]
fn named_update_does_not_install_a_missing_optional_peer() {
    let dir = tempfile::tempdir().unwrap();
    let mut data = packages();
    data.as_object_mut().unwrap().shift_remove(HOST);
    data[PLUGIN]["peerDependenciesMeta"] = json!({"host":{"optional":true}});
    let prior = locked(data);
    let ideal = Arborist::new(dir.path())
        .with_named_update(true)
        .build_ideal_tree_at(
            prior.root().unwrap().package.clone(),
            Some(&prior),
            &["host".into()],
            |_| unreachable!(),
        )
        .unwrap();
    assert!(ideal.inventory.get(HOST).is_none());
}

#[test]
fn named_update_respects_a_direct_provider_pin() {
    let dir = tempfile::tempdir().unwrap();
    let mut data = packages();
    data[""]["dependencies"]["host"] = json!("1.0.0");
    let prior = locked(data);
    let ideal = Arborist::new(dir.path())
        .with_named_update(true)
        .build_ideal_tree_at(
            prior.root().unwrap().package.clone(),
            Some(&prior),
            &["host".into()],
            |edge| {
                assert_eq!(edge.from, "");
                assert_eq!(edge.spec, "1.0.0");
                Ok(prior.inventory.get(HOST).unwrap().package.clone())
            },
        )
        .unwrap();
    assert_eq!(ideal.inventory.get(HOST).unwrap().version(), "1.0.0");
}

const SECOND: &str = "node_modules/second";

fn shared(second: &str) -> Value {
    let mut data = packages();
    data[""]["dependencies"]["second"] = json!("1");
    data[SECOND] = json!({"version":"1.0.0","peerDependencies":{"host":second}});
    data
}

// npm/cli lib/can-place-dep.js checkCanPlaceCurrent and lib/node.js
// canReplaceWith. An upgrade may keep a shared slot only if both ranges
// accept the same candidate. A valid current version survives a conflict.
#[test]
fn named_update_checks_both_mandatory_peer_ranges() {
    let dir = tempfile::tempdir().unwrap();
    for (range, narrow, expected) in [
        ("1.x", "1.9.0", "1.9.0"),
        ("~1.0.0", "1.0.2", "1.0.2"),
        ("1.0.0", "1.0.0", "1.0.0"),
    ] {
        let prior = locked(shared(range));
        let mut requests = Vec::new();
        let tree = Arborist::new(dir.path())
            .with_named_update(true)
            .build_ideal_tree_at(
                prior.root().unwrap().package.clone(),
                Some(&prior),
                &["host".into()],
                |edge| {
                    assert_eq!(edge.kind, EdgeType::Peer);
                    assert_eq!(edge.name, "host");
                    requests.push(edge.from.clone());
                    let version = match edge.from.as_str() {
                        PLUGIN => "1.9.0",
                        SECOND => narrow,
                        _ => panic!("unexpected request {edge:?}"),
                    };
                    Ok(json!({
                        "name":"host","version":version,
                        "resolved":format!("https://example.org/host-{version}.tgz")
                    }))
                },
            )
            .unwrap();
        // Once a candidate wins, the remaining valid requests reuse
        // that placement instead of fetching the same release again.
        if expected == "1.9.0" {
            assert_eq!(requests, [PLUGIN]);
        } else {
            assert_eq!(requests, [PLUGIN, SECOND]);
        }
        assert_eq!(tree.inventory.iter().len(), 4);
        let host = tree.inventory.get(HOST).unwrap();
        assert_eq!(host.version(), expected);
        assert_eq!(host.edges_in.len(), 2);
        for owner in [PLUGIN, SECOND] {
            let peer = &tree.inventory.get(owner).unwrap().edges_out["host"];
            assert_eq!(peer.to.as_deref(), Some(HOST));
            assert!(tree.edge_valid(peer));
        }
        let lock = tree.lockfile_v3().unwrap();
        assert_eq!(lock["packages"][HOST]["peer"], true);
        assert_eq!(
            lock["packages"][HOST]["resolved"],
            format!("https://example.org/host-{expected}.tgz")
        );
    }
}

#[test]
fn named_update_leaves_mixed_requests_to_the_ordinary_edge() {
    let dir = tempfile::tempdir().unwrap();
    let mut data = shared("1.0.0");
    data[SECOND] = json!({"version":"1.0.0","dependencies":{"host":"1.0.0"}});
    data[HOST].as_object_mut().unwrap().shift_remove("peer");
    let prior = locked(data);
    let mut requests = Vec::new();
    let tree = Arborist::new(dir.path())
        .with_named_update(true)
        .build_ideal_tree_at(
            prior.root().unwrap().package.clone(),
            Some(&prior),
            &["host".into()],
            |edge| {
                requests.push(edge.from.clone());
                assert_eq!(edge.kind, EdgeType::Prod);
                Ok(prior.inventory.get(HOST).unwrap().package.clone())
            },
        )
        .unwrap();
    assert_eq!(requests, [SECOND]);
    assert_eq!(tree.inventory.get(HOST).unwrap().version(), "1.0.0");
}

// npm/cli 7acc3775 lib/arborist/build-ideal-tree.js #problemEdges and
// lib/node.js canReplaceWith. npm 11.21.3 buildIdealTree({update:['host']})
// honors the optional consumer's range on an existing required provider.
#[test]
fn named_update_refreshes_a_required_provider_shared_with_an_optional_peer() {
    let dir = tempfile::tempdir().unwrap();
    // npm 11.21.3 #queueNamedUpdates treats a workspace map with no
    // matches and an empty override object like an ordinary project.
    for (range, expected, workspaces) in [
        ("1.x", "1.9.0", None),
        ("~1.0.0", "1.0.2", None),
        ("1.0.0", "1.0.0", None),
        ("1.x", "1.9.0", Some(json!([]))),
        ("~1.0.0", "1.0.2", Some(json!({"packages":[]}))),
        ("1.x", "1.9.0", Some(json!(["absent/*"]))),
    ] {
        let mut data = shared(range);
        if let Some(patterns) = workspaces {
            data[""]["workspaces"] = patterns;
            data[""]["overrides"] = json!({});
        }
        data[SECOND]["peerDependenciesMeta"] = json!({"host":{"optional":true}});
        let prior = locked(data);
        let mut calls = 0;
        let tree = Arborist::new(dir.path())
            .with_named_update(true)
            .build_ideal_tree_at(
                prior.root().unwrap().package.clone(),
                Some(&prior),
                &["host".into()],
                |edge| {
                    calls += 1;
                    assert!(edge.peer());
                    assert_eq!(edge.name, "host");
                    let version = if edge.optional() { expected } else { "1.9.0" };
                    Ok(json!({
                        "name":"host","version":version,
                        "resolved":format!("https://example.org/host-{version}.tgz")
                    }))
                },
            )
            .unwrap();
        assert!(calls > 0);
        assert_eq!(tree.inventory.get(HOST).unwrap().version(), expected);
        for owner in [PLUGIN, SECOND] {
            let peer = &tree.inventory.get(owner).unwrap().edges_out["host"];
            assert_eq!(peer.to.as_deref(), Some(HOST));
            assert!(tree.edge_valid(peer));
        }
        let lock = tree.lockfile_v3().unwrap();
        assert_eq!(lock["packages"][HOST]["peer"], true);
        assert!(lock["packages"][HOST].get("optional").is_none());
    }
}

// npm/cli 7acc3775 #queueNamedUpdates and #problemEdges skip workspace
// providers themselves. A separate member does not pin a root peer group.
#[test]
fn named_peer_updates_ignore_an_unrelated_workspace() {
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let member = json!({"name":"tools","version":"1.0.0"});
    fs::create_dir(dir.path().join("tools")).unwrap();
    fs::write(dir.path().join("tools/package.json"), member.to_string()).unwrap();
    for optional in [false, true] {
        let mut data = shared("1.x");
        if optional {
            data[SECOND]["peerDependenciesMeta"] = json!({"host":{"optional":true}});
        }
        data[""]["workspaces"] = json!(["tools"]);
        data["tools"] = member.clone();
        data["node_modules/tools"] = json!({"link":true,"resolved":"tools"});
        let root = data[""].clone();
        let prior = locked(data);
        let tree = Arborist::new(dir.path())
            .with_named_update(true)
            .build_ideal_tree_at(root, Some(&prior), &["host".into()], |edge| {
                assert!(edge.peer());
                assert_eq!(edge.name, "host");
                Ok(json!({
                    "name":"host","version":"1.9.0",
                    "resolved":"https://example.org/host-1.9.0.tgz"
                }))
            })
            .unwrap();
        assert_eq!(tree.inventory.get(HOST).unwrap().version(), "1.9.0");
        assert!(tree.is_workspace(tree.inventory.get("tools").unwrap()));
        for owner in [PLUGIN, SECOND] {
            let peer = &tree.inventory.get(owner).unwrap().edges_out["host"];
            assert_eq!(peer.to.as_deref(), Some(HOST));
            assert!(tree.edge_valid(peer));
        }
    }
}

// npm/cli 7acc3775 #queueNamedUpdates + #problemEdges. A package
// reachable only through peers can itself use a project dependency.
#[test]
fn named_peer_updates_preserve_independent_production_pins() {
    let dir = tempfile::tempdir().unwrap();
    for shared_host in [false, true] {
        for retains_child in [false, true] {
            let mut data = if shared_host {
                shared("1.x")
            } else {
                packages()
            };
            data[""]["dependencies"]["helper"] = json!("1.0.0");
            data[HOST]["dependencies"] = json!({"helper":"^1"});
            data["node_modules/helper"] = json!({"version":"1.0.0"});
            let prior = locked(data);
            let root = prior.root().unwrap().package.clone();
            let tree = Arborist::new(dir.path())
                .with_named_update(true)
                .build_ideal_tree_at(root, Some(&prior), &["host".into()], |edge| {
                    assert_eq!(edge.kind, EdgeType::Peer);
                    assert_eq!(edge.name, "host");
                    let mut host = json!({
                        "name":"host","version":"1.9.0",
                        "resolved":"https://example.org/host-1.9.0.tgz"
                    });
                    if retains_child {
                        host["dependencies"] = json!({"helper":"1.x"});
                    }
                    Ok(host)
                })
                .unwrap();
            let host = tree.inventory.get(HOST).unwrap();
            assert_eq!(host.version(), "1.9.0");
            assert_eq!(host.edges_out.contains_key("helper"), retains_child);
            let helper = tree.inventory.get("node_modules/helper").unwrap();
            assert_eq!(helper.version(), "1.0.0");
            assert_eq!(helper.edges_in.len(), if retains_child { 2 } else { 1 });
            let lock = tree.lockfile_v3().unwrap();
            assert_eq!(lock["packages"][HOST]["peer"], true);
            assert!(lock["packages"]["node_modules/helper"].get("peer").is_none());
        }
    }
}
