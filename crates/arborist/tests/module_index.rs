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

// link.js:42,65. Use a common ancestor as the inventory base, keeping
// upward relative locations in the display projection only.
mod link_snapshots {
    use modpkg_arborist::{
        link::{LinkParent, PendingLink},
        node::detached::DetachedNode,
        relpath::relpath,
        Arborist, Node, Shrinkwrap, Tree,
    };
    use serde_json::json;
    use std::{path::Path, ptr};

    const LOCATION: &str = "home/user/some/other/path";
    const TARGET: &str = "home/user/projects/some/kind/of/path";
    const DISPLAY: &str = "../../../../../some/other/path";

    fn tree() -> Tree {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,"packages":{"":{"name":"base"}}
        }))
        .unwrap();
        Arborist::load_from_shrinkwrap(lock, None).unwrap()
    }

    fn defaults(node: &DetachedNode) {
        let flags = node.initial_flags();
        assert!(
            flags.dev && flags.dev_optional && flags.extraneous && flags.optional && flags.peer
        );
        assert!(!node.is_dummy());
        assert_eq!(node.node().name, "path");
        assert!(!node.node().inert());
        assert!(node.node().edges_in.is_empty());
        assert!(node.node().edges_out.is_empty());
        assert!(node.node().errors.is_empty());
        let options = node.options();
        assert!(!options.install_links && !options.is_in_store && !options.legacy_peer_deps);
        assert_eq!(node.node().package_integrity(), None);
        assert_eq!(options.npm_extension_applied, None);
        assert_eq!(options.package_extensions_applied, None);
        assert_eq!(options.patched, None);
        assert!(node.query_context.is_empty());
        assert_eq!(node.source_reference(), None);
    }

    fn link_state(tree: &Tree) {
        let link = tree.link(LOCATION).unwrap();
        let source =
            DetachedNode::from_link(Path::new("/"), link, link.package().clone(), false).unwrap();
        defaults(&source);
        assert_eq!(source.is_store_link(), Some(false));
        let path = source.path().unwrap();
        let real = source.realpath().unwrap();
        assert_eq!(path, Path::new("/home/user/some/other/path"));
        assert_eq!(real, Path::new("/home/user/projects/some/kind/of/path"));
        assert_eq!(relpath(real, path), DISPLAY);
        assert!(tree.links_in(LOCATION).is_empty());
        assert!(!tree
            .inventory
            .iter()
            .any(|(path, _)| path.starts_with(&format!("{LOCATION}/"))));
    }

    #[test]
    fn implicit_target_is_owned() {
        let mut graph = tree();
        let pending = PendingLink::new("path", TARGET, json!({"name":"root"})).unwrap();
        assert_eq!(pending.target().unwrap().location, TARGET);
        pending
            .attach(&mut graph, LinkParent::Root(LOCATION))
            .unwrap();
        link_state(&graph);
        let link = graph.link(LOCATION).unwrap();
        let incoming = graph.links_in(TARGET);
        assert_eq!(incoming.len(), 1);
        assert!(ptr::eq(incoming[0].node(), link.node()));
        assert!(ptr::eq(graph.inventory.get(TARGET).unwrap(), link.target()));
        let real = Path::new("/").join(TARGET);
        let target = DetachedNode::new(Some(&real), None, link.package().clone()).unwrap();
        defaults(&target);
        assert_eq!(target.path(), Some(real.as_path()));
        assert_eq!(target.realpath(), target.path());
        assert_eq!(target.node().resolved_from(&real), None);
        let mut entries = graph
            .inventory
            .iter()
            .filter(|(location, _)| !location.is_empty())
            .map(|(location, _)| relpath(&real, &Path::new("/").join(location)))
            .collect::<Vec<_>>();
        entries.sort();
        assert_eq!(entries, ["", DISPLAY]);
        let tops = graph
            .inventory
            .iter()
            .filter(|(location, n)| !location.is_empty() && n.target.is_none() && n.is_top())
            .map(|(_, n)| n)
            .collect::<Vec<_>>();
        assert_eq!(tops.len(), 1);
        assert!(ptr::eq(tops[0], link.target()));
        assert!(!graph
            .inventory
            .iter()
            .any(|(path, _)| path.starts_with(&format!("{TARGET}/"))));
    }

    #[test]
    fn explicit_target_stays_with_its_existing_root() {
        let mut graph = tree();
        graph
            .inventory
            .add(Node::new(TARGET, json!({"name":"root"})).unwrap());
        let target = graph.inventory.get(TARGET).unwrap();
        let (link, owner) = graph.link_from_target(LOCATION, target).unwrap();
        assert!(ptr::eq(owner, graph.root().unwrap()));
        assert_eq!(link.target.as_deref(), Some(TARGET));
        assert!(graph.inventory.get(LOCATION).is_none());
        assert!(graph.links_in(TARGET).is_empty());
        assert_eq!(graph.inventory.iter().len(), 2);
        graph.inventory.add(link);
        link_state(&graph);
        assert_eq!(graph.inventory.iter().len(), 3);
        assert!(ptr::eq(
            graph.link(LOCATION).unwrap().target(),
            graph.inventory.get(TARGET).unwrap()
        ));
    }
}
