//! npm/cli Arborist build-ideal-tree.js dedupe-tests and dedupe-tests-2.
use modpkg_arborist::{Arborist, InstallStrategy};
use serde_json::json;

const A: &str = "@isaacs/dedupe-tests-a";
const B: &str = "@isaacs/dedupe-tests-b";

fn check(request: &str, prefer: bool, strategy: InstallStrategy, nested: bool) {
    let name = if request == "1" {
        "@isaacs/dedupe-tests-2"
    } else {
        "@isaacs/dedupe-tests"
    };
    let root = json!({"name":name,"version":"1.0.0","dependencies":{(A):"1.0.1",(B):request}});
    let tree = Arborist::new(".")
        .with_prefer_dedupe(prefer)
        .with_install_strategy(strategy)
        .build_ideal_tree_at(root, None, &[], |edge| {
            Ok(match (edge.name.as_str(), edge.spec.as_str()) {
                (A, "1.0.1") => json!({"name":A,"version":"1.0.1","dependencies":{(B):"1"}}),
                (B, "1||2" | "2") => json!({"name":B,"version":"2.0.0"}),
                (B, "1") => json!({"name":B,"version":"1.0.0"}),
                _ => panic!("unexpected request {edge:?}"),
            })
        })
        .unwrap();
    let lock = tree.lockfile_v3().unwrap();
    let packages = &lock["packages"];
    assert_eq!(packages[format!("node_modules/{A}")]["version"], "1.0.1");
    assert_eq!(
        packages[format!("node_modules/{B}")]["version"],
        if nested { "2.0.0" } else { "1.0.0" }
    );
    let child = format!("node_modules/{A}/node_modules/{B}");
    if nested {
        assert_eq!(packages[child]["version"], "1.0.0");
    } else {
        assert!(packages.get(child).is_none());
    }
    assert_eq!(packages.as_object().unwrap().len(), 3 + usize::from(nested));
}

#[test]
fn prefer_newer_by_default() {
    check("1||2", false, InstallStrategy::Hoisted, true);
}
#[test]
fn prefer_shared_version() {
    check("1||2", true, InstallStrategy::Hoisted, false);
}
#[test]
fn nested_keeps_both() {
    check("1||2", true, InstallStrategy::Nested, true);
}
#[test]
fn same_version_dedupes_by_default() {
    check("1", false, InstallStrategy::Hoisted, false);
}
#[test]
fn incompatible_direct_range_prevents_downgrade() {
    check("2", true, InstallStrategy::Hoisted, true);
}

