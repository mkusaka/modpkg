//! npm/cli workspaces/arborist/test/arborist/reify.js, "dev, optional,
//! devOptional flags and omissions" and its nested-install counterpart.
use modpkg_arborist::{EdgeType, Flags, Node, Shrinkwrap};
use serde_json::json;

#[test]
fn lock_metadata_deduplicates_only_regular_names_also_declared_optional() {
    for location in ["", "node_modules/holder"] {
        for all_overlapped in [false, true] {
            let mut package = json!({
                "name":"holder","version":"1.0.0",
                "dependencies":{"shared":"^1","alias":"npm:first@1"},
                "optionalDependencies":{"shared":"^2","alias":"npm:other@3","extra":"1"},
                "peerDependencies":{"plugin":"*"}
            });
            if !all_overlapped {
                package["dependencies"]["keep"] = json!("~4");
            }
            let node = Node::new(location, package.clone()).unwrap();
            let before = node.package.clone();
            let meta = Shrinkwrap::meta_from_node(&node, Flags::default()).unwrap();
            assert_eq!(node.package, before);
            assert_eq!(node.package, package);
            assert_eq!(node.edges_out["shared"].kind, EdgeType::Optional);
            assert_eq!(node.edges_out["shared"].spec, "^2");
            assert_eq!(node.edges_out["alias"].spec, "npm:other@3");
            assert_eq!(
                meta["optionalDependencies"],
                package["optionalDependencies"]
            );
            assert_eq!(meta["peerDependencies"], package["peerDependencies"]);
            if all_overlapped {
                assert!(meta.get("dependencies").is_none());
            } else {
                assert_eq!(meta["dependencies"], json!({"keep":"~4"}));
                assert_eq!(node.edges_out["keep"].kind, EdgeType::Prod);
            }
        }
    }
}
