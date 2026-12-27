//! Filesystem parent and link movement from npm/cli workspaces/arborist/test/node.js:438.
//! External nodes below are graph records only, never filesystem permissions.
use modpkg_arborist::node::detached::DetachedNode;
use modpkg_arborist::{Arborist, EdgeType, Node, Shrinkwrap, Tree};
use serde_json::json;
use std::path::Path;

const LINK: &str = "node_modules/link";
const SECOND: &str = "node_modules/a/node_modules/link2-target";
const THIRD: &str = "node_modules/link3";

fn graph() -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"name":"root","dependencies":{"a":"","link":"","link2":"","link3":""}},
        "node_modules/a":{"name":"a","version":"1.2.3"},
        "node_modules/link":{"link":true,"resolved":"link-target"},
        "link-target":{"name":"link","version":"1.2.3","dependencies":{"a":"","kid":""}},
        "link-target/node_modules/kid":{"name":"kid","dependencies":{"a":""}},
        "node_modules/link2":{"link":true,"resolved":SECOND},
        (SECOND):{"name":"link2","version":"1.2.3","dependencies":{"link":""}},
        "node_modules/link3":{"link":true,"resolved":"packages/link3"},
        "packages":{"name":"packages","version":"2.3.4","dependencies":{"link":""}},
        "packages/link3":{"name":"link3","version":"1.2.3","dependencies":{"link2":""}},
        "linkchild":{"name":"linkchild","version":"1.2.3"}
    }}))
    .unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

fn check_target(tree: &Tree, path: &str) {
    let target = tree.link(LINK).unwrap().target();
    assert_eq!(target.location, path);
    let kid_location = format!("{path}/node_modules/kid");
    let kid = tree.inventory.get(&kid_location).unwrap();
    assert_eq!(tree.parent_of(&kid.location), Some(target));
    for node in [target, kid] {
        let edge = &node.edges_out["a"];
        assert_eq!(edge.to.as_deref(), Some("node_modules/a"));
        assert!(tree.edge_valid(edge));
    }
}

#[test]
fn moving_filesystem_parent_retargets_incoming_links() {
    let mut tree = graph();
    assert_eq!(tree.parent_of(SECOND).unwrap().location, "node_modules/a");
    assert!(tree.fs_parent_of(SECOND).is_none());
    assert_eq!(tree.fs_parent_of("link-target"), tree.root());
    check_target(&tree, "link-target");
    let path = "link-target/packages";
    let child = "link-target/packages/link3";
    assert_eq!(tree.reparent_fs("packages", LINK).unwrap(), path);
    assert_eq!(tree.reparent_fs(path, LINK).unwrap(), path);
    let target = tree.link(THIRD).unwrap().target();
    assert_eq!(target.location, child);
    assert_eq!(tree.fs_parent_of(child).unwrap().location, path);
    assert_eq!(tree.links_in(child).len(), 1);
    let attached = tree.reparent_fs("linkchild", THIRD).unwrap();
    assert_eq!(attached, "link-target/packages/link3/linkchild");
    assert_eq!(tree.fs_parent_of(&attached).unwrap().location, child);
    let error = tree.reparent_fs(path, path).unwrap_err();
    assert_eq!(error.message, "setting node to its own fsParent");
    assert_eq!(tree.link(THIRD).unwrap().target().location, child);

    let nested = tree.reparent_fs("link-target", SECOND).unwrap();
    assert_eq!(tree.fs_parent_of(&nested).unwrap().location, SECOND);
    check_target(&tree, &nested);
    let installed = tree.reparent(&nested, SECOND).unwrap();
    assert_eq!(installed, format!("{SECOND}/node_modules/link-target"));
    assert!(tree.fs_parent_of(&installed).is_none());
    assert_eq!(tree.parent_of(&installed).unwrap().location, SECOND);
    check_target(&tree, &installed);
    let third = tree.link(THIRD).unwrap().target();
    assert_eq!(third.location, format!("{installed}/packages/link3"));
}

