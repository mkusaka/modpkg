// Translated from test/calc-dep-flags.js (no reset) and test/optional-set.js.
use indexmap::IndexSet;
use modpkg_arborist::{Arborist, Flags, Shrinkwrap, Tree};
use serde_json::{json, Value};

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

// npm/cli 7acc3775 test/node.js: "if in all three, use dev" and
// "shouldOmit method". Only a project top loads devDependencies.
#[test]
fn duplicate_requests_obey_the_workspace_dev_boundary() {
    let owner = json!({
        "name":"app","version":"1.0.0",
        "dependencies":{"foo":"2"},
        "peerDependencies":{"foo":">=1"},
        "devDependencies":{"foo":"1.x"}
    });
    let tree = graph(json!({
        "":{"workspaces":["app"],"dependencies":{"consumer":"1"}},
        "app":owner,
        "node_modules/app":{"link":true,"resolved":"app"},
        "app/node_modules/foo":{"version":"1.2.3"},
        "node_modules/consumer":{
            "version":"1.0.0",
            "dependencies":{"foo":"2"},
            "peerDependencies":{"foo":">=1"},
            "devDependencies":{"foo":"1.x"}
        },
        "node_modules/consumer/node_modules/foo":{"version":"2.0.0"}
    }));
    let flags = tree.calc_dep_flags(Flags::default());
    let dev = Flags {
        dev: true,
        ..Default::default()
    };
    let peer = Flags {
        peer: true,
        ..Default::default()
    };
    for (parent, spec, expected) in [
        ("app", "1.x", dev),
        ("node_modules/consumer", "2", Flags::default()),
    ] {
        let edge = &tree.inventory.get(parent).unwrap().edges_out["foo"];
        assert_eq!(edge.spec, spec);
        assert!(tree.edge_valid(edge));
        let loc = edge.to.as_deref().unwrap();
        assert_eq!(flags[loc], expected, "{parent}");
        assert_eq!(tree.should_omit_at(loc, flags[loc], dev), expected.dev);
        assert!(!tree.should_omit_at(loc, flags[loc], peer));
    }
}

#[test]
fn no_reset() {
    let tree =
        graph(json!({"":{"dependencies":{"foo":""}},"node_modules/foo":{"version":"1.2.3"}}));
    let flags = tree.calc_dep_flags(Flags {
        dev: true,
        peer: true,
        dev_optional: true,
        ..Default::default()
    });
    for loc in ["", "node_modules/foo"] {
        assert!(flags[loc].dev);
        assert!(!flags[loc].optional);
        assert!(!flags[loc].extraneous);
        assert!(flags[loc].peer);
    }
    assert!(flags[""].dev_optional);
    assert!(!flags["node_modules/foo"].dev_optional);
    let reset = tree.calc_dep_flags(Flags::default());
    assert_eq!(reset[""], Flags::default());
    assert_eq!(reset["node_modules/foo"], Flags::default());
}

#[test]
fn optional_branch() {
    let tree = graph(json!({
        "":{"dependencies":{"a":"","c":""},"optionalDependencies":{"i":""}},
        "node_modules/a":{"optionalDependencies":{"o":""}},
        "node_modules/b":{"dependencies":{"c":""}},
        "node_modules/c":{"optionalDependencies":{"b":""}},
        "node_modules/o":{"dependencies":{"m":""},"optionalDependencies":{"i":""}},
        "node_modules/m":{"optionalDependencies":{"n":""}},
        "node_modules/n":{},
        "node_modules/i":{"dependencies":{"j":""}},
        "node_modules/j":{}
    }));
    let flags = tree.calc_dep_flags(Flags::default());
    for (node, expected) in [
        ("j", vec!["j", "i"]),
        ("o", vec!["o", "m", "n"]),
        ("m", vec!["o", "m", "n"]),
        ("b", vec!["b"]),
    ] {
        let location = format!("node_modules/{node}");
        assert!(flags[location.as_str()].optional);
        let set = tree.optional_set(&location, &IndexSet::new()).unwrap();
        assert_eq!(set.len(), expected.len());
        for name in expected {
            assert!(set.contains(&format!("node_modules/{name}")));
        }
    }
}

