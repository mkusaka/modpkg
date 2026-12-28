//! Port of npm/cli workspaces/arborist/test/arborist/reify.js link and
//! workspace fixtures. Links are checked against their real Unix targets.
#![cfg(unix)]
use modpkg_arborist::{Arborist, Flags, ReifyOptions};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn manifest(dir: &Path, pkg: &Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
}

fn assert_target(root: &Path, link: &str, target: &str) {
    assert!(root.join(link).is_symlink());
    assert_eq!(
        root.join(link).canonicalize().unwrap(),
        root.join(target).canonicalize().unwrap()
    );
}

#[test]
fn simple_workspaces_and_lockfile() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let root = json!({"name":"workspace-simple","workspaces":["a","b"]});
    manifest(path, &root);
    manifest(
        &path.join("a"),
        &json!({"name":"a","version":"1.0.0","dependencies":{"b":"^1.0.0"}}),
    );
    manifest(&path.join("b"), &json!({"name":"b","version":"1.0.0"}));
    let arb = Arborist::new(path);
    let tree = arb
        .build_ideal_tree_at(root.clone(), None, &[], |_| panic!("no registry"))
        .unwrap();
    let lock = tree.lockfile_v3().unwrap();
    assert_eq!(
        lock["packages"],
        json!({
            "":root,
            "a":{"version":"1.0.0","dependencies":{"b":"^1.0.0"}},
            "b":{"version":"1.0.0"},
            "node_modules/a":{"resolved":"a","link":true},
            "node_modules/b":{"resolved":"b","link":true}
        })
    );
    fs::write(path.join("package-lock.json"), lock.to_string()).unwrap();
    let installed = arb.reify(|_, _| panic!("links only")).unwrap();
    assert_target(path, "node_modules/a", "a");
    assert_target(path, "node_modules/b", "b");
    assert_eq!(
        installed.inventory.get("a").unwrap().edges_out["b"]
            .to
            .as_deref(),
        Some("node_modules/b")
    );
}

#[test]
fn existing_and_new_link_dependencies() {
    for initial in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let root = json!({"name":"@isaacs/testing-link-dep","version":if initial{"2.0.0"}else{"1.0.0"},"dependencies":{"linked-dep":"file:target"}});
        manifest(path, &root);
        manifest(
            &path.join("target"),
            &json!({"name":"linked-dep","version":"1.2.3"}),
        );
        if initial {
            fs::create_dir(path.join("node_modules")).unwrap();
            std::os::unix::fs::symlink("../target", path.join("node_modules/linked-dep")).unwrap();
        }
        fs::write(path.join("package-lock.json"),json!({"name":"@isaacs/testing-link-dep","version":"1.0.0","lockfileVersion":1,"requires":true,"dependencies":{"linked-dep":{"version":"file:target"}}}).to_string()).unwrap();
        let arb = Arborist::new(path);
        let old = arb.load_virtual().unwrap();
        let tree = arb
            .build_ideal_tree_at(root, Some(&old), &[], |_| panic!("links need no registry"))
            .unwrap();
        let (tree, _) = arb
            .reify_incremental(tree, Default::default(), |_, _| panic!())
            .unwrap();
        assert_target(path, "node_modules/linked-dep", "target");
        assert_eq!(
            tree.inventory.get("target").unwrap().package_name(),
            "linked-dep"
        );
    }
}

#[test]
fn omit_conflicting_workspace_dev_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let root = json!({"name":"workspace-conflicting-dev-deps","devDependencies":{"ajv":"6.10.2"},"workspaces":["a","b"]});
    manifest(path, &root);
    for (name, version) in [("", "6.10.2"), ("a", "4.11.2"), ("b", "5.11.2")] {
        let base = path.join(name);
        if !name.is_empty() {
            manifest(
                &base,
                &json!({"name":name,"version":"1.0.0","devDependencies":{"ajv":version}}),
            );
        }
        manifest(
            &base.join("node_modules/ajv"),
            &json!({"name":"ajv","version":version}),
        );
        assert!(base.join("node_modules/ajv/package.json").is_file());
    }
    let arb = Arborist::new(path);
    let tree=arb.build_ideal_tree_at(root,None,&[],|edge|Ok(json!({"name":"ajv","version":edge.spec,"resolved":"https://registry.example/ajv.tgz","integrity":"sha512-fixture"}))).unwrap();
    let options = ReifyOptions {
        omit: Flags {
            dev: true,
            ..Default::default()
        },
        ..Default::default()
    };
    arb.reify_incremental(tree, options, |_, _| panic!("all packages omitted"))
        .unwrap();
    for name in ["", "a", "b"] {
        assert!(!path
            .join(name)
            .join("node_modules/ajv/package.json")
            .exists());
    }
}

