//! npm/cli test/lib/commands/install.js allow-directory policies.
use serde_json::json;
use std::{
    fs,
    process::{Command, Output},
};

fn project(section: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"@npmcli/test-package","version":"1.0.0",(section):{"dir-dep":"file:./dir-dep"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::create_dir(root.join("dir-dep")).unwrap();
    fs::write(
        root.join("dir-dep/package.json"),
        r#"{"name":"dir-dep","version":"1.0.0"}"#,
    )
    .unwrap();
    tmp
}

fn run(dir: &tempfile::TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args(args)
        .args(["--offline", "--ignore-scripts"])
        .output()
        .unwrap()
}

#[test]
fn none_blocks_new_directory_links() {
    let tmp = project("dependencies");
    for args in [
        vec!["install", "--allow-directory=none"],
        vec!["install", "./dir-dep", "--allow-directory", "none"],
    ] {
        let output = run(&tmp, &args);
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(
                r#"EALLOWDIRECTORY: Fetching packages of type "directory" have been disabled"#
            ),
            "{output:?}"
        );
        assert!(!tmp.path().join("node_modules").exists());
        assert!(!tmp.path().join("package-lock.json").exists());
    }
}

#[test]
fn root_allows_direct_dependencies_and_replay_reuses_locked_links() {
    let tmp = project("dependencies");
    for args in [
        ["install", "--allow-directory=root"],
        ["install", "--allow-directory=none"],
        ["ci", "--allow-directory=none"],
    ] {
        let output = run(&tmp, &args);
        assert!(output.status.success(), "{args:?} {output:?}");
        let data = fs::read(tmp.path().join("node_modules/dir-dep/package.json")).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&data).unwrap()["name"],
            "dir-dep"
        );
    }
}

#[test]
fn optional_directory_is_skipped_when_blocked() {
    let tmp = project("optionalDependencies");
    let output = run(&tmp, &["install", "--allow-directory=none"]);
    assert!(output.status.success(), "{output:?}");
    assert!(!tmp.path().join("node_modules/dir-dep").exists());
    let data = fs::read(tmp.path().join("package-lock.json")).unwrap();
    let lock: serde_json::Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(
        lock["packages"][""]["optionalDependencies"]["dir-dep"],
        "file:./dir-dep"
    );
    assert!(lock["packages"].get("node_modules/dir-dep").is_none());
}
