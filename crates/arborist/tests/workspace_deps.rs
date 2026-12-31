//! npm/cli workspaces/arborist/test/arborist/index.js
use modpkg_arborist::{Arborist, Shrinkwrap, Tree};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn check<'a>(set: impl IntoIterator<Item = &'a str>, expected: &[&str]) {
    assert_eq!(
        set.into_iter().collect::<BTreeSet<_>>(),
        expected.iter().copied().collect::<BTreeSet<_>>()
    );
}

#[test]
fn workspace_nodes_and_deps() {
    let mut packages = json!({
        "":{"workspaces":["pkgs/*"],"dependencies":{"once":"*"}},
        "pkgs/a":{"name":"a"},
        "pkgs/b":{"name":"b","dependencies":{"abbrev":"*"}},
        "node_modules/a":{"link":true,"resolved":"pkgs/a"},
        "node_modules/b":{"link":true,"resolved":"pkgs/b"},
        "node_modules/abbrev":{"version":"1.2.3"},
        "node_modules/once":{"version":"1.0.0","dependencies":{"wrappy":"*"}},
        "node_modules/wrappy":{"version":"1.0.0"}
    });
    let tree = graph(packages.clone());
    let nodes = tree.workspace_nodes(tree.root().unwrap(), &["b"], |_, msg| panic!("{msg}"));
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].location, "pkgs/b");
    check(
        tree.workspace_dependency_set(&["b"], false, |_, _| {}),
        &["pkgs/b", "node_modules/abbrev"],
    );
    check(
        tree.workspace_dependency_set(&["b"], true, |_, _| {}),
        &[
            "pkgs/b",
            "node_modules/abbrev",
            "node_modules/once",
            "node_modules/wrappy",
        ],
    );
    check(
        tree.exclude_workspaces_dependency_set(),
        &["node_modules/once", "node_modules/wrappy"],
    );
    packages["pkgs/b"]["dependencies"]["xyz"] = json!("1.2.3");
    packages["pkgs/a/node_modules/abbrev"] = packages["node_modules/abbrev"].take();
    packages["node_modules/abbrev"] = json!({"link":true,"resolved":"pkgs/a/node_modules/abbrev"});
    check(
        graph(packages.clone()).workspace_dependency_set(&["b"], false, |_, _| {}),
        &[
            "pkgs/b",
            "node_modules/abbrev",
            "pkgs/a/node_modules/abbrev",
        ],
    );
    packages["pkgs/b/node_modules/extra"] = json!({"version":"1.2.3"});
    packages["pkgs/b"]["dependencies"]["foobarbaz"] = json!("1.2.3");
    packages["pkgs/b/node_modules/foobarbaz"] = json!({"version":"1.2.3"});
    check(
        graph(packages).workspace_dependency_set(&["b"], false, |_, _| {}),
        &[
            "pkgs/b",
            "node_modules/abbrev",
            "pkgs/a/node_modules/abbrev",
            "pkgs/b/node_modules/extra",
            "pkgs/b/node_modules/foobarbaz",
        ],
    );
}

#[test]
fn exclude_set_keeps_shared_metadeps() {
    let tree = graph(json!({
        "":{"workspaces":["pkgs/*"],"dependencies":{"foo":"","fritzy":""}},
        "pkgs/a":{"name":"a","dependencies":{"baz":""}},
        "pkgs/b":{"name":"b","dependencies":{"fritzy":""}},
        "node_modules/a":{"link":true,"resolved":"pkgs/a"},
        "node_modules/b":{"link":true,"resolved":"pkgs/b"},
        "node_modules/foo":{"version":"0.1.1","dependencies":{"bar":"","asdf":""}},
        "node_modules/bar":{"version":"0.2.0"},
        "node_modules/baz":{"version":"9.2.0"},
        "node_modules/fritzy":{"version":"2.2.9","optionalDependencies":{"isaacs":""}}
    }));
    check(
        tree.exclude_workspaces_dependency_set(),
        &[
            "node_modules/foo",
            "node_modules/bar",
            "node_modules/fritzy",
        ],
    );
}

