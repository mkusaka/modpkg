//! Ported from npm/cli test/lib/utils/reify-finish.js (ISC).
#[path = "../src/commands/global/builtin.rs"]
mod builtin;

use modpkg_config::{Config, Source};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let old = root.path().join("node_modules/npm");
    let staged = root.path().join("new-npm");
    fs::create_dir_all(&old).unwrap();
    fs::create_dir(&staged).unwrap();
    fs::write(old.join("npmrc"), "key=value").unwrap();
    (root, old, staged)
}

fn check_builtin(root: &Path, old: &Path) {
    let env = BTreeMap::from([("PREFIX".into(), root.to_string_lossy().into_owned())]);
    let path = old.join("npmrc");
    let cfg = Config::load_from(root, &env, &BTreeMap::new(), Some(&path)).unwrap();
    assert_eq!(cfg.get_all_at(Source::Builtin, "key"), ["value"]);
    assert_eq!(fs::read_to_string(path).unwrap(), "key=value");
}

#[test]
fn local_install() {
    let (root, old, project) = setup();
    fs::write(
        project.join("package.json"),
        r#"{"name":"local","version":"1.0.0"}"#,
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .env_clear()
        .env("HOME", root.path())
        .env("USERPROFILE", root.path())
        .env("PREFIX", root.path())
        .current_dir(&project)
        .args(["install", "--offline", "--no-audit", "--ignore-scripts"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    check_builtin(root.path(), &old);
    assert!(!project.join("npmrc").exists());
}

#[test]
fn other_global_package() {
    let (root, old, staged) = setup();
    let other = root.path().join("node_modules/other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("npmrc"), "unrelated=yes").unwrap();
    builtin::preserve(root.path(), &other, &staged).unwrap();
    check_builtin(root.path(), &old);
    assert!(!staged.join("npmrc").exists());
}

#[test]
fn builtin_load_error() {
    let (root, old, staged) = setup();
    fs::remove_file(old.join("npmrc")).unwrap();
    fs::create_dir(old.join("npmrc")).unwrap();
    builtin::preserve(root.path(), &old, &staged).unwrap();
    assert!(old.join("npmrc").is_dir());
    assert!(!staged.join("npmrc").exists());
}

#[test]
fn global_npm() {
    let (root, old, staged) = setup();
    fs::write(root.path().join(".npmrc"), "other=user").unwrap();
    fs::write(staged.join("npmrc"), "old=discard").unwrap();
    builtin::preserve(root.path(), &old, &staged).unwrap();
    check_builtin(root.path(), &old);
    assert_eq!(
        fs::read_to_string(staged.join("npmrc")).unwrap(),
        "key=value\n"
    );
}

#[test]
fn unsafe_builtins_do_not_replace_staged_defaults() {
    let (root, old, staged) = setup();
    fs::write(staged.join("npmrc"), "unchanged=yes").unwrap();
    for raw in [
        "//example.invalid/:_authToken=synthetic".to_string(),
        "registry=https://fake@example.invalid".to_string(),
        "x".repeat(65537),
    ] {
        fs::write(old.join("npmrc"), raw).unwrap();
        assert!(builtin::preserve(root.path(), &old, &staged).is_err());
        assert_eq!(
            fs::read_to_string(staged.join("npmrc")).unwrap(),
            "unchanged=yes"
        );
    }
}

#[cfg(unix)]
#[test]
fn symlinks_never_redirect_config() {
    use std::os::unix::fs::symlink;
    let (root, old, staged) = setup();
    let file = root.path().join("outside");
    fs::write(&file, "outside=yes").unwrap();
    symlink(&file, staged.join("npmrc")).unwrap();
    assert!(builtin::preserve(root.path(), &old, &staged).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "outside=yes");
    fs::remove_file(staged.join("npmrc")).unwrap();
    fs::remove_file(old.join("npmrc")).unwrap();
    symlink(&file, old.join("npmrc")).unwrap();
    builtin::preserve(root.path(), &old, &staged).unwrap();
    assert!(!staged.join("npmrc").exists());
}
