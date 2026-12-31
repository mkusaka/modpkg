// Translations from test/can-place-dep.js, basic placement check tests.
use modpkg_arborist::{Arborist, CanPlaceDep, Node, Placement, Shrinkwrap};
use serde_json::json;

#[test]
fn basic_placement_checks() {
    use Placement::*;
    for (spec, current, nested, target, version, explicit, expected) in [
        ("1.x", None, None, "", "1.2.3", false, Ok),
        ("1.x", Some("1.0.0"), None, "", "1.2.3", false, Replace),
        (
            "1.x",
            Some("1.0.0"),
            Some("2.x"),
            "node_modules/b",
            "2.3.4",
            false,
            Ok,
        ),
        (
            "1.x",
            Some("1.0.0"),
            Some("2"),
            "",
            "2.3.4",
            false,
            Conflict,
        ),
        ("1.x", None, Some("2"), "", "2.3.4", false, Conflict),
        ("1", Some("1.2.3"), None, "", "1.2.3", false, Keep),
        ("2.3.4", Some("1.2.3"), None, "", "1.2.3", false, Keep),
        ("1", Some("1.2.3"), None, "", "1.2.3", true, Replace),
    ] {
        let mut packages =
            json!({"":{"name":"project","version":"1.2.3","dependencies":{"a":spec}}});
        if let Some(v) = current {
            packages["node_modules/a"] = json!({"name":"a","version":v});
        }
        if let Some(v) = nested {
            packages["node_modules/b"] =
                json!({"name":"b","version":"1.0.0","dependencies":{"a":v}});
        }
        let tree = Arborist::load_from_shrinkwrap(
            Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap(),
            None,
        )
        .unwrap();
        let edge = &tree
            .inventory
            .get(if nested.is_some() {
                "node_modules/b"
            } else {
                ""
            })
            .unwrap()
            .edges_out["a"];
        let dep = Node::new("node_modules/a", json!({"name":"a","version":version})).unwrap();
        let check = CanPlaceDep {
            explicit_request: explicit,
            prefer_dedupe: false,
            force_peer_deps: false,
        };
        assert_eq!(
            check.check(&tree, tree.inventory.get(target).unwrap(), edge, &dep),
            expected
        );
    }
}

// npm/cli 7acc3775 test/can-place-dep.js: keep an existing dep that matches.
// Exercise test/node.js "detect that two nodes are the same thing" at placement.
#[test]
fn placement_uses_the_strongest_shared_package_identity() {
    let url = "https://registry.npmjs.org/x/-/x-1.2.3.tgz";
    let mirror = "https://mirror.example/x/-/x-1.2.3.tgz";
    for (current, candidate, expected) in [
        (
            json!({"version":"1.2.3","integrity":"sha512-xyzabc","resolved":url}),
            json!({"version":"1.2.3","integrity":"sha512-xyzabc","resolved":mirror}),
            Placement::Keep,
        ),
        (
            json!({"version":"1.2.3","integrity":"sha512-xyzabc","resolved":url}),
            json!({"version":"1.2.3","integrity":"sha512-foobar","resolved":url}),
            Placement::Replace,
        ),
        (
            json!({"version":"1.2.3-a","resolved":url}),
            json!({"version":"1.2.3-b","resolved":url}),
            Placement::Keep,
        ),
    ] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"project","dependencies":{"x":"*"}},
                "node_modules/x":current
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let root = tree.inventory.get("").unwrap();
        let edge = &root.edges_out["x"];
        let dep = Node::new("node_modules/x", candidate).unwrap();
        let check = CanPlaceDep::default();
        assert_eq!(check.check(&tree, root, edge, &dep), expected);
    }
}

// npm/cli 7acc3775 test/can-place-dep.js:
// "do not keep existing dep that matches, but does not satisfy".
#[test]
fn matching_version_does_not_satisfy_a_new_git_request() {
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{
            "":{"name":"project","version":"1.2.3","dependencies":{"a":"foo/bar"}},
            "node_modules/a":{"name":"a","version":"1.2.3"}
        }
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let root = tree.inventory.get("").unwrap();
    let edge = &root.edges_out["a"];
    let dep = Node::new(
        "node_modules/a",
        json!({"name":"a","version":"1.2.3","resolved":"git+ssh://github.com/foo/bar"}),
    )
    .unwrap();
    let check = CanPlaceDep::default();
    assert_eq!(check.check(&tree, root, edge, &dep), Placement::Replace);
}

