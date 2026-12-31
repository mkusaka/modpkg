//! npm 12.2.3 install --offline --package-lock-only --lockfile-version=1,2.
//! v1 retains link targets and requires but omits names and versions.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::{json, Value};
use std::fs;

fn fixture(root: Value, demo: Value, deps: Value) -> (tempfile::TempDir, Arborist) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::create_dir_all(path.join("packages/demo")).unwrap();
    fs::write(path.join("package.json"), root.to_string()).unwrap();
    fs::write(path.join("packages/demo/package.json"), demo.to_string()).unwrap();
    fs::write(path.join("package-lock.json"),json!({"name":"app","version":"2.0.0","lockfileVersion":1,"requires":true,"dependencies":deps}).to_string()).unwrap();
    let arb = Arborist::new(path);
    (dir, arb)
}

#[test]
fn aliases_and_direct_links_recover_the_target_manifest() {
    for (field, name, spec, manifest_name) in [
        ("dependencies", "demo", "file:./packages/demo", "demo"),
        ("devDependencies", "alias", "file:packages/demo", "demo"),
        ("devDependencies", "alias", "file:packages/demo", "other"),
    ] {
        let deps = json!({(name):{"version":"file:packages/demo"}});
        let (dir, arb) = fixture(
            json!({"name":"app","version":"2.0.0",(field):{(name):spec}}),
            json!({"name":manifest_name,"version":"1.2.3"}),
            deps.clone(),
        );
        let lock = Shrinkwrap::load(dir.path()).unwrap();
        let loc = format!("node_modules/{name}");
        assert_eq!(
            lock.packages[&loc],
            json!({"resolved":"packages/demo","link":true})
        );
        let tree = arb.frozen_tree().unwrap();
        let target = tree.inventory.get("packages/demo").unwrap();
        assert_eq!(target.package_name(), manifest_name);
        assert_eq!(target.version.as_deref(), Some("1.2.3"));
        for version in [1, 2] {
            let data = tree.lockfile_with_version(Some(version)).unwrap();
            assert_eq!(data["dependencies"], deps);
            if version == 2 {
                assert_eq!(data["packages"]["packages/demo"]["version"], "1.2.3");
                // A replayed link uses its target directory for name inference.
                // Only a manifest name different from that directory survives.
                let entry = &data["packages"]["packages/demo"];
                let expected = (manifest_name != "demo").then(|| json!(manifest_name));
                assert_eq!(entry.get("name"), expected.as_ref());
                let hidden = tree.hidden_lockfile().unwrap();
                assert_eq!(&hidden["packages"]["packages/demo"], entry);
                assert_eq!(
                    entry.get("dev"),
                    (field == "devDependencies").then(|| json!(true)).as_ref()
                );
                if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
                    let result = std::process::Command::new("node")
                        .arg(std::path::absolute(oracle).unwrap())
                        .args([
                            "install",
                            "--offline",
                            "--ignore-scripts",
                            "--no-audit",
                            "--no-fund",
                            "--package-lock-only",
                            "--lockfile-version=2",
                        ])
                        .env("HOME", dir.path())
                        .env("npm_config_cache", dir.path().join("cache"))
                        .current_dir(dir.path())
                        .output()
                        .unwrap();
                    assert!(result.status.success(), "{result:?}");
                    let bytes = fs::read(dir.path().join("package-lock.json")).unwrap();
                    let reference: Value = serde_json::from_slice(&bytes).unwrap();
                    let npm = &reference["packages"]["packages/demo"];
                    assert_eq!(entry, npm);
                }
            }
        }
    }
}

#[test]
fn workspace_links_restore_hoisted_requires() {
    let deps = json!({"child":{"version":"file:packages/child"},"demo":{"version":"file:packages/demo","requires":{"child":"^1"}}});
    let (dir, arb) = fixture(
        json!({"name":"app","version":"2.0.0","workspaces":["packages/*"]}),
        json!({"name":"demo","version":"1.2.3","dependencies":{"child":"^1"}}),
        deps.clone(),
    );
    fs::create_dir_all(dir.path().join("packages/child")).unwrap();
    fs::write(
        dir.path().join("packages/child/package.json"),
        r#"{"name":"child","version":"1.0.0"}"#,
    )
    .unwrap();
    let tree = arb.frozen_tree().unwrap();
    for version in [1, 2] {
        assert_eq!(
            tree.lockfile_with_version(Some(version)).unwrap()["dependencies"],
            deps
        );
    }
    fs::write(
        dir.path().join("packages/demo/package.json"),
        r#"{"name":"demo","version":"1.2.3","dependencies":{"child":"^2"}}"#,
    )
    .unwrap();
    assert_eq!(arb.frozen_tree().unwrap_err().code, "EUSAGE");
}

