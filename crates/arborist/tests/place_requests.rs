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
    let mut tree =
        graph(json!({"":{"dependencies":{"x":"file:x"}},"x":{"name":"x","version":"1.2.3"}}));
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
    assert_eq!(link.version.as_deref(), Some("1.2.3"));
    assert!(tree.edge_valid(&tree.root().unwrap().edges_out["x"]));
}

#[test]
fn skip_peer_consumer_during_walkup() {
    let mut tree = graph(json!({
    "":{"dependencies":{"a":""}},
    "node_modules/a":{"version":"1.0.0","dependencies":{"b":"1.0.0","c":"1.0.0"}},
    "node_modules/c":{"version":"1.0.0"},
    "node_modules/b":{"version":"1.0.0","dependencies":{"c":"2"},"peerDependencies":{"v":""}},
    "node_modules/b/node_modules/c":{"version":"2.0.0","dependencies":{"v":"1"}}
    }));
    let loc = place(
        &mut tree,
        "node_modules/b/node_modules/c",
        "v",
        CanPlaceDep::default(),
        InstallStrategy::Hoisted,
    );
    assert_eq!(loc, "node_modules/v");
    assert_eq!(tree.inventory.get(&loc).unwrap().edges_in.len(), 2);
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
