//! Module assertions in npm/cli workspaces/arborist/test/{arborist/index,link}.js.
use modpkg_arborist::{link::PendingLink, Arborist, ReifyOptions};
use serde_json::json;
use std::{fs, path::Path};

#[test]
fn constructor_paths_and_tree_operations() {
    assert_eq!(Arborist::default().path, std::env::current_dir().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("some/kind/of/path");
    fs::create_dir_all(&path).unwrap();
    let arb = Arborist::new(&path);
    assert_eq!(arb.path, path);
    assert_eq!(
        std::any::type_name::<Arborist>().rsplit("::").next(),
        Some("Arborist")
    );

    let manifest = json!({"name":"root","version":"1.0.0"});
    let lock = json!({"lockfileVersion":3,"packages":{"":manifest}});
    fs::write(path.join("package.json"), manifest.to_string()).unwrap();
    fs::write(path.join("package-lock.json"), lock.to_string()).unwrap();
    let tree = arb.load_virtual().unwrap();
    let ideal = arb
        .build_ideal_tree_at(manifest, Some(&tree), &[], |_| unreachable!())
        .unwrap();
    let installed = arb
        .reify_tree(ideal, ReifyOptions::default(), |_, _| unreachable!())
        .unwrap();
    assert_eq!(installed.root().unwrap().package["name"], "root");
    assert_eq!(
        arb.load_actual().unwrap().root().unwrap().package["name"],
        "root"
    );
}

#[test]
fn reject_unknown_save_type() {
    let error = Arborist::from_options(".", &json!({"saveType":"something"})).unwrap_err();
    assert_eq!(error.message, "Invalid saveType something");
    for kind in ["prod", "dev", "optional", "peer", "peerOptional", ""] {
        Arborist::from_options(".", &json!({"saveType":kind})).unwrap();
    }
}

#[test]
fn link_requires_realpath_and_resolves_against_current_path() {
    let error = PendingLink::new("x", "", json!({})).unwrap_err();
    assert_eq!(error.message, "must provide realpath for Link node");
    let link = PendingLink::new("z", "x/z/y/a/b/c", json!({})).unwrap();
    assert_eq!(
        link.resolved_at(Some(Path::new("x/y/z"))).as_deref(),
        Some("file:../z/y/a/b/c")
    );
    assert_eq!(link.resolved_at(None), None);
    assert_eq!(
        link.resolved_at(Some(Path::new("x/z/y/a/b/d"))).as_deref(),
        Some("file:c")
    );
}

// link.js:43-48. Links cannot own children. npm discards assignments to
// its children map, while Rust routes both edits through the live tree.
#[test]
fn link_cannot_acquire_physical_children() {
    use modpkg_arborist::{link::LinkParent, Shrinkwrap, Tree};
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"packages":{"":{"name":"root"}}
    }))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let path = "home/user/some/other/path";
    let realpath = "home/user/projects/some/kind/of/path";
    PendingLink::new("path", realpath, json!({"name":"root"}))
        .unwrap()
        .attach(&mut tree, LinkParent::Root(path))
        .unwrap();
    let check = |graph: &Tree| {
        let link = graph.link(path).unwrap();
        assert_eq!(link.node().target.as_deref(), Some(realpath));
        assert_eq!(link.target().location, realpath);
        assert!(!graph
            .inventory
            .iter()
            .any(|(_, node)| node.in_node_modules() == Some(path)));
    };
    check(&tree);
    for name in ["one", "three", "asdf"] {
        let pending =
            PendingLink::new(name, &format!("packages/{name}"), json!({"name":name})).unwrap();
        let error = pending
            .attach(&mut tree, LinkParent::Parent(path))
            .unwrap_err();
        assert_eq!(error.code, "EMISSINGTARGET");
        check(&tree);
    }
}
