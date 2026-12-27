//! Ports from npm/cli workspaces/arborist/test/arborist/rebuild.js.
use modpkg_arborist::{Arborist, ReifyOptions};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn manifest(path: &Path, pkg: &Value) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("package.json"), pkg.to_string()).unwrap();
}

fn link(root: &Path, name: &str, target: &Path) {
    let modules = root.join("node_modules");
    fs::create_dir_all(&modules).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, modules.join(name)).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target, modules.join(name)).unwrap();
}

fn strict() -> ReifyOptions<'static> {
    ReifyOptions {
        strict_allow_scripts: true,
        ..Default::default()
    }
}

#[test]
fn bypasses_the_deny_gate() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(
        root,
        &json!({"devDependencies":{"devdep":"1.0.0"},"optionalDependencies":{"optdep":"1.0.0"}}),
    );
    fs::write(
        root.join("env.js"),
        r#"require('fs').writeFileSync('env', process.env.npm_package_dev || '')"#,
    )
    .unwrap();
    for name in ["devdep", "optdep", "opt-and-dev", "devopt"] {
        let mut pkg = json!({
            "name":name,"version":"1.0.0","scripts":{"postinstall":"node ../../env.js"}
        });
        if name == "devdep" || name == "optdep" {
            pkg["dependencies"] = json!({"devopt":""});
        }
        if name == "devdep" {
            pkg["optionalDependencies"] = json!({"opt-and-dev":""});
        }
        manifest(&root.join("node_modules").join(name), &pkg);
    }
    Arborist::new(root)
        .with_script_policy(json!({"devdep":false}))
        .with_allow_all_scripts(true)
        .rebuild(Default::default(), &[])
        .unwrap();
    let env = root.join("node_modules/devdep/env");
    assert_eq!(fs::read_to_string(env).unwrap(), "1");
}

fn local_scripts(policy: Value, bypass: bool, runs: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let target = root.join("a");
    manifest(
        root,
        &json!({
            "name":"link-dep-lifecycle-scripts","version":"1.0.0","dependencies":{"a":"file:./a"}
        }),
    );
    manifest(
        &target,
        &json!({"name":"a","version":"1.0.0","scripts":{
            "prepare":"node -e \"require('fs').writeFileSync('a-prepare', '')\"",
            "postinstall":"node -e \"require('fs').writeFileSync('a-post-install', '')\""
        }}),
    );
    link(root, "a", &target);
    let report = Arborist::new(root)
        .with_script_policy(policy)
        .with_allow_all_scripts(bypass)
        .rebuild(Default::default(), &[])
        .unwrap();
    assert_eq!(target.join("a-prepare").is_file(), runs);
    assert_eq!(target.join("a-post-install").is_file(), runs);
    assert_eq!(report.scripts_run.len(), if runs { 2 } else { 0 });
}

#[test]
fn file_link_approved() {
    local_scripts(json!({"file:../a":true}), false, true);
}

#[test]
fn file_link_denied() {
    local_scripts(json!({"file:../a":false}), false, false);
}

#[test]
fn file_link_unreviewed() {
    local_scripts(json!({}), false, false);
}

#[test]
fn file_link_allow_all() {
    local_scripts(json!({}), true, true);
}

#[test]
fn owner_workspace_runs_without_policy() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let target = root.join("ws");
    manifest(
        root,
        &json!({"name":"ws-root","version":"1.0.0","workspaces":["ws"]}),
    );
    manifest(
        &target,
        &json!({"name":"ws","version":"1.0.0","scripts":{
            "prepare":"node -e \"require('fs').writeFileSync('ws-prepare', '')\""
        }}),
    );
    link(root, "ws", &target);
    Arborist::new(root)
        .rebuild(Default::default(), &[])
        .unwrap();
    assert!(target.join("ws-prepare").is_file());
}

