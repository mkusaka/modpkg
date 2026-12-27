//! npm/cli workspaces/arborist/test/arborist/build-ideal-tree.js.
//! Keep project-internal link placement independent of registry and external
//! directory installation. Registry fixtures include only the relevant edges.
use modpkg_arborist::{Arborist, Tree};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn manifest(root: &Path, path: &str, pkg: &Value) {
    let path = root.join(path);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
}

fn link(tree: &Tree, name: &str, target: &str) {
    let node = tree.inventory.get(&format!("node_modules/{name}")).unwrap();
    assert_eq!(node.target.as_deref(), Some(target));
    assert!(tree.inventory.get(target).is_some());
}

#[test]
fn update_simple_workspaces() {
    let dir = tempfile::tempdir().unwrap();
    let files: Value =
        serde_json::from_str(include_str!("fixtures/ideal-workspaces.json")).unwrap();
    for (path, pkg) in files["simple"].as_object().unwrap() {
        manifest(
            dir.path(),
            Path::new(path).parent().unwrap().to_str().unwrap(),
            pkg,
        );
    }
    let root = &files["simple"]["package.json"];
    let arb = Arborist::new(dir.path());
    let current = arb
        .build_ideal_tree_at(root.clone(), None, &[], |e| panic!("{e:?}"))
        .unwrap();
    let updated = arb
        .build_ideal_tree_at(
            root.clone(),
            Some(&current),
            &["a".into(), "b".into()],
            |e| panic!("{e:?}"),
        )
        .unwrap();
    link(&updated, "a", "a");
    link(&updated, "b", "b");
    assert_eq!(updated.inventory.iter().len(), 5);
    assert_eq!(
        updated.lockfile_v3().unwrap(),
        current.lockfile_v3().unwrap()
    );
}

#[test]
fn incompatible_workspace_peer_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let root =
        json!({"name":"workspaces-peer-ranges","version":"1.0.0","workspaces":["./packages/*"]});
    manifest(dir.path(), "", &root);
    for (name, range) in [("a", "^1.0.0"), ("b", "^2.0.0")] {
        manifest(
            dir.path(),
            &format!("packages/{name}"),
            &json!({"name":name,"version":"1.0.0","peerDependencies":{"@ruyadorno/dep-bar":range}}),
        );
    }
    let result = Arborist::new(dir.path()).build_ideal_tree_at(root, None, &[], |edge| {
        assert_eq!(edge.name, "@ruyadorno/dep-bar");
        Ok(json!({"name":edge.name,"version":edge.spec.trim_start_matches('^')}))
    });
    assert_eq!(result.unwrap_err().code, "ERESOLVE");
}

fn nested(path: &Path, name: &str, parent: &str, child: &str) {
    let root = json!({"name":name,"version":"1.0.0","dependencies":{(parent):format!("file:./packages/{parent}")}});
    manifest(path, "", &root);
    manifest(
        path,
        &format!("packages/{parent}"),
        &json!({"name":parent,"version":"1.0.0","dependencies":{(child):format!("file:../{child}")}}),
    );
    manifest(
        path,
        &format!("packages/{child}"),
        &json!({"name":child,"version":"1.0.0"}),
    );
    let arb = Arborist::new(path);
    let tree = arb
        .build_ideal_tree_at(root.clone(), None, &[], |e| panic!("{e:?}"))
        .unwrap();
    for pkg in [parent, child] {
        link(&tree, pkg, &format!("packages/{pkg}"));
    }
    let replay = arb
        .build_ideal_tree_at(root, Some(&tree), &[], |e| panic!("{e:?}"))
        .unwrap();
    assert_eq!(replay.lockfile_v3().unwrap(), tree.lockfile_v3().unwrap());
}
#[test]
fn internal_file_dependencies_keep_both_links() {
    let tmp = tempfile::tempdir().unwrap();
    nested(tmp.path(), "test-root", "local-pkg", "local-shared");
}
#[test]
fn nested_project_links() {
    let tmp = tempfile::tempdir().unwrap();
    nested(
        &tmp.path().join("project"),
        "nested-test",
        "wrapper-pkg",
        "nested-dep",
    );
}

#[test]
fn retarget_links_with_identical_names_and_versions() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root = json!({"dependencies":{"x":"file:correct/x","y":"file:correct/x"}});
    let pkg = json!({"name":"x","version":"1.2.3"});
    manifest(dir, "", &root);
    for path in ["incorrect/x", "correct/x"] {
        manifest(dir, path, &pkg);
    }
    fs::create_dir(dir.join("node_modules")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("../incorrect/x", dir.join("node_modules/x")).unwrap();
        std::os::unix::fs::symlink("../correct/x", dir.join("node_modules/y")).unwrap();
    }
    let lock = json!({"lockfileVersion":2,"requires":true,"packages":{
        "":{"dependencies":{"x":"file:incorrect/x","y":"file:correct/x"}},"incorrect/x":pkg,"correct/x":pkg,
        "node_modules/x":{"resolved":"incorrect/x","link":true},"node_modules/y":{"resolved":"correct/x","link":true}
    },"dependencies":{"x":{"version":"file:incorrect/x"},"y":{"version":"file:correct/x"}}});
    fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
    let arb = Arborist::new(dir);
    let current = arb.load_virtual_for_install().unwrap();
    link(&current, "x", "incorrect/x");
    let updated = arb
        .build_ideal_tree_at(root, Some(&current), &[], |e| panic!("{e:?}"))
        .unwrap();
    for name in ["x", "y"] {
        link(&updated, name, "correct/x");
    }
    assert!(updated.inventory.get("incorrect/x").is_none());
}

