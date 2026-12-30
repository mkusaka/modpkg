//! Rust ports from npm/cli workspaces/arborist/test/{node,dep-valid,edge}.js.
use modpkg_arborist::{Arborist, Flags, Node, Shrinkwrap};
use serde_json::{json, Value};

fn foo(pkg: Value) -> Node {
    Node::new("node_modules/foo", pkg).unwrap()
}

#[test]
fn dependency_sources_and_fallback_ranges() {
    let node = foo(json!({}));
    assert!(node.dep_valid(""));
    assert!(foo(json!({"version":"1.2.3"})).dep_valid("1.x"));
    let v2 = foo(json!({"version":"2.2.3"}));
    assert!(!v2.dep_valid("1.x"));
    assert!(v2.check_dependency(Some("1.x"), Some("2.x")).unwrap());
    let mut link = node.clone();
    link.target = Some("/some/path".into());
    assert!(link.dep_valid("file:/some/path"));
    assert!(!link.dep_valid("file:/some/other/path"));
    assert!(!node.dep_valid("file:/some/path"));
    assert!(
        foo(json!({"version":"1.2.3","resolved":"git://host/repo#somebranch"}))
            .dep_valid("git://host/repo#semver:1.x")
    );
    assert!(foo(json!({"name":"bar","version":"1.2.3"})).dep_valid("npm:bar@1.2.3"));
    let url = "https://registry/abbrev-1.1.1.tgz";
    assert!(foo(json!({"resolved":url})).dep_valid(url));
    let git = foo(json!({"resolved":"git+ssh://git@github.com/foo/bar"}));
    assert!(git.dep_valid("git+ssh://git@github.com/foo/bar.git"));
    assert!(!git.dep_valid("git+ssh://git@github.com/bar/foo.git"));
    assert!(!node.dep_valid("git+ssh://git@github.com/bar/foo.git"));
    let tarball = std::path::absolute("tarball.tgz").unwrap();
    let path = tarball.to_str().unwrap();
    assert!(foo(json!({"resolved":format!("file:{path}")})).dep_valid(path));
    assert!(!foo(json!({"resolved":"file:/path/to/other/tarball.tgz"}))
        .dep_valid("/path/to/tarball.tgz"));
    assert!(!link.dep_valid("/path/to/tarball.tgz"));
    assert!(foo(json!({"_requested":{"saveSpec":"file:tarball.tgz"}})).dep_valid("./tarball.tgz"));
    assert!(!node.dep_valid("./tarball.tgz"));
    assert!(
        foo(json!({"resolved":"https://registry.npmjs.org/foo/foo-1.2.3.tgz"})).dep_valid("latest")
    );
    assert!(
        !foo(json!({"resolved":"git+https://registry.npmjs.org/foo/foo-1.2.3.git"}))
            .dep_valid("latest")
    );
    assert!(!node.dep_valid("latest"));
}

#[test]
fn invalid_tag_diagnostic() {
    let node = Node::new("node_modules/kid", json!({})).unwrap();
    let spec = "!!@#$%!#@$!";
    let error = node.check_dependency(Some(spec), None).unwrap_err();
    assert!(error.message.contains("Invalid tag name"));
    assert!(error.message.contains(spec));
    assert!(error.message.contains("kid"));
    assert!(!node.dep_valid(spec));
}

#[test]
fn missing_request_diagnostic() {
    let node = Node::new("node_modules/kid", json!({})).unwrap();
    let error = node.check_dependency(None, None).unwrap_err();
    assert!(error.message.contains("Invalid dependency specifier"));
    assert!(error.message.contains("kid"));
}

#[test]
fn install_links_except_for_workspaces() {
    let mut child = Node::new("node_modules/kid", json!({})).unwrap();
    child.target = Some("/some/path".into());
    assert!(!child.directory_valid("/some/path", true, false));
    assert!(child.directory_valid("/some/path", true, true));
    assert!(!child.directory_valid("/another", true, true));
}

