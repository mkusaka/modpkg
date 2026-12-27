//! npm/cli workspaces/arborist/test/node.js constructor and relationship cases.
use modpkg_arborist::node::detached::DetachedNode;
use modpkg_arborist::{Arborist, Error, Flags, Node, Shrinkwrap, Tree};
use serde_json::{json, Value};
use std::{fs, path::Path, ptr};

fn graph(packages: Value) -> Tree {
    let data = json!({"lockfileVersion":3,"packages":packages});
    let lock = Shrinkwrap::from_json(data).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn initial_flags() {
    let path = Path::new("/home/user/projects/root");
    let node = DetachedNode::new(Some(path), None, json!({"name":"root"})).unwrap();
    assert!(!node.is_dummy());
    let flags = node.initial_flags();
    assert!(flags.extraneous);
    assert!(flags.dev);
    assert!(flags.dev_optional);
    assert!(flags.optional);
    assert!(flags.peer);
}

#[test]
fn dummy_flags() {
    let node = DetachedNode::dummy(Path::new("/not/a/real/path")).unwrap();
    assert!(node.is_dummy());
    assert_eq!(node.initial_flags(), Flags::default());
}

#[test]
fn name_from_path_or_realpath() {
    let path = Path::new("/home/user/projects/root");
    let node = DetachedNode::new(Some(path), Some(path), Value::Null).unwrap();
    assert_eq!(node.node().name, "root");
    assert_eq!(node.node().package, json!({}));
    let node = DetachedNode::new(None, Some(path), Value::Null).unwrap();
    assert_eq!(node.node().name, "root");
    assert!(node.path().is_none());
    let error = DetachedNode::new(None, None, json!({})).unwrap_err();
    let expected = "could not detect node name from path or package";
    assert_eq!(error.message, expected);
}

#[test]
fn records_loading_error() {
    let path = Path::new("/home/user/projects/root");
    let mut node = DetachedNode::new(Some(path), None, json!({"name":"root"})).unwrap();
    let error = Error::new("ERR", "this is fine");
    node.record_error(error.clone());
    assert_eq!(node.node().errors[0], error);
    let package = json!({"name":"root","version":"1.0.0"});
    node.set_package(package).unwrap();
    assert_eq!(node.node().errors, [error]);
}

#[test]
fn nameless_system_root() {
    let root = DetachedNode::new(Some(Path::new("/")), None, Value::Null).unwrap();
    assert!(root.node().name.is_empty());
}

#[test]
fn child_uses_link_target_path() {
    let mut tree = graph(json!({
        "":{"name":"root","dependencies":{"a":"","link":"","link2":""}},
        "node_modules/a":{"version":"1.2.3"},
        "node_modules/link":{"link":true,"resolved":"link-target"},
        "link-target":{"name":"link","version":"1.2.3","dependencies":{"a":"","kid":""}}
    }));
    let kid = DetachedNode::new(None, None, json!({"name":"kid"})).unwrap();
    let path = kid.attach(&mut tree, "node_modules/link").unwrap();
    let link = tree.link("node_modules/link").unwrap();
    assert_eq!(path, "link-target/node_modules/kid");
    assert!(ptr::eq(tree.parent_of(&path).unwrap(), link.target()));
    assert!(tree.inventory.get(&path).unwrap().target.is_none());
    assert_eq!(link.target().edges_out["kid"].to.as_ref(), Some(&path));
    assert!(link.node().edges_out.is_empty());
}

#[test]
fn obsolete_local_resolution() {
    let base = Path::new("/some/completely/different/path");
    let mut pkg = json!({
        "_resolved":"file:/x/y/z/blorg.tgz",
        "_where":"/why/did/i/think/this/was/a/good/idea"
    });
    let old = Node::new("", pkg.clone()).unwrap();
    assert!(old.resolved_from(base).is_none());
    pkg.as_object_mut().unwrap().shift_remove("_where");
    let recent = Node::new("", pkg).unwrap();
    let url = recent.resolved_from(base).unwrap();
    assert!(url.starts_with("file:"));
    assert!(url.replace('\\', "/").ends_with("/x/y/z/blorg.tgz"));
}

#[test]
fn relocated_archive_does_not_block_matching_public_lock_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::write(path.join("package.json"), "{}").unwrap();
    let mut packages = json!({"":{}});
    for name in ["moved", "recent", "explicit", "conflict"] {
        let loc = format!("node_modules/{name}");
        let mut pkg = json!({"name":name,"version":"1.0.0","_resolved":"file:/old/pkg.tgz"});
        if name != "recent" {
            pkg["_where"] = "/old".into();
        }
        if name == "explicit" {
            pkg["resolved"] = "file:/old/pkg.tgz".into();
        }
        if name == "conflict" {
            pkg["_integrity"] = "sha512-old".into();
        }
        fs::create_dir_all(path.join(&loc)).unwrap();
        fs::write(path.join(&loc).join("package.json"), pkg.to_string()).unwrap();
        packages[loc] = json!({
            "version":"1.0.0","resolved":"file:pkg.tgz","integrity":"sha512-new"
        });
    }
    let lock = json!({"lockfileVersion":3,"packages":packages});
    fs::write(path.join("package-lock.json"), lock.to_string()).unwrap();
    let tree = Arborist::new(path).load_actual().unwrap();
    let at = |name| tree.inventory.get(name).unwrap();
    let moved = at("node_modules/moved").package_integrity();
    assert_eq!(moved, Some("sha512-new"));
    assert_eq!(at("node_modules/recent").package_integrity(), None);
    assert_eq!(at("node_modules/explicit").package_integrity(), None);
    let old = at("node_modules/conflict").package_integrity();
    assert_eq!(old, Some("sha512-old"));
}