#[test]
fn inert_external_dependents() {
    let tree = graph(json!({
        "":{"optionalDependencies":{"opt-p":"","opt-q":""}},
        "node_modules/opt-p":{"dependencies":{"shared-dep":""}},
        "node_modules/opt-q":{"dependencies":{"shared-dep":""}},
        "node_modules/shared-dep":{}
    }));
    let first = tree
        .optional_set("node_modules/opt-p", &IndexSet::new())
        .unwrap();
    assert!(first.contains("node_modules/opt-p"));
    assert!(!first.contains("node_modules/shared-dep"));
    let second = tree.optional_set("node_modules/opt-q", &first).unwrap();
    assert!(second.contains("node_modules/opt-q"));
    assert!(second.contains("node_modules/shared-dep"));
    assert_eq!(second.len(), 2);
}

// Port of "flag stuff" in workspaces/arborist/test/calc-dep-flags.js.
#[test]
fn overlap_propagates_through_shared_children_and_links() {
    let tree = graph(json!({
        "":{"dependencies":{"prod":"*"},"devDependencies":{"dev":"*"},"optionalDependencies":{"optional":"*"},"peerDependencies":{"peer":"*","peeroptional":"*"},"peerDependenciesMeta":{"peeroptional":{"optional":true}}},
        "node_modules/prod":{"dependencies":{"proddep":"*"},"peerDependencies":{"metapeer":"*"}},
        "node_modules/metapeer":{"dependencies":{"metapeerdep":"*"}},
        "node_modules/metapeerdep":{},
        "node_modules/extraneous":{},
        "node_modules/peeroptional":{"dependencies":{"optional":"*"}},
        "node_modules/proddep":{"dependencies":{"proddep":"*"}},
        "node_modules/dev":{"dependencies":{"devdep":"*"}},
        "node_modules/devdep":{"dependencies":{"devoptional":"*","proddep":"*","linky":"*"},"optionalDependencies":{"devandoptional":"*"}},
        "node_modules/optional":{"dependencies":{"devoptional":"*","missing":"*"}},
        "node_modules/devoptional":{"dependencies":{"shared":"*"}},
        "node_modules/shared":{},
        "node_modules/devandoptional":{},
        "node_modules/linky":{"link":true,"resolved":"y/z"},
        "y/z":{"name":"linky","dependencies":{"linklink":"*"}},
        "node_modules/linklink":{"link":true,"resolved":"other"},
        "other":{"name":"linklink"},
        "node_modules/peer":{"dependencies":{"peerdep":"*"}},
        "node_modules/peerdep":{}
    }));
    let flags = tree.calc_dep_flags(Flags::default());
    assert_eq!(flags["node_modules/proddep"], Flags::default());
    assert_eq!(flags["node_modules/prod"], Flags::default());
    assert!(flags["node_modules/extraneous"].extraneous);
    assert!(tree
        .inventory
        .get("node_modules/optional")
        .unwrap()
        .edges_out["missing"]
        .missing());
    assert_eq!(
        flags["node_modules/optional"],
        Flags {
            optional: true,
            ..Default::default()
        }
    );
    for path in [
        "node_modules/peer",
        "node_modules/peerdep",
        "node_modules/metapeer",
        "node_modules/metapeerdep",
    ] {
        assert_eq!(
            flags[path],
            Flags {
                peer: true,
                ..Default::default()
            },
            "{path}"
        );
    }
    assert_eq!(
        flags["node_modules/peeroptional"],
        Flags {
            peer: true,
            optional: true,
            extraneous: true,
            ..Default::default()
        }
    );
    for path in ["node_modules/devoptional", "node_modules/shared"] {
        assert_eq!(
            flags[path],
            Flags {
                dev_optional: true,
                ..Default::default()
            }
        );
    }
    for path in [
        "node_modules/dev",
        "node_modules/devdep",
        "node_modules/linky",
        "y/z",
        "node_modules/linklink",
        "other",
    ] {
        assert_eq!(
            flags[path],
            Flags {
                dev: true,
                ..Default::default()
            }
        );
    }
    assert_eq!(
        flags["node_modules/devandoptional"],
        Flags {
            dev: true,
            optional: true,
            ..Default::default()
        }
    );
    let hidden = tree.hidden_lockfile().unwrap();
    let packages = &hidden["packages"];
    assert_eq!(
        packages["node_modules/peeroptional"],
        json!({"dependencies":{"optional":"*"},"extraneous":true})
    );
    assert_eq!(packages["node_modules/shared"], json!({"devOptional":true}));
    assert_eq!(
        packages["node_modules/devandoptional"],
        json!({"dev":true,"optional":true})
    );
    assert_eq!(packages["node_modules/metapeerdep"], json!({"peer":true}));
}

