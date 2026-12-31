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

#[test]
fn optional_save_request_is_owner_specific_and_not_reloaded_by_ci() {
    use modpkg_arborist::Arborist;
    let root = json!({"name":"host","version":"1.0.0","workspaces":["packages/*"],
                      "dependencies":{"abbrev":"*","later":"1"},"optionalDependencies":{"abbrev":"^1.1.1","later":"1"}});
    let member = json!({"name":"member","version":"1.0.0",
                        "dependencies":{"abbrev":"*"},"optionalDependencies":{"abbrev":"^1.1.1"}});
    let input = json!({"name":"host","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{
        "":root,"packages/member":member,"node_modules/member":{"resolved":"packages/member","link":true},
        "node_modules/abbrev":{"version":"1.1.1"},"node_modules/later":{"version":"1.0.0"}
    }});
    let load = || {
        Arborist::load_from_shrinkwrap(
            Shrinkwrap::from_json(input.clone()).unwrap(),
            Some(root.clone()),
        )
        .unwrap()
    };
    let first = load();
    for owner in ["", "packages/member"] {
        assert!(first.lockfile().unwrap()["packages"][owner]
            .get("dependencies")
            .is_none());
    }
    let mut active = load();
    for owner in ["", "packages/member", "node_modules/abbrev"] {
        active.record_optional_save_request(owner.to_string(), "abbrev".to_string());
    }
    let public = active.lockfile().unwrap();
    let hidden = active.hidden_lockfile().unwrap();
    for owner in ["", "packages/member"] {
        assert_eq!(
            public["packages"][owner]["dependencies"],
            json!({"abbrev":"*"})
        );
    }
    assert!(hidden["packages"].get("").is_none());
    assert_eq!(
        hidden["packages"]["packages/member"]["dependencies"],
        json!({"abbrev":"*"})
    );
    assert!(hidden["packages"]["node_modules/abbrev"]
        .get("dependencies")
        .is_none());
    assert!(
        load().hidden_lockfile().unwrap()["packages"]["packages/member"]
            .get("dependencies")
            .is_none()
    );
}
