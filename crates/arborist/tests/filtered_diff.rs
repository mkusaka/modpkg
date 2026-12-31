//! Translations of npm/cli workspaces/arborist/test/diff.js:234 and :359.
use modpkg_arborist::{Arborist, FilteredDiff, Node, Shrinkwrap, Tree};
use serde_json::{json, Value};
use std::path::Path;

fn tree(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn filtered_diff() {
    let root = json!({"name":"root","dependencies":{"a":"file:a","c":""}});
    let link = json!({"link":true,"resolved":"a"});
    let pkg = json!({"version":"1.2.3"});
    let ideal = tree(json!({
        "":root, "node_modules/a":link, "a":{"name":"a","dependencies":{"b":""}},
        "node_modules/b":pkg, "node_modules/c":pkg
    }));
    let a = ideal.inventory.get("a").unwrap();
    let compare = |actual: &Tree, filter: &Node| {
        FilteredDiff::calculate(actual, &ideal, &[filter], Path::new("."))
    };
    let empty = tree(json!({"":root}));
    assert_eq!(
        compare(&empty, a).unwrap(),
        FilteredDiff {
            added: vec!["node_modules/a".into(), "node_modules/b".into()],
            ..Default::default()
        }
    );
    let mut actual = tree(json!({
        "":root, "node_modules/a":link, "a":{"name":"a","dependencies":{"b":"","d":""}},
        "node_modules/b":pkg, "node_modules/d":pkg
    }));
    assert_eq!(
        compare(&actual, a).unwrap(),
        FilteredDiff {
            removed: vec!["node_modules/d".into()],
            unchanged: vec!["node_modules/a".into(), "node_modules/b".into()],
            ..Default::default()
        }
    );
    let extra = Node::new("node_modules/e", pkg).unwrap();
    actual.inventory.add(extra);
    for declared in [true, false] {
        let mut manifest = root.clone();
        if declared {
            manifest["dependencies"]["e"] = json!("*");
        }
        actual.inventory.add(Node::new("", manifest).unwrap());
        actual.reload_edges().unwrap();
        let e = actual.inventory.get("node_modules/e").unwrap();
        assert_eq!(
            compare(&actual, e).unwrap(),
            FilteredDiff {
                removed: vec!["node_modules/e".into()],
                ..Default::default()
            }
        );
    }
    let outside = Node::new("node_modules/x", json!({"name":"x"})).unwrap();
    assert_eq!(
        compare(&actual, &outside).unwrap_err().message,
        "invalid filterNode: outside idealTree/actualTree"
    );
    // Even a byte-identical copy is a detached node.
    let copy = (*a).clone();
    assert!(compare(&actual, &copy).is_err());
}

#[test]
fn extraneous_pruning_in_workspaces() {
    let mut packages = json!({
        "node_modules/a":{"resolved":"packages/a","link":true},
        "node_modules/b":{"resolved":"packages/b","link":true},
        "node_modules/wrappy":{"version":"1.0.2","extraneous":true},
        "packages/a":{"version":"1.2.3"},
        "packages/a/node_modules/once":{
            "version":"1.4.0","extraneous":true,"dependencies":{"wrappy":"1"}
        },
        "packages/b":{"version":"1.2.3","dependencies":{"once":"*"}},
        "packages/b/node_modules/abbrev":{"version":"1.1.1","extraneous":true},
        "packages/b/node_modules/once":{"version":"1.4.0","dependencies":{"wrappy":"1"}},
        "packages/b/node_modules/wrappy":{"version":"1.0.2"}
    });
    // npm maps physical workspaces. The fixture has a lock but no member
    // manifests on disk, so its root has no outgoing workspace edges.
    let load = |packages| {
        let mut graph = tree(packages);
        let root = Node::new("", json!({"workspaces":["packages/*"]})).unwrap();
        graph.inventory.add(root);
        graph.reload_edges().unwrap();
        graph
    };
    let actual = load(packages.clone());
    packages
        .as_object_mut()
        .unwrap()
        .retain(|_, meta| meta["extraneous"] != true);
    let ideal = load(packages);
    let prune = |member: &str| {
        let filters = [
            ideal.inventory.get(member).unwrap(),
            actual.inventory.get(member).unwrap(),
        ];
        FilteredDiff::calculate(&actual, &ideal, &filters, Path::new(".")).unwrap()
    };
    assert_eq!(
        prune("packages/a"),
        FilteredDiff {
            removed: vec!["packages/a/node_modules/once".into()],
            ..Default::default()
        }
    );
    assert_eq!(
        prune("packages/b"),
        FilteredDiff {
            removed: vec!["packages/b/node_modules/abbrev".into()],
            unchanged: vec![
                "packages/b/node_modules/once".into(),
                "packages/b/node_modules/wrappy".into(),
            ],
            ..Default::default()
        }
    );
}

#[test]
fn cycles_and_missing_bins() {
    let dir = tempfile::tempdir().unwrap();
    let packages = json!({
        "":{"dependencies":{"a":"*"}},
        "node_modules/a":{"version":"1.0.0","dependencies":{"b":"*"}},
        "node_modules/b":{"version":"1.0.0","dependencies":{"a":"*"},"bin":{"b":"cli.js"}}
    });
    let actual = tree(packages.clone());
    let ideal = tree(packages);
    let a = actual.inventory.get("node_modules/a").unwrap();
    let diff = FilteredDiff::calculate(&actual, &ideal, &[a], dir.path()).unwrap();
    assert_eq!(diff.unchanged, ["node_modules/a"]);
    assert_eq!(diff.changed, ["node_modules/b"]);
}

#[test]
fn excluded_parent_blocks_nested_diff_but_not_a_selected_hoist() {
    let actual = tree(json!({
        "":{"dependencies":{"host":"1"}},
        "node_modules/host":{"version":"1.0.0","dependencies":{"nested":"1"}},
        "node_modules/host/node_modules/nested":{"version":"1.0.0","dependencies":{"shared":"1"}},
        "node_modules/shared":{"version":"1.0.0"}
    }));
    let ideal = tree(json!({"":{}}));
    let at = Path::new(".");
    let nested = actual
        .inventory
        .get("node_modules/host/node_modules/nested")
        .unwrap();
    let host = actual.inventory.get("node_modules/host").unwrap();
    let diff = FilteredDiff::calculate(&actual, &ideal, &[nested], at).unwrap();
    assert_eq!(diff.removed, ["node_modules/shared"]);
    let diff = FilteredDiff::calculate(&actual, &ideal, &[nested, host], at).unwrap();
    assert_eq!(
        diff.removed,
        [
            "node_modules/host",
            "node_modules/host/node_modules/nested",
            "node_modules/shared"
        ]
    );
}

#[test]
fn global_diff_checks_prefix_commands_and_nested_local_shims() {
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("lib");
    let host = "node_modules/@scope/app";
    let nested = "node_modules/@scope/app/node_modules/child";
    for (location, name, bin) in [
        (host, "@scope/app", "run-app"),
        (nested, "child", "run-child"),
    ] {
        let path = prefix.join(location);
        fs::create_dir_all(&path).unwrap();
        let pkg = json!({"name":name,"version":"1.0.0","bin":{(bin):"cli.js"}});
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
        fs::write(path.join("cli.js"), "").unwrap();
    }
    let tree = Arborist::new(&prefix).load_global_actual(|_| true).unwrap();
    let changed = |path| FilteredDiff::changes_at(&tree, &tree, path, &prefix).unwrap();
    let shims = |folder: &Path, name: &str| {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join(name), "").unwrap();
        if cfg!(windows) {
            fs::write(folder.join(format!("{name}.cmd")), "").unwrap();
            fs::write(folder.join(format!("{name}.ps1")), "").unwrap();
        }
    };
    let commands = if cfg!(windows) {
        prefix.clone()
    } else {
        tmp.path().join("bin")
    };
    shims(&prefix.join("node_modules/.bin"), "run-app");
    shims(&commands, "run-child");
    assert!(changed(host));
    assert!(changed(nested));
    shims(&commands, "run-app");
    assert!(!changed(host));
    assert!(changed(nested));
    shims(&prefix.join(host).join("node_modules/.bin"), "run-child");
    assert!(!changed(nested));
}

