//! Filesystem parent and link movement from npm/cli workspaces/arborist/test/node.js:438.
//! This subset only exercises the in-project graph, without external targets.
use modpkg_arborist::{Arborist, EdgeType, Shrinkwrap, Tree};
use serde_json::json;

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
