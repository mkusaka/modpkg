//! Strict late manifest failures in npm/cli test/arborist/rebuild.js.
#[path = "support/native_stub.rs"]
mod native;
use modpkg_arborist::{Arborist, InstallStrategy, ReifyOptions, Shrinkwrap};
use serde_json::{json, Value};
use std::{fs, path::Path};

const DEP: &str = "node_modules/dep";

fn lock(version: &str, optional: bool) -> Value {
    let section = if optional {
        "optionalDependencies"
    } else {
        "dependencies"
    };
    let root = json!({"name":"project","version":"1.0.0",(section):{"dep":version}});
    let url = format!("https://registry.npmjs.org/dep/-/dep-{version}.tgz");
    // A local extractor stands in for pacote. Supply the digest required by
    // the native frozen-lock validator in addition to the upstream URL.
    let mut dep = json!({
        "version":version,"resolved":url,
        "integrity":"sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU="
    });
    if optional {
        dep["optional"] = true.into();
    }
    json!({"name":"project","version":"1.0.0","lockfileVersion":3,"packages":{"":root,(DEP):dep}})
}

fn write_project(root: &Path, data: &Value) {
    let manifest = data["packages"][""].to_string();
    fs::write(root.join("package.json"), manifest).unwrap();
    fs::write(root.join("package-lock.json"), data.to_string()).unwrap();
}

fn strict() -> ReifyOptions<'static> {
    ReifyOptions {
        strict_allow_scripts: true,
        ..Default::default()
    }
}

#[test]
fn linked_failed_optional_is_not_reinspected() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let data = lock("1.0.0", true);
    write_project(root, &data);
    let mut calls = 0;
    let tree = Arborist::new(root)
        .with_install_strategy(InstallStrategy::Linked)
        .reify_with_options(strict(), |node, dest| {
            assert_eq!(node.location, DEP);
            calls += 1;
            fs::write(dest.join("binding.gyp"), "{}").unwrap();
            fs::write(dest.join("package.json"), "{").unwrap();
            Ok(())
        })
        .unwrap();
    assert_eq!(calls, 1);
    assert!(tree.inventory.get(DEP).is_none());
    assert!(tree.unreviewed_scripts.is_empty());
    assert!(root.join(DEP).symlink_metadata().is_err());
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        data.to_string()
    );
}

#[test]
fn required_or_misidentified_dependencies_are_not_suppressed() {
    for optional in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write_project(root, &lock("1.0.0", optional));
        let err = Arborist::new(root)
            .with_install_strategy(InstallStrategy::Linked)
            .reify_with_options(strict(), |_, dest| {
                let manifest = if optional {
                    r#"{"name":"other","version":"1.0.0"}"#
                } else {
                    "{"
                };
                fs::write(dest.join("package.json"), manifest).unwrap();
                Ok(())
            })
            .unwrap_err();
        let expected = if optional {
            "EINVALIDPACKAGEDATA"
        } else {
            "EJSONPARSE"
        };
        assert_eq!(err.code, expected);
        assert!(!root.join(DEP).exists());
    }
}

#[test]
fn late_strict_upgrade_preserves_the_old_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let original = lock("1.0.0", false);
    write_project(root, &original);
    let dir = root.join(DEP);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("package.json"),
        r#"{"name":"dep","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(dir.join("old.txt"), "keep").unwrap();
    let next = Shrinkwrap::from_json(lock("2.0.0", false)).unwrap();
    let ideal = Arborist::load_from_shrinkwrap(next, None).unwrap();
    // The native installer owns one staging directory per transaction. Its
    // synchronous rollback has no concurrent removals to instrument.
    let mut extracted = 0;
    let err = Arborist::new(root)
        .reify_tree(ideal, strict(), |_, dest| {
            extracted += 1;
            fs::write(
                dest.join("package.json"),
                r#"{"name":"dep","version":"2.0.0"}"#,
            )
            .unwrap();
            fs::write(dest.join("binding.gyp"), "{}").unwrap();
            Ok(())
        })
        .unwrap_err();
    assert_eq!(extracted, 1);
    assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
    assert_eq!(fs::read_to_string(dir.join("old.txt")).unwrap(), "keep");
    assert!(!dir.join("binding.gyp").exists());
    assert_eq!(
        fs::read_to_string(root.join("package-lock.json")).unwrap(),
        original.to_string()
    );
}

