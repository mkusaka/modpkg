// Lock reuse and update regressions for the registry-only ideal tree.
use modpkg_arborist::{Arborist, Shrinkwrap, Tree};
use serde_json::json;

fn existing() -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"dependencies":{"a":"1","b":"1"}},
        "node_modules/a":{"version":"1.0.0","dependencies":{"shared":"1","child":"1"}},
        "node_modules/b":{"version":"1.0.0","dependencies":{"shared":"1"}},
        "node_modules/shared":{"version":"1.2.0"},
        "node_modules/child":{"version":"1.1.0"}
    }}))
    .unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn unchanged_dependencies_reuse_lock_without_network() {
    let tree = existing();
    let root = tree.root().unwrap().package.clone();
    let ideal = Arborist::build_ideal_tree_with_lock(root, Some(&tree), |_| {
        panic!("unexpected registry call")
    })
    .unwrap();
    assert_eq!(ideal.lockfile_v3().unwrap(), tree.lockfile_v3().unwrap());
}

#[test]
fn removed_dependencies_prune_only_unreachable_nodes() {
    let tree = existing();
    let root = json!({"dependencies":{"b":"1"}});
    let ideal = Arborist::build_ideal_tree_with_lock(root, Some(&tree), |_| {
        panic!("unexpected registry call")
    })
    .unwrap();
    assert_eq!(ideal.inventory.iter().len(), 3);
    assert!(ideal.inventory.get("node_modules/b").is_some());
    assert_eq!(
        ideal
            .inventory
            .get("node_modules/shared")
            .unwrap()
            .edges_in
            .len(),
        1
    );
    assert_eq!(tree.inventory.iter().len(), 5);
}

#[test]
fn change_one_range_keeps_the_rest_locked() {
    let tree = existing();
    let root = json!({"dependencies":{"a":"2","b":"1"}});
    let ideal = Arborist::build_ideal_tree_with_lock(root, Some(&tree), |edge| {
        assert_eq!(edge.name, "a");
        Ok(json!({"name":"a","version":"2.0.0"}))
    })
    .unwrap();
    assert_eq!(
        ideal
            .inventory
            .get("node_modules/a")
            .unwrap()
            .version
            .as_deref(),
        Some("2.0.0")
    );
    assert!(ideal.inventory.get("node_modules/child").is_none());
    assert!(ideal.inventory.get("node_modules/shared").is_some());
}

#[test]
fn explicit_update_refreshes_matching_versions() {
    let tree = existing();
    let root = tree.root().unwrap().package.clone();
    let ideal =
        Arborist::build_ideal_tree_with_updates(root, Some(&tree), &["a".to_owned()], |edge| {
            assert_eq!(edge.name, "a");
            Ok(json!({"name":"a","version":"1.3.0"}))
        })
        .unwrap();
    assert_eq!(
        ideal
            .inventory
            .get("node_modules/a")
            .unwrap()
            .version
            .as_deref(),
        Some("1.3.0")
    );
    assert_eq!(
        ideal
            .inventory
            .get("node_modules/b")
            .unwrap()
            .version
            .as_deref(),
        Some("1.0.0")
    );
    assert!(ideal.inventory.get("node_modules/child").is_none());
}

#[test]
fn peer_group_cycle_and_missing_optional_peer() {
    let root = json!({"dependencies":{"plugin":"1"}});
    let tree=Arborist::build_ideal_tree(root,|edge|{
        Ok(match edge.name.as_str(){
            "plugin"=>json!({"name":"plugin","version":"1.0.0","peerDependencies":{"host":"2","extra":"1"},"peerDependenciesMeta":{"extra":{"optional":true}}}),
            "host"=>json!({"name":"host","version":"2.0.0","peerDependencies":{"plugin":"1"}}),
            _=>panic!("optional peer should not be installed"),
        })
    }).unwrap();
    assert_eq!(tree.inventory.iter().len(), 3);
    let lock = tree.lockfile_v3().unwrap();
    assert_eq!(lock["packages"]["node_modules/host"]["peer"], true);
    assert_eq!(
        tree.inventory.get("node_modules/plugin").unwrap().edges_out["host"]
            .to
            .as_deref(),
        Some("node_modules/host")
    );
}

#[test]
fn nested_peer_group_does_not_override_the_root_provider() {
    let root = json!({"dependencies":{"host":"1","branch":"1"}});
    let tree = Arborist::build_ideal_tree(root, |edge| {
        Ok(match (edge.name.as_str(), edge.spec.as_str()) {
            ("branch", _) => {
                json!({"name":"branch","version":"1.0.0","dependencies":{"plugin":"1"}})
            }
            ("plugin", _) => {
                json!({"name":"plugin","version":"1.0.0","peerDependencies":{"host":"2"}})
            }
            ("host", "1") => json!({"name":"host","version":"1.0.0"}),
            ("host", "2") => json!({"name":"host","version":"2.0.0"}),
            _ => panic!("unexpected request"),
        })
    })
    .unwrap();
    assert_eq!(
        tree.inventory
            .get("node_modules/host")
            .unwrap()
            .version
            .as_deref(),
        Some("1.0.0")
    );
    let plugin = tree
        .inventory
        .get("node_modules/branch/node_modules/plugin")
        .unwrap();
    assert_eq!(
        plugin.edges_out["host"].to.as_deref(),
        Some("node_modules/branch/node_modules/host")
    );
}

