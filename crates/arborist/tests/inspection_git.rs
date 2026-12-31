use modpkg_arborist::Arborist;
use serde_json::{json, Value};
use std::fs;

const PIN: &str = "a9ee72ebc8fe3975f1b0c7aeb3a8f2a806a432eb";
const REQUEST: &str = "github:isaacs/abbrev-js";

#[test]
fn display_verified_github_shorthand_without_changing_installer_provenance() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let leaf = path.join("node_modules/ghshort");
    fs::create_dir_all(&leaf).unwrap();
    let manifest = json!({"name":"root","version":"1.0.0","dependencies":{"ghshort":REQUEST}});
    fs::write(path.join("package.json"), manifest.to_string()).unwrap();
    let installed = json!({"name":"abbrev","version":"1.1.1","_from":REQUEST,
        "_resolved":format!("{REQUEST}#{PIN}")});
    fs::write(leaf.join("package.json"), installed.to_string()).unwrap();
    let arb = Arborist::new(path);
    for (label, lock, expected) in [
        ("no lock", Value::Null, None),
        (
            "v1",
            json!({"name":"root","version":"1.0.0","lockfileVersion":1,"requires":true,
            "dependencies":{"ghshort":{"version":format!("{REQUEST}#{PIN}"),"from":REQUEST}}}),
            Some(format!(
                "git+ssh://git@github.com/isaacs/abbrev-js.git#{PIN}"
            )),
        ),
        (
            "v3",
            json!({"name":"root","version":"1.0.0","lockfileVersion":3,
            "packages":{"":manifest,"node_modules/ghshort":{"name":"abbrev","version":"1.1.1",
            "resolved":format!("git+https://github.com/isaacs/abbrev-js.git#{PIN}")}}}),
            Some(format!("git+https://github.com/isaacs/abbrev-js.git#{PIN}")),
        ),
        (
            "stale commit",
            json!({"lockfileVersion":1,"dependencies":{"ghshort":{
            "version":format!("{REQUEST}#{}","1".repeat(40)),"from":REQUEST}}}),
            None,
        ),
    ] {
        let lockfile = path.join("package-lock.json");
        if !lock.is_null() {
            fs::write(&lockfile, lock.to_string()).unwrap();
        }
        for force in [false, true] {
            let (tree, _, missing_public) = arb.inspect_actual(force).unwrap();
            assert_eq!(missing_public, lock.is_null(), "{label}, force={force}");
            let edge = &tree.root().unwrap().edges_out["ghshort"];
            let node = tree.inventory.get("node_modules/ghshort").unwrap();
            assert_eq!(
                missing_public && node.uncorroborated_github_shorthand(edge),
                lock.is_null(),
                "Suppress raw shorthand only when no lock was found: {label}"
            );
            assert_eq!(
                node.package["resolved"].as_str(),
                expected.as_deref(),
                "{label}, force={force}"
            );
            assert_eq!(
                tree.edge_valid(edge),
                expected.is_some(),
                "{label}, force={force}"
            );
            assert!(node
                .inspection_manifest(path, false)
                .unwrap()
                .get("resolved")
                .is_none());
        }
        for tree in [arb.load_actual().unwrap(), arb.load_actual_force().unwrap()] {
            assert!(
                tree.inventory.get("node_modules/ghshort").unwrap().package["resolved"].is_null()
            );
        }
        assert_eq!(
            fs::read_to_string(leaf.join("package.json")).unwrap(),
            installed.to_string()
        );
        if lock.is_null() {
            assert!(!lockfile.exists())
        } else {
            assert_eq!(fs::read_to_string(lockfile).unwrap(), lock.to_string())
        }
    }
}
