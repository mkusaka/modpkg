//! Ancestor replacement scenarios from Arborist's Node.canDedupe.
use modpkg_arborist::{Arborist, Shrinkwrap, Tree};
use serde_json::json;

fn fixture(range: &str) -> Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"dependencies":{"x":"1","a":"1"}},
        "node_modules/x":{"version":"1.2.0"},
        "node_modules/a":{"version":"1.0.0","dependencies":{"x":range}},
        "node_modules/a/node_modules/x":{"version":"1.5.0","dependencies":{"y":"*","z":"*"}},
        "node_modules/a/node_modules/x/node_modules/y":{"version":"1.0.0"},
        "node_modules/z":{"version":"1.0.0"}
    }}))
    .unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn prefer_dedupe_can_select_a_compatible_older_ancestor() {
    let mut tree = fixture("^1");
    assert_eq!(tree.dedupe().unwrap(), 3);
    assert_eq!(
        tree.inventory.get("node_modules/a").unwrap().edges_out["x"]
            .to
            .as_deref(),
        Some("node_modules/x")
    );
    assert_eq!(tree.dedupe().unwrap(), 0);
    let packages = tree.lockfile_v3().unwrap();
    assert_eq!(packages["packages"].as_object().unwrap().len(), 3);
}

#[test]
fn incompatible_ancestor_keeps_private_copy() {
    let mut tree = fixture("^1.4");
    let initial = tree.lockfile_v3().unwrap();
    assert_eq!(tree.dedupe().unwrap(), 0);
    assert_eq!(tree.lockfile_v3().unwrap(), initial);
}