#[test]
fn incompatible_direct_peer_is_a_conflict() {
    let root = json!({"dependencies":{"host":"1","plugin":"1"}});
    let err = Arborist::build_ideal_tree(root, |edge| {
        Ok(match edge.name.as_str() {
            "plugin" => json!({"name":"plugin","version":"1.0.0","peerDependencies":{"host":"2"}}),
            "host" => json!({"name":"host","version":"1.0.0"}),
            _ => panic!("unexpected request"),
        })
    })
    .unwrap_err();
    assert_eq!(err.code, "ERESOLVE");
}

#[test]
fn fresh_placements_match_a_full_virtual_reload() {
    let mut root = json!({"dependencies":{}});
    for i in 0..256 {
        root["dependencies"][format!("dep-{i}")] = json!("1");
    }
    let ideal = Arborist::build_ideal_tree(root, |edge| {
        let mut pkg = json!({"name":edge.name,"version":"1.0.0"});
        if let Some(idx) = edge.name.strip_prefix("dep-") {
            let i: usize = idx.parse().unwrap();
            pkg["dependencies"] =
                json!({"common":if i.is_multiple_of(2){"1"}else{"2"},format!("dep-{}",(i+1)%256):"1"});
        } else if edge.spec == "2" {
            pkg["version"] = json!("2.0.0");
        }
        Ok(pkg)
    })
    .unwrap();
    let reload = Arborist::load_from_shrinkwrap(
        Shrinkwrap::from_json(ideal.lockfile_v3().unwrap()).unwrap(),
        None,
    )
    .unwrap();
    for (loc, node) in ideal.inventory.iter() {
        let other = reload.inventory.get(loc).unwrap();
        assert_eq!(node.edges_out, other.edges_out);
        let mut incoming = node.edges_in.clone();
        let mut expected = other.edges_in.clone();
        incoming.sort();
        expected.sort();
        assert_eq!(incoming, expected, "{loc}");
    }
}

// The "peer with peers" and "cycle of peers" placement cases in test/can-place-dep.js.
#[test]
fn peer_with_peers_stays_nested_for_a_transitive_peer_conflict() {
    let mut requests = Vec::new();
    let root = json!({"dependencies":{"branch":"1","host":"1"}});
    let tree = Arborist::build_ideal_tree(root, |edge| {
        requests.push(edge.name.clone());
        let pkg = match edge.name.as_str() {
            "branch" => json!({"version":"1.0.0","dependencies":{"plugin":"1"}}),
            "host" => json!({"version":format!("{}.0.0",edge.spec)}),
            "plugin" => json!({"version":"1.0.0","peerDependencies":{"adapter":"1"}}),
            "adapter" => json!({"version":"1.0.0","peerDependencies":{"host":"2","plugin":"1"}}),
            _ => panic!("unexpected dependency"),
        };
        Ok(pkg)
    })
    .unwrap();
    for name in ["plugin", "adapter", "host"] {
        assert!(tree
            .inventory
            .get(&format!("node_modules/branch/node_modules/{name}"))
            .is_some());
    }
    assert_eq!(
        requests.iter().filter(|s| s.as_str() == "adapter").count(),
        1
    );
    assert_eq!(requests.iter().filter(|s| s.as_str() == "host").count(), 2);
}

// A peer may narrow a broad parent request, regardless of name ordering.
#[test]
fn overlapping_peer_and_root_requests_use_the_compatible_provider() {
    for plugin in ["a-plugin", "z-plugin"] {
        let root = json!({"dependencies":{"host":"*",(plugin):"1"}});
        let tree = Arborist::build_ideal_tree(root, |edge| {
            Ok(match (edge.name.as_str(), edge.spec.as_str()) {
                ("host", "*") => json!({"version":"2.0.0"}),
                ("host", "1") => json!({"version":"1.1.0"}),
                _ => json!({"version":"1.0.0","peerDependencies":{"host":"1"}}),
            })
        })
        .unwrap();
        assert_eq!(
            tree.inventory
                .get("node_modules/host")
                .unwrap()
                .version
                .as_deref(),
            Some("1.1.0")
        );
        assert_eq!(tree.inventory.iter().len(), 3);
    }
}