#[test]
fn reparent_keeps_children() {
    let nested = "node_modules/parent/node_modules/nested";
    let fs_child = format!("{nested}/x");
    let kid = format!("{nested}/node_modules/kid");
    let mut tree = graph(json!({"":{},(nested):{},(&fs_child):{},(&kid):{}}));
    assert!(tree.parent_of(nested).is_none());
    let parent = DetachedNode::new(None, None, json!({"name":"parent"})).unwrap();
    let name = parent.attach(&mut tree, "").unwrap();
    assert_eq!(tree.parent_of(nested).unwrap().location, name);
    assert_eq!(tree.parent_of(&kid).unwrap().location, nested);
    assert_eq!(tree.fs_parent_of(&fs_child).unwrap().location, nested);
    let ancestor = tree.inventory.get(&name).unwrap();
    assert!(tree.is_descendant_of(&kid, ancestor));
    assert!(tree.is_descendant_of(&fs_child, ancestor));
    assert_eq!(tree.node_depth(&kid, false), Some(3));
}

#[test]
fn improper_package_guard() {
    let path = Path::new("/some/path");
    for pkg in [Value::Null, json!("hello"), json!({})] {
        let mut node = DetachedNode::new(Some(path), None, pkg).unwrap();
        assert_eq!(node.node().package, json!({}));
        let error = node.set_package(json!("not an object")).unwrap_err();
        assert_eq!(error.message, "setting Node.package to non-object");
        assert_eq!(node.node().package, json!({}));
    }
    assert!(Node::new("", Value::Null).is_err());
}

#[test]
fn attach_later() {
    let mut tree = graph(json!({"":{"name":"root"}}));
    let foo = DetachedNode::new(None, None, json!({"name":"foo"})).unwrap();
    assert!(foo.path().is_none());
    assert!(foo.node().is_top());
    let location = foo.attach(&mut tree, "").unwrap();
    assert_eq!(location, "node_modules/foo");
    let root = tree.root().unwrap();
    assert!(ptr::eq(tree.parent_of(&location).unwrap(), root));
}

#[test]
fn changing_path_updates_install_name() {
    let path = Path::new("/some/random/path");
    let mut node = DetachedNode::new(Some(path), None, json!({})).unwrap();
    assert_eq!(node.node().name, "path");
    let base = "/path/to/node_modules/foo/node_modules";
    for (path, name) in [
        ("/path/to/node_modules/foo".to_owned(), "foo"),
        (format!("{base}/bar"), "bar"),
        (format!("{base}/@bar/baz/node_modules"), "bar"),
        (format!("{base}/@bar/baz"), "@bar/baz"),
    ] {
        node.change_path(Path::new(&path));
        assert_eq!(node.node().name, name);
    }
}
