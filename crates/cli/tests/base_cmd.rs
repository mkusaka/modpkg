//! CLI-level validation behavior from npm/cli test/lib/base-cmd.js.
use std::{
    fs,
    process::{Command, Output},
};
fn run(user: &str, args: &[&str]) -> Output {
    let root = tempfile::tempdir().unwrap();
    let userconfig = root.path().join("user.npmrc");
    fs::write(&userconfig, user).unwrap();
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"foo","version":"1.0.0","homepage":"https://example.com"}"#,
    )
    .unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            cmd.env_remove(k);
        }
    }
    cmd.current_dir(root.path())
        .env("HOME", root.path())
        .env("npm_config_userconfig", userconfig)
        .env("npm_config_globalconfig", root.path().join("global.npmrc"))
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn unknown_flags() {
    for (args, expected) in [
        (vec!["docs", "--unknown-flag"], "Unknown cli flag:"),
        (
            vec!["docs", "--unknown-one", "--unknown-two"],
            "Unknown cli flags:",
        ),
    ] {
        let out = run("", &args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && err.contains("EUNKNOWNCONFIG") && err.contains(expected),
            "{out:?}"
        );
        for flag in &args[1..] {
            assert!(err.contains(flag), "{err}");
        }
    }
}
#[test]
fn bypass_config() {
    let out = run(
        "bogus-user-key=yes\nstrict-npmrc=true",
        &["config", "get", "registry"],
    );
    assert!(
        out.status.success() && !String::from_utf8_lossy(&out.stderr).contains("bogus-user-key"),
        "{out:?}"
    );
}
#[test]
fn strict_install() {
    let out = run(
        "bogus-user-key=value-not-for-output",
        &[
            "install",
            "--offline",
            "--strict-npmrc",
            "--unknown-cli=also-private",
        ],
    );
    let msg = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success()
            && msg.contains("EUNKNOWNCONFIG")
            && msg.contains("--unknown-cli")
            && msg.contains("bogus-user-key"),
        "{out:?}"
    );
    assert!(!msg.contains("value-not-for-output") && !msg.contains("also-private"));
}
