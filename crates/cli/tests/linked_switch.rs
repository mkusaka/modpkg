//! npm/cli Arborist reify.js linked strategy regressions. All packages are
//! self-contained test tarballs, including the transitive dependency graph.
use modpkg_arborist::{Arborist, Shrinkwrap, Tree};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn pkg(path: &Path, manifest: Value) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("package.json"), manifest.to_string()).unwrap();
}
fn invoke(root: &Path, args: &[&str]) {
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(args)
        .args(["--offline", "--ignore-scripts"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{args:?}: {result:?}");
}
fn install(root: &Path, strategy: &str, more: &[&str]) {
    let mut args = vec!["install", "--install-strategy", strategy];
    args.extend_from_slice(more);
    invoke(root, &args);
}
fn pack(root: &Path, name: &str, deps: Value, binary: bool) {
    let mut manifest = json!({"name":name,"version":"1.0.0","dependencies":deps});
    if binary {
        manifest["bin"] = json!({name:"bin.js"});
    }
    let src = root.join("src");
    pkg(&src, manifest);
    fs::write(src.join("bin.js"), "#!/usr/bin/env node\n").unwrap();
    invoke(root, &["pack", "./src"]);
}
fn setup(root: &Path, member: bool) {
    pack(root, "wrappy", json!({}), false);
    pack(
        root,
        "once",
        json!({"wrappy":"file:wrappy-1.0.0.tgz"}),
        false,
    );
    if member {
        pkg(
            root,
            json!({"name":"host","version":"1.0.0","workspaces":["packages/*"]}),
        );
        pkg(
            &root.join("packages/a"),
            json!({"name":"a","version":"1.0.0","dependencies":{"once":"file:../../once-1.0.0.tgz"}}),
        );
        pkg(
            &root.join("packages/b"),
            json!({"name":"b","version":"1.0.0"}),
        );
    } else {
        pkg(
            root,
            json!({"name":"host","version":"1.0.0","dependencies":{"once":"file:once-1.0.0.tgz"}}),
        );
    }
}
fn cache(root: &Path) -> Tree {
    let arb = Arborist::new(root);
    let tree = arb.load_actual().unwrap();
    Shrinkwrap::load_hidden(root, &tree).unwrap();
    tree
}
#[test]
fn linked_package() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    pack(root, "abbrev", json!({}), false);
    pkg(
        root,
        json!({"dependencies":{"abbrev":"file:abbrev-1.0.0.tgz"}}),
    );
    install(root, "linked", &[]);
    assert!(root.join("node_modules/.store").is_dir());
    assert!(root.join("node_modules/abbrev").is_symlink());
}

#[test]
fn hidden_store_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    setup(root, false);
    install(root, "linked", &[]);
    let tree = cache(root);
    let node = tree
        .inventory
        .iter()
        .find(|(_, n)| n.name == "once" && n.target.is_none())
        .unwrap()
        .1;
    assert!(node.location.starts_with("node_modules/.store/once@"));
    let to = node.edges_out["wrappy"].to.as_deref().unwrap();
    assert!(to.starts_with("node_modules/.store/") && to.ends_with("/node_modules/wrappy"));
    assert!(tree.inventory.get("node_modules/wrappy").is_none());
}

#[test]
fn hidden_store_undeclared_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    setup(root, true);
    install(root, "linked", &[]);
    assert!(root.join("packages/a/node_modules/once").is_symlink());
    assert!(!root.join("node_modules/a").exists());
    cache(root);
}

#[test]
fn hidden_workspace_without_store() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    pkg(
        root,
        json!({"name":"host","version":"1.0.0","workspaces":["packages/w","packages/a","packages/b"],"dependencies":{"w":"1.0.0"}}),
    );
    for n in ["w", "b"] {
        pkg(
            &root.join("packages").join(n),
            json!({"name":n,"version":"1.0.0"}),
        );
    }
    pkg(
        &root.join("packages/a"),
        json!({"name":"a","version":"1.0.0","dependencies":{"b":"1.0.0"}}),
    );
    install(root, "linked", &[]);
    assert!(!root.join("node_modules/.store").exists());
    assert!(root.join("packages/a/node_modules/b").is_symlink());
    let tree = cache(root);
    assert!(
        tree.inventory.get("packages/a").unwrap().edges_out["b"]
            .to
            .is_some()
    );
}

#[test]
fn removed_workspace_stays_absent() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    pkg(
        root,
        json!({"name":"host","version":"1.0.0","workspaces":["packages/a","packages/b"]}),
    );
    for n in ["a", "b"] {
        pkg(
            &root.join("packages").join(n),
            json!({"name":n,"version":"1.0.0"}),
        );
    }
    install(root, "linked", &[]);
    fs::remove_dir_all(root.join("packages/b")).unwrap();
    pkg(
        root,
        json!({"name":"host","version":"1.0.0","workspaces":["packages/a"]}),
    );
    install(root, "linked", &[]);
    assert!(!root.join("packages/b").exists());
}