// test/calc-dep-flags.js: set parents to not extraneous when visiting.
#[test]
fn linked_descendant_keeps_physical_and_filesystem_parents() {
    let tree = graph(json!({
        "":{"dependencies":{"baz":"file:node_modules/asdf/node_modules/baz","foo":"file:bar/foo"}},
        "bar":{},
        "bar/foo":{"name":"foo","version":"1.2.3"},
        "node_modules/asdf":{"version":"1.2.3"},
        "node_modules/asdf/node_modules/baz":{"version":"1.2.3"},
        "node_modules/foo":{"link":true,"resolved":"bar/foo"},
        "node_modules/baz":{"link":true,"resolved":"node_modules/asdf/node_modules/baz"}
    }));
    for (location, flags) in tree.calc_dep_flags(Flags::default()) {
        assert!(!flags.extraneous, "{location}");
    }
}

// test/calc-dep-flags.js: multiple links to one target keep the most permissive flags.
#[test]
fn multiple_links_to_one_workspace_only_unset_flags() {
    for order in [["app", "tools"], ["tools", "app"]] {
        let tree = graph(json!({
            "":{"name":"root","workspaces":order},
            "app":{"name":"app","version":"1.0.0","devDependencies":{"tools":"*"}},
            "tools":{"name":"tools","version":"1.0.0"},
            "node_modules/app":{"link":true,"resolved":"app"},
            "node_modules/tools":{"link":true,"resolved":"tools"},
            "app/node_modules/tools":{"link":true,"resolved":"tools"}
        }));
        let flags = tree.calc_dep_flags(Flags::default());
        assert_eq!(flags["tools"], Flags::default());
        assert_eq!(flags["app"], Flags::default());
        assert!(flags["app/node_modules/tools"].dev);
    }
}

// test/calc-dep-flags.js: check null target in link. In a filesystem
// inventory a dangling link is an error node with no target.
#[cfg(unix)]
#[test]
fn missing_link_target_with_and_without_reset() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    std::fs::write(
        root.join("package.json"),
        r#"{"dependencies":{"foo":"file:missing"}}"#,
    )
    .unwrap();
    std::fs::create_dir(root.join("node_modules")).unwrap();
    std::os::unix::fs::symlink("../missing", root.join("node_modules/foo")).unwrap();
    let tree = Arborist::new(root).load_actual().unwrap();
    let link = tree.inventory.get("node_modules/foo").unwrap();
    assert!(link.target.is_none());
    assert_eq!(link.errors[0].code, "ENOENT");
    for dev in [false, true] {
        let initial = Flags {
            dev,
            ..Default::default()
        };
        let flags = tree.calc_dep_flags(initial);
        assert_eq!(flags[""], initial);
        assert_eq!(flags["node_modules/foo"], initial);
    }
}

// This fixture has two simple root-to-shared paths. The cycle adds
// no new entry path, so path classification is independent of queue order.
fn shared_flags(left: [&str; 2], right: [&str; 2]) -> Flags {
    let paths = [left, right];
    let dev = paths.iter().all(|p| p.contains(&"dev"));
    let optional_path = |p: &[&str; 2]| p.contains(&"optional") || p.contains(&"peerOptional");
    let optional = paths.iter().all(optional_path);
    let either = paths.iter().all(|p| p.contains(&"dev") || optional_path(p));
    // npm queues a destination only when at least one flag clears.
    // A development path ending in an optional peer clears none. If
    // both routes do that, the whole cycle retains its initial flags
    // and is absent from the final devOptional cleanup pass.
    let unseen = paths.iter().all(|p| *p == ["dev", "peerOptional"]);
    Flags {
        dev,
        optional,
        dev_optional: unseen || (either && !dev && !optional),
        peer: paths
            .iter()
            .all(|p| p.iter().any(|k| k.starts_with("peer"))),
        extraneous: paths.iter().all(|p| p.contains(&"peerOptional")),
    }
}

