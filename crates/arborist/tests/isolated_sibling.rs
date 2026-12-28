//! npm/cli workspaces/arborist/test/isolated-mode.js (ISC).
//! A declared file: dependency does not authorize reads outside the root.
use modpkg_arborist::{Arborist, Error, InstallStrategy, ReifyOptions};
use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

fn package(path: &Path, pkg: &Value) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
}

fn install(arb: &Arborist, add: &[String]) -> Result<(), Error> {
    install_with(arb, add, ReifyOptions::default())
}

fn install_with(arb: &Arborist, add: &[String], options: ReifyOptions) -> Result<(), Error> {
    let tree = arb.build_ideal_tree_from_disk(add, |edge| {
        assert_eq!(edge.name, "abbrev");
        Ok(json!({
            "name":"abbrev","version":"2.0.0",
            "resolved":"https://registry.npmjs.org/abbrev/-/abbrev-2.0.0.tgz",
            "integrity":"sha1-2jmj7l5rSw0yVb/vlWAYkK/YBwk="
        }))
    })?;
    arb.reify_tree(tree, options, |node, dest| {
        assert_eq!(node.name, "abbrev");
        package(dest, &json!({"name":"abbrev","version":"2.0.0"}));
        Ok(())
    })?;
    Ok(())
}

fn check_link(link: &Path, target: &Path) {
    assert!(link.is_symlink());
    assert_eq!(link.canonicalize().unwrap(), target.canonicalize().unwrap());
    assert!(!target.join("node_modules").exists());
}

#[test]
fn npm_link_external_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("my-app");
    let ext = tmp.path().join("external-pkg");
    package(
        &root,
        &json!({"name":"my-app","version":"1.0.0","dependencies":{"abbrev":"2.0.0"}}),
    );
    package(&ext, &json!({"name":"external-pkg","version":"1.0.0"}));
    fs::write(ext.join("index.js"), "module.exports = 'external'").unwrap();

    let mut arb = Arborist::new(&root).with_install_strategy(InstallStrategy::Linked);
    install(&arb, &[]).unwrap();
    let modules = root.join("node_modules");
    let store = modules.join(".store");
    let before = fs::canonicalize(modules.join("abbrev")).unwrap();
    assert!(before.starts_with(store.canonicalize().unwrap()));
    let arg = "file:../external-pkg";
    arb.authorize_directory(arg).unwrap();
    install(&arb, &[arg.into()]).unwrap();
    check_link(&modules.join("external-pkg"), &ext);
    assert_eq!(modules.join("abbrev").canonicalize().unwrap(), before);
    let slots: Vec<_> = fs::read_dir(store)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(slots.iter().any(|name| name.starts_with("abbrev@")));
    assert!(!slots.iter().any(|name| name.starts_with("external-pkg@")));
}

fn workspace(root: &Path, request: &str) {
    package(
        root,
        &json!({"name":"mono","version":"1.0.0","workspaces":["packages/*"]}),
    );
    package(
        &root.join("packages/ws-a"),
        &json!({"name":"ws-a","version":"1.0.0","dependencies":{"ext-pkg":request}}),
    );
}

#[test]
fn workspace_external_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("mono");
    let ext = tmp.path().join("ext-pkg");
    package(&ext, &json!({"name":"ext-pkg","version":"1.0.0"}));
    fs::write(ext.join("index.js"), "module.exports = 'ext-pkg'").unwrap();
    workspace(&root, "file:../../../ext-pkg");
    let mut arb = Arborist::new(&root).with_install_strategy(InstallStrategy::Linked);
    assert_eq!(install(&arb, &[]).unwrap_err().code, "EINVALIDLOCATION");
    arb.authorize_directory("file:../ext-pkg").unwrap();
    install(&arb, &[]).unwrap();
    let ws = root.join("packages/ws-a");
    check_link(&ws.join("node_modules/ext-pkg"), &ext);
    assert!(!root.join("node_modules/ext-pkg").exists());
    let store = root.join("node_modules/.store");
    if store.exists() {
        for entry in fs::read_dir(store).unwrap() {
            let name = entry.unwrap().file_name();
            assert!(!name.to_string_lossy().starts_with("ext-pkg@"));
        }
    }
    let output = Command::new("node")
        .current_dir(ws)
        .args(["-p", "require('ext-pkg')"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "ext-pkg");
}

