//! Ports of npm/cli workspaces/arborist/test/place-dep.js:371,516.
use super::*;
use crate::{Arborist, Shrinkwrap};
use serde_json::{json, Value};

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn update_y(tree: &mut Tree) {
    let edge = tree.inventory.nodes["node_modules/x"].edges_out["y"].clone();
    let dep = tree.inventory.nodes["node_modules/y"].clone();
    // A non-update must leave the valid locked edge alone.
    assert_eq!(
        tree.place_dep(&edge, &dep).unwrap(),
        "node_modules/x/node_modules/y"
    );
    // Named updates enter placement even when the old edge is valid.
    let mut requests = Requests::default();
    let location = tree
        .place_dep_request(
            &edge,
            &dep,
            CanPlaceDep::default(),
            &mut requests,
            &[],
            InstallStrategy::Hoisted,
        )
        .unwrap();
    assert_eq!(location, "node_modules/y");
}

#[test]
fn keep_but_dedupe() {
    let mut tree = graph(json!({
        "":{"dependencies":{"x":"","y":"1","z":"file:z"}},
        "node_modules/y":{"version":"1.1.2"},
        "node_modules/x":{"version":"1.0.0","dependencies":{"y":"1.1"}},
        "node_modules/x/node_modules/y":{"version":"1.1.0"},
        "z":{"version":"1.2.3","dependencies":{"y":"1"}},
        "z/node_modules/y":{"version":"1.1.2"}
    }));
    update_y(&mut tree);
    let y = &tree.inventory.nodes["node_modules/y"];
    assert_eq!(y.version.as_deref(), Some("1.1.2"));
    for owner in ["node_modules/x", "z"] {
        let edge = &tree.inventory.nodes[owner].edges_out["y"];
        assert_eq!(edge.to.as_deref(), Some("node_modules/y"));
        assert!(tree.edge_valid(edge));
    }
    assert_eq!(y.edges_in.len(), 3);
    assert_eq!(tree.inventory.query("name", Some("y")).count(), 1);
}

#[test]
fn replace_higher_up_and_dedupe_descendants() {
    let mut tree = graph(json!({
        "":{"dependencies":{"a":"1","b":""}},
        "node_modules/a":{"version":"1.0.0"},
        "node_modules/b":{"version":"1.0.0","dependencies":{"c":"file:c","a":"1.1"}},
        "node_modules/b/c":{"version":"1.0.0","dependencies":{"a":"1.1.1"}},
        "node_modules/b/c/node_modules/a":{"version":"1.1.1"}
    }));
    let edge = tree.inventory.nodes["node_modules/b"].edges_out["a"].clone();
    let dep = Node::new("node_modules/a", json!({"version":"1.1.1"})).unwrap();
    assert_eq!(tree.place_dep(&edge, &dep).unwrap(), "node_modules/a");
    let copies: Vec<_> = tree
        .inventory
        .query("name", Some("a"))
        .map(|n| n.location.as_str())
        .collect();
    assert_eq!(copies, ["node_modules/a"]);
    let edge = &tree.inventory.nodes["node_modules/b/c"].edges_out["a"];
    assert_eq!(edge.to.as_deref(), Some("node_modules/a"));
    assert!(tree.edge_valid(edge));
}

#[test]
fn keep_private_pins_and_link_targets() {
    let mut tree = graph(json!({
        "":{"dependencies":{"x":"","y":"1"}},
        "node_modules/y":{"version":"1.1.2","resolved":"https://example.org/y.tgz"},
        "node_modules/x":{"version":"1.0.0","dependencies":{"y":"1.1"}},
        "node_modules/x/node_modules/y":{"version":"1.1.0"},
        "exact":{"dependencies":{"y":"1.1.0"}},
        "exact/node_modules/y":{"version":"1.1.0"},
        "pinned":{"dependencies":{"y":"1"}},
        "pinned/node_modules/y":{"version":"1.1.2","resolved":"https://example.org/other.tgz"},
        "linked":{"dependencies":{"y":"1"}},
        "linked/node_modules/y":{"version":"1.1.0"},
        "node_modules/alias":{"link":true,"resolved":"linked/node_modules/y"}
    }));
    update_y(&mut tree);
    assert!(tree
        .inventory
        .get("node_modules/x/node_modules/y")
        .is_none());
    for owner in ["exact", "pinned", "linked"] {
        let nested = format!("{owner}/node_modules/y");
        let edge = &tree.inventory.nodes[owner].edges_out["y"];
        assert_eq!(edge.to.as_deref(), Some(nested.as_str()));
        assert!(tree.edge_valid(edge));
    }
}