// npm/cli 7acc3775 test/diff.js "filtered diff" and lib/diff.js
// allChildren. A nested filesystem top is not itself a visited package.
#[test]
fn workspace_children_are_visible_through_one_filesystem_level() {
    let inner = "packages/outer/inner";
    let a = "packages/outer/inner/node_modules/a";
    let z = "packages/outer/node_modules/z";
    let mut packages = json!({
        "":{"name":"project","workspaces":["packages/*","packages/outer/*"]},
        (inner):{"name":"inner","version":"1.0.0","dependencies":{"a":"1"}},
        "node_modules/inner":{"link":true,"resolved":inner},
        (a):{"version":"1.0.0"}
    });
    let direct = tree(packages.clone());
    packages["packages/outer"] = json!({
        "name":"outer","version":"1.0.0","dependencies":{"z":"1"}
    });
    packages["node_modules/outer"] = json!({"link":true,"resolved":"packages/outer"});
    packages[z] = json!({"version":"1.0.0"});
    let nested = tree(packages);
    let compare = |actual: &Tree, ideal: &Tree| {
        FilteredDiff::calculate(actual, ideal, &[], Path::new(".")).unwrap()
    };
    assert_eq!(
        compare(&direct, &direct).unchanged,
        ["node_modules/inner", a]
    );
    assert_eq!(
        compare(&nested, &nested).unchanged,
        ["node_modules/inner", "node_modules/outer", z]
    );
    let forward = compare(&direct, &nested);
    assert_eq!(forward.removed, [a]);
    assert_eq!(forward.added, ["node_modules/outer", z]);
    assert_eq!(forward.unchanged, ["node_modules/inner"]);
    let reverse = compare(&nested, &direct);
    assert_eq!(reverse.added, forward.removed);
    assert_eq!(reverse.removed, forward.added);
    for (actual, ideal, adding) in [(&direct, &nested, false), (&nested, &direct, true)] {
        let filters = [ideal.inventory.get(inner).unwrap()];
        let diff = FilteredDiff::calculate(actual, ideal, &filters, Path::new(".")).unwrap();
        if adding {
            assert_eq!(diff.added, [a]);
            assert!(diff.removed.is_empty());
        } else {
            assert_eq!(diff.removed, [a]);
            assert!(diff.added.is_empty());
        }
    }
}

