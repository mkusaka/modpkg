//! Ports from npm/cli workspaces/arborist/test/arborist/rebuild.js.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::fs;

fn fixture(mut manifest: Value) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("node_modules/dep");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        temp.path().join("package.json"),
        r#"{"name":"project","dependencies":{"dep":"1"}}"#,
    )
    .unwrap();
    manifest["name"] = json!("dep");
    manifest["version"] = json!("1.0.0");
    fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
    temp
}

fn strict() -> ReifyOptions<'static> {
    ReifyOptions {
        strict_allow_scripts: true,
        ..Default::default()
    }
}

#[test]
fn synthetic_node_gyp_install_needs_review() {
    let temp = fixture(json!({}));
    fs::write(temp.path().join("node_modules/dep/binding.gyp"), "{}").unwrap();
    let arb = Arborist::new(temp.path());
    let err = arb.rebuild(strict(), &[]).unwrap_err();
    assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
    assert!(err
        .message
        .contains("dep@1.0.0 (install: node-gyp rebuild)"));
    let report = arb.rebuild(Default::default(), &[]).unwrap();
    assert!(report.scripts_run.is_empty());
    assert_eq!(report.unreviewed, ["node_modules/dep"]);
}

#[test]
fn prepare_only_registry_dependency_needs_no_review() {
    let temp = fixture(json!({"scripts":{"prepare":"echo unused > marker"}}));
    let report = Arborist::new(temp.path()).rebuild(strict(), &[]).unwrap();
    assert!(report.scripts_run.is_empty());
    assert!(!temp.path().join("node_modules/dep/marker").exists());
}

#[test]
fn strict_rebuild_preserves_bin_links() {
    let temp = fixture(json!({"bin":{"dep":"cli.js"}}));
    fs::write(
        temp.path().join("node_modules/dep/cli.js"),
        "module.exports = true\n",
    )
    .unwrap();
    Arborist::new(temp.path()).rebuild(strict(), &[]).unwrap();
    assert!(temp.path().join("node_modules/.bin/dep").is_file());
}

fn workspace_fixture(policy: Value) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let project = json!({"name":"project","workspaces":["packages/*"],"allowScripts":policy});
    let member = json!({"name":"member","version":"1.0.0","scripts":{
        "preinstall":"echo preinstall >> trace",
        "prepare":"echo prepare >> trace",
        "install":"echo install >> trace",
        "postinstall":"echo postinstall >> trace"
    }});
    fs::create_dir_all(root.join("packages/member")).unwrap();
    fs::write(root.join("package.json"), project.to_string()).unwrap();
    fs::write(
        root.join("packages/member/package.json"),
        member.to_string(),
    )
    .unwrap();
    let lock = json!({"lockfileVersion":3,"packages":{
        "":{"name":"project","workspaces":["packages/*"]},
        "packages/member":{"version":"1.0.0","hasInstallScript":true},
        "node_modules/member":{"link":true,"resolved":"packages/member"}
    }});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    temp
}

#[test]
fn named_workspace_scripts_are_owner_managed_in_ci_and_rebuild() {
    for policy in [
        json!({}),
        json!({"file:packages/member":false,"member":false}),
    ] {
        let temp = workspace_fixture(policy);
        let arb = Arborist::new(temp.path());
        let trace = temp.path().join("packages/member/trace");
        for options in [strict(), ReifyOptions::default()] {
            arb.reify_with_options(options, |_, _| panic!("unexpected archive"))
                .unwrap();
            for rebuild in [false, true] {
                if rebuild {
                    let report = arb.rebuild(options, &[]).unwrap();
                    assert!(report.unreviewed.is_empty());
                    assert_eq!(report.scripts_run.len(), 4);
                }
                let events = fs::read_to_string(&trace).unwrap();
                assert_eq!(
                    events.split_whitespace().collect::<Vec<_>>(),
                    ["preinstall", "prepare", "install", "postinstall"]
                );
                fs::remove_file(&trace).unwrap();
            }
            arb.rebuild(
                ReifyOptions {
                    ignore_scripts: true,
                    ..options
                },
                &[],
            )
            .unwrap();
            assert!(!trace.exists());
        }
    }
}

#[test]
fn local_file_link_outside_workspace_still_requires_approval() {
    let temp = workspace_fixture(json!({}));
    let root = temp.path();
    let pkg =
        json!({"name":"project","workspaces":["packages/*"],"dependencies":{"other":"file:other"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::create_dir(root.join("other")).unwrap();
    fs::write(
        root.join("other/package.json"),
        r#"{"name":"other","version":"1.0.0","scripts":{"install":"echo unexpected > marker"}}"#,
    )
    .unwrap();
    let arb = Arborist::new(root);
    let tree = arb
        .build_ideal_tree_at(pkg, None, &[], |_| panic!("unexpected registry"))
        .unwrap();
    fs::write(
        root.join("package-lock.json"),
        tree.lockfile_v3().unwrap().to_string(),
    )
    .unwrap();
    arb.reify(|_, _| panic!("unexpected archive")).unwrap();
    let error = arb.rebuild(strict(), &[]).unwrap_err();
    assert_eq!(error.code, "ESTRICTALLOWSCRIPTS");
    assert!(error.message.contains("node_modules/other"));
    assert!(!error.message.contains("node_modules/member"));
    assert!(!root.join("other/marker").exists());
}

#[cfg(unix)]
#[test]
fn wrong_workspace_link_destination_is_not_owner_managed() {
    let temp = workspace_fixture(json!({}));
    let root = temp.path();
    fs::create_dir(root.join("node_modules")).unwrap();
    fs::create_dir(root.join("other")).unwrap();
    fs::write(
        root.join("other/package.json"),
        r#"{"name":"member","version":"1.0.0","scripts":{"install":"echo unexpected > marker"}}"#,
    )
    .unwrap();
    std::os::unix::fs::symlink("../other", root.join("node_modules/member")).unwrap();
    let arb = Arborist::new(root);
    let report = arb.rebuild(Default::default(), &[]).unwrap();
    assert!(report.scripts_run.is_empty());
    assert_eq!(
        arb.rebuild(strict(), &[]).unwrap_err().code,
        "ESTRICTALLOWSCRIPTS"
    );
    assert!(!root.join("other/marker").exists());
}
