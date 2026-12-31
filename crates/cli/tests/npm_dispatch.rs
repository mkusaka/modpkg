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

// npm/cli 7acc3775 lib/commands/link.js linkInstall and rebuild.js exec
// call npa before choosing packages. Preserve its errors through CLI aliases.
#[test]
fn link_and_rebuild_keep_package_argument_errors_before_editing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let manifest = root.join("package.json");
    std::fs::write(&manifest, "{}").unwrap();
    let prefix = root.join("global");
    std::fs::create_dir(&prefix).unwrap();
    for command in ["link", "rb"] {
        for (spec, code) in [
            ("demo@bad tag", "EINVALIDTAGNAME"),
            ("bad?@1", "EINVALIDPACKAGENAME"),
            ("demo@unknown://pkg", "EUNSUPPORTEDPROTOCOL"),
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .env("npm_config_prefix", &prefix)
                .env("npm_config_cache", root.join("cache"))
                .args([command, "--offline", "--silent", "--json", spec])
                .output()
                .unwrap();
            assert!(!out.status.success(), "{command} {spec}: {out:?}");
            let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["error"]["code"], code, "{command} {spec}: {report}");
            assert!(!root.join("node_modules").exists());
            assert_eq!(std::fs::read_to_string(&manifest).unwrap(), "{}");
        }
    }
}

// npm/cli 7acc3775 test/lib/commands/ls.js "with filter arg" and
// workspaces/arborist/lib/node.js satisfies() pass filter errors through npa.
#[test]
fn ls_filters_preserve_the_difference_between_alias_and_tag_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dep = root.join("node_modules/demo");
    std::fs::create_dir_all(&dep).unwrap();
    std::fs::write(
        root.join("package.json"),
        r#"{"name":"app","dependencies":{"demo":"1.0.0"}}"#,
    )
    .unwrap();
    std::fs::write(
        dep.join("package.json"),
        r#"{"name":"demo","version":"1.0.0"}"#,
    )
    .unwrap();
    let error = |spec: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(["ls", "--offline", "--silent", "--json", spec])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        report["error"].clone()
    };
    let alias = error("other@npm:inner@npm:demo");
    assert_eq!(alias["summary"], "nested aliases not supported");
    assert!(alias.get("code").is_none());
    assert_eq!(error("demo@bad tag")["code"], "EINVALIDTAGNAME");
}
