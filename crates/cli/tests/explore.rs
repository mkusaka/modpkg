//! npm/cli test/lib/commands/explore.js local scenarios.
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .arg("explore")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn basic_non_interactive() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pkg = root.join("node_modules/@test/pkg");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(
        pkg.join("package.json"),
        r#"{"name":"@test/pkg","version":"1.0.0","scripts":{"_explore":"exit 99"}}"#,
    )
    .unwrap();
    let out = run(root, &["@test/pkg", "--", "echo fixture > marker"]);
    assert!(out.status.success(), "{out:?}");
    assert!(pkg.join("marker").exists());
    assert!(!root.join("marker").exists());
    assert_eq!(
        run(root, &["@test/pkg", "--", "exit", "7"]).status.code(),
        Some(7)
    );
    let out = run(root, &["@test/pkg", "--shell", "echo custom"]);
    assert!(out.status.success());
    let out = String::from_utf8(out.stdout).unwrap();
    assert!(out.contains("Exploring"));
    assert!(out.contains("custom"));
}

#[test]
fn usage_if_no_pkg_provided() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for args in [
        vec![],
        vec!["foo/../.."],
        vec!["asdf/.."],
        vec!["."],
        vec![".."],
        vec!["../.."],
        vec!["missing"],
    ] {
        assert!(!run(dir, &args).status.success(), "{args:?}")
    }
}

#[test]
#[cfg(unix)]
fn refuses_external_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    fs::create_dir_all(root.join("node_modules")).unwrap();
    fs::write(tmp.path().join("package.json"), "{}").unwrap();
    std::os::unix::fs::symlink(tmp.path(), root.join("node_modules/pkg")).unwrap();
    assert!(
        !run(&root, &["pkg", "--", "echo unsafe > marker"])
            .status
            .success()
    );
    assert!(!tmp.path().join("marker").exists());
}