// npm/cli 7acc3775 test/can-place-dep.js: "keep an existing dep that
// could dedupe, explicit request, preferDedupe" and its REPLACE counterpart.
// Also exercise test/edge.js alternate ranges when the primary spec fails.
#[test]
fn explicit_dedupe_checks_the_full_requesting_edge() {
    for (spec, accept, prefer_dedupe, expected) in [
        ("*", None, false, Placement::Replace),
        ("*", None, true, Placement::Keep),
        ("2.x", Some("1.x"), true, Placement::Keep),
        ("2.x", Some(""), true, Placement::Keep),
        ("2.x", Some("3.x"), true, Placement::Replace),
    ] {
        let mut project = json!({
            "name":"project","version":"1.2.3","dependencies":{"a":spec,"b":"1.2.3"}
        });
        if let Some(range) = accept {
            project["acceptDependencies"] = json!({"a":range});
        }
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":project,
                "node_modules/a":{"version":"1.2.3"},
                "node_modules/b":{"version":"1.2.3","dependencies":{"a":"1.2.3"}}
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let root = tree.inventory.get("").unwrap();
        let edge = &root.edges_out["a"];
        let dep = Node::new("node_modules/a", json!({"name":"a","version":"2.3.4"})).unwrap();
        let check = CanPlaceDep {
            explicit_request: true,
            prefer_dedupe,
            force_peer_deps: false,
        };
        assert_eq!(
            check.check(&tree, root, edge, &dep),
            expected,
            "{spec} accept={accept:?} prefer_dedupe={prefer_dedupe}"
        );
    }
}

// npm/cli 7acc3775 test/can-place-dep.js: "conflict an existing dep that
// is newer, preferDedupe peerConflict". Also vary the request so the current
// version satisfies it and checkCanPlaceCurrent can fall back to KEEP.
#[test]
fn peer_conflict_only_blocks_the_replacement() {
    use Placement::*;
    for (installed, spec, prefer_dedupe, explicit_request, expected) in [
        ("2.3.4", "2.0.0", true, false, Conflict),
        ("2.3.4", "2", true, false, Keep),
        ("2.0.0", "2", false, false, Keep),
        ("2.0.0", "2", false, true, Conflict),
        ("2.0.0", "2", true, true, Keep),
    ] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"project","version":"1.2.3","dependencies":{"a":"1","c":"2.0.0"}},
                "node_modules/a":{"version":"1.2.3","dependencies":{"b":"2"}},
                "node_modules/b":{"version":installed},
                "node_modules/c":{"version":"2.0.0","dependencies":{"b":spec}}
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let root = tree.inventory.get("").unwrap();
        let edge = &tree.inventory.get("node_modules/c").unwrap().edges_out["b"];
        let version = match installed {
            "2.3.4" => "2.0.0",
            _ => "2.3.4",
        };
        let dep = Node::new(
            "node_modules/b",
            json!({"name":"b","version":version,"peerDependencies":{"a":"3"}}),
        )
        .unwrap();
        let check = CanPlaceDep {
            prefer_dedupe,
            explicit_request,
            force_peer_deps: false,
        };
        assert_eq!(check.check(&tree, root, edge, &dep), expected);
    }
}

#[test]
fn ideal_tree_hoists_nests_and_closes_cycles() {
    let tree = Arborist::build_ideal_tree(json!({"dependencies":{"a":"1","b":"1"}}), |edge| {
        Ok(match (edge.name.as_str(), edge.spec.as_str()) {
            ("a", "1") => json!({"name":"a","version":"1.0.0","dependencies":{"c":"1"}}),
            ("b", "1") => json!({"name":"b","version":"1.0.0","dependencies":{"a":"2","c":"1"}}),
            ("a", "2") => json!({"name":"a","version":"2.0.0"}),
            ("c", "1") => json!({"name":"c","version":"1.0.0","dependencies":{"a":"1"}}),
            _ => panic!("unexpected request"),
        })
    })
    .unwrap();
    assert_eq!(tree.inventory.iter().len(), 5);
    assert_eq!(
        tree.inventory.get("node_modules/c").unwrap().edges_in.len(),
        2
    );
    assert_eq!(
        tree.inventory
            .get("node_modules/b/node_modules/a")
            .unwrap()
            .version
            .as_deref(),
        Some("2.0.0")
    );
}

