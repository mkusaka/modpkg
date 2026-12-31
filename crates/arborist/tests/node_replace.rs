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

// npm/cli 7acc3775 test/node.js "detect that two nodes are the same
// thing" and lib/node.js canReplaceWith. loadActual infers the slot,
// while packageName remains null for an absent or falsy manifest name.
#[test]
fn actual_slot_name_alone_does_not_establish_package_identity() {
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let slot = "node_modules/a";
    fs::create_dir_all(root.join(slot)).unwrap();
    let pkg = json!({"name":"root","dependencies":{"a":"1"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let candidate = Node::new(slot, json!({"name":"a","version":"1.0.0"})).unwrap();
    for name in [None, Some(Value::Null), Some(json!("")), Some(json!("a"))] {
        let mut installed = json!({"version":"1.0.0"});
        if let Some(value) = name {
            installed["name"] = value;
        }
        let file = root.join(slot).join("package.json");
        fs::write(file, installed.to_string()).unwrap();
        let tree = Arborist::new(root).load_actual().unwrap();
        let current = tree.inventory.get(slot).unwrap();
        let named = installed["name"] == "a";
        assert_eq!(current.name, "a");
        assert_eq!(current.matches(&candidate), named);
        assert_eq!(candidate.matches(current), named);
        assert_eq!(tree.can_replace_with(slot, &candidate, &[]), named);
        assert!(tree.can_replace_with(slot, current, &[]));
    }
}

// npm/cli 7acc3775 test/node.js "canReplaceWith is always false when
// packageName does not match", extended to non-string manifest fields.
#[test]
fn replacement_names_obey_javascript_strict_equality() {
    let slot = "node_modules/alias";
    for (left, right, same) in [
        (json!(true), json!(1), false),
        (json!(1), json!(2), false),
        (json!(1), json!(1.0), true),
        (json!(true), json!(true), true),
        (json!(false), json!(""), true),
        (json!([]), json!(""), false),
        (json!(["name"]), json!(["name"]), false),
        (json!({}), json!({}), false),
    ] {
        let mut tree = graph(json!({"":{}}));
        let current = Node::new(slot, json!({"name":left,"version":"1.0.0"})).unwrap();
        let candidate = Node::new(slot, json!({"name":right,"version":"2.0.0"})).unwrap();
        tree.inventory.add(current);
        let installed = tree.inventory.get(slot).unwrap();
        assert!(tree.can_replace_with(slot, installed, &[]));
        assert_eq!(tree.can_replace_with(slot, &candidate, &[]), same);
    }
}