#[test]
fn append_direct_extras_in_workspace_traversal_order() {
    let tree = graph(json!({
        "":{"name":"project","workspaces":["pkgs/*"]},
        "pkgs/a":{"name":"a"},
        "pkgs/b":{"name":"b"},
        "pkgs/a/node_modules/extra":{"version":"1.0.0"},
        "pkgs/b/node_modules/z":{"version":"1.0.0"},
        "pkgs/b/node_modules/m":{"version":"1.0.0"},
        "pkgs/b/node_modules/m/node_modules/unselected":{"version":"1.0.0"}
    }));
    let actual: Vec<_> = tree
        .workspace_dependency_set(&["b", "a", "b"], false, |_, msg| panic!("{msg}"))
        .into_iter()
        .collect();
    assert_eq!(
        actual,
        [
            "pkgs/b",
            "pkgs/a",
            "pkgs/b/node_modules/z",
            "pkgs/b/node_modules/m",
            "pkgs/a/node_modules/extra"
        ]
    );
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let output = std::process::Command::new("node")
            .arg("-e")
            .arg(r#"
                const Arborist = require('node:module').createRequire(process.argv[1])('@npmcli/arborist')
                const { Node } = Arborist
                const { resolve } = require('node:path')
                const root = new Node({path: process.cwd(), pkg: {name: 'project'}})
                root.workspaces = new Map(['a', 'b'].map(name => [name, resolve('pkgs', name)]))
                const extra = (parent, name) => new Node({parent, name, extraneous: true})
                for (const [name, path] of root.workspaces) {
                  const member = new Node({root, path, pkg: {name}})
                  if (name === 'a') {
                    extra(member, 'extra')
                  } else {
                    extra(member, 'z')
                    extra(extra(member, 'm'), 'unselected')
                  }
                }
                const result = new Arborist().workspaceDependencySet(root, ['b', 'a', 'b'], false)
                console.log(JSON.stringify(Array.from(result, n => n.location)))
            "#)
            .arg(oracle)
            .output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let expected: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(json!(actual), expected);
    }
}

#[test]
fn root_dependency_order_follows_first_visit_through_shared_and_cyclic_edges() {
    let packages = json!({
        "":{"name":"project","dependencies":{"first":"1","second":"1","third":"1"}},
        "node_modules/first":{"version":"1.0.0","dependencies":{"left":"1"}},
        "node_modules/second":{"version":"1.0.0","dependencies":{"right":"1"}},
        "node_modules/third":{"version":"1.0.0","dependencies":{"first":"1"}},
        "node_modules/left":{"version":"1.0.0","dependencies":{"third":"1"}},
        "node_modules/right":{"version":"1.0.0"}
    });
    let tree = graph(packages.clone());
    let actual: Vec<_> = tree
        .exclude_workspaces_dependency_set()
        .into_iter()
        .collect();
    assert_eq!(
        actual,
        [
            "node_modules/first",
            "node_modules/second",
            "node_modules/third",
            "node_modules/left",
            "node_modules/right"
        ]
    );
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let output = std::process::Command::new("node")
            .arg("-e")
            .arg(r#"
                const Arborist = require('node:module').createRequire(process.argv[1])('@npmcli/arborist')
                const packages = JSON.parse(process.argv[2])
                const root = new Arborist.Node({path: process.cwd(), pkg: packages['']})
                for (const [location, pkg] of Object.entries(packages)) {
                  if (location) {
                    new Arborist.Node({parent: root, name: location.split('/')[1], pkg})
                  }
                }
                const nodes = new Arborist().excludeWorkspacesDependencySet(root)
                console.log(JSON.stringify(Array.from(nodes, n => n.location)))
            "#)
            .arg(oracle)
            .arg(packages.to_string())
            .output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let expected: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(json!(actual), expected);
    }
}

