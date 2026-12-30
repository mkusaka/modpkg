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

// npm/cli@7acc3775 test/node.js "packageName getter" and
// "create a node that doesnt get added to a root until later".
// The inferred installation name never becomes a package declaration.
#[test]
fn attaching_preserves_absent_null_and_empty_manifest_names() {
    let base = Path::new("project");
    let path = base.join("lib");
    for pkg in [
        json!({"version":"1.0.0"}),
        json!({"name":null,"version":"1.0.0"}),
        json!({"name":"","version":"1.0.0"}),
    ] {
        for physical in [false, true] {
            let mut tree = graph(json!({"":{"name":"root"}}));
            let node = DetachedNode::new(Some(&path), None, pkg.clone()).unwrap();
            assert_eq!(node.node().package, pkg);
            let location = if physical {
                node.attach_fs(&mut tree, base, "").unwrap()
            } else {
                node.attach(&mut tree, "").unwrap()
            };
            let attached = tree.inventory.get(&location).unwrap();
            assert_eq!(attached.package, pkg);
            assert_eq!(attached.pkgid(), "lib@1.0.0");
            assert_eq!(tree.inventory.query("packageName", None).count(), 1);
        }
    }
}

// npm/cli@7acc3775 lib/link.js [_loadDeps] and test/link.js "link.target
// setter". Only the physical target owns outgoing requests.
#[test]
fn detached_link_never_validates_shadow_dependencies() {
    let tree = graph(json!({
        "": {"name":"root","dependencies":{"slot":"file:packages/lib"}},
        "node_modules/slot": {"link":true,"resolved":"packages/lib"},
        "packages/lib": {"name":"lib","version":"1.0.0","dependencies":{"keep":"1"}}
    }));
    let link = tree.link("node_modules/slot").unwrap();
    let invalid = json!({
        "name":"shadow","dependencies":{"bad":42},
        "peerDependencies":{"invalid":21},"devDependencies":{"skip":1}
    });
    let base = Path::new("project");
    assert!(DetachedNode::new(Some(base), None, invalid.clone()).is_err());
    let mut snapshot = DetachedNode::from_link(base, link, invalid.clone(), false).unwrap();
    assert!(snapshot.node().edges_out.is_empty());
    snapshot.set_package(invalid.clone()).unwrap();
    assert_eq!(snapshot.node().package, invalid);
    assert!(snapshot.node().edges_out.is_empty());
    let target = tree.inventory.get("packages/lib").unwrap();
    assert_eq!(target.edges_out.len(), 1);
    assert_eq!(target.edges_out["keep"].spec, "1");
}

// npm/cli@7acc3775 lib/node.js [_loadDeps] skips devDependencies on
// disconnected targets with a realpath but no canonical path.
#[test]
fn pathless_roots_skip_dev_before_validation_and_normalize_the_manifest() {
    let path = Path::new("project/lib");
    for realpath in [None, Some(path)] {
        let pkg = json!({
            "name":"lib","funding":"https://example.org",
            "dependencies":{"keep":"1"},"devDependencies":{"skip":42}
        });
        let mut node = DetachedNode::new(None, realpath, pkg).unwrap();
        assert_eq!(node.node().package["funding"]["url"], "https://example.org");
        assert_eq!(node.node().package["devDependencies"]["skip"], 42);
        assert_eq!(node.node().edges_out.len(), 1);
        assert!(node.node().edges_out.contains_key("keep"));
        let root = DetachedNode::from_reference(path, node.node()).unwrap();
        assert_eq!(root.node().edges_out.len(), 1);
        assert!(root.node().edges_out.contains_key("keep"));
        let next = json!({"name":"lib","devDependencies":{"tool":"1"}});
        node.set_package(next.clone()).unwrap();
        assert!(node.node().edges_out.is_empty());
        node.change_path(path);
        node.set_package(next).unwrap();
        assert!(node.node().edges_out.contains_key("tool"));
    }
}

// npm/cli@7acc3775 lib/node.js set package and sourceReference branch.
// npm 11.21.3 reuses the replacement object even in the virtual root.
#[test]
fn replacement_and_reference_skip_constructor_normalization() {
    let path = Path::new("project/lib");
    let mut node = DetachedNode::new(Some(path), None, json!({})).unwrap();
    let replacement = json!({
        "name":"two","version":"1.2.3","funding":"https://example.org",
        "scripts":{"bad":21},"overrides":{},"dependencies":{"child":"1"}
    });
    node.set_package(replacement.clone()).unwrap();
    assert_eq!(node.node().name, "lib");
    let root = DetachedNode::from_reference(Path::new("virtual"), node.node()).unwrap();
    for current in [node.node(), root.node()] {
        assert_eq!(current.package, replacement);
        assert_eq!(current.version.as_deref(), Some("1.2.3"));
        assert_eq!(current.edges_out["child"].spec, "1");
    }
}

// npm/cli@7acc3775 lib/node.js constructor vs set package, and test/node.js
// "duplicated dependencies". Optional dedupe runs only on construction.
#[test]
fn constructor_expands_bundles_before_optional_dedupe() {
    let path = Path::new("project/lib");
    let pkg = json!({
        "name":"lib","version":"1.2.3","bundledDependencies":true,
        "dependencies":{"a":"1","b":21},"optionalDependencies":{"b":"2"}
    });
    let mut node = DetachedNode::new(Some(path), None, pkg.clone()).unwrap();
    let data = &node.node().package;
    assert_eq!(data["_id"], "lib@1.2.3");
    assert_eq!(data["bundleDependencies"], json!(["a", "b"]));
    assert_eq!(data["dependencies"], json!({"a":"1"}));
    assert_eq!(node.node().edges_out["b"].spec, "2");
    let error = node.set_package(pkg).unwrap_err();
    assert_eq!(error.message, "must provide string spec");
}
