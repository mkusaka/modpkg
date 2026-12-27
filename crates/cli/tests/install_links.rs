//! Verify the native packer, frozen replay and update against a local source.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn run(dir: &Path, args: &[&str]) {
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .args(args)
        .args(["--ignore-scripts", "--offline", "--no-audit"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{args:?}: {result:?}");
}

fn fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        json!({"name":"one","version":"1.0.0","dependencies":{"two":"file:two"}}).to_string(),
    )
    .unwrap();
    fs::create_dir(root.join("two")).unwrap();
    fs::write(
        root.join("two/package.json"),
        json!({"name":"two","version":"1.0.0","files":["index.js"]}).to_string(),
    )
    .unwrap();
    fs::write(root.join("two/index.js"), "original").unwrap();
    fs::write(root.join("two/excluded.txt"), "excluded").unwrap();
    tmp
}

#[test]
fn packed_directory_is_independent_and_uses_packlist() {
    let tmp = fixture();
    let root = tmp.path();
    let dest = root.join("node_modules/two");
    run(root, &["install", "--install-links"]);
    assert!(dest.symlink_metadata().unwrap().is_dir());
    assert!(!dest.join("excluded.txt").exists());
    fs::write(root.join("two/index.js"), "changed").unwrap();
    assert_eq!(
        fs::read_to_string(dest.join("index.js")).unwrap(),
        "original"
    );
    let lock = fs::read(root.join("package-lock.json")).unwrap();
    run(root, &["ci", "--install-links=true"]);
    assert_eq!(
        fs::read_to_string(dest.join("index.js")).unwrap(),
        "changed"
    );
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), lock);
    run(root, &["install", "--no-install-links"]);
    assert!(dest.is_symlink());
    assert!(dest.join("excluded.txt").is_file());
}

// npm/cli workspaces/arborist/test/arborist/reify.js:3190 (ISC).
// Use a child directory in place of an external sibling.
#[test]
fn updating_link_keeps_declared_request() {
    let tmp = fixture();
    let root = tmp.path();
    run(root, &["update", "--save"]);
    let pkg: Value = serde_json::from_slice(&fs::read(root.join("package.json")).unwrap()).unwrap();
    assert_eq!(pkg["dependencies"]["two"], "file:two");
    assert!(root.join("node_modules/two").is_symlink());
}
