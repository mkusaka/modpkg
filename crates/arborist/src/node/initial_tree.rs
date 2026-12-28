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
        nodes.push(json!({
            "children":children, "dev":flags.dev, "devOptional":flags.dev_optional,
            "dummy":constructor.is_dummy(), "edgesIn":incoming, "edgesOut":outgoing,
            "errors":errors, "extraneous":flags.extraneous, "fsChildren":fs_children,
            "inert":node.inert(), "installLinks":options.install_links,
            "integrity":node.package_integrity(), "inventory":inventory,
            "isInStore":options.is_in_store, "legacyPeerDeps":tree.legacy_peer_deps,
            "linksIn":links, "location":node.location, "name":node.name,
            "npmExtensionApplied":options.npm_extension_applied, "optional":flags.optional,
            "packageExtensionsApplied":options.package_extensions_applied,
            "patched":options.patched,
            "path":observed.path.to_string_lossy().replace('\\', "/"), "peer":flags.peer,
            "queryContext":constructor.query_context,
            "realpath":observed.realpath.to_string_lossy().replace('\\', "/"),
            "resolved":node.resolved_from(&observed.path),
            "sourceReference":constructor.source_reference(), "tops":tops
        }));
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
