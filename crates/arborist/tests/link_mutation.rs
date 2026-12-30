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

// npm/cli 7acc3775 test/link.js "temporary link node pending attachment
// to a tree", "link gets version from target", and the link.target setter.
#[test]
fn pending_link_keeps_the_last_package_until_retargeted() {
    let mut tree = project();
    let first = json!({"name":"foo","version":"1.0.0","dependencies":{"a":"1"}});
    let mut link = PendingLink::new("foo", "packages/foo", first.clone()).unwrap();
    link.set_target(None).unwrap();
    assert!(link.target().is_none());
    assert_eq!(link.package(), &first);
    assert_eq!(link.version(), "1.0.0");
    link.set_package(json!({"name":"foo","version":"1.1.0"}))
        .unwrap();
    link.set_target(None).unwrap();
    assert_eq!(link.version(), "1.1.0");

    let second = json!({"name":"foo","version":"2.0.0"});
    let target = Node::new("other/foo", second.clone()).unwrap();
    link.set_target(Some(target)).unwrap();
    assert_eq!(link.realpath(), "other/foo");
    assert_eq!(link.version(), "2.0.0");
    link.set_target(None).unwrap();
    assert_eq!(link.package(), &second);
    let target = Node::new("", second).unwrap();
    link.set_target(Some(target)).unwrap();
    link.attach(&mut tree, LinkParent::Parent("")).unwrap();
    assert_eq!(tree.links_in("other/foo").len(), 1);
    let detached = tree
        .set_link_target("node_modules/foo", None)
        .unwrap()
        .unwrap();
    assert_eq!(detached.package(), &json!({}));
    assert_eq!(detached.version(), "");
    assert!(tree.links_in("other/foo").is_empty());
}

// npm/cli 7acc3775 test/link.js "link resolved depends on path" and
// "updates when path changes". The proposed parent can contain dot segments.
#[test]
fn pending_resolution_tracks_the_proposed_parent() {
    use std::path::Path;
    let link = PendingLink::new("foo", "x/z/y/a/b/c", json!({})).unwrap();
    assert_eq!(link.resolved_at(None), None);
    for (path, expected) in [
        ("x/y/z", "file:../z/y/a/b/c"),
        ("x/tmp/../y/z", "file:../z/y/a/b/c"),
        ("x/z/y/a/b/d", "file:c"),
    ] {
        let resolved = link.resolved_at(Some(Path::new(path)));
        assert_eq!(resolved.as_deref(), Some(expected));
    }
}

// npm/cli 7acc3775 lib/link.js _loadDeps and test/link.js "link.target
// setter" / "temporary link node pending attachment to a tree".
#[test]
fn only_targets_allocate_outgoing_edges_during_link_mutation() {
    let mut tree = project();
    let package = json!({
        "name":"foo","version":"1.0.0","dependencies":{"a":"1"},
        "peerDependencies":{"b":"2"},"optionalDependencies":{"c":"3"}
    });
    let check = |link: &Node, target: &Node| {
        assert_eq!(link.target.as_deref(), Some(target.location.as_str()));
        assert_eq!(link.edges_out.capacity(), 0);
        assert_eq!(target.edges_out.len(), 3);
        for edge in target.edges_out.values() {
            assert_eq!(edge.from, target.location);
        }
    };
    let other = Node::new("other/foo", package.clone()).unwrap();
    let pending = PendingLink::new("foo", "packages/foo", package).unwrap();
    pending.attach(&mut tree, LinkParent::Parent("")).unwrap();
    let path = "node_modules/foo";
    let link = tree.link(path).unwrap();
    check(link.node(), link.target());
    let (alias, _) = tree
        .link_from_target("node_modules/alias", link.target())
        .unwrap();
    check(&alias, link.target());

    tree.inventory.add(other);
    tree.set_link_target(path, Some("other/foo")).unwrap();
    let link = tree.link(path).unwrap();
    check(link.node(), link.target());
    assert!(tree.links_in("packages/foo").is_empty());
    assert_eq!(tree.links_in("other/foo").len(), 1);
}

