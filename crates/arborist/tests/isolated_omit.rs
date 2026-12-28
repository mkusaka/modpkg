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

#[test]
fn optional_packages_under_local_file_targets_do_not_share_the_project_omit_policy() {
    use modpkg_arborist::audit_report::AuditReport;

    let tree = tree(json!({
        "":{"name":"app","workspaces":["packages/*"],
            "dependencies":{"local":"file:local"},"optionalDependencies":{"project-tool":"1"}},
        "node_modules/project-tool":{"version":"1.0.0","optional":true},
        "node_modules/local":{"link":true,"resolved":"local"},
        "local":{"name":"local","version":"1.0.0","optionalDependencies":{"local-tool":"1"}},
        "local/node_modules/local-tool":{"version":"1.0.0","optional":true},
        "node_modules/member":{"link":true,"resolved":"packages/member"},
        "packages/member":{"name":"member","version":"1.0.0","optionalDependencies":{"member-tool":"1"}},
        "packages/member/node_modules/member-tool":{"version":"1.0.0","optional":true}
    }));
    let omit = Flags {
        optional: true,
        ..Default::default()
    };
    let inert = tree
        .inert(ReifyOptions {
            omit,
            ..Default::default()
        })
        .unwrap();
    let local = "local/node_modules/local-tool";
    assert!(!inert.contains(local));
    assert!(inert.contains("node_modules/project-tool"));
    assert!(inert.contains("packages/member/node_modules/member-tool"));
    let plan = tree.isolated_tree(omit, &inert).unwrap();
    let preview = tree.isolated_tree(omit, &Default::default()).unwrap();
    assert_eq!(preview.packages, plan.packages);
    assert_eq!(preview.links, plan.links);
    assert_eq!(plan.packages.len(), 1);
    assert_eq!(plan.packages[&plan.links[local]], local);

    // AuditReport.shouldAudit uses the same node-level omission policy.
    let omitted = ["optional".to_string()];
    let report = AuditReport::new(&tree, &omitted);
    assert_eq!(
        serde_json::to_value(report.prepare_bulk_data()).unwrap(),
        json!({"local-tool":["1.0.0"]})
    );
}
