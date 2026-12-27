//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js.
//! Each fetch resolves a packument in memory. Every resolved edge is
//! checked against the expected provider location and version.
use modpkg_arborist::{Arborist, Edge, Error, Node, Tree};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn registry(manifests: &[Value], edge: &Edge) -> Result<Value, Error> {
    manifests
        .iter()
        .rev()
        .find(|pkg| {
            pkg["name"] == edge.name
                && modpkg_node_semver::satisfies(pkg["version"].as_str().unwrap(), &edge.spec)
        })
        .cloned()
        .ok_or_else(|| Error::new("ETARGET", format!("{}@{}", edge.name, edge.spec)))
}

fn dep<'a>(tree: &'a Tree, from: &str, name: &str, version: &str) -> &'a Node {
    let source = tree.inventory.get(from).unwrap();
    let edge = &source.edges_out[name];
    assert!(tree.edge_valid(edge), "{edge:?}");
    let node = tree.inventory.get(edge.to.as_ref().unwrap()).unwrap();
    assert_eq!(node.version.as_deref(), Some(version), "{edge:?}");
    node
}

fn write(root: &Path, loc: &str, pkg: &Value) {
    let dir = root.join(loc);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
}

#[test]
fn reject_inconsistent_direct_requests() {
    for field in ["dependencies", "devDependencies", "peerDependencies"] {
        let pkg = json!({"name":"root",(field):{"abbrev":"1.0.3"},"overrides":{"abbrev":"1.1.1"}});
        let err =
            Arborist::build_ideal_tree(pkg, |_| panic!("conflict must precede fetch")).unwrap_err();
        assert_eq!(err.code, "EOVERRIDE");
    }
}

#[test]
fn nested_ranges_and_direct_references() {
    let versions = ["1.0.0", "1.0.1", "2.0.0"];
    let mut manifests = Vec::new();
    for version in versions {
        manifests.push(json!({"name":"foo","version":version,"dependencies":{"bar":version}}));
        manifests.push(json!({"name":"bar","version":version}));
    }
    for (foo, bar, overrides, expected) in [
        ("1.0.1", None, json!({"bar":"2.0.0"}), "2.0.0"),
        (
            "1.0.1",
            Some("2.0.0"),
            json!({"foo":{"bar":"2.0.0"}}),
            "2.0.0",
        ),
        (
            "1.0.1",
            Some("2.0.0"),
            json!({"foo@2":{"bar":"2.0.0"}}),
            "1.0.1",
        ),
        (
            "2.0.0",
            Some("1.0.1"),
            json!({"foo":{"bar":"1.0.1"}}),
            "1.0.1",
        ),
        ("2.0.0", Some("1.0.1"), json!({"bar":"1.0.1"}), "1.0.1"),
        (
            "2.0.0",
            Some("1.0.1"),
            json!({"foo":{"bar":"$bar"}}),
            "1.0.1",
        ),
        ("2.0.0", Some("1.0.1"), json!({"bar":"$bar"}), "1.0.1"),
    ] {
        let mut root = json!({"name":"root","dependencies":{"foo":foo},"overrides":overrides});
        if let Some(version) = bar {
            root["dependencies"]["bar"] = version.into();
        }
        let tree = Arborist::build_ideal_tree(root, |edge| registry(&manifests, edge)).unwrap();
        let entry = dep(&tree, "", "foo", foo);
        let nested = dep(&tree, &entry.location, "bar", expected);
        if let Some(version) = bar {
            let direct = dep(&tree, "", "bar", version);
            assert_eq!(direct.location == nested.location, version == expected);
        }
        assert_eq!(
            nested.location,
            if bar.is_some_and(|v| v != expected) {
                "node_modules/foo/node_modules/bar"
            } else {
                "node_modules/bar"
            }
        );
    }
}

#[test]
fn peer_dependency_overrides() {
    // Upstream's two peerDependency cases use regular dependencies in
    // the mocked packument. Cover both the literal input and real peer edges.
    for field in ["dependencies", "peerDependencies"] {
        for rules in [json!({"foo":{"bar":"2.0.0"}}), json!({"bar":"2.0.0"})] {
            let root = json!({"name":"root","dependencies":{"foo":"1.0.1"},"overrides":rules});
            let manifests = [
                json!({"name":"foo","version":"1.0.1",(field):{"bar":"1.0.1"}}),
                json!({"name":"bar","version":"1.0.1"}),
                json!({"name":"bar","version":"2.0.0"}),
            ];
            let tree = Arborist::build_ideal_tree(root, |edge| registry(&manifests, edge)).unwrap();
            let foo = dep(&tree, "", "foo", "1.0.1");
            assert_eq!(
                dep(&tree, &foo.location, "bar", "2.0.0").location,
                "node_modules/bar"
            );
        }
    }
}

