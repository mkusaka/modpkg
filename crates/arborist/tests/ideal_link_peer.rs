//! Adapted from npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js:2870.
//! Keep v2 inside the project; external paths remain unsupported. The registry
//! manifests are from test/fixtures/registry-mocks/content/isaacs/*.min.json.
use modpkg_arborist::{Arborist, Flags};
use serde_json::{json, Value};
use std::fs;

const PREFIX: &str = "@isaacs/testing-peer-dep-conflict-chain-";

#[test]
fn linked_peer_satisfies_cycle_before_and_after_install() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let target = root.join("v2");
    fs::create_dir(&target).unwrap();
    let name = format!("{PREFIX}v");
    let link = root.join("node_modules").join(&name);
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    let local = json!({"name":name,"version":"2.0.0"});
    fs::write(target.join("package.json"), local.to_string()).unwrap();
    let manifest = json!({
        "name":"main","version":"1.0.0",
        "dependencies":{(name.clone()):"file:v2",(format!("{PREFIX}a")):"1"}
    });
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    let registry: Value =
        serde_json::from_str(include_str!("fixtures/ideal-link-peer.json")).unwrap();
    let add = [format!("{PREFIX}vv@2")];
    for installed in [false, true] {
        if installed {
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target, &link).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_dir(&target, &link).unwrap();
        }
        let tree = Arborist::new(root)
            .build_ideal_tree_from_disk(&add, |edge| {
                assert_ne!(edge.name, name, "the local peer must not be fetched");
                Ok(registry[&edge.name].clone())
            })
            .unwrap();
        assert_eq!(tree.inventory.iter().len(), 9);
        let flags = tree.calc_dep_flags(Flags::default());
        for suffix in ["a", "b", "c", "d", "e", "v", "vv"] {
            let location = format!("node_modules/{PREFIX}{suffix}");
            let node = tree.inventory.get(&location).unwrap();
            let expected = if suffix.starts_with('v') {
                "2.0.0"
            } else {
                "1.0.0"
            };
            assert_eq!(node.version(), expected);
            let peer_only = matches!(suffix, "b" | "c" | "d" | "e");
            assert_eq!(flags[location.as_str()].peer, peer_only);
            if suffix == "v" {
                assert_eq!(node.name, name);
                assert_eq!(node.target.as_deref(), Some("v2"));
                assert_eq!(node.edges_in.len(), 2);
                continue;
            }
            let peers = &registry[&node.name]["peerDependencies"];
            assert_eq!(node.edges_out.len(), 1);
            for peer in node.edges_out.values() {
                assert!(peer.peer() && tree.edge_valid(peer));
                assert_eq!(peers[&peer.name], peer.spec);
                assert_eq!(peer.to, Some(format!("node_modules/{}", peer.name)));
            }
        }
        let provider = tree.inventory.get("v2").unwrap();
        assert_eq!(provider.location, "v2");
        assert_eq!(provider.package_name(), name);
        assert_eq!(tree.root().unwrap().edges_out.len(), 3);
        assert_eq!(link.is_symlink(), installed);
    }
}
