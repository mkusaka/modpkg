//! Verify npmrc policies reach both the strict preflight and lifecycle queues.
use serde_json::json;
use std::{fs, path::Path, process::Command};
fn invoke(path: &Path, args: &[&str], ok: bool) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_config_")
        {
            cmd.env_remove(key);
        }
    }
    let out = cmd
        .current_dir(path)
        .env("HOME", path.join("home"))
        .env("USERPROFILE", path.join("home"))
        .env("PREFIX", path.join("global"))
        .env("npm_config_cache", path.join("cache"))
        .env("npm_config_offline", "true")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?}: {out:?}");
    String::from_utf8(out.stderr).unwrap()
}

#[test]
fn scoped_flag_rejected_before_project_changes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    for args in [
        vec!["install", "--allow-scripts", "canvas"],
        vec!["install", "--allow-scripts=canvas", "--package-lock-only"],
        vec!["ci", "--allow-scripts=canvas"],
    ] {
        assert!(invoke(root, &args, false).contains("EALLOWSCRIPTS"));
        assert!(!root.join("package-lock.json").exists());
        assert!(!root.join("node_modules").exists());
    }
}
#[test]
fn project_npmrc_does_not_change_lockfile() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("fixture")).unwrap();
    let pkg = json!({"name":"fixture","version":"1.0.0","scripts":{"install":"node record.cjs"}});
    fs::write(root.join("fixture/package.json"), pkg.to_string()).unwrap();
    fs::write(
        root.join("fixture/record.cjs"),
        "require('fs').writeFileSync('marker','ok')",
    )
    .unwrap();
    invoke(root, &["pack", "./fixture", "--ignore-scripts"], true);
    let mut host = json!({"name":"root","version":"1.0.0","dependencies":{"fixture":"file:fixture-1.0.0.tgz"}});
    fs::write(root.join("package.json"), host.to_string()).unwrap();
    fs::write(
        root.join(".npmrc"),
        "allow-scripts=file:fixture-1.0.0.tgz\n",
    )
    .unwrap();
    invoke(root, &["install", "--strict-allow-scripts"], true);
    let marker = root.join("node_modules/fixture/marker");
    assert_eq!(fs::read_to_string(&marker).unwrap(), "ok");
    let lock = fs::read_to_string(root.join("package-lock.json")).unwrap();
    assert!(!lock.contains("allowScripts"));
    assert_eq!(
        fs::read_to_string(root.join("package.json")).unwrap(),
        host.to_string()
    );
    fs::remove_file(&marker).unwrap();
    invoke(root, &["ci", "--strict-allow-scripts"], true);
    assert_eq!(fs::read_to_string(&marker).unwrap(), "ok");
    host["allowScripts"] = json!({"file:fixture-1.0.0.tgz":false});
    fs::write(root.join("package.json"), host.to_string()).unwrap();
    let warnings = invoke(root, &["ci", "--strict-allow-scripts"], true);
    assert!(
        warnings.contains(".npmrc allow-scripts setting is being ignored because package.json")
    );
    assert!(!marker.exists());
    assert_eq!(
        lock,
        fs::read_to_string(root.join("package-lock.json")).unwrap()
    );
}
