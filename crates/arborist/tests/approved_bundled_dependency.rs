//! npm/cli workspaces/arborist/test/arborist/rebuild.js:1583 (ISC).
use modpkg_arborist::{Arborist, Error, Node, ReifyOptions};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn write(dir: &Path, pkg: &Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
}

fn package(name: &str) -> Value {
    match name {
        "carrier" => json!({
            "name":"carrier","version":"1.0.0",
            "dependencies":{"trusted":"1.0.0","other":"1.0.0"},
            "bundleDependencies":["other"]
        }),
        "trusted" => json!({
            "name":"trusted","version":"1.0.0",
            "scripts":{"install":"echo genuine-install >> ran"}
        }),
        "other" => json!({"name":"other","version":"1.0.0"}),
        _ => panic!("unexpected package {name}"),
    }
}

fn extract(node: &Node, dest: &Path) -> Result<(), Error> {
    write(dest, &package(&node.name));
    if node.name == "carrier" {
        write(&dest.join("node_modules/other"), &package("other"));
        let mut copy = package("trusted");
        copy["scripts"]["install"] = "echo carrier-install >> ran".into();
        write(&dest.join("node_modules/trusted"), &copy);
    }
    Ok(())
}

#[test]
fn approved_registry_dependency_replaces_carrier_copy() {
    for strict_allow_scripts in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let project = json!({
            "name":"project","version":"1.0.0","dependencies":{"carrier":"1.0.0"}
        });
        write(root, &project);
        let arb = Arborist::new(root).with_script_policy(json!({"trusted":true}));
        let tree = arb
            .build_ideal_tree_with_bundles(
                project,
                None,
                &[],
                |edge| {
                    let mut pkg = package(&edge.name);
                    let name = &edge.name;
                    let url = format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz");
                    pkg["resolved"] = url.into();
                    pkg["integrity"] = "sha1-2jmj7l5rSw0yVb/vlWAYkK/YBwk=".into();
                    Ok(pkg)
                },
                extract,
            )
            .unwrap();
        let location = "node_modules/carrier/node_modules/trusted";
        assert!(!tree.is_archive_member(tree.inventory.get(location).unwrap()));
        let lock = tree.lockfile().unwrap();
        assert!(lock["packages"][location]["integrity"].is_string());
        assert_ne!(lock["packages"][location]["inBundle"], true);
        fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
        let options = || ReifyOptions {
            strict_allow_scripts,
            ..Default::default()
        };
        arb.reify_tree(tree, options(), extract).unwrap();
        let installed = root.join(location);
        let bytes = fs::read(installed.join("package.json")).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap(),
            package("trusted")
        );
        let marker = installed.join("ran");
        if marker.exists() {
            assert_eq!(
                fs::read_to_string(&marker).unwrap().trim(),
                "genuine-install"
            );
            fs::remove_file(&marker).unwrap();
        }
        let report = arb.rebuild(options(), &[]).unwrap();
        assert_eq!(report.scripts_run.len(), 1);
        assert_eq!(report.scripts_run[0].0, location);
        assert_eq!(report.scripts_run[0].1, "install");
        assert_eq!(
            fs::read_to_string(&marker).unwrap().trim(),
            "genuine-install"
        );
    }
}
