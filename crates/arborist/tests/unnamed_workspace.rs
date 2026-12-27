//! Node.shouldOmit when a workspace's manifest lacks an explicit name.
//! Reduced from github/codeql-action at 43823006c2d6e078f030f23b810e689de02a1268.
use modpkg_arborist::{Arborist, Flags, ReifyOptions};
use serde_json::json;
use std::fs;

#[test]
fn nested_dev_only_under_an_unnamed_top_survives_omit_dev() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("pr-checks")).unwrap();
    let pkg =
        json!({"name":"codeql","workspaces":["pr-checks"],"devDependencies":{"@types/node":"20"}});
    let ws = json!({"devDependencies":{"@types/node":"24"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let lock = json!({"lockfileVersion":3,"packages":{
        "":pkg,"pr-checks":ws,
        "node_modules/pr-checks":{"resolved":"pr-checks","link":true},
        "node_modules/@types/node":{"version":"20.0.0","dev":true,"resolved":"https://example.org/node-20.tgz","integrity":"sha512-node20"},
        "pr-checks/node_modules/@types/node":{"version":"24.19.0","dev":true,"resolved":"https://example.org/node-24.tgz","integrity":"sha512-node24","dependencies":{"undici-types":"7"}},
        "pr-checks/node_modules/undici-types":{"version":"7.24.6","dev":true,"resolved":"https://example.org/types.tgz","integrity":"sha512-types"}
    }});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let options = ReifyOptions {
        omit: Flags {
            dev: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let arb = Arborist::new(root);
    for named in [false, true] {
        let mut workspace = ws.clone();
        if named {
            workspace["name"] = "pr-checks".into();
        }
        fs::write(root.join("pr-checks/package.json"), workspace.to_string()).unwrap();
        let tree = arb.frozen_tree_with_options(options).unwrap();
        let inert = tree.inert(options).unwrap();
        assert!(inert.contains("node_modules/@types/node"));
        for loc in [
            "pr-checks/node_modules/@types/node",
            "pr-checks/node_modules/undici-types",
        ] {
            assert_eq!(inert.contains(loc), named);
        }
        #[cfg(unix)]
        {
            arb.reify_with_options(options, |node, dest| {
                fs::write(dest.join("package.json"), node.package.to_string()).unwrap();
                Ok(())
            })
            .unwrap();
            let hidden: serde_json::Value = serde_json::from_slice(
                &fs::read(root.join("node_modules/.package-lock.json")).unwrap(),
            )
            .unwrap();
            for loc in [
                "pr-checks/node_modules/@types/node",
                "pr-checks/node_modules/undici-types",
            ] {
                assert_eq!(root.join(loc).is_dir(), !named);
                assert_eq!(hidden["packages"].get(loc).is_some(), !named);
            }
        }
    }
}
