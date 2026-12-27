//! npm/cli workspaces/arborist/test/arborist/reify.js:1779 (ISC).
//! Upgrade the installed semver v1 fixture with supplemental registry metadata.
use modpkg_arborist::{Arborist, Edge};
use serde_json::{json, Value};
use std::fs;

#[test]
fn legacy_bins() {
    let snapshots: Value =
        serde_json::from_str(include_str!("fixtures/legacy-bin-locks.json")).unwrap();
    for complete in [true, false] {
        let expected = &snapshots[complete.to_string()];
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(expected["name"].as_str().unwrap());
        let installed = root.join("node_modules/semver");
        fs::create_dir_all(&installed).unwrap();
        let manifest = &expected["packages"][""];
        let entry = &expected["packages"]["node_modules/semver"];
        let legacy = json!({
            "requires":true,"lockfileVersion":1,
            "dependencies":{"semver":{
                "version":"7.3.2","resolved":entry["resolved"],"integrity":entry["integrity"]
            }}
        });
        let pkg = json!({
            "name":"semver","version":"7.3.2","bin":{"semver":"bin/semver.js"},
            "engines":{"node":">=10"}
        });
        fs::write(root.join("package.json"), manifest.to_string()).unwrap();
        fs::write(root.join("package-lock.json"), legacy.to_string()).unwrap();
        fs::write(installed.join("package.json"), pkg.to_string()).unwrap();
        let arb = Arborist::new(&root);
        let previous = arb.load_virtual().unwrap();
        let fetch = |edge: &Edge| {
            assert_eq!(edge.name, "semver");
            Ok(pkg.clone())
        };
        let ideal = arb
            .build_ideal_tree_at(manifest.clone(), Some(&previous), &[], fetch)
            .unwrap();
        let extract = |_: &modpkg_arborist::Node, dir: &std::path::Path| {
            fs::create_dir_all(dir.join("bin")).unwrap();
            fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
            fs::write(dir.join("bin/semver.js"), "#!/usr/bin/env node\n").unwrap();
            Ok(())
        };
        let tree = if complete {
            arb.reify_tree(ideal, Default::default(), extract).unwrap()
        } else {
            arb.reify_incremental(ideal, Default::default(), extract)
                .unwrap()
                .0
        };
        assert_eq!(tree.lockfile_v3().unwrap(), *expected);
        let bins = root.join("node_modules/.bin");
        assert!(bins.join("semver").is_file());
        assert!(installed.join("bin/semver.js").is_file());
    }
}