#[test]
fn sibling_permission_does_not_authorize_other_sources_or_external_builds() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("mono");
    let ext = tmp.path().join("ext-pkg");
    package(&ext, &json!({"name":"ext-pkg","version":"1.0.0"}));
    workspace(&root, "file:../../../other");
    let mut arb = Arborist::new(&root).with_install_strategy(InstallStrategy::Linked);
    arb.authorize_directory("file:../ext-pkg").unwrap();
    assert_eq!(install(&arb, &[]).unwrap_err().code, "EINVALIDLOCATION");
    workspace(&root, "file:../../../ext-pkg");
    package(
        &ext,
        &json!({"name":"ext-pkg","version":"1.0.0","scripts":{"install":"echo ran > ran"}}),
    );
    assert_eq!(install(&arb, &[]).unwrap_err().code, "ENOTSUP");
    assert!(!ext.join("ran").exists());
    assert!(!ext.join("node_modules").exists());
    assert!(!root.join("packages/ws-a/node_modules").exists());
}

#[test]
fn external_link_does_not_build_ignored_or_unrelated_scripts() {
    for (event, ignore_scripts) in [("test", false), ("prepare", true), ("install", true)] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("mono");
        let ext = tmp.path().join("ext-pkg");
        workspace(&root, "file:../../../ext-pkg");
        package(
            &ext,
            &json!({
                "name":"ext-pkg","version":"1.0.0",
                "scripts":{(event):"echo ran > ran"}
            }),
        );
        let mut arb = Arborist::new(&root).with_install_strategy(InstallStrategy::Linked);
        arb.authorize_directory("file:../ext-pkg").unwrap();
        let options = ReifyOptions {
            ignore_scripts,
            ..Default::default()
        };
        let before = fs::read(ext.join("package.json")).unwrap();
        for pass in 1..=2 {
            install_with(&arb, &[], options)
                .unwrap_or_else(|err| panic!("{event} pass {pass}: {err:?}"));
            check_link(&root.join("packages/ws-a/node_modules/ext-pkg"), &ext);
            assert_eq!(fs::read(ext.join("package.json")).unwrap(), before);
            assert!(!ext.join("ran").exists());
            let bytes = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
            let hidden: Value = serde_json::from_slice(&bytes).unwrap();
            let entry = &hidden["packages"]["../ext-pkg"];
            assert_eq!(entry["version"], "1.0.0");
            assert_eq!(entry["hasInstallScript"] == true, event == "install");
        }
    }
}

