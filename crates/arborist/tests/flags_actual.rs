//! Ports from npm/cli workspaces/arborist/test/{calc-dep-flags,arborist/load-actual}.js.
use modpkg_arborist::{Arborist, Flags, Shrinkwrap};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn package(root: &Path, loc: &str, pkg: Value) {
    let dir = root.join(loc);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
}

fn hidden(root: &Path, packages: Value) {
    let path = root.join("node_modules/.package-lock.json");
    fs::write(
        &path,
        json!({"lockfileVersion":3,"requires":true,"packages":packages}).to_string(),
    )
    .unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(10))
        .unwrap();
}

#[test]
fn detached_link_target_with_and_without_reset() {
    let lock = Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":{
        "":{"dependencies":{"foo":"file:target","bar":"*"}},
        "node_modules/foo":{"link":true,"resolved":"target"},
        "target":{"name":"foo","version":"1.0.0"},
        "node_modules/bar":{"version":"1.0.0"}
    }}))
    .unwrap();
    let mut tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
    tree.inventory.delete("target").unwrap();
    tree.inventory.delete("node_modules/bar").unwrap();
    for dev in [false, true] {
        let initial = Flags {
            dev,
            ..Flags::default()
        };
        let flags = tree.calc_dep_flags(initial);
        assert_eq!(flags.len(), 2);
        assert_eq!(flags[""], initial);
        assert_eq!(flags["node_modules/foo"], initial);
    }
    tree.inventory.delete("").unwrap();
    assert!(tree
        .calc_dep_flags(Flags::default())
        .values()
        .all(|f| f.extraneous));
}

#[test]
fn recalculate_extraneous_after_virtual_load_actual() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    package(root, "", json!({}));
    package(
        root,
        "node_modules/abbrev",
        json!({"name":"abbrev","version":"1.1.1"}),
    );
    let url = "https://registry.npmjs.org/abbrev/-/abbrev-1.1.1.tgz";
    hidden(
        root,
        json!({"node_modules/abbrev":{"version":"1.1.1","resolved":url}}),
    );
    let tree = Arborist::new(root).load_actual().unwrap();
    assert_eq!(
        tree.inventory.get("node_modules/abbrev").unwrap().package["resolved"],
        url
    );
    assert!(tree.calc_dep_flags(Flags::default())["node_modules/abbrev"].extraneous);
}

#[cfg(unix)]
#[test]
fn synthesize_undeclared_workspaces_from_disk_and_hidden_lock() {
    for with_hidden in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        package(
            root,
            "",
            json!({"name":"root","workspaces":["packages/*"],"dependencies":{"a":"*"}}),
        );
        for name in ["a", "b"] {
            package(
                root,
                &format!("packages/{name}"),
                json!({"name":name,"version":"1.2.3"}),
            );
        }
        fs::create_dir(root.join("node_modules")).unwrap();
        std::os::unix::fs::symlink("../packages/a", root.join("node_modules/a")).unwrap();
        if with_hidden {
            hidden(
                root,
                json!({"node_modules/a":{"resolved":"packages/a","link":true},"packages/a":{"version":"1.2.3"},"packages/b":{"version":"1.2.3"}}),
            );
        }
        let mut tree = Arborist::new(root).load_actual().unwrap();
        if with_hidden {
            Shrinkwrap::load_hidden(root, &tree).unwrap();
        }
        assert!(tree.inventory.get("node_modules/a").is_some());
        assert!(tree.inventory.get("node_modules/b").is_none());
        tree.synthesize_workspace_links().unwrap();
        for name in ["a", "b"] {
            let edge = &tree.root().unwrap().edges_out[name];
            assert!(!edge.missing());
            let loc = format!("node_modules/{name}");
            assert_eq!(edge.to.as_ref(), Some(&loc));
            let link = tree.inventory.get(&loc).unwrap();
            assert_eq!(link.target, Some(format!("packages/{name}")));
            assert_eq!(link.version.as_deref(), Some("1.2.3"));
            let target = tree.inventory.get(link.target.as_deref().unwrap()).unwrap();
            assert_eq!(target.version.as_deref(), Some("1.2.3"));
        }
        assert!(!root.join("node_modules/b").exists());
    }
}