fn request(pkg: &mut Value, name: &str, kind: &str) {
    let field = match kind {
        "prod" => "dependencies",
        "dev" => "devDependencies",
        "optional" => "optionalDependencies",
        "peer" | "peerOptional" => "peerDependencies",
        _ => unreachable!(),
    };
    pkg[field][name] = json!("*");
    if kind == "peerOptional" {
        pkg["peerDependenciesMeta"][name] = json!({"optional": true});
    }
}

fn cycle_case(packages: Value, expected: Flags, tail: &str) -> Value {
    let tree = graph(packages.clone());
    let flags = tree.calc_dep_flags(Flags::default());
    assert_eq!(flags.len(), packages.as_object().unwrap().len());
    let shared = if packages["node_modules/shared"]["link"] == true {
        "packages/shared"
    } else {
        "node_modules/shared"
    };
    assert_eq!(flags[shared], expected, "{packages}");
    assert_eq!(flags[tail], expected, "{packages}");
    if flags.len() == 6 && tail != "node_modules/tail" {
        assert_eq!(flags["node_modules/tail"], Flags::default(), "{packages}");
    }
    let mut rows = json!({});
    for (path, f) in flags {
        let mut omit = Vec::new();
        for mask in 0..8 {
            omit.push(tree.should_omit_at(
                path,
                f,
                Flags {
                    dev: mask & 1 != 0,
                    optional: mask & 2 != 0,
                    peer: mask & 4 != 0,
                    ..Default::default()
                },
            ));
        }
        let flags = [f.dev, f.optional, f.dev_optional, f.peer, f.extraneous];
        rows[path] = json!([flags, omit]);
    }
    json!([packages, rows])
}

// Exercise calc-dep-flags and Node.shouldOmit on a shared, cyclic branch.
// Only the project root can supply development edges in this layout.
#[test]
fn converging_edges_and_cycles_under_all_omit_sets() {
    use std::process::{Command, Stdio};

    let kinds = ["prod", "optional", "peer", "peerOptional", "dev"];
    let mut cases = Vec::new();
    for left in kinds {
        for right in kinds {
            for &a in &kinds[..4] {
                for &b in &kinds[..4] {
                    let mut root = json!({"name":"root","version":"1.0.0"});
                    request(&mut root, "left", left);
                    request(&mut root, "right", right);
                    let mut packages = json!({"":root});
                    for (name, kind) in [("left", a), ("right", b)] {
                        let mut pkg = json!({"name":name,"version":"1.0.0"});
                        request(&mut pkg, "shared", kind);
                        packages[format!("node_modules/{name}")] = pkg;
                    }
                    for (from, to) in [("shared", "tail"), ("tail", "shared")] {
                        let mut pkg = json!({"name":from,"version":"1.0.0"});
                        request(&mut pkg, to, "prod");
                        packages[format!("node_modules/{from}")] = pkg;
                    }
                    let expected = shared_flags([left, a], [right, b]);
                    cases.push(cycle_case(packages.clone(), expected, "node_modules/tail"));

                    // Exercise the same cycle across a filesystem boundary.
                    // A second link shadows the root link for the left parent
                    // while both resolve to one physical package.
                    let mut linked = packages.clone();
                    linked["packages/shared"] = linked["node_modules/shared"].take();
                    let link = json!({"link":true,"resolved":"packages/shared"});
                    linked["node_modules/shared"] = link.clone();
                    cases.push(cycle_case(linked.clone(), expected, "node_modules/tail"));
                    linked["node_modules/left/node_modules/shared"] = link;
                    cases.push(cycle_case(linked, expected, "node_modules/tail"));

                    // A nested copy shadows the root provider. Only the nested
                    // copy should inherit the flags of the shared cycle.
                    let nested = "node_modules/shared/node_modules/tail";
                    let entries = packages.as_object_mut().unwrap();
                    let tail = entries.remove("node_modules/tail").unwrap();
                    entries.insert(nested.into(), tail);
                    cases.push(cycle_case(packages.clone(), expected, nested));

                    request(&mut packages[""], "tail", "prod");
                    packages["node_modules/tail"] = json!({"name":"tail","version":"2.0.0"});
                    cases.push(cycle_case(packages, expected, nested));
                }
            }
        }
    }
    assert_eq!(cases.len(), 2000);
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut child = Command::new("node")
            .arg("-e")
            .arg(include_str!("support/dep-flags.cjs"))
            .arg(oracle)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        serde_json::to_writer(child.stdin.take().unwrap(), &cases).unwrap();
        assert!(child.wait().unwrap().success());
    }
}