// Ordinary registry analogue of place-dep.js:425-483. The candidate is
// explicitly requested. This fixture does not simulate an advisory or
// cleanup of dependencies dropped from the old root provider.
#[test]
fn replace_and_prune_private_branches_across_filesystem_children() {
    let mut tree = graph(json!({
        "":{"dependencies":{"x":"1","y":"1","z":"2","a":"*"}},
        "node_modules/x":{"version":"1.0.0","dependencies":{"y":"1.2","z":"2"}},
        "node_modules/x/node_modules/y":{"version":"1.2.0","dependencies":{"z":"1"}},
        "node_modules/x/node_modules/y/node_modules/z":{"version":"1.0.0","dependencies":{"tail":"1"}},
        "node_modules/x/node_modules/y/node_modules/z/node_modules/tail":{"version":"1.0.0"},
        "node_modules/a":{"version":"1.0.0","dependencies":{"y":"1.0.0","z":"2.0.0"}},
        "node_modules/a/node_modules/z":{"version":"2.0.0"},
        "node_modules/a/node_modules/y":{"dependencies":{"z":"1"}},
        "node_modules/a/node_modules/y/node_modules/z":{"version":"1.0.0"},
        "node_modules/f":{"version":"1.0.0","dependencies":{"g":"*"}},
        "node_modules/g":{"version":"1.0.0"},
        "node_modules/y":{"version":"1.1.0","dependencies":{"z":"1","f":"*"}},
        "node_modules/y/node_modules/z":{"version":"1.0.0"},
        "node_modules/z":{"version":"2.1.0"},
        "k":{"name":"k","dependencies":{"y":"1.2"}},
        "k/node_modules/y":{"version":"1.2.0","dependencies":{"z":"1"}},
        "k/node_modules/z":{"version":"1.0.0"}
    }));
    let edge = tree.inventory.nodes["node_modules/x"].edges_out["y"].clone();
    let dep = Node::new(
        "node_modules/y",
        json!({"version":"1.2.2","dependencies":{"z":"1"}}),
    )
    .unwrap();
    let location = tree
        .place_dep_with_options(
            &edge,
            &dep,
            CanPlaceDep {
                explicit_request: true,
                ..Default::default()
            },
            InstallStrategy::Hoisted,
        )
        .unwrap();
    assert_eq!(location, "node_modules/y");
    assert_eq!(tree.inventory.nodes[&location].version(), "1.2.2");
    for owner in ["node_modules/x", "k"] {
        let edge = &tree.inventory.nodes[owner].edges_out["y"];
        assert!(tree.edge_valid(edge));
        assert_eq!(edge.to.as_deref(), Some("node_modules/y"));
        let prefix = format!("{owner}/node_modules/");
        assert!(!tree
            .inventory
            .iter()
            .any(|(path, _)| path.starts_with(&prefix)));
    }
    assert_eq!(tree.resolve("", "f"), None);
    assert_eq!(tree.resolve("", "g"), None);
    assert_eq!(
        tree.resolve("node_modules/a", "y").as_deref(),
        Some("node_modules/a/node_modules/y")
    );
    assert_eq!(tree.resolve("", "z").as_deref(), Some("node_modules/z"));
    assert_eq!(tree.inventory.nodes["node_modules/z"].version(), "2.1.0");
    assert_eq!(
        tree.resolve("node_modules/y", "z").as_deref(),
        Some("node_modules/y/node_modules/z")
    );
}

fn private_branch() -> Value {
    json!({
        "":{"dependencies":{"x":"1","y":"1"}},
        "node_modules/y":{"version":"1.1.2"},
        "node_modules/x":{"version":"1.0.0","dependencies":{"y":"1.1"}},
        "node_modules/x/node_modules/y":{"version":"1.1.0","dependencies":{"z":"1"}},
        "node_modules/x/node_modules/z":{"version":"1.0.0","dependencies":{"tail":"1"}},
        "node_modules/x/node_modules/tail":{"version":"1.0.0"}
    })
}

#[test]
fn keep_provider_preserves_a_shared_sibling_and_its_dependencies() {
    for shared in [false, true] {
        let mut packages = private_branch();
        if shared {
            packages["node_modules/x"]["dependencies"]["z"] = "1".into();
        }
        let mut tree = graph(packages);
        update_y(&mut tree);
        assert_eq!(
            tree.resolve("node_modules/x", "y").as_deref(),
            Some("node_modules/y")
        );
        for name in ["z", "tail"] {
            let path = format!("node_modules/x/node_modules/{name}");
            assert_eq!(tree.inventory.get(&path).is_some(), shared);
        }
        for (_, node) in tree.inventory.iter() {
            assert!(node.edges_out.values().all(|edge| tree.edge_valid(edge)));
        }
    }
}

