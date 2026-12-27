//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js:2737.
//! Registry manifests projected from test/fixtures/registry-mocks/content/*.min.json.
use modpkg_arborist::Arborist;
use modpkg_node_semver::satisfies;
use serde_json::{json, Value};

#[test]
fn current_on_dev_dependency_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let root = json!({
        "name":"root-dev-peer-conflict",
        "version":"1.0.0",
        "devDependencies":{"eslint":"^4.19.1","eslint-config-standard":"^11.0.0"}
    });
    let registry: Value =
        serde_json::from_str(include_str!("fixtures/ideal-dev-peer.json")).unwrap();
    let failure = Arborist::new(dir.path())
        .build_ideal_tree_detailed(root, None, &[], |edge| {
            let versions = registry[&edge.name].as_array().unwrap();
            let pkg = versions
                .iter()
                .rev()
                .find(|v| satisfies(v["version"].as_str().unwrap(), &edge.spec))
                .unwrap();
            Ok(pkg.clone())
        })
        .unwrap_err();
    assert_eq!(failure.error.code, "ERESOLVE");
    assert_eq!(
        failure.current.unwrap(),
        json!({
            "name":"eslint",
            "version":"4.19.1",
            "location":"node_modules/eslint",
            "whileInstalling":{
                "name":"root-dev-peer-conflict",
                "version":"1.0.0",
                "path":dir.path()
            }
        })
    );
}