// npm/cli workspaces/arborist/test/arborist/deduper.js.
fn deduper_fixture(locked: bool, range: &str, shared: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let name = if locked {
        "dedupe-lockfile"
    } else {
        "dedupe-actual"
    };
    let a = format!("node_modules/{A}");
    let b = format!("node_modules/{B}");
    let nested = format!("{a}/{b}");
    let root = json!({"name":name,"version":"1.0.0","dependencies":{(A):"1.0.1",(B):range}});
    let mut packages = json!({
        "":root,
        (a.clone()):{"name":A,"version":"1.0.1","dependencies":{(B):"1"}},
        (b.clone()):{"name":B,"version":"2.0.0"},
        (nested.clone()):{"name":B,"version":"1.0.0"}
    });
    std::fs::write(dir.join("package.json"), root.to_string()).unwrap();
    let arb = Arborist::new(dir);
    let mut tree = if locked {
        for loc in [&a, &b, &nested] {
            let pkg = &mut packages[loc.as_str()];
            let id = pkg["name"].as_str().unwrap();
            let leaf = id.rsplit('/').next().unwrap();
            let version = pkg["version"].as_str().unwrap();
            let url = format!("https://registry.npmjs.org/{id}/-/{leaf}-{version}.tgz");
            pkg["resolved"] = url.into();
        }
        let lock = json!({
            "name":name,"version":"1.0.0","requires":true,"lockfileVersion":2,"packages":packages
        });
        std::fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
        arb.load_virtual().unwrap()
    } else {
        for loc in [&a, &b, &nested] {
            let path = dir.join(loc);
            std::fs::create_dir_all(&path).unwrap();
            let content = packages[loc.as_str()].to_string();
            std::fs::write(path.join("package.json"), content).unwrap();
        }
        arb.load_actual().unwrap()
    };
    assert_eq!(tree.inventory.iter().len(), 4);
    assert_eq!(tree.dedupe().unwrap(), 0);
    let count = usize::from(shared);
    assert_eq!(tree.hoist_with_changes().unwrap(), (0, count, count));
    let root = tree.root().unwrap();
    let parent = tree.inventory.get(&a).unwrap();
    let child = tree.inventory.get(&b).unwrap();
    assert_eq!(root.package_name(), name);
    assert_eq!(root.edges_out[A].to.as_deref(), Some(a.as_str()));
    assert_eq!(root.edges_out[B].to.as_deref(), Some(b.as_str()));
    assert_eq!(parent.version.as_deref(), Some("1.0.1"));
    assert_eq!(parent.edges_out[B].spec, "1");
    let to = if shared { &b } else { &nested };
    assert_eq!(parent.edges_out[B].to.as_deref(), Some(to.as_str()));
    assert_eq!(child.edges_in.len(), 1 + count);
    let expected = if shared { "1.0.0" } else { "2.0.0" };
    assert_eq!(child.version.as_deref(), Some(expected));
    assert_eq!(tree.inventory.get(&nested).is_none(), shared);
    assert_eq!(tree.inventory.iter().len(), 4 - count);
}

#[test]
fn dedupes_with_actual_tree() {
    deduper_fixture(false, "1||2", true);
}

#[test]
fn dedupes_with_lockfile() {
    deduper_fixture(true, "1||2", true);
}

#[test]
fn dedupe_keeps_incompatible_root_leaf() {
    deduper_fixture(true, "2", false);
}

// npm/cli 7acc3775 build-ideal-tree.js dedupe-tests and place-dep.js.
// npm 11.21.3 buildIdealTree with update.names = ['util'] and preferDedupe
// hoists both copies without fetching the shared child's manifest.
#[test]
fn duplicate_consumers_keep_the_same_root_dependency() {
    use modpkg_arborist::Shrinkwrap;

    let a = "node_modules/a/node_modules/util";
    let b = "node_modules/b/node_modules/util";
    let slot = "node_modules/util";
    let child = "node_modules/ch";
    for case in ["shared", "sibling", "missing", "invalid", "bundled"] {
        let mut pkg = json!({"version":"1.0.0","dependencies":{"ch":"1"}});
        if case == "bundled" {
            pkg["bundleDependencies"] = json!(["ch"]);
        }
        let mut packages = json!({
            "":{"name":"root","dependencies":{"a":"1","b":"1"}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"util":"1"}},
            "node_modules/b":{"version":"1.0.0","dependencies":{"util":"1"}},
            (a):pkg,(b):pkg
        });
        if case != "missing" {
            let version = if case == "invalid" { "2.0.0" } else { "1.0.0" };
            packages[child] = json!({"version":version});
        }
        if case == "sibling" {
            packages["node_modules/b/node_modules/ch"] = json!({"version":"1.0.0"});
        }
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let mut tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
        assert_eq!(tree.hoist_duplicate_leaves().unwrap(), (0, 0));
        let changes = tree.hoist_with_changes().unwrap();
        if case == "shared" {
            assert_eq!(changes, (1, 2, 0));
            let winner = tree.inventory.get(slot).unwrap();
            assert_eq!(winner.edges_in.len(), 2);
            let edge = &winner.edges_out["ch"];
            assert_eq!(edge.to.as_deref(), Some(child));
            assert!(tree.edge_valid(edge));
            assert_eq!(tree.inventory.get(child).unwrap().edges_in.len(), 1);
        } else {
            assert_eq!(changes, (0, 0, 0), "{case}");
            assert!(tree.inventory.get(a).is_some());
            assert!(tree.inventory.get(b).is_some());
        }
    }
}