// npm/cli 7acc3775 lib/node.js legacy source fallback and test/diff.js
// "check versions (even if all other metadata is missing)" and
// "a removed patch forces a CHANGE even when other metadata matches".
#[test]
fn diff_uses_effective_node_metadata_before_comparing_sources() {
    let url = "https://example.test/a.tgz";
    let other = "https://example.test/b.tgz";
    let hash = "sha512-YQ==";
    let make = |mut pkg: Value| {
        pkg["version"] = json!("1.0.0");
        tree(json!({
            "":{"name":"project","dependencies":{"a":"1"}},
            "node_modules/a":pkg
        }))
    };
    for (before, after, changes) in [
        (json!({"_resolved":url}), json!({"resolved":url}), false),
        (json!({"_resolved":url}), json!({"_resolved":other}), true),
        (
            json!({"_resolved":"file:/old/path.tgz","_where":"/old"}),
            json!({}),
            false,
        ),
        (
            json!({"resolved":"","_resolved":url}),
            json!({"resolved":url}),
            false,
        ),
        (
            json!({"integrity":"","_integrity":hash}),
            json!({"integrity":hash}),
            false,
        ),
        (json!({"integrity":""}), json!({"integrity":hash}), true),
        (json!({"patched":{"integrity":""}}), json!({}), false),
        (json!({"patched":{"integrity":hash}}), json!({}), true),
        (
            json!({"integrity":hash}),
            json!({"integrity":hash,"patchRemoved":true}),
            true,
        ),
    ] {
        let actual = make(before);
        let ideal = make(after);
        let diff = FilteredDiff::calculate(&actual, &ideal, &[], Path::new(".")).unwrap();
        assert_eq!(!diff.changed.is_empty(), changes);
        assert_eq!(diff.unchanged.is_empty(), changes);
    }
}

// npm/cli 7acc3775 test/diff.js "when a root is a link, traverse the
// target children" and "filtered diff". Locations here are relative to
// the link, so the physical project's paths have a project/ prefix.
#[test]
fn root_link_filters_follow_only_declared_project_links() {
    let ideal = tree(json!({"":{"name":"project"}}));
    let link = "project/node_modules/member";
    let leaf = "project/member/node_modules/leaf";
    for declared in [false, true] {
        let mut packages = json!({
            "":{"name":"project"},
            "project":{"name":"project"},
            "project/node_modules/foo":{"version":"1.2.3"},
            "project/member":{"name":"member","version":"1.0.0","dependencies":{"leaf":"1"}},
            (leaf):{"version":"1.0.0"},
            (link):{"link":true,"resolved":"project/member"}
        });
        if declared {
            packages["project"]["dependencies"] = json!({"member":"file:member"});
        }
        let mut actual = tree(packages);
        let mut root = actual.root().unwrap().clone();
        root.target = Some("project".into());
        actual.inventory.add(root);
        actual.reload_edges().unwrap();
        let all = FilteredDiff::calculate(&actual, &ideal, &[], Path::new(".")).unwrap();
        assert_eq!(all.removed, [leaf, "project/node_modules/foo", link]);
        for path in ["project/member", link] {
            let filters = [actual.inventory.get(path).unwrap()];
            let diff = FilteredDiff::calculate(&actual, &ideal, &filters, Path::new(".")).unwrap();
            if path == link || declared {
                assert_eq!(diff.removed, [leaf, link]);
            } else {
                assert_eq!(diff.removed, [leaf]);
            }
        }
    }
}

