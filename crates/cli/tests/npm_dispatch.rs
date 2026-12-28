//! Command dispatch cases ported from npm/cli test/lib/npm.js.
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("PREFIX", root)
        .env("npm_config_userconfig", root.join("user.npmrc"))
        .env("npm_config_offline", "true")
        .env("npm_config_registry", "https://registry.invalid/")
        .env_remove("npm_config_usage")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn no_subcommand_provided() {
    let result = run(&["trust"]);
    assert!(!result.status.success());
    let error = String::from_utf8(result.stderr).unwrap();
    assert!(error.contains("Usage: mod trust"), "{error}");
    let help = run(&["trust", "--usage"]);
    assert!(help.status.success(), "{help:?}");
    assert!(String::from_utf8_lossy(&help.stdout).contains("Usage: mod trust"));
}

#[test]
fn unknown_subcommand() {
    for suffix in [&[][..], &["--usage"][..]] {
        let mut args = vec!["trust", "unknown-subcommand"];
        args.extend_from_slice(suffix);
        let out = run(&args);
        assert!(!out.status.success());
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(error.contains("Unknown subcommand: unknown-subcommand"));
        assert!(error.contains("Usage: mod trust"));
    }
}

#[test]
fn subcommand_help_with_usage() {
    for (subcommand, option) in [
        ("github", "--repository"),
        ("gitlab", "--project"),
        ("circleci", "--org-id"),
        ("list", "--json"),
        ("revoke", "--id"),
    ] {
        let out = run(&["trust", subcommand, "--usage"]);
        assert!(out.status.success(), "{out:?}");
        let help = String::from_utf8(out.stdout).unwrap();
        let (reference, native) = help.split_once("npm reference options").unwrap();
        let command = format!("mod trust {subcommand} ");
        assert!(reference.contains(&command), "{help}");
        assert!(reference.contains(option), "{help}");
        assert!(native.contains(&format!("Usage: {command}")), "{help}");
    }
}

#[test]
fn get_delegates_to_config() {
    let get = run(&["get", "registry"]);
    let config = run(&["config", "get", "registry"]);
    assert!(get.status.success(), "{get:?}");
    assert!(config.status.success(), "{config:?}");
    assert_eq!(get.stdout, config.stdout);
    let registry = String::from_utf8(get.stdout).unwrap();
    assert_eq!(registry.trim(), "https://registry.invalid/");
}

#[test]
fn command_without_subcommands() {
    let out = run(&["org"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Usage: mod org"));
}

fn workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("packages/a")).unwrap();
    std::fs::write(
        root.join("package.json"),
        r#"{"name":"root","version":"1.0.0","workspaces":["./packages/a"]}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("packages/a/package.json"),
        r#"{"name":"a","version":"1.0.0","scripts":{"test":"echo test a"}}"#,
    )
    .unwrap();
    dir
}

#[test]
fn implicit_workspace_accept() {
    let dir = workspace();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path().join("packages/a"))
        .env("HOME", dir.path())
        .env("USERPROFILE", dir.path())
        .env("npm_config_offline", "true")
        .arg("org")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Usage: mod org"));
}

#[test]
fn command_with_workspaces_support() {
    let dir = workspace();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .env("HOME", dir.path())
        .env("USERPROFILE", dir.path())
        .env("npm_config_offline", "true")
        .args(["run", "test", "--workspace=./packages/a"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        stdout.lines().any(|line| line.trim() == "test a"),
        "{stdout}"
    );
}
