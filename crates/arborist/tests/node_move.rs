//! Parent, filesystem parent, and top metadata ports from test/node.js.
use modpkg_arborist::{Arborist, Shrinkwrap, Tree};
use serde_json::{json, Value};
use std::ptr;

fn graph(packages: Value) -> Tree {
    let data = json!({"lockfileVersion":2,"packages":packages,"dependencies":{}});
    let lock = Shrinkwrap::from_json(data).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn changing_root() {
    let mut source = graph(json!({
        "":{"name":"root","dependencies":{"a":"","link":"","link2":""}},
        "node_modules/a":{"version":"1.2.3","resolved":"https://example.com/a-1.2.3.tgz",
            "integrity":"sha512-asdfasdfasdf"},
        "node_modules/a/node_modules/b":{"version":"1.2.3"}
    }));
    let mut target = graph(json!({
        "":{"name":"root2","dependencies":{"a":"","link":"","link2":""}}
    }));
    let a = "node_modules/a";
    let b = "node_modules/a/node_modules/b";
    let old = source.root().unwrap();
    assert!(ptr::eq(source.ancestry(a).last().unwrap(), old));
    assert!(ptr::eq(source.ancestry(b).last().unwrap(), old));
    assert_eq!(source.transfer_child(a, &mut target, "").unwrap(), a);
    let new = target.root().unwrap();
    assert!(ptr::eq(target.ancestry(a).last().unwrap(), new));
    assert!(ptr::eq(target.ancestry(b).last().unwrap(), new));
    assert!(source.inventory.get(a).is_none());
    assert!(source.inventory.get(b).is_none());
    assert!(source.root().unwrap().edges_out["a"].missing());
    assert_eq!(new.edges_out["a"].to.as_deref(), Some(a));
    assert_eq!(target.ancestry(b).count(), 3);
    let lock = target.lockfile_v3().unwrap();
    assert_eq!(lock["packages"][a]["integrity"], "sha512-asdfasdfasdf");
    assert_eq!(lock["packages"][b]["version"], "1.2.3");
}

#[test]
fn self_parent_is_noop() {
    let mut tree = graph(json!({"":{"name":"root"}}));
    tree.reparent_fs("", "").unwrap();
    tree.reparent("", "").unwrap();
    assert!(tree.parent_of("").is_none());
    assert!(tree.fs_parent_of("").is_none());
    assert_eq!(tree.inventory.iter().len(), 1);
}

#[test]
fn move_fs_children() {
    let mut tree = graph(json!({
        "":{}, "p1":{}, "p2":{}, "p2/c2":{},
        "node_modules/alias":{"link":true,"resolved":"p2/c2"}
    }));
    let root = tree.root().unwrap();
    assert!(ptr::eq(tree.fs_parent_of("p1").unwrap(), root));
    assert!(ptr::eq(tree.fs_parent_of("p2").unwrap(), root));
    assert_eq!(tree.fs_parent_of("p2/c2").unwrap().location, "p2");
    assert_eq!(tree.reparent_fs("p2", "p1").unwrap(), "p1/p2");
    let child = tree.inventory.get("p1/p2/c2").unwrap();
    let link = tree.link("node_modules/alias").unwrap();
    assert!(ptr::eq(link.target(), child));
    assert!(tree.links_in("p2/c2").is_empty());
    assert_eq!(tree.links_in("p1/p2/c2").len(), 1);
    assert!(tree.inventory.get("p2/c2").is_none());
}

#[test]
fn move_between_linked_tops() {
    // Project-relative targets keep the fixture independent of the host.
    let mut tree = graph(json!({
        "":{"name":"root"},
        "top1":{"name":"top","version":"1.1.1"},
        "top2":{"name":"top","version":"1.1.1"},
        "node_modules/link1":{"link":true,"resolved":"top1"},
        "node_modules/link2":{"link":true,"resolved":"top2"},
        "top1/node_modules/child":{
            "version":"1.2.3","dependencies":{"child2":"2"},
            "resolved":"https://child.com/-/child-1.2.3.tgz",
            "integrity":"sha512-blortzeyblartzeyfartz"
        },
        "top1/node_modules/child/node_modules/child2":{
            "version":"2.3.4","resolved":"https://child.com/-/child-2.3.4.tgz",
            "integrity":"sha512-a childs child is a kidkid"
        }
    }));
    let old = "top1/node_modules/child";
    let old2 = "top1/node_modules/child/node_modules/child2";
    let before = tree.lockfile_v3().unwrap();
    let top = tree.inventory.get("top1").unwrap();
    for loc in [old, old2] {
        assert!(ptr::eq(tree.top_node(loc, false).unwrap(), top));
        assert_eq!(tree.ancestry(loc).last().unwrap().location, "");
    }
    let new = "top2/node_modules/child";
    let new2 = "top2/node_modules/child/node_modules/child2";
    assert_eq!(tree.reparent(old, "node_modules/link2").unwrap(), new);
    let top = tree.inventory.get("top2").unwrap();
    assert!(ptr::eq(tree.parent_of(new).unwrap(), top));
    assert_eq!(tree.parent_of(new2).unwrap().location, new);
    let after = tree.lockfile_v3().unwrap();
    for (from, to) in [(old, new), (old2, new2)] {
        assert!(ptr::eq(tree.top_node(to, false).unwrap(), top));
        assert!(tree.inventory.get(from).is_none());
        assert!(after["packages"].get(from).is_none());
        assert_eq!(before["packages"][from], after["packages"][to]);
    }
    let child = tree.inventory.get(new).unwrap();
    assert_eq!(child.edges_out["child2"].from, new);
    assert_eq!(child.edges_out["child2"].to.as_deref(), Some(new2));
    assert_eq!(tree.reparent(new, "top2").unwrap(), new);
    assert_eq!(tree.lockfile_v3().unwrap(), after);
}

#[test]
fn reject_cycles_collisions_and_external_links() {
    let mut source = graph(json!({
        "":{}, "node_modules/a":{}, "node_modules/a/node_modules/child":{},
        "node_modules/b":{}, "node_modules/b/node_modules/a":{},
        "node_modules/ref":{"link":true,"resolved":"node_modules/a"}
    }));
    let mut target = graph(json!({"":{}}));
    let old = source.lockfile_v3().unwrap();
    let a = "node_modules/a";
    assert!(source.reparent(a, "node_modules/b").is_err());
    assert!(source
        .reparent(a, "node_modules/a/node_modules/child")
        .is_err());
    assert!(source.transfer_child(a, &mut target, "").is_err());
    assert_eq!(target.inventory.iter().len(), 1);
    assert_eq!(source.lockfile_v3().unwrap(), old);
}

#[test]
fn failed_override_propagation_restores_both_graphs() {
    let mut source = graph(json!({
        "":{"dependencies":{"foo":"1"}},
        "node_modules/foo":{"version":"1.0.0","dependencies":{"bar":"1"}}
    }));
    let mut target = graph(json!({
        "":{"dependencies":{"foo":"1"},"overrides":{"bar":"$missing"}}
    }));
    let source_before = source.lockfile_v3().unwrap();
    let target_before = target.lockfile_v3().unwrap();
    let failed = source.transfer_child("node_modules/foo", &mut target, "");
    assert_eq!(failed.unwrap_err().code, "EOVERRIDE");
    assert_eq!(source.lockfile_v3().unwrap(), source_before);
    assert_eq!(target.lockfile_v3().unwrap(), target_before);
    let foo = source.inventory.get("node_modules/foo").unwrap();
    assert_eq!(foo.edges_in.len(), 1);
    assert_eq!(foo.edges_out["bar"].spec, "1");
    assert!(target.root().unwrap().edges_out["foo"].missing());
}