// npm/cli@7acc3775 test/link.js target setter and lib/node.js pkgid.
// A physical slot can have an install name without a package name.
#[test]
fn retargeting_a_link_does_not_turn_folder_names_into_aliases() {
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), r#"{"name":"root"}"#).unwrap();
    let a = "node_modules/a";
    let b = "node_modules/b";
    let alias = "node_modules/alias";
    for path in [a, b] {
        fs::create_dir_all(root.join(path)).unwrap();
    }
    let named = json!({"name":"real","version":"2.0.0"});
    fs::write(root.join(b).join("package.json"), named.to_string()).unwrap();
    for pkg in [
        json!({"version":"1.0.0"}),
        json!({"name":null,"version":"1.0.0"}),
        json!({"name":"","version":"1.0.0"}),
    ] {
        fs::write(root.join(a).join("package.json"), pkg.to_string()).unwrap();
        let mut tree = Arborist::new(root).load_actual().unwrap();
        let target = tree.inventory.get(a).unwrap();
        let (link, _) = tree.link_from_target(alias, target).unwrap();
        tree.inventory.add(link);
        for path in [a, b, a] {
            tree.set_link_target(alias, Some(path)).unwrap();
            let link = tree.inventory.get(alias).unwrap();
            if path == a {
                assert_eq!(link.pkgid(), "alias@1.0.0");
                assert_eq!(link.inspection_manifest(root, false).unwrap(), pkg);
            } else {
                assert_eq!(link.pkgid(), "alias@npm:real@2.0.0");
            }
        }
    }
}

// npm/cli@7acc3775 test/link.js pending targets. Rebuilding a target's
// edges must not invent an explicit name for an unnamed actual package.
#[test]
fn pending_links_keep_the_live_targets_manifest_identity() {
    use std::fs;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    let dest = "node_modules/a";
    fs::create_dir_all(root.join(dest)).unwrap();
    let pkg = json!({"version":"1.0.0"});
    fs::write(root.join(dest).join("package.json"), pkg.to_string()).unwrap();
    let mut tree = Arborist::new(root).load_actual().unwrap();
    let target = tree.inventory.get(dest).unwrap().clone();
    let mut pending = PendingLink::new("first", dest, json!({})).unwrap();
    pending.set_target(Some(target.clone())).unwrap();
    assert_eq!(pending.target().unwrap().declared_name(), None);
    let second = PendingLink::new("second", dest, target.package).unwrap();
    for link in [pending, second] {
        link.attach(&mut tree, LinkParent::Parent("")).unwrap();
    }
    for slot in ["first", "second"] {
        let node = tree.inventory.get(&format!("node_modules/{slot}")).unwrap();
        assert_eq!(node.pkgid(), format!("{slot}@1.0.0"));
        assert_eq!(node.inspection_manifest(root, false).unwrap(), pkg);
    }
}

// npm/cli@7acc3775 lib/link.js constructor and test/link.js pending links.
// The supplied slot names the temporary target even when its folder differs.
#[test]
fn pending_realpaths_do_not_supply_package_names() {
    for pkg in [
        json!({"version":"1.0.0"}),
        json!({"name":null,"version":"1.0.0"}),
        json!({"name":"","version":"1.0.0"}),
    ] {
        let pending = PendingLink::new("alias", "lib", pkg.clone()).unwrap();
        assert_eq!(pending.package(), &pkg);
        assert_eq!(pending.target().unwrap().name, "alias");
        let mut tree = project();
        pending.attach(&mut tree, LinkParent::Parent("")).unwrap();
        let link = tree.link("node_modules/alias").unwrap();
        assert_eq!(link.node().pkgid(), "alias@1.0.0");
        assert_eq!(link.package(), &pkg);
        assert_eq!(link.target().name, "alias");
        assert_eq!(link.target().package, pkg);
    }
}
