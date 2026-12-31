//! npm/cli build-ideal-tree.js #9342 and failed optional peer providers.
use modpkg_arborist::{Arborist, Error, ReifyOptions};
use serde_json::json;

#[test]
fn incomplete_optional_manifest_is_inert_and_unsaved() {
    for via_pacote in [false, true] {
        let root = json!({"name":"test-incomplete-manifest","version":"1.0.0","devDependencies":{"esbuild":"^0.27.0"}});
        let tree = Arborist::build_ideal_tree(root, |edge| match edge.name.as_str() {
            "esbuild" => Ok(json!({
                "name":"esbuild","version":"0.27.7",
                "optionalDependencies":{"@esbuild/aix-ppc64":"0.27.7"}
            })),
            "@esbuild/aix-ppc64" if via_pacote => {
                Err(Error::new("EFETCH", "EMANIFESTMISMATCH: missing version"))
            }
            "@esbuild/aix-ppc64" => Ok(json!({
                "name":edge.name,"_id":"@esbuild/aix-ppc64@0.27.7","dependencies":{}
            })),
            _ => panic!("unexpected request"),
        })
        .unwrap();
        let consumer = tree.inventory.get("node_modules/esbuild").unwrap();
        assert_eq!(consumer.version.as_deref(), Some("0.27.7"));
        assert!(!consumer.inert());
        let mut nodes = tree
            .inventory
            .iter()
            .filter(|(_, node)| node.name == "@esbuild/aix-ppc64");
        let (location, failed) = nodes.next().unwrap();
        assert!(nodes.next().is_none());
        assert!(failed.inert());
        assert_eq!(failed.errors[0].code, "EINCOMPLETEMANIFEST");
        let inert = tree.inert(ReifyOptions::default()).unwrap();
        assert_eq!(inert.len(), 1);
        assert!(inert.contains(location));
        let lock = tree.lockfile_v3().unwrap();
        assert!(lock["packages"].get(location).is_none());
        assert_eq!(
            lock["packages"]["node_modules/esbuild"]["optionalDependencies"]["@esbuild/aix-ppc64"],
            "0.27.7"
        );
    }
}

#[test]
fn failed_optional_peer_disables_its_optional_consumer() {
    for reverse in [false, true] {
        let consumer = if reverse { "dom" } else { "react-dom" };
        let root = json!({"optionalDependencies":{"react":"^99.0.0",(consumer):"18.2.0"}});
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("package.json"), root.to_string()).unwrap();
        let arb = Arborist::new(tmp.path());
        let tree = arb
            .build_ideal_tree_at(root, None, &[], |edge| {
                if edge.name == "react" {
                    assert_eq!(edge.spec, "^99.0.0");
                    return Err(Error::new("ETARGET", "no matching version"));
                }
                Ok(json!({
                    "name":consumer,"version":"18.2.0","peerDependencies":{"react":"^18.2.0"}
                }))
            })
            .unwrap();
        assert_eq!(tree.inert(Default::default()).unwrap().len(), 2);
        for name in ["react", consumer] {
            assert!(tree
                .inventory
                .get(&format!("node_modules/{name}"))
                .unwrap()
                .inert());
        }
        assert_eq!(
            tree.lockfile_v3().unwrap()["packages"]
                .as_object()
                .unwrap()
                .len(),
            1
        );
        let actual = arb
            .reify_tree(tree, Default::default(), |_, _| {
                panic!("unexpected extraction")
            })
            .unwrap();
        assert_eq!(actual.inventory.iter().count(), 1);
    }
}

#[test]
fn required_failures_and_mismatched_identities_are_not_optional() {
    let bad = Arborist::build_ideal_tree(json!({"dependencies":{"a":"1"}}), |_| {
        Ok(json!({"name":"a"}))
    })
    .unwrap_err();
    assert_eq!(bad.code, "EINCOMPLETEMANIFEST");
    let bad = Arborist::build_ideal_tree(json!({"optionalDependencies":{"a":"1"}}), |_| {
        Err(Error::new("EFETCH", "EMANIFESTMISMATCH: b@1.0.0"))
    })
    .unwrap_err();
    assert_eq!(bad.code, "EFETCH");
    let bad = Arborist::build_ideal_tree(
        json!({"dependencies":{"app":"1"},"optionalDependencies":{"react":"99"}}),
        |edge| {
            if edge.name == "app" {
                Ok(json!({"name":"app","version":"1.0.0","peerDependencies":{"react":"18"}}))
            } else {
                Err(Error::new("ETARGET", "react missing"))
            }
        },
    )
    .unwrap_err();
    assert_eq!(bad.code, "ETARGET");
}

#[test]
fn only_the_confirmed_uncached_root_optional_packument_is_inert() {
    let root =
        json!({"name":"fixture","version":"1.0.0","optionalDependencies":{"missing":"1.0.0"}});
    let tree = Arborist::build_ideal_tree(root.clone(), |_| {
        Err(Error::uncached_public_packument("offline"))
    })
    .unwrap();
    let n = tree.inventory.get("node_modules/missing").unwrap();
    assert!(n.inert());
    assert_eq!(n.errors[0].code, "ENOTCACHED");
    let lock = tree.lockfile_v3().unwrap();
    assert_eq!(
        lock["packages"][""]["optionalDependencies"],
        root["optionalDependencies"]
    );
    assert!(lock["packages"].get("node_modules/missing").is_none());

    let prior = Arborist::build_ideal_tree(root.clone(), |_| {
        Ok(json!({"name":"missing","version":"1.0.0"}))
    })
    .unwrap();
    let changed = json!({"optionalDependencies":{"missing":"2.0.0"}});
    let err = Arborist::build_ideal_tree_with_lock(changed, Some(&prior), |_| {
        Err(Error::uncached_public_packument("changed pin"))
    })
    .unwrap_err();
    assert_eq!(
        (err.code, err.message.as_str()),
        ("ENOTCACHED", "changed pin")
    );

    for (code, msg) in [
        ("ENOTCACHED", "archive not cached"),
        (
            "EFETCH",
            "ENOTCACHED: registry metadata unavailable offline",
        ),
        ("EINTEGRITY", "archive does not match"),
        ("EFETCH", "Invalid registry URL"),
    ] {
        let err =
            Arborist::build_ideal_tree(root.clone(), |_| Err(Error::new(code, msg))).unwrap_err();
        assert_eq!((err.code, err.message.as_str()), (code, msg));
    }
    for root in [
        json!({"dependencies":{"missing":"1"}}),
        json!({"optionalDependencies":{"missing":"1"},"devDependencies":{"missing":"1"}}),
        json!({"peerDependencies":{"missing":"1"}}),
    ] {
        let err = Arborist::build_ideal_tree(root, |_| {
            Err(Error::uncached_public_packument("mandatory"))
        })
        .unwrap_err();
        assert_eq!(
            (err.code, err.message.as_str()),
            ("ENOTCACHED", "mandatory")
        );
    }
}