#[test]
fn node_satisfies_named_requests() {
    let url = "https://registry.npmjs.org/foo/-/foo-1.2.3.tgz";
    let mut n = foo(json!({"version":"1.2.3","resolved":url}));
    for request in ["foo", "foo@1", url] {
        assert!(n.satisfies(request), "{request}");
    }
    for request in [
        "foo@2",
        "bar",
        "https://registry.npmjs.org/foo/-/foo-1.2.5.tgz",
    ] {
        assert!(!n.satisfies(request), "{request}");
    }
    n.package["resolved"] = json!("git+ssh://git@github.com/org/foo.git#decafbad1100facefaceface");
    assert!(!n.satisfies(url));
    assert!(n.satisfies("org/foo"));
    assert!(n.satisfies("github:org/foo"));
}

#[test]
fn package_identifiers() {
    let mut parent = Node::new("", json!({})).unwrap();
    parent.name = "path".into();
    assert_eq!(parent.pkgid(), "path@");
    parent.package["name"] = json!("parent");
    assert_eq!(parent.pkgid(), "parent@");
    assert_eq!(
        Node::new("", json!({"name":"parent","version":"1.2.3"}))
            .unwrap()
            .pkgid(),
        "parent@1.2.3"
    );
    // npm/cli 7acc3775 test/node.js "node.pkgid". npm 11.21.3
    // interpolates a present non-string version even for aliases.
    for (version, suffix) in [
        (json!(null), "null"),
        (json!(0), "0"),
        (json!(2.0), "2"),
        (json!(true), "true"),
        (json!(false), "false"),
        (json!({}), "[object Object]"),
        (json!(["v", null, 1]), "v,,1"),
    ] {
        let pkg = json!({"name":"bar","version":version});
        let root = Node::new("", pkg.clone()).unwrap();
        assert_eq!(root.pkgid(), format!("bar@{suffix}"));
        assert_eq!(foo(pkg).pkgid(), format!("foo@npm:bar@{suffix}"));
    }
    assert_eq!(foo(json!({})).pkgid(), "foo@");
    assert_eq!(foo(json!({"version":"1.2.3"})).pkgid(), "foo@1.2.3");
    assert_eq!(
        foo(json!({"name":"bar","version":"1.2.3"})).pkgid(),
        "foo@npm:bar@1.2.3"
    );
}

#[test]
fn in_node_modules_follows_install_location() {
    for (loc, name, expected) in [
        ("path/to/foo/node_modules/a", "a", Some("path/to/foo")),
        ("path/to/foo/node_modules/a", "b", Some("path/to/foo")),
        ("path/to/foo/node_modules/a/b/c", "c", None),
        (
            "path/to/foo/node_modules/@c/d",
            "@a/b/c/d/e",
            Some("path/to/foo"),
        ),
    ] {
        let node = Node::new(loc, json!({"name":name})).unwrap();
        assert_eq!(node.in_node_modules(), expected);
    }
}

#[test]
fn has_install_script() {
    for (pkg, expected) in [
        (json!({}), false),
        (json!({"scripts":{"postinstall":"hello"}}), true),
        (json!({"scripts":{"nothing":"of interest"}}), false),
        (json!({"hasInstallScript":true}), true),
        (json!({"scripts":{"install":""}}), false),
    ] {
        let n = foo(pkg);
        assert_eq!(n.has_install_script(), expected);
        let meta = Shrinkwrap::meta_from_node(&n, Flags::default()).unwrap();
        assert_eq!(meta.get("hasInstallScript").is_some(), expected);
    }
}

