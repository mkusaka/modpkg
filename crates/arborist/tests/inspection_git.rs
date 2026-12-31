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

#[test]
fn listing_integrity_side_map_does_not_change_graph_provenance() {
    use serde_json::json;
    use std::{collections::HashMap, fs};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("node_modules/dep")).unwrap();
    let manifest = json!({"name":"app","version":"1.0.0","dependencies":{"dep":"1.0.0"}});
    let live = json!({"name":"dep","version":"1.0.0","integrity":null});
    let pin = "sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==";
    for version in [2, 3] {
        let row = json!({"version":"1.0.0",
            "resolved":"https://registry.npmjs.org/dep/-/dep-1.0.0.tgz","integrity":pin});
        let mut lock = json!({"name":"app","version":"1.0.0","lockfileVersion":version,
            "requires":true,"packages":{"":manifest,"node_modules/dep":row}});
        if version == 2 {
            // Mirror the modern packages plus legacy compatibility table
            // present in the pinned lowdb v2 public lock.
            lock["dependencies"] = json!({"dep":row});
        }
        fs::write(root.join("package.json"), manifest.to_string()).unwrap();
        fs::write(root.join("node_modules/dep/package.json"), live.to_string()).unwrap();
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        let arb = modpkg_arborist::Arborist::new(root);
        let previous = arb.inspect_actual(false).unwrap().0;
        let mut originals = HashMap::new();
        let (actual, _, _) = arb.inspect_actual_listing(&mut originals).unwrap();
        assert_eq!(originals.len(), 1);
        assert_eq!(
            originals.get("node_modules/dep"),
            Some(&Some(serde_json::Value::Null))
        );
        let a = actual.inventory.get("node_modules/dep").unwrap();
        let b = previous.inventory.get("node_modules/dep").unwrap();
        assert_eq!(a.package, b.package);
        assert_eq!(a.package["integrity"], pin);
        assert_eq!(
            a.package["resolved"],
            lock["packages"]["node_modules/dep"]["resolved"]
        );
        assert_eq!(
            fs::read_to_string(root.join("node_modules/dep/package.json")).unwrap(),
            live.to_string()
        );
        assert_eq!(
            fs::read_to_string(root.join("package-lock.json")).unwrap(),
            lock.to_string()
        );
    }
}

#[test]
fn listing_integrity_side_map_keeps_legacy_alias_and_local_paths_out_of_scope() {
    use serde_json::json;
    use std::{collections::HashMap, fs};
    for (state, version) in [
        ("v1", 1),
        ("headerless", 1),
        ("alias", 2),
        ("alias", 3),
        ("local", 2),
        ("local", 3),
        ("malformed-uri", 2),
        ("malformed-uri", 3),
        ("malformed-sri", 2),
        ("malformed-sri", 3),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let slot = if state == "alias" { "alias" } else { "dep" };
        let location = format!("node_modules/{slot}");
        fs::create_dir_all(root.join(&location)).unwrap();
        let request = if state == "alias" {
            "npm:dep@1.0.0"
        } else {
            "1.0.0"
        };
        let manifest = json!({"name":"app","version":"1.0.0","dependencies":{(slot):request}});
        let live = json!({"name":"dep","version":"1.0.0","integrity":null});
        let mut row = json!({"version":"1.0.0",
            "resolved":"https://registry.npmjs.org/dep/-/dep-1.0.0.tgz",
            "integrity":"sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=="});
        match state {
            "alias" => row["name"] = json!("dep"),
            "local" => row["resolved"] = json!("file:dep.tgz"),
            "malformed-uri" => {
                row["resolved"] = json!("https://registry.npmjs.org/dep/-/dep-1.0.0.tgz?q=fixture")
            }
            "malformed-sri" => row["integrity"] = json!("invalid-sri"),
            "v1" | "headerless" => {}
            _ => unreachable!(),
        }
        let mut lock = json!({"name":"app","version":"1.0.0","lockfileVersion":version,
            "requires":true});
        if version == 1 {
            lock["dependencies"] = json!({(slot):row});
            if state == "headerless" {
                lock.as_object_mut()
                    .unwrap()
                    .shift_remove("lockfileVersion");
            }
        } else {
            lock["packages"] = json!({"":manifest,(location.clone()):row});
            if version == 2 {
                lock["dependencies"] = json!({(slot):row});
            }
        }
        fs::write(root.join("package.json"), manifest.to_string()).unwrap();
        fs::write(root.join(&location).join("package.json"), live.to_string()).unwrap();
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        let arb = modpkg_arborist::Arborist::new(root);
        let previous = arb.inspect_actual(false).unwrap().0;
        let mut originals = HashMap::new();
        let (actual, _, _) = arb.inspect_actual_listing(&mut originals).unwrap();
        assert!(originals.is_empty(), "{state}: {originals:?}");
        let a = actual.inventory.get(&location).unwrap();
        let b = previous.inventory.get(&location).unwrap();
        assert_eq!(a.package, b.package, "{state}");
        if version != 1 {
            assert_eq!(
                a.package["integrity"], lock["packages"][&location]["integrity"],
                "{state}"
            );
        }
        assert_eq!(
            fs::read_to_string(root.join(&location).join("package.json")).unwrap(),
            live.to_string(),
            "{state}"
        );
        assert_eq!(
            fs::read_to_string(root.join("package-lock.json")).unwrap(),
            lock.to_string(),
            "{state}"
        );
    }
}
