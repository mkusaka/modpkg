//! npm/cli workspaces/arborist/test/inventory.js, external root checks.
use modpkg_arborist::{Inventory, Node};
use serde_json::json;

fn graph(path: &str) -> Inventory {
    let mut inventory = Inventory::with_root_path(path);
    inventory.add(Node::new("", json!({"name":"root"})).unwrap());
    inventory
}

fn external() -> Inventory {
    let mut source = graph("otherroot");
    source.add(Node::new("adsf", json!({"license":"MIT"})).unwrap());
    source
}

#[test]
fn reject_external_node_in_debug_mode() {
    let mut inventory = graph("rootpath");
    let other = external().member("adsf", "nodepath").unwrap();
    let error = inventory.add_owned(other, true).unwrap_err();
    assert_eq!(
        error.metadata(),
        json!({
            "message":"adding external node to inventory",
            "root":"rootpath",
            "node":"nodepath",
            "nodeRoot":"otherroot"
        })
    );
    assert!(inventory.get("adsf").is_none());
    assert_eq!(inventory.query("license", Some("MIT")).count(), 0);
}

#[test]
fn ignore_external_node_outside_debug_mode() {
    let mut inventory = graph("rootpath");
    let source = external();
    let other = source.member("adsf", "nodepath").unwrap();
    assert!(!inventory.add_owned(other, false).unwrap());
    assert!(!inventory.has(source.get("adsf").unwrap()));
    assert_eq!(inventory.iter().len(), 1);
}

#[test]
fn owners_compare_by_identity_before_replacing_or_matching_nodes() {
    let mut inventory = graph("otherroot");
    let source = external();
    let root = source.member("", "otherroot").unwrap();
    assert!(inventory.add_owned(root, true).is_err());
    let original = Node::new("adsf", json!({"license":"ISC"})).unwrap();
    inventory.add(original.clone());
    for debug in [false, true] {
        let other = source.member("adsf", "nodepath").unwrap();
        let result = inventory.add_owned(other, debug);
        assert_eq!(result.is_err(), debug);
        assert!(inventory.has(&original));
        assert_eq!(inventory.query("license", Some("ISC")).count(), 1);
        assert_eq!(inventory.query("license", Some("MIT")).count(), 0);
    }
}

#[test]
fn adopted_root_accepts_its_members_until_replaced() {
    let source = external();
    let mut copy = Inventory::default();
    let root = source.member("", "otherroot").unwrap();
    assert!(copy.add_owned(root, true).unwrap());
    let child = source.member("adsf", "nodepath").unwrap();
    assert!(copy.add_owned(child, true).unwrap());
    assert_eq!(copy.query("license", Some("MIT")).count(), 1);
    let saved = copy.member("adsf", "nodepath").unwrap();
    copy.delete("adsf").unwrap();
    assert!(copy.add_owned(saved, true).unwrap());
    let stale = copy.member("adsf", "nodepath").unwrap();
    copy.delete("adsf").unwrap();
    let old = copy.delete("").unwrap();
    copy.add(old);
    assert!(!copy.add_owned(stale, false).unwrap());
    assert!(copy.get("adsf").is_none());
    assert!(source.get("adsf").is_some());
}
