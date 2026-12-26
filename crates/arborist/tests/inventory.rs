// Partial translation of "basic operations" in workspaces/arborist/test/inventory.js.
use modpkg_arborist::{Inventory, Node};
use serde_json::json;

#[test]
fn basic_operations() {
    let mut i = Inventory::default();
    assert_eq!(Inventory::PRIMARY_KEY, "location");
    assert_eq!(
        Inventory::INDEXES,
        ["name", "license", "funding", "realpath", "packageName"]
    );
    i.add(Node::new("x", json!({"licence":"MIT","funding":"foo"})).unwrap());
    let mut y = Node::new(
        "y",
        json!({"licenses":[{"type":"ISC"}],"funding":{"url":"foo"}}),
    )
    .unwrap();
    y.name = "x".to_owned();
    i.add(y);
    i.add(Node::new("z", json!({"license":{"type":"MIT"},"funding":"bar"})).unwrap());
    i.add(Node::new("a", json!({})).unwrap());
    let locations = |key, value| {
        i.query(key, value)
            .map(|n| n.location.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(locations("license", Some("MIT")), ["x", "z"]);
    assert!(locations("license", Some("blerg")).is_empty());
    assert_eq!(locations("name", Some("x")), ["x", "y"]);
    assert_eq!(locations("funding", Some("foo")), ["x", "y"]);
    assert_eq!(locations("license", None), ["a"]);
    let mut licenses: Vec<_> = i.values("license").collect();
    licenses.sort();
    assert_eq!(licenses, [None, Some("ISC"), Some("MIT")]);
    let mut funding: Vec<_> = i.values("funding").collect();
    funding.sort();
    assert_eq!(funding, [None, Some("bar"), Some("foo")]);
    let mut replacement = Node::new("x", json!({"licences":[{"type":"ABC"}]})).unwrap();
    replacement.name = "a".to_owned();
    i.add(replacement);
    assert_eq!(i.get("x").unwrap().name, "a");
    assert_eq!(i.query("license", Some("ABC")).count(), 1);
    assert_eq!(i.query("license", Some("MIT")).count(), 1);
    i.delete("y");
    assert!(i.get("y").is_none());
    assert_eq!(i.query("name", Some("x")).count(), 0);
    i.add(Node::new("f", json!({"license":"MIT","funding":null})).unwrap());
    i.add(Node::new("l", json!({"license":null})).unwrap());
    i.add(Node::new("n", json!({"name":"n"})).unwrap());
    assert_eq!(
        i.query("packageName", Some("n")).next().unwrap().location,
        "n"
    );
}
