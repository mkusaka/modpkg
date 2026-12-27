//! Frozen CLI replay of the npm/cli old-package-lock-with-bins fixture.
use modpkg_arborist::{Arborist, Error};
use serde_json::{json, Value};
use std::fs;

#[test]
fn only_v1_fetches_supplemental_metadata_and_only_hidden_lock_changes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let arb = Arborist::new(root);
    let package = json!({"name":"old-package-lock-with-bins","version":"1.0.0","dependencies":{"ruy":"^1.0.0"}});
    fs::write(root.join("package.json"), package.to_string()).unwrap();
    let entry = json!({"version":"1.0.0","resolved":"https://registry.npmjs.org/ruy/-/ruy-1.0.0.tgz","integrity":"sha512-fixture"});
    for (version, available) in [(1, true), (1, false), (2, true), (3, true)] {
        let lock = if version == 1 {
            json!({"lockfileVersion":1,"requires":true,"dependencies":{"ruy":entry}})
        } else {
            json!({"lockfileVersion":version,"requires":true,"packages":{"":package,"node_modules/ruy":entry}})
        };
        let public = root.join("package-lock.json");
        fs::write(&public, lock.to_string()).unwrap();
        let mut requests = 0;
        let (tree,reused)=arb.reify_parallel_with_metadata(None, Default::default(),2,|_,dest|{
            // The registry's license differs from the archived manifest.
            // npm ci keeps the registry metadata in the hidden lock.
            fs::write(dest.join("package.json"),r#"{"name":"ruy","version":"1.0.0","bin":{"ruy":"bin.js"},"license":"ISC"}"#).unwrap();
            fs::write(dest.join("bin.js"),"#!/usr/bin/env node\n").unwrap();
            Ok(())
        },|edge|{
            requests+=1;
            assert_eq!(edge.name,"ruy");
            assert_eq!(edge.spec,"1.0.0");
            if !available { return Err(Error::new("ENOTCACHED","offline")); }
            let mut pkg=entry.clone();
            pkg["name"]="ruy".into();
            pkg["license"]="MIT".into();
            pkg["bin"]=json!({"ruy":"./bin.js"});
            Ok(pkg)
        }).unwrap();
        assert_eq!(requests, usize::from(version == 1));
        assert!(!reused);
        assert_eq!(fs::read_to_string(&public).unwrap(), lock.to_string());
        let hidden: Value = serde_json::from_slice(
            &fs::read(root.join("node_modules/.package-lock.json")).unwrap(),
        )
        .unwrap();
        let meta = &hidden["packages"]["node_modules/ruy"];
        assert_eq!(meta["integrity"], entry["integrity"]);
        assert_eq!(meta["resolved"], entry["resolved"]);
        if version == 1 && available {
            assert_eq!(meta["bin"], json!({"ruy":"bin.js"}));
            assert_eq!(meta["license"], "MIT");
            assert_eq!(
                tree.inventory.get("node_modules/ruy").unwrap().package["license"],
                "MIT"
            );
        } else {
            assert!(meta.get("bin").is_none());
            assert!(meta.get("license").is_none());
        }
    }
}
