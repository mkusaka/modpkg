//! npm/cli workspaces/arborist/test/diff.js:193-196. The snapshot uses
//! null for JS undefined nodes and ordinary JSON for tcompare containers.
use modpkg_arborist::{Arborist, DiffAction, DiffBranch, FilteredDiff, Shrinkwrap, Tree};
use serde_json::{json, Value};

fn graph(ideal: bool, change_bundle: bool) -> Tree {
    let mut packages = json!({"":{"name":"a","integrity":"sha512-aaa"},"foo":{"name":"foo"}});
    for (name, hash) in [("bar", "bar"), ("baz", if ideal { "BAZ" } else { "baz" })] {
        packages[format!("foo/node_modules/{name}")] =
            json!({"integrity":format!("sha512-{hash}")});
    }
    if ideal {
        packages["foo/node_modules/boo"] = json!({"integrity":"sha512-BOO"});
    }
    for (name, changed) in [
        ("b", true),
        ("b/c", true),
        ("b/d", false),
        ("b/d/e", true),
        ("b/f", false),
        ("x", false),
        ("x/y", true),
    ] {
        let path = format!("node_modules/{}", name.replace('/', "/node_modules/"));
        let hash = name.rsplit('/').next().unwrap().repeat(3);
        let hash = if ideal && changed {
            hash.to_uppercase()
        } else {
            hash
        };
        packages[path] = json!({"integrity":format!("sha512-{hash}")});
    }
    packages["node_modules/x/node_modules/y/node_modules/z"] = json!({"resolved":"foobarbaz"});
    if ideal {
        packages["node_modules/i"] = json!({"integrity":"sha512-III"});
        packages["node_modules/i/node_modules/j"] = json!({"integrity":"sha512-JJJ"});
    } else {
        packages["node_modules/p"] = json!({"integrity":"sha512-ppp"});
        packages["node_modules/p/node_modules/q"] = json!({"integrity":"sha512-qqq"});
    }
    let hash = if change_bundle {
        "sha512-new"
    } else {
        "sha512-bundler"
    };
    packages["node_modules/bundler"] = json!({"integrity":hash,"bundleDependencies":["bundled-a"]});
    if !ideal {
        packages["node_modules/bundler/node_modules/bundled-a"] =
            json!({"dependencies":{"metabundled":""}});
        packages["node_modules/bundler/node_modules/metabundled"] = json!({"version":"1.2.3"});
    }
    let hash = if ideal {
        "sha512-NOT-BUNDLED"
    } else {
        "sha512-not-bundled"
    };
    packages["node_modules/bundler/node_modules/not-bundled"] = json!({"integrity":hash});
    packages["node_modules/should-have-bins"] = json!({
        "integrity":"sha512-should-have-bins","bin":{"should-exist":"should-exist.js"}
    });
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn tree(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages}));
    Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap()
}

fn path(location: &str) -> String {
    if location.is_empty() {
        "/path/to/root".into()
    } else {
        format!("/path/to/root/{location}")
    }
}

