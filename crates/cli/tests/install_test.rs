//! Integration coverage of npm/cli test/lib/commands/install-{ci-,}test.js.
use std::{fs, path::Path, process::Command};
fn run(dir: &Path, cmd: &str, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .args([cmd, "--offline"])
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn install_then_test_and_propagate_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","scripts":{"test":"echo run >> tested && exit 6"}}"#,
    )
    .unwrap();
    for cmd in ["install-test", "install-ci-test", "it", "cit"] {
        let out = run(root, cmd, &[]);
        assert_eq!(out.status.code(), Some(6), "{out:?}");
        assert!(root.join("package-lock.json").is_file());
    }
    assert_eq!(
        fs::read_to_string(root.join("tested"))
            .unwrap()
            .lines()
            .count(),
        4
    );
}
#[test]
fn failed_install_skips_test() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","scripts":{"test":"echo run > tested"}}"#,
    )
    .unwrap();
    assert!(!run(root, "install-ci-test", &[]).status.success());
    assert!(
        !run(root, "install-test", &["--invalid-option"])
            .status
            .success()
    );
    assert!(!root.join("tested").exists());
}