// The cyclic and conflicting peer cases under legacyPeerDeps.
#[test]
fn legacy_peer_deps_ignores_peer_edges_and_keeps_peer_metadata() {
    let root =
        json!({"dependencies":{"host":"1","plugin":"1"},"peerDependencies":{"unrequested":"2"}});
    let arb = Arborist::new(".").with_legacy_peer_deps(true);
    let ideal = arb
        .build_ideal_tree_at(root, None, &[], |edge| {
            Ok(match edge.name.as_str() {
                "host" => json!({"version":"1.0.0","peerDependencies":{"plugin":"2"}}),
                "plugin" => json!({"version":"1.0.0","peerDependencies":{"host":"2","extra":"2"}}),
                _ => panic!("legacy peer dependencies must not be fetched"),
            })
        })
        .unwrap();
    assert_eq!(ideal.inventory.iter().len(), 3);
    assert!(ideal
        .inventory
        .iter()
        .all(|(_, node)| node.edges_out.values().all(|edge| !edge.peer())));
    let lock = ideal.lockfile_v3().unwrap();
    assert_eq!(
        lock["packages"]["node_modules/plugin"]["peerDependencies"]["host"],
        "2"
    );
    assert_eq!(lock["packages"][""]["peerDependencies"]["unrequested"], "2");
}

// npm/cli test/place-dep.js "nest even though unnecessary", "nest because
// globalStyle" and "nest only 1 level due to globalStyle".
#[test]
fn install_strategy_limits_ancestor_search_and_reuses_unchanged_locks() {
    use modpkg_arborist::InstallStrategy::*;
    for (strategy, bar, baz) in [
        (Hoisted, "node_modules/bar", "node_modules/baz"),
        (
            Shallow,
            "node_modules/foo/node_modules/bar",
            "node_modules/foo/node_modules/baz",
        ),
        (
            Nested,
            "node_modules/foo/node_modules/bar",
            "node_modules/foo/node_modules/bar/node_modules/baz",
        ),
    ] {
        let root = json!({"dependencies":{"foo":"1"}});
        let tree = Arborist::new(".")
            .with_install_strategy(strategy)
            .build_ideal_tree_at(root.clone(), None, &[], |edge| {
                Ok(match edge.name.as_str() {
                    "foo" => json!({"version":"1.0.0","dependencies":{"bar":"1"}}),
                    "bar" => json!({"version":"1.0.0","dependencies":{"baz":"1"}}),
                    "baz" => json!({"version":"1.0.0","dependencies":{"foo":"1"}}),
                    _ => panic!("unexpected manifest"),
                })
            })
            .unwrap();
        assert!(tree.inventory.get(bar).is_some());
        assert!(tree.inventory.get(baz).is_some());
        assert_eq!(tree.inventory.iter().len(), 4);
        let again = Arborist::new(".")
            .build_ideal_tree_at(root, Some(&tree), &[], |_| {
                panic!("lock already satisfies dependency")
            })
            .unwrap();
        assert_eq!(tree.lockfile_v3().unwrap(), again.lockfile_v3().unwrap());
    }
}

#[test]
fn nested_and_shallow_keep_peer_providers_alongside_consumers() {
    use modpkg_arborist::InstallStrategy::*;
    for strategy in [Nested, Shallow] {
        let tree = Arborist::new(".")
            .with_install_strategy(strategy)
            .build_ideal_tree_at(json!({"dependencies":{"project":"1"}}), None, &[], |edge| {
                Ok(match edge.name.as_str() {
                    "project" => json!({"version":"1.0.0","dependencies":{"plugin":"1"}}),
                    "plugin" => json!({"version":"1.0.0","peerDependencies":{"host":"1"}}),
                    "host" => json!({"version":"1.0.0"}),
                    _ => panic!("unexpected manifest"),
                })
            })
            .unwrap();
        let plugin = tree
            .inventory
            .get("node_modules/project/node_modules/plugin")
            .unwrap();
        assert_eq!(
            plugin.edges_out["host"].to.as_deref(),
            Some("node_modules/project/node_modules/host")
        );
    }
}

#[test]
fn stale_nested_optional_dependency_stops_shadowing_valid_ancestor() {
    let root = json!({"dependencies":{"bundler":"1","native":"*"}});
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":root,
        "node_modules/bundler":{"version":"1.0.0","optionalDependencies":{"native":"1.0.1"}},
        "node_modules/native":{"version":"1.0.1"},
        "node_modules/bundler/node_modules/native":{"version":"1.0.0","optional":true}
    }}))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let ideal =
        Arborist::build_ideal_tree_with_lock(root, Some(&tree), |_| panic!("already installed"))
            .unwrap();
    assert!(ideal
        .inventory
        .get("node_modules/bundler/node_modules/native")
        .is_none());
    assert_eq!(
        ideal
            .inventory
            .get("node_modules/bundler")
            .unwrap()
            .edges_out["native"]
            .to
            .as_deref(),
        Some("node_modules/native")
    );
}

#[test]
fn hoisted_transitive_optional_peer_can_keep_locked_root_provider() {
    let root = json!({"dependencies":{"app":"1","style":"2"}});
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":root,
        "node_modules/app":{"version":"1.0.0","dependencies":{"build":"1"}},
        "node_modules/build":{"version":"1.0.0","peerDependencies":{"style":"1"},"peerDependenciesMeta":{"style":{"optional":true}}},
        "node_modules/style":{"version":"2.0.0"}
    }})).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let ideal =
        Arborist::build_ideal_tree_with_lock(root, Some(&tree), |_| panic!("no replacement"))
            .unwrap();
    assert_eq!(ideal.inventory.iter().len(), 4);
}
