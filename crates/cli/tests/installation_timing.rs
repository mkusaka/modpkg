//! Offline end-to-end coverage of npm/cli lib/utils/timers.js with Arborist.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn cli(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    cmd.current_dir(root)
        .env_remove("NPM_CONFIG_TIMING")
        .env_remove("npm_config_timing")
        .env_remove("NPM_CONFIG_CACHE")
        .env("npm_config_cache", root.join("cache"));
    cmd
}

fn project(root: &Path) {
    fs::write(root.join("package.json"), r#"{"name":"private-project"}"#).unwrap();
    let source = root.join("src");
    fs::create_dir(&source).unwrap();
    for name in ["alpha", "beta", "development"] {
        fs::write(
            source.join("package.json"),
            json!({"name":name,"version":"1.0.0"}).to_string(),
        )
        .unwrap();
        let out = cli(root)
            .args(["pack", "./src", "--offline", "--ignore-scripts"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    let pkg = json!({
        "name":"private-project",
        "version":"1.0.0",
        "dependencies":{"alpha":"file:alpha-1.0.0.tgz","beta":"file:beta-1.0.0.tgz"},
        "devDependencies":{"development":"file:development-1.0.0.tgz"}
    });
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
}

fn report(logs: &Path) -> Value {
    let files = fs::read_dir(logs)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().ends_with("-timing.json"))
        .collect::<Vec<_>>();
    assert_eq!(files.len(), 1, "{files:?}");
    let raw = fs::read_to_string(&files[0]).unwrap();
    assert!(!raw.contains("private-project"));
    assert!(!raw.contains(".tgz"));
    serde_json::from_str(&raw).unwrap()
}

#[test]
fn install_and_ci_time_extracted_packages_without_polluting_json() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    project(root);
    for command in ["install", "ci"] {
        let logs = root.join(format!("{command}-logs"));
        let out = cli(root)
            .env("npm_config_timing", "false")
            .args([
                command,
                "--timing",
                "--offline",
                "--ignore-scripts",
                "--omit=dev",
                "--maxsockets=2",
                "--no-audit",
                "--no-fund",
                "--json",
                "--logs-dir",
            ])
            .arg(&logs)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let summary: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(summary["added"], 2, "{summary}");
        assert!(summary.get("timers").is_none());
        let stderr = String::from_utf8(out.stderr).unwrap();
        let data = report(&logs);
        assert_eq!(data["metadata"]["command"], json!([command]));
        assert_eq!(data["unfinishedTimers"], json!({}));
        let timers = &data["timers"];
        assert!(timers[format!("command:{command}")].is_u64());
        for name in [
            "build",
            "build:deps",
            "build:queue",
            "reify",
            "reify:loadTrees",
            "reify:retireShallow",
            "reify:trash",
            "reify:unpack",
            "reifyNode:node_modules/alpha",
            "reifyNode:node_modules/beta",
        ] {
            let ms = timers[name].as_u64().unwrap();
            let message = format!("mod timing {name} Completed in {ms}ms");
            assert_eq!(stderr.matches(&message).count(), 1, "{stderr}");
        }
        assert!(timers.get("idealTree:userRequests").is_none());
        assert!(timers.get("reifyNode:node_modules/development").is_none());
        assert!(!root.join("node_modules/development").exists());
        for name in ["reify:save", "reify:diffTrees"] {
            assert_eq!(timers[name].is_u64(), command == "install", "{timers}");
            let line = format!("mod timing {name} Completed in ");
            assert_eq!(
                stderr.matches(&line).count(),
                usize::from(command == "install"),
                "{stderr}"
            );
        }
        if command == "install" {
            assert!(timers["idealTree:#root"].is_u64());
            assert!(timers["idealTree:fixDepFlags"].is_u64());
        }
    }
}

#[test]
fn inherited_timing_obeys_cli_precedence_and_dry_run() {
    for (key, value, flag, expected) in [
        ("npm_config_timing", "true", None, true),
        ("NPM_CONFIG_TIMING", "true", None, true),
        ("npm_config_timing", "true", Some("--no-timing"), false),
        ("npm_config_timing", "true", Some("--timing=false"), false),
        ("npm_config_timing", "false", None, false),
        ("npm_config_timing", "", None, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"dry-app"}"#).unwrap();
        let out = cli(root)
            .env(key, value)
            .args([
                "install",
                "--offline",
                "--no-audit",
                "--ignore-scripts",
                "--dry-run",
                "--json",
            ])
            .args(flag)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let summary: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(summary["added"], 0);
        assert!(!root.join("node_modules").exists());
        assert!(!root.join("package-lock.json").exists());
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(stderr.contains("mod timing "), expected, "{stderr}");
        let logs = root.join("cache/_logs");
        if expected {
            let data = report(&logs);
            assert!(data["timers"]["command:install"].is_u64());
            assert!(data["timers"]["reify:loadTrees"].is_u64());
            assert!(data["timers"]["reify:diffTrees"].is_u64());
            assert!(data["timers"].get("reify:save").is_none());
            assert!(data["timers"].get("reify:unpack").is_none());
        } else {
            assert!(!logs.exists());
        }
    }
}

#[test]
fn explicit_local_install_times_request_preparation_once() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    project(root);
    fs::write(root.join("package.json"), r#"{"name":"private-project"}"#).unwrap();
    let logs = root.join("request-logs");
    let out = cli(root)
        .args([
            "install",
            "./alpha-1.0.0.tgz",
            "--timing",
            "--offline",
            "--ignore-scripts",
            "--no-audit",
            "--logs-dir",
        ])
        .arg(&logs)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let data = report(&logs);
    let ms = data["timers"]["idealTree:userRequests"].as_u64().unwrap();
    let line = format!("mod timing idealTree:userRequests Completed in {ms}ms");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(stderr.matches(&line).count(), 1, "{stderr}");
    assert!(root.join("node_modules/alpha/package.json").is_file());
}

#[test]
fn lock_only_stages_and_publishes_once_while_no_save_skips_both() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    project(root);
    let public = root.join("package-lock.json");
    for (flag, save) in [("--no-save", false), ("--package-lock-only", true)] {
        let logs = root.join(format!("logs{flag}"));
        let out = cli(root)
            .args([
                "install",
                flag,
                "--timing",
                "--offline",
                "--ignore-scripts",
                "--no-audit",
                "--logs-dir",
            ])
            .arg(&logs)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let data = report(&logs);
        let timers = &data["timers"];
        assert!(timers["reify:loadTrees"].is_u64());
        assert_eq!(timers["reify:save"].is_u64(), save, "{timers}");
        assert_eq!(timers["reify:diffTrees"].is_u64(), !save, "{timers}");
        assert_eq!(public.is_file(), save);
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(
            stderr
                .matches("mod timing reify:save Completed in ")
                .count(),
            usize::from(save),
            "{stderr}"
        );
    }
    let lock: Value = serde_json::from_slice(&fs::read(public).unwrap()).unwrap();
    assert_eq!(lock["packages"]["node_modules/alpha"]["version"], "1.0.0");
}

fn timed_preview(root: &Path, args: &[&str]) -> std::process::Output {
    let logs = tempfile::tempdir_in(root).unwrap();
    let out = cli(root)
        .args(args)
        .args([
            "--dry-run",
            "--offline",
            "--ignore-scripts",
            "--no-audit",
            "--timing",
            "--logs-dir",
        ])
        .arg(logs.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?} {out:?}");
    let data = report(logs.path());
    let timers = &data["timers"];
    let ms = timers["idealTree:userRequests"].as_u64().unwrap();
    let line = format!("mod timing idealTree:userRequests Completed in {ms}ms");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(stderr.matches(&line).count(), 1, "{stderr}");
    assert!(timers.get("reify:save").is_none());
    out
}

#[test]
fn named_and_all_updates_time_selection_once() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    project(root);
    let prefix = root.join("prefix");
    fs::create_dir(&prefix).unwrap();
    let path = prefix.to_str().unwrap();
    for args in [
        &["update", "alpha"][..],
        &["update"],
        &["update", "-g", "--prefix", path, "absent"],
        &["update", "-g", "--prefix", path],
    ] {
        timed_preview(root, args);
    }
    assert!(!root.join("node_modules").exists());
    assert!(!root.join("package-lock.json").exists());
}

#[test]
fn dedupe_times_initial_candidates_once_before_replacement() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (loc, pkg) in [
        ("", json!({"name":"root","dependencies":{"a":"1","x":"1"}})),
        (
            "node_modules/a",
            json!({"name":"a","version":"1.0.0","dependencies":{"x":"1"}}),
        ),
        ("node_modules/x", json!({"name":"x","version":"1.0.0"})),
        (
            "node_modules/a/node_modules/x",
            json!({"name":"x","version":"1.1.0"}),
        ),
    ] {
        fs::create_dir_all(root.join(loc)).unwrap();
        fs::write(root.join(loc).join("package.json"), pkg.to_string()).unwrap();
    }
    let out = timed_preview(root, &["dedupe", "--json"]);
    let summary: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(summary["removed"], 1, "{summary}");
    assert!(root.join("node_modules/a/node_modules/x").is_dir());
}
