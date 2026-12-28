//! File policies apply before archive reads or writes to the local cache.
use modpkg_cacache::entry_index;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const ARCHIVE: &[u8] = include_bytes!("../../pacote/tests/fixtures/abbrev-1.1.1.tgz");
const KEY: &str = "pacote:tarball:file:local.tgz";

fn add(root: &Path, policy: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .env_clear()
        .env("TMPDIR", root)
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("PREFIX", root)
        .env("npm_config_allow_file", policy)
        .args(["cache", "add", "--offline", "--cache"])
        .arg(root.join("cache"))
        .args(args)
        .output()
        .unwrap()
}

fn denied(output: Output) {
    assert!(!output.status.success(), "{output:?}");
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("EALLOWFILE"), "{output:?}");
}

#[test]
fn disallowed_files_are_rejected_before_opening() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("local.tgz"), ARCHIVE).unwrap();
    for spec in ["./local.tgz", "file:local.tgz", "./missing.tgz"] {
        denied(add(root, "all", &["--allow-file=none", spec]));
    }
    let store = root.join("cache/_cacache");
    assert!(!store.join("index-v5").exists());
    assert!(!store.join("content-v2").exists());
}

#[test]
fn root_override_allows_only_the_explicit_request() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let archive = root.join("local.tgz");
    let store = root.join("cache/_cacache");
    fs::write(&archive, ARCHIVE).unwrap();
    let out = add(root, "none", &["--allow-file", "root", "./local.tgz"]);
    assert!(out.status.success(), "{out:?}");
    let bucket = entry_index::bucket_path(&store, KEY).unwrap();
    let before = fs::read(&bucket).unwrap();
    fs::remove_file(archive).unwrap();
    denied(add(root, "none", &["file:local.tgz"]));
    assert_eq!(fs::read(bucket).unwrap(), before);
    assert_eq!(entry_index::get(&store, KEY).unwrap(), ARCHIVE);
}

#[test]
fn root_permission_still_requires_a_valid_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("local.tgz"), b"invalid archive").unwrap();
    let out = add(root, "root", &["file:local.tgz"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let error = String::from_utf8_lossy(&out.stderr);
    // npm 12.2.3 reports the tar parser's public diagnostic, not ETAR.
    assert!(
        error
            .lines()
            .any(|line| line == "mod error code TAR_BAD_ARCHIVE"),
        "{out:?}"
    );
    assert!(
        error
            .lines()
            .any(|line| line == "mod error TAR_BAD_ARCHIVE: Unrecognized archive format"),
        "{out:?}"
    );
    let store = root.join("cache/_cacache");
    assert!(!store.join("index-v5").exists());
    assert!(!store.join("content-v2").exists());

    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let reference = tempfile::tempdir().unwrap();
        let path = reference.path();
        fs::write(path.join("local.tgz"), b"invalid archive").unwrap();
        let npm = Command::new("node")
            .arg(oracle)
            .current_dir(path)
            .env("HOME", path)
            .env("USERPROFILE", path)
            .env("npm_config_allow_file", "root")
            .args(["cache", "add", "--offline", "--cache"])
            .arg(path.join("cache"))
            .arg("file:local.tgz")
            .output()
            .unwrap();
        assert_eq!(npm.status.code(), out.status.code(), "{npm:?}");
        let stderr = String::from_utf8_lossy(&npm.stderr);
        for line in error.lines().filter_map(|s| s.strip_prefix("mod error ")) {
            if !line.starts_with("A complete log") {
                let expected = format!("npm error {line}");
                assert!(stderr.lines().any(|s| s == expected), "{npm:?}");
            }
        }
    }
}
