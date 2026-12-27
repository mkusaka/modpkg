//! npm/cli workspaces/arborist/test/node.js, override propagation and #8688.
//! Construct the incoming edge contexts from real root override declarations
//! instead of mocking the JavaScript Edge.overrides field.
use modpkg_arborist::{Arborist, Shrinkwrap, Tree};
use serde_json::{json, Value};

fn shared(left: Value, right: Value, deps: Value) -> Tree {
    let mut packages = json!({
        "":{"name":"root","dependencies":{"left":"1","right":"1","some-reference":"4.x","another-reference":"4.x"},"overrides":{"left":left,"right":right}},
        "node_modules/left":{"version":"1.0.0","dependencies":{"mockDep":"2.x"}},
        "node_modules/right":{"version":"1.0.0","dependencies":{"mockDep":"2.x"}},
        "node_modules/mockDep":{"version":"2.0.0","dependencies":deps}
    });
    for name in ["some-reference", "another-reference", "lodash"] {
        packages[format!("node_modules/{name}")] = json!({"version":"4.0.0"});
    }
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn valid(tree: &Tree, owner: &str) -> bool {
    let edge = &tree
        .inventory
        .get(&format!("node_modules/{owner}"))
        .unwrap()
        .edges_out["mockDep"];
    assert_eq!(edge.to.as_deref(), Some("node_modules/mockDep"));
    assert_eq!(edge.spec, "2.x");
    tree.edge_valid(edge)
}

#[test]
fn different_packages_do_not_conflict() {
    let tree = shared(
        json!({"@vaadin/react-components":"24.9.2"}),
        json!({"@vaadin/react-components-pro":"24.9.2"}),
        json!({"subDep":"1.0.0"}),
    );
    assert!(valid(&tree, "left"));
    assert!(valid(&tree, "right"));
}

#[test]
fn incompatible_ranges_invalidate_the_otherwise_satisfied_edge() {
    let tree = shared(
        json!({"lodash":"1.x"}),
        json!({"lodash":"4.x"}),
        json!({"lodash":"1.0.0"}),
    );
    assert!(valid(&tree, "left"));
    assert!(!valid(&tree, "right"));
    let leaf = shared(json!({"lodash":"1.x"}), json!({"lodash":"4.x"}), json!({}));
    assert!(valid(&leaf, "left"));
    assert!(valid(&leaf, "right"));
}

#[test]
fn references_do_not_force_conflicts() {
    let tree = shared(
        json!({"lodash":"$some-reference"}),
        json!({"lodash":"$another-reference"}),
        json!({"lodash":"4.0.0"}),
    );
    assert!(valid(&tree, "left"));
    assert!(valid(&tree, "right"));
}

#[test]
fn removing_a_consumer_recalculates_outgoing_edges() {
    let mut tree = shared(
        json!({"lodash":"1.x"}),
        json!({"lodash":"4.x"}),
        json!({"lodash":"*"}),
    );
    let provider = "node_modules/mockDep";
    assert_eq!(
        tree.inventory.get(provider).unwrap().edges_out["lodash"].spec,
        "1.x"
    );
    tree.inventory.delete("node_modules/left");
    tree.reload_edges().unwrap();
    assert!(valid(&tree, "right"));
    let edge = &tree.inventory.get(provider).unwrap().edges_out["lodash"];
    assert_eq!(edge.spec, "4.x");
    assert!(tree.edge_valid(edge));
}

#[test]
fn reload_restores_override_from_parent() {
    let mut tree = shared(
        json!({"lodash":"4.x"}),
        json!({"lodash":"4.x"}),
        json!({"lodash":"*"}),
    );
    tree.inventory.delete("node_modules/right");
    let mut node = tree.inventory.get("node_modules/mockDep").unwrap().clone();
    node.edges_out["lodash"].spec = "1.x".into();
    node.edges_out["lodash"].override_key = Some("*".into());
    tree.inventory.add(node);
    tree.reload_edges().unwrap();
    let edge = &tree
        .inventory
        .get("node_modules/mockDep")
        .unwrap()
        .edges_out["lodash"];
    assert_eq!(edge.spec, "4.x");
    assert_eq!(edge.raw_spec, "*");
    assert!(tree.edge_valid(edge));
}

#[test]
fn conflicting_consumers_keep_matching_provider_and_replay_without_fetches() {
    let root = json!({"name":"root","dependencies":{"a":"1","b":"1"},"overrides":{"a":{"lodash":"1.x"},"b":{"lodash":"4.x"}}});
    let tree = Arborist::build_ideal_tree(root.clone(), |edge| {
        Ok(match edge.name.as_str() {
            "a" | "b" => json!({"name":edge.name,"version":"1.0.0","dependencies":{"shared":"1"}}),
            "shared" => json!({"name":"shared","version":"1.0.0","dependencies":{"lodash":"*"}}),
            "lodash" => {
                json!({"name":"lodash","version":if edge.spec=="1.x"{"1.0.0"}else{"4.0.0"}})
            }
            _ => panic!("unexpected fetch {}", edge.name),
        })
    })
    .unwrap();
    // npm 12.2.3 keeps the first consumer's provider on install and ci.
    assert_eq!(tree.inventory.iter().count(), 5);
    for owner in ["a", "b"] {
        let edge = &tree
            .inventory
            .get(&format!("node_modules/{owner}"))
            .unwrap()
            .edges_out["shared"];
        assert_eq!(edge.to.as_deref(), Some("node_modules/shared"));
        assert_eq!(tree.edge_valid(edge), owner == "a");
    }
    assert_eq!(
        tree.inventory.get("node_modules/lodash").unwrap().version(),
        "1.0.0"
    );
    let replay = Arborist::build_ideal_tree_with_lock(root, Some(&tree), |edge| {
        panic!("unexpected replay fetch {}", edge.name)
    })
    .unwrap();
    assert_eq!(replay.lockfile_v3().unwrap(), tree.lockfile_v3().unwrap());
}

#[test]
fn frozen_replay_only_allows_an_already_satisfied_shared_version() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let pkg = json!({"name":"root","dependencies":{"a":"1","b":"1"},"overrides":{"a":{"lodash":"1.x"},"b":{"lodash":"4.x"}}});
    std::fs::write(tmp.path().join("package.json"), pkg.to_string()).unwrap();
    let mut lock = json!({"lockfileVersion":3,"packages":{
        "":{"name":"root","dependencies":{"a":"1","b":"1"}},
        "node_modules/a":{"version":"1.0.0","dependencies":{"shared":"1"}},
        "node_modules/b":{"version":"1.0.0","dependencies":{"shared":"1"}},
        "node_modules/shared":{"version":"1.0.0","dependencies":{"lodash":"*"}},
        "node_modules/lodash":{"version":"1.0.0"}
    }});
    let path = tmp.path().join("package-lock.json");
    std::fs::write(&path, lock.to_string()).unwrap();
    arb.preview_frozen_tree(Default::default()).unwrap();
    for location in ["node_modules/shared", "node_modules/lodash"] {
        lock["packages"][location]["version"] = "2.0.0".into();
        std::fs::write(&path, lock.to_string()).unwrap();
        assert!(
            arb.preview_frozen_tree(Default::default()).is_err(),
            "{location}"
        );
        lock["packages"][location]["version"] = "1.0.0".into();
    }
}
