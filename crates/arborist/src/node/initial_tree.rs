//! npm/cli workspaces/arborist/test/node.js:194, both root metadata modes.
//! The TAP snapshots are identical. Represent repeated nodes and the cycle
//! back to the root by location. Keep map and set order as arrays.

use super::{detached::DetachedNode, tree_check::TreeCheck};
use crate::{Arborist, Edge, Inventory, Node, Shrinkwrap, Tree};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};

type Constructors = HashMap<String, DetachedNode>;

const BASE: &str = "/home/user/projects/root";

fn initial_tree(with_meta: bool) -> (Tree, Constructors) {
    let mut constructors = Constructors::new();
    let mut construct = |location: &str, package: Value| {
        let path = Path::new(BASE).join(location);
        let source = DetachedNode::new(Some(&path), None, package).unwrap();
        let package = source.node().package.clone();
        constructors.insert(location.to_owned(), source);
        package
    };
    let root = json!({
        "name":"root", "bundleDependencies":["bundled"],
        "dependencies":{"prod":"1.x", "bundled":"", "missing":""},
        "devDependencies":{"dev":"", "overlap":""},
        "optionalDependencies":{"optional":"", "overlap":"", "optMissing":""}
    });
    let root = construct("", root);
    let mut tree = if with_meta {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":2, "packages":{}, "dependencies":{}
        }))
        .unwrap();
        Arborist::load_from_shrinkwrap(lock, Some(root)).unwrap()
    } else {
        let mut inventory = Inventory::default();
        inventory.add(Node::new("", root).unwrap());
        Tree::from_inventory(inventory, false)
    };
    assert_eq!(tree.original.is_some(), with_meta);
    let mut add = |location: &str, package: Value| {
        let package = construct(location, package);
        tree.inventory.add(Node::new(location, package).unwrap());
    };
    add(
        "node_modules/prod",
        json!({
            "name":"prod", "version":"1.2.3", "dependencies":{"meta":""},
            "peerDependencies":{"peer":""}, "resolved":"prod", "integrity":"prod"
        }),
    );
    add(
        "node_modules/prod/foo",
        json!({"name":"foo", "version":"1.2.3", "dependencies":{"meta":""}}),
    );
    add(
        "node_modules/prod/node_modules/meta",
        json!({
            "name":"meta", "version":"1.2.3", "dependencies":{"bundled":""},
            "devDependencies":{"missing":""}, "_resolved":"meta", "_integrity":"meta"
        }),
    );
    add(
        "node_modules/bundled",
        json!({
            "name":"bundled", "version":"1.2.3", "dependencies":{"meta":""},
            "resolved":"bundled", "integrity":"bundled"
        }),
    );
    for name in ["dev", "optional", "peer", "extraneous"] {
        let id = if name == "optional" { "opt" } else { name };
        add(
            &format!("node_modules/{name}"),
            json!({"name":name, "version":"1.2.3", "resolved":id, "integrity":id}),
        );
    }
    tree.reload_edges().unwrap();
    (tree, constructors)
}

