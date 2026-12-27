//! Bundle traversal and trash-list ports from test/arborist/rebuild.js.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::{fs, path::Path};

const A: &str = "@isaacs/testing-rebuild-bundle-a";
const B: &str = "@isaacs/testing-rebuild-bundle-b";
const PARENT: &str = "@isaacs/testing-rebuild-bundle-parent";
const PAYLOAD: &str =
    "node_modules/@isaacs/testing-rebuild-bundle-a/node_modules/@isaacs/testing-rebuild-bundle-b";

fn manifest(path: &Path, pkg: Value) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
}

fn bundled() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let modules = root.join("node_modules");
    manifest(
        root,
        json!({"name":"@isaacs/testing-rebuild-bundle-reified","version":"1.0.0",
            "dependencies":{(PARENT):""},"files":[]}),
    );
    manifest(
        &modules.join(PARENT),
        json!({"name":PARENT,"version":"1.0.0","dependencies":{(A):""}}),
    );
    manifest(
        &modules.join(A),
        json!({"name":A,"version":"1.0.1","dependencies":{(B):""},"bundleDependencies":[B]}),
    );
    manifest(
        &root.join(PAYLOAD),
        json!({"name":B,"version":"1.0.1","scripts":{
            "install":"node -e \"require('fs').writeFileSync('cwd', process.cwd())\""
        }}),
    );
    assert!(!root.join(PAYLOAD).join("cwd").exists());
    tmp
}

fn arb(root: &Path) -> Arborist {
    Arborist::new(root).with_allow_all_scripts(true)
}

fn assert_ran(root: &Path) {
    let dir = root.join(PAYLOAD);
    let cwd = fs::read_to_string(dir.join("cwd")).unwrap();
    assert_eq!(
        Path::new(&cwd).canonicalize().unwrap(),
        dir.canonicalize().unwrap()
    );
}

#[test]
fn rebuild_bundled_deps() {
    let tmp = bundled();
    arb(tmp.path()).rebuild(Default::default(), &[]).unwrap();
    assert_ran(tmp.path());
}

#[test]
fn include_named_carrier_payload() {
    let tmp = bundled();
    let arb = arb(tmp.path());
    arb.rebuild(Default::default(), &[B.into()]).unwrap();
    assert!(!tmp.path().join(PAYLOAD).join("cwd").exists());
    arb.rebuild(Default::default(), &[A.into()]).unwrap();
    assert_ran(tmp.path());
}

#[test]
fn no_bundle_traversal() {
    let tmp = bundled();
    arb(tmp.path())
        .rebuild_with_bundles(Default::default(), &[A.into()], false)
        .unwrap();
    assert!(!tmp.path().join(PAYLOAD).join("cwd").exists());
}

#[test]
fn skip_removed_scripts() {
    let tmp = bundled();
    let report = arb(tmp.path())
        .rebuild_with_removals(Default::default(), &[PAYLOAD], false, |_, _| None)
        .unwrap();
    assert!(report.scripts_run.is_empty());
    assert!(!tmp.path().join(PAYLOAD).join("cwd").exists());
}

#[test]
fn skip_removed_bins() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(
        root,
        json!({"name":"@isaacs/dep-installed-without-bin-link",
            "dependencies":{"semver":"^7.3.2","mkdirp":"^1.0.4"}}),
    );
    for (name, version, bin) in [
        ("mkdirp", "1.0.4", "bin/cmd.js"),
        ("semver", "7.3.2", "bin/semver.js"),
    ] {
        let path = root.join("node_modules").join(name);
        manifest(&path, json!({"name":name,"version":version,"bin":bin}));
        fs::create_dir(path.join("bin")).unwrap();
        fs::write(path.join(bin), "#!/usr/bin/env node\n").unwrap();
    }
    arb(root)
        .rebuild_with_removals(
            Default::default(),
            &["node_modules/mkdirp"],
            true,
            |_, _| None,
        )
        .unwrap();
    assert!(root.join("node_modules/.bin/semver").is_file());
    assert!(!root.join("node_modules/.bin/mkdirp").exists());
}