#[test]
fn switch_to_linked() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    setup(root, false);
    install(root, "hoisted", &[]);
    let nm = root.join("node_modules");
    assert!(nm.join("wrappy").is_dir());
    pkg(
        &nm.join("@scope/stale"),
        json!({"name":"@scope/stale","version":"1.0.0"}),
    );
    fs::create_dir(nm.join("not-a-package")).unwrap();
    install(root, "linked", &[]);
    assert!(!nm.join("wrappy").exists());
    assert!(!nm.join("@scope").exists());
    assert!(nm.join("not-a-package").is_dir());
    assert!(nm.join("once").is_symlink() && nm.join(".store").is_dir());
    fs::write(nm.join("once/generated"), "kept").unwrap();
    install(root, "linked", &[]);
    assert!(nm.join("once/generated").is_file());
}

#[test]
fn switch_to_hoisted() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    setup(root, false);
    install(root, "linked", &[]);
    let nm = root.join("node_modules");
    assert!(nm.join(".store").is_dir());
    install(root, "hoisted", &[]);
    assert!(!nm.join(".store").exists());
    assert!(nm.join("wrappy").is_dir() && !nm.join("wrappy").is_symlink());
}

#[test]
fn filtered_hoisted_keeps_workspace_store() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    setup(root, true);
    install(root, "linked", &[]);
    let store = root.join("node_modules/.store");
    let link = root.join("packages/a/node_modules/once");
    let check = || {
        assert!(link.is_symlink() && store.is_dir());
        assert!(
            link.canonicalize()
                .unwrap()
                .starts_with(store.canonicalize().unwrap())
        );
    };
    check();
    for flags in [&["-w", "b"][..], &["--workspaces=false"][..]] {
        install(root, "hoisted", flags);
        check();
    }
    install(root, "hoisted", &[]);
    assert!(!store.exists());
}

#[test]
fn surviving_shims_preserved() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for n in ["rimraf", "semver"] {
        pack(root, n, json!({}), true);
    }
    pkg(
        root,
        json!({"name":"host","dependencies":{"rimraf":"file:rimraf-1.0.0.tgz","semver":"file:semver-1.0.0.tgz"}}),
    );
    install(root, "linked", &[]);
    let bin = root.join("node_modules/.bin");
    for name in ["rimraf", "semver"] {
        assert!(bin.join(name).exists());
        fs::write(
            bin.join(format!("{name}.cmd")),
            format!("@echo off\r\n\"%~dp0\\..\\{name}\\bin.js\" %*\r\n"),
        )
        .unwrap();
        fs::write(
            bin.join(format!("{name}.ps1")),
            format!("& \"$basedir/../{name}/bin.js\" $args\r\n"),
        )
        .unwrap();
    }
    invoke(root, &["uninstall", "rimraf", "--install-strategy=linked"]);
    for ext in ["", ".cmd", ".ps1"] {
        assert!(bin.join(format!("rimraf{ext}")).symlink_metadata().is_err());
        assert!(bin.join(format!("semver{ext}")).exists());
    }
}

#[test]
fn scoped_store_slot_round_trips() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    pack(root, "wrappy", json!({}), false);
    pack(
        root,
        "@scope/once",
        json!({"wrappy":"file:wrappy-1.0.0.tgz"}),
        false,
    );
    pkg(
        root,
        json!({"name":"host","dependencies":{"@scope/once":"file:scope-once-1.0.0.tgz"}}),
    );
    install(root, "linked", &[]);
    let tree = cache(root);
    let (_, node) = tree
        .inventory
        .iter()
        .find(|(_, n)| n.name == "@scope/once" && n.target.is_none())
        .unwrap();
    assert!(node.is_in_store());
    assert!(node.edges_out["wrappy"].to.is_some());
}

#[cfg(unix)]
#[test]
fn no_external_link_is_followed_in_an_unmanaged_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let external = tempfile::tempdir().unwrap();
    let protected = external.path().join("private");
    fs::write(&protected, "private data").unwrap();
    setup(root, false);
    install(root, "hoisted", &[]);
    let old = root.join("node_modules/not-a-package");
    fs::create_dir(&old).unwrap();
    std::os::unix::fs::symlink(&protected, old.join("target")).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            "install",
            "--offline",
            "--install-strategy=linked",
            "--ignore-scripts",
        ])
        .output()
        .unwrap();
    assert!(!result.status.success(), "{result:?}");
    assert!(old.join("target").is_symlink());
    assert_eq!(fs::read_to_string(protected).unwrap(), "private data");
}