fn snapshot(id: usize, nodes: &[DiffBranch<'_>], actual: &Tree, ideal: &Tree) -> Value {
    let branch = &nodes[id];
    let description = |tree: &Tree| {
        tree.inventory.get(branch.location).map(|node| {
            json!({"name":node.name,"path":path(branch.location),"integrity":node.package["integrity"]})
        })
    };
    let mut children = branch.children.clone();
    children.sort_by_key(|&child| nodes[child].location);
    let action = branch.action.map(|kind| match kind {
        DiffAction::Add => "ADD",
        DiffAction::Change => "CHANGE",
        DiffAction::Remove => "REMOVE",
    });
    json!({
        "action":action,
        "actual":description(actual),
        "ideal":description(ideal),
        "leaves":branch.leaves.iter().map(|&i|path(nodes[i].location)).collect::<Vec<_>>(),
        "unchanged":branch.unchanged.iter().map(|p|path(p)).collect::<Vec<_>>(),
        "removed":branch.removed.iter().map(|p|path(p)).collect::<Vec<_>>(),
        "children":children.iter().map(|&child| snapshot(child, nodes, actual, ideal)).collect::<Vec<_>>()
    })
}

#[test]
fn diff_two_trees() {
    let dir = tempfile::tempdir().unwrap();
    let actual = graph(false, false);
    let ideal = graph(true, false);
    let diff = FilteredDiff::calculate(&actual, &ideal, &[], dir.path()).unwrap();
    let nodes = diff.branches_in_install_order(&actual, &ideal);
    assert_eq!(nodes[0].parent, None);
    assert_eq!(nodes[nodes[0].children[0]].parent, Some(0));
    assert_eq!(nodes[0].action, None);
    let expected: Value =
        serde_json::from_str(include_str!("fixtures/diff-two-trees.json")).unwrap();
    assert_eq!(snapshot(0, &nodes, &actual, &ideal), expected);
}

#[test]
fn changed_bundler_does_not_retain_children() {
    let dir = tempfile::tempdir().unwrap();
    let diff =
        FilteredDiff::calculate(&graph(false, false), &graph(true, true), &[], dir.path()).unwrap();
    assert_eq!(
        diff.removed,
        [
            "node_modules/bundler/node_modules/bundled-a",
            "node_modules/bundler/node_modules/metabundled",
            "node_modules/p",
            "node_modules/p/node_modules/q",
        ]
    );
}

#[test]
fn root_metadata_is_not_a_package_change() {
    let project = |version| {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{"":{"name":"project","version":version}}
        }))
        .unwrap();
        Arborist::load_from_shrinkwrap(lock, None).unwrap()
    };
    let dir = tempfile::tempdir().unwrap();
    let a = project("1.0.0");
    let b = project("2.0.0");
    assert!(!FilteredDiff::changes_at(&a, &b, "", dir.path()).unwrap());
}

#[test]
fn addition_uses_the_ideal_bundle_graph_without_a_lock_hint() {
    let tree = |packages: Value| {
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
        Arborist::load_from_shrinkwrap(lock, None).unwrap()
    };
    let actual = tree(json!({"":{"name":"root"}}));
    let ideal = tree(json!({
        "":{"name":"root","bundleDependencies":["project-child"]},
        "node_modules/project-child":{"version":"1.0.0"},
        "node_modules/host":{"version":"1.0.0","bundleDependencies":["direct"]},
        "node_modules/host/node_modules/direct":{"version":"1.0.0","dependencies":{"shared":"1"}},
        "node_modules/host/node_modules/shared":{"version":"1.0.0"},
        "node_modules/host/node_modules/unrelated":{"version":"1.0.0"},
        "packages/member":{"name":"member","version":"1.0.0","bundleDependencies":["local"]},
        "packages/member/node_modules/local":{"version":"1.0.0"}
    }));
    let dir = tempfile::tempdir().unwrap();
    let diff = FilteredDiff::calculate(&actual, &ideal, &[], dir.path()).unwrap();
    assert_eq!(
        diff.added,
        [
            "node_modules/host",
            "node_modules/host/node_modules/unrelated",
            "node_modules/project-child",
        ]
    );
    assert_eq!(
        diff.unchanged,
        [
            "node_modules/host/node_modules/direct",
            "node_modules/host/node_modules/shared",
            "packages/member/node_modules/local",
        ]
    );
    assert!(diff.changed.is_empty());
    assert!(diff.removed.is_empty());
}