// npm/cli 7acc3775 test/calc-dep-flags.js "flag stuff": preserve both
// nested parents, using in-project targets for this lockfile fixture.
#[test]
fn dev_flags_follow_nested_links_from_the_first_target() {
    let tree = graph(json!({
        "":{"devDependencies":{"dev":"*"}},
        "node_modules/dev":{"version":"1.2.3","dependencies":{"devdep":"*"}},
        "node_modules/devdep":{"version":"1.2.3","dependencies":{"linky":"*"}},
        "node_modules/devdep/node_modules/linky":{"link":true,"resolved":"y/z"},
        "y/z":{"name":"linky","version":"1.2.3","dependencies":{"linklink":"*"}},
        "y/z/node_modules/linklink":{"link":true,"resolved":"other"},
        "other":{"name":"linklink","version":"1.2.3"}
    }));
    let flags = tree.calc_dep_flags(Flags::default());
    for location in [
        "node_modules/dev",
        "node_modules/devdep",
        "node_modules/devdep/node_modules/linky",
        "y/z",
        "y/z/node_modules/linklink",
        "other",
    ] {
        assert_eq!(
            flags[location],
            Flags {
                dev: true,
                ..Default::default()
            },
            "{location}"
        );
    }
}

// npm/cli 7acc3775 test/optional-set.js shared-dep, extended with a
// failing child, two cycles, a missing edge, and an outside production pin.
#[test]
fn optional_failures_preserve_the_boundary_and_shared_cycles() {
    for pinned in [false, true] {
        let mut packages = json!({
            "":{"optionalDependencies":{"p":"*","q":"*"}},
            "node_modules/p":{"dependencies":{"fail":"*","x":"*"}},
            "node_modules/q":{"dependencies":{"fail2":"*","x":"*"}},
            "node_modules/fail":{"dependencies":{"p":"*"}},
            "node_modules/fail2":{},
            "node_modules/x":{"dependencies":{"y":"*"}},
            "node_modules/y":{"dependencies":{"x":"*","missing":"*"}}
        });
        if pinned {
            packages[""]["dependencies"] = json!({"y":"*"});
        }
        let tree = graph(packages);
        let p = ("fail", "p");
        let q = ("fail2", "q");
        for order in [[p, q], [q, p]] {
            let mut inert = IndexSet::new();
            for (failed, owner) in order {
                let path = |name: &str| format!("node_modules/{name}");
                let actual = tree.optional_set(&path(failed), &inert).unwrap();
                let mut expected = vec![path(failed), path(owner)];
                if !inert.is_empty() && !pinned {
                    expected.extend([path("x"), path("y")]);
                }
                assert!(actual.iter().eq(expected.iter()), "{failed}: {actual:?}");
                inert.extend(actual);
            }
        }
    }
}

// npm/cli 7acc3775 test/optional-set.js "shared-dep" after opt-p
// has been removed entirely. It cannot become a parent of the next
// failure or prevent the surviving owner from collecting its child.
#[test]
fn detached_optional_consumers_do_not_extend_the_failure_boundary() {
    let first = "node_modules/opt-p";
    let second = "node_modules/opt-q";
    let shared = "node_modules/shared-dep";
    let mut tree = graph(json!({
        "":{"optionalDependencies":{"opt-p":"1","opt-q":"1"}},
        (first):{"version":"1.0.0","dependencies":{"shared-dep":"1"}},
        (second):{"version":"1.0.0","dependencies":{"shared-dep":"1"}},
        (shared):{"version":"1.0.0"}
    }));
    let inert = IndexSet::new();
    let before = tree.optional_set(second, &inert).unwrap();
    assert_eq!(before.len(), 1);
    tree.inventory.delete(first).unwrap();
    for start in [shared, second] {
        let set = tree.optional_set(start, &inert).unwrap();
        assert_eq!(set.len(), 2);
        assert!(set.contains(second));
        assert!(set.contains(shared));
    }
    tree.inventory.delete(shared).unwrap();
    let last = tree.optional_set(second, &inert).unwrap();
    assert_eq!(last.len(), 1);
    assert!(last.contains(second));
}
