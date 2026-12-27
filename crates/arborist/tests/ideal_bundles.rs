//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js.
//! Recreate testing-bundledeps-empty with a local extraction callback.
use modpkg_arborist::Arborist;
use serde_json::json;
use std::fs;

#[test]
fn complete_tree_with_and_without_save_bundle() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let parent = "@isaacs/testing-bundledeps";
    let a = "@isaacs/testing-bundledeps-a";
    let b = "@isaacs/testing-bundledeps-b";
    let c = "@isaacs/testing-bundledeps-c";
    let resolved =
        "https://registry.npmjs.org/@isaacs/testing-bundledeps/-/testing-bundledeps-1.0.0.tgz";
    for save in [false, true] {
        let mut pkg =
            json!({"name":"testing-bundledeps","version":"1.2.3","dependencies":{(parent):"*"}});
        let mut requests = vec![];
        if save {
            pkg["bundleDependencies"] = json!([parent]);
            requests.push(parent.to_owned());
        }
        let mut extractions = 0;
        let tree = arb
            .build_ideal_tree_with_bundles(
                pkg,
                None,
                &requests,
                |edge| {
                    let mut meta = json!({"name":edge.name,"version":"1.0.0"});
                    match edge.name.as_str() {
                        n if n == parent => {
                            meta["bundleDependencies"] = json!([a]);
                            meta["dependencies"] = json!({(a):"*",(c):"*"});
                            meta["resolved"] = resolved.into();
                            meta["integrity"] = "sha512-test".into();
                        }
                        n if n == c => meta["dependencies"] = json!({(b):"*"}),
                        n if n == b => {}
                        _ => panic!("unexpected fetch {}", edge.name),
                    }
                    Ok(meta)
                },
                |node, path| {
                    extractions += 1;
                    assert_eq!(node.package["resolved"], resolved);
                    assert_eq!(node.package["integrity"], "sha512-test");
                    for (name, pkg) in [
                        (
                            a,
                            json!({"name":a,"version":"1.0.0","dependencies":{(b):"*"}}),
                        ),
                        (b, json!({"name":b,"version":"1.0.0"})),
                    ] {
                        let dir = path.join("node_modules").join(name);
                        fs::create_dir_all(&dir).unwrap();
                        fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
                    }
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(extractions, 1);
        assert_eq!(tree.inventory.iter().count(), 6);
        for name in [parent, b, c] {
            let node = tree.inventory.get(&format!("node_modules/{name}")).unwrap();
            assert_eq!(node.package["inBundle"] == true, save);
            assert!(!tree.is_archive_member(node));
        }
        for name in [a, b] {
            let node = tree
                .inventory
                .get(&format!("node_modules/{parent}/node_modules/{name}"))
                .unwrap();
            assert!(tree.is_archive_member(node));
            assert_eq!(node.package["inBundle"], true);
        }
    }
}