#[cfg(unix)]
#[test]
fn linked_workspace_dev_dependency_cannot_override_prod_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    package(root, "", json!({"name":"root","workspaces":["packages/*"]}));
    package(
        root,
        "packages/app",
        json!({"name":"@test/app","version":"1.0.0","devDependencies":{"@test/tools":"*"}}),
    );
    package(
        root,
        "packages/tools",
        json!({"name":"@test/tools","version":"1.0.0"}),
    );
    for (link, target) in [
        ("node_modules/@test/app", "../../packages/app"),
        ("packages/app/node_modules/@test/tools", "../../../tools"),
    ] {
        let path = root.join(link);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(target, path).unwrap();
    }
    let mut tree = Arborist::new(root).load_actual().unwrap();
    assert!(tree.calc_dep_flags(Flags::default())["packages/tools"].dev);
    tree.synthesize_workspace_links().unwrap();
    let flags = tree.calc_dep_flags(Flags::default());
    assert_eq!(flags["packages/app"], Flags::default());
    assert_eq!(flags["packages/tools"], Flags::default());
    assert!(flags["packages/app/node_modules/@test/tools"].dev);
}

#[test]
fn no_workspaces_no_synthetic_nodes() {
    let tmp = tempfile::tempdir().unwrap();
    package(tmp.path(), "", json!({"name":"root","version":"1.0.0"}));
    let mut tree = Arborist::new(tmp.path()).load_actual().unwrap();
    tree.synthesize_workspace_links().unwrap();
    assert_eq!(tree.inventory.iter().len(), 1);
    assert!(tree.root().unwrap().edges_out.is_empty());
}

fn workspace_pair() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    package(
        tmp.path(),
        "",
        json!({"name":"root","workspaces":["packages/*"]}),
    );
    fs::create_dir(tmp.path().join("node_modules")).unwrap();
    for name in ["a", "b"] {
        package(
            tmp.path(),
            &format!("packages/{name}"),
            json!({"name":name,"version":"1.2.3"}),
        );
    }
    tmp
}

#[cfg(unix)]
#[test]
fn existing_root_link_preserved() {
    let tmp = workspace_pair();
    let root = tmp.path();
    std::os::unix::fs::symlink("../packages/b", root.join("node_modules/b")).unwrap();
    let mut tree = Arborist::new(root).load_actual().unwrap();
    tree.synthesize_workspace_links().unwrap();
    for name in ["a", "b"] {
        assert_eq!(
            tree.inventory
                .get(&format!("node_modules/{name}"))
                .unwrap()
                .target,
            Some(format!("packages/{name}"))
        );
    }
    assert_eq!(
        root.join("node_modules/b").canonicalize().unwrap(),
        root.join("packages/b").canonicalize().unwrap()
    );
}

#[test]
fn workspace_without_loaded_target_is_skipped() {
    let tmp = workspace_pair();
    let mut tree = Arborist::new(tmp.path()).load_actual().unwrap();
    // Mirror a partial virtual inventory, independent of cache freshness.
    tree.inventory.delete("packages/b").unwrap();
    tree.synthesize_workspace_links().unwrap();
    assert!(tree.inventory.get("node_modules/a").is_some());
    assert!(tree.inventory.get("node_modules/b").is_none());
    assert!(tree.root().unwrap().edges_out["b"].missing());
}

#[cfg(unix)]
#[test]
fn workspace_links_and_targets_keep_live_flags_and_versions() {
    let tmp = workspace_pair();
    let root = tmp.path();
    for name in ["a", "b"] {
        std::os::unix::fs::symlink(
            format!("../packages/{name}"),
            root.join(format!("node_modules/{name}")),
        )
        .unwrap();
    }
    hidden(
        root,
        json!({
            "node_modules/a":{"resolved":"packages/a","link":true},
            "node_modules/b":{"resolved":"packages/b","link":true},
            "packages/a":{"version":"1.0.0"},
            "packages/b":{"version":"1.2.3"}
        }),
    );
    let tree = Arborist::new(root).load_actual().unwrap();
    for (path, flags) in tree.calc_dep_flags(Flags::default()) {
        assert!(!flags.extraneous, "{path}");
        if !path.is_empty() {
            assert_eq!(
                tree.inventory.get(path).unwrap().version.as_deref(),
                Some("1.2.3"),
                "{path}"
            );
        }
    }
}