#[test]
fn conflicting_optional_peer_is_required_when_installed() {
    let root = json!({"dependencies":{"@pmmmwh/react-refresh-webpack-plugin":"0.4.2","type-fest":"^0.12.0"}});
    let result = Arborist::build_ideal_tree(root, |edge| {
        Ok(match edge.name.as_str() {
            "@pmmmwh/react-refresh-webpack-plugin" => {
                json!({"name":edge.name,"version":"0.4.2","peerDependencies":{"type-fest":"0.13.0"},"peerDependenciesMeta":{"type-fest":{"optional":true}}})
            }
            "type-fest" => {
                json!({"name":edge.name,"version":if edge.spec=="0.13.0"{"0.13.0"}else{"0.12.0"}})
            }
            _ => panic!("{edge:?}"),
        })
    });
    assert_eq!(result.unwrap_err().code, "ERESOLVE");
}

#[test]
fn blocked_transitive_optional_directory_is_inert() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let root =
        json!({"name":"root-pkg","version":"1.0.0","dependencies":{"parent":"file:./parent"}});
    manifest(dir, "", &root);
    manifest(
        dir,
        "parent",
        &json!({"name":"parent","version":"1.0.0","optionalDependencies":{"opt-child":"file:./opt-child"}}),
    );
    manifest(
        dir,
        "parent/opt-child",
        &json!({"name":"opt-child","version":"1.0.0"}),
    );
    let tree = Arborist::new(dir)
        .with_root_directories(None)
        .build_ideal_tree_at(root, None, &[], |e| panic!("{e:?}"))
        .unwrap();
    link(&tree, "parent", "parent");
    let (_, child) = tree
        .inventory
        .iter()
        .find(|(_, node)| node.name == "opt-child")
        .unwrap();
    assert!(child.inert());
    assert_eq!(child.errors[0].code, "EALLOWDIRECTORY");
    assert!(child.target.is_none());
    let lock = tree.lockfile_v3().unwrap();
    assert!(lock["packages"]
        .as_object()
        .unwrap()
        .keys()
        .all(|path| !path.ends_with("opt-child")));
}

// npm/cli link-meta-deps-empty and registry-mocks/content/isaacs/*.min.json.
#[test]
fn preview_link_meta_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let parent = "@isaacs/testing-link-dep";
    let dev = "@isaacs/testing-link-dev-dep";
    let root = json!({"dependencies":{(parent):"^1.0.0",(dev):"^1.0.1"}});
    let fetch = |edge: &modpkg_arborist::Edge| {
        let mut pkg = if edge.name == parent {
            json!({"name":parent,"version":"1.0.0","dependencies":{"linked-dep":"file:target"}})
        } else {
            assert_eq!(edge.name, dev);
            json!({"name":dev,"version":"1.0.1","devDependencies":{"linked-dev-dep":"file:target"}})
        };
        let name = &edge.name;
        let base = name.rsplit('/').next().unwrap();
        let version = pkg["version"].as_str().unwrap();
        let url = format!("https://registry.npmjs.org/{name}/-/{base}-{version}.tgz");
        pkg["resolved"] = url.into();
        Ok(pkg)
    };
    let tree = arb
        .preview_ideal_tree(root.clone(), None, &[], fetch)
        .unwrap();
    assert_eq!(tree.inventory.iter().len(), 5);
    let owner = tree
        .inventory
        .get(&format!("node_modules/{parent}"))
        .unwrap();
    let edge = &owner.edges_out["linked-dep"];
    assert!(tree.edge_valid(edge));
    assert_eq!(edge.spec, "file:target");
    assert_eq!(edge.to.as_deref(), Some("node_modules/linked-dep"));
    let target = format!("node_modules/{parent}/target");
    link(&tree, "linked-dep", &target);
    let child = tree.inventory.get(&target).unwrap();
    assert_eq!(child.name, "linked-dep");
    assert!(child.version.is_none());
    let node = tree.inventory.get("node_modules/linked-dep").unwrap();
    assert_eq!(node.package["resolved"], format!("file:{parent}/target"));
    assert!(tree.inventory.get("node_modules/linked-dev-dep").is_none());
    assert!(!dir.path().join("node_modules").exists());

    // Neither a preview nor a registry manifest authorizes local installation.
    let err = arb.build_ideal_tree_at(root, None, &[], fetch).unwrap_err();
    assert_eq!(err.code, "ERESOLVE");
}

#[test]
fn preview_rejects_external_registry_links() {
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let root = json!({"dependencies":{"parent":"*"}});
    for spec in ["file:../sibling", "file:/absolute", "file:node_modules/dep"] {
        let result = arb.preview_ideal_tree(root.clone(), None, &[], |_| {
            Ok(json!({
                "name":"parent",
                "version":"1.0.0",
                "resolved":"https://example.test/parent.tgz",
                "dependencies":{"x":spec}
            }))
        });
        assert_eq!(result.unwrap_err().code, "ERESOLVE", "{spec}");
    }
}