#[test]
fn unsafe_or_incomplete_branches_are_preserved_as_a_unit() {
    const Y: &str = "node_modules/x/node_modules/y";
    const Z: &str = "node_modules/x/node_modules/z";
    const TAIL: &str = "node_modules/x/node_modules/tail";
    for case in [
        "link",
        "local",
        "extra",
        "alias",
        "optional",
        "bundle",
        "invalid",
        "workspace",
        "override",
    ] {
        let mut packages = private_branch();
        match case {
            "link" => packages["node_modules/alias"] = json!({"link":true,"resolved":TAIL}),
            "local" => packages[TAIL]["resolved"] = "file:local.tgz".into(),
            "extra" => packages[format!("{Z}/node_modules/extra")] = json!({"version":"1.0.0"}),
            "alias" => packages[Z]["dependencies"]["tail"] = "npm:tail@1".into(),
            "optional" => packages[Z]["optionalDependencies"] = json!({"tail":"1"}),
            "bundle" => packages[Z]["inBundle"] = true.into(),
            "invalid" => packages[TAIL]["version"] = "2.0.0".into(),
            "workspace" => packages[""]["workspaces"] = json!(["packages/*"]),
            "override" => packages[""]["overrides"] = json!({"other":"1"}),
            _ => unreachable!(),
        }
        let mut tree = graph(packages);
        update_y(&mut tree);
        for path in [Y, Z, TAIL] {
            assert!(tree.inventory.get(path).is_some(), "{case}: {path}");
        }
        assert_eq!(tree.resolve("node_modules/x", "y").as_deref(), Some(Y));
    }
}

#[test]
fn cyclic_siblings_are_pruned_only_when_private() {
    for shared in [false, true] {
        let mut packages = private_branch();
        packages["node_modules/x/node_modules/tail"]["dependencies"] = json!({"z":"1"});
        if shared {
            packages["node_modules/x"]["dependencies"]["tail"] = "1".into();
        }
        let mut tree = graph(packages);
        update_y(&mut tree);
        for name in ["z", "tail"] {
            let path = format!("node_modules/x/node_modules/{name}");
            assert_eq!(tree.inventory.get(&path).is_some(), shared);
        }
        assert_eq!(
            tree.resolve("node_modules/x", "y").as_deref(),
            Some("node_modules/y")
        );
    }
}

#[test]
fn replacement_preserves_shared_and_newly_requested_dependencies() {
    for retained in [false, true] {
        let mut tree = graph(json!({
            "":{"dependencies":{"y":"1","shared":"1"}},
            "node_modules/y":{"version":"1.0.0","dependencies":{"f":"1","shared":"1"}},
            "node_modules/f":{"version":"1.0.0","dependencies":{"g":"1"}},
            "node_modules/g":{"version":"1.0.0"},
            "node_modules/shared":{"version":"1.0.0"},
            "node_modules/unrelated":{"version":"1.0.0"}
        }));
        let mut package = json!({"version":"1.1.0"});
        if retained {
            package["dependencies"] = json!({"g":"1"});
        }
        let edge = tree.root().unwrap().edges_out["y"].clone();
        let dep = Node::new("node_modules/y", package).unwrap();
        tree.place_dep_with_options(
            &edge,
            &dep,
            CanPlaceDep {
                explicit_request: true,
                ..Default::default()
            },
            InstallStrategy::Hoisted,
        )
        .unwrap();
        assert!(tree.resolve("", "shared").is_some());
        assert!(tree.resolve("", "unrelated").is_some());
        assert_eq!(tree.resolve("", "g").is_some(), retained);
        if !retained {
            assert_eq!(tree.resolve("", "f"), None);
        }
    }
}

#[test]
fn replacing_a_cycle_does_not_retire_the_current_requester() {
    let mut tree = graph(json!({
        "":{"dependencies":{"a":"1"}},
        "node_modules/a":{"version":"1.0.0","dependencies":{"b":"1"}},
        "node_modules/b":{"version":"1.0.0","dependencies":{"a":"1","c":"1"}},
        "node_modules/c":{"version":"1.0.0"}
    }));
    let edge = tree.inventory.nodes["node_modules/b"].edges_out["a"].clone();
    let candidate = Node::new("node_modules/a", json!({"version":"1.1.0"})).unwrap();
    let mut requests = Requests::default();
    requests.add(&mut tree, candidate, &edge.from);
    let current = tree.inventory.get(&edge.from).unwrap();
    assert!(tree.edge_valid(&current.edges_out["a"]));
    assert!(tree.edge_valid(&current.edges_out["c"]));
    assert_eq!(tree.inventory.nodes["node_modules/a"].version(), "1.1.0");
}

