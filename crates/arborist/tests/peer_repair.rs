//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js, #8726.
//! Mutating the graph must recheck optional peers even without a manifest save.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::{json, Value};

fn alpha(version: &str, spec: &str) -> Value {
    json!({"name":"alpha","version":version,"peerDependencies":{"shared":spec},"peerDependenciesMeta":{"shared":{"optional":true}}})
}

#[test]
fn update_requeues_an_already_seen_optional_peer() {
    let root = json!({"name":"test-8726-save-false-update","version":"1.0.0","dependencies":{"alpha":"1.0.0","beta":"1.0.0"}});
    let mut requests = Vec::new();
    let tree = Arborist::new(".")
        .with_save(false)
        .build_ideal_tree_at(root, None, &["alpha".into(), "beta".into()], |edge| {
            Ok(match edge.name.as_str() {
                "alpha" => alpha("1.0.0", "1.0.0"),
                "beta" => {
                    json!({"name":"beta","version":"1.0.0","dependencies":{"shared":"^1.0.0"}})
                }
                "shared" => {
                    requests.push(edge.spec.clone());
                    json!({"name":"shared","version":if edge.spec=="1.0.0"{"1.0.0"}else{"1.1.0"}})
                }
                _ => panic!("unexpected dependency"),
            })
        })
        .unwrap();
    assert_eq!(requests, ["^1.0.0", "1.0.0"]);
    let lock = tree.lockfile_v3().unwrap();
    for name in ["alpha", "beta", "shared"] {
        assert_eq!(
            lock["packages"][format!("node_modules/{name}")]["version"],
            "1.0.0"
        );
    }
}

fn incompatible_peer(update: bool) {
    let mut root =
        json!({"name":"test-peer-optional","version":"1.0.0","dependencies":{"shared":"^2.0.0"}});
    let mut packages = json!({"node_modules/shared":{"version":"2.0.0","resolved":"https://registry.npmjs.org/shared/-/shared-2.0.0.tgz"}});
    if update {
        root["dependencies"]["alpha"] = json!("^1.0.0");
        packages["node_modules/alpha"] = json!({"version":"1.0.0","resolved":"https://registry.npmjs.org/alpha/-/alpha-1.0.0.tgz"});
    }
    packages[""] = root.clone();
    let lock = Arborist::load_from_shrinkwrap(
        Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap(),
        None,
    )
    .unwrap();
    let mut names = vec!["alpha".to_owned()];
    if update {
        names.push("shared".into());
    } else {
        root["dependencies"]["alpha"] = json!("1.0.0");
    }
    let err=Arborist::new(".").with_save(false).build_ideal_tree_at(root,Some(&lock),&names,|edge| {
        Ok(match edge.name.as_str(){
            "alpha"=>alpha(if update{"1.1.0"}else{"1.0.0"},"^1.0.0"),
            "shared"=>json!({"name":"shared","version":if edge.spec=="^1.0.0"{"1.0.0"}else if update{"2.0.1"}else{"2.0.0"}}),
            _=>panic!("unexpected dependency")
        })
    }).unwrap_err();
    assert_eq!(err.code, "ERESOLVE");
}
#[test]
fn update_rejects_incompatible_optional_peer() {
    incompatible_peer(true);
}
#[test]
fn add_rejects_incompatible_optional_peer() {
    incompatible_peer(false);
}

#[test]
fn no_save_resolves_missing_dependency_but_keeps_optional_peer() {
    let root = json!({"name":"test-8726","version":"1.0.0","dependencies":{"alpha":"1.0.0"}});
    let mut consumer = alpha("1.0.0", "1.0.0");
    consumer["dependencies"] = json!({"gamma":"1.0.0"});
    let lock = Arborist::load_from_shrinkwrap(
        Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
            "":root,"node_modules/alpha":consumer,"node_modules/shared":{"version":"1.1.0"}
        }}))
        .unwrap(),
        None,
    )
    .unwrap();
    let mut requests = Vec::new();
    let tree = Arborist::new(".")
        .with_save(false)
        .build_ideal_tree_at(root, Some(&lock), &[], |edge| {
            requests.push(edge.name.clone());
            Ok(json!({"name":edge.name,"version":"1.0.0"}))
        })
        .unwrap();
    assert_eq!(requests, ["gamma"]);
    assert!(tree.inventory.get("node_modules/gamma").is_some());
}
