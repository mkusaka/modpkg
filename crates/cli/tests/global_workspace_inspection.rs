//! Global inspections must not infer a workspace from the invocation directory.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn fixture(root: &Path) {
    for (name, version) in [("store", "2.0.0"), ("store/lib", "3.0.0")] {
        let base = root.join(name).join("node_modules/demo");
        fs::create_dir_all(&base).unwrap();
        fs::write(
            base.join("package.json"),
            format!(r#"{{"name":"demo","version":"{version}"}}"#),
        )
        .unwrap();
    }
    fs::write(
        root.join("package.json"),
        r#"{"name":"app","version":"1.0.0","workspaces":["members/*"]}"#,
    )
    .unwrap();
    let member = root.join("members/lib");
    fs::create_dir_all(member.join("src")).unwrap();
    fs::write(
        member.join("package.json"),
        r#"{"name":"member","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(member.join(".npmrc"), "package-lock-only=true\n").unwrap();
}

fn execute(
    mut cmd: Command,
    root: &Path,
    name: &str,
    inherited: Option<(&str, &str)>,
    explicit_workspace: bool,
) -> Value {
    let home = tempfile::tempdir().unwrap();
    cmd.current_dir(root.join("members/lib/src")).env_clear();
    for key in [
        "PATH",
        "SystemRoot",
        "COMSPEC",
        "PATHEXT",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let filter = if name == "query" {
        "[name=demo]"
    } else {
        "demo"
    };
    cmd.env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("npm_config_cache", home.path().join("cache"))
        .env("npm_config_globalconfig", home.path().join("global.npmrc"))
        .env("npm_config_userconfig", home.path().join("user.npmrc"))
        .env("npm_config_update_notifier", "false")
        .env("npm_config_offline", "true")
        .env("npm_config_registry", "http://127.0.0.1:1/")
        .args([name, filter, "--json"]);
    if let Some((key, value)) = inherited {
        cmd.env(key, value)
            .env("npm_config_prefix", root.join("store"));
    } else {
        cmd.args(["--global", "--prefix"]).arg(root.join("store"));
    }
    if explicit_workspace {
        cmd.arg("--workspace=member");
    }
    let out = cmd.output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(i32::from(explicit_workspace)),
        "{name} {inherited:?} {out:?}"
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn compare(name: &str, inherited: Option<(&str, &str)>, explicit_workspace: bool) {
    let root = tempfile::tempdir().unwrap();
    fixture(root.path());
    let run = |cmd| execute(cmd, root.path(), name, inherited, explicit_workspace);
    let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")));
    if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
        let mut npm = Command::new("node");
        npm.arg(std::path::absolute(oracle).unwrap());
        assert_eq!(actual, run(npm), "{name} {inherited:?}");
    }
    if explicit_workspace {
        assert_eq!(
            actual["error"]["summary"],
            "Workspaces not supported for global packages"
        );
        return;
    }
    let demo = if name == "ls" {
        &actual["dependencies"]["demo"]
    } else {
        &actual[0]
    };
    let version = if cfg!(windows) || name == "why" {
        "2.0.0"
    } else {
        "3.0.0"
    };
    assert_eq!(demo["version"], version, "{name} {inherited:?}: {actual}");
}

#[test]
fn global_inspection_ignores_the_invoking_member() {
    for name in ["ls", "why", "query"] {
        compare(name, None, false);
        compare(name, Some(("npm_config_global", "true")), false);
        compare(name, Some(("npm_config_location", "global")), false);
    }
}

#[test]
fn explicit_workspace_is_still_rejected_in_global_mode() {
    for name in ["ls", "why", "query"] {
        compare(name, None, true);
    }
}

#[cfg(unix)]
#[test]
fn linked_global_prefix_reports_the_target_and_its_physical_children() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    fixture(&root);
    fs::rename(root.join("store"), root.join("real")).unwrap();
    std::os::unix::fs::symlink("real", root.join("store")).unwrap();
    for name in ["ls", "query", "why"] {
        let run = |cmd| execute(cmd, &root, name, None, false);
        let actual = run(Command::new(env!("CARGO_BIN_EXE_mod")));
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(std::path::absolute(oracle).unwrap());
            assert_eq!(actual, run(npm), "{name}");
        }
        if name == "ls" {
            assert_eq!(actual["resolved"], "file:../real/lib");
            assert!(actual.get("name").is_none());
            assert_eq!(actual["dependencies"]["demo"]["version"], "3.0.0");
        } else if name == "why" {
            let origin = &actual[0]["dependents"][0]["from"]["location"];
            assert_eq!(origin, &serde_json::json!(root.join("real")));
            assert_eq!(actual[0]["version"], "2.0.0");
        } else {
            let path = serde_json::json!(root.join("real/lib/node_modules/demo"));
            assert_eq!(actual[0]["path"], path);
            assert_eq!(actual[0]["realpath"], path);
        }
    }
}