#[test]
fn former_top_drops_dev_edges_on_install() {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{},"a":{"dependencies":{"dep":"1"},"devDependencies":{"dep":"2","tool":"1"}},
        "node_modules/alias":{"link":true,"resolved":"a"}
    }}))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let before = &tree.inventory.get("a").unwrap().edges_out;
    assert_eq!(before["dep"].kind, EdgeType::Dev);
    let to = tree.reparent("a", "").unwrap();
    let edges = &tree.inventory.get(&to).unwrap().edges_out;
    assert_eq!(edges["dep"].kind, EdgeType::Prod);
    assert_eq!(edges["dep"].spec, "1");
    assert!(!edges.contains_key("tool"));
}

fn missing(tree: &Tree, from: &str, name: &str) {
    let edge = &tree.inventory.get(from).unwrap().edges_out[name];
    assert_eq!(tree.edge_error(edge), Some("MISSING"));
    assert!(edge.to.is_none());
}

#[test]
fn detach_and_restore_nested_targets() {
    let mut tree = graph();
    assert_eq!(tree.resolve_parent_of("link-target"), tree.root());
    let a = tree.inventory.get("node_modules/a");
    assert_eq!(tree.resolve_parent_of(SECOND), a);
    let packages = tree.reparent_fs("packages", LINK).unwrap();
    let before = tree.lockfile_v3().unwrap();
    {
        let split = tree.detach_subtree("link-target").unwrap();
        let owner = split.remaining();
        assert!(owner.link(LINK).is_none());
        assert!(owner.link(THIRD).is_none());
        missing(owner, "", "link");
        missing(owner, "", "link3");
        missing(owner, SECOND, "link");
        let detached = split.detached();
        assert_eq!(detached.root().unwrap().package_name(), "link");
        missing(detached, "", "a");
        missing(detached, "node_modules/kid", "a");
        let kid = &detached.root().unwrap().edges_out["kid"];
        assert_eq!(kid.to.as_deref(), Some("node_modules/kid"));
        assert_eq!(detached.fs_parent_of("packages"), detached.root());
        assert_eq!(
            detached.fs_parent_of("packages/link3"),
            detached.inventory.get("packages")
        );
    }
    assert_eq!(tree.lockfile_v3().unwrap(), before);
    assert_eq!(tree.fs_parent_of("link-target"), tree.root());
    check_target(&tree, "link-target");
    assert_eq!(tree.links_in("link-target").len(), 1);
    let child = tree.link(THIRD).unwrap().target();
    assert_eq!(child.location, "link-target/packages/link3");
    assert_eq!(
        tree.fs_parent_of(&child.location).unwrap().location,
        packages
    );

    let mut link = tree.set_link_target(LINK, None).unwrap().unwrap();
    assert!(tree.inventory.get(LINK).is_none());
    assert!(link.target().is_none());
    missing(&tree, "", "link");
    let split = tree.detach_subtree("link-target").unwrap();
    let mut detached = split.commit();
    link.set_target(detached.root().cloned()).unwrap();
    assert_eq!(link.realpath(), "link-target");
    assert_eq!(link.package(), &detached.root().unwrap().package);
    let split = detached.detach_subtree("packages").unwrap();
    let packages = split.commit();
    assert_eq!(packages.root().unwrap().name, "packages");
    assert_eq!(packages.fs_parent_of("link3"), packages.root());
    assert!(detached.inventory.get("packages").is_none());
}