// npm/cli 7acc3775 workspaces/arborist/test/isolated-mode.js and
// lib/arborist/rebuild.js: binLinks controls executable creation separately
// from the package link. External builds remain unsupported by default.
#[test]
fn workspace_sibling_executables_require_disabled_bin_links() {
    for bins in [
        json!({"bin":{"probe":"bin/probe.js"}}),
        json!({"directories":{"bin":"bin"}}),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("mono");
        let ext = tmp.path().join("ext-pkg");
        workspace(&root, "file:../../../ext-pkg");
        let mut pkg = bins;
        pkg["name"] = "ext-pkg".into();
        pkg["version"] = "1.0.0".into();
        package(&ext, &pkg);
        fs::create_dir(ext.join("bin")).unwrap();
        let executable = ext.join("bin/probe.js");
        let body = b"#!/usr/bin/env node\r\n";
        fs::write(&executable, body).unwrap();
        let permissions = fs::metadata(&executable).unwrap().permissions();
        let mut arb = Arborist::new(&root).with_install_strategy(InstallStrategy::Linked);
        arb.authorize_directory("file:../ext-pkg").unwrap();
        let modules = root.join("packages/ws-a/node_modules");
        assert_eq!(install(&arb, &[]).unwrap_err().code, "ENOTSUP");
        assert!(!modules.exists());
        let options = ReifyOptions {
            no_bin_links: true,
            ..Default::default()
        };
        install_with(&arb, &[], options).unwrap();
        check_link(&modules.join("ext-pkg"), &ext);
        for dir in [modules, root.join("node_modules")] {
            assert!(dir.join(".bin").symlink_metadata().is_err());
        }
        assert_eq!(fs::read(&executable).unwrap(), body);
        let after = fs::metadata(&executable).unwrap().permissions();
        assert_eq!(after, permissions);
        assert_eq!(fs::read_dir(&ext).unwrap().count(), 2);
        assert_eq!(fs::read_dir(ext.join("bin")).unwrap().count(), 1);
        let manifest = fs::read_to_string(ext.join("package.json")).unwrap();
        assert_eq!(manifest, pkg.to_string());
    }
}

#[test]
fn installed_sibling_requires_a_fresh_grant_and_rejects_retargeting() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("mono");
    let ext = tmp.path().join("ext-pkg");
    let other = tmp.path().join("other");
    workspace(&root, "file:../../../ext-pkg");
    for package_dir in [&ext, &other] {
        package(package_dir, &json!({"name":"ext-pkg","version":"1.0.0"}));
    }
    let fresh = || Arborist::new(&root).with_install_strategy(InstallStrategy::Linked);
    let mut arb = fresh();
    arb.authorize_directory("file:../ext-pkg").unwrap();
    install(&arb, &[]).unwrap();
    let link = root.join("packages/ws-a/node_modules/ext-pkg");
    check_link(&link, &ext);
    assert_eq!(fresh().load_actual().unwrap_err().code, "EINVALIDLOCATION");
    let tree = arb.load_actual().unwrap();
    let node = tree
        .inventory
        .get("packages/ws-a/node_modules/ext-pkg")
        .unwrap();
    assert_eq!(node.target.as_deref(), Some("../ext-pkg"));
    #[cfg(unix)]
    {
        fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&other, &link).unwrap();
    }
    #[cfg(windows)]
    {
        fs::remove_dir(&link).unwrap();
        std::os::windows::fs::symlink_dir(&other, &link).unwrap();
    }
    assert_eq!(arb.load_actual().unwrap_err().code, "EINVALIDLOCATION");
    check_link(&link, &other);
}

#[test]
fn direct_external_hooks_are_reported_without_building_the_target() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    let ext = tmp.path().join("external-pkg");
    package(&root, &json!({"name":"app", "version":"1.0.0"}));
    let hooks = json!({"preinstall":"echo pre > ran","install":"echo ran > ran",
        "postinstall":"echo post > ran","prepare":"echo prepare > ran"});
    package(
        &ext,
        &json!({"name":"external-pkg","version":"1.0.0","scripts":hooks}),
    );
    let before = fs::read(ext.join("package.json")).unwrap();
    let mut arb = Arborist::new(&root).with_install_strategy(InstallStrategy::Linked);
    let arg = "file:../external-pkg";
    arb.authorize_directory(arg).unwrap();
    let tree = arb
        .build_ideal_tree_from_disk(&[arg.into()], |_| unreachable!())
        .unwrap();
    let actual = arb
        .reify_tree(tree, ReifyOptions::default(), |_, _| unreachable!())
        .unwrap();
    assert_eq!(
        actual.unreviewed_scripts,
        vec![json!({
            "name":"external-pkg", "version":"1.0.0","path":ext, "scripts": hooks
        })]
    );
    check_link(&root.join("node_modules/external-pkg"), &ext);
    assert!(!ext.join("ran").exists());
    assert_eq!(fs::read(ext.join("package.json")).unwrap(), before);
    let approved = arb.with_allow_all_scripts(true);
    assert_eq!(
        install(&approved, &[arg.into()]).unwrap_err().code,
        "ENOTSUP"
    );
    assert!(!ext.join("ran").exists());
}

