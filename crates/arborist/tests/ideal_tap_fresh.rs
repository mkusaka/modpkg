//! Focused regression from npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js:204.
//! The fixture retains the tap-react15-collision root and the React subgraph of
//! registry-mocks/content/*.min.json. Unrelated branches are intentionally omitted.
use modpkg_arborist::Arborist;
use serde_json::Value;

#[test]
fn tap_react_collision_without_a_lock() {
    let dir = tempfile::tempdir().unwrap();
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/tap-react-collision.json")).unwrap();
    let packages = fixture["packages"].as_array().unwrap();
    let tree = Arborist::new(dir.path())
        .build_ideal_tree_at(fixture["root"].clone(), None, &[], |edge| {
            // Versions in the fixture are ascending. React 17 satisfies Ink's
            // peer range but must not replace Tap's direct React 16 provider.
            let manifest = packages
                .iter()
                .rev()
                .find(|pkg| {
                    pkg["name"] == edge.name
                        && (edge.spec == "unbundled"
                            || modpkg_node_semver::satisfies(
                                pkg["version"].as_str().unwrap(),
                                &edge.spec,
                            ))
                })
                .unwrap_or_else(|| panic!("unexpected request {edge:?}"));
            Ok(manifest.clone())
        })
        .unwrap();
    assert_eq!(tree.inventory.iter().len(), 8);
    for (path, version) in [
        ("react", "15.7.0"),
        ("tap", "14.10.2-unbundled"),
        ("scheduler", "0.18.0"),
        ("tap/node_modules/react", "16.14.0"),
        ("tap/node_modules/ink", "2.7.1"),
        ("tap/node_modules/react-reconciler", "0.24.0"),
        ("tap/node_modules/treport", "1.0.2"),
    ] {
        let location = format!("node_modules/{path}");
        let node = tree.inventory.get(&location).unwrap();
        assert_eq!(node.version(), version, "{path}");
        for edge in node.edges_out.values() {
            if edge.name == "@types/react" {
                assert!(edge.optional() && edge.to.is_none());
            } else {
                assert!(tree.edge_valid(edge), "{edge:?}");
            }
            if edge.name == "react" {
                let provider = "node_modules/tap/node_modules/react";
                assert_eq!(edge.to.as_deref(), Some(provider), "{path}");
            }
        }
    }
}
