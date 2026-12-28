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
    assert!(error.contains("mod error code ENOWORKSPACES"), "{error}");
    assert!(
        error.contains("mod error This command does not support workspaces."),
        "{error}"
    );
    assert!(!error.contains("PING"));
}

#[test]
fn explicit_workspace_rejection() {
    let dir = workspace();
    reject_workspace(dir.path(), "ping");
}

#[test]
fn path_commands_only_reject_explicit_workspaces() {
    let dir = workspace();
    let member = dir.path().join("packages/a");
    for action in ["prefix", "root"] {
        reject_workspace(dir.path(), action);
        let out = command(dir.path(), &[action, "--workspaces", "--json", "-s"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(out.stderr.is_empty(), "{out:?}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "ENOWORKSPACES");
        assert_eq!(
            report["error"]["summary"],
            "This command does not support workspaces."
        );

        let root = command(dir.path(), &[action]).output().unwrap();
        let implicit = command(&member, &[action]).output().unwrap();
        assert!(root.status.success(), "{root:?}");
        assert!(implicit.status.success(), "{implicit:?}");
        assert_eq!(root.stdout, implicit.stdout);

        let out = command(dir.path(), &[action, "-g", "-w", "a"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr)
                .contains("Workspaces not supported for global packages")
        );
    }
}

#[test]
fn implicit_workspace_rejection() {
    let dir = workspace();
    reject_workspace(&dir.path().join("packages/a"), "team");
}

#[test]
fn force_warning() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("package.json"), "{}").unwrap();
    let output = command(dir.path(), &["run", "--force"]).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("using --force Recommended protections disabled."));
    let silent = command(dir.path(), &["run", "--force", "--silent"])
        .output()
        .unwrap();
    assert!(silent.status.success(), "{silent:?}");
    assert!(silent.stderr.is_empty());
}

#[test]
fn load_debug_log() {
    use modpkg_cli::log_file::{LogFiles, LogStream};
    let dir = tempfile::tempdir().unwrap();
    let mut log = LogStream::new(LogFiles::new(dir.path(), "fixture"), 50_000, 5);
    log.log("silly", "test", "before load").unwrap();
    log.load(10).unwrap();
    log.log("silly", "test", "after load").unwrap();
    log.log("silly", "test", "hello\x00world").unwrap();
    assert_eq!(log.files().len(), 1);
    let debug = fs::read_to_string(&log.files()[0]).unwrap();
    assert!(debug.contains("silly test before load"));
    assert!(debug.contains("silly test after load"));
    assert!(debug.contains("hello^@world"));
}

#[test]
fn invalid_log_directory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("my_logs_dir");
    fs::write(&path, "A_TEXT_FILE").unwrap();
    let result = command(dir.path(), &["root", "--logs-dir=my_logs_dir"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), "A_TEXT_FILE");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

fn timed_root(root: &Path) {
    // mod creates the cache lazily. Ask for a timing file so this read-only
    // command needs a cache directory without fetching any registry data.
    let result = command(root, &["root", "--timing"])
        .env("npm_config_cache", root.join("cache"))
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
}

#[test]
fn creates_cache() {
    let dir = tempfile::tempdir().unwrap();
    timed_root(dir.path());
    assert!(dir.path().join("cache").is_dir());
}

#[test]
fn invalid_cache_directory() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    fs::write(&cache, "A_TEXT_FILE").unwrap();
    timed_root(dir.path());
    assert_eq!(fs::read_to_string(cache).unwrap(), "A_TEXT_FILE");
}

#[test]
fn lifecycle_color() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = r#"{"scripts":{"test":"node show.cjs"}}"#;
    fs::write(dir.path().join("package.json"), manifest).unwrap();
    fs::write(
        dir.path().join("show.cjs"),
        "process.stdout.write(process.env.COLOR)",
    )
    .unwrap();
    for (flag, expected) in [("--color=always", "1"), ("--no-color", "0")] {
        let out = command(dir.path(), &["run", "--silent", flag, "test"])
            .env("COLOR", "inherited")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, expected.as_bytes());
    }
}

#[test]
fn version_without_command_path() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = r#"{"name":"fixture","version":"1.2.3"}"#;
    fs::write(dir.path().join("package.json"), manifest).unwrap();
    let result = command(dir.path(), &["version"]).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert!(stdout.contains("fixture") && stdout.contains("1.2.3"));
}
