//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js:2561.
//! The webpack peer group is projected from registry-mocks/content/*.min.json.
//! Unrelated transitive dependencies are intentionally omitted.
use modpkg_arborist::{Arborist, Error, Tree};
use modpkg_node_semver::satisfies;
use serde_json::{json, Value};

fn plan(shared_plugin: bool) -> Result<Tree, Error> {
    let registry: Value =
        serde_json::from_str(include_str!("fixtures/ideal-peer-replacement.json")).unwrap();
    let mut root = json!({"dependencies":{
        "@pmmmwh/react-refresh-webpack-plugin":"^0.4.3",
        "webpack-dev-server":"^3.11.0"
    }});
    if shared_plugin {
        root["dependencies"]["terser-webpack-plugin"] = "^5.0.3".into();
    }
    let dir = tempfile::tempdir().unwrap();
    let mut requests = Vec::new();
    let arb = Arborist::new(dir.path()).with_strict_peer_deps(shared_plugin);
    let tree = arb.build_ideal_tree_at(root, None, &[], |edge| {
        let candidates = registry[&edge.name].as_array().unwrap();
        let pkg = candidates
            .iter()
            .rev()
            .find(|p| satisfies(p["version"].as_str().unwrap(), &edge.spec))
            .unwrap();
        if edge.name == "terser-webpack-plugin" {
            requests.push(pkg["version"].as_str().unwrap().to_owned());
        }
        Ok(pkg.clone())
    })?;
    assert_eq!(requests, ["5.0.3", "1.4.5"]);
    Ok(tree)
}

#[test]
fn replace_private_plugin_with_its_provider() {
    let tree = plan(false).unwrap();
    assert_eq!(tree.inventory.iter().len(), 7);
    for (name, version) in [
        ("@pmmmwh/react-refresh-webpack-plugin", "0.4.3"),
        ("webpack-dev-server", "3.11.0"),
        ("webpack-dev-middleware", "3.7.2"),
        ("react-refresh", "0.9.0"),
        ("webpack", "4.44.2"),
        ("terser-webpack-plugin", "1.4.5"),
    ] {
        let location = format!("node_modules/{name}");
        let node = tree.inventory.get(&location).unwrap();
        assert_eq!(node.version(), version, "{name}");
        for edge in node.edges_out.values() {
            assert!(tree.edge_valid(edge), "{edge:?}");
        }
    }
}

#[test]
fn incompatible_direct_plugin_cannot_be_retired() {
    assert_eq!(plan(true).unwrap_err().code, "ERESOLVE");
}
