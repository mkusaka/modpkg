//! Ports of runTest cases from npm/cli workspaces/arborist/test/place-dep.js.
use modpkg_arborist::{Arborist, CanPlaceDep, Error, InstallStrategy, Node, Shrinkwrap, Tree};
use serde_json::{json, Value};

fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn place(
    tree: &mut Tree,
    from: &str,
    name: &str,
    policy: CanPlaceDep,
    strategy: InstallStrategy,
) -> String {
    let edge = tree.inventory.get(from).unwrap().edges_out[name].clone();
    let node = Node::new(&format!("node_modules/{name}"), json!({"version":"1.0.0"})).unwrap();
    tree.place_dep_with_options(&edge, &node, policy, strategy)
        .unwrap()
}

#[test]
fn explicit_production_request() {
    let mut tree = graph(json!({"":{"dependencies":{"foo":"1"}}}));
    let policy = CanPlaceDep {
        explicit_request: true,
        ..Default::default()
    };
    assert_eq!(
        place(&mut tree, "", "foo", policy, InstallStrategy::Hoisted),
        "node_modules/foo"
    );
    assert!(tree.edge_valid(&tree.root().unwrap().edges_out["foo"]));
}

#[test]
fn strategies_limit_ancestor_search() {
    for strategy in [InstallStrategy::Nested, InstallStrategy::Shallow] {
        let mut packages = json!({"":{"dependencies":{"foo":"1","baz":"1"}},
            "node_modules/foo":{"version":"1.0.0","dependencies":{"bar":"1"}}});
        if strategy == InstallStrategy::Nested {
            packages["node_modules/baz"] =
                json!({"version":"1.0.0","dependencies":{"bar":"1.0.0"}});
        }
        let mut tree = graph(packages);
        let loc = place(
            &mut tree,
            "node_modules/foo",
            "bar",
            CanPlaceDep::default(),
            strategy,
        );
        assert_eq!(loc, "node_modules/foo/node_modules/bar");
        let foo = tree.inventory.get("node_modules/foo").unwrap();
        assert_eq!(foo.edges_out["bar"].to.as_ref(), Some(&loc));
        assert_eq!(
            tree.inventory.get(&loc).unwrap().version.as_deref(),
            Some("1.0.0")
        );
        assert!(tree.inventory.get("node_modules/bar").is_none());
        if let Some(baz) = tree.inventory.get("node_modules/baz") {
            assert!(baz.edges_out["bar"].to.is_none());
        }
    }
}

#[test]
fn shallow_hoists_within_first_level() {
    let mut tree = graph(json!({"":{"dependencies":{"foo":"1","baz":"1"}},
        "node_modules/foo":{"version":"1.0.0","dependencies":{"bar":"1"}},
        "node_modules/foo/node_modules/bar":{"version":"1.0.0","dependencies":{"baz":""}}}));
    let from = "node_modules/foo/node_modules/bar";
    let loc = place(
        &mut tree,
        from,
        "baz",
        CanPlaceDep::default(),
        InstallStrategy::Shallow,
    );
    let foo = tree.inventory.get("node_modules/foo").unwrap();
    assert_eq!(foo.edges_out["bar"].to.as_deref(), Some(from));
    assert_eq!(loc, "node_modules/foo/node_modules/baz");
    assert_eq!(
        tree.inventory.get(from).unwrap().edges_out["baz"]
            .to
            .as_ref(),
        Some(&loc)
    );
    assert!(tree.root().unwrap().edges_out["baz"].to.is_none());
}

#[test]
fn prefer_dedupe_downgrades_shared_provider() {
    let mut tree = graph(json!({"":{"dependencies":{"foo":"1","baz":"1"}},
        "node_modules/foo":{"version":"1.0.0","dependencies":{"bar":"1"}},
        "node_modules/baz":{"version":"1.0.0","dependencies":{"bar":"1.0.0"}},
        "node_modules/bar":{"version":"1.0.1"}}));
    let loc = place(
        &mut tree,
        "node_modules/baz",
        "bar",
        CanPlaceDep {
            prefer_dedupe: true,
            ..Default::default()
        },
        InstallStrategy::Hoisted,
    );
    assert_eq!(loc, "node_modules/bar");
    assert_eq!(
        tree.inventory.get(&loc).unwrap().version.as_deref(),
        Some("1.0.0")
    );
    for from in ["node_modules/foo", "node_modules/baz"] {
        let edge = &tree.inventory.get(from).unwrap().edges_out["bar"];
        assert_eq!(edge.to.as_ref(), Some(&loc));
        assert!(tree.edge_valid(edge));
    }
}