// npm/cli 7acc3775 build-ideal-tree.js dedupe-tests and place-dep.js.
// npm 11.21.3 only requests util@1 when the same ch provider remains
// at the project root, including a private or cyclic dependency below it.
#[test]
fn duplicate_consumers_preserve_the_hoisted_child_graph() {
    use modpkg_arborist::Shrinkwrap;

    let slot = "node_modules/util";
    let child = "node_modules/ch";
    for case in ["optional", "grandchild", "private", "cycle"] {
        let field = if case == "optional" {
            "optionalDependencies"
        } else {
            "dependencies"
        };
        let deep = if case == "private" {
            "node_modules/ch/node_modules/deep"
        } else {
            "node_modules/deep"
        };
        let util = json!({"version":"1.0.0",(field):{"ch":"1"}});
        let mut packages = json!({
            "":{"name":"root","dependencies":{"a":"1","b":"1"}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"util":"1"}},
            "node_modules/b":{"version":"1.0.0","dependencies":{"util":"1"}},
            "node_modules/a/node_modules/util":util,
            "node_modules/b/node_modules/util":util,
            (child):{"version":"1.0.0","dependencies":{"deep":"1"}},
            (deep):{"version":"1.0.0"}
        });
        if case == "cycle" {
            packages[deep]["dependencies"] = json!({"ch":"1"});
        }
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let mut tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
        assert_eq!(tree.hoist_with_changes().unwrap(), (1, 2, 0), "{case}");
        let flags = tree.calc_dep_flags(Default::default());
        for loc in [child, deep] {
            assert_eq!(flags[loc].optional, case == "optional");
            let dep = tree.inventory.get(loc).unwrap();
            assert!(dep.edges_out.values().all(|edge| tree.edge_valid(edge)));
        }
        let winner = tree.inventory.get(slot).unwrap();
        assert_eq!(winner.edges_out["ch"].to.as_deref(), Some(child));
    }
}

// npm/cli 7acc3775 lib/arborist/index.js dedupe and build-ideal-tree.js
// #problemEdges. A fixed root provider stays visible to both consumers.
// An absent advisory does not request an installation during dedupe.
#[test]
fn duplicate_plugins_keep_a_shared_or_absent_optional_peer() {
    use modpkg_arborist::Shrinkwrap;

    for optional in [false, true] {
        for provider in [None, Some("1.0.0"), Some("2.0.0")] {
            let plugin = json!({
                "version":"1.0.0","peerDependencies":{"host":"1"},
                "peerDependenciesMeta":{"host":{"optional":optional}}
            });
            let mut packages = json!({
                "":{"dependencies":{"a":"1","b":"1"}},
                "node_modules/a":{"version":"1.0.0","dependencies":{"plugin":"1"}},
                "node_modules/b":{"version":"1.0.0","dependencies":{"plugin":"1"}},
                "node_modules/a/node_modules/plugin":plugin,
                "node_modules/b/node_modules/plugin":plugin
            });
            if let Some(version) = provider {
                packages[""]["dependencies"]["host"] = json!("*");
                packages["node_modules/host"] = json!({"version":version});
            }
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
            let mut tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
            let changes = tree.hoist_with_changes().unwrap();
            if provider == Some("2.0.0") || provider.is_none() && !optional {
                assert_eq!(changes, (0, 0, 0));
                assert!(tree.inventory.get("node_modules/plugin").is_none());
                continue;
            }
            assert_eq!(changes, (1, 2, 0));
            let winner = tree.inventory.get("node_modules/plugin").unwrap();
            let peer = &winner.edges_out["host"];
            assert_eq!(peer.to.as_deref(), provider.map(|_| "node_modules/host"));
            assert!(tree.edge_valid(peer));
            assert_eq!(
                tree.inventory.get("node_modules/host").is_some(),
                provider.is_some()
            );
        }
    }
}