#[test]
fn legacy_peers_preserve_children_without_edges() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::write(
        root.join("package.json"),
        r#"{"name":"root","peerDependencies":{"foo":"1.x"}}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("package-lock.json"),
        json!({"lockfileVersion":3,"packages":{"":{},"node_modules/foo":{"version":"1.2.3"}}})
            .to_string(),
    )
    .unwrap();
    let tree = Arborist::new(root)
        .with_legacy_peer_deps(true)
        .load_virtual()
        .unwrap();
    assert!(tree.root().unwrap().edges_out.is_empty());
    assert_eq!(
        tree.inventory
            .get("node_modules/foo")
            .unwrap()
            .version
            .as_deref(),
        Some("1.2.3")
    );
}

fn graph(packages: Value) -> modpkg_arborist::Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn no_override_ignores_bundling() {
    for overrides in [json!({}), json!({"other":"2.x"})] {
        let tree =
            graph(json!({"":{"name":"root","dependencies":{"child":"1.x"},"overrides":overrides}}));
        let edge = &tree.root().unwrap().edges_out["child"];
        assert!(edge.override_key.is_none());
        for version in ["1.0.0", "2.0.0"] {
            let candidate = Node::new("node_modules/child", json!({"version":version})).unwrap();
            assert_eq!(tree.satisfied_by(edge, &candidate), version == "1.0.0");
        }
    }
}

#[test]
fn only_dependency_bundles_use_raw_spec() {
    for nested in [false, true] {
        let tree = graph(json!({
            "":{"name":"root","dependencies":{"a":"1.x"},"overrides":{"bar":"2.x"},"bundleDependencies":["bar"]},
            "node_modules/a":{"name":"a","version":"1.0.0","dependencies":{"bar":"1.x"},"bundleDependencies":["bar"]}
        }));
        let edge = &tree.inventory.get("node_modules/a").unwrap().edges_out["bar"];
        assert_eq!(edge.spec, "2.x");
        assert_eq!(edge.raw_spec, "1.x");
        let location = if nested {
            "node_modules/a/node_modules/bar"
        } else {
            "node_modules/bar"
        };
        for version in ["1.0.0", "2.0.0"] {
            let candidate =
                Node::new(location, json!({"version":version,"inBundle":true})).unwrap();
            assert_eq!(
                tree.satisfied_by(edge, &candidate),
                nested == (version == "1.0.0"),
                "{location} {version}"
            );
        }
    }
}

#[test]
fn overrides_on_parent_do_not_require_target_overrides() {
    let tree = graph(json!({
        "":{"name":"root","version":"1.0.0","dependencies":{"dep":"^1.0.0"},"overrides":{"react":"^18.3.1","react-dom":"^18.3.1"}},
        "node_modules/dep":{"name":"dep","version":"1.0.0","dependencies":{"some-lib":"*"}}
    }));
    assert!(tree.edge_valid(&tree.root().unwrap().edges_out["dep"]));
}

#[test]
fn override_reference_falls_back_to_requesting_manifest() {
    let tree = graph(json!({
        "":{"dependencies":{"parent":"1"},"overrides":{"foo":"$foo"}},
        "node_modules/parent":{"version":"1.0.0","dependencies":{"foo":"1.x"},"devDependencies":{"foo":"^1.2.3"}}
    }));
    assert_eq!(
        tree.inventory.get("node_modules/parent").unwrap().edges_out["foo"].spec,
        "^1.2.3"
    );
}

// Dynamic runTest cases in npm/cli workspaces/arborist/test/place-dep.js.
#[test]
fn basic_and_overridden_placement() {
    for overrides in [json!({}), json!({"bar":"2"})] {
        let mut tree = graph(json!({"":{"dependencies":{"foo":"1"},"overrides":overrides}}));
        let edge = tree.root().unwrap().edges_out["foo"].clone();
        let result = tree
            .place_dep(&edge, &foo(json!({"version":"1.0.0"})))
            .unwrap();
        assert_eq!(result, "node_modules/foo");
        assert!(tree.edge_valid(&tree.root().unwrap().edges_out["foo"]));
        assert_eq!(tree.inventory.get(&result).unwrap().edges_in.len(), 1);
    }
}