#[test]
fn replacement_evicts_all_physical_children_and_adopts_remote_parent() {
    let mut tree = graph();
    let a = "node_modules/a";
    let child = "node_modules/a/node_modules/achild";
    let remote = "../some/other/a";
    let pkg = tree.inventory.get(a).unwrap().package.clone();
    tree.inventory.add(Node::new(remote, pkg).unwrap());
    let pkg = json!({"name":"achild","version":"1.2.3"});
    tree.inventory.add(Node::new(child, pkg).unwrap());
    assert_eq!(tree.parent_of(child), tree.inventory.get(a));
    let previous = tree.replace_branch_with_link(a, remote).unwrap();
    assert_eq!(tree.link(a).unwrap().target().location, remote);
    for path in [a, child, SECOND, "node_modules/link2"] {
        assert!(previous.get(path).is_some());
        if path != a {
            assert!(tree.inventory.get(path).is_none());
        }
    }
    missing(&tree, "", "link2");
    let deep = "a/b/c/d";
    let d = Node::new(deep, json!({"name":"d"})).unwrap();
    tree.inventory.add(d);
    assert_eq!(tree.fs_parent_of(deep), tree.root());
    let other = "../some/exotic/location";
    let b = Node::new(other, json!({"name":"b"})).unwrap();
    tree.inventory.add(b);
    let previous = tree.replace_branch_with_link("a/b", other).unwrap();
    assert!(previous.get(deep).is_some());
    assert!(tree.inventory.get(deep).is_none());

    let parent = "../remote/node_modules/a";
    let target = "../remote/node_modules/a/node_modules/x";
    let pkg = json!({"name":"x","version":"1.2.3"});
    tree.inventory.add(Node::new(target, pkg).unwrap());
    tree.replace_branch_with_link("node_modules/x", target)
        .unwrap();
    let x = tree.link("node_modules/x").unwrap();
    assert_eq!(x.target().location, target);
    assert!(tree.fs_parent_of(target).is_none());
    assert!(tree.parent_of(target).is_none());
    let pkg = json!({"name":"a","version":"1.2.3"});
    tree.inventory.add(Node::new(parent, pkg).unwrap());
    let error = tree.set_link_target(parent, Some(target)).unwrap_err();
    assert_eq!(error.code, "EINVALIDLOCATION");
    assert_eq!(
        error.message,
        format!("cannot set target on non-Link Nodes: {parent}")
    );
    assert_eq!(tree.parent_of(target), tree.inventory.get(parent));
    assert!(tree.fs_parent_of(target).is_none());
    tree.check_tree(std::path::Path::new("project"), "", true, true)
        .unwrap();
}

#[test]
fn invalid_splits_and_replacements_leave_inventory_unchanged() {
    let mut tree = graph();
    let before = tree.lockfile_v3().unwrap();
    for path in ["", "../outside", LINK, "missing"] {
        assert!(tree.detach_subtree(path).is_err());
    }
    assert!(tree
        .replace_branch_with_link("node_modules/a", SECOND)
        .is_err());
    assert!(tree.replace_branch_with_link("packages", LINK).is_err());
    assert!(tree
        .replace_branch_with_link("node_modules/link/x", SECOND)
        .is_err());
    assert_eq!(tree.lockfile_v3().unwrap(), before);
    check_target(&tree, "link-target");
}

#[test]
fn a_new_physical_ancestor_adopts_only_its_own_descendants() {
    let mut tree = graph();
    let pkg = tree.inventory.delete("packages").unwrap().package;
    tree.reload_edges().unwrap();
    let project = Path::new("project");
    let path = project.join("packages");
    let packages = DetachedNode::new(Some(&path), None, pkg.clone()).unwrap();
    assert_eq!(tree.fs_parent_of("packages/link3"), tree.root());
    let location = packages.attach_fs(&mut tree, project, "").unwrap();
    assert_eq!(location, "packages");
    let children: Vec<_> = tree
        .inventory
        .iter()
        .filter(|(loc, _)| tree.fs_parent_of(loc) == tree.inventory.get("packages"))
        .map(|(loc, _)| loc)
        .collect();
    assert_eq!(children, ["packages/link3"]);
    let target = tree.link(THIRD).unwrap().target();
    assert_eq!(target.location, "packages/link3");
    let owner = tree.inventory.get("packages");
    assert_eq!(tree.fs_parent_of(&target.location), owner);

    let child = path.join("link3/other");
    let pending = DetachedNode::new(Some(&child), None, json!({})).unwrap();
    let location = pending.attach_fs(&mut tree, project, THIRD).unwrap();
    let owner = tree.link(THIRD).unwrap().target();
    assert_eq!(tree.fs_parent_of(&location), Some(owner));
    let duplicate = DetachedNode::new(Some(&path), None, pkg).unwrap();
    let err = duplicate
        .attach_fs(&mut tree, project, "packages")
        .unwrap_err();
    assert_eq!(err.message, "setting fsParent to same path");
    let outside = Path::new("not/the/root/path");
    let other = DetachedNode::new(Some(outside), None, json!({})).unwrap();
    let err = other.attach_fs(&mut tree, project, "").unwrap_err();
    assert_eq!(err.message, "setting fsParent improperly");
}

