//! npm/cli test/lib/commands/install.js: extraneous in-project links.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const SCRIPT: &str = "echo linked-install";
fn link(target: &Path, dest: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, dest).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target, dest).unwrap();
}

fn fixture(script: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        json!({"name":"host","version":"1.0.0"}).to_string(),
    )
    .unwrap();
    fs::create_dir(root.join("foo")).unwrap();
    fs::write(
        root.join("foo/package.json"),
        json!({"name":"foo","version":"1.0.0","scripts":{"install":script}}).to_string(),
    )
    .unwrap();
    fs::create_dir(root.join("node_modules")).unwrap();
    link(
        Path::new("..").join("foo").as_path(),
        &root.join("node_modules/foo"),
    );
    tmp
}

fn install(root: &Path, args: &[&str], ok: bool) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            "install",
            "--no-package-lock",
            "--no-fund",
            "--offline",
            "--no-audit",
        ])
        .args(args)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_cache", root.join("cache"))
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?} {out:?}");
    out
}

#[test]
fn strict_rejects_retained_link() {
    let tmp = fixture(SCRIPT);
    let out = install(tmp.path(), &["--strict-allow-scripts"], false);
    let msg = String::from_utf8(out.stderr).unwrap();
    assert!(
        msg.contains("ESTRICTALLOWSCRIPTS") && msg.contains("foo@1.0.0"),
        "{msg}"
    );
    assert!(tmp.path().join("node_modules/foo/package.json").is_file());
}

#[test]
fn retained_link_warns() {
    let tmp = fixture(SCRIPT);
    let out = install(tmp.path(), &[], true);
    let msg = String::from_utf8(out.stderr).unwrap();
    assert!(
        msg.contains("1 package had install scripts blocked") && msg.contains("foo@1.0.0"),
        "{msg}"
    );
    assert!(tmp.path().join("node_modules/foo").is_symlink());
}

#[test]
fn retained_link_json() {
    let tmp = fixture(SCRIPT);
    let root = tmp.path();
    // On macOS the process cwd resolves the /var symlink to /private/var.
    #[cfg(unix)]
    let root = &root.canonicalize().unwrap();
    for _ in 0..2 {
        let out = install(root, &["--json"], true);
        let parsed: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            parsed["unreviewedScripts"],
            json!([{"name":"foo","version":"1.0.0","path":root.join("foo"),"scripts":{"install":SCRIPT}}])
        );
        assert!(!root.join("package-lock.json").exists());
    }
}

#[test]
fn explicit_bypass_rebuilds_retained_link_only_once() {
    let tmp = fixture("echo linked-install >> trace");
    let root = tmp.path();
    let trace = root.join("foo/trace");
    fs::write(root.join(".npmrc"), "dangerously-allow-all-scripts=true\n").unwrap();
    install(root, &["--strict-allow-scripts"], false);
    assert!(!trace.exists());
    install(
        root,
        &[
            "--strict-allow-scripts",
            "--dangerously-allow-all-scripts",
            "--ignore-scripts",
        ],
        true,
    );
    assert!(!trace.exists());
    install(
        root,
        &["--strict-allow-scripts", "--dangerously-allow-all-scripts"],
        true,
    );
    assert_eq!(fs::read_to_string(trace).unwrap().trim(), "linked-install");
}

#[test]
fn pruning_skips_detached_target() {
    let tmp = fixture(SCRIPT);
    let out = install(
        tmp.path(),
        &["--package-lock", "--strict-allow-scripts"],
        true,
    );
    assert!(!String::from_utf8_lossy(&out.stderr).contains("install-scripts"));
    assert!(!tmp.path().join("node_modules/foo").is_symlink());
    assert!(tmp.path().join("foo/package.json").is_file());
}

#[test]
fn external_link_is_not_rebuilt() {
    let tmp = fixture("echo unexpected >> trace");
    let root = tmp.path().join("project");
    fs::create_dir_all(root.join("node_modules")).unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();
    link(&tmp.path().join("foo"), &root.join("node_modules/foo"));
    install(&root, &["--dangerously-allow-all-scripts"], true);
    assert!(!tmp.path().join("foo/trace").exists());
}
