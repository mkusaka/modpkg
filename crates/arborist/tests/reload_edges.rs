//! Refresh outgoing and incoming references after inventory positions move.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::json;

#[test]
fn refresh_preserves_self_edges_and_retargets_shifted_scoped_providers() {
    const PARENT: &str = "node_modules/a";
    const NESTED: &str = "node_modules/a/node_modules/@group/b";
    const ROOT: &str = "node_modules/@group/b";
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{
            "":{"name":"root","dependencies":{"a":"*"}},
            "node_modules/a/node_modules/@group/b":{"version":"1.0.0"},
            "node_modules/a":{
                "version":"1.0.0",
                "dependencies":{"@group/b":"*", "a":"*"}
            },
            "node_modules/@group/b":{"version":"2.0.0"}
        }
    }))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    for expected in [Some(NESTED), Some(ROOT), None] {
        tree.reload_edges().unwrap();
        let node = tree.inventory.get(PARENT).unwrap();
        assert_eq!(node.edges_out["a"].to.as_deref(), Some(PARENT));
        assert_eq!(node.edges_out["@group/b"].to.as_deref(), expected);
        let incoming: Vec<_> = node.edges_in.iter().map(|(loc, _)| loc.as_str()).collect();
        assert_eq!(incoming, ["", PARENT]);
        if let Some(target) = expected {
            let provider = tree.inventory.get(target).unwrap();
            assert_eq!(provider.edges_in.len(), 1);
            assert_eq!(provider.edges_in[0].0, PARENT);
            assert_eq!(provider.edges_in[0].1, "@group/b");
            tree.inventory.delete(target).unwrap();
        }
    }
}

#[test]
fn refresh_replaces_and_truncates_incoming_entries_after_removal() {
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,
        "packages":{
            "":{"name":"root","dependencies":{"a":"*","b":"*"}},
            "node_modules/a":{"version":"1.0.0","dependencies":{"x":"*"}},
            "node_modules/b":{"version":"1.0.0","dependencies":{"x":"*"}},
            "node_modules/x":{"version":"1.0.0"}
        }
    }))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    let a = tree.inventory.delete("node_modules/a").unwrap();
    tree.reload_edges().unwrap();
    let provider = tree.inventory.get("node_modules/x").unwrap();
    assert_eq!(provider.edges_in.len(), 1);
    assert_eq!(provider.edges_in[0].0, "node_modules/b");
    assert_eq!(provider.edges_in[0].1, "x");

    tree.inventory.delete("node_modules/b").unwrap();
    tree.reload_edges().unwrap();
    let provider = tree.inventory.get("node_modules/x").unwrap();
    assert!(provider.edges_in.is_empty());

    tree.inventory.add(a);
    tree.reload_edges().unwrap();
    let provider = tree.inventory.get("node_modules/x").unwrap();
    assert_eq!(provider.edges_in.len(), 1);
    assert_eq!(provider.edges_in[0].0, "node_modules/a");
    assert_eq!(provider.edges_in[0].1, "x");
}
