//! npm/cli workspaces/arborist/test/arborist/load-virtual.js, cli-750 and pnpm.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::{json, Value};

#[test]
fn linked_packages_use_the_requesting_directory() {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":2,"packages":{
        "":{"name":"monorepo","dependencies":{"app":"file:./app"}},
        "app":{"name":"app","dependencies":{"lib":"file:../lib"}},
        "lib":{"name":"lib"},
        "node_modules/app":{"resolved":"app","link":true},
        "node_modules/lib":{"resolved":"lib","link":true}
    }}))
    .unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    for (parent, name) in [("", "app"), ("app", "lib")] {
        let edge = &tree.inventory.get(parent).unwrap().edges_out[name];
        assert!(tree.edge_valid(edge));
        let link = tree.inventory.get(edge.to.as_deref().unwrap()).unwrap();
        assert_eq!(link.target.as_deref(), Some(name));
    }
    let original = &tree.inventory.get("app").unwrap().edges_out["lib"];
    for invalid in [
        "file:lib",
        "file:../../lib",
        "file:../symlink/../lib",
        "file:/lib",
        "file:..\\lib",
    ] {
        let mut edge = original.clone();
        edge.spec = invalid.to_owned();
        assert!(!tree.edge_valid(&edge), "{invalid}");
    }
}

#[test]
fn virtual_store_follows_scoped_links_and_cycles() {
    // Snapshot inspection only. Physical extraction uses stricter layout checks.
    let store = |name: &str| format!("node_modules/.pnpm/registry.npmjs.org/{name}/1.0.0");
    let target = |name: &str| format!("{}/node_modules/{name}", store(name));
    let graph = [
        ("@scope/x", vec!["a", "b", "c"]),
        ("a", vec!["b", "c"]),
        ("b", vec!["c"]),
        ("c", vec!["@scope/x"]),
    ];
    let mut packages = json!({"":{"dependencies":{"@scope/x":"","a":""}}});
    for name in ["@scope/x", "a"] {
        packages[format!("node_modules/{name}")] = json!({"link":true,"resolved":target(name)});
    }
    for (name, requests) in &graph {
        packages[store(name)] = json!({});
        let mut deps = json!({});
        for dep in requests {
            packages[format!("{}/node_modules/{dep}", store(name))] =
                json!({"link":true,"resolved":target(dep)});
            deps[*dep] = Value::String(String::new());
        }
        packages[target(name)] = json!({"version":"1.0.0","dependencies":deps});
    }
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":2,"packages":packages})).unwrap();
    let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    for (name, requests) in &graph {
        let node = tree.inventory.get(&target(name)).unwrap();
        for dep in requests {
            let edge = &node.edges_out[*dep];
            assert!(tree.edge_valid(edge));
            let link = tree.inventory.get(edge.to.as_deref().unwrap()).unwrap();
            assert_eq!(link.location, format!("{}/node_modules/{dep}", store(name)));
            assert_eq!(link.target.as_deref(), Some(target(dep).as_str()));
        }
    }
}

fn linked_fixture(spec: &str) -> (tempfile::TempDir, Arborist, Value) {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let arb = Arborist::new(dir.path());
    let root = json!({"name":"monorepo","dependencies":{"app":"file:./app"}});
    fs::write(dir.path().join("package.json"), root.to_string()).unwrap();
    for pkg in [
        json!({"name":"app","dependencies":{"lib":spec}}),
        json!({"name":"lib"}),
    ] {
        let path = dir.path().join(pkg["name"].as_str().unwrap());
        fs::create_dir(&path).unwrap();
        fs::write(path.join("package.json"), pkg.to_string()).unwrap();
    }
    (dir, arb, root)
}

