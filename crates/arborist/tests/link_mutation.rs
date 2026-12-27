//! Ports of the link constructor and target setter cases in
//! npm/cli workspaces/arborist/test/link.js.
use modpkg_arborist::{
    link::{LinkParent, PendingLink},
    Arborist, Node, Shrinkwrap, Tree,
};
use serde_json::json;
use std::ptr;

fn project() -> Tree {
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{"":{"name":"root","dependencies":{"foo":"*"}}}
    }))
    .unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn check_parents(tree: &Tree, path: &str, installed: bool) {
    let root = tree.root().unwrap();
    let node = tree.inventory.get(path).unwrap();
    let parent = node.in_node_modules().and_then(|p| tree.inventory.get(p));
    let mut ancestors = tree.ancestry(path);
    assert!(ptr::eq(ancestors.next().unwrap(), node));
    let physical = ancestors.next().unwrap();
    assert!(ptr::eq(physical, root));
    assert!(ancestors.next().is_none());
    if installed {
        assert!(ptr::eq(parent.unwrap(), root));
    } else {
        assert!(parent.is_none());
    }
}

#[test]
fn link_target_setter() {
    let mut tree = project();
    let a = json!({"name":"node-a","version":"1.2.3"});
    let b = json!({"name":"node-b","version":"1.2.3"});
    let link = PendingLink::new("link", "node-a", a).unwrap();
    let path = "path/to/link";
    link.attach(&mut tree, LinkParent::Root(path)).unwrap();
    let link = tree.link(path).unwrap();
    assert_eq!(tree.links_in("node-a").len(), 1);
    assert!(ptr::eq(link.package(), &link.target().package));
    tree.inventory.add(Node::new("node-b", b).unwrap());
    tree.set_link_target(path, Some("node-b")).unwrap();
    let new = tree.link(path).unwrap();
    assert!(tree.links_in("node-a").is_empty());
    assert!(ptr::eq(new.target(), tree.inventory.get("node-b").unwrap()));
    assert_eq!(tree.links_in("node-b").len(), 1);
    assert!(ptr::eq(new.package(), &new.target().package));
    assert_eq!(new.node().package_name(), "node-b");
    assert_eq!(
        tree.inventory.query("packageName", Some("node-a")).count(),
        1
    );
    assert_eq!(
        tree.inventory.query("packageName", Some("node-b")).count(),
        2
    );

    let mut detached = tree.set_link_target(path, None).unwrap().unwrap();
    assert!(tree.link(path).is_none());
    assert!(detached.target().is_none());
    assert_eq!(detached.package(), &json!({}));
    assert!(tree.links_in("node-a").is_empty());
    assert!(tree.links_in("node-b").is_empty());
    assert!(tree.set_link_target(path, None).unwrap().is_none());
    detached.set_target(None).unwrap();
    assert!(detached.target().is_none());
    assert_eq!(detached.package(), &json!({}));

    let node = tree.inventory.get("node-a").unwrap().clone();
    detached.set_target(Some(node)).unwrap();
    detached.attach(&mut tree, LinkParent::Root(path)).unwrap();
    assert_eq!(tree.links_in("node-a").len(), 1);
}

fn owner(name: &str, dest: &str, parent: LinkParent<'_>, location: &str) {
    let mut tree = project();
    let link = PendingLink::new(name, dest, json!({"name":name})).unwrap();
    link.attach(&mut tree, parent).unwrap();
    let link = tree.link(location).unwrap();
    assert_eq!(link.target().location, dest);
    check_parents(&tree, location, matches!(parent, LinkParent::Parent(_)));
    check_parents(&tree, dest, false);
}

#[test]
fn from_root() {
    owner(
        "from-root",
        "from-root-target",
        LinkParent::Root("from-root"),
        "from-root",
    );
}

#[test]
fn from_fs_parent() {
    owner(
        "from-fs-parent",
        "from-root-fs-parent",
        LinkParent::FsParent(""),
        "from-fs-parent",
    );
}