#[test]
fn satisfied_transitive_dependency_is_kept() {
    let mut tree = graph(json!({"":{"dependencies":{"foo":"1","baz":"1"}},
        "node_modules/foo":{"version":"1.0.0","dependencies":{"bar":"1"}},
        "node_modules/baz":{"version":"1.0.0","dependencies":{"bar":"1"}},
        "node_modules/bar":{"version":"1.0.0"}}));
    let edge = tree.inventory.get("node_modules/foo").unwrap().edges_out["bar"].clone();
    let node = Node::new("node_modules/bar", json!({"version":"1.0.1"})).unwrap();
    let loc = tree.place_dep(&edge, &node).unwrap();
    assert_eq!(loc, "node_modules/bar");
    let existing = tree.inventory.get(&loc).unwrap();
    assert_eq!(existing.version.as_deref(), Some("1.0.0"));
    assert_eq!(existing.edges_in.len(), 2);
}

#[test]
fn preserve_load_error() {
    let mut tree = graph(json!({"":{"dependencies":{"foo":"1"}}}));
    let edge = tree.root().unwrap().edges_out["foo"].clone();
    let mut dep = Node::new("node_modules/foo", json!({})).unwrap();
    dep.errors.push(Error::new("testing", "oops"));
    let loc = tree.place_dep(&edge, &dep).unwrap();
    let placed = tree.inventory.get(&loc).unwrap();
    assert_eq!(placed.errors[0].code, "testing");
    assert_eq!(placed.errors[0].message, "oops");
}

#[test]
fn place_link_from_inventory() {
    // npm/cli 7acc3775 lib/link.js _loadDeps: the placed link must not
    // duplicate requests belonging to its target.
    let mut tree = graph(json!({
        "":{"dependencies":{"x":"file:x"}},
        "x":{"name":"x","version":"1.2.3","dependencies":{"leaf":"1"}}
    }));
    let edge = tree.root().unwrap().edges_out["x"].clone();
    let mut dep = Node::new("node_modules/x", json!({"name":"x","version":"1.2.3"})).unwrap();
    dep.target = Some("missing".into());
    assert_eq!(
        tree.place_dep(&edge, &dep).unwrap_err().code,
        "EMISSINGTARGET"
    );
    assert!(tree.inventory.get("node_modules/x").is_none());
    dep.target = Some("x".into());
    let loc = tree.place_dep(&edge, &dep).unwrap();
    let link = tree.inventory.get(&loc).unwrap();
    assert_eq!(link.target.as_deref(), Some("x"));
    assert_eq!(link.edges_out.capacity(), 0);
    assert_eq!(tree.inventory.get("x").unwrap().edges_out["leaf"].from, "x");
    assert_eq!(link.version.as_deref(), Some("1.2.3"));
    assert!(tree.edge_valid(&tree.root().unwrap().edges_out["x"]));
}

#[test]
fn skip_peer_consumer_during_walkup() {
    // npm/cli 7acc3775: target.edgesOut is a CaseInsensitiveMap.
    for peer in ["v", "V", "Ｖ"] {
        let mut tree = graph(json!({
            "":{"dependencies":{"a":""}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"b":"1.0.0","c":"1.0.0"}},
            "node_modules/c":{"version":"1.0.0"},
            "node_modules/b":{
                "version":"1.0.0","dependencies":{"c":"2"},"peerDependencies":{(peer):""}
            },
            "node_modules/b/node_modules/c":{"version":"2.0.0","dependencies":{"v":"1"}}
        }));
        let loc = place(
            &mut tree,
            "node_modules/b/node_modules/c",
            "v",
            CanPlaceDep::default(),
            InstallStrategy::Hoisted,
        );
        assert_eq!(loc, "node_modules/v", "{peer}");
        let source = tree.inventory.get("node_modules/b").unwrap();
        assert_eq!(source.edges_out[peer].to.as_deref(), Some(loc.as_str()));
        assert_eq!(tree.inventory.get(&loc).unwrap().edges_in.len(), 2);
    }
}