// npm 11.21.3 Arborist.dedupe({dryRun:true, packageLockOnly:true}).
// Pin the shared provider at root or through a direct owner. Hoisting
// duplicate consumers must preserve its combined reachability flags.
#[test]
fn duplicate_plugins_preserve_shared_provider_flags() {
    use modpkg_arborist::{Flags, Shrinkwrap};

    for (owner, field) in [
        ("", "devDependencies"),
        ("", "optionalDependencies"),
        ("", "peerDependencies"),
        ("node_modules/a", "dependencies"),
        ("node_modules/a", "optionalDependencies"),
        ("node_modules/a", "peerDependencies"),
    ] {
        for optional in [false, true] {
            let plugin = json!({
                "version":"1.0.0","peerDependencies":{"host":"1"},
                "peerDependenciesMeta":{"host":{"optional":optional}}
            });
            let mut packages = json!({
                "":{"dependencies":{"a":"1","b":"1"}},
                "node_modules/a":{"version":"1.0.0","dependencies":{"plugin":"1"}},
                "node_modules/b":{"version":"1.0.0","dependencies":{"plugin":"1"}},
                "node_modules/a/node_modules/plugin":plugin,
                "node_modules/b/node_modules/plugin":plugin,
                "node_modules/host":{"version":"1.0.0"}
            });
            packages[owner][field]["host"] = json!("1");
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
            let mut tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
            let provider = "node_modules/host";
            let expected = Flags {
                dev_optional: optional && field == "devDependencies",
                optional: optional && field == "optionalDependencies",
                peer: field == "peerDependencies",
                ..Default::default()
            };
            assert_eq!(tree.calc_dep_flags(Flags::default())[provider], expected);
            assert_eq!(tree.hoist_with_changes().unwrap(), (1, 2, 0));
            let winner = tree.inventory.get("node_modules/plugin").unwrap();
            assert_eq!(winner.edges_out["host"].to.as_deref(), Some(provider));
            assert_eq!(tree.calc_dep_flags(Flags::default())[provider], expected);
        }
    }
}

// npm 11.21.3 Arborist.dedupe({dryRun:true, packageLockOnly:true}).
// A required peer can be the only reason a provider stays in the root.
// The root's own optional peer does not change that provider's flags.
#[test]
fn duplicate_plugins_keep_their_only_required_peer_provider() {
    use modpkg_arborist::{Flags, Shrinkwrap};

    for advisory in [false, true] {
        let plugin = json!({"version":"1.0.0","peerDependencies":{"host":"1"}});
        let mut packages = json!({
            "":{"dependencies":{"a":"1","b":"1"}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"plugin":"1"}},
            "node_modules/b":{"version":"1.0.0","dependencies":{"plugin":"1"}},
            "node_modules/a/node_modules/plugin":plugin,
            "node_modules/b/node_modules/plugin":plugin,
            "node_modules/host":{"version":"1.0.0"}
        });
        if advisory {
            packages[""]["peerDependencies"] = json!({"host":"1"});
            packages[""]["peerDependenciesMeta"] = json!({"host":{"optional":true}});
        }
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let mut tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
        assert_eq!(tree.hoist_with_changes().unwrap(), (1, 2, 0));
        let plugin = tree.inventory.get("node_modules/plugin").unwrap();
        let peer = &plugin.edges_out["host"];
        assert_eq!(peer.to.as_deref(), Some("node_modules/host"));
        assert!(tree.edge_valid(peer));
        let flags = tree.calc_dep_flags(Flags::default());
        assert_eq!(
            flags["node_modules/host"],
            Flags {
                peer: true,
                ..Default::default()
            }
        );
    }
}

