//! npm/cli workspaces/arborist/test/arborist/{reify,build-ideal-tree}.js.
//! Stand-in manifests avoid registry access while testing locked identity.
use modpkg_arborist::{Arborist, Error, Shrinkwrap};
use serde_json::{json, Value};
use std::fs;

fn project() -> (tempfile::TempDir, Arborist, Value) {
    let dir = tempfile::tempdir().unwrap();
    let root = json!({"name":"old-package-lock-with-bins","version":"1.0.0","dependencies":{"ruy":"^1.0.0"}});
    fs::write(dir.path().join("package.json"), root.to_string()).unwrap();
    fs::write(dir.path().join("package-lock.json"),json!({
        "name":"old-package-lock-with-bins","version":"1.0.0","lockfileVersion":1,"requires":true,
        "dependencies":{"ruy":{"version":"1.0.0","integrity":"sha512-original","resolved":"https://registry.npmjs.org/ruy/-/ruy-1.0.0.tgz"}}
    }).to_string()).unwrap();
    let arb = Arborist::new(dir.path());
    (dir, arb, root)
}

fn supplemental() -> Value {
    json!({"name":"ruy","version":"1.0.0","integrity":"sha512-original","resolved":"https://registry.npmjs.org/ruy/-/ruy-1.0.0.tgz",
        "bin":{"ruy":"./bin.js"},"funding":"https://example.org","license":"ISC","engines":{"node":">=12"}})
}

#[test]
fn reify_from_old_package_lock_with_bins() {
    let (dir, arb, root) = project();
    let old = arb.load_virtual().unwrap();
    let tree = arb
        .build_ideal_tree_at(root, Some(&old), &[], |request| {
            assert_eq!(request.name, "ruy");
            assert_eq!(request.spec, "1.0.0");
            Ok(supplemental())
        })
        .unwrap();
    let upgraded = tree.lockfile().unwrap();
    let pkg = &upgraded["packages"]["node_modules/ruy"];
    assert_eq!(pkg["bin"], json!({"ruy":"bin.js"}));
    assert_eq!(pkg["funding"], json!({"url":"https://example.org"}));
    assert_eq!(pkg["engines"], json!({"node":">=12"}));
    assert_eq!(tree.inventory.query("license", Some("ISC")).count(), 1);
    assert_eq!(upgraded["lockfileVersion"], 3);
    arb.reify_tree(tree, Default::default(), |_, dest| {
        fs::write(dest.join("package.json"), supplemental().to_string()).unwrap();
        fs::write(dest.join("bin.js"), "#!/usr/bin/env node\n").unwrap();
        Ok(())
    })
    .unwrap();
    let bin = dir.path().join("node_modules/.bin/ruy");
    #[cfg(unix)]
    assert!(bin.is_symlink());
    #[cfg(windows)]
    assert!(bin.with_extension("cmd").is_file());
    let hidden: Value = serde_json::from_slice(
        &fs::read(dir.path().join("node_modules/.package-lock.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(hidden["packages"]["node_modules/ruy"], *pkg);
}

#[test]
fn failed_or_mismatched_supplement_does_not_change_a_usable_pin() {
    let (_dir, arb, root) = project();
    let old = arb.load_virtual().unwrap();
    for field in ["name", "version", "integrity", "offline"] {
        let tree = arb
            .build_ideal_tree_at(root.clone(), Some(&old), &[], |_| {
                if field == "offline" {
                    return Err(Error::new("ENOTCACHED", "offline"));
                }
                let mut pkg = supplemental();
                pkg[field] = "other".into();
                Ok(pkg)
            })
            .unwrap();
        assert_eq!(tree.lockfile().unwrap(), old.lockfile().unwrap(), "{field}");
    }
    let other = Arborist::load_from_shrinkwrap(
        Shrinkwrap::from_json(old.lockfile_v3().unwrap()).unwrap(),
        None,
    )
    .unwrap();
    arb.build_ideal_tree_at(root, Some(&other), &[], |_| panic!("no re-fetch for v3"))
        .unwrap();
}

#[test]
fn pinned_alias_is_inflated_by_original_registry_name() {
    let root = json!({"dependencies":{"tool":"npm:ruy@1"}});
    let lock=Shrinkwrap::from_json(json!({"lockfileVersion":1,
        "dependencies":{"tool":{"version":"npm:ruy@1.0.0","resolved":"https://registry.npmjs.org/ruy/-/ruy-1.0.0.tgz","integrity":"sha512-original"}}
    })).unwrap();
    let old = Arborist::load_from_shrinkwrap(lock, Some(root.clone())).unwrap();
    let tree = Arborist::build_ideal_tree_with_lock(root, Some(&old), |request| {
        assert_eq!(request.spec, "npm:ruy@1.0.0");
        Ok(supplemental())
    })
    .unwrap();
    let lock = tree.lockfile().unwrap();
    assert_eq!(lock["packages"]["node_modules/tool"]["name"], "ruy");
    assert_eq!(
        lock["packages"]["node_modules/tool"]["bin"]["ruy"],
        "bin.js"
    );
}

#[test]
fn local_manifest_metadata_keeps_the_file_source() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let root = json!({"name":"app","dependencies":{"ruy":"file:ruy-1.0.0.tgz"}});
    fs::write(dir.path().join("ruy-1.0.0.tgz"), "fixture").unwrap();
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":1,"dependencies":{
        "ruy":{"version":"file:ruy-1.0.0.tgz","integrity":"sha512-original"}
    }}))
    .unwrap();
    let old = Arborist::load_from_shrinkwrap(lock, Some(root.clone())).unwrap();
    let tree = arb
        .build_ideal_tree_at(root, Some(&old), &[], |edge| {
            assert_eq!(edge.spec, "file:ruy-1.0.0.tgz");
            let mut pkg = supplemental();
            pkg["resolved"] = edge.spec.clone().into();
            Ok(pkg)
        })
        .unwrap();
    let lock = tree.lockfile().unwrap();
    assert_eq!(
        lock["packages"]["node_modules/ruy"]["resolved"],
        "file:ruy-1.0.0.tgz"
    );
    assert_eq!(lock["packages"]["node_modules/ruy"]["bin"]["ruy"], "bin.js");
}