#[test]
fn shared_placement_preserves_incoming_edges() {
    for (existing, requested, from, nested) in [
        (None, "1.0.0", "foo", false),
        (Some("1.0.0"), "1.0.1", "foo", false),
        (Some("1.0.1"), "1.0.0", "baz", true),
    ] {
        let mut packages = json!({
            "":{"dependencies":{"foo":"1","baz":"1"}},
            "node_modules/foo":{"version":"1.0.0","dependencies":{"bar":"1"}},
            "node_modules/baz":{"version":"1.0.0","dependencies":{"bar":"1.0.0"}}
        });
        if let Some(version) = existing {
            packages["node_modules/bar"] = json!({"version":version});
        }
        let mut tree = graph(packages);
        let edge = tree
            .inventory
            .get(&format!("node_modules/{from}"))
            .unwrap()
            .edges_out["bar"]
            .clone();
        let dep = Node::new("node_modules/bar", json!({"version":requested})).unwrap();
        tree.place_dep(&edge, &dep).unwrap();
        for name in ["foo", "baz"] {
            let source = tree.inventory.get(&format!("node_modules/{name}")).unwrap();
            let request = &source.edges_out["bar"];
            assert!(tree.edge_valid(request));
            let target = tree.inventory.get(request.to.as_ref().unwrap()).unwrap();
            assert_eq!(
                target.location,
                if nested && name == "baz" {
                    "node_modules/baz/node_modules/bar"
                } else {
                    "node_modules/bar"
                }
            );
            assert_eq!(target.edges_in.len(), if nested { 1 } else { 2 });
            assert!(target
                .edges_in
                .contains(&(source.location.clone(), "bar".into())));
            assert_eq!(
                target.version.as_deref(),
                Some(if nested && name == "foo" {
                    "1.0.1"
                } else {
                    "1.0.0"
                })
            );
        }
    }
}

#[test]
fn override_reference_uses_root_spec() {
    let tree = graph(json!({
        "":{"name":"root","dependencies":{"foo":"^1.0.0"},"overrides":{"foo":"$foo"}},
        "node_modules/foo":{"version":"1.2.3","dependencies":{"bar":"1"}},
        "node_modules/foo/node_modules/bar":{"version":"1.2.3","dependencies":{"foo":"^2.0.0"}}
    }));
    let edge = &tree
        .inventory
        .get("node_modules/foo/node_modules/bar")
        .unwrap()
        .edges_out["foo"];
    assert_eq!(edge.spec, "^1.0.0");
    assert!(tree.edge_valid(edge));
}

#[test]
fn replace_package_refreshes_deps() {
    let mut tree =
        graph(json!({"":{"dependencies":{"a":"1"}},"node_modules/a":{"version":"1.2.3"}}));
    let valid = |t: &modpkg_arborist::Tree| t.edge_valid(&t.root().unwrap().edges_out["a"]);
    assert!(valid(&tree));
    tree.inventory
        .add(Node::new("", json!({"dependencies":{"a":"2"}})).unwrap());
    tree.reload_edges().unwrap();
    assert!(!valid(&tree));
    tree.inventory
        .add(Node::new("node_modules/a", json!({"version":"2.3.4"})).unwrap());
    tree.reload_edges().unwrap();
    assert!(valid(&tree));
}

#[test]
fn reload_revisits_formerly_empty_leaves() {
    let mut tree = graph(json!({"":{},"node_modules/leaf":{}}));
    tree.inventory.add(foo(json!({"version":"1.0.0"})));
    tree.reload_edges().unwrap();
    assert!(tree
        .inventory
        .get("node_modules/leaf")
        .unwrap()
        .edges_out
        .is_empty());
    tree.inventory
        .add(Node::new("node_modules/leaf", json!({"dependencies":{"foo":"1"}})).unwrap());
    tree.reload_edges().unwrap();
    let request = |tree: &modpkg_arborist::Tree| {
        tree.inventory.get("node_modules/leaf").unwrap().edges_out["foo"].clone()
    };
    assert!(tree.edge_valid(&request(&tree)));
    tree.inventory.delete("node_modules/foo");
    tree.reload_edges().unwrap();
    assert!(request(&tree).missing());
    tree.inventory.add(foo(json!({"version":"2.0.0"})));
    tree.reload_edges().unwrap();
    assert_eq!(request(&tree).to.as_deref(), Some("node_modules/foo"));
    assert!(!tree.edge_valid(&request(&tree)));
}

