//! A package outside an archive's bundle gets its own nested registry copy.
use modpkg_arborist::{Arborist, Edge, Error, InstallStrategy, Node};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn manifest(edge: &Edge, bundled: bool, optional: bool) -> Result<Value, Error> {
    let name = &edge.name;
    let mut p = json!({"name":name,"version":"1.0.0","resolved":format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz")});
    match name.as_str() {
        "outer" => {
            p["dependencies"] = json!({"b":"1","c":"1"});
            if bundled {
                p["bundleDependencies"] = json!(["b"]);
            }
        }
        "c" => {
            p[if optional {
                "optionalDependencies"
            } else {
                "dependencies"
            }] = json!({"b":"1"})
        }
        "b" => {}
        name => panic!("unexpected test package {name}"),
    }
    Ok(p)
}

fn unpack(node: &Node, dest: &Path) -> Result<(), Error> {
    fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
    if node.name == "outer" && node.package["bundleDependencies"].is_array() {
        let b = dest.join("node_modules/b");
        fs::create_dir_all(&b).unwrap();
        fs::write(
            b.join("package.json"),
            r#"{"name":"b","version":"1.0.0","archiveMarker":true}"#,
        )
        .unwrap();
    }
    Ok(())
}

#[test]
fn fresh_nested_consumer_outside_bundle_uses_its_own_registry_node() {
    let path = tempfile::tempdir().unwrap();
    let root = json!({"name":"root","version":"1.0.0","dependencies":{"outer":"1"}});
    for optional in [false, true] {
        for bundled in [false, true] {
            let arb = Arborist::new(path.path()).with_install_strategy(InstallStrategy::Nested);
            let tree = arb
                .build_ideal_tree_with_bundles(
                    root.clone(),
                    None,
                    &[],
                    |e| manifest(e, bundled, optional),
                    unpack,
                )
                .unwrap();
            let parent = tree
                .inventory
                .get("node_modules/outer/node_modules/b")
                .unwrap();
            assert_eq!(parent.package["inBundle"] == true, bundled);
            assert_eq!(parent.package["archiveMarker"] == true, bundled);
            let direct = tree
                .inventory
                .get("node_modules/outer/node_modules/c/node_modules/b");
            if !bundled {
                assert!(direct.is_none(), "normal direct ancestor remains reusable");
                continue;
            }
            assert!(
                direct.is_some(),
                "missing nested b; bundled={bundled} optional={optional}"
            );
            let direct = direct.unwrap();
            assert!(
                direct.package["inBundle"] != true && direct.package["archiveMarker"].is_null()
            );
            assert_eq!(
                direct.package["resolved"],
                "https://registry.npmjs.org/b/-/b-1.0.0.tgz"
            );
        }
    }
}