// npm/cli 7acc3775 test/can-place-dep.js: return REPLACE or OK on errors.
#[test]
fn failed_candidate_uses_the_normalized_direct_child() {
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{
            "":{"name":"project","dependencies":{"a":"1","b":"1"}},
            "node_modules/A":{"name":"a","version":"1.2.3"},
            "node_modules/b":{"version":"1.0.0","dependencies":{"a":"1"}}
        }
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let mut dep = Node::new("node_modules/a", json!({"name":"a","version":"1.2.3"})).unwrap();
    let error = modpkg_arborist::Error::new("EFETCH", "uh oh");
    dep.errors.push(error);
    let check = CanPlaceDep::default();
    for (location, expected) in [("", Placement::Replace), ("node_modules/b", Placement::Ok)] {
        let target = tree.inventory.get(location).unwrap();
        let edge = &target.edges_out["a"];
        assert_eq!(edge.to.as_deref(), Some("node_modules/A"));
        assert_eq!(check.check(&tree, target, edge, &dep), expected);
        for name in ["a", "A", "Ａ"] {
            let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{"":{}}}));
            let mut group = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
            let path = format!("node_modules/{name}");
            let mut failed = Node::new(&path, json!({"name":"a","version":"1.2.3"})).unwrap();
            let error = modpkg_arborist::Error::new("EFETCH", "uh oh");
            failed.errors.push(error);
            group.inventory.add(failed);
            let report = check
                .check_group(&tree, target, edge, &group, |_| false)
                .unwrap();
            assert_eq!(report.placement, expected, "{name} at {location}");
        }
    }
}

// npm/cli 7acc3775: cannot place peer inside of dependent.
#[test]
fn nested_request_cannot_shadow_a_case_variant_peer() {
    for peer in ["a", "A", "Ａ"] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"project","dependencies":{"b":"1.x"}},
                "node_modules/b":{
                    "version":"1.0.0","peerDependencies":{(peer):"2.x"},
                    "dependencies":{"x":"1"}
                },
                "node_modules/b/node_modules/x":{
                    "version":"1.0.0","dependencies":{"a":"2.x"}
                }
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        let target = tree.inventory.get("node_modules/b").unwrap();
        let child = tree.inventory.get("node_modules/b/node_modules/x").unwrap();
        let edge = &child.edges_out["a"];
        let dep = Node::new("node_modules/a", json!({"name":"a","version":"2.3.4"})).unwrap();
        let check = CanPlaceDep::default();
        assert_eq!(check.check(&tree, target, edge, &dep), Placement::Conflict);
        assert_eq!(check.check(&tree, child, edge, &dep), Placement::Ok);
        let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{"":{}}}));
        let mut group = Arborist::load_from_shrinkwrap(lock.unwrap(), None).unwrap();
        group.inventory.add(dep);
        for (at, expected) in [(target, Placement::Conflict), (child, Placement::Ok)] {
            let report = check
                .check_group(&tree, at, edge, &group, |_| false)
                .unwrap();
            assert_eq!(report.placement, expected, "{peer} at {}", at.location);
        }
    }
}

#[test]
fn reject_unsuitable_candidate() {
    let result = Arborist::build_ideal_tree(json!({"dependencies":{"a":"1"}}), |_| {
        Ok(json!({"version":"2.0.0"}))
    });
    assert_eq!(result.unwrap_err().code, "ETARGET");
}

// npm/cli test/can-place-dep.js:1484. The check doctests cover the three
// invalid calls. This signature enforces the non-optional argument types.
#[test]
fn constructor_requires_dep_target_and_edge() {
    use modpkg_arborist::{Edge, Tree};
    let _: fn(&CanPlaceDep, &Tree, &Node, &Edge, &Node) -> Placement = CanPlaceDep::check;
}