// npm/cli workspaces/arborist/test/arborist/rebuild.js:1156. The third
// case injects a failed restore directly at workspace_modules::publish.
fn linked_upgrade(broken: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let original = lock("1.0.0", false);
    write_project(root, &original);
    let arb = Arborist::new(root).with_install_strategy(InstallStrategy::Linked);
    arb.reify_with_options(strict(), |_, dest| {
        let pkg = json!({"name":"dep","version":"1.0.0"});
        fs::write(dest.join("package.json"), pkg.to_string()).unwrap();
        Ok(())
    })
    .unwrap();
    let link = root.join(DEP);
    let previous = link.read_link().unwrap();
    let public = fs::read(root.join("package-lock.json")).unwrap();
    let manifest = fs::read(root.join("package.json")).unwrap();
    let hidden = fs::read(root.join("node_modules/.package-lock.json")).unwrap();
    if broken {
        let target = link.canonicalize().unwrap();
        assert!(target.starts_with(root.canonicalize().unwrap()));
        fs::remove_dir_all(target).unwrap();
    }
    let next = Shrinkwrap::from_json(lock("2.0.0", false)).unwrap();
    let ideal = Arborist::load_from_shrinkwrap(next, None).unwrap();
    let mut extracted = 0;
    let err = arb
        .reify_tree(ideal, strict(), |node, dest| {
            assert_eq!(node.version(), "2.0.0");
            extracted += 1;
            let pkg = json!({"name":"dep","version":"2.0.0"});
            fs::write(dest.join("package.json"), pkg.to_string()).unwrap();
            fs::write(dest.join("binding.gyp"), "{}").unwrap();
            Ok(())
        })
        .unwrap_err();
    assert_eq!(extracted, 1);
    assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
    assert_eq!(link.read_link().unwrap(), previous);
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), public);
    assert_eq!(fs::read(root.join("package.json")).unwrap(), manifest);
    let cache = root.join("node_modules/.package-lock.json");
    assert_eq!(fs::read(cache).unwrap(), hidden);
    if broken {
        assert!(!link.exists());
    } else {
        let bytes = fs::read(link.join("package.json")).unwrap();
        let pkg: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(pkg["version"], "1.0.0");
    }
}

#[test]
fn strict_upgrade_restores_link() {
    linked_upgrade(false);
}

#[test]
fn strict_upgrade_restores_dangling_link() {
    linked_upgrade(true);
}

#[test]
fn linked_missing_store_manifest_skips_only_optional_packages() {
    for optional in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let data = lock("1.0.0", optional);
        write_project(root, &data);
        let result = Arborist::new(root)
            .with_install_strategy(InstallStrategy::Linked)
            .reify_with_options(strict(), |_, dest| {
                fs::write(dest.join("binding.gyp"), "{}").unwrap();
                Ok(())
            });
        if optional {
            let tree = result.unwrap();
            assert!(tree.inventory.get(DEP).is_none());
            assert!(tree.unreviewed_scripts.is_empty());
        } else {
            assert_eq!(result.unwrap_err().code, "EIO");
        }
        assert!(root.join(DEP).symlink_metadata().is_err());
        let public = fs::read_to_string(root.join("package-lock.json")).unwrap();
        assert_eq!(public, data.to_string());
    }
}

#[test]
fn linked_optional_dangling_manifest_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_project(root, &lock("1.0.0", true));
    let err = Arborist::new(root)
        .with_install_strategy(InstallStrategy::Linked)
        .reify_with_options(strict(), |_, dest| {
            let path = dest.join("package.json");
            #[cfg(unix)]
            std::os::unix::fs::symlink("missing", path).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_file("missing", path).unwrap();
            Ok(())
        })
        .unwrap_err();
    assert_eq!(err.code, "EIO");
    assert!(root.join(DEP).symlink_metadata().is_err());
}

// npm/cli rebuild.js:886 and :917 retain a previously loaded actual tree.
// A fresh rebuild in mod verifies the installed manifest again. Even an
// approved registry name cannot authorize a build using stale metadata.
#[test]
fn native_approval_does_not_survive_a_lost_identity() {
    for missing in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dir = root.join(DEP);
        fs::create_dir_all(&dir).unwrap();
        let project = json!({"name":"project","dependencies":{"dep":"1"}});
        fs::write(root.join("package.json"), project.to_string()).unwrap();
        let manifest = dir.join("package.json");
        let pkg = json!({"name":"dep","version":"1.0.0"});
        fs::write(&manifest, pkg.to_string()).unwrap();
        native::native_stub(&dir);
        if missing {
            let hidden = json!({
                "name":"project","lockfileVersion":3,"packages":{(DEP):{
                    "version":"1.0.0","resolved":"https://registry.npmjs.org/dep/-/dep-1.0.0.tgz"
                }}
            });
            let cache = root.join("node_modules/.package-lock.json");
            fs::write(cache, hidden.to_string()).unwrap();
        }
        let arb = Arborist::new(root).with_script_policy(json!({"dep":true}));
        let loaded = arb.load_actual().unwrap();
        assert_eq!(loaded.inventory.get(DEP).unwrap().version(), "1.0.0");
        if missing {
            fs::remove_file(&manifest).unwrap();
        } else {
            fs::write(&manifest, "{").unwrap();
        }
        let err = arb.rebuild(strict(), &[]).unwrap_err();
        let expected = if missing { "ENOENT" } else { "EJSONPARSE" };
        assert_eq!(err.code, expected);
        assert!(!dir.join("probe.json").exists());
    }
}

#[test]
fn approved_locked_native_dependency_runs_with_current_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_project(root, &lock("1.0.0", false));
    let dir = root.join(DEP);
    fs::create_dir_all(&dir).unwrap();
    let pkg = json!({"name":"dep","version":"1.0.0"});
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    native::native_stub(&dir);
    let arb = Arborist::new(root).with_script_policy(json!({"dep":true}));
    let report = arb.rebuild(strict(), &[]).unwrap();
    assert_eq!(report.scripts_run.len(), 1);
    native::assert_native(&dir);
}
