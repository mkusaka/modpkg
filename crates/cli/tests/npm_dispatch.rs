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
    assert!(String::from_utf8_lossy(&help.stdout).contains("Usage:\nmod trust"));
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
        let command = format!("Usage:\nmod trust {subcommand} ");
        assert!(help.contains(&command), "{help}");
        assert!(help.contains(option), "{help}");
        assert_eq!(help.matches("\nUsage:").count(), 1, "{help}");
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

fn assert_org_usage(out: &Output) {
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    let usage = concat!(
        "mod error code EUSAGE\nmod error\nmod error Manage orgs\nmod error\n",
        "mod error Usage:\n",
        "mod error mod org set orgname username [developer | admin | owner]\n",
        "mod error mod org rm orgname username\n",
        "mod error mod org ls orgname [<username>]\n",
    );
    assert!(stderr.contains(usage), "{stderr}");
}

#[test]
fn command_without_subcommands() {
    let out = run(&["org"]);
    assert_org_usage(&out);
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
    assert_org_usage(&out);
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

// npm/cli 7acc3775 test/lib/commands/{root,prefix}.js "prefix".
// Global config is parsed even though both commands always print a path.
#[test]
fn path_commands_accept_inspection_options_without_changing_the_path() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::write(root.join("package.json"), r#"{"name":"host"}"#).unwrap();
    for command in ["root", "prefix"] {
        let invoke = |args: &[&str]| {
            Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .arg(command)
                .args(args)
                .output()
                .unwrap()
        };
        let original = invoke(&[]);
        assert!(original.status.success(), "{original:?}");
        let out = invoke(&[
            "--offline",
            "--no-audit",
            "--omit=dev",
            "--include=dev",
            "--production",
            "--json",
        ]);
        assert!(out.status.success(), "{command} {out:?}");
        assert_eq!(out.stdout, original.stdout);
        let warning = String::from_utf8_lossy(&out.stderr);
        assert!(warning.contains("warn config production"), "{warning}");
        let silent = invoke(&["--production", "--silent", "--no-fund"]);
        assert!(silent.status.success(), "{command} {silent:?}");
        assert_eq!(silent.stdout, original.stdout);
        assert!(silent.stderr.is_empty(), "{silent:?}");
    }
}