fn dependency(pkg: Value) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    manifest(
        tmp.path(),
        &json!({"name":"project","dependencies":{"dep":"1"}}),
    );
    manifest(&tmp.path().join("node_modules/dep"), &pkg);
    tmp
}

#[test]
fn denied_bin_survives_strict_rebuild() {
    let tmp = dependency(
        json!({"name":"dep","version":"1.0.0","bin":{"dep":"cli.js"},
        "scripts":{"install":"echo ran > marker"}}),
    );
    let root = tmp.path();
    let dep = root.join("node_modules/dep");
    fs::write(dep.join("cli.js"), "#!/usr/bin/env node\n").unwrap();
    let report = Arborist::new(root)
        .with_script_policy(json!({"dep":false}))
        .rebuild(strict(), &[])
        .unwrap();
    assert!(report.scripts_run.is_empty());
    assert!(!dep.join("marker").exists());
    let file = if cfg!(windows) { "dep.cmd" } else { "dep" };
    assert!(root.join("node_modules/.bin").join(file).is_file());

    // A rejection can be honored without trusting a registry source. A
    // positive answer alone must not authorize this lockless payload.
    let err = Arborist::new(root)
        .with_script_policy(json!({"dep":true}))
        .rebuild(strict(), &[])
        .unwrap_err();
    assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
    assert!(!dep.join("marker").exists());
}

// Shadow node-gyp with a local recorder. No compilation or network access.
fn native_stub(dir: &Path) {
    fs::write(dir.join("binding.gyp"), "{}").unwrap();
    fs::write(
        dir.join("probe.js"),
        r#"const env = process.env
        const keys = ['dev', 'optional', 'peer', 'dev_optional', 'integrity', 'resolved', 'json']
        const pkg = Object.fromEntries(keys.map(k => [k, env['npm_package_' + k] ?? null]))
        require('fs').writeFileSync('probe.json', JSON.stringify({
            args: process.argv.slice(2), event: env.npm_lifecycle_event,
            script: env.npm_lifecycle_script, pkg
        }))"#,
    )
    .unwrap();
    let bin = dir.join("node_modules/.bin");
    fs::create_dir_all(&bin).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let shim = bin.join("node-gyp");
        fs::write(&shim, "#!/bin/sh\nexec node probe.js \"$@\"\n").unwrap();
        fs::set_permissions(shim, fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    {
        let shim = "@node probe.js %*\r\n";
        fs::write(bin.join("node-gyp.cmd"), shim).unwrap();
        fs::write(dir.join("node-gyp.cmd"), shim).unwrap();
    }
}

fn assert_native(dir: &Path) {
    let raw = fs::read(dir.join("probe.json")).unwrap();
    let probe: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(probe["args"], json!(["rebuild"]));
    assert_eq!(probe["event"], "install");
    assert_eq!(probe["script"], "node-gyp rebuild");
    let path = Path::new(probe["pkg"]["json"].as_str().unwrap());
    assert_eq!(
        path.canonicalize().unwrap(),
        dir.join("package.json").canonicalize().unwrap()
    );
}

#[test]
fn native_default_install() {
    let tmp = dependency(json!({"name":"dep","version":"1.0.0"}));
    let dir = tmp.path().join("node_modules/dep");
    native_stub(&dir);
    let report = Arborist::new(tmp.path())
        .with_allow_all_scripts(true)
        .rebuild(Default::default(), &[])
        .unwrap();
    assert_native(&dir);
    assert_eq!(report.script_results.len(), 1);
    let result = &report.script_results[0];
    assert_eq!(result["location"], "node_modules/dep");
    assert_eq!(result["pkg"]["scripts"]["install"], "node-gyp rebuild");
    let raw = fs::read(dir.join("probe.json")).unwrap();
    let probe: Value = serde_json::from_slice(&raw).unwrap();
    for name in ["dev", "optional", "peer", "dev_optional"] {
        assert_eq!(probe["pkg"][name], "");
    }
    for name in ["integrity", "resolved"] {
        assert!(probe["pkg"][name].is_null());
    }
}

#[test]
fn gypfile_false() {
    let tmp = dependency(json!({"name":"dep","version":"1.0.0","gypfile":false}));
    let dir = tmp.path().join("node_modules/dep");
    native_stub(&dir);
    let report = Arborist::new(tmp.path())
        .with_allow_all_scripts(true)
        .rebuild(Default::default(), &[])
        .unwrap();
    assert!(report.scripts_run.is_empty());
    assert!(!dir.join("probe.json").exists());
}

#[test]
fn workspace_native_build_in_strict_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let member = root.join("packages/workspace");
    manifest(root, &json!({"name":"project","workspaces":["packages/*"]}));
    manifest(&member, &json!({"name":"workspace","version":"1.0.0"}));
    link(root, "workspace", &member);
    native_stub(&member);
    let report = Arborist::new(root)
        .with_script_policy(json!({"file:packages/workspace":false}))
        .rebuild(strict(), &[])
        .unwrap();
    assert_native(&member);
    assert_eq!(report.script_results.len(), 1);
    assert_eq!(report.script_results[0]["pkg"]["name"], "workspace");
}