// npm/cli 7acc3775 test/can-place-dep.js "invalid shadowing" and "totally
// valid shadowing". Include a filesystem child as well as a package child.
#[test]
fn shadowing_uses_the_consumers_resolution_ancestry() {
    use Placement::*;
    let graph = |packages| {
        let value = json!({"lockfileVersion":3,"packages":packages});
        let lock = Shrinkwrap::from_json(value).unwrap();
        Arborist::load_from_shrinkwrap(lock, None).unwrap()
    };
    let group = graph(json!({
        "":{"name":"group","dependencies":{"c":"2"}},
        "node_modules/c":{"version":"2.0.0"}
    }));
    let dep = group.inventory.get("node_modules/c").unwrap();
    let policy = CanPlaceDep::default();
    for (location, descendant) in [
        ("node_modules/x/node_modules/b", true),
        ("node_modules/x/vendor/b", true),
        ("node_modules/x-sibling/b", false),
    ] {
        for range in ["1", "1||2"] {
            let tree = graph(json!({
                "":{"name":"root","dependencies":{"x":"1","c":"1"}},
                "node_modules/x":{"version":"1.0.0","dependencies":{"a":"1"}},
                "node_modules/x/node_modules/a":{"version":"1.0.0","dependencies":{"c":"2"}},
                "node_modules/c":{"version":"1.0.0"},
                (location):{"name":"b","version":"1.0.0","dependencies":{"c":range}}
            }));
            let target = tree.inventory.get("node_modules/x").unwrap();
            let request = tree.inventory.get("node_modules/x/node_modules/a").unwrap();
            let edge = &request.edges_out["c"];
            let sibling = tree.inventory.get(location).unwrap();
            assert!(tree.edge_valid(&sibling.edges_out["c"]));
            let expected = if descendant && range == "1" {
                Conflict
            } else {
                Ok
            };
            assert_eq!(policy.check(&tree, target, edge, dep), expected);
            let report = policy
                .check_group(&tree, target, edge, &group, |_| false)
                .unwrap();
            assert_eq!(report.placement, expected);
        }
    }
}

// npm/cli 7acc3775 test/can-place-dep.js "keep an existing dep that
// matches", "keep existing dep that matches, does not satisfy, but
// peerConflicted" and "replace an existing dep that matches, explicit
// request". A conflicting peer should never be visited on these paths.
#[test]
fn matching_identity_precedes_peer_placement_in_both_checks() {
    let graph = |packages| {
        let value = json!({"lockfileVersion":3,"packages":packages});
        let lock = Shrinkwrap::from_json(value).unwrap();
        Arborist::load_from_shrinkwrap(lock, None).unwrap()
    };
    let group = graph(json!({
        "":{"name":"peer-set"},
        "node_modules/a":{"version":"1.2.3","peerDependencies":{"b":"2"}},
        "node_modules/b":{"version":"2.0.0"}
    }));
    let dep = group.inventory.get("node_modules/a").unwrap();
    for spec in ["1", "2"] {
        let tree = graph(json!({
            "":{"name":"project","dependencies":{"a":spec,"b":"1"}},
            "node_modules/a":{"version":"1.2.3"},
            "node_modules/b":{"version":"1.2.3"}
        }));
        let root = tree.inventory.get("").unwrap();
        let edge = &root.edges_out["a"];
        for explicit_request in [false, true] {
            let expected = if explicit_request {
                Placement::Replace
            } else {
                Placement::Keep
            };
            for prefer_dedupe in [false, true] {
                let policy = CanPlaceDep {
                    explicit_request,
                    prefer_dedupe,
                    force_peer_deps: false,
                };
                assert_eq!(policy.check(&tree, root, edge, dep), expected);
                let report = policy
                    .check_group(&tree, root, edge, &group, |_| false)
                    .unwrap();
                assert_eq!(report.placement, expected);
                assert_eq!(report.own, expected);
                assert!(report.conflicts.is_empty());
            }
        }
    }
}