// npm/cli workspaces/arborist/test/node.js:438. Move the link's subtree
// through its filesystem and package parents before detaching the link.
#[test]
fn link_root_adopts_the_original_relocated_target() {
    let mut tree = graph();
    let packages = tree.reparent_fs("packages", LINK).unwrap();
    let child = tree.reparent_fs("linkchild", THIRD).unwrap();
    assert_eq!(child, format!("{packages}/link3/linkchild"));
    {
        let split = tree.detach_subtree("link-target").unwrap();
        assert!(split.remaining().link(LINK).is_none());
        missing(split.detached(), "", "a");
        missing(split.detached(), "node_modules/kid", "a");
    }
    check_target(&tree, "link-target");
    let nested = tree.reparent_fs("link-target", SECOND).unwrap();
    check_target(&tree, &nested);
    let moved = tree.reparent(&nested, SECOND).unwrap();
    check_target(&tree, &moved);
    assert_eq!(moved, format!("{SECOND}/node_modules/link-target"));

    let split = tree.detach_link_root(LINK).unwrap();
    assert!(split.remaining().inventory.get(LINK).is_none());
    assert!(split.remaining().inventory.get(&moved).is_some());
    missing(split.remaining(), "", "link");
    let pending = split.inventory().get("").unwrap();
    assert!(split.inventory().has(pending));
    assert_eq!(split.inventory().iter().len(), 1);
    assert_eq!(pending.name, "link");
    assert!(pending.target.is_none());
    assert_eq!(split.realpath(), moved);

    let mut branch = split.adopt_target().unwrap();
    let root = branch.root().unwrap();
    assert_eq!(root.package_name(), "link");
    assert_eq!(root.version(), "1.2.3");
    assert!(std::ptr::eq(root, branch.inventory.get("").unwrap()));
    assert_eq!(branch.parent_of("node_modules/kid"), Some(root));
    assert_eq!(branch.fs_parent_of("packages"), Some(root));
    assert!(tree.inventory.get(&moved).is_none());
    missing(&tree, "", "link");
    missing(&tree, SECOND, "link");
    missing(&branch, "", "a");
    let packages = branch.detach_subtree("packages").unwrap().commit();
    assert_eq!(packages.root().unwrap().name, "packages");
    assert_eq!(packages.fs_parent_of("link3"), packages.root());
    assert_eq!(
        packages.fs_parent_of("link3/linkchild"),
        packages.inventory.get("link3")
    );
    assert!(branch.inventory.get("packages").is_none());
}

#[test]
fn abandoned_or_invalid_link_root_moves_are_atomic() {
    let mut tree = graph();
    let before = tree.lockfile_v3().unwrap();
    for location in ["", "../escape", "node_modules/a", "missing"] {
        assert!(tree.detach_link_root(location).is_err());
    }
    drop(tree.detach_link_root(LINK).unwrap());
    assert_eq!(tree.lockfile_v3().unwrap(), before);

    let target = tree.inventory.get("node_modules/a").unwrap();
    let location = "link-target/node_modules/back";
    let mut link = Node::new(location, target.package.clone()).unwrap();
    link.target = Some(target.location.clone());
    tree.inventory.add(link);
    tree.reload_edges().unwrap();
    let before = tree.lockfile_v3().unwrap();
    let split = tree.detach_link_root(LINK).unwrap();
    assert_eq!(split.adopt_target().unwrap_err().code, "EINVALIDLOCATION");
    assert_eq!(tree.lockfile_v3().unwrap(), before);
    check_target(&tree, "link-target");
    assert_eq!(
        tree.link(location).unwrap().target().location,
        "node_modules/a"
    );
}