fn snapshot(tree: &Tree, constructors: &Constructors) -> Value {
    let mut check = TreeCheck::new(tree, Path::new(BASE));
    let mut nodes = Vec::new();
    let edge_state = |edge: &Edge| {
        // Before placement there is only one peer and it resolves cleanly.
        json!({"peerConflicted": edge.peer() && tree.edge_error(edge).is_some()})
    };
    for (location, node) in tree.inventory.iter() {
        let observed = check.observation_mut(location).unwrap();
        let constructor = &constructors[location];
        assert_eq!(constructor.path(), Some(observed.path.as_path()));
        assert_eq!(constructor.realpath(), Some(observed.realpath.as_path()));
        let options = constructor.options();
        let flags = constructor.initial_flags();
        let mut children = Vec::new();
        let mut fs_children = Vec::new();
        let mut inventory = Vec::new();
        let mut tops = Vec::new();
        for (key, child) in tree.inventory.iter() {
            if tree.parent_of(key) == Some(node) {
                children.push((&child.name, &child.location));
            }
            if tree.fs_parent_of(key) == Some(node) {
                fs_children.push(&child.location);
            }
            if tree.is_project_root(node) {
                inventory.push((key, &child.location));
                if !tree.is_project_root(child) && tree.parent_of(key).is_none() {
                    tops.push(&child.location);
                }
            }
        }
        let incoming: Vec<_> = node
            .edges_in
            .iter()
            .map(|(from, name)| {
                let edge = &tree.inventory.get(from).unwrap().edges_out[name];
                assert_eq!(edge.to.as_deref(), Some(location));
                edge_state(edge)
            })
            .collect();
        let outgoing: Vec<_> = node
            .edges_out
            .iter()
            .map(|(name, edge)| (name, edge_state(edge)))
            .collect();
        let links: Vec<_> = tree
            .links_in(location)
            .iter()
            .map(|link| &link.node().location)
            .collect();
        let errors: Vec<_> = node.errors.iter().map(|error| error.code).collect();
        let mut entry = json!({
            "dev":flags.dev, "devOptional":flags.dev_optional,
            "dummy":constructor.is_dummy(), "edgesIn":incoming, "edgesOut":outgoing,
            "errors":errors, "extraneous":flags.extraneous, "fsChildren":fs_children,
            "inert":node.inert(), "installLinks":options.install_links,
            "integrity":constructor.node().package_integrity(), "inventory":inventory,
            "isInStore":options.is_in_store, "legacyPeerDeps":tree.legacy_peer_deps,
            "linksIn":links, "location":node.location, "name":node.name,
            "npmExtensionApplied":options.npm_extension_applied, "optional":flags.optional,
            "packageExtensionsApplied":options.package_extensions_applied,
            "patched":options.patched,
            "path":observed.path.to_string_lossy().replace('\\', "/"), "peer":flags.peer,
            "queryContext":constructor.query_context,
            "realpath":observed.realpath.to_string_lossy().replace('\\', "/"),
            "sourceReference":constructor.source_reference(), "tops":tops
        });
        if node.target.is_some() {
            assert!(children.is_empty());
            entry["isStoreLink"] = json!(constructor.is_store_link().unwrap());
        } else {
            entry["children"] = json!(children);
            entry["resolved"] = json!(node.resolved_from(&observed.path));
            let integrity = constructor.node().package_integrity();
            assert_eq!(integrity, node.package_integrity());
        }
        nodes.push(entry);
    }
    Value::Array(nodes)
}

#[test]
fn initial_load_with_some_deps() {
    let expected: Value = serde_json::from_str(include_str!("initial_tree.json")).unwrap();
    for with_meta in [false, true] {
        let (tree, constructors) = initial_tree(with_meta);
        let actual = snapshot(&tree, &constructors);
        assert_eq!(actual, expected, "with_meta={with_meta}");
    }
}

fn move_meta(tree: &mut Tree, constructors: &mut Constructors) {
    let old = "node_modules/prod/node_modules/meta";
    let location = tree.move_node(old, "", true).unwrap();
    assert_eq!(location, "node_modules/meta");
    let mut meta = constructors.remove(old).unwrap();
    meta.change_path(&Path::new(BASE).join(&location));
    constructors.insert(location, meta);
}

// npm/cli workspaces/arborist/test/node.js:198
#[test]
fn move_meta_to_top_level() {
    let expected: Value = serde_json::from_str(include_str!("moved_tree.json")).unwrap();
    for with_meta in [false, true] {
        let (mut tree, mut constructors) = initial_tree(with_meta);
        move_meta(&mut tree, &mut constructors);
        let actual = snapshot(&tree, &constructors);
        assert_eq!(actual, expected, "with_meta={with_meta}");
    }
}

#[test]
fn refresh_links_and_children_before_moved_parent() {
    let (mut tree, _) = initial_tree(false);
    let prod = "node_modules/prod";
    let target = tree.inventory.get(prod).unwrap();
    let (link, _) = tree.link_from_target("node_modules/alias", target).unwrap();
    tree.inventory.add(link);
    let parent = "node_modules/dev";
    let destination = tree.move_node(prod, parent, true).unwrap();
    assert_eq!(destination, "node_modules/dev/node_modules/prod");
    let alias = tree.link("node_modules/alias").unwrap();
    assert_eq!(alias.target().location, destination);
    let locations: Vec<_> = tree.inventory.iter().map(|(key, _)| key).collect();
    assert_eq!(
        &locations[locations.len() - 4..],
        [
            "node_modules/alias",
            "node_modules/dev/node_modules/prod/foo",
            "node_modules/dev/node_modules/prod/node_modules/meta",
            "node_modules/dev/node_modules/prod",
        ]
    );
}

