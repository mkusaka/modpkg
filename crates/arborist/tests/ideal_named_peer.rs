//! npm/cli build-ideal-tree.js #queueNamedUpdates and #problemEdges.
//! The only request for host comes from a transitive mandatory peer.
use modpkg_arborist::{Arborist, EdgeType, InstallStrategy, Shrinkwrap, Tree};
use serde_json::{json, Value};

const HOST: &str = "node_modules/host";
const PLUGIN: &str = "node_modules/plugin";

fn packages() -> Value {
    json!({
        "":{"name":"app","dependencies":{"plugin":"1"}},
        (PLUGIN):{"version":"1.0.0","peerDependencies":{"host":"^1.0.0"}},
        (HOST):{"version":"1.0.0","peer":true,"resolved":"https://example.org/host-1.0.0.tgz"}
    })
}

fn locked(packages: Value) -> Tree {
    let lock = Shrinkwrap::from_json(json!({
        "lockfileVersion":3,"requires":true,"packages":packages
    }))
    .unwrap();
    Arborist::load_from_shrinkwrap(lock, None).unwrap()
}

#[test]
fn named_update_refreshes_installed_peer_without_nesting_it() {
    let dir = tempfile::tempdir().unwrap();
    let prior = locked(packages());
    let root = prior.root().unwrap().package.clone();
    for strategy in [
        InstallStrategy::Hoisted,
        InstallStrategy::Shallow,
        InstallStrategy::Nested,
    ] {
        for prefer in [false, true] {
            let arb = Arborist::new(dir.path())
                .with_install_strategy(strategy)
                .with_prefer_dedupe(prefer);
            let unchanged = arb
                .build_ideal_tree_at(root.clone(), Some(&prior), &[], |_| unreachable!())
                .unwrap();
            assert_eq!(unchanged.inventory.get(HOST).unwrap().version(), "1.0.0");

            let mut calls = 0;
            let ideal = arb
                .with_named_update(true)
                .build_ideal_tree_at(root.clone(), Some(&prior), &["host".into()], |edge| {
                    calls += 1;
                    assert_eq!(edge.from, PLUGIN);
                    assert_eq!(edge.kind, EdgeType::Peer);
                    assert_eq!(edge.spec, "^1.0.0");
                    Ok(json!({
                        "name":"host","version":"1.2.3",
                        "resolved":"https://example.org/host-1.2.3.tgz"
                    }))
                })
                .unwrap();
            assert_eq!(calls, 1);
            assert_eq!(ideal.inventory.iter().len(), 3);
            let peer = &ideal.inventory.get(PLUGIN).unwrap().edges_out["host"];
            assert_eq!(peer.to.as_deref(), Some(HOST));
            assert!(ideal.edge_valid(peer));
            let lock = ideal.lockfile_v3().unwrap();
            assert_eq!(lock["packages"][HOST]["version"], "1.2.3");
            assert_eq!(lock["packages"][HOST]["peer"], true);
            assert_eq!(
                lock["packages"][HOST]["resolved"],
                "https://example.org/host-1.2.3.tgz"
            );
        }
    }
}

#[test]
fn named_update_does_not_install_a_missing_optional_peer() {
    let dir = tempfile::tempdir().unwrap();
    let mut data = packages();
    data.as_object_mut().unwrap().shift_remove(HOST);
    data[PLUGIN]["peerDependenciesMeta"] = json!({"host":{"optional":true}});
    let prior = locked(data);
    let ideal = Arborist::new(dir.path())
        .with_named_update(true)
        .build_ideal_tree_at(
            prior.root().unwrap().package.clone(),
            Some(&prior),
            &["host".into()],
            |_| unreachable!(),
        )
        .unwrap();
    assert!(ideal.inventory.get(HOST).is_none());
}

#[test]
fn named_update_respects_a_direct_provider_pin() {
    let dir = tempfile::tempdir().unwrap();
    let mut data = packages();
    data[""]["dependencies"]["host"] = json!("1.0.0");
    let prior = locked(data);
    let ideal = Arborist::new(dir.path())
        .with_named_update(true)
        .build_ideal_tree_at(
            prior.root().unwrap().package.clone(),
            Some(&prior),
            &["host".into()],
            |edge| {
                assert_eq!(edge.from, "");
                assert_eq!(edge.spec, "1.0.0");
                Ok(prior.inventory.get(HOST).unwrap().package.clone())
            },
        )
        .unwrap();
    assert_eq!(ideal.inventory.get(HOST).unwrap().version(), "1.0.0");
}