#[test]
fn omitted_nodes_are_removed_only_under_the_project_and_workspaces() {
    use modpkg_arborist::{Flags, ReifyOptions};
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{
            "":{"name":"project","workspaces":["packages/*"],
                "dependencies":{"local":"file:local"},
                "devDependencies":{"tool":"1"}},
            "node_modules/tool":{"version":"1.0.0"},
            "node_modules/local":{"link":true,"resolved":"local"},
            "local":{"name":"local","devDependencies":{"tool":"1"}},
            "local/node_modules/tool":{"version":"1.0.0"},
            "node_modules/member":{"link":true,"resolved":"packages/member"},
            "packages/member":{"name":"member","devDependencies":{"tool":"1"}},
            "packages/member/node_modules/tool":{"version":"1.0.0"}
        }
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let omit = Flags {
        dev: true,
        ..Flags::default()
    };
    let flags = tree.calc_dep_flags(Flags::default());
    let local = "local/node_modules/tool";
    let member = "packages/member/node_modules/tool";
    assert!(flags[local].dev && flags[member].dev);
    let inert = tree
        .inert(ReifyOptions {
            omit,
            ..ReifyOptions::default()
        })
        .unwrap();
    assert!(inert.contains("node_modules/tool"));
    assert!(inert.contains(member));
    assert!(!inert.contains(local));
    let dir = tempfile::tempdir().unwrap();
    let diff = FilteredDiff::calculate_with_omit(&tree, &tree, &[], dir.path(), omit).unwrap();
    assert_eq!(diff.removed, ["node_modules/tool", member]);
    assert!(diff.unchanged.iter().any(|path| path == local));
    let ordinary = FilteredDiff::calculate(&tree, &tree, &[], dir.path()).unwrap();
    assert!(ordinary.removed.is_empty());
    assert!(ordinary.unchanged.iter().any(|path| path == member));
}

// npm/cli 7acc3775 lib/diff.js diffNode transfers installed bundle
// children only for nonempty normalized declarations on unchanged owners.
#[test]
fn retain_bundles_after_boolean_and_object_normalization() {
    let dir = tempfile::tempdir().unwrap();
    let host = "node_modules/host";
    let child = "node_modules/host/node_modules/a";
    for declared in [false, true] {
        let mut packages = json!({
            "":{"name":"project"},
            (host):{"version":"1.0.0","integrity":"sha512-abc","bundleDependencies":["a"]},
            (child):{"version":"1.0.0"}
        });
        if declared {
            packages[host]["dependencies"] = json!({"a":"1"});
        }
        let actual = tree(packages.clone());
        packages.as_object_mut().unwrap().shift_remove(child);
        for (declaration, retained) in [
            (json!(true), declared),
            (json!(false), false),
            (json!({}), false),
            (json!({"a":false}), true),
            (json!([]), false),
            (json!(["a"]), true),
        ] {
            packages[host]["bundleDependencies"] = declaration;
            let ideal = tree(packages.clone());
            let diff = FilteredDiff::calculate(&actual, &ideal, &[], dir.path()).unwrap();
            assert_eq!(diff.unchanged.iter().any(|loc| loc == child), retained);
            assert_eq!(diff.removed.iter().any(|loc| loc == child), !retained);
        }
    }
}

// npm/cli 7acc3775 lib/diff.js diffNode, test/diff.js "diff two trees".
// A moved bundle replaces the matching ideal slot before getAction runs.
#[test]
fn unchanged_bundler_transfers_children_before_their_slot_comparison() {
    let dir = tempfile::tempdir().unwrap();
    let host = "node_modules/host";
    let child = "node_modules/host/node_modules/child";
    let tree = |version: &str, bundles: Value| {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"project"},
                (host):{
                    "version":"1.0.0","dependencies":{"child":"*"},
                    "bundleDependencies":bundles
                },
                (child):{"version":version}
            }
        }));
        Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap()
    };
    let actual = tree("1.0.0", json!(["child"]));
    for (bundles, action) in [
        (json!(["child"]), None),
        (json!(["another"]), Some(DiffAction::Add)),
        (json!([]), Some(DiffAction::Change)),
    ] {
        let ideal = tree("2.0.0", bundles);
        let diff = FilteredDiff::calculate(&actual, &ideal, &[], dir.path()).unwrap();
        let branch = diff.branches();
        assert_eq!(branch.get(1).and_then(|item| item.action), action);
        assert_eq!(diff.unchanged.iter().any(|p| p == child), action.is_none());
        assert_eq!(actual.inventory.get(child).unwrap().version(), "1.0.0");
        assert_eq!(ideal.inventory.get(child).unwrap().version(), "2.0.0");
    }
}