#[test]
fn nested_cycle() {
    let root =
        json!({"name":"root","dependencies":{"foo":"1.0.1"},"overrides":{"foo":{"foo":"2.0.0"}}});
    let mut manifests = Vec::new();
    for version in ["1.0.0", "1.0.1", "2.0.0"] {
        for (name, next) in [("foo", "bar"), ("bar", "baz"), ("baz", "foo")] {
            manifests.push(json!({"name":name,"version":version,"dependencies":{(next):version}}));
        }
    }
    let mut requests = 0;
    let tree = Arborist::build_ideal_tree(root, |edge| {
        requests += 1;
        assert!(requests < 16);
        registry(&manifests, edge)
    })
    .unwrap();
    let mut from = "";
    for (name, version) in [
        ("foo", "1.0.1"),
        ("bar", "1.0.1"),
        ("baz", "1.0.1"),
        ("foo", "2.0.0"),
    ] {
        from = &dep(&tree, from, name, version).location;
    }
}

#[test]
fn resolve_competing_peer_sets() {
    let manifests = [
        json!({"name":"a","version":"1.0.0","peerDependencies":{"b":"1.0.0"}}),
        json!({"name":"b","version":"1.0.0","peerDependencies":{"c":"2.0.0"}}),
        json!({"name":"b","version":"2.0.0","peerDependencies":{"c":"2.0.0"}}),
        json!({"name":"c","version":"2.0.0"}),
        json!({"name":"d","version":"2.0.0","peerDependencies":{"b":"2.0.0"}}),
    ];
    let mut root = json!({"name":"root","dependencies":{"a":"1.x","d":"2.x"}});
    let build = |pkg| Arborist::build_ideal_tree(pkg, |edge| registry(&manifests, edge));
    assert_eq!(build(root.clone()).unwrap_err().code, "ERESOLVE");
    root["overrides"] = json!({"a":{"b":"2"}});
    let tree = build(root).unwrap();
    let a = dep(&tree, "", "a", "1.0.0");
    let d = dep(&tree, "", "d", "2.0.0");
    let b = dep(&tree, &a.location, "b", "2.0.0");
    assert_eq!(b.location, dep(&tree, &d.location, "b", "2.0.0").location);
    dep(&tree, &b.location, "c", "2.0.0");
}

#[test]
fn file_link_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let root =
        json!({"name":"root","dependencies":{"a":"file:./pkgs/a"},"overrides":{"baz":"2.0.0"}});
    write(dir.path(), "", &root);
    write(
        dir.path(),
        "pkgs/a",
        &json!({"name":"a","version":"1.0.0","dependencies":{"bar":"1.0.0"}}),
    );
    let manifests = [
        json!({"name":"bar","version":"1.0.0","dependencies":{"baz":"^1.0.0"}}),
        json!({"name":"baz","version":"1.0.0"}),
        json!({"name":"baz","version":"2.0.0"}),
    ];
    let tree = Arborist::new(dir.path())
        .build_ideal_tree_at(root, None, &[], |edge| registry(&manifests, edge))
        .unwrap();
    let bar = dep(&tree, "pkgs/a", "bar", "1.0.0");
    dep(&tree, &bar.location, "baz", "2.0.0");
}

#[test]
fn workspace_dependency() {
    let dir = tempfile::tempdir().unwrap();
    let root = json!({"name":"root","dependencies":{"foo":"1.0.1"},"overrides":{"bar":"2.0.0"},"workspaces":["./workspaces/*"]});
    write(dir.path(), "", &root);
    write(
        dir.path(),
        "workspaces/foo",
        &json!({"name":"foo","version":"1.0.1","dependencies":{"bar":"1.0.0"}}),
    );
    let tree = Arborist::new(dir.path())
        .build_ideal_tree_at(root, None, &[], |edge| {
            registry(&[json!({"name":"bar","version":"2.0.0"})], edge)
        })
        .unwrap();
    let foo = dep(&tree, "", "foo", "1.0.1");
    dep(&tree, foo.target.as_ref().unwrap(), "bar", "2.0.0");
}