// npm/cli 7acc3775 test/arborist/index.js workspaceDependencySet.
// An unrelated root link keeps a physical child alive without making it
// part of the selected workspace's dependency closure.
#[test]
fn workspace_filter_distinguishes_live_link_targets_from_private_extras() {
    for extra in [false, true] {
        let mut packages = json!({
            "":{
                "name":"p","workspaces":["app","other"],
                "dependencies":{"alias":"file:app/node_modules/live"}
            },
            "app":{"name":"app","version":"1.0.0","dependencies":{"owned":"1"}},
            "other":{"name":"other","version":"1.0.0"},
            "node_modules/app":{"link":true,"resolved":"app"},
            "node_modules/other":{"link":true,"resolved":"other"},
            "node_modules/alias":{"link":true,"resolved":"app/node_modules/live"},
            "app/node_modules/owned":{"version":"1.0.0"},
            "app/node_modules/live":{"version":"1.0.0"},
            "other/node_modules/extra":{"version":"1.0.0"}
        });
        if extra {
            packages["app/node_modules/extra"] = json!({"version":"1.0.0"});
            packages["app/node_modules/extra/node_modules/child"] = json!({"version":"1.0.0"});
        }
        let tree = graph(packages);
        // npm/cli 7acc3775 test/diff.js "extraneous pruning in workspaces".
        // The extra is included once without descending to its own child.
        let filter = [tree.inventory.get("app").unwrap()];
        let dir = std::path::Path::new(".");
        let diff = modpkg_arborist::FilteredDiff::calculate(&tree, &tree, &filter, dir).unwrap();
        let mut expected = vec!["app/node_modules/owned", "node_modules/app"];
        if extra {
            expected.insert(0, "app/node_modules/extra");
        }
        assert_eq!(diff.unchanged, expected);
        for include_root in [false, true] {
            for workspace in [None, Some("app"), Some("other")] {
                let mut expected = Vec::new();
                expected.extend(workspace);
                if include_root {
                    expected.push("node_modules/alias");
                }
                if workspace == Some("app") {
                    expected.push("app/node_modules/owned");
                    if extra {
                        expected.push("app/node_modules/extra");
                    }
                }
                if workspace == Some("other") {
                    expected.push("other/node_modules/extra");
                }
                let names = workspace.as_slice();
                let actual = tree.workspace_dependency_set(names, include_root, |_, _| {});
                assert!(actual.into_iter().eq(expected));
            }
        }
    }
}

// npm/cli 7acc3775 lib/arborist/index.js workspaceDependencySet,
// lib/calc-dep-flags.js and lib/node.js shouldOmit. A case collision
// retains two filter targets but only the last dependency edge is live.
#[test]
fn workspace_filter_spelling_and_omission_follow_different_maps() {
    use modpkg_arborist::Flags;
    use std::path::Path;

    let left = "packages/left";
    let right = "packages/right";
    let shared = "node_modules/k";
    let base = Path::new("/project");
    for active in ["foo", "FOO"] {
        let mut entries = [("foo", left), ("FOO", right)];
        if active == "foo" {
            entries.reverse();
        }
        let slot = format!("node_modules/{active}");
        let target = entries[1].1;
        let mut tree = graph(json!({
            "":{"name":"r","devDependencies":{"k":"1"}},
            (left):{"name":"foo","dependencies":{"k":"1"}},
            (right):{"name":"FOO","optionalDependencies":{"k":"1"}},
            (slot):{"link":true,"resolved":target},
            (shared):{"version":"1.0.0"}
        }));
        let members = entries
            .into_iter()
            .map(|(name, path)| (name.to_owned(), base.join(path)))
            .collect();
        tree.set_workspaces(members, base).unwrap();
        let flags = tree.calc_dep_flags(Flags::default());
        for (name, location) in entries {
            let deps = tree.workspace_dependency_set(&[name], false, |_, _| panic!());
            check(deps, &[location, shared]);
            let node = tree.inventory.get(location).unwrap();
            assert_eq!(tree.is_workspace(node), active == name);
            assert_eq!(flags[location].extraneous, active != name);
        }
        let overlap = active == "FOO";
        assert_eq!(flags[shared].dev_optional, overlap);
        assert!(!flags[shared].dev && !flags[shared].optional);
        for (dev, optional) in [(true, false), (false, true), (true, true)] {
            let omit = Flags {
                dev,
                optional,
                ..Default::default()
            };
            let omitted = tree.should_omit_at(shared, flags[shared], omit);
            assert_eq!(omitted, overlap && dev && optional);
        }
    }
}