#[test]
fn reload_reaches_children_of_empty_parents() {
    for path in [
        "node_modules/parent/node_modules/child",
        "node_modules/parent/child",
    ] {
        let mut tree =
            graph(json!({"":{},"node_modules/parent":{},(path):{"dependencies":{"foo":"1"}}}));
        for present in [false, true, false] {
            if present {
                tree.inventory.add(foo(json!({"version":"1.0.0"})));
            } else {
                tree.inventory.delete("node_modules/foo");
            }
            tree.reload_edges().unwrap();
            assert!(tree
                .inventory
                .get("node_modules/parent")
                .unwrap()
                .edges_out
                .is_empty());
            assert_eq!(
                tree.inventory.get(path).unwrap().edges_out["foo"]
                    .to
                    .as_deref(),
                present.then_some("node_modules/foo")
            );
        }
    }
}

#[test]
fn reload_refreshes_incoming_edges_in_nested_cycles() {
    let mut tree = graph(json!({"":{"dependencies":{"x":"1"}}}));
    let path = [
        "",
        "node_modules/x",
        "node_modules/y",
        "node_modules/y/node_modules/x",
        "node_modules/y/node_modules/y",
        "node_modules/y/node_modules/y/node_modules/x",
        "node_modules/y/node_modules/y/node_modules/y",
    ];
    assert!(tree.root().unwrap().edges_out["x"].missing());
    for end in 1..path.len() {
        let name = if end % 2 == 1 { "y" } else { "x" };
        let version = if matches!(end, 3 | 4) {
            "2.0.0"
        } else {
            "1.0.0"
        };
        let spec = if matches!(end, 2 | 3 | 6) { "2" } else { "1" };
        tree.inventory.add(
            Node::new(
                path[end],
                json!({"version":version,"dependencies":{(name):spec}}),
            )
            .unwrap(),
        );
        tree.reload_edges().unwrap();
        for i in 0..=end {
            let node = tree.inventory.get(path[i]).unwrap();
            let edge = node.edges_out.values().next().unwrap();
            assert_eq!(tree.edge_valid(edge), i < end, "{i}/{end}");
            let expected = if i < end {
                Some(path[i + 1])
            } else if end == 1 {
                None
            } else {
                Some(path[end - 1])
            };
            assert_eq!(edge.to.as_deref(), expected);
            if let Some(target) = expected {
                assert!(tree
                    .inventory
                    .get(target)
                    .unwrap()
                    .edges_in
                    .contains(&(node.location.clone(), edge.name.clone())));
            }
            for (from, key) in &node.edges_in {
                assert_eq!(
                    tree.inventory.get(from).unwrap().edges_out[key]
                        .to
                        .as_deref(),
                    Some(path[i])
                );
            }
        }
    }
}

#[test]
fn removing_root_override_restores_original_request() {
    let root = json!({"dependencies":{"a":"1"}});
    let mut tree = graph(json!({
        "":{"dependencies":{"a":"1"},"overrides":{"bar":"2"}},
        "node_modules/a":{"version":"1.0.0","dependencies":{"bar":"1"}},
        "node_modules/bar":{"version":"2.0.0"}
    }));
    let request = |tree: &modpkg_arborist::Tree| {
        tree.inventory.get("node_modules/a").unwrap().edges_out["bar"].clone()
    };
    assert!(tree.edge_valid(&request(&tree)));
    tree.inventory.add(Node::new("", root).unwrap());
    tree.reload_edges().unwrap();
    assert_eq!(request(&tree).spec, "1");
    assert!(!tree.edge_valid(&request(&tree)));
}