#[test]
fn from_parent() {
    owner(
        "from-parent",
        "from-root-parent",
        LinkParent::Parent(""),
        "node_modules/from-parent",
    );
}

#[test]
fn pending_attachment() {
    let mut tree = project();
    let mut foo = PendingLink::new("foo", "this/will/change", json!({})).unwrap();
    assert_eq!(foo.realpath(), "this/will/change");
    let target = Node::new("foo", json!({"name":"foo"})).unwrap();
    foo.set_target(Some(target)).unwrap();
    assert_eq!(foo.realpath(), "foo");
    assert_eq!(foo.target().unwrap().location, "foo");
    assert_eq!(tree.inventory.iter().len(), 1);
    foo.attach(&mut tree, LinkParent::Parent("")).unwrap();
    let link = tree.link("node_modules/foo").unwrap();
    assert_eq!(link.target().location, "foo");
    check_parents(&tree, "node_modules/foo", true);
    check_parents(&tree, "foo", false);
    let edge = &tree.root().unwrap().edges_out["foo"];
    assert_eq!(edge.to.as_deref(), Some("node_modules/foo"));
    assert_eq!(link.node().edges_in.len(), 1);

    let mut bar = PendingLink::new("bar", "this/will/change", json!({})).unwrap();
    let pathless = Node::new("", json!({"name":"bar"})).unwrap();
    bar.set_target(Some(pathless)).unwrap();
    assert_eq!(bar.target().unwrap().location, "this/will/change");
    bar.set_target(None).unwrap();
    let target = Node::new("bar", json!({"name":"bar"})).unwrap();
    bar.set_target(Some(target)).unwrap();
    assert_eq!(bar.realpath(), "bar");
    bar.attach(&mut tree, LinkParent::Parent("")).unwrap();
    check_parents(&tree, "bar", false);
    tree.set_link_target("node_modules/foo", None).unwrap();
    assert!(tree.root().unwrap().edges_out["foo"].missing());
}

#[test]
fn version_from_target() {
    let mut link = PendingLink::new("path", "some/real/path", json!({})).unwrap();
    assert_eq!(link.version(), "");
    link.set_target(None).unwrap();
    let fallback = json!({"name":"bar","version":"2.3.4"});
    link.set_package(fallback).unwrap();
    assert_eq!(link.version(), "2.3.4");
    link.set_package(json!({})).unwrap();
    assert_eq!(link.version(), "");
    let pkg = json!({"name":"foo","version":"1.2.3"});
    let node = Node::new("some/real/path", pkg).unwrap();
    link.set_target(Some(node)).unwrap();
    assert_eq!(link.version(), "1.2.3");
    let mut tree = project();
    let parent = LinkParent::Root("other/path");
    link.attach(&mut tree, parent).unwrap();
    assert_eq!(tree.link("other/path").unwrap().version(), "1.2.3");
}

#[test]
fn reject_collisions_and_link_chains_without_changing_indexes() {
    let mut tree = project();
    for path in ["", "../outside", "a/../b", "/absolute"] {
        assert!(PendingLink::new("foo", path, json!({})).is_err());
    }
    for name in ["foo", "bar"] {
        let link = PendingLink::new(name, name, json!({"name":name})).unwrap();
        link.attach(&mut tree, LinkParent::Parent("")).unwrap();
    }
    let dup = PendingLink::new("foo", "other", json!({})).unwrap();
    assert!(dup.attach(&mut tree, LinkParent::Parent("")).is_err());
    assert!(tree.inventory.get("other").is_none());
    for dest in ["node_modules/bar", "missing", "../bad"] {
        assert!(tree
            .set_link_target("node_modules/foo", Some(dest))
            .is_err());
    }
    assert_eq!(tree.links_in("foo").len(), 1);
    assert_eq!(tree.links_in("bar").len(), 1);
    assert_eq!(tree.inventory.iter().len(), 5);
}
