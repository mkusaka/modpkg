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
    let expected = format!("{}\n", env!("CARGO_PKG_VERSION"));
    for flag in ["-v", "--version"] {
        let out = invoke(tmp.path(), &[flag]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, expected.as_bytes());
        assert!(out.stderr.is_empty(), "{out:?}");
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
    }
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

#[cfg(unix)]
#[test]
fn report_warns_only_for_an_observed_runtime() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let node = root.join("node");
    fs::write(
        &node,
        "#!/bin/sh\nprintf '%s\\n' '{\"node\":\"12.6.0\",\"v8\":\"fixture\"}'\n",
    )
    .unwrap();
    fs::set_permissions(&node, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(root.join("package.json"), "{}").unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("PREFIX", root)
            .env("PATH", root)
            .env("npm_config_loglevel", "notice")
            .env("npm_config_offline", "true")
            .args(args)
            .output()
            .unwrap()
    };
    let report = run(&["install", "or", "whatever", "--versions", "--json"]);
    assert!(report.status.success(), "{report:?}");
    let value: serde_json::Value = serde_json::from_slice(&report.stdout).unwrap();
    assert_eq!(value["node"], "12.6.0");
    assert_eq!(value["v8"], "fixture");
    assert_eq!(value["npm"], "12.2.3");
    let stderr = String::from_utf8(report.stderr).unwrap();
    assert!(stderr.contains("npm v12.2.3 does not support Node.js 12.6.0."));
    let quiet = run(&["--versions", "--json", "--silent"]);
    assert!(quiet.status.success(), "{quiet:?}");
    assert_eq!(quiet.stdout, report.stdout);
    assert!(quiet.stderr.is_empty());
    let native = run(&["--version"]);
    assert!(native.status.success(), "{native:?}");
    assert!(native.stderr.is_empty());
}

#[test]
fn version_report_does_not_log_registry_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("package.json"), "{}").unwrap();
    for flags in [
        &["--registry", "https://u:password@npmjs.org/password"][..],
        &["--registry=https://u:password@npmjs.org"],
    ] {
        let mut args = vec!["version", "--versions", "--json"];
        args.extend_from_slice(flags);
        let out = invoke(root, &args);
        assert!(out.status.success(), "{out:?}");
        for stream in [&out.stdout, &out.stderr] {
            let text = String::from_utf8_lossy(stream);
            assert!(!text.contains("password"));
            assert!(!text.contains("npmjs.org"));
        }
    }
}

#[test]
fn load_error_reaches_exit() {
    let err = String::from("test load error");
    let failed: Result<(), &String> = Err(&err);
    let mut calls = Vec::new();
    modpkg_cli::entry::finish::<_, (), _>(failed, None, |result, _| {
        calls.push(result.unwrap_err());
    });
    assert_eq!(calls.len(), 1);
    assert!(std::ptr::eq(calls[0], &err));

    let tmp = tempfile::tempdir().unwrap();
    let out = invoke(tmp.path(), &["root", "--logs-max=invalid"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty(), "{out:?}");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(stderr.trim(), "mod error EUSAGE: invalid logs-max");
}

fn check_update(result: Option<&'static str>) -> Option<&'static str> {
    let (send, receive) = std::sync::mpsc::channel();
    let notifier = std::thread::spawn(move || send.send(result).unwrap());
    // Settle the simulated notifier before inspecting the exit state.
    notifier.join().unwrap();
    modpkg_cli::entry::finish(Ok::<(), String>(()), Some(receive), |outcome, update| {
        outcome.unwrap();
        update
    })
}

#[test]
fn ready_update() {
    let notice = "you should update npm!";
    assert_eq!(check_update(Some(notice)), Some(notice));
}

#[test]
fn no_update() {
    assert_eq!(check_update(None), None);
}

#[test]
fn unfinished_update_does_not_delay_exit() {
    let (send, receive) = std::sync::mpsc::channel::<Option<String>>();
    let ok: Result<(), String> = Ok(());
    let status = modpkg_cli::entry::finish(ok, Some(receive), |result, notice| {
        result.unwrap();
        assert!(notice.is_none());
        17
    });
    assert_eq!(status, 17);
    assert!(send.send(Some("late".into())).is_err());
}