#[test]
fn override_checks_follow_bundle_owners_before_lock_metadata_is_written() {
    let tree = graph(json!({
        "":{"name":"project","dependencies":{"host":"1"},
            "overrides":{"child":"2.x","shared":"2.x","other":"2.x"}},
        "node_modules/host":{"version":"1.0.0","dependencies":{"child":"1.x","other":"1.x"},
            "bundleDependencies":["child"]},
        "node_modules/host/node_modules/child":{"version":"1.0.0","dependencies":{"shared":"1.x"}},
        "node_modules/host/node_modules/shared":{"version":"1.0.0"},
        "node_modules/host/node_modules/other":{"version":"1.0.0"}
    }));
    let host = "node_modules/host";
    let child = "node_modules/host/node_modules/child";
    for (source, name, bundled) in [
        (host, "child", true),
        (child, "shared", true),
        (host, "other", false),
    ] {
        let edge = &tree.inventory.get(source).unwrap().edges_out[name];
        assert_eq!(edge.raw_spec, "1.x");
        assert_eq!(edge.spec, "2.x");
        let node = tree.inventory.get(edge.to.as_deref().unwrap()).unwrap();
        assert!(node.package.get("inBundle").is_none());
        assert_eq!(tree.bundler(&node.location).is_some(), bundled, "{name}");
        assert_eq!(tree.satisfied_by(edge, node), bundled, "{name}");

        let replacement = Node::new(&node.location, json!({"version":"2.0.0"})).unwrap();
        assert!(tree.satisfied_by(edge, &replacement), "{name}");
    }
}

#[test]
fn link_placement_uses_the_requesting_directory() {
    for (spec, expected, other) in [
        ("./vendor", "packages/app/vendor", "vendor"),
        ("file:vendor", "packages/app/vendor", "vendor"),
        ("file:./vendor", "packages/app/vendor", "vendor"),
        ("../shared", "packages/shared", "shared"),
        ("file:../shared", "packages/shared", "shared"),
    ] {
        let tree = graph(json!({
            "":{"workspaces":["packages/app"]},
            "node_modules/app":{"link":true,"resolved":"packages/app"},
            "packages/app":{"name":"app","dependencies":{"fixture":spec}},
            "packages/app/node_modules/fixture":{"link":true,"resolved":expected},
            (expected):{"name":"fixture","version":"1.0.0"}
        }));
        let edge = &tree.inventory.get("packages/app").unwrap().edges_out["fixture"];
        let installed = tree.inventory.get(edge.to.as_deref().unwrap()).unwrap();
        assert!(tree.edge_valid(edge), "{spec}");
        assert!(tree.satisfied_by(edge, installed), "{spec}");
        let mut candidate = installed.clone();
        candidate.target = Some(other.to_owned());
        assert!(!tree.satisfied_by(edge, &candidate), "{spec}");
        candidate.target = None;
        assert!(!tree.satisfied_by(edge, &candidate), "{spec}");
    }
}

// npm/cli 7acc3775 test/dep-valid.js "links must point at intended
// target" and "range that is acceptable", with a workspace requestor.
#[test]
fn accepted_link_placement_uses_the_requesting_directory() {
    for primary in ["2", "file:../absent"] {
        for (accepted, valid) in [
            ("file:../lib", true),
            ("../lib", true),
            ("file:lib", false),
            ("./lib", false),
            ("file:packages/lib", false),
            ("1", true),
        ] {
            let tree = graph(json!({
                "":{"workspaces":["packages/app"]},
                "node_modules/app":{"link":true,"resolved":"packages/app"},
                "packages/app":{
                    "name":"app","dependencies":{"lib":primary},
                    "acceptDependencies":{"lib":accepted}
                },
                "node_modules/lib":{"link":true,"resolved":"packages/lib"},
                "packages/lib":{"name":"lib","version":"1.0.0"}
            }));
            let edge = &tree.inventory.get("packages/app").unwrap().edges_out["lib"];
            let link = tree.inventory.get("node_modules/lib").unwrap();
            assert_eq!(tree.satisfied_by(edge, link), valid, "{primary} {accepted}");
            if primary == "2" {
                assert_eq!(tree.edge_valid(edge), valid, "{accepted}");
            }
        }
    }
}