#[test]
fn do_not_shadow_sibling_provider() {
    let mut tree = graph(json!({
    "":{"dependencies":{"x":"","a":"1"}},
    "node_modules/a":{"version":"1.0.0"},
    "node_modules/c":{"version":"1.0.0"},
    "node_modules/x":{"version":"1.0.0","dependencies":{"a":"2","b":"1"}},
    "node_modules/x/node_modules/b":{"version":"1.0.0","dependencies":{"c":"1"}},
    "node_modules/x/node_modules/a":{"version":"2.0.0","dependencies":{"b":"2"}},
    "node_modules/x/node_modules/a/node_modules/b":{"version":"2.0.0","dependencies":{"c":"2"}}
    }));
    let edge = tree
        .inventory
        .get("node_modules/x/node_modules/a/node_modules/b")
        .unwrap()
        .edges_out["c"]
        .clone();
    let node = Node::new("node_modules/c", json!({"version":"2.0.0"})).unwrap();
    let loc = tree.place_dep(&edge, &node).unwrap();
    assert_eq!(loc, "node_modules/x/node_modules/a/node_modules/c");
    let x = tree.inventory.get("node_modules/x").unwrap();
    let resolve = |parent: &Node, name: &str| {
        let target = parent.edges_out[name].to.as_deref().unwrap();
        tree.inventory.get(target).unwrap()
    };
    let xa = resolve(x, "a");
    let xab = resolve(xa, "b");
    let xabc = resolve(xab, "c");
    assert!(std::ptr::eq(tree.parent_of(&xabc.location).unwrap(), xa));
    assert!(std::ptr::eq(tree.parent_of(&xab.location).unwrap(), xa));
    assert!(std::ptr::eq(tree.parent_of(&xa.location).unwrap(), x));
    assert_eq!(
        tree.inventory
            .get("node_modules/c")
            .unwrap()
            .version
            .as_deref(),
        Some("1.0.0")
    );
    assert_eq!(
        tree.inventory
            .get("node_modules/x/node_modules/b")
            .unwrap()
            .edges_out["c"]
            .to
            .as_deref(),
        Some("node_modules/c")
    );
}

#[test]
fn place_peer_chains_and_cycles() {
    for (names, version, first, range, last) in [
        (&["foo", "bar", "baz"][..], "1.0.0", "1", "", None),
        (&["a", "b", "c"][..], "1.2.3", "1.x", "1", None),
        (&["a", "b", "c"][..], "1.2.3", "1.x", "1", Some("a")),
        (&["a", "b", "c", "d"][..], "1.2.3", "1.x", "1", Some("b")),
    ] {
        let root = json!({"name":"project","version":"1.2.3","dependencies":{(names[0]):first}});
        let tree = Arborist::build_ideal_tree(root, |edge| {
            let index = names.iter().position(|name| *name == edge.name).unwrap();
            let mut manifest = json!({"name":edge.name,"version":version});
            if let Some(next) = names.get(index + 1).copied().or(last) {
                manifest["peerDependencies"] = json!({(next):range});
            }
            Ok(manifest)
        })
        .unwrap();
        assert_eq!(tree.inventory.iter().len(), names.len() + 1);
        for (index, name) in names.iter().enumerate() {
            let node = tree.inventory.get(&format!("node_modules/{name}")).unwrap();
            assert_eq!(node.version.as_deref(), Some(version));
            if let Some(next) = names.get(index + 1).copied().or(last) {
                let edge = &node.edges_out[next];
                assert!(edge.peer() && tree.edge_valid(edge));
                assert_eq!(edge.to.as_ref(), Some(&format!("node_modules/{next}")));
            }
        }
    }
}

