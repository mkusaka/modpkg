//! Root and target identity from npm/cli workspaces/arborist/test/node.js.
//! Rust attaches a node to an owning Tree. A pending node has no independently
//! writable root pointer, so compare the live graph before and after indexing.
use modpkg_arborist::{
    link::{LinkParent, PendingLink},
    node::detached::DetachedNode,
    Arborist, Shrinkwrap, Tree,
};
use serde_json::json;
use std::ptr;

const PROD: &str = "node_modules/prod";
const OLD: &str = "node_modules/meta";
const NEW: &str = "node_modules/prod/node_modules/meta";
const LINK: &str = "node_modules/prod/node_modules/meta/node_modules/metameta";

fn fixture() -> Tree {
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{
            "":{"name":"root","dependencies":{"prod":"1.x"}},
            (PROD):{"version":"1.2.3","dependencies":{"meta":""}},
            (OLD):{"version":"1.2.3","_resolved":"meta","_integrity":"meta"}
        }
    }))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let new_meta = DetachedNode::new(
        None,
        None,
        json!({
            "name":"meta","version":"2.3.4","resolved":"newMeta","integrity":"newMeta",
            "peerDependencies":{"asdf":""},"peerDependenciesMeta":{"asdf":{"optional":true}}
        }),
    )
    .unwrap();
    assert_eq!(new_meta.attach(&mut tree, PROD).unwrap(), NEW);
    tree
}

fn assert_owners(tree: &Tree) {
    let root = tree.root().unwrap();
    let prod = tree.inventory.get(PROD).unwrap();
    let meta = tree.inventory.get(OLD).unwrap();
    let new_meta = tree.inventory.get(NEW).unwrap();
    assert!(ptr::eq(tree.parent_of(OLD).unwrap(), root));
    assert!(ptr::eq(tree.parent_of(NEW).unwrap(), prod));
    assert!(ptr::eq(tree.top_node(PROD, false).unwrap(), root));
    assert!(ptr::eq(tree.top_node(NEW, false).unwrap(), root));
    assert_eq!(prod.edges_out["meta"].to.as_deref(), Some(NEW));
    assert_eq!(meta.version(), "1.2.3");
    assert_eq!(new_meta.version(), "2.3.4");
    assert!(tree.inventory.has(meta));
    assert!(tree.inventory.has(new_meta));
}

// node.js:219. Reindex the child in the inventory shared with its parent.
// A different tree with identical package data is not the owner.
#[test]
fn non_root_parent_keeps_project_identity_on_reindex() {
    let mut tree = fixture();
    let mut other = fixture();
    assert_owners(&tree);
    let foreign = tree.inventory.member(NEW, NEW).unwrap();
    assert!(other.inventory.add_owned(foreign, true).is_err());
    assert_owners(&other);

    let child = tree.inventory.member(NEW, NEW).unwrap();
    tree.inventory.delete(NEW).unwrap();
    tree.reload_edges().unwrap();
    let prod = tree.inventory.get(PROD).unwrap();
    assert_eq!(prod.edges_out["meta"].to.as_deref(), Some(OLD));
    assert!(tree.inventory.add_owned(child, true).unwrap());
    tree.reload_edges().unwrap();
    assert_owners(&tree);
    assert_eq!(tree.inventory.iter().len(), 4);
}

// node.js:236. Attach by path first, before assigning a parent. The pending
// link's temporary package must give way to the original, indexed target.
#[test]
fn path_link_uses_live_target_root_before_parent_assignment() {
    let mut tree = fixture();
    let mut pending = PendingLink::new(
        "metameta",
        OLD,
        json!({
            "name":"metameta","version":"1.2.3",
            "_resolved":"metameta","_integrity":"metameta"
        }),
    )
    .unwrap();
    pending
        .set_target(Some(tree.inventory.get(OLD).unwrap().clone()))
        .unwrap();
    pending.attach(&mut tree, LinkParent::Root(LINK)).unwrap();
    let check = |tree: &Tree| {
        assert_owners(tree);
        let link = tree.link(LINK).unwrap();
        let target = tree.inventory.get(OLD).unwrap();
        assert!(ptr::eq(link.target(), target));
        assert!(ptr::eq(link.package(), &target.package));
        let root = tree.top_node(LINK, false).unwrap();
        assert!(ptr::eq(root, tree.top_node(OLD, false).unwrap()));
        assert!(ptr::eq(root, tree.root().unwrap()));
        let links = tree.links_in(OLD);
        assert_eq!(links.len(), 1);
        assert!(ptr::eq(links[0].node(), link.node()));
        assert_eq!(tree.inventory.iter().len(), 5);
    };
    check(&tree);
    assert_eq!(tree.reparent(LINK, NEW).unwrap(), LINK);
    check(&tree);
}