#[test]
fn unnamed_local_uses_source_location() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(
        root,
        &json!({"name":"project","dependencies":{"dep":"file:./local"}}),
    );
    let target = root.join("local");
    manifest(
        &target,
        &json!({"version":"1.0.0","scripts":{"install":"run"}}),
    );
    link(root, "dep", &target);
    let err = Arborist::new(root)
        .rebuild(strict(), &["dep".into()])
        .unwrap_err();
    assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
    assert!(err.message.contains("local@1.0.0 (install: run)"));
    assert!(err.message.contains("local: file:./local"), "{err}");
}

const SOURCE: &str =
    "git+ssh://git@github.com/foo/native.git#deadbeefcafebabe1234567890abcdef12345678";

fn git_project(declaration: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(
        root,
        &json!({"name":"project","dependencies":{"native":declaration}}),
    );
    let dir = root.join("node_modules/native");
    manifest(&dir, &json!({"name":"native","version":"1.0.0"}));
    native_stub(&dir);
    let lock = json!({"name":"project","lockfileVersion":3,"packages":{
        "node_modules/native":{"version":"1.0.0","resolved":SOURCE}
    }});
    fs::write(
        root.join("node_modules/.package-lock.json"),
        lock.to_string(),
    )
    .unwrap();
    tmp
}

#[test]
fn git_native_reports_matching_source_key() {
    let tmp = git_project(SOURCE);
    let root = tmp.path();
    let arb = Arborist::new(root);
    let err = arb.rebuild(strict(), &[]).unwrap_err();
    assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
    let hint = "Matching source policy keys:\n  native: git+ssh://github.com/foo/native.git#";
    assert!(err.message.contains(hint), "{err}");
    assert!(!err.message.contains("git@github.com"));
    let dir = root.join("node_modules/native");
    assert!(!dir.join("probe.json").exists());
    let report = arb
        .with_script_policy(json!({(SOURCE):true}))
        .rebuild(strict(), &[])
        .unwrap();
    assert_eq!(
        report.scripts_run,
        [("node_modules/native".to_owned(), "install".to_owned())]
    );
    assert_native(&dir);
}

#[test]
fn hidden_git_source_requires_a_matching_root_pin() {
    let mismatch = SOURCE.replace("deadbeef", "deadcafe");
    for spec in ["1", "github:foo/native", mismatch.as_str()] {
        let tmp = git_project(spec);
        let err = Arborist::new(tmp.path())
            .with_script_policy(json!({(SOURCE):true}))
            .rebuild(strict(), &[])
            .unwrap_err();
        assert_eq!(err.code, "ESTRICTALLOWSCRIPTS");
        assert!(!tmp.path().join("node_modules/native/probe.json").exists());
    }
}
