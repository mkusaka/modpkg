//! Ported from npm/cli test/lib/cli/exit-handler.js (ISC).
#[path = "../src/utils/error_message.rs"]
mod error_message;
#[path = "../src/utils/exit_handler.rs"]
mod handler;
use handler::{ExitHandler, merge_error};
use serde_json::{Value, json};

#[test]
fn standard_error() {
    let message = "Error: EBADTHING Something happened";
    assert_eq!(
        merge_error([], None, message, ""),
        json!({"error":{"code":"EBADTHING","summary":message,"detail":""}})
    );
    let dir = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args(["ci", "--json", "--offline", "--ignore-scripts"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let parsed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(parsed["error"]["summary"].is_string());
    assert_eq!(parsed["error"]["code"], "ENOENT");
    assert_eq!(
        parsed["error"]["detail"],
        "This is related to mod not being able to find a file.\n"
    );
}
#[test]
fn merged_buffers() {
    let message = "Error: EBADTHING Something happened";
    let output = merge_error(
        [json!({"output_data":1}), json!({"more_data":2})],
        None,
        message,
        "",
    );
    assert_eq!(
        output,
        json!({"output_data":1,"more_data":2,"error":{"code":"EBADTHING","summary":message,"detail":""}})
    );
}
#[test]
fn options_stop_at_child_separator() {
    let mut handler = ExitHandler::default();
    handler.options(
        &[
            "--json",
            "--no-json",
            "--loglevel",
            "silent",
            "--",
            "--json",
        ]
        .map(String::from),
    );
    assert!(handler.silent && !handler.json);
    handler.written = true;
    handler.report("no additional output");
}

#[test]
fn sensitive_info() {
    let source = "Error at registry: https://user:pass@registry.npmjs.org/";
    let stack = "dummy stack trace at https://user:pass@registry.npmjs.org/";
    let report = merge_error([], Some("ENOAUDIT"), source, stack);
    assert_eq!(
        report["error"]["summary"],
        "Error at registry: https://user:***@registry.npmjs.org/"
    );
    assert_eq!(
        report["error"]["detail"],
        "dummy stack trace at https://user:***@registry.npmjs.org/"
    );
    let token = format!("npm_{}", "x".repeat(36));
    assert_eq!(error_message::redact(&token), "npm_***");
    assert_eq!(
        error_message::redact("npm_config_cache"),
        "npm_config_cache"
    );
}

#[test]
fn missing_file() {
    let (summary, detail) = error_message::describe("ENOENT: foo");
    assert_eq!(summary, "foo");
    assert_eq!(
        detail,
        "This is related to mod not being able to find a file.\n"
    );
}

#[test]
fn missing_lock() {
    let (summary, detail) = error_message::describe("ENOLOCK: foo");
    assert_eq!(summary, "This command requires an existing lockfile.");
    assert_eq!(
        detail,
        "Try creating one first with: mod i --package-lock-only\nOriginal error: foo"
    );
}

fn invalid_file(name: &str, contents: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, contents).unwrap();
    modpkg_package_json::PackageJson::load_file(&path)
        .err()
        .unwrap()
}

#[test]
fn manifest_conflict() {
    let conflict: String =
        serde_json::from_str(include_str!("fixtures/merge-conflict.json")).unwrap();
    for text in [conflict.to_owned(), conflict.replace('\n', "\r\n")] {
        let message = invalid_file("package.json", &text);
        let (summary, detail) = error_message::describe(&message);
        assert_eq!(summary, "");
        assert_eq!(
            detail,
            "Merge conflict detected in your package.json.\n\nPlease resolve the package.json conflict and retry."
        );
    }
}

#[test]
fn bad_json() {
    for name in ["package.json", "blerg.json"] {
        let message = invalid_file(name, "not even slightly json");
        let (summary, detail) = error_message::describe(&message);
        assert!(summary.starts_with("Invalid package.json"));
        assert_eq!(
            detail,
            "Failed to parse JSON data.\nNote: package.json must be actual JSON, not just JavaScript."
        );
    }
}

fn cli(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("npm_config_offline", "true")
        .env("npm_config_cache", dir.join("cache"))
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn shellout_codes() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("package.json"), "{}").unwrap();
    for json in [false, true] {
        let mut args = vec!["exec", "--offline"];
        if json {
            args.push("--json");
        }
        args.extend(["--call", "exit 5"]);
        let out = cli(d.path(), &args);
        assert_eq!(out.status.code(), Some(5), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        if json {
            assert_eq!(
                serde_json::from_slice::<Value>(&out.stdout).unwrap(),
                json!({"error":{"code":5,"summary":"","detail":""}})
            );
        } else {
            assert!(out.stdout.is_empty(), "{out:?}");
        }
    }
    assert!(!d.path().join("cache/_logs").exists());
}

#[test]
fn ordinary_outcomes() {
    let mut h = ExitHandler::default();
    let mut args = vec!["exec".into(), "--call".into(), "--timing".into()];
    h.options(&args);
    h.configure(&mut args, 3).unwrap();
    assert_eq!(args[2], "--timing");
    assert_eq!(h.finish(Ok(())), 0);
    assert_eq!(h.finish(Err("foo bar".into())), 1);
    assert_eq!(h.finish(Err("banana stand".into())), 1);
    h.status = 404;
    assert_eq!(h.finish(Ok(())), 404);
}

fn file(dir: &std::path::Path, suffix: &str) -> String {
    let path = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.file_name().unwrap().to_string_lossy().ends_with(suffix))
        .unwrap();
    std::fs::read_to_string(path).unwrap()
}
#[test]
fn timing_success() {
    for level in ["notice", "silly"] {
        let d = tempfile::tempdir().unwrap();
        let out = cli(
            d.path(),
            &[
                "--timing",
                "--logs-dir",
                "logs",
                "doctor",
                "git",
                "--offline",
                "--loglevel",
                level,
            ],
        );
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let message = String::from_utf8(out.stderr).unwrap();
        assert_eq!(
            message.contains("Timing info written to:"),
            level == "silly",
            "{message}"
        );
        let v: Value = serde_json::from_str(&file(&d.path().join("logs"), "-timing.json")).unwrap();
        assert_eq!(v["metadata"]["command"], json!(["doctor"]));
        assert_eq!(v["metadata"]["version"], env!("CARGO_PKG_VERSION"));
        assert!(v["metadata"]["logfiles"][0].is_string());
        assert!(v["timers"]["npm:load"].is_number() && v["timers"]["npm"].is_number());
        assert!(v["timers"]["command:doctor"].is_number());
        assert_eq!(v["unfinishedTimers"], json!({}));
    }
}
#[test]
fn timing_errors() {
    let d = tempfile::tempdir().unwrap();
    let mut args = vec![
        "ci".to_string(),
        "--timing".into(),
        "--logs-dir".into(),
        d.path().display().to_string(),
        "--loglevel=silly".into(),
    ];
    let mut h = ExitHandler::default();
    h.options(&args);
    let end = args.len();
    h.configure(&mut args, end).unwrap();
    assert_eq!(
        h.finish(Err(
            "ECODE: Unknown error at https://user:pass@registry.invalid/".into()
        )),
        1
    );
    let log = file(d.path(), "-debug-0.log").replace("\r\n", "\n");
    assert!(log.contains("0 error code ECODE\n1 error Unknown error"));
    assert!(log.contains("A complete log of this run can be found in:"));
    assert!(!log.contains("user:pass"));
    for (i, line) in log.lines().enumerate() {
        assert!(line.starts_with(&format!("{i} ")));
    }
    let v: Value = serde_json::from_str(&file(d.path(), "-timing.json")).unwrap();
    let unfinished = v["unfinishedTimers"]["command:ci"].as_array().unwrap();
    assert_eq!(unfinished.len(), 2);
    assert!(unfinished.iter().all(Value::is_number));
}
#[test]
fn failed_log_writes() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("blocked"), "preserved").unwrap();
    let out = cli(
        d.path(),
        &["ci", "--offline", "--logs-dir=blocked", "--timing"],
    );
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        err.contains("ENOENT")
            && err.contains("error writing to the directory")
            && err.contains("timing could not write timing file"),
        "{err}"
    );
    assert_eq!(
        std::fs::read_to_string(d.path().join("blocked")).unwrap(),
        "preserved"
    );
    let out = cli(
        d.path(),
        &["ci", "--offline", "--logs-dir=disabled", "--logs-max=0"],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(!d.path().join("disabled").exists());
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("Log files were not written due to the config logs-max=0"),
        "{out:?}"
    );
}

