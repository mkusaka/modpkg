//! Reduced local fixtures from npm/cli workspaces/arborist/test/arborist/rebuild.js.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::json;
use std::fs;

const BUNDLE: &str = "node_modules/parent/node_modules/child";

fn bundle() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir_all(root.join(BUNDLE)).unwrap();
    let pkg = json!({"name":"root","dependencies":{"parent":"1"},"allowScripts":{"child":true}});
    let parent = json!({"name":"parent","version":"1.0.0","dependencies":{"child":"1"},"bundleDependencies":["child"]});
    let child = json!({"name":"child","version":"1.0.0","scripts":{"postinstall":"echo ran > cwd"},"bin":{"child":"cli.js"}});
    for (location, manifest) in [
        ("", &pkg),
        ("node_modules/parent", &parent),
        (BUNDLE, &child),
    ] {
        fs::write(
            root.join(location).join("package.json"),
            manifest.to_string(),
        )
        .unwrap();
    }
    fs::write(root.join(BUNDLE).join("cli.js"), "#!/usr/bin/env node\n").unwrap();
    fs::write(root.join("package-lock.json"),json!({"lockfileVersion":3,"packages":{"":pkg,"node_modules/parent":parent,(BUNDLE):{"version":"1.0.0","inBundle":true,"hasInstallScript":true}}}).to_string()).unwrap();
    temp
}

#[test]
fn ignored_bundle_scripts_with_and_without_bin_links() {
    for no_bin_links in [false, true] {
        let tmp = bundle();
        let dir = tmp.path().join(BUNDLE);
        assert!(!dir.join("cwd").exists());
        let report = Arborist::new(tmp.path())
            .rebuild(
                ReifyOptions {
                    ignore_scripts: true,
                    no_bin_links,
                    ..Default::default()
                },
                &[],
            )
            .unwrap();
        assert!(report.scripts_run.is_empty());
        assert!(report.unreviewed.is_empty());
        assert!(!dir.join("cwd").exists());
        assert_eq!(
            dir.parent().unwrap().join(".bin/child").is_file(),
            !no_bin_links
        );
    }
}

#[test]
fn bundled_script_cannot_be_allowlisted() {
    let tmp = bundle();
    let file = tmp.path().join(BUNDLE).join("cwd");
    assert!(!file.exists());
    let report = Arborist::new(tmp.path())
        .rebuild(Default::default(), &[])
        .unwrap();
    // Bundled scripts are excluded from advisory reporting and execution.
    assert!(report.unreviewed.is_empty());
    assert!(report.unreviewed_scripts.is_empty());
    assert!(report.scripts_run.is_empty());
    assert!(!file.exists());
}

#[test]
fn script_deny_does_not_exclude_allowed_sibling() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"root","devDependencies":{"devdep":"1","devopt":"1"},"allowScripts":{"devdep":false,"devopt":true}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let mut lock = json!({"lockfileVersion":3,"packages":{"":pkg}});
    for name in ["devdep", "devopt"] {
        let loc = format!("node_modules/{name}");
        let dir = root.join(&loc);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("package.json"),
            json!({"name":name,"version":"1.0.0","scripts":{"postinstall":"echo ran > env"}})
                .to_string(),
        )
        .unwrap();
        lock["packages"][loc] = json!({"version":"1.0.0","integrity":"sha1-2jmj7l5rSw0yVb/vlWAYkK/YBwk=","resolved":format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz"),"dev":true,"hasInstallScript":true});
    }
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let report = Arborist::new(root)
        .rebuild(Default::default(), &[])
        .unwrap();
    assert!(report.unreviewed.is_empty());
    assert!(!root.join("node_modules/devdep/env").exists());
    assert!(root.join("node_modules/devopt/env").is_file());
}

#[test]
fn missing_nested_bundle_manifest_is_skipped() {
    let temp = bundle();
    let dir = temp.path().join(BUNDLE);
    fs::remove_file(dir.join("package.json")).unwrap();
    assert!(!dir.join("cwd").exists());
    let report = Arborist::new(temp.path())
        .rebuild(Default::default(), &[])
        .unwrap();
    assert!(report.scripts_run.is_empty());
    assert!(!dir.join("cwd").exists());
    assert!(!dir.parent().unwrap().join(".bin/child").exists());
}

#[test]
fn missing_non_bundled_manifest_is_still_an_error() {
    let temp = bundle();
    fs::remove_file(temp.path().join("node_modules/parent/package.json")).unwrap();
    let err = Arborist::new(temp.path())
        .rebuild(Default::default(), &[])
        .unwrap_err();
    assert_eq!(err.code, "ENOENT");
}
