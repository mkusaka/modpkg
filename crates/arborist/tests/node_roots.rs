//! npm/cli workspaces/arborist/test/node.js.
use modpkg_arborist::node::detached::DetachedNode;
use modpkg_arborist::{EdgeType, Inventory, Node};
use serde_json::json;
use std::path::Path;

fn root(path: &str) -> Inventory {
    let mut inventory = Inventory::with_root_path(path);
    let name = path.rsplit('/').next().unwrap();
    inventory.add(Node::new("", json!({"name":name})).unwrap());
    inventory
}

#[test]
fn clear_inventory_when_changing_root() {
    let mut r1 = root("/root1");
    let mut r2 = root("/root1/root2");
    let mut r3 = root("/root1/root3");
    let pkg = json!({"name":"foo","version":"1.2.3"});
    let mut child = Node::new("node_modules/foo", pkg.clone()).unwrap();
    let mut child3 = Node::new("../root2/node_modules/foo", pkg).unwrap();
    r2.add(child.clone());
    r3.add(child3.clone());
    assert_eq!(r1.iter().len(), 1);
    assert_eq!(r2.iter().len(), 2);
    assert!(!r1.has(&child));
    assert!(r2.has(&child));

    r1.adopt_root(&mut r2).unwrap();
    let loc = "root2/node_modules/foo";
    child.location = loc.into();
    assert_eq!(r1.iter().len(), 3);
    assert_eq!(r2.iter().len(), 0);
    assert!(r1.has(&child));
    assert!(!r2.has(&child));
    assert_eq!(r2.query("name", Some("foo")).count(), 0);
    assert_eq!(r3.iter().len(), 2);

    r1.adopt_root(&mut r3).unwrap();
    child3.location = loc.into();
    assert_eq!(r1.iter().len(), 4);
    assert_eq!(r3.iter().len(), 0);
    assert!(r1.has(&child3));
    assert_eq!(r1.query("name", Some("foo")).count(), 1);
    let member = r1.member(loc, "/root1/root2/node_modules/foo").unwrap();
    assert!(r1.add_owned(member, true).unwrap());
}

#[test]
fn changing_root_rejects_collisions_and_escape_atomically() {
    let mut r1 = root("/root1");
    r1.add(Node::new("nested/child", json!({"version":"1.0.0"})).unwrap());
    for location in ["child", "../../outside"] {
        let mut nested = root("/root1/nested");
        nested.add(Node::new(location, json!({"version":"2.0.0"})).unwrap());
        assert!(r1.adopt_root(&mut nested).is_err());
        assert_eq!(nested.iter().len(), 2);
        assert_eq!(r1.iter().len(), 2);
        assert!(r1.get("nested").is_none());
    }
}

#[test]
fn virtual_reference_to_project_keeps_dev_edges() {
    let pkg = json!({"devDependencies":{"a":"1"}});
    let root = DetachedNode::new(Some(Path::new("/some/project/path")), None, pkg).unwrap();
    let virtual_root =
        DetachedNode::from_reference(Path::new("/virtual-root"), root.node()).unwrap();
    let edge = &virtual_root.node().edges_out["a"];
    assert_eq!(edge.kind, EdgeType::Dev);
    assert_eq!(edge.spec, "1");
    assert!(edge.from.is_empty());
}

#[test]
fn virtual_reference_to_dependency_does_not_gain_dev_edges() {
    let pkg = json!({"dependencies":{"a":"1"},"devDependencies":{"b":"2"}});
    let dep = Node::new("node_modules/pkg", pkg).unwrap();
    let virtual_root = DetachedNode::from_reference(Path::new("/virtual-root"), &dep).unwrap();
    let edges = &virtual_root.node().edges_out;
    assert_eq!(edges.len(), 1);
    assert_eq!(edges["a"].kind, EdgeType::Prod);
    assert!(edges["a"].from.is_empty());
    assert!(edges["a"].to.is_none());
}