// npm 11.21.3 Arborist.dedupe({dryRun:true, packageLockOnly:true}).
// The two consumers can themselves come exclusively from a non-prod
// root section. The peer provider stays pinned through the plugin.
#[test]
fn duplicate_plugins_retain_providers_for_non_prod_owners() {
    use modpkg_arborist::{Flags, Shrinkwrap};

    for field in [
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        let plugin = json!({"version":"1.0.0","peerDependencies":{"host":"1"}});
        let packages = json!({
            "":{(field):{"a":"1","b":"1"}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"plugin":"1"}},
            "node_modules/b":{"version":"1.0.0","dependencies":{"plugin":"1"}},
            "node_modules/a/node_modules/plugin":plugin,
            "node_modules/b/node_modules/plugin":plugin,
            "node_modules/host":{"version":"1.0.0"}
        });
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let mut tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
        assert_eq!(tree.hoist_with_changes().unwrap(), (1, 2, 0));
        let flags = tree.calc_dep_flags(Flags::default());
        let plugin = Flags {
            dev: field == "devDependencies",
            optional: field == "optionalDependencies",
            peer: field == "peerDependencies",
            ..Default::default()
        };
        assert_eq!(flags["node_modules/plugin"], plugin);
        let mut host = plugin;
        host.peer = true;
        assert_eq!(flags["node_modules/host"], host);
    }
}

// npm 11.21.3 Arborist.dedupe({dryRun:true}), with and without
// packageLockOnly. Advisory peers don't pull a provider into the new set.
#[test]
fn duplicate_plugins_drop_an_exclusively_advisory_provider() {
    use modpkg_arborist::Shrinkwrap;

    for advisory in [false, true] {
        let plugin = json!({
            "version":"1.0.0","peerDependencies":{"host":"1"},
            "peerDependenciesMeta":{"host":{"optional":true}}
        });
        let mut packages = json!({
            "":{"dependencies":{"a":"1","b":"1"}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"plugin":"1"}},
            "node_modules/b":{"version":"1.0.0","dependencies":{"plugin":"1"}},
            "node_modules/a/node_modules/plugin":plugin,
            "node_modules/b/node_modules/plugin":plugin,
            "node_modules/host":{"version":"1.0.0"}
        });
        if advisory {
            packages[""]["peerDependencies"] = json!({"host":"1"});
            packages[""]["peerDependenciesMeta"] = json!({"host":{"optional":true}});
        }
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
        let mut tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
        assert_eq!(tree.hoist_with_changes().unwrap(), (1, 3, 0));
        assert!(tree.inventory.get("node_modules/host").is_none());
        let plugin = tree.inventory.get("node_modules/plugin").unwrap();
        assert!(plugin.edges_out["host"].to.is_none());
        assert!(tree.edge_valid(&plugin.edges_out["host"]));
    }
}

// A failed trial promotion restores the plugin copies and their provider.
#[test]
fn advisory_provider_survives_a_rejected_plugin_move() {
    use modpkg_arborist::Shrinkwrap;

    let plugin = json!({
        "version":"1.0.0","peerDependencies":{"host":"1"},
        "peerDependenciesMeta":{"host":{"optional":true}}
    });
    let packages = json!({
        "":{"dependencies":{"a":"1","b":"1","plugin":"2"}},
        "node_modules/a":{"version":"1.0.0","dependencies":{"plugin":"1"}},
        "node_modules/b":{"version":"1.0.0","dependencies":{"plugin":"1"}},
        "node_modules/a/node_modules/plugin":plugin,
        "node_modules/b/node_modules/plugin":plugin,
        "node_modules/host":{"version":"1.0.0"}
    });
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
    let mut tree = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
    assert_eq!(tree.hoist_with_changes().unwrap(), (0, 0, 0));
    assert!(tree.inventory.get("node_modules/plugin").is_none());
    let host = tree.inventory.get("node_modules/host").unwrap();
    assert_eq!(host.edges_in.len(), 2);
    for owner in ["a", "b"] {
        let path = format!("node_modules/{owner}/node_modules/plugin");
        let plugin = tree.inventory.get(&path).unwrap();
        assert_eq!(
            plugin.edges_out["host"].to.as_deref(),
            Some("node_modules/host")
        );
    }
}
