//! npm/cli workspaces/arborist/test/arborist/reify.js:1779 (ISC).
//! Upgrade the installed semver v1 fixture with supplemental registry metadata.
use modpkg_arborist::{Arborist, Edge};
use serde_json::Value;
use std::fs;

#[test]
fn legacy_bins() {
    // semver-installed-with-old-package-lock, including the original package
    // identity and origin pins. Registry fetches return these in addition to
    // the fields present in the extracted manifest.
    let input: Value =
        serde_json::from_str(include_str!("fixtures/legacy-bin-input.json")).unwrap();
    let snapshots: Value =
        serde_json::from_str(include_str!("fixtures/legacy-bin-locks.json")).unwrap();
    for complete in [true, false] {
        let expected = &snapshots[complete.to_string()];
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(expected["name"].as_str().unwrap());
        let installed = root.join("node_modules/semver");
        fs::create_dir_all(&installed).unwrap();
        let manifest = &input["manifest"];
        let legacy = &input["lock"];
        let mut pkg = input["registry"].clone();
        for field in ["resolved", "integrity"] {
            pkg.as_object_mut().unwrap().shift_remove(field);
        }
        fs::write(root.join("package.json"), manifest.to_string()).unwrap();
        fs::write(root.join("package-lock.json"), legacy.to_string()).unwrap();
        fs::write(installed.join("package.json"), pkg.to_string()).unwrap();
        let arb = Arborist::new(&root);
        let previous = arb.load_virtual().unwrap();
        let mut fetched = false;
        let fetch = |edge: &Edge| {
            assert_eq!(edge.name, "semver");
            assert_eq!(edge.spec, "7.3.2");
            fetched = true;
            Ok(input["registry"].clone())
        };
        let ideal = arb
            .build_ideal_tree_at(manifest.clone(), Some(&previous), &[], fetch)
            .unwrap();
        assert!(fetched, "v1 upgrade should request registry metadata");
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
