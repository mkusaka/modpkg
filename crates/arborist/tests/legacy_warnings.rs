//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js legacy locks.
use modpkg_arborist::{Arborist, Error};
use serde_json::{json, Value};
use std::{cell::RefCell, fs};

const NOTICE:&str="\nThe package-lock.json file was created with an old version of npm,\nso supplemental metadata must be fetched from the registry.\n\nThis is a one-time fix-up, please be patient...\n";
thread_local! {
    static WARNINGS:RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
}
fn track(heading: &str, message: &str, code: Option<&str>) {
    WARNINGS.with_borrow_mut(|list| list.push(json!([heading, message, code])));
}
fn warnings() -> Vec<Value> {
    WARNINGS.take()
}

fn linked(root_name: &str, name: &str, target: &str, version: &str, request: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = json!({"name":root_name,"version":"1.0.0","dependencies":{(name):request}});
    let lock = json!({"name":root_name,"version":"1.0.0","lockfileVersion":1,"requires":true,
        "dependencies":{(name):{"version":format!("file:{target}")}}});
    fs::create_dir(dir.join(target)).unwrap();
    fs::write(
        dir.join(target).join("package.json"),
        json!({"name":name,"version":version}).to_string(),
    )
    .unwrap();
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
    let arb = Arborist::new(dir).with_legacy_warnings(None, track);
    let prior = arb.load_virtual().unwrap();
    let tree = arb
        .build_ideal_tree_at(root, Some(&prior), &[], |_| {
            panic!("no registry requests for local links")
        })
        .unwrap();
    assert_eq!(warnings(), vec![json!(["old lockfile", NOTICE, null])]);
    let location = format!("node_modules/{name}");
    assert_eq!(tree.inventory.iter().len(), 3);
    let link = tree.inventory.get(&location).unwrap();
    assert_eq!(link.target.as_deref(), Some(target));
    assert_eq!(link.version.as_deref(), Some(version));
    let pkg = tree.inventory.get(target).unwrap();
    assert_eq!(pkg.package_name(), name);
    assert_eq!(pkg.version.as_deref(), Some(version));
    let edge = &tree.root().unwrap().edges_out[name];
    assert!(tree.edge_valid(edge));
    assert_eq!(edge.to.as_ref(), Some(&location));
}

#[test]
fn linked_node_skips_registry() {
    linked(
        "old-lock-with-link",
        "link-dep",
        "link-dep",
        "1.0.0",
        "file:./link-dep",
    );
}
#[test]
fn complete_link_with_different_name() {
    linked(
        "@isaacs/testing-link-dep",
        "linked-dep",
        "target",
        "1.2.3",
        "file:target",
    );
}

#[test]
fn write_back_v1_skips_old_notice() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = json!({"dependencies":{"once":"^1.4.0"}});
    let lock = json!({"requires":true,"lockfileVersion":1,"dependencies":{
        "once":{"version":"1.4.0","resolved":"https://registry.npmjs.org/once/-/once-1.4.0.tgz","integrity":"sha1-WDsap3WWHUsROsF9nFC6753Xa9E=","requires":{"wrappy":"1"}},
        "wrappy":{"version":"1.0.2","resolved":"https://registry.npmjs.org/wrappy/-/wrappy-1.0.2.tgz","integrity":"sha1-tSQ9jz7BqjXxNkYFvA0QNuMKtp8="}
    }});
    fs::write(dir.join("package.json"), root.to_string()).unwrap();
    fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
    let arb = Arborist::new(dir).with_legacy_warnings(Some(1), track);
    let prior = arb.load_virtual().unwrap();
    let mut queried = vec![];
    let tree = arb
        .build_ideal_tree_at(root, Some(&prior), &[], |edge| {
            let mut doc = lock["dependencies"][&edge.name].clone();
            assert_eq!(edge.spec, doc["version"]);
            doc["name"] = json!(edge.name);
            queried.push(edge.name.clone());
            Ok(doc)
        })
        .unwrap();
    queried.sort();
    assert_eq!(queried, ["once", "wrappy"]);
    assert!(warnings().is_empty());
    let output = tree.lockfile_with_version(Some(1)).unwrap();
    assert_eq!(output["dependencies"], lock["dependencies"]);
    assert_eq!(
        tree.inventory.get("node_modules/once").unwrap().edges_out["wrappy"]
            .to
            .as_deref(),
        Some("node_modules/wrappy")
    );
}

#[test]
fn missing_registry_metadata_keeps_ancient_pin_and_redacts_error() {
    let dir = tempfile::tempdir().unwrap();
    let name = "@isaacs/this-does-not-exist-at-all";
    let url="https://registry.npmjs.org/@isaacs%2fthis-does-not-exist-at-all/-/this-does-not-exist-at-all-1.2.3.tgz";
    let root = json!({"name":"ancient-lockfile-invalid","dependencies":{(name):"1"}});
    let lock = json!({"name":"ancient-lockfile-invalid","lockfileVersion":1,"dependencies":{(name):{"version":url,"integrity":"sha1-notActuallyTheSha="}}});
    fs::write(dir.path().join("package.json"), root.to_string()).unwrap();
    fs::write(dir.path().join("package-lock.json"), lock.to_string()).unwrap();
    for target in [None, Some(1)] {
        let arb = Arborist::new(dir.path()).with_legacy_warnings(target, track);
        let prior = arb.load_virtual().unwrap();
        let tree = arb
            .build_ideal_tree_at(root.clone(), Some(&prior), &[], |edge| {
                assert_eq!(edge.name, name);
                assert_eq!(edge.spec, "1.2.3");
                Err(Error::new("E404", "GET private registry request details"))
            })
            .unwrap();
        assert_eq!(
            warnings(),
            vec![
                json!(["ancient lockfile", NOTICE, null]),
                json!([
                    "ancient lockfile",
                    format!("Could not fetch metadata for {name}@1.2.3"),
                    "E404"
                ])
            ]
        );
        let pin = &tree.lockfile_v3().unwrap()["packages"][format!("node_modules/{name}")];
        assert_eq!(pin["version"], "1.2.3");
        assert_eq!(pin["resolved"], url);
        assert_eq!(pin["integrity"], "sha1-notActuallyTheSha=");
    }
}
