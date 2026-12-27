//! npm/cli #3933 from workspaces/arborist/test/arborist/build-ideal-tree.js.
//! Reproduce registry-mocks/content/lukekarrys/workspace-peer-dep-infinite-loop-*.
use modpkg_arborist::{Arborist, Edge, Error, Tree};
use serde_json::{json, Value};
use std::fs;

fn name(suffix: &str) -> String {
    format!("@lukekarrys/workspace-peer-dep-infinite-loop-{suffix}")
}
fn registry(edge: &Edge) -> Result<Value, Error> {
    let suffix = edge.name.rsplit_once('-').unwrap().1;
    let version = match edge.spec.as_str() {
        "1" => "1.0.0",
        "1.0.0 || 2.0.0" => "2.0.0",
        version => version,
    };
    let mut manifest = json!({"name":edge.name,"version":version});
    match suffix {
        "a" | "b" => {
            let mut range = "1.0.0";
            if suffix == "a" {
                manifest["dependencies"] = json!({(name("b")):"1.0.0"});
                range = if version == "2.0.1" {
                    "2.0.0"
                } else {
                    "1.0.0 || 2.0.0"
                };
            }
            manifest["peerDependencies"] = json!({(name("c")):range,(name("d")):range});
        }
        "c" => {}
        "d" => manifest["peerDependencies"] = json!({(name("c")):version}),
        _ => panic!("{edge:?}"),
    }
    Ok(manifest)
}

fn competing(spec: &str, workspace: bool, strict: bool) -> Result<Tree, Error> {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let mut root = json!({"name":"root","version":"1.0.0","dependencies":{(name("a")):spec}});
    if workspace {
        fs::create_dir(path.join("a")).unwrap();
        root["name"] = "a".into();
        fs::write(path.join("a/package.json"), root.to_string()).unwrap();
        root = json!({"name":"workspace","version":"1.0.0","workspaces":["a"]});
    }
    fs::write(path.join("package.json"), root.to_string()).unwrap();
    let arb = Arborist::new(path).with_strict_peer_deps(strict);
    let tree = arb.build_ideal_tree_at(root.clone(), None, &[], registry)?;
    let replay =
        arb.build_ideal_tree_at(root, Some(&tree), &[], |e| panic!("unexpected fetch {e:?}"))?;
    assert_eq!(tree.lockfile_v3().unwrap(), replay.lockfile_v3().unwrap());
    Ok(tree)
}

#[test]
fn overlapping_peer_sets_choose_the_compatible_providers() {
    for workspace in [false, true] {
        for strict in [false, true] {
            let tree = competing("1", workspace, strict).unwrap();
            for suffix in ["a", "b", "c", "d"] {
                let loc = format!("node_modules/{}", name(suffix));
                let node = tree.inventory.get(&loc).unwrap();
                assert_eq!(node.version.as_deref(), Some("1.0.0"));
                assert!(node.edges_out.values().all(|edge| tree.edge_valid(edge)));
            }
            // npm/cli #4270: the intermediate replacement still emits a
            // warning even though the final peer set is compatible.
            assert_eq!(tree.peer_overrides().count(), 1);
            assert_eq!(tree.inventory.iter().len(), if workspace { 7 } else { 5 });
        }
    }
}
