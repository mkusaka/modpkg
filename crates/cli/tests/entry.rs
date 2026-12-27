//! Startup behavior from npm/cli test/lib/cli/entry.js.
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn invoke(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_cache", root.join("cache"))
        .env("npm_config_offline", "true")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn no_params() {
    let tmp = tempfile::tempdir().unwrap();
    let out = invoke(tmp.path(), &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("Usage:"));
    assert!(out.stderr.is_empty(), "{out:?}");
}

#[test]
fn non_ascii_dash() {
    let tmp = tempfile::tempdir().unwrap();
    let out = invoke(tmp.path(), &["scope", "\u{2010}not-a-dash"]);
    let stderr = String::from_utf8(out.stderr).unwrap();
    let message = "arg Argument starts with non-ascii dash, this is probably invalid:";
    let first = format!("mod error {message} \u{2010}not-a-dash");
    assert_eq!(stderr.lines().next(), Some(first.as_str()));
}

#[test]
fn version_skips_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache");
    fs::create_dir(&cache).unwrap();
    let out = invoke(tmp.path(), &["-v"]);
    assert!(out.status.success(), "{out:?}");
    let expected = format!("{}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(out.stdout, expected.as_bytes());
    assert_eq!(fs::read_dir(cache).unwrap().count(), 0);
}

#[test]
fn versions_override_command() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = r#"{"name":"fixture","version":"3.2.1"}"#;
    fs::write(root.join("package.json"), manifest).unwrap();
    let direct = invoke(root, &["version", "--json"]);
    assert!(direct.status.success(), "{direct:?}");
    let report: serde_json::Value = serde_json::from_slice(&direct.stdout).unwrap();
    assert_eq!(report["fixture"], "3.2.1");
    for key in ["npm", "node", "v8"] {
        assert!(report[key].is_string(), "{report}");
    }
    for args in [
        &["verison", "--json"][..],
        &["--versions", "--json"],
        &["install", "or", "whatever", "--versions", "--json"],
        &["version", "patch", "--usage", "--versions", "--json"],
    ] {
        let out = invoke(root, args);
        assert!(out.status.success(), "{args:?} {out:?}");
        assert_eq!(out.stdout, direct.stdout, "{args:?}");
    }
    let after = fs::read_to_string(root.join("package.json")).unwrap();
    assert_eq!(after, manifest);
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package-lock.json").exists());
}
