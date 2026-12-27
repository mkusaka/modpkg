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

#[test]
fn independently_hydrate_multiple_locked_bundles_before_walking_children() {
    let tmp = tempfile::tempdir().unwrap();
    let arb = Arborist::new(tmp.path());
    let pkg = json!({"dependencies":{"a":"1","b":"1"}});
    let mut lock = json!({"lockfileVersion":3,"packages":{"":pkg}});
    for name in ["a", "b"] {
        lock["packages"][format!("node_modules/{name}")] = json!({
            "version":"1.0.0","resolved":format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz"),"integrity":"sha512-test","dependencies":{"child":"1"},"bundleDependencies":["child"]
        });
    }
    let tree =
        Arborist::load_from_shrinkwrap(modpkg_arborist::Shrinkwrap::from_json(lock).unwrap(), None)
            .unwrap();
    for extra in [false, true] {
        let mut extracted = vec![];
        let built = arb.build_ideal_tree_with_bundles(
            pkg.clone(),
            Some(&tree),
            &[],
            |edge| panic!("unexpected registry fetch {}", edge.name),
            |source, path| {
                extracted.push(source.name.clone());
                for name in ["child", "unrelated"] {
                    if !extra && name == "unrelated" {
                        continue;
                    }
                    let dir = path.join("node_modules").join(name);
                    fs::create_dir_all(&dir).unwrap();
                    fs::write(
                        dir.join("package.json"),
                        json!({"name":name,"version":"1.0.0"}).to_string(),
                    )
                    .unwrap();
                }
                Ok(())
            },
        );
        if extra {
            assert_eq!(built.unwrap_err().code, "EINVALIDBUNDLE");
            assert_eq!(extracted, ["a"]);
        } else {
            let built = built.unwrap();
            assert_eq!(extracted, ["a", "b"]);
            assert_eq!(built.inventory.iter().count(), 5);
        }
    }
}

fn root_bundle_fixture(path: &std::path::Path) {
    let a = "@isaacs/testing-bundledeps-a";
    let b = "@isaacs/testing-bundledeps-b";
    let c = "@isaacs/testing-bundledeps-c";
    let pkg = json!({"name":"@isaacs/testing-bundledeps","version":"1.0.0","dependencies":{(a):"*",(c):"*"},"bundleDependencies":[a],"files":["lib/foo"]});
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    let fetch = |edge: &modpkg_arborist::Edge| {
        let mut manifest = json!({"name":edge.name,"version":"1.0.0"});
        if edge.name == a || edge.name == c {
            manifest["dependencies"] = json!({(b):"*"});
        }
        Ok(manifest)
    };
    let arb = Arborist::new(path);
    let locked = arb
        .build_ideal_tree_at(pkg.clone(), None, &[], fetch)
        .unwrap();
    let check = |tree: &modpkg_arborist::Tree, names: &[&str]| {
        for name in [a, b, c] {
            let location = format!("node_modules/{name}");
            let Some(node) = tree.inventory.get(&location) else {
                assert_eq!(name, a);
                assert!(!names.contains(&a));
                continue;
            };
            assert_eq!(
                node.package["inBundle"] == true,
                names.contains(&name),
                "{name}"
            );
            assert!(!tree.is_archive_member(node));
        }
    };
    check(&locked, &[a, b]);
    let mut add = pkg.clone();
    add["bundleDependencies"] = json!([a, c]);
    let tree = arb
        .build_ideal_tree_at(add, Some(&locked), &[c.into()], fetch)
        .unwrap();
    check(&tree, &[a, b, c]);
    let mut rm = pkg;
    rm["dependencies"] = json!({(c):"*"});
    rm.as_object_mut()
        .unwrap()
        .shift_remove("bundleDependencies");
    let tree = arb
        .with_removal(a)
        .build_ideal_tree_at(rm, Some(&locked), &[], fetch)
        .unwrap();
    assert_eq!(tree.inventory.iter().count(), 3);
    check(&tree, &[]);
}

#[test]
fn root_bundles_participate_in_ideal_tree() {
    let tmp = tempfile::tempdir().unwrap();
    root_bundle_fixture(tmp.path());
}

#[cfg(unix)]
#[test]
fn symlinked_root_bundles_participate_in_ideal_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("testing-bundledeps-2");
    let link = tmp.path().join("testing-bundledeps-link");
    fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    root_bundle_fixture(&link);
}

// Reduced from npm/cli 7acc37758c66bd6c7fb04d80e21b61c2e886a71a.
// @npmcli/arborist is a member of the root's bundle list, but the
// dependency edge to @npmcli/query originates at a separate filesystem top.
#[test]
fn root_bundle_does_not_cross_workspace_links_on_lock_replay() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = json!({"name":"npm","version":"12.2.3","workspaces":["workspaces/*"],"dependencies":{"@npmcli/arborist":"1","abbrev":"1"},"bundleDependencies":["@npmcli/arborist","abbrev"]});
    let member =
        json!({"name":"@npmcli/arborist","version":"1.0.0","dependencies":{"@npmcli/query":"5"}});
    let lock = json!({"name":"npm","version":"12.2.3","lockfileVersion":3,"requires":true,"packages":{
        "":manifest,
        "node_modules/@npmcli/arborist":{"resolved":"workspaces/arborist","link":true},
        "node_modules/@npmcli/query":{"version":"5.0.0","dependencies":{"postcss-selector-parser":"^7.0.0"}},
        "node_modules/abbrev":{"version":"1.0.0","inBundle":true},
        "node_modules/postcss-selector-parser":{"version":"7.0.0"},
        "workspaces/arborist":member
    }});
    fs::create_dir_all(root.join("workspaces/arborist")).unwrap();
    fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    fs::write(
        root.join("workspaces/arborist/package.json"),
        member.to_string(),
    )
    .unwrap();
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let arb = Arborist::new(root);
    let loaded = arb.load_virtual_for_install().unwrap();
    let tree = arb
        .build_ideal_tree_at(manifest, Some(&loaded), &[], |edge| {
            panic!("unexpected fetch {}", edge.name)
        })
        .unwrap();
    assert_eq!(tree.lockfile_v3().unwrap(), lock);
}