// npm/cli 7acc3775 test/can-place-dep.js "conflict in root for nested
// dep, no current". A virtual root also has location "", even when its
// request differs from the target's own edge (checkCanPlace).
#[test]
fn virtual_request_at_the_same_location_obeys_the_target_constraint() {
    let graph = |packages| {
        let value = json!({"lockfileVersion":3,"packages":packages});
        let lock = Shrinkwrap::from_json(value).unwrap();
        Arborist::load_from_shrinkwrap(lock, None).unwrap()
    };
    let tree = graph(json!({"":{"name":"project","dependencies":{"a":"1"}}}));
    let target = tree.inventory.get("").unwrap();
    let original = target.edges_out["a"].clone();
    let policy = CanPlaceDep::default();
    for name in ["a", "A"] {
        let slot = format!("node_modules/{name}");
        let group = graph(json!({
            "":{"name":"incoming","dependencies":{(name):"2"}},
            (slot.as_str()):{"version":"2.0.0"}
        }));
        let request = &group.inventory.get("").unwrap().edges_out[name];
        let dep = group.inventory.get(&slot).unwrap();
        for (edge, expected) in [(request, Placement::Conflict), (&original, Placement::Ok)] {
            assert_eq!(policy.check(&tree, target, edge, dep), expected);
            let report = policy
                .check_group(&tree, target, edge, &group, |_| false)
                .unwrap();
            assert_eq!(report.placement, expected);
        }
    }
}

// npm/cli 7acc3775 test/node.js "node.version", lib/dep-valid.js and
// lib/can-place-dep.js checkCanPlaceCurrent all read the live package.
#[test]
fn candidate_manifest_edits_affect_satisfaction_and_replacement_together() {
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{
            "":{"name":"project","dependencies":{"a":"*"}},
            "node_modules/a":{"version":"2.0.0"}
        }
    }))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let root = tree.root().unwrap();
    let edge = &root.edges_out["a"];
    let policy = CanPlaceDep::default();
    for (before, after, expected) in [
        ("3.0.0", "1.0.0", Placement::Keep),
        ("1.0.0", "3.0.0", Placement::Replace),
        ("3.0.0", "", Placement::Keep),
    ] {
        let mut dep = Node::new("node_modules/a", json!({"name":"a","version":before})).unwrap();
        dep.package["version"] = json!(after);
        assert_eq!(dep.satisfies("a@1"), after == "1.0.0");
        assert_eq!(dep.satisfies("a@3"), after == "3.0.0");
        assert_eq!(dep.satisfies("a@npm:a@1"), after == "1.0.0");
        assert_eq!(policy.check(&tree, root, edge, &dep), expected);
    }
}

// npm/cli 7acc3775 test/can-place-dep.js "invalid shadowing".
// The old provider's reverse index is not authoritative after the
// only objecting consumer is detached or replaced without its request.
#[test]
fn detached_consumers_no_longer_block_shadowing() {
    let graph = |packages| {
        let data = json!({"lockfileVersion":3,"packages":packages});
        let lock = Shrinkwrap::from_json(data).unwrap();
        Arborist::load_from_shrinkwrap(lock, None).unwrap()
    };
    let owner = "node_modules/x/node_modules/b";
    let mut tree = graph(json!({
        "":{"dependencies":{"x":"1"}},
        "node_modules/x":{"version":"1.0.0","dependencies":{"a":"1","b":"1"}},
        "node_modules/x/node_modules/a":{"version":"1.0.0","dependencies":{"b":"2"}},
        "node_modules/x/node_modules/a/node_modules/b":{"version":"2.0.0","dependencies":{"c":"2"}},
        (owner):{"version":"1.0.0","dependencies":{"c":"1"}},
        "node_modules/c":{"version":"1.0.0"}
    }));
    let group = graph(json!({"":{},"node_modules/c":{"version":"2.0.0"}}));
    let dep = group.inventory.get("node_modules/c").unwrap();
    let check = |tree: &modpkg_arborist::Tree, expected| {
        let policy = CanPlaceDep::default();
        let target = tree.inventory.get("node_modules/x").unwrap();
        let requester = "node_modules/x/node_modules/a/node_modules/b";
        let edge = &tree.inventory.get(requester).unwrap().edges_out["c"];
        assert_eq!(policy.check(tree, target, edge, dep), expected);
        let report = policy.check_group(tree, target, edge, &group, |_| false);
        assert_eq!(report.unwrap().placement, expected);
    };
    check(&tree, Placement::Conflict);
    tree.inventory.delete(owner).unwrap();
    check(&tree, Placement::Ok);
    let replacement = Node::new(owner, json!({"version":"1.0.0"})).unwrap();
    tree.inventory.add(replacement);
    check(&tree, Placement::Ok);
}
