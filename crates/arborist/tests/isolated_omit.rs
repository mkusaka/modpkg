//! Isolated reifier proxies retain logical dependencies independently of
//! omitted physical packages and owner links.
use modpkg_arborist::{Arborist, Flags, ReifyOptions, Shrinkwrap};
use serde_json::{json, Value};

fn tree(packages: Value) -> modpkg_arborist::Tree {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion": 3, "packages": packages})).unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn omitted_transitive_peer_keeps_the_parent_identity_without_installing_its_subtree() {
    let tree = tree(json!({
        "":{"devDependencies":{"parent":"1.0.0"}},
        "node_modules/parent":{"version":"1.0.0","peerDependencies":{"provider":"1.0.0"}},
        "node_modules/provider":{"version":"1.0.0","dependencies":{"child":"1.0.0"}},
        "node_modules/child":{"version":"1.0.0"}
    }));
    let all = tree
        .isolated_tree(Flags::default(), &Default::default())
        .unwrap();
    assert_eq!(all.packages.len(), 3);
    let omit = Flags {
        peer: true,
        ..Default::default()
    };
    let options = ReifyOptions {
        omit,
        ..Default::default()
    };
    let inert = tree.inert(options).unwrap();
    assert_eq!(inert.len(), 2);
    let plan = tree.isolated_tree(omit, &inert).unwrap();
    let preview = tree.isolated_tree(omit, &Default::default()).unwrap();
    assert_eq!(preview.packages, plan.packages);
    assert_eq!(preview.links, plan.links);
    let parent = "node_modules/parent";
    assert_eq!(plan.links[parent], all.links[parent]);
    assert_eq!(plan.packages.len(), 1);
    assert_eq!(plan.links.len(), 1);
    assert_eq!(plan.packages[&plan.links[parent]], parent);
}

#[test]
fn mixed_optional_and_peer_provider_stays_in_store_without_either_owner_link() {
    let tree = tree(json!({
        "":{"workspaces":["packages/*"],"optionalDependencies":{"shared":"1.0.0"}},
        "packages/member":{"name":"member","version":"1.0.0","peerDependencies":{"shared":"1.0.0"}},
        "node_modules/member":{"link":true,"resolved":"packages/member"},
        "node_modules/shared":{"version":"1.0.0"}
    }));
    let omit = Flags {
        optional: true,
        peer: true,
        ..Default::default()
    };
    let options = ReifyOptions {
        omit,
        ..Default::default()
    };
    let inert = tree.inert(options).unwrap();
    assert!(inert.is_empty());
    let plan = tree.isolated_tree(omit, &inert).unwrap();
    assert_eq!(plan.packages.len(), 1);
    assert_eq!(plan.packages[0], "node_modules/shared");
    assert!(plan.links.is_empty());
}

#[test]
fn omitted_owner_edges_do_not_retain_an_exclusively_dev_package() {
    let tree = tree(json!({
        "":{"devDependencies":{"dev-only":"1.0.0"}},
        "node_modules/dev-only":{"version":"1.0.0"}
    }));
    let omit = Flags {
        dev: true,
        ..Default::default()
    };
    let plan = tree.isolated_tree(omit, &Default::default()).unwrap();
    assert!(plan.packages.is_empty());
    assert!(plan.links.is_empty());
}