#[test]
fn link_target_must_be_declared_and_safe() {
    for source in [
        "file:../escape",
        "file:/absolute",
        "file:C:/demo",
        "file:node_modules/x",
        "file:.git",
        "file:packages/../demo",
    ] {
        assert!(
            Shrinkwrap::from_json(
                json!({"lockfileVersion":1,"dependencies":{"demo":{"version":source}}})
            )
            .is_err(),
            "{source}"
        );
    }
    let (_dir, arb) = fixture(
        json!({"name":"app","version":"2.0.0"}),
        json!({"name":"demo","version":"1.2.3"}),
        json!({"demo":{"version":"file:packages/demo"}}),
    );
    assert!(arb.frozen_tree().is_err());
}

#[cfg(unix)]
#[test]
fn directory_link_rejects_symlinked_manifest() {
    let (dir, arb) = fixture(
        json!({"name":"app","version":"2.0.0","dependencies":{"demo":"file:packages/demo"}}),
        json!({"name":"demo","version":"1.2.3"}),
        json!({"demo":{"version":"file:packages/demo"}}),
    );
    let pkg = dir.path().join("packages/demo/package.json");
    let other = dir.path().join("elsewhere");
    fs::rename(&pkg, &other).unwrap();
    std::os::unix::fs::symlink(other, pkg).unwrap();
    assert_eq!(arb.frozen_tree().unwrap_err().code, "EINVALIDLOCATION");
}

#[test]
fn nested_workspace_children_are_encoded_under_the_link() {
    let child = json!({"version":"1.2.3","integrity":"sha512-fixture","resolved":"https://registry.npmjs.org/nested/-/nested-1.2.3.tgz"});
    let deps = json!({"demo":{"version":"file:packages/demo","requires":{"nested":"^1"},"dependencies":{"nested":child}}});
    let (_dir, arb) = fixture(
        json!({"name":"app","version":"2.0.0","workspaces":["packages/*"]}),
        json!({"name":"demo","version":"1.2.3","dependencies":{"nested":"^1"}}),
        deps.clone(),
    );
    let tree = arb.frozen_tree().unwrap();
    assert!(tree
        .inventory
        .get("packages/demo/node_modules/nested")
        .is_some());
    for version in [1, 2] {
        let lock = tree.lockfile_with_version(Some(version)).unwrap();
        assert_eq!(lock["dependencies"], deps);
    }
}

#[test]
fn workspace_backlink_stops_at_the_first_repeated_target() {
    let member = json!({"version":"file:packages/demo","requires":{"app":"file:../.."}});
    let deps = json!({
        "app":{"version":"file:","requires":{"demo":"file:packages/demo"},"dependencies":{"demo":member}},
        "demo":member
    });
    let (_dir, arb) = fixture(
        json!({"name":"app","version":"2.0.0","workspaces":["packages/*"]}),
        json!({"name":"demo","version":"1.2.3","dependencies":{"app":"file:../../"}}),
        deps.clone(),
    );
    let tree = arb.frozen_tree().unwrap();
    for version in [1, 2] {
        let lock = tree.lockfile_with_version(Some(version)).unwrap();
        assert_eq!(lock["dependencies"], deps);
    }
}

#[test]
fn inspection_uses_live_registry_declarations_without_replacing_install_pins() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("library")).unwrap();
    let manifest = json!({"name":"root","dependencies":{"alias":"file:./library"}});
    std::fs::write(root.join("package.json"), manifest.to_string()).unwrap();
    let live = json!({"name":"actual","version":"1.0.0","devDependencies":{"helper":"^1"}});
    std::fs::write(root.join("library/package.json"), live.to_string()).unwrap();
    for known in [json!({}), json!({"helper":"^2"}), json!({"old":"1"})] {
        let bytes = json!({"name":"root","lockfileVersion":1,"requires":true,
            "dependencies":{"alias":{"version":"file:./library","requires":known}}})
        .to_string();
        std::fs::write(root.join("package-lock.json"), &bytes).unwrap();
        let read_only = Shrinkwrap::load_for_inspection(root).unwrap();
        assert_eq!(
            read_only.packages["library"]["devDependencies"],
            live["devDependencies"]
        );
        assert!(read_only.packages["library"].get("dependencies").is_none());
        let installed = Shrinkwrap::load(root).unwrap();
        assert_eq!(
            installed.packages["library"]["devDependencies"].get("helper"),
            known.get("helper")
        );
        assert_eq!(
            installed.packages["library"]["dependencies"].get("old"),
            known.get("old")
        );
        assert_eq!(
            std::fs::read_to_string(root.join("package-lock.json")).unwrap(),
            bytes
        );
    }
}