fn add_new_meta(tree: &mut Tree, constructors: &mut Constructors) {
    let location = "node_modules/prod/node_modules/meta";
    let path = Path::new(BASE).join(location);
    let package = json!({
        "name":"meta", "version":"2.3.4", "resolved":"newMeta", "integrity":"newMeta",
        "peerDependencies":{"asdf":""}, "peerDependenciesMeta":{"asdf":{"optional":true}}
    });
    let source = DetachedNode::new(Some(&path), None, package.clone()).unwrap();
    constructors.insert(location.to_owned(), source);
    tree.inventory.add(Node::new(location, package).unwrap());

    let link_path = "node_modules/prod/node_modules/meta/node_modules/metameta";
    let target = tree.inventory.get("node_modules/meta").unwrap();
    let (link, _) = tree.link_from_target(link_path, target).unwrap();
    tree.inventory.add(link);
    tree.reload_edges().unwrap();
    let link = tree.link(link_path).unwrap();
    let original = json!({
        "name":"metameta", "version":"1.2.3",
        "_resolved":"metameta", "_integrity":"metameta"
    });
    let source = DetachedNode::from_link(Path::new(BASE), link, original, false).unwrap();
    assert_eq!(link.target().package_integrity(), Some("meta"));
    assert_eq!(source.node().package_integrity(), Some("metameta"));
    constructors.insert(link_path.to_owned(), source);
}

// npm/cli workspaces/arborist/test/node.js:244
#[test]
fn add_new_meta_under_prod() {
    let expected: Value = serde_json::from_str(include_str!("linked_tree.json")).unwrap();
    for with_meta in [false, true] {
        let (mut tree, mut constructors) = initial_tree(with_meta);
        move_meta(&mut tree, &mut constructors);
        add_new_meta(&mut tree, &mut constructors);
        let actual = snapshot(&tree, &constructors);
        assert_eq!(actual, expected, "with_meta={with_meta}");
    }
}

#[test]
fn moving_link_preserves_store_metadata_and_target_path() {
    let (mut tree, mut constructors) = initial_tree(false);
    move_meta(&mut tree, &mut constructors);
    add_new_meta(&mut tree, &mut constructors);
    let path = "node_modules/prod/node_modules/meta/node_modules/metameta";
    let link = tree.link(path).unwrap();
    let package = json!({"dependencies":{"ignored":"*"}});
    let base = Path::new(BASE);
    let mut source = DetachedNode::from_link(base, link, package.clone(), true).unwrap();
    let target = base.join("node_modules/meta");
    let dest = base.join("node_modules/metameta");
    source.change_path(&dest);
    source.set_package(package).unwrap();
    assert!(source.node().edges_out.is_empty());
    assert_eq!(source.path(), Some(dest.as_path()));
    assert_eq!(source.realpath(), Some(target.as_path()));
    assert_eq!(source.is_store_link(), Some(true));
    assert!(source.attach(&mut tree, "").is_err());
    assert!(tree.inventory.get("node_modules/metameta").is_none());
}

// npm/cli workspaces/arborist/test/node.js:252,255. The second assignment
// leaves exactly the same graph, including the iteration order.
#[test]
fn promote_meta_and_repeat_parent_assignment() {
    let expected: Value = serde_json::from_str(include_str!("promoted_tree.json")).unwrap();
    for with_meta in [false, true] {
        let (mut tree, mut constructors) = initial_tree(with_meta);
        move_meta(&mut tree, &mut constructors);
        add_new_meta(&mut tree, &mut constructors);
        let old = "node_modules/meta";
        let new = "node_modules/prod/node_modules/meta";
        assert_eq!(tree.parent_of(old), tree.root());
        let detached = tree.replace_with_child(old, new).unwrap();
        assert!(detached.location.is_empty());
        assert_eq!(detached.version(), "1.2.3");
        assert_eq!(tree.inventory.get(old).unwrap().version(), "2.3.4");
        for suffix in ["", "/node_modules/metameta"] {
            let mut source = constructors.remove(&format!("{new}{suffix}")).unwrap();
            let location = format!("{old}{suffix}");
            source.change_path(&Path::new(BASE).join(&location));
            constructors.insert(location, source);
        }
        let actual = snapshot(&tree, &constructors);
        assert_eq!(actual, expected, "promotion with_meta={with_meta}");

        assert_eq!(tree.reparent(old, "").unwrap(), old);
        let repeated = snapshot(&tree, &constructors);
        assert_eq!(repeated, expected, "repeat with_meta={with_meta}");
    }
}