// npm/cli 7acc3775 test/edge.js "overrides and bundled deps in
// satisfiedBy" and lib/registry-package-name.js. The pinned revision
// distinguishes project bundles from archives even with inBundle set.
#[test]
fn stored_bundle_hints_cannot_override_the_live_bundle_owner() {
    let slot = "node_modules/a/node_modules/child";
    for project in [true, false] {
        let root = if project { json!(["a"]) } else { json!([]) };
        for declared in ["child", "other"] {
            let bundled = !project && declared == "child";
            for (version, name) in [("1.0.0", "@org/original"), ("2.0.0", "@org/new")] {
                let tree = graph(json!({
                    "":{
                        "name":"root","dependencies":{"a":"1"},"bundleDependencies":root,
                        "overrides":{"child":"npm:@org/new@2"}
                    },
                    "node_modules/a":{
                        "name":"a","version":"1.0.0","bundleDependencies":[declared],
                        "dependencies":{"child":"npm:@org/original@1"}
                    },
                    (slot):{"name":name,"version":version,"inBundle":true}
                }));
                let owner = tree.inventory.get("node_modules/a").unwrap();
                let child = tree.inventory.get(slot).unwrap();
                let edge = &owner.edges_out["child"];
                let valid = bundled == (version == "1.0.0");
                assert_eq!(tree.satisfied_by(edge, child), valid);
                assert_eq!(tree.edge_valid(edge), valid);
                let names = tree.registry_package_names(child);
                if valid {
                    assert_eq!(names, [name]);
                } else {
                    assert!(names.is_empty());
                }
            }
        }
    }
}

// npm/cli 7acc3775 dep-valid.js lockedGitCommittish. The recorded
// request may come from an array. Only the canonical index represents
// the named ref, and acceptDependencies can still select the old ref.
#[test]
fn numeric_git_requests_detect_changed_locked_refs() {
    let old = "github:owner/repo#old";
    let new = "github:owner/repo#new";
    let url = format!("git+ssh://git@github.com/owner/repo.git#{}", "a".repeat(40));
    for section in [
        "dependencies",
        "optionalDependencies",
        "devDependencies",
        "peerDependencies",
    ] {
        for name in ["0", "00"] {
            let slot = format!("node_modules/{name}");
            for (spec, accepted) in [(old, false), (new, false), (new, true)] {
                let lock = Shrinkwrap::from_json(json!({
                    "lockfileVersion":3,"packages":{
                        "":{"name":"root",(section):[old]},
                        (slot.as_str()):{"version":"1.0.0","resolved":url}
                    }
                }))
                .unwrap();
                let mut manifest = json!({"name":"root","dependencies":{(name):spec}});
                if accepted {
                    manifest["acceptDependencies"] = json!([old]);
                }
                let tree = Arborist::load_from_shrinkwrap(lock, Some(manifest)).unwrap();
                let edge = &tree.root().unwrap().edges_out[name];
                let valid = name != "0" || spec == old || accepted;
                assert_eq!(tree.edge_valid(edge), valid, "{section} {name} {spec}");
            }
        }
    }
}

