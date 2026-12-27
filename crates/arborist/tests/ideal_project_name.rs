//! npm install --package-lock-only derives the header from the current root
//! even if the original lock came from a differently named directory.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::json;
use std::fs;

#[test]
fn derive_name_from_manifest_or_current_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("current-folder");
    fs::create_dir(&root).unwrap();
    let arb = Arborist::new(&root);
    for version in [1, 2, 3] {
        for header in [None, Some("old-folder")] {
            for old_name in [None, Some("previous")] {
                if version == 1 && old_name.is_some() {
                    continue;
                }
                let mut lock = json!({"lockfileVersion":version,"requires":true});
                if let Some(name) = header {
                    lock["name"] = json!(name);
                }
                if version >= 2 {
                    lock["packages"] = json!({});
                    if let Some(name) = old_name {
                        lock["packages"][""] = json!({"name":name});
                    }
                }
                for name in [None, Some("present")] {
                    let manifest = name.map_or_else(|| json!({}), |name| json!({"name":name}));
                    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
                    let prior = Arborist::load_from_shrinkwrap(
                        Shrinkwrap::from_json(lock.clone()).unwrap(),
                        Some(manifest.clone()),
                    )
                    .unwrap();
                    let tree = arb
                        .build_ideal_tree_at(manifest.clone(), Some(&prior), &[], |_| {
                            panic!("unexpected network")
                        })
                        .unwrap();
                    let serialized = tree.lockfile_v3().unwrap();
                    assert_eq!(
                        serialized["name"],
                        name.unwrap_or("current-folder"),
                        "old lock: {lock}"
                    );
                    assert_eq!(serialized["packages"][""]["name"].as_str(), name);
                    assert_eq!(
                        tree.root().unwrap().package_name(),
                        name.unwrap_or_default()
                    );
                    assert_eq!(
                        fs::read_to_string(root.join("package.json")).unwrap(),
                        manifest.to_string()
                    );
                }
            }
        }
    }
}