// npm/cli 7acc3775 test/diff.js "diff two trees", extended with
// PackageJson.syncNormalize's boolean expansion over numeric names.
// npm 11.21.3 transfers the bundled child before comparing its slot.
#[test]
fn boolean_bundler_retains_numeric_children_for_nonempty_arrays() {
    let dir = tempfile::tempdir().unwrap();
    let host = "node_modules/wrapper";
    let child = "node_modules/wrapper/node_modules/0";
    let mut packages = json!({
        "":{"name":"root","dependencies":{"wrapper":"1"}},
        (host):{"version":"1.0.0","dependencies":{"0":"1"},"bundleDependencies":true},
        (child):{"version":"1.0.0"}
    });
    let actual = tree(packages.clone());
    packages.as_object_mut().unwrap().shift_remove(child);
    for (deps, keep) in [
        (json!(["1"]), true),
        (json!([]), false),
        (json!({"0":"1"}), true),
    ] {
        packages[host]["dependencies"] = deps;
        let ideal = tree(packages.clone());
        let diff = FilteredDiff::calculate(&actual, &ideal, &[], dir.path()).unwrap();
        assert_eq!(diff.unchanged.iter().any(|loc| loc == child), keep);
        assert_eq!(diff.removed.iter().any(|loc| loc == child), !keep);
    }
}

// npm/cli 7acc3775 lib/diff.js diffNode and test/diff.js "diff two
// trees". npm 11.21.3 moves every bundled child before rechecking
// membership, even if the ideal declaration now names another package.
#[test]
fn transferred_bundle_rechecks_nested_and_hoisted_children() {
    let dir = tempfile::tempdir().unwrap();
    let host = "node_modules/host";
    let child = "node_modules/host/node_modules/child";
    for nested in [false, true] {
        let parent = if nested { child } else { host };
        let dep = format!("{parent}/node_modules/dep");
        let mut ideal = json!({
            "":{"name":"r","dependencies":{"host":"1"}},
            (host):{"version":"1.0.0","dependencies":{"child":"1"},"bundleDependencies":["child"]}
        });
        let mut packages = ideal.clone();
        packages[child] = json!({"version":"1.0.0","dependencies":{"dep":"1"}});
        packages[dep.as_str()] = json!({"version":"1.0.0"});
        let actual = tree(packages);
        for bundle in ["child", "other", "dep"] {
            ideal[host]["bundleDependencies"] = json!([bundle]);
            let next = tree(ideal.clone());
            let diff = FilteredDiff::calculate(&actual, &next, &[], dir.path()).unwrap();
            let keep_dep = bundle == "child" || bundle == "dep" && !nested;
            assert_eq!(diff.added.iter().any(|p| p == child), bundle != "child");
            assert_eq!(diff.added.contains(&dep), !keep_dep);
            assert_eq!(diff.unchanged.contains(&dep), keep_dep);
            assert!(diff.removed.is_empty() && diff.changed.is_empty());
        }
    }
}

// Moving a bundled sibling disconnects the old consumers. Resolve
// references from the new bundle before classifying the shared child.
#[test]
fn transferred_siblings_use_ideal_consumers() {
    let dir = tempfile::tempdir().unwrap();
    let host = "node_modules/host";
    let child = "node_modules/host/node_modules/child";
    let other = "node_modules/host/node_modules/other";
    let dep = "node_modules/host/node_modules/dep";
    let consumer = json!({"version":"1.0.0","dependencies":{"dep":"1"}});
    let actual = tree(json!({
        "":{"name":"r","dependencies":{"host":"1"}},
        (host):{"version":"1.0.0","dependencies":{"child":"1"},"bundleDependencies":["child"]},
        (child):consumer,(other):consumer,(dep):{"version":"1.0.0"}
    }));
    for retain in [false, true] {
        let mut packages = json!({
            "":{"name":"r","dependencies":{"host":"1"}},
            (host):{"version":"1.0.0","dependencies":{"child":"1"},"bundleDependencies":["other"]}
        });
        if retain {
            packages[other] = consumer.clone();
        }
        let ideal = tree(packages);
        let diff = FilteredDiff::calculate(&actual, &ideal, &[], dir.path()).unwrap();
        assert_eq!(diff.added.iter().any(|p| p == dep), !retain);
        assert_eq!(diff.unchanged.iter().any(|p| p == dep), retain);
    }
}

