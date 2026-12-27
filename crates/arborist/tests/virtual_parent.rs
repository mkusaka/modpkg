//! npm/cli workspaces/arborist/test/node.js:438, physical subtree moves.
use modpkg_arborist::{Arborist, Shrinkwrap, Tree};
use serde_json::json;

fn fixture() -> Tree {
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{
            "":{"name":"root","dependencies":{"a":"*","link":"","link2":"","link3":""}},
            "node_modules/a":{"version":"1.2.3"},
            "node_modules/link":{"link":true,"resolved":"link-target"},
            "link-target":{"name":"link","version":"1.2.3","dependencies":{"a":"","kid":""}},
            "link-target/node_modules/kid":{"dependencies":{"a":""}},
            "node_modules/link2":{"link":true,"resolved":"node_modules/a/node_modules/link2-target"},
            "node_modules/a/node_modules/link2-target":{
                "name":"link2","version":"1.2.3","dependencies":{"link":""}
            },
            "packages":{"version":"2.3.4","dependencies":{"link":""}},
            "packages/link3":{"version":"1.2.3","dependencies":{"link2":""}},
            "node_modules/link3":{"link":true,"resolved":"packages/link3"}
        }
    }))
    .unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn check_edges(tree: &Tree, target: &str) {
    for loc in [target.to_owned(), format!("{target}/node_modules/kid")] {
        let node = tree.inventory.get(&loc).unwrap();
        let edge = &node.edges_out["a"];
        assert_eq!(edge.from, loc);
        assert_eq!(edge.to.as_deref(), Some("node_modules/a"));
        let incoming = &tree.inventory.get("node_modules/a").unwrap().edges_in;
        assert!(incoming.contains(&(loc, "a".into())));
    }
}

#[test]
fn move_virtual_parent() {
    let mut tree = fixture();
    let second = "node_modules/a/node_modules/link2-target";
    assert_eq!(tree.parent_of(second).unwrap().location, "node_modules/a");
    assert!(tree.fs_parent_of(second).is_none());
    assert_eq!(tree.fs_parent_of("link-target").unwrap().location, "");
    check_edges(&tree, "link-target");
    let mut packages = "packages".to_owned();
    for parent in ["node_modules/link", "link-target"] {
        packages = tree.move_node(&packages, parent, false).unwrap();
        assert_eq!(packages, "link-target/packages");
        let loc = "link-target/packages/link3";
        assert_eq!(tree.fs_parent_of(loc).unwrap().location, packages);
        assert_eq!(
            tree.link("node_modules/link3").unwrap().target().location,
            loc
        );
        assert_eq!(tree.links_in(loc).len(), 1);
        assert!(tree.inventory.get("packages/link3").is_none());
    }
    let target = tree.move_node("link-target", second, false).unwrap();
    assert_eq!(tree.fs_parent_of(&target).unwrap().location, second);
    check_edges(&tree, &target);
    let target = tree.move_node(&target, second, true).unwrap();
    assert!(tree.fs_parent_of(&target).is_none());
    assert_eq!(tree.parent_of(&target).unwrap().location, second);
    assert_eq!(target, format!("{second}/node_modules/link-target"));
    assert_eq!(
        tree.link("node_modules/link").unwrap().target().location,
        target
    );
    check_edges(&tree, &target);
}

#[test]
fn invalid_moves_leave_inventory_and_edges_intact() {
    let mut tree = fixture();
    for parent in ["packages", "node_modules/link3", "packages/link3"] {
        assert!(tree.move_node("packages", parent, false).is_err());
    }
    assert!(tree
        .move_node("link-target", "node_modules/link", true)
        .is_err());
    assert_eq!(
        tree.fs_parent_of("packages/link3").unwrap().location,
        "packages"
    );
    check_edges(&tree, "link-target");
}

#[test]
fn moving_across_a_nested_provider_rebinds_both_sides() {
    let mut tree = fixture();
    let local = "link-target/node_modules/link2";
    tree.inventory
        .add(modpkg_arborist::Node::new(local, json!({"name":"link2","version":"2.0.0"})).unwrap());
    tree.reload_edges().unwrap();
    let get = |tree: &Tree, path: &str| {
        tree.inventory.get(path).unwrap().edges_out["link2"]
            .to
            .clone()
    };
    assert_eq!(
        get(&tree, "packages/link3").as_deref(),
        Some("node_modules/link2")
    );
    tree.move_node("packages", "link-target", false).unwrap();
    let path = "link-target/packages/link3";
    assert_eq!(get(&tree, path).as_deref(), Some(local));
    assert!(tree
        .inventory
        .get(local)
        .unwrap()
        .edges_in
        .contains(&(path.into(), "link2".into())));
    tree.move_node("link-target/packages", "", false).unwrap();
    assert!(tree.inventory.get(local).unwrap().edges_in.is_empty());
    assert_eq!(
        get(&tree, "packages/link3").as_deref(),
        Some("node_modules/link2")
    );
}

#[test]
fn external_target_cannot_resolve_down_into_project() {
    use modpkg_arborist::Node;

    let mut tree = fixture();
    let external = "../sibling";
    let pkg = json!({"name":"sibling","dependencies":{"a":"1"}});
    tree.inventory.add(Node::new(external, pkg).unwrap());
    tree.reload_edges().unwrap();
    let outside = tree.inventory.get(external).unwrap();
    assert!(outside.edges_out["a"].missing());
    assert!(tree.fs_parent_of(external).is_none());

    tree.inventory
        .add(Node::new("..", json!({"name":"parent"})).unwrap());
    let local = "../node_modules/a";
    tree.inventory
        .add(Node::new(local, json!({"version":"1.0.0"})).unwrap());
    tree.reload_edges().unwrap();
    let outside = tree.inventory.get(external).unwrap();
    assert_eq!(outside.edges_out["a"].to.as_deref(), Some(local));
    check_edges(&tree, "link-target");
}