// npm/cli 7acc3775 test/diff.js "when a root is a link, traverse the
// target children": allChildren appends each fsChild's children in turn.
#[test]
fn install_order_visits_project_children_before_filesystem_groups() {
    for linked in [false, true] {
        let prefix = if linked { "project/" } else { "" };
        let direct = format!("{prefix}node_modules/foo");
        let first = format!("{prefix}member/node_modules/leaf");
        let second = format!("{prefix}second/node_modules/last");
        let mut packages = json!({"":{"name":"project"}});
        if linked {
            packages["project"] = json!({"name":"project"});
        }
        for name in ["member", "second"] {
            packages[format!("{prefix}{name}")] = json!({"name":name});
        }
        for location in [&second, &first, &direct] {
            packages[location] = json!({"version":"1.0.0"});
        }
        let mut actual = tree(packages);
        if linked {
            let mut root = actual.root().unwrap().clone();
            root.target = Some("project".into());
            actual.inventory.add(root);
            actual.reload_edges().unwrap();
        }
        let ideal = tree(json!({"":{"name":"project"}}));
        let diff = FilteredDiff::calculate(&actual, &ideal, &[], Path::new(".")).unwrap();
        let branches = diff.branches_in_install_order(&actual, &ideal);
        let expected = [direct.as_str(), first.as_str(), second.as_str()];
        assert_eq!(branches[0].removed, expected);
        assert_eq!(branches[0].leaves.len(), 3);
    }
}

// npm 11.21.3 loadVirtual #loadNode followed by Diff.calculate.
// Lexically different file and hosted Git requests can identify the
// same source, while an actual path or ref edit remains a change.
#[test]
fn diff_compares_virtual_resolutions_from_the_project_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let archive = dir.join("vendor/foo.tgz");
    let absolute = format!("file:{}", archive.display());
    let git = "git+ssh://git@github.com/owner/project.git#main";
    let local = "file:vendor/foo.tgz";
    let make = |source: &str| {
        tree(json!({
            "":{"name":"r","dependencies":{"host":"1"}},
            "node_modules/host":{"version":"1.0.0","resolved":source}
        }))
    };
    for (left, right, changed) in [
        (local, "file:./vendor/foo.tgz", false),
        ("./vendor/foo.tgz", local, false),
        (local, absolute.as_str(), false),
        (local, "file:vendor/bar.tgz", true),
        ("github:owner/project#main", git, false),
        ("github:owner/project#next", git, true),
    ] {
        let actual = make(left);
        let ideal = make(right);
        let diff = FilteredDiff::calculate(&actual, &ideal, &[], dir).unwrap();
        assert_eq!(!diff.changed.is_empty(), changed, "{left} {right}");
        assert_eq!(diff.unchanged.is_empty(), changed);
    }
}

// npm/cli 7acc3775 test/diff.js "check versions (even if all other
// metadata is missing)" and "a removed patch forces a CHANGE".
#[test]
fn diff_uses_node_getters_for_version_and_patch_identity() {
    let make = |pkg: Value| {
        let mut tree = tree(json!({"":{"dependencies":{"foo":""}}}));
        tree.inventory
            .add(Node::new("node_modules/foo", pkg).unwrap());
        tree.reload_edges().unwrap();
        tree
    };
    for (left, right, changed) in [
        (json!({"version":1}), json!({"version":2}), true),
        (json!({"version":1}), json!({"version":1.0}), false),
        (json!({"version":false}), json!({}), false),
        (json!({"version":["1"]}), json!({"version":["1"]}), true),
        (
            json!({"patched":{"integrity":["x"]}}),
            json!({"patched":{"integrity":["x"]}}),
            true,
        ),
    ] {
        let actual = make(left);
        let ideal = make(right);
        let diff = FilteredDiff::calculate(&actual, &ideal, &[], Path::new(".")).unwrap();
        assert_eq!(!diff.changed.is_empty(), changed);
        assert_eq!(diff.unchanged.is_empty(), changed);
    }
}