fn timed_handler(root: &std::path::Path, enabled: bool) -> ExitHandler {
    let mut handler = ExitHandler::default();
    let mut args = vec![
        format!("--timing={enabled}"),
        "--logs-dir".to_owned(),
        root.display().to_string(),
    ];
    let end = args.len();
    handler.configure(&mut args, end).unwrap();
    assert!(args.is_empty());
    handler
}

#[test]
fn unfinished_timers() {
    let dir = tempfile::tempdir().unwrap();
    let mut handler = timed_handler(dir.path(), true);
    handler.timers.start("foo");
    handler.timers.start("bar");
    assert_eq!(handler.finish(Ok(())), 0);
    let data: Value = serde_json::from_str(&file(dir.path(), "-timing.json")).unwrap();
    assert_eq!(data["metadata"]["command"], json!([]));
    assert_eq!(data["metadata"]["version"], env!("CARGO_PKG_VERSION"));
    assert!(data["metadata"]["logfiles"][0].is_string());
    assert!(data["timers"]["npm"].is_number());
    for name in ["foo", "bar"] {
        let span = data["unfinishedTimers"][name].as_array().unwrap();
        assert_eq!(span.len(), 2);
        assert!(span.iter().all(Value::is_number));
        assert_eq!(span[1], data["timers"]["npm"]);
    }
}

#[test]
fn writes_timings_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut handler = timed_handler(dir.path(), true);
    handler.timers.start("foo");
    handler.timers.end("foo", |_, _| {});
    handler.timers.start("bar");
    assert_eq!(handler.finish(Ok(())), 0);
    let data: Value = serde_json::from_str(&file(dir.path(), "-timing.json")).unwrap();
    assert_eq!(data["metadata"]["command"], json!([]));
    assert!(data["metadata"]["version"].is_string());
    assert!(data["metadata"]["logfiles"][0].is_string());
    for name in ["npm:load", "foo"] {
        assert!(data["timers"][name].is_number());
    }
    let span = data["unfinishedTimers"]["bar"].as_array().unwrap();
    assert_eq!(span.len(), 2);
    assert!(span.iter().all(Value::is_number));
}

#[test]
fn no_timings_file_when_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let mut handler = timed_handler(dir.path(), false);
    assert_eq!(handler.finish(Ok(())), 0);
    let entries = std::fs::read_dir(dir.path()).unwrap();
    let names = entries.map(|entry| {
        let entry = entry.unwrap();
        entry.file_name().to_string_lossy().into_owned()
    });
    let names = names.collect::<Vec<_>>();
    assert!(names.iter().any(|n| n.ends_with("-debug-0.log")));
    assert!(!names.iter().any(|n| n.ends_with("-timing.json")));
}
