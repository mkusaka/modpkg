//! Native CLI equivalents of npm/cli test/lib/npm.js loading and workspace cases.
use std::{fs, path::Path, process::Command};

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    cmd.current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("PREFIX", dir)
        .env("npm_config_userconfig", dir.join("user.npmrc"))
        .env("npm_config_globalconfig", dir.join("global.npmrc"))
        .env("npm_config_color", "false")
        .env("npm_config_offline", "true")
        .env_remove("npm_config_extension_file")
        .args(args);
    cmd
}

#[test]
fn reject_environment_extension() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("package.json"), "{}").unwrap();
    for args in [&["config", "get", "registry"][..], &["ping"], &["run"]] {
        let out = command(dir.path(), args)
            .env("npm_config_extension_file", "tools/ext.mjs")
            .output()
            .unwrap();
        assert!(!out.status.success());
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(error.contains("ENPMEXTENSIONCONFIG"), "{error}");
        assert!(error.contains("not from env config"));
        assert!(!error.contains("tools/ext.mjs"));
        assert!(!error.contains("PING"));
    }
}

#[test]
fn accept_project_extension() {
    use modpkg_config::{Config, Source};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join(".npmrc"), "extension-file=tools/ext.mjs\n").unwrap();
    let env = std::collections::BTreeMap::from([
        ("PREFIX".into(), root.display().to_string()),
        ("HOME".into(), root.join("home").display().to_string()),
    ]);
    let cfg = Config::load_from(root, &env, &Default::default(), None).unwrap();
    assert_eq!(cfg.find("extension-file").unwrap(), Some(Source::Project));
    let out = command(root, &["config", "get", "extension-file"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let file = String::from_utf8(out.stdout).unwrap();
    assert!(Path::new(file.trim()).ends_with("tools/ext.mjs"), "{file}");
    assert!(!root.join("tools/ext.mjs").exists());
}

fn workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","version":"1.0.0","workspaces":["./packages/*"]}"#,
    )
    .unwrap();
    for name in ["a", "b"] {
        let member = root.join("packages").join(name);
        fs::create_dir_all(&member).unwrap();
        let manifest = serde_json::json!({
            "name": name,
            "version": "1.0.0",
            "scripts": {"test": format!("echo test {name}")}
        });
        fs::write(member.join("package.json"), manifest.to_string()).unwrap();
    }
    dir
}

#[test]
fn no_workspaces_with_workspace() {
    let dir = workspace();
    let out = command(dir.path(), &["run", "--no-workspaces", "--workspace", "a"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(error.contains("Cannot use --no-workspaces and --workspace at the same time"));
}

#[test]
fn workspace_aware_run_script() {
    let dir = workspace();
    let alias = command(dir.path(), &["run-script", "--workspaces"])
        .output()
        .unwrap();
    let direct = command(dir.path(), &["run", "--workspaces"])
        .output()
        .unwrap();
    assert!(alias.status.success(), "{alias:?}");
    assert!(direct.status.success(), "{direct:?}");
    assert_eq!(alias.stdout, direct.stdout);
    let text = String::from_utf8(alias.stdout).unwrap();
    assert_eq!(
        text.replace("\r\n", "\n"),
        concat!(
            "Lifecycle scripts included in a@1.0.0:\n  test\n    echo test a\n\n",
            "Lifecycle scripts included in b@1.0.0:\n  test\n    echo test b\n"
        )
    );
}

fn reject_workspace(cwd: &Path, action: &str) {
    let out = command(cwd, &[action, "--workspace", "./packages/a"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(error.contains("ENOWORKSPACES: This command does not support workspaces."));
    assert!(!error.contains("PING"));
}

#[test]
fn explicit_workspace_rejection() {
    let dir = workspace();
    reject_workspace(dir.path(), "ping");
}

#[test]
fn implicit_workspace_rejection() {
    let dir = workspace();
    reject_workspace(&dir.path().join("packages/a"), "team");
}