#[test]
fn workspace_bins_include_files_generated_during_preinstall() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let root = json!({"name":"workspace-duplicate","bin":"foo.js","workspaces":["packages/*"],"dependencies":{"a":"*"},"allowScripts":{"file:packages/b":true}});
    manifest(path, &root);
    fs::write(path.join("foo.js"), "").unwrap();
    manifest(
        &path.join("packages/a"),
        &json!({"name":"a","version":"1.0.0","bin":"file.js"}),
    );
    fs::write(path.join("packages/a/file.js"), "").unwrap();
    manifest(
        &path.join("packages/b"),
        &json!({"name":"b","version":"1.0.0","bin":"file.js","scripts":{"preinstall":"echo generated > file.js"}}),
    );
    let arb = Arborist::new(path);
    let tree = arb
        .build_ideal_tree_at(root, None, &[], |_| panic!())
        .unwrap();
    arb.reify_tree(tree, Default::default(), |_, _| panic!())
        .unwrap();
    for name in ["a", "b"] {
        assert_target(
            path,
            &format!("node_modules/.bin/{name}"),
            &format!("packages/{name}/file.js"),
        );
    }
}

#[test]
fn unchanged_link_still_runs_approved_lifecycle_scripts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let root = json!({"name":"link-dep-lifecycle-scripts","version":"1.0.0","dependencies":{"a":"file:./a"},"allowScripts":{"file:a":true}});
    manifest(path, &root);
    manifest(
        &path.join("a"),
        &json!({"name":"a","version":"1.0.0","scripts":{"prepare":"echo prepared > a-prepare","postinstall":"echo installed > a-post-install"}}),
    );
    let arb = Arborist::new(path);
    for _ in 0..2 {
        let tree = arb
            .build_ideal_tree_at(root.clone(), None, &[], |_| panic!())
            .unwrap();
        arb.reify_incremental(tree, Default::default(), |_, _| panic!())
            .unwrap();
        for marker in ["a/a-prepare", "a/a-post-install"] {
            assert!(path.join(marker).is_file());
            fs::remove_file(path.join(marker)).unwrap();
        }
    }
}

#[test]
fn workspace_lock_preserves_root_override() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let root =
        json!({"name":"workspace-with-overrides","workspaces":["ws"],"overrides":{"arg":"4.1.3"}});
    manifest(path, &root);
    manifest(
        &path.join("ws"),
        &json!({"name":"ws","version":"1.0.0","dependencies":{"arg":"4.1.2"}}),
    );
    let source = json!({"version":"4.1.3","resolved":"https://registry.npmjs.org/arg/-/arg-4.1.3.tgz","integrity":"sha512-fixture","license":"MIT"});
    let initial = json!({"name":"workspace-with-overrides","lockfileVersion":3,"requires":true,"packages":{
        "":{"name":"workspace-with-overrides","workspaces":["ws"]},
        "node_modules/arg":source,
        "node_modules/ws":{"link":true,"resolved":"ws"},
        "ws":{"version":"1.0.0","dependencies":{"arg":"4.1.2"}}
    }});
    fs::write(path.join("package-lock.json"), initial.to_string()).unwrap();
    let arb = Arborist::new(path);
    let lock = arb.load_virtual().unwrap();
    let tree = arb
        .build_ideal_tree_at(root, Some(&lock), &[], |_| {
            panic!("override already locked")
        })
        .unwrap();
    assert_eq!(tree.lockfile_v3().unwrap(), initial);
    let after = arb
        .reify_tree(tree, Default::default(), |node, dest| {
            assert_eq!(node.version.as_deref(), Some("4.1.3"));
            manifest(dest, &node.package);
            Ok(())
        })
        .unwrap();
    assert_eq!(after.lockfile_v3().unwrap(), initial);
}

#[test]
fn add_dependency_to_existing_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let root = json!({"name":"workspaces-add-new-dep","workspaces":["a"]});
    manifest(path, &root);
    manifest(
        &path.join("a"),
        &json!({"name":"a","version":"1.0.0","dependencies":{"abbrev":"^1.1.1"}}),
    );
    let initial = json!({"name":"workspaces-add-new-dep","lockfileVersion":2,"requires":true,"packages":{
        "":{"workspaces":["a"]},"a":{"version":"1.0.0"},"node_modules/a":{"resolved":"a","link":true}
    },"dependencies":{"a":{"version":"file:a"}}});
    fs::write(path.join("package-lock.json"), initial.to_string()).unwrap();
    let arb = Arborist::new(path);
    let lock = arb.load_virtual().unwrap();
    let tree=arb.build_ideal_tree_at(root,Some(&lock),&[],|edge|{
        assert_eq!(edge.from,"a");
        assert_eq!(edge.name,"abbrev");
        Ok(json!({"name":"abbrev","version":"1.1.1","integrity":"sha512-fixture","resolved":"https://registry.example/abbrev.tgz"}))
    }).unwrap();
    let installed = arb
        .reify_tree(tree, Default::default(), |node, dest| {
            manifest(dest, &node.package);
            Ok(())
        })
        .unwrap();
    let lock = installed.lockfile().unwrap();
    assert_eq!(lock["lockfileVersion"], 2);
    assert_eq!(lock["packages"]["a"]["dependencies"]["abbrev"], "^1.1.1");
    assert_eq!(lock["dependencies"]["a"]["requires"]["abbrev"], "^1.1.1");
    assert_eq!(lock["packages"]["node_modules/abbrev"]["version"], "1.1.1");
    assert!(path.join("node_modules/abbrev/package.json").is_file());
}
