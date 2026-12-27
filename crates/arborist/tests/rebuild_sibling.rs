//! npm/cli workspaces/arborist/test/arborist/rebuild.js:1783,2136 (#2905).
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::fs;

fn setup(spec: &str, name: &str) -> (tempfile::TempDir, Arborist) {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    let sibling = temp.path().join("foo");
    fs::create_dir_all(project.join("node_modules")).unwrap();
    fs::create_dir(&sibling).unwrap();
    let root = json!({
        "name":"my-project","version":"1.0.0","dependencies":{"foo":spec},
        "allowScripts":{"file:../foo":true}
    });
    fs::write(project.join("package.json"), root.to_string()).unwrap();
    let pkg = json!({
        "name":name,"version":"1.0.0",
        "scripts":{"postinstall":r#"node -e "require('fs').appendFileSync('ran', 'ok')""#}
    });
    fs::write(sibling.join("package.json"), pkg.to_string()).unwrap();
    let link = project.join("node_modules/foo");
    #[cfg(unix)]
    std::os::unix::fs::symlink("../../foo", link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&sibling, link).unwrap();
    (temp, Arborist::new(project))
}

#[test]
fn linked_dep_postinstall_runs_once() {
    let (temp, arb) = setup("file:../foo", "foo");
    let report = arb
        .with_rebuild_sibling(temp.path().join("foo").canonicalize().unwrap())
        .with_allow_all_scripts(true)
        .rebuild(Default::default(), &[])
        .unwrap();
    assert_eq!(report.scripts_run.len(), 1);
    assert_eq!(report.scripts_run[0].0, "node_modules/foo");
    assert_eq!(report.scripts_run[0].1, "postinstall");
    assert_eq!(report.script_results[0]["pkg"]["name"], "foo");
    let marker = temp.path().join("foo/ran");
    assert_eq!(fs::read_to_string(marker).unwrap(), "ok");
}

#[test]
fn linked_dep_ignore_scripts_runs_nothing() {
    let (temp, arb) = setup("file:../foo", "foo");
    let options = ReifyOptions {
        ignore_scripts: true,
        ..Default::default()
    };
    let arb = arb.with_rebuild_sibling(temp.path().join("foo").canonicalize().unwrap());
    let report = arb.rebuild(options, &[]).unwrap();
    assert!(report.scripts_run.is_empty());
    assert!(!temp.path().join("foo/ran").exists());
    assert_eq!(arb.load_actual().unwrap_err().code, "EINVALIDLOCATION");
}

#[test]
fn sibling_cannot_obtain_permission_from_the_project() {
    let (temp, arb) = setup("file:../foo", "foo");
    let err = arb.rebuild(Default::default(), &[]).unwrap_err();
    assert_eq!(err.code, "EINVALIDLOCATION");
    assert!(!temp.path().join("foo/ran").exists());
}

#[test]
fn mismatched_link_or_manifest_remains_outside_the_project() {
    for (spec, name) in [
        ("file:../other", "foo"),
        ("file:../foo", "other"),
        ("1", "foo"),
    ] {
        let (temp, arb) = setup(spec, name);
        let err = arb
            .with_rebuild_sibling(temp.path().join("foo").canonicalize().unwrap())
            .with_allow_all_scripts(true)
            .rebuild(Default::default(), &[])
            .unwrap_err();
        assert_eq!(err.code, "EINVALIDLOCATION");
        assert!(!temp.path().join("foo/ran").exists());
    }
}

#[test]
fn sibling_rebuild_does_not_link_external_bins() {
    let (temp, arb) = setup("file:../foo", "foo");
    let manifest = temp.path().join("foo/package.json");
    let mut pkg: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    pkg["bin"] = "bin.js".into();
    fs::write(manifest, pkg.to_string()).unwrap();
    let err = arb
        .with_rebuild_sibling(temp.path().join("foo").canonicalize().unwrap())
        .with_allow_all_scripts(true)
        .rebuild(Default::default(), &[])
        .unwrap_err();
    assert_eq!(err.code, "EINVALIDLOCATION");
    assert!(!temp.path().join("foo/ran").exists());
}
