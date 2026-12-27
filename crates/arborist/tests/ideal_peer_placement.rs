//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js.
//! Registry fixtures retain the dependency edges involved in each conflict.
use modpkg_arborist::{Arborist, Edge, Error};
use serde_json::{json, Value};
use std::fs;

fn react_registry(edge: &Edge) -> Result<Value, Error> {
    let (version, peer) = match (edge.name.as_str(), edge.spec.as_str()) {
        ("treport", "1.0.2") => {
            return Ok(json!({
                "name":"treport", "version":"1.0.2", "dependencies":{"ink":"^2.6.0"},
                "peerDependencies":{"react":"^16.8.6"}
            }))
        }
        ("ink", "^2.6.0") => {
            return Ok(json!({
                "name":"ink", "version":"2.6.0","dependencies":{"react-reconciler":"^0.24.0"},
                "peerDependencies":{"react":">=16.8.0"}
            }))
        }
        ("react-reconciler", "0.26.0") => ("0.26.0", "^17.0.0"),
        ("react-reconciler", "^0.24.0") => ("0.24.0", "^16.0.0"),
        ("react", range) => {
            let version = ["17.0.1", "16.14.0"]
                .into_iter()
                .find(|v| modpkg_node_semver::satisfies(v, range))
                .unwrap();
            return Ok(json!({"name":"react","version":version}));
        }
        _ => panic!("{edge:?}"),
    };
    Ok(json!({"name":edge.name,"version":version,"peerDependencies":{"react":peer}}))
}

#[test]
fn peer_cannot_be_nested_under_its_consumer() {
    let root = json!({"dependencies":{"treport":"1.0.2","react-reconciler":"0.26.0"}});
    let error = Arborist::build_ideal_tree(root, react_registry).unwrap_err();
    assert_eq!(error.code, "ERESOLVE");
}

fn name(key: &str) -> String {
    format!("@isaacs/testing-peer-dep-conflict-chain-{key}")
}

fn chain(edge: &Edge) -> Result<Value, Error> {
    let key = edge.name.rsplit('-').next().unwrap();
    let major = &edge.spec;
    assert!(matches!(major.as_str(), "1" | "2"));
    let next = match key {
        "override" => {
            return Ok(
                json!({"name":edge.name,"version":"1.0.0","dependencies":{(name("a")):"2",(name("v")):"1"}}),
            )
        }
        "v" | "e" => "a",
        "a" => "b",
        "b" => "c",
        "c" => "d",
        "d" => "e",
        _ => panic!("{edge:?}"),
    };
    Ok(
        json!({"name":edge.name,"version":format!("{major}.0.0"),"peerDependencies":{(name(next)):major}}),
    )
}

#[test]
fn nest_conflicted_peer_set() {
    let root = json!({"dependencies":{(name("override")):"1"}});
    let tree = Arborist::build_ideal_tree(root, chain).unwrap();
    assert_eq!(tree.inventory.iter().len(), 13);
    let prefix = format!("node_modules/{}/", name("override"));
    for (parent, major) in [("", "1.0.0"), (prefix.as_str(), "2.0.0")] {
        for suffix in ["a", "b", "c", "d", "e"] {
            let location = format!("{parent}node_modules/{}", name(suffix));
            assert_eq!(
                tree.inventory.get(&location).unwrap().version.as_deref(),
                Some(major)
            );
        }
    }
    for key in ["override", "v"] {
        assert_eq!(
            tree.inventory
                .get(&format!("node_modules/{}", name(key)))
                .unwrap()
                .version
                .as_deref(),
            Some("1.0.0")
        );
    }
    for (_, node) in tree.inventory.iter() {
        for edge in node.edges_out.values() {
            assert!(tree.edge_valid(edge), "{edge:?}");
        }
    }
}

#[test]
fn failed_update_does_not_keep_resolving() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let missing = "@isaacs/this-does-not-exist-actually";
    let parent = "@isaacs/depends-on-load-failer";
    let mut root = json!({"name":"my-project","version":"1.2.3","dependencies":{(missing):"1.x",(parent):"1.x"}});
    fs::write(dir.path().join("package.json"), root.to_string()).unwrap();
    for pkg in [
        json!({"name":missing,"version":"1.0.0"}),
        json!({"name":parent,"version":"1.0.0","dependencies":{(missing):"1.x"}}),
    ] {
        let path = dir
            .path()
            .join("node_modules")
            .join(pkg["name"].as_str().unwrap());
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    }
    let actual = arb.load_actual().unwrap();
    root["dependencies"][missing] = json!("2.x");
    let mut calls = 0;
    let result = arb.build_ideal_tree_at(root, Some(&actual), &[missing.into()], |edge| {
        calls += 1;
        assert_eq!(calls, 1);
        assert_eq!(edge.name, missing);
        assert_eq!(edge.spec, "2.x");
        Err(Error::new("E404", "not found"))
    });
    assert_eq!(result.unwrap_err().code, "E404");
    assert_eq!(calls, 1);
}