#[test]
fn sibling_review_matches_source_and_honors_explicit_refusal() {
    for (policy, blocked) in [
        (json!({"member":true}), true),
        (json!({"member":false}), true),
        (json!({"file:../member":false}), false),
        (json!({"member@file:../member":false}), false),
        (
            json!({"member@file:../member":true,"file:../member":false}),
            false,
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("app");
        let source = tmp.path().join("member");
        package(
            &root,
            &json!({"name":"app","version":"1.0.0","allowScripts":policy}),
        );
        package(
            &source,
            &json!({"name":"member","version":"1.0.0","scripts":{"install":"echo ran > ran"}}),
        );
        let mut arb = Arborist::new(&root).with_install_strategy(InstallStrategy::Linked);
        let arg = "file:../member";
        arb.authorize_directory(arg).unwrap();
        let tree = arb
            .build_ideal_tree_from_disk(&[arg.into()], |_| unreachable!())
            .unwrap();
        let actual = arb
            .reify_tree(tree, ReifyOptions::default(), |_, _| unreachable!())
            .unwrap();
        assert_eq!(
            actual.unreviewed_scripts.len(),
            usize::from(blocked),
            "{policy}"
        );
        assert!(!source.join("ran").exists());
        check_link(&root.join("node_modules/member"), &source);
    }
}

#[test]
fn approved_sibling_runs_at_its_source_and_rolls_back_publication_on_failure() {
    for fail in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("app");
        let ext = tmp.path().join("member");
        let arg = "file:../member";
        package(
            &root,
            &json!({"name":"app","version":"1.0.0",
            "allowScripts":{(arg):true}}),
        );
        let command = if fail { "exit 7" } else { "echo install>> ran" };
        package(
            &ext,
            &json!({"name":"member","version":"1.0.0",
            "scripts":{"preinstall":"echo pre>> ran","install":command,
                       "postinstall":"echo post>> ran","prepare":"echo prepare>> ran"}}),
        );
        let mut arb = Arborist::new(&root).with_install_strategy(InstallStrategy::Linked);
        arb.authorize_directory(arg).unwrap();
        let result = install(&arb, &[arg.into()]);
        let log = fs::read_to_string(ext.join("ran")).unwrap();
        let lines: Vec<_> = log.lines().collect();
        if fail {
            result.unwrap_err();
            assert_eq!(lines, ["pre"]);
            assert!(root.join("node_modules/member").symlink_metadata().is_err());
            assert!(!root.join("node_modules/.package-lock.json").exists());
        } else {
            result.unwrap();
            assert_eq!(lines, ["pre", "install", "post"]);
            check_link(&root.join("node_modules/member"), &ext);
        }
    }
}