// npm 11.21.3 Diff.calculate swaps complete child trees. Descendants of
// the replaced ideal slot must not appear in any action or unchanged list.
#[test]
fn transferred_children_detach_ideal_only_descendants() {
    let dir = tempfile::tempdir().unwrap();
    let host = "node_modules/host";
    let child = "node_modules/host/node_modules/child";
    let old = "node_modules/host/node_modules/child/node_modules/old";
    let fresh = "node_modules/host/node_modules/child/node_modules/fresh";
    let actual = tree(json!({
        "":{"name":"r","dependencies":{"host":"1"}},
        (host):{"version":"1.0.0","dependencies":{"child":"1"},"bundleDependencies":["child"]},
        (child):{"version":"1.0.0","dependencies":{"old":"1"}},
        (old):{"version":"1.0.0"}
    }));
    for bundles in [json!(["child"]), json!(["other"]), json!([])] {
        let ideal = tree(json!({
            "":{"name":"r","dependencies":{"host":"1"}},
            (host):{"version":"1.0.0","dependencies":{"child":"1"},"bundleDependencies":bundles},
            (child):{"version":"2.0.0","dependencies":{"fresh":"1"}},
            (fresh):{"version":"1.0.0"}
        }));
        let diff = FilteredDiff::calculate(&actual, &ideal, &[], dir.path()).unwrap();
        if bundles == json!([]) {
            assert_eq!(diff.added, [fresh]);
            assert_eq!(diff.removed, [old]);
            assert_eq!(diff.changed, [child]);
        } else {
            assert!(diff.removed.is_empty() && diff.changed.is_empty());
            if bundles == json!(["child"]) {
                assert!(diff.added.is_empty());
                assert_eq!(diff.unchanged, [host, child, old]);
            } else {
                assert_eq!(diff.added, [child, old]);
                assert_eq!(diff.unchanged, [host]);
            }
        }
        assert!(ideal.inventory.get(fresh).is_some());
    }
}

// npm 11.21.3 Diff.calculate: the transferred child retains its old
// optional flag. Omitting it prunes the traversal, not the installation.
#[test]
fn omitted_bundle_transfers_use_the_installed_child_flags() {
    use modpkg_arborist::Flags;

    let dir = tempfile::tempdir().unwrap();
    let host = "node_modules/host";
    let child = "node_modules/host/node_modules/child";
    let leaf = "node_modules/host/node_modules/child/node_modules/leaf";
    let make = |optional, present| {
        let field = if optional {
            "optionalDependencies"
        } else {
            "dependencies"
        };
        let mut packages = json!({
            "":{"name":"r","dependencies":{"host":"1"}},
            (host):{"version":"1.0.0",(field):{"child":"1"},"bundleDependencies":["child"]}
        });
        if present {
            packages[child] = json!({"version":"1.0.0","dependencies":{"leaf":"1"}});
            packages[leaf] = json!({"version":"1.0.0"});
        }
        tree(packages)
    };
    let omit = Flags {
        optional: true,
        ..Default::default()
    };
    for original in [true, false] {
        let actual = make(original, true);
        for mask in 0..4 {
            let ideal = make(mask & 1 != 0, mask & 2 != 0);
            let diff = FilteredDiff::calculate_with_omit(&actual, &ideal, &[], dir.path(), omit);
            let diff = diff.unwrap();
            assert!(diff.added.is_empty() && diff.removed.is_empty() && diff.changed.is_empty());
            if original {
                assert_eq!(diff.unchanged, [host]);
            } else {
                assert_eq!(diff.unchanged, [host, child, leaf]);
            }
        }
    }
}