fn preinstall_project(optional: bool) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dep = root.join("node_modules/dep");
    let key = if optional {
        "optionalDependencies"
    } else {
        "dependencies"
    };
    manifest(root, json!({"name":"project",(key):{"dep":"1"}}));
    let cmd = if optional { "exit 1" } else { "exit 0" };
    manifest(
        &dep,
        json!({"name":"dep","version":"1.0.0","bin":{"dep":"bin.js"},
            "scripts":{"preinstall":cmd,"postinstall":"echo ran > marker"}}),
    );
    fs::write(dep.join("bin.js"), "#!/usr/bin/env node\n").unwrap();
    tmp
}

#[test]
fn preinstall_marks_dependency_for_removal() {
    let tmp = preinstall_project(false);
    let report = arb(tmp.path())
        .rebuild_with_removals(Default::default(), &[], false, |location, event| {
            assert_eq!(event, "preinstall");
            assert_eq!(location, "node_modules/dep");
            Some(location.to_owned())
        })
        .unwrap();
    assert_eq!(report.scripts_run.len(), 1);
    assert!(!tmp.path().join("node_modules/.bin/dep").exists());
    assert!(!tmp.path().join("node_modules/dep/marker").exists());
}

#[test]
fn failed_optional_preinstall_skips_links_and_subsequent_scripts() {
    let tmp = preinstall_project(true);
    let report = arb(tmp.path())
        .rebuild_handling_optional(Default::default())
        .unwrap();
    assert_eq!(report.run_log[1][4]["code"], 1);
    assert!(report.scripts_run.is_empty());
    assert!(tmp.path().join("node_modules/dep/bin.js").is_file());
    assert!(!tmp.path().join("node_modules/.bin/dep").exists());
    assert!(!tmp.path().join("node_modules/dep/marker").exists());
}

fn strict() -> ReifyOptions<'static> {
    ReifyOptions {
        strict_allow_scripts: true,
        ..Default::default()
    }
}

#[test]
fn nested_payload_in_root_bundle() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(
        root,
        json!({"name":"project","dependencies":{"carrier":"1"},"bundleDependencies":["carrier"]}),
    );
    let carrier = root.join("node_modules/carrier");
    manifest(
        &carrier,
        json!({"name":"carrier","version":"1.0.0","dependencies":{"native":"1"},
            "bundleDependencies":["native"],"scripts":{"install":"echo ran > marker"}}),
    );
    let native = carrier.join("node_modules/native");
    manifest(&native, json!({"name":"native","version":"1.0.0"}));
    fs::write(native.join("binding.gyp"), "{}").unwrap();
    let report = Arborist::new(root)
        .with_script_policy(json!({"carrier":true,"native":true}))
        .rebuild(strict(), &[])
        .unwrap();
    assert!(report.scripts_run.is_empty());
    assert!(!carrier.join("marker").exists());
}

#[test]
fn recorded_payload() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(root, json!({"name":"project","dependencies":{"dep":"1"}}));
    let loc = "node_modules/dep";
    manifest(
        &root.join(loc),
        json!({"name":"dep","version":"1.0.0","scripts":{"install":"echo ran > marker"}}),
    );
    let report = Arborist::new(root)
        .rebuild_with_payloads(strict(), &[loc])
        .unwrap();
    assert!(report.scripts_run.is_empty());
    assert!(!root.join(loc).join("marker").exists());
}

#[test]
fn payload_ancestry_uses_components() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(
        root,
        json!({"name":"project","dependencies":{"carrier":"1"}}),
    );
    let carrier = root.join("node_modules/carrier");
    manifest(
        &carrier,
        json!({"name":"carrier","version":"1.0.0","dependencies":{"dep":"1"}}),
    );
    manifest(
        &carrier.join("node_modules/dep"),
        json!({"name":"dep","version":"1.0.0","scripts":{"install":"echo ran > marker"}}),
    );
    let arb = Arborist::new(root);
    arb.rebuild_with_payloads(strict(), &["node_modules/carrier"])
        .unwrap();
    let err = arb
        .rebuild_with_payloads(strict(), &["node_modules/carrier-other"])
        .unwrap_err();
    assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
    assert!(!carrier.join("node_modules/dep/marker").exists());
}
