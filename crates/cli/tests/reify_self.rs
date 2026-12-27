//! npm/cli workspaces/arborist/test/arborist/reify.js, root bundle and self-link.
#[path = "support/isolated_registry.rs"]
mod registry;
use modpkg_arborist::Arborist;
use registry::{Registry, write_package};
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn bundled_root_with_self_link() {
    const NAME: &str = "@isaacs/testing-bundle-self-link";
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({
        "name":NAME,"version":"1.0.0",
        "bin":{"testing-bundle-self-link":"bin.js"},
        "scripts":{"test":"testing-bundle-self-link","postinstall":"testing-bundle-self-link"},
        "bundleDependencies":["abbrev"],
        "dependencies":{(NAME):"file:.","abbrev":""}
    });
    write_package(root, &pkg);
    fs::write(root.join("bin.js"),"#!/usr/bin/env node\nconsole.log('TAP version 13')\nconsole.log('1..1')\nconsole.log('ok 1 - this is fine')\n").unwrap();
    let registry = Registry::start(
        &json!({"registry":[{"name":"abbrev","version":"1.1.1","license":"ISC"}]}),
        false,
    );
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_registry", &registry.url)
            .env("npm_config_cache", root.join("cache"))
            .env("npm_config_offline", "false")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    run(&["install", "--no-audit", "--no-fund"]);
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    let data: Value = serde_json::from_slice(&lock).unwrap();
    let loc = format!("node_modules/{NAME}");
    assert_eq!(data["packages"][&loc], json!({"resolved":"","link":true}));
    assert_eq!(data["packages"]["node_modules/abbrev"]["inBundle"], true);
    let tree = Arborist::new(root).load_virtual().unwrap();
    let project = tree.root().unwrap();
    assert_eq!(project.edges_out[NAME].to.as_deref(), Some(loc.as_str()));
    assert_eq!(project.edges_out[NAME].spec, "file:.");
    assert_eq!(
        tree.inventory.get(&loc).unwrap().target.as_deref(),
        Some("")
    );
    assert_eq!(
        tree.inventory
            .get("node_modules/abbrev")
            .unwrap()
            .version
            .as_deref(),
        Some("1.1.1")
    );
    assert_eq!(
        root.join(&loc).canonicalize().unwrap(),
        root.canonicalize().unwrap()
    );
    assert!(run(&["run", "test"]).contains("ok 1 - this is fine"));
    run(&[
        "ci",
        "--offline",
        "--ignore-scripts",
        "--no-audit",
        "--no-fund",
    ]);
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    assert!(run(&["run", "test"]).contains("ok 1 - this is fine"));
}

#[test]
fn self_link_requires_explicit_root_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let arb = Arborist::new(root);
    for (name, spec) in [
        ("alias", "file:."),
        ("host", "file:../"),
        ("host", "file:child/.."),
        ("host", "file:"),
    ] {
        let pkg = json!({"name":"host","version":"1.0.0","dependencies":{(name):spec}});
        write_package(root, &pkg);
        assert!(
            arb.build_ideal_tree_at(pkg, None, &[], |_| panic!())
                .is_err(),
            "{name}@{spec}"
        );
    }
    let pkg = json!({"name":"host","version":"1.0.0","dependencies":{"host":"file:child"}});
    write_package(root, &pkg);
    write_package(
        &root.join("child"),
        &json!({"name":"host","version":"1.0.0"}),
    );
    let lock = json!({"name":"host","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{"":pkg,"node_modules/host":{"link":true,"resolved":""}}});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    assert!(arb.frozen_tree().is_err());
}

#[test]
fn self_link_respects_directory_policy() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"host","version":"1.0.0","dependencies":{"host":"file:."}});
    write_package(root, &pkg);
    let arb = Arborist::new(root).with_locked_directories(None);
    let error = arb
        .build_ideal_tree_at(pkg, None, &[], |_| panic!())
        .unwrap_err();
    assert_eq!(error.code, "EALLOWDIRECTORY");
}
