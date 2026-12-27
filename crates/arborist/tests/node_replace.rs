//! Incoming dependency constraints from npm/cli workspaces/arborist/test/node.js.
use modpkg_arborist::{Arborist, Node, Shrinkwrap, Tree};
use serde_json::{json, Value};
fn graph(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn replacement_requires_the_same_package_name() {
    let tree = graph(
        json!({"":{"dependencies":{"foo":"1.2.3","alias":"npm:bar@1.2.3"}},
        "node_modules/foo":{"name":"foo","version":"1.2.3"},
        "node_modules/alias":{"name":"bar","version":"1.2.3"}}),
    );
    for (name, expected) in [("foo", false), ("alias", true)] {
        let location = format!("node_modules/{name}");
        let rep = Node::new(&location, json!({"name":"bar","version":"1.2.3"})).unwrap();
        assert_eq!(tree.can_replace_with(&location, &rep, &[]), expected);
    }
}

#[test]
fn ignore_only_peer_edges_in_the_replacement_set() {
    let tree = graph(json!({"":{"dependencies":{"a":"1||2","b":""}},
        "node_modules/a":{"version":"1.0.0","peerDependencies":{"b":"1"}},
        "node_modules/b":{"version":"1.0.0","peerDependencies":{"a":"1"}}}));
    let rep = Node::new("node_modules/a", json!({"name":"a","version":"2.0.0"})).unwrap();
    assert!(!tree.can_replace_with("node_modules/a", &rep, &[]));
    assert!(tree.can_replace_with("node_modules/a", &rep, &["b"]));
    let other = graph(json!({"":{"dependencies":{"a":"1||2","b":""}},
        "node_modules/a":{"version":"1.0.0"},
        "node_modules/b":{"version":"1.0.0","dependencies":{"a":"1"}}}));
    assert!(!other.can_replace_with("node_modules/a", &rep, &["b"]));
}

#[test]
fn replacement_ignores_private_dependents_but_keeps_shared_dependents() {
    for shared in [false, true] {
        let mut pkg = json!({"dependencies":{"a":"*"}});
        if shared {
            pkg["dependencies"]["b"] = "*".into();
        }
        let tree = graph(json!({"":pkg,
            "node_modules/a":{"version":"1.0.0","dependencies":{"b":"1"}},
            "node_modules/b":{"version":"1.0.0","dependencies":{"a":"1"}}}));
        let rep = Node::new("node_modules/a", json!({"version":"2.0.0"})).unwrap();
        assert_eq!(tree.can_replace_with("node_modules/a", &rep, &[]), !shared);
    }
}

#[test]
fn distinct_override_sets_prevent_replacement() {
    let tree = |version: &str| {
        graph(json!({"":{"name":"foo","dependencies":{"bar":"^1"},"overrides":{"foo":version}}}))
    };
    let current = tree("1.0.0");
    assert!(!current.root().unwrap().edges_out.is_empty());
    assert!(!current.can_replace_with("", tree("2.0.0").root().unwrap(), &[]));
    assert!(current.can_replace_with("", tree("1.0.0").root().unwrap(), &[]));
}

#[test]
fn changing_root_override_context_reuses_the_locked_dependency_graph() {
    let root = json!({"name":"project","dependencies":{"a":"1"},"overrides":{"a":{"b":"1"}}});
    let tree = graph(
        json!({"":root,"node_modules/a":{"version":"1.0.0","dependencies":{"b":"*"}},"node_modules/b":{"version":"1.2.3"}}),
    );
    let location = "node_modules/a";
    let pinned = tree.lockfile_v3().unwrap();
    let replay = Arborist::build_ideal_tree_with_lock(root, Some(&tree), |_| {
        panic!("unexpected fetch during replay")
    })
    .unwrap();
    assert!(tree.can_replace_with(location, replay.inventory.get(location).unwrap(), &[]));
    assert_eq!(pinned, replay.lockfile_v3().unwrap());
    let cleared = Arborist::build_ideal_tree_with_lock(
        json!({"name":"project","dependencies":{"a":"1"}}),
        Some(&replay),
        |_| panic!("valid pinned version should not be refetched"),
    )
    .unwrap();
    assert!(!tree.can_replace_with(location, cleared.inventory.get(location).unwrap(), &[]));
    assert_eq!(
        cleared.inventory.get(location).unwrap().edges_out["b"].spec,
        "*"
    );
    assert_eq!(
        cleared.inventory.get("node_modules/b").unwrap().version(),
        "1.2.3"
    );
    assert_eq!(pinned, cleared.lockfile_v3().unwrap());
}