#[test]
fn strict_sibling_review_requires_a_source_key_even_when_the_name_matches() {
    for (policy, reviewed) in [
        (json!({"file:../member":false}), true),
        (json!({"member@file:../member":false}), true),
        (json!({"member":true}), false),
        (json!({"file:../different":true}), false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("app");
        let source = tmp.path().join("member");
        package(
            &root,
            &json!({"name":"app","version":"1.0.0","allowScripts":policy}),
        );
        package(
            &source,
            &json!({"name":"member","version":"1.0.0",
            "scripts":{"prepare":"echo prepared > ran","install":"echo installed > ran"}}),
        );
        let mut arb = Arborist::new(&root).with_install_strategy(InstallStrategy::Linked);
        let arg = "file:../member";
        arb.authorize_directory(arg).unwrap();
        let result = install_with(
            &arb,
            &[arg.into()],
            ReifyOptions {
                strict_allow_scripts: true,
                ..Default::default()
            },
        );
        if reviewed {
            result.unwrap();
            check_link(&root.join("node_modules/member"), &source);
        } else {
            assert_eq!(result.unwrap_err().code, "ESTRICTALLOWSCRIPTS", "{policy}");
            assert!(!root.join("node_modules/member").exists());
        }
        assert!(!source.join("ran").exists());
    }
}

// npm/cli 7acc3775 build-ideal-tree.js #resolveLinks and isolated-mode.js.
// A file link outside the project owns its dependencies independently.
#[test]
fn external_declarations_are_recorded_without_installing_their_dependencies() {
    for member in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("mono");
        let ext = tmp.path().join("ext-pkg");
        let request = "file:../ext-pkg";
        let mut add = Vec::new();
        let consumer = if member {
            workspace(&root, "file:../../../ext-pkg");
            root.join("packages/ws-a")
        } else {
            package(&root, &json!({"name":"mono","version":"1.0.0"}));
            add.push(request.to_owned());
            root.clone()
        };
        let manifest = json!({
            "name":"ext-pkg","version":"1.0.0",
            "dependencies":{"shared":"1.0.0","other":"file:../other"},
            "devDependencies":{"tool":"1.0.0"},
            "optionalDependencies":{"weak":"1.0.0"},
            "peerDependencies":{"peer-only":"1.0.0"},
            "peerDependenciesMeta":{"unlisted":{"optional":true}}
        });
        package(&ext, &manifest);
        // A preexisting installation belongs to the other project.
        let saved = ext.join("node_modules/shared");
        package(&saved, &json!({"name":"shared","version":"2.0.0"}));
        let before = fs::read(saved.join("package.json")).unwrap();
        let mut arb = Arborist::new(&root).with_install_strategy(InstallStrategy::Linked);
        arb.authorize_directory(request).unwrap();
        let tree = arb
            .build_ideal_tree_from_disk(&add, |edge| panic!("unexpected fetch: {edge:?}"))
            .unwrap();
        let target = tree.inventory.get("../ext-pkg").unwrap();
        assert_eq!(target.edges_out.len(), 5);
        assert!(target.edges_out.values().all(|edge| edge.to.is_none()));
        let public = tree.lockfile_v3().unwrap();
        let options = ReifyOptions::default();
        let plan = tree
            .isolated_tree_with_options(&root, options, &Default::default())
            .unwrap();
        assert!(!plan.workspaces.contains("../ext-pkg"));
        assert!(plan.links.keys().all(|path| !path.starts_with("../")));
        assert!(plan.packages.is_empty());
        arb.reify_tree(tree, options, |_, _| panic!("unexpected extraction"))
            .unwrap();
        let link = consumer.join("node_modules/ext-pkg");
        assert!(link.is_symlink());
        assert_eq!(link.canonicalize().unwrap(), ext.canonicalize().unwrap());
        assert_eq!(fs::read(saved.join("package.json")).unwrap(), before);
        assert_eq!(fs::read_dir(ext.join("node_modules")).unwrap().count(), 1);
        assert!(!tmp.path().join("other").exists());
        let bytes = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
        let hidden: Value = serde_json::from_slice(&bytes).unwrap();
        for lock in [public, hidden] {
            let packages = &lock["packages"];
            let entry = &packages["../ext-pkg"];
            for key in [
                "dependencies",
                "devDependencies",
                "optionalDependencies",
                "peerDependencies",
                "peerDependenciesMeta",
            ] {
                assert_eq!(entry[key], manifest[key], "{key}");
            }
            assert!(packages.get("../other").is_none());
            assert!(packages.get("node_modules/shared").is_none());
        }
    }
}