// npm/cli 7acc3775 lib/diff.js diffNode swaps children using inBundle,
// then getAction inspects inDepBundle. npm 11.21.3 Diff.calculate.
#[test]
fn root_bundle_changes_the_action_after_a_nested_transfer() {
    let dir = tempfile::tempdir().unwrap();
    let host = "node_modules/host";
    let child = "node_modules/host/node_modules/child";
    let leaf = "node_modules/host/node_modules/child/node_modules/leaf";
    let make = |bundled, installed| {
        let names = if bundled { json!(["host"]) } else { json!([]) };
        let mut packages = json!({
            "":{"name":"r","dependencies":{"host":"1"},"bundleDependencies":names},
            (host):{"version":"1.0.0","dependencies":{"child":"1"},"bundleDependencies":["child"]}
        });
        if installed {
            packages[child] = json!({"version":"1.0.0","dependencies":{"leaf":"1"}});
            packages[leaf] = json!({"version":"1.0.0"});
        }
        tree(packages)
    };
    for old in [true, false] {
        let actual = make(old, true);
        for new in [true, false] {
            let ideal = make(new, false);
            let diff = FilteredDiff::calculate(&actual, &ideal, &[], dir.path()).unwrap();
            assert!(diff.removed.is_empty() && diff.changed.is_empty());
            if new {
                assert_eq!(diff.added, [child, leaf]);
                assert_eq!(diff.unchanged, [host]);
            } else {
                assert!(diff.added.is_empty());
                assert_eq!(diff.unchanged, [host, child, leaf]);
            }
        }
    }
}

// npm 11.21.3 Diff.calculate flattens allChildren(root) and never
// calls diffNode on the workspace directory itself.
#[test]
fn workspace_containers_do_not_transfer_missing_bundled_children() {
    let dir = tempfile::tempdir().unwrap();
    let host = "node_modules/host";
    let child = "packages/host/node_modules/child";
    let make = |installed| {
        let mut packages = json!({
            "":{"name":"r","workspaces":["packages/*"]},
            (host):{"link":true,"resolved":"packages/host"},
            "packages/host":{
                "name":"host","version":"1.0.0","dependencies":{"child":"1"},
                "bundleDependencies":["child"]
            }
        });
        if installed {
            packages[child] = json!({"version":"1.0.0"});
        }
        tree(packages)
    };
    let diff = FilteredDiff::calculate(&make(true), &make(false), &[], dir.path()).unwrap();
    assert_eq!(diff.removed, [child]);
    assert_eq!(diff.unchanged, [host]);
}

// npm/cli 7acc3775 lib/arborist/load-virtual.js #checkRootEdges and
// lib/diff.js diffNode call Node.shouldOmit with the hydrated flags.
#[test]
fn virtual_diff_uses_recorded_omit_flags_until_the_manifest_changes() {
    use modpkg_arborist::Flags;
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let slot = "node_modules/tool";
    let omit = Flags {
        dev: true,
        ..Flags::default()
    };
    for dev in [false, true] {
        let field = if dev {
            "devDependencies"
        } else {
            "dependencies"
        };
        let mut manifest = json!({"name":"app",(field):{"tool":"1"}});
        let lock = json!({"lockfileVersion":3,"packages":{
            "":manifest,(slot):{"version":"1.0.0","dev":!dev}
        }});
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        for edited in [false, true] {
            if edited {
                manifest[field]["tool"] = json!("^1");
            }
            fs::write(root.join("package.json"), manifest.to_string()).unwrap();
            let tree = Arborist::new(root).load_virtual().unwrap();
            let diff = FilteredDiff::calculate_with_omit(&tree, &tree, &[], root, omit).unwrap();
            if dev == edited {
                assert_eq!(diff.removed, [slot]);
                assert!(diff.unchanged.is_empty());
            } else {
                assert_eq!(diff.unchanged, [slot]);
                assert!(diff.removed.is_empty());
            }
        }
    }
}
