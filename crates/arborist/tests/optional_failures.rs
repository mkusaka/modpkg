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
        // npm/cli 7acc3775 lib/shrinkwrap.js commit checks the version
        // before discarding an inert entry, including for peer failures.
        let lock = tree.lockfile_v3().unwrap();
        let packages = &lock["packages"];
        assert!(packages.get("node_modules/react").is_none());
        let owner = &packages[format!("node_modules/{consumer}")];
        assert_eq!(owner["version"], "18.2.0");
        assert_eq!(owner["optional"], true);
        assert_eq!(owner["peerDependencies"]["react"], "^18.2.0");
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

// npm/cli 7acc3775 build-ideal-tree.js #pruneFailedOptional and
// shrinkwrap.js commit. npm 11.21.3 reify retains successful resolutions
// even when a required child fails and disables the optional branch.
#[test]
fn failed_optional_branch_preserves_versioned_owner_and_sibling_pins() {
    for shared in [false, true] {
        let mut root = json!({"name":"root","optionalDependencies":{"owner":"1"}});
        if shared {
            root["dependencies"] = json!({"sibling":"1"});
        }
        let tree = Arborist::build_ideal_tree(root, |edge| match edge.name.as_str() {
            "owner" => Ok(json!({
                "name":"owner","version":"1.0.0",
                "resolved":"https://registry.npmjs.org/owner/-/owner-1.0.0.tgz",
                "dependencies":{"missing":"1","sibling":"1"}
            })),
            "sibling" => Ok(json!({
                "name":"sibling","version":"1.0.0",
                "resolved":"https://registry.npmjs.org/sibling/-/sibling-1.0.0.tgz"
            })),
            "missing" => Err(Error::new("ETARGET", "not found")),
            _ => panic!("unexpected request"),
        })
        .unwrap();
        let owner = tree.inventory.get("node_modules/owner").unwrap();
        let sibling = tree.inventory.get("node_modules/sibling").unwrap();
        assert!(owner.inert());
        assert_eq!(sibling.inert(), !shared);
        let lock = tree.lockfile_v3().unwrap();
        let packages = &lock["packages"];
        assert_eq!(packages.as_object().unwrap().len(), 3);
        let owner = &packages["node_modules/owner"];
        let sibling = &packages["node_modules/sibling"];
        assert_eq!(owner["optional"], true);
        assert_eq!(owner["dependencies"]["missing"], "1");
        assert_eq!(sibling["version"], "1.0.0");
        assert_eq!(sibling.get("optional").is_some(), !shared);
    }
}