// npm/cli test/place-dep.js:1876 and :1902 use the same peer graph.
// Start the second case with x already nested and y still resolving to 1.
#[test]
fn nested_peer_placement_from_both_steps() {
    const K: &str = "node_modules/k";
    const X: &str = "node_modules/k/node_modules/x";
    const Y: &str = "node_modules/k/node_modules/y";
    for second in [false, true] {
        let mut packages = json!({
            "":{"dependencies":{"a":"1","k":"2"}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"b":"1"}},
            "node_modules/b":{"version":"1.0.0","peerDependencies":{"y":"1"}},
            "node_modules/y":{"version":"1.0.0"},
            (K):{"version":"2.0.0","dependencies":{"x":"2"}}
        });
        let x = json!({"version":"2.0.0","peerDependencies":{"y":"2"}});
        if second {
            packages[X] = x.clone();
        }
        let mut tree = graph(packages);
        if !second {
            let request = tree.inventory.get(K).unwrap().edges_out["x"].clone();
            let candidate = Node::new("node_modules/x", x).unwrap();
            assert_eq!(tree.place_dep(&request, &candidate).unwrap(), X);
        }
        let request = tree.inventory.get(X).unwrap().edges_out["y"].clone();
        let candidate = Node::new("node_modules/y", json!({"version":"2.0.0"})).unwrap();
        assert_eq!(tree.place_dep(&request, &candidate).unwrap(), Y);
        let k = tree.inventory.get(K).unwrap();
        let x = tree.inventory.get(X).unwrap();
        assert_eq!(k.edges_out["x"].to.as_deref(), Some(X));
        assert_eq!(x.edges_out["y"].to.as_deref(), Some(Y));
        assert!(tree.edge_valid(&x.edges_out["y"]));
        let b = tree.inventory.get("node_modules/b").unwrap();
        assert_eq!(b.edges_out["y"].to.as_deref(), Some("node_modules/y"));
        assert!(tree.edge_valid(&b.edges_out["y"]));
    }
}

// npm/cli 7acc3775 test/node.js "children are unicode-normalizing and
// case-insensitive", exercised through PlaceDep and Node.replace.
#[test]
fn replacement_rekeys_the_installed_child_and_its_private_branch() {
    for spelling in ["A", "Ａ"] {
        for nested in [false, true] {
            let old = format!("node_modules/{spelling}");
            let child = format!("{old}/node_modules/x");
            let mut packages = json!({
                "":{"name":"project","dependencies":{"a":"2"}},
                (old.clone()):{"name":"a","version":"1.0.0"}
            });
            let mut candidate = json!({"name":"a","version":"2.0.0"});
            if nested {
                packages[&old]["dependencies"] = json!({"x":"1"});
                packages[&child] = json!({"version":"1.2.3"});
                candidate["dependencies"] = json!({"x":"1"});
            }
            let mut tree = graph(packages);
            let edge = tree.inventory.get("").unwrap().edges_out["a"].clone();
            let dep = Node::new("node_modules/a", candidate).unwrap();
            let placed = tree.place_dep(&edge, &dep).unwrap();
            assert_eq!(placed, "node_modules/a");
            assert!(tree.inventory.get(&old).is_none());
            assert!(tree.inventory.get(&child).is_none());
            let root = tree.inventory.get("").unwrap();
            assert!(tree.edge_valid(&root.edges_out["a"]));
            let current = tree.inventory.get(&placed).unwrap();
            assert_eq!(current.version(), "2.0.0");
            if nested {
                let edge = &current.edges_out["x"];
                assert_eq!(edge.to.as_deref(), Some("node_modules/a/node_modules/x"));
                assert!(tree.edge_valid(edge));
            }
        }
    }
}

// A link referring to the old slot needs its own relocation policy.
// Reject that graph without publishing a partial rename.
#[test]
fn case_variant_replacement_leaves_linked_slot_intact() {
    let mut tree = graph(json!({
        "":{"name":"project","dependencies":{"a":"2","alias":"file:node_modules/A"}},
        "node_modules/A":{"name":"a","version":"1.0.0"},
        "node_modules/alias":{"link":true,"resolved":"node_modules/A"}
    }));
    let edge = tree.inventory.get("").unwrap().edges_out["a"].clone();
    let dep = Node::new("node_modules/a", json!({"name":"a","version":"2.0.0"})).unwrap();
    let error = tree.place_dep(&edge, &dep).unwrap_err();
    assert_eq!(error.code, "EINVALIDREPLACEMENT");
    assert!(tree.inventory.get("node_modules/a").is_none());
    let alias = tree.link("node_modules/alias").unwrap();
    assert_eq!(alias.target().location, "node_modules/A");
    assert_eq!(alias.target().version(), "1.0.0");
}