// npm/cli 7acc3775 test/diff.js "filtered diff" and load-virtual.js
// #checkRootEdges. Only extraneous direct children join a filtered branch.
#[test]
fn filtered_virtual_children_follow_the_hydrated_extraneous_bit() {
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let host = "node_modules/host";
    let child = "node_modules/host/node_modules/extra";
    let mut packages = json!({
        "":{"name":"app","dependencies":{"host":"1"}},
        (host):{"version":"1.0.0"}
    });
    let ideal = tree(packages.clone());
    for marked in [false, true] {
        packages[child] = json!({"version":"1.0.0","extraneous":marked});
        let lock = json!({"lockfileVersion":3,"packages":packages});
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        for edited in [false, true] {
            let range = if edited { "^1" } else { "1" };
            let manifest = json!({"name":"app","dependencies":{"host":range}});
            fs::write(root.join("package.json"), manifest.to_string()).unwrap();
            let actual = Arborist::new(root).load_virtual().unwrap();
            let selected = actual.inventory.get(host).unwrap();
            let diff = FilteredDiff::calculate(&actual, &ideal, &[selected], root).unwrap();
            assert_eq!(diff.unchanged, [host]);
            if marked || edited {
                assert_eq!(diff.removed, [child]);
            } else {
                assert!(diff.removed.is_empty());
            }
        }
    }
}

// npm/cli 7acc3775 load-virtual.js #loadFromShrinkwrap trusts supplied
// root.meta when its requests match. Both graph readers see those flags.
#[test]
fn supplied_root_metadata_controls_filtered_extras_and_omitted_releases() {
    use modpkg_arborist::Flags;

    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let host = "node_modules/host";
    let extra = "node_modules/host/node_modules/extra";
    let root = json!({"name":"app","dependencies":{"host":"1"}});
    let ideal = tree(json!({"":root,(host):{"version":"1.0.0"}}));
    let omit = Flags {
        dev: true,
        ..Flags::default()
    };
    for marked in [false, true] {
        let mut actual = tree(json!({"":root}));
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
            "":root,
            (host):{"version":"1.0.0","dev":marked},
            (extra):{"version":"1.0.0","extraneous":marked}
        }}))
        .unwrap();
        Arborist::new(base)
            .load_virtual_into(&mut actual, Some(lock))
            .unwrap();
        let target = actual.inventory.get(host).unwrap();
        let diff = FilteredDiff::calculate(&actual, &ideal, &[target], base).unwrap();
        assert_eq!(diff.removed.iter().any(|p| p == extra), marked);
        let view = actual.printable(base);
        assert_eq!(view["children"]["host"].get("dev").is_some(), marked);
        let diff = FilteredDiff::calculate_with_omit(&actual, &actual, &[], base, omit).unwrap();
        assert_eq!(diff.removed.iter().any(|p| p == host), marked);
    }
}

// npm/cli 7acc3775 lib/diff.js getAction compares Node.resolved after
// each load-virtual.js #loadNode resolved its own lock-relative archive.
#[test]
fn virtual_diff_uses_each_project_path_before_comparing_archives() {
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let load = |project: &str, source: &str| {
        let path = base.join(project);
        fs::create_dir_all(&path).unwrap();
        let pkg = json!({"name":"app","dependencies":{"a":"1"}});
        let lock = json!({"lockfileVersion":3,"packages":{
            "":pkg,
            "node_modules/a":{"version":"1.0.0","resolved":source}
        }});
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
        fs::write(path.join("package-lock.json"), lock.to_string()).unwrap();
        Arborist::new(path).load_virtual().unwrap()
    };
    let actual = load("one", "file:pkg.tgz");
    for (source, changed) in [("file:pkg.tgz", true), ("file:../one/pkg.tgz", false)] {
        let ideal = load("two", source);
        let diff = FilteredDiff::calculate(&actual, &ideal, &[], base).unwrap();
        assert_eq!(diff.unchanged.is_empty(), changed);
        assert_eq!(!diff.changed.is_empty(), changed);
    }
    assert!(!base.join("one/pkg.tgz").exists());
}