#[test]
fn reinstall_external_declarations_requires_a_fresh_grant_and_refreshes_hidden_lock() {
    for public in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("mono");
        let ext = tmp.path().join("ext-pkg");
        let request = "file:../ext-pkg";
        package(
            &root,
            &json!({"name":"mono","version":"1.0.0","dependencies":{"ext-pkg":request}}),
        );
        let fresh = || Arborist::new(&root).with_install_strategy(InstallStrategy::Linked);
        let modules = root.join("node_modules");
        let hidden = modules.join(".package-lock.json");
        let add = [request.to_owned()];
        for version in ["1.0.0", "2.0.0"] {
            package(
                &ext,
                &json!({"name":"ext-pkg","version":"1.0.0","dependencies":{"leaf":version}}),
            );
            let mut arb = fresh();
            arb.authorize_directory(request).unwrap();
            let tree = arb
                .build_ideal_tree_from_disk(&add, |_| panic!("unexpected fetch"))
                .unwrap();
            let lock = tree.lockfile_v3().unwrap();
            let metadata = &lock["packages"]["../ext-pkg"];
            assert_eq!(metadata["dependencies"]["leaf"], version);
            arb.reify_incremental(tree, ReifyOptions::default(), |_, _| {
                panic!("unexpected extraction")
            })
            .unwrap();
            check_link(&modules.join("ext-pkg"), &ext);
            let bytes = fs::read(&hidden).unwrap();
            let cached: Value = serde_json::from_slice(&bytes).unwrap();
            let entry = &cached["packages"]["../ext-pkg"];
            assert_eq!(entry["dependencies"]["leaf"], version);
            if public {
                let snapshot = serde_json::to_vec(&lock).unwrap();
                fs::write(root.join("package-lock.json"), &snapshot).unwrap();
                arb.load_install_snapshot(&snapshot).unwrap();
                assert!(fresh().load_install_snapshot(&snapshot).is_err());
            }
            let err = fresh()
                .build_ideal_tree_from_disk(&add, |_| panic!("unexpected fetch"))
                .unwrap_err();
            assert_eq!(err.code, "EINVALIDLOCATION");
            assert_eq!(fs::read(&hidden).unwrap(), bytes);
        }
    }
}

// The linked-parity.py populated sibling fixture records npm's external
// removals separately. A consumer grant must not authorize that cleanup.
#[test]
fn incremental_link_preserves_the_siblings_installed_packages_and_local_edits() {
    for version in ["1.0.0", "2.0.0"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("app");
        let sibling = tmp.path().join("member");
        let request = "file:../member";
        package(
            &root,
            &json!({"name":"app","version":"1.0.0","dependencies":{"member":request}}),
        );
        package(
            &sibling,
            &json!({"name":"member","version":"1.0.0","dependencies":{"shared":"1.0.0"}}),
        );
        let modules = sibling.join("node_modules");
        let mut saved = Vec::new();
        for name in ["shared", "unrelated"] {
            let dir = modules.join(name);
            package(&dir, &json!({"name":name,"version":version}));
            fs::write(dir.join("local-edit.txt"), name).unwrap();
            for file in ["package.json", "local-edit.txt"] {
                let path = dir.join(file);
                let bytes = fs::read(&path).unwrap();
                saved.push((path, bytes));
            }
        }

        let add = [request.to_owned()];
        for _ in 0..2 {
            let mut arb = Arborist::new(&root).with_install_strategy(InstallStrategy::Linked);
            arb.authorize_directory(request).unwrap();
            let tree = arb
                .build_ideal_tree_from_disk(&add, |_| panic!("unexpected fetch"))
                .unwrap();
            let lock = tree.lockfile_v3().unwrap();
            arb.reify_incremental(tree, ReifyOptions::default(), |_, _| {
                panic!("unexpected extraction")
            })
            .unwrap();
            fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
            let link = root.join("node_modules/member");
            assert!(link.is_symlink());
            assert_eq!(
                link.canonicalize().unwrap(),
                sibling.canonicalize().unwrap()
            );
            for (path, contents) in &saved {
                assert_eq!(&fs::read(path).unwrap(), contents);
            }
            assert_eq!(fs::read_dir(&modules).unwrap().count(), 2);
        }
    }
}