// npm/cli@7acc3775 lib/arborist/index.js workspaceDependencySet reads
// child.extraneous from the virtual tree. A changed root invalidates it.
#[test]
fn virtual_workspace_extras_follow_flag_trust_and_recalculation() {
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let member = "packages/member";
    let child = "packages/member/node_modules/extra";
    let pkg = json!({"name":"member","version":"1.0.0"});
    fs::create_dir_all(dir.join(member)).unwrap();
    fs::write(dir.join(member).join("package.json"), pkg.to_string()).unwrap();
    let root = json!({"name":"root","workspaces":["packages/*"]});
    for recorded in [false, true] {
        let lock = json!({"lockfileVersion":3,"requires":true,"packages":{
            "":root,(member):pkg,
            "node_modules/member":{"link":true,"resolved":member},
            (child):{"version":"1.0.0","extraneous":recorded}
        }});
        fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
        for changed in [false, true] {
            let mut live = root.clone();
            if changed {
                live["dependencies"] = json!({"missing":"1"});
            }
            fs::write(dir.join("package.json"), live.to_string()).unwrap();
            let tree = Arborist::new(dir).load_virtual().unwrap();
            let selected = tree.workspace_dependency_set(&["member"], false, |_, _| panic!());
            assert!(selected.contains(member));
            assert_eq!(selected.contains(child), recorded || changed);
        }
    }
}

// npm/cli 7acc3775 lib/arborist/index.js workspaceDependencySet after
// Node.root detaches the former destination of an edge.
#[test]
fn workspace_selection_does_not_retain_removed_root_slots_or_link_targets() {
    let mut tree = graph(json!({
        "":{"workspaces":["pkgs/*"],"dependencies":{"gone":"*"}},
        "pkgs/a":{"name":"a","dependencies":{"alias":"file:../../lib"}},
        "node_modules/a":{"link":true,"resolved":"pkgs/a"},
        "node_modules/gone":{"version":"1.0.0"},
        "node_modules/alias":{"link":true,"resolved":"lib"},
        "lib":{"name":"alias","version":"1.0.0"}
    }));
    tree.inventory.delete("node_modules/gone").unwrap();
    tree.inventory.delete("lib").unwrap();
    check(
        tree.workspace_dependency_set(&["a"], true, |_, _| {}),
        &["pkgs/a", "node_modules/alias"],
    );
}

// excludeWorkspacesDependencySet checks the current edgesIn of a provider.
// A stale root entry cannot retain a workspace-only dependency.
#[test]
fn excluding_workspaces_ignores_stale_root_reverse_entries() {
    let mut tree = graph(json!({
        "":{"workspaces":["pkgs/*"],"dependencies":{"shared":"*"}},
        "pkgs/a":{"name":"a"},
        "node_modules/a":{"name":"a","version":"1.0.0","dependencies":{"shared":"*"}},
        "node_modules/shared":{"version":"1.0.0"}
    }));
    let member = tree.inventory.get("node_modules/a").unwrap();
    assert!(tree.is_workspace(member));
    check(
        tree.exclude_workspaces_dependency_set(),
        &["node_modules/shared"],
    );
    let mut root = tree.root().unwrap().clone();
    root.edges_out["shared"].to = None;
    tree.inventory.add(root);
    check(tree.exclude_workspaces_dependency_set(), &[]);
}