#[test]
fn subsequent_workspace_install() {
    let dir = tempfile::tempdir().unwrap();
    let root = json!({"name":"root","version":"1.0.0","workspaces":["onepackage"],"dependencies":{"abbrev":"^1.1.1","wrappy":"1.0.1"},"overrides":{"abbrev":"^1.1.1","wrappy":"1.0.1"}});
    write(dir.path(), "", &root);
    write(
        dir.path(),
        "onepackage",
        &json!({"name":"onepackage","version":"1.0.0","dependencies":{"abbrev":"1.0.3","wrappy":"1.0.1"}}),
    );
    let arb = Arborist::new(dir.path());
    let first = arb
        .build_ideal_tree_at(root.clone(), None, &[], |edge| {
            registry(
                &[
                    json!({"name":"abbrev","version":"1.1.1"}),
                    json!({"name":"wrappy","version":"1.0.1"}),
                ],
                edge,
            )
        })
        .unwrap();
    fs::write(
        dir.path().join("package-lock.json"),
        first.lockfile().unwrap().to_string(),
    )
    .unwrap();
    let lock = arb.load_virtual().unwrap();
    let second = arb
        .build_ideal_tree_at(root, Some(&lock), &[], |_| panic!("unexpected refetch"))
        .unwrap();
    for tree in [&first, &second] {
        let abbrev = dep(tree, "", "abbrev", "1.1.1");
        let ws = dep(tree, "onepackage", "abbrev", "1.1.1");
        assert_eq!(ws.location, abbrev.location);
        assert!(tree
            .inventory
            .get("onepackage/node_modules/abbrev")
            .is_none());
        assert!(
            tree.inventory.get("onepackage").unwrap().edges_out["abbrev"]
                .override_key
                .is_some()
        );
    }
    assert_eq!(first.lockfile().unwrap(), second.lockfile().unwrap());
}

#[test]
fn root_bundle_declarations() {
    for (dependencies, bundled) in [
        (json!({"foo":"1.0.0"}), json!(["foo"])),
        (json!({"b":"1.0.0","c":"1.0.0"}), json!(true)),
    ] {
        let root = json!({"name":"root","dependencies":dependencies,"bundledDependencies":bundled,"overrides":{"bar":"2.0.0"}});
        let mut requests = 0;
        let tree = Arborist::build_ideal_tree(root, |edge| {
            requests += 1;
            assert!(requests <= 4);
            Ok(if edge.name == "bar" {
                json!({"name":"bar","version":"2.0.0"})
            } else {
                json!({"name":edge.name,"version":"1.0.0","dependencies":{"bar":"1.0.0"}})
            })
        })
        .unwrap();
        for name in dependencies.as_object().unwrap().keys() {
            let source = dep(&tree, "", name, "1.0.0");
            assert_eq!(
                dep(&tree, &source.location, "bar", "2.0.0").location,
                "node_modules/bar"
            );
        }
    }
}

#[test]
fn root_directory_policy() {
    let dir = tempfile::tempdir().unwrap();
    let pkg =
        json!({"name":"root-pkg","version":"1.0.0","dependencies":{"dir-dep":"file:./dir-dep"}});
    write(dir.path(), "", &pkg);
    write(
        dir.path(),
        "dir-dep",
        &json!({"name":"dir-dep","version":"1.0.0"}),
    );
    let build = |arb: Arborist| {
        arb.build_ideal_tree_at(pkg.clone(), None, &[], |_| {
            panic!("directory must not reach fetch")
        })
    };
    let tree = build(Arborist::new(dir.path()).with_root_directories(None)).unwrap();
    let direct = dep(&tree, "", "dir-dep", "1.0.0");
    assert_eq!(direct.target.as_deref(), Some("dir-dep"));
    let denied = build(Arborist::new(dir.path()).with_locked_directories(None)).unwrap_err();
    assert_eq!(denied.code, "EALLOWDIRECTORY");
}

#[test]
fn transitive_directory_policy() {
    for (section, child) in [
        ("dependencies", "child"),
        ("optionalDependencies", "opt-child"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root =
            json!({"name":"root-pkg","version":"1.0.0","dependencies":{"parent":"file:./parent"}});
        write(dir.path(), "", &root);
        write(
            dir.path(),
            "parent",
            &json!({"name":"parent","version":"1.0.0",(section):{(child):format!("file:./{child}")}}),
        );
        write(
            dir.path(),
            &format!("parent/{child}"),
            &json!({"name":child,"version":"1.0.0"}),
        );
        let tree = Arborist::new(dir.path())
            .with_root_directories(None)
            .build_ideal_tree_at(root, None, &[], |_| {
                panic!("directory must not reach fetch")
            });
        if section == "dependencies" {
            assert_eq!(tree.unwrap_err().code, "EALLOWDIRECTORY");
        } else {
            let tree = tree.unwrap();
            assert_eq!(
                dep(&tree, "", "parent", "1.0.0").target.as_deref(),
                Some("parent")
            );
            let edge = &tree.inventory.get("parent").unwrap().edges_out[child];
            // build-ideal-tree.js records the failed optional branch for
            // diagnostics while leaving it out of the serialized lock.
            assert!(edge.optional());
            let location = edge.to.as_deref().unwrap();
            let blocked = tree.inventory.get(location).unwrap();
            assert!(blocked.inert());
            assert_eq!(blocked.errors[0].code, "EALLOWDIRECTORY");
            assert!(tree.lockfile().unwrap()["packages"].get(location).is_none());
        }
    }
}