// npm/cli 7acc3775 test/place-dep.js peer chains and test/node.js
// "children are unicode-normalizing and case-insensitive". A peer's
// alternate range cannot make a differently named provider satisfy it.
#[test]
fn direct_and_transitive_peers_check_the_same_child_slot() {
    for name in ["c", "C", "Ｃ"] {
        let requests = [("1", false, true), ("2", false, false), ("2", true, true)];
        for (range, accept, compatible) in requests {
            for transitive in [false, true] {
                let slot = format!("node_modules/{name}");
                let mut tree = graph(json!({
                    "":{"name":"project","dependencies":{"owner":"1",(name):"1"}},
                    (slot):{"name":name,"version":"1.0.0"},
                    "node_modules/owner":{"version":"1.0.0","dependencies":{"a":"1"}}
                }));
                let mut consumer = json!({"version":"1.0.0","peerDependencies":{"c":range}});
                if accept {
                    consumer["acceptDependencies"] = json!({"c":"1"});
                }
                let (entry, constraints) = if transitive {
                    let peer = Node::new("node_modules/b", consumer).unwrap();
                    let pkg = json!({"version":"1.0.0","peerDependencies":{"b":"1"}});
                    let peers = PeerConstraint::for_node(&peer).collect::<Vec<_>>();
                    (pkg, peers)
                } else {
                    (consumer, Vec::new())
                };
                let dep = Node::new("node_modules/a", entry).unwrap();
                let edge = tree.inventory.nodes["node_modules/owner"].edges_out["a"].clone();
                let placed = tree
                    .place_dep_request(
                        &edge,
                        &dep,
                        CanPlaceDep::default(),
                        &mut Requests::default(),
                        &constraints,
                        InstallStrategy::Hoisted,
                    )
                    .unwrap();
                let expected = if name == "c" && compatible {
                    "node_modules/a"
                } else {
                    "node_modules/owner/node_modules/a"
                };
                assert_eq!(placed, expected, "{name} {range} {accept} {transitive}");
            }
        }
    }
}

// npm/cli 7acc3775 test/place-dep.js "dep with load error" extended
// to a nested failure with an already installed ancestor.
#[test]
fn load_error_stops_at_the_first_attempted_slot() {
    let slot = "node_modules/owner/node_modules/leaf";
    for existing in [false, true] {
        let mut packages = json!({
            "":{"dependencies":{"leaf":"1","owner":"1"}},
            "node_modules/leaf":{"version":"1.0.0"},
            "node_modules/owner":{"version":"1.0.0","dependencies":{"leaf":"2"}}
        });
        if existing {
            packages[slot] = json!({"version":"3.0.0"});
        }
        let mut tree = graph(packages);
        let edge = tree.inventory.nodes["node_modules/owner"].edges_out["leaf"].clone();
        let mut dep = Node::new("node_modules/leaf", json!({})).unwrap();
        dep.errors.push(Error::new("testing", "oops"));
        assert_eq!(tree.place_dep(&edge, &dep).unwrap(), slot);
        assert_eq!(tree.inventory.nodes[slot].errors[0].code, "testing");
        let ancestor = &tree.inventory.nodes["node_modules/leaf"];
        assert_eq!(ancestor.version.as_deref(), Some("1.0.0"));
        assert!(ancestor.errors.is_empty());
    }
}

// npm/cli 7acc3775 lib/place-dep.js start.ancestry() and shallow
// resolveParent.isProjectRoot. These are in-memory graph nodes only.
#[test]
fn placement_never_hoists_past_a_filesystem_top() {
    use InstallStrategy::{Hoisted, Nested, Shallow};
    for (outer, hoist) in [("../external", "../external"), ("owner", "")] {
        let inner = format!("{outer}/sub");
        for (strategy, expected) in [(Hoisted, hoist), (Nested, inner.as_str()), (Shallow, outer)] {
            let mut tree = graph(json!({"":{"name":"project"}}));
            let owner = Node::new(outer, json!({"name":"owner"})).unwrap();
            tree.inventory.add(owner);
            let pkg = json!({"name":"sub","dependencies":{"leaf":"1"}});
            tree.inventory.add(Node::new(&inner, pkg).unwrap());
            let edge = tree.inventory.nodes[inner.as_str()].edges_out["leaf"].clone();
            let dep = Node::new("node_modules/leaf", json!({"version":"1.0.0"})).unwrap();
            let location = tree
                .place_dep_with_options(&edge, &dep, CanPlaceDep::default(), strategy)
                .unwrap();
            assert_eq!(location, child_location(expected, "leaf"));
            assert_eq!(tree.resolve(&inner, "leaf"), Some(location));
        }
    }
}