#[test]
fn build_link_dependency_with_and_without_lockfile() {
    let (_dir, arb, root) = linked_fixture("file:../lib");
    let first = arb
        .build_ideal_tree_at(root.clone(), None, &[], |_| panic!("no registry"))
        .unwrap();
    let lock = first.lockfile_v3().unwrap();
    assert_eq!(
        lock["packages"]["node_modules/app"],
        json!({"resolved":"app","link":true})
    );
    assert_eq!(
        lock["packages"]["node_modules/lib"],
        json!({"resolved":"lib","link":true})
    );
    assert_eq!(
        lock["packages"]["app"]["dependencies"]["lib"],
        "file:../lib"
    );
    std::fs::write(arb.path.join("package-lock.json"), lock.to_string()).unwrap();
    let replay = arb.load_virtual().unwrap();
    let next = arb
        .build_ideal_tree_at(root, Some(&replay), &[], |_| panic!("no registry"))
        .unwrap();
    assert_eq!(next.lockfile_v3().unwrap(), lock);
    arb.frozen_tree().unwrap();
}

#[cfg(unix)]
#[test]
fn reify_link_metadependency() {
    let (_dir, arb, root) = linked_fixture("file:../lib");
    let tree = arb
        .build_ideal_tree_at(root, None, &[], |_| panic!())
        .unwrap();
    std::fs::write(
        arb.path.join("package-lock.json"),
        tree.lockfile_v3().unwrap().to_string(),
    )
    .unwrap();
    for _ in 0..2 {
        arb.reify(|_, _| panic!("no archives")).unwrap();
        for name in ["lib", "app"] {
            let path = arb.path.join("node_modules").join(name);
            assert!(path.is_symlink());
            assert_eq!(
                path.canonicalize().unwrap(),
                arb.path.join(name).canonicalize().unwrap()
            );
        }
    }
}

#[test]
fn sibling_directory_policy_and_placement_conflicts() {
    for bad in [
        "file:../../outside",
        "file:../node_modules/foreign",
        "file:ignored/../../lib",
        "file:/lib",
    ] {
        let (_dir, arb, root) = linked_fixture(bad);
        assert_eq!(
            arb.build_ideal_tree_at(root, None, &[], |_| panic!())
                .unwrap_err()
                .code,
            "EINVALIDLOCATION",
            "{bad}"
        );
    }
    let (_dir, arb, mut root) = linked_fixture("file:../lib");
    let partial = Arborist::load_from_shrinkwrap(
        Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
            "":root,"app":{},"node_modules/app":{"link":true,"resolved":"app"}
        }}))
        .unwrap(),
        None,
    )
    .unwrap();
    let restricted = Arborist::new(&arb.path).with_locked_directories(Some(&partial));
    assert_eq!(
        restricted
            .build_ideal_tree_at(root.clone(), None, &[], |_| panic!())
            .unwrap_err()
            .code,
        "EALLOWDIRECTORY"
    );
    root["dependencies"]["lib"] = "^1".into();
    assert_eq!(
        arb.build_ideal_tree_at(root, None, &[], |_| panic!())
            .unwrap_err()
            .code,
        "ERESOLVE"
    );
}

#[cfg(unix)]
#[test]
fn reject_symlinked_sibling() {
    let (_dir, arb, root) = linked_fixture("file:../other");
    std::os::unix::fs::symlink("lib", arb.path.join("other")).unwrap();
    assert_eq!(
        arb.build_ideal_tree_at(root, None, &[], |_| panic!())
            .unwrap_err()
            .code,
        "EINVALIDLOCATION"
    );
}

#[test]
fn registry_requests_do_not_gain_access_to_local_links() {
    let (_dir, arb, mut root) = linked_fixture("file:../lib");
    root["dependencies"]["external"] = "1".into();
    let result=arb.build_ideal_tree_at(root,None,&[],|edge|{
        assert_eq!(edge.name,"external");
        Ok(json!({"name":"external","version":"1.0.0","resolved":"https://example.org/external.tgz",
                  "integrity":"sha512-fixture","dependencies":{"lib":"file:lib"}}))
    });
    assert_eq!(result.unwrap_err().code, "ERESOLVE");
}