// npm/cli 7acc3775 test/link.js "link gets version from target", extended
// to multiple incoming links and a peer consumer after a manifest edit.
#[test]
fn reloading_edges_refreshes_all_link_versions_without_changing_their_packages() {
    let mut tree = graph(json!({
        "":{},
        "packages/a":{"name":"a","version":"1.0.0"},
        "node_modules/a":{"link":true,"resolved":"packages/a"},
        "node_modules/alias":{"link":true,"resolved":"packages/a"},
        "node_modules/plugin":{"version":"1.0.0","peerDependencies":{"a":"2","alias":"2"}}
    }));
    for version in ["2.0.0", "", "1.0.0"] {
        let mut pkg = json!({"name":"a","description":"new"});
        if !version.is_empty() {
            pkg["version"] = json!(version);
        }
        tree.inventory.add(Node::new("packages/a", pkg).unwrap());
        tree.reload_edges().unwrap();
        let incoming = tree.links_in("packages/a");
        assert_eq!(incoming.len(), 2);
        for link in incoming {
            assert_eq!(link.version(), version);
            assert_eq!(link.target().package["description"], "new");
            assert_eq!(link.package()["version"], "1.0.0");
            assert!(link.package().get("description").is_none());
        }
        let plugin = tree.inventory.get("node_modules/plugin").unwrap();
        for name in ["a", "alias"] {
            let link = tree.inventory.get(&format!("node_modules/{name}")).unwrap();
            assert_eq!(link.version(), version);
            assert_eq!(link.package["version"], "1.0.0");
            let edge = &plugin.edges_out[name];
            assert_eq!(tree.satisfied_by(edge, link), version == "2.0.0");
        }
    }
}

// npm/cli 7acc3775 test/link.js "link resolved is relpath to realpath"
// combined with lib/dep-valid.js remote, tag, git and alias branches.
#[test]
fn link_validation_does_not_borrow_the_targets_download_url() {
    let commit = format!("git+https://github.com/foo/a.git#{}", "a".repeat(40));
    for url in ["https://example.org/a.tgz", commit.as_str()] {
        for (request, valid) in [
            ("1", true),
            ("npm:a@1", true),
            ("latest", false),
            ("npm:a@latest", false),
            ("github:foo/a#semver:1", false),
            (url, false),
        ] {
            let tree = graph(json!({
                "":{"name":"r","dependencies":{"alias":request}},
                "packages/a":{"name":"a","version":"1.0.0","resolved":url,"_resolved":url},
                "node_modules/alias":{"link":true,"resolved":"packages/a"}
            }));
            let edge = &tree.root().unwrap().edges_out["alias"];
            let link = tree.link("node_modules/alias").unwrap();
            assert!(link.target().dep_valid(url));
            assert_eq!(link.node().dep_valid(request), valid, "{request}");
            assert_eq!(tree.edge_valid(edge), valid, "{request}");
        }
    }
}

// npm/cli 7acc3775 lib/dep-valid.js linkValid and accept fallback,
// exercised against npm 11.21.3 Node({ installLinks: true }).
#[test]
fn install_links_checks_directory_and_registry_alternatives_separately() {
    for linked in [false, true] {
        for (request, alternate, physical, link) in [
            ("file:lib", "1", true, true),
            ("file:lib", "2", true, false),
            ("lib/", "2", true, false),
            ("1", "file:lib", true, true),
            ("2", "file:lib", true, false),
            ("2", "lib/", true, false),
            ("2", "owner/repo", false, false),
        ] {
            let pkg = json!({"name":"a","version":"1.0.0"});
            let mut packages = json!({
                "":{"name":"r","dependencies":{"a":request},"acceptDependencies":{"a":alternate}},
                "node_modules/a":pkg
            });
            if linked {
                packages["lib"] = pkg;
                packages["node_modules/a"] = json!({"link":true,"resolved":"lib"});
            }
            let tree = graph(packages);
            let edge = &tree.root().unwrap().edges_out["a"];
            let valid = tree.edge_valid_with_install_links(edge, true);
            let expected = if linked { link } else { physical };
            assert_eq!(valid, expected, "{request} {alternate} {linked}");
        }
    }
}
