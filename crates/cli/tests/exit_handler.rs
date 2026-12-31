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
    assert_eq!(parsed["error"]["code"], "EUSAGE");
    assert!(parsed["error"]["summary"].as_str().unwrap().starts_with(
        "The `mod ci` command can only install with an existing\npackage-lock.json with lockfileVersion >= 1."
    ));
    assert_eq!(parsed["error"]["detail"], "");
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
        assert_eq!(
            String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n"),
            "mod notice run npx\nmod notice run exit 5\n"
        );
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
    h.configure(&mut args, 3, None).unwrap();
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
    h.configure(&mut args, end, None).unwrap();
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
        err.contains("mod error code EUSAGE")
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
    handler.configure(&mut args, end, None).unwrap();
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

use modpkg_cli::update_notifier::{Check, Notification};
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

fn notice_marker(root: &Path) -> PathBuf {
    root.join(".npm/_update-notifier-last-checked")
}

fn notification(root: &Path, level: &str) -> Notification {
    let env = BTreeMap::from([
        ("HOME".into(), root.join("home").display().to_string()),
        ("PREFIX".into(), root.join("prefix").display().to_string()),
    ]);
    let options = BTreeMap::from([
        ("cache".into(), root.join(".npm").display().to_string()),
        ("loglevel".into(), level.to_owned()),
    ]);
    let config = modpkg_config::Config::load_from(root, &env, &options, None).unwrap();
    let check = Check {
        version: "124.0.0-beta.0",
        node: "v24.24.0",
        command: "help",
        ci: false,
        argv: &[],
    };
    let data = include_str!("fixtures/update-npm.json");
    check
        .check(&config, |_| Some(serde_json::from_str(data).unwrap()))
        .unwrap()
}

fn ready_notice(root: &Path, level: &str) -> (ExitHandler, String) {
    let notice = notification(root, level);
    let expected = notice.message().to_owned();
    let (tx, rx) = mpsc::channel();
    assert!(tx.send(Some(notice)).is_ok());
    let mut handler = ExitHandler::default();
    handler.options(&["--loglevel".into(), level.into()]);
    handler.update_check = Some(rx);
    (handler, expected)
}

#[test]
fn notice_at_error_level() {
    let dir = tempfile::tempdir().unwrap();
    let (mut handler, expected) = ready_notice(dir.path(), "error");
    let mut out = Vec::new();
    assert_eq!(handler.finish_with_notice_output(Ok(()), &mut out), 0);
    assert_eq!(out, expected.as_bytes());
    assert!(std::fs::read(notice_marker(dir.path())).unwrap().is_empty());
}

struct NoticeOutput {
    marker: PathBuf,
    bytes: Vec<u8>,
    broken: bool,
    flushed: bool,
}

impl Write for NoticeOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        assert!(!self.marker.exists());
        self.bytes.extend_from_slice(bytes);
        if self.broken {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        assert!(!self.marker.exists());
        assert!(!self.bytes.is_empty());
        self.flushed = true;
        Ok(())
    }
}

#[test]
fn drain_before_recording() {
    let dir = tempfile::tempdir().unwrap();
    let (mut handler, expected) = ready_notice(dir.path(), "error");
    let mut out = NoticeOutput {
        marker: notice_marker(dir.path()),
        bytes: Vec::new(),
        broken: false,
        flushed: false,
    };
    assert_eq!(handler.finish_with_notice_output(Ok(()), &mut out), 0);
    assert!(out.flushed);
    assert_eq!(out.bytes, expected.as_bytes());
    assert!(out.marker.is_file());
}

#[test]
fn broken_notice_preserves_status() {
    let dir = tempfile::tempdir().unwrap();
    let (mut handler, expected) = ready_notice(dir.path(), "error");
    handler.status = 7;
    let mut out = NoticeOutput {
        marker: notice_marker(dir.path()),
        bytes: Vec::new(),
        broken: true,
        flushed: false,
    };
    assert_eq!(handler.finish_with_notice_output(Ok(()), &mut out), 7);
    assert_eq!(out.bytes, expected.as_bytes());
    assert!(!out.flushed);
    assert!(!out.marker.exists());
}

#[test]
fn notice_during_flush() {
    struct Late {
        sender: mpsc::Sender<Option<Notification>>,
        notice: Option<Notification>,
    }

    impl Write for Late {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            panic!("late notification must not be printed")
        }

        fn flush(&mut self) -> io::Result<()> {
            let _ = self.sender.send(self.notice.take());
            Ok(())
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let (sender, receiver) = mpsc::channel();
    let mut out = Late {
        sender,
        notice: Some(notification(dir.path(), "notice")),
    };
    let mut handler = ExitHandler::default();
    handler.options(&["--loglevel=notice".into()]);
    handler.update_check = Some(receiver);
    assert_eq!(handler.finish_with_notice_output(Ok(()), &mut out), 0);
    assert!(out.notice.is_none());
    assert!(!notice_marker(dir.path()).exists());
}

#[test]
fn silent_notice_consumes_throttle() {
    let dir = tempfile::tempdir().unwrap();
    let (mut handler, _) = ready_notice(dir.path(), "silent");
    assert!(handler.silent);
    let mut out = Vec::new();
    assert_eq!(handler.finish_with_notice_output(Ok(()), &mut out), 0);
    assert!(out.is_empty());
    assert!(notice_marker(dir.path()).is_file());
}

#[test]
fn verbose_notice_record_failure() {
    let dir = tempfile::tempdir().unwrap();
    let (mut handler, expected) = ready_notice(dir.path(), "verbose");
    let marker = notice_marker(dir.path());
    std::fs::create_dir_all(&marker).unwrap();
    let mut out = Vec::new();
    assert_eq!(handler.finish_with_notice_output(Ok(()), &mut out), 0);
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with(&expected));
    assert!(text.contains("verbose update-notifier could not record notification timestamp"));
    assert!(marker.is_dir());
}

// Capture the handler's real stderr without redirecting parallel tests.
fn command_error(test: &str, command: &str, message: &str, status: Option<i32>) {
    const CHILD: &str = "MOD_EXIT_HANDLER_TEST_CHILD";
    if std::env::var(CHILD).as_deref() == Ok(test) {
        let mut handler = ExitHandler::default();
        let mut args = vec![command.to_owned(), "--no-timing".into()];
        if command == "exec" {
            args.extend(["-c".into(), "exit".into()]);
        }
        let end = args.len();
        handler.configure(&mut args, end, None).unwrap();
        if let Some(code) = status {
            handler.status = code;
        }
        let code = handler.finish(Err(message.to_owned()));
        std::process::exit(code);
    }
    let dir = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .current_dir(dir.path())
        .args(["--exact", test, "--nocapture"])
        .env(CHILD, test)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let stderr = String::from_utf8(out.stderr).unwrap().replace("\r\n", "\n");
    assert_eq!(stderr, format!("mod error {message}\n"));
    // Only the Rust test harness should write to stdout.
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(!stdout.contains(message));
    assert!(!stdout.contains("\"error\""));
}

#[test]
fn string_error() {
    command_error("string_error", "root", "foo bar", None);
}

#[test]
fn shellout_string_code() {
    command_error("shellout_string_code", "exec", "banana stand", None);
}

#[test]
fn shellout_error_with_zero_status() {
    command_error(
        "shellout_error_with_zero_status",
        "exec",
        "unexpected command error",
        Some(0),
    );
}

#[test]
fn install_reports_arborist_phases_only_when_timed() {
    for (timing, level) in [
        ("--timing", "notice"),
        ("--timing=true", "silent"),
        ("--no-timing", "notice"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("local")).unwrap();
        std::fs::write(
            root.join("package.json"),
            r#"{"name":"private-fixture","dependencies":{"local":"file:./local"}}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("local/package.json"),
            r#"{"name":"local","version":"1.0.0"}"#,
        )
        .unwrap();
        let out = cli(
            root,
            &[
                "install",
                "--offline",
                "--ignore-scripts",
                "--no-fund",
                "--no-audit",
                "--loglevel",
                level,
                timing,
            ],
        );
        assert!(out.status.success(), "{out:?}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        let logs = root.join("cache/_logs");
        if timing == "--no-timing" {
            assert!(!logs.exists());
            assert!(!stderr.contains("mod timing "));
            continue;
        }
        let text = file(&logs, "-timing.json");
        let data: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(data["metadata"]["command"], json!(["install"]));
        assert_eq!(data["unfinishedTimers"], json!({}));
        assert!(!text.contains("private-fixture"));
        for name in ["reify", "command:install", "npm"] {
            let elapsed = data["timers"][name].as_u64().unwrap();
            let message = format!("mod timing {name} Completed in {elapsed}ms");
            assert_eq!(stderr.contains(&message), level != "silent", "{stderr}");
        }
    }
}

#[test]
fn external_timer_completion_replaces_the_previous_duration() {
    let dir = tempfile::tempdir().unwrap();
    let mut handler = timed_handler(dir.path(), true);
    let mut lines = Vec::new();
    for elapsed in [41, 2] {
        handler.timers.record("phase", elapsed, |level, line| {
            assert_eq!(level, "timing");
            lines.push(line.to_owned());
        });
    }
    assert_eq!(lines, ["phase Completed in 41ms", "phase Completed in 2ms"]);
    assert_eq!(handler.finish(Ok(())), 0);
    let data: Value = serde_json::from_str(&file(dir.path(), "-timing.json")).unwrap();
    assert_eq!(data["timers"]["phase"], 2);
}

#[test]
fn negative_log_limit_preserves_the_configured_number_without_writing_a_log() {
    let dir = tempfile::tempdir().unwrap();
    let out = cli(
        dir.path(),
        &["ci", "--offline", "--logs-dir=disabled", "--logs-max=-2"],
    );
    assert_eq!(out.status.code(), Some(1));
    let diagnostic = String::from_utf8(out.stderr).unwrap();
    assert!(
        diagnostic.contains("Log files were not written due to the config logs-max=-2"),
        "{diagnostic}"
    );
    assert!(!dir.path().join("disabled").exists());
}

#[test]
fn missing_manifest_forwards_the_signed_libuv_errno() {
    let mut handler = ExitHandler::default();
    handler.options(&["--silent".into()]);
    let message = error_message::missing_manifest(std::path::Path::new("package.json"));
    let errno = if cfg!(windows) { -4058 } else { -2 };
    assert_eq!(handler.finish(Err(message)), errno);
}

#[test]
fn json_code_is_inferred_only_from_a_leading_npm_error() {
    for (summary, expected) in [
        ("ENOENT: open", Some("ENOENT")),
        ("Error: EACCES denied", Some("EACCES")),
        ("Error: EUNKNOWN_FIELD", Some("EUNKNOWN")),
        ("Error: E401", None),
        ("help process exited with code: ENOENT", None),
        ("failed to open: EACCES", None),
        ("unknown EUSAGE", None),
    ] {
        let report = merge_error([], None, summary, "");
        let error = &report["error"];
        assert_eq!(error["summary"], summary);
        assert_eq!(error.get("code").and_then(Value::as_str), expected);
    }
    let explicit = merge_error([], Some("E401"), "authorization required", "");
    assert_eq!(explicit["error"]["code"], "E401");
}

#[test]
fn missing_script_shell_preserves_the_signed_system_status() {
    use std::path::Path;
    let message = error_message::missing_shell(Path::new("missing shell"), Path::new("demo"));
    let mut handler = ExitHandler::default();
    handler.silent = true;
    assert_eq!(
        handler.finish(Err(message)),
        if cfg!(windows) { -4058 } else { -2 }
    );
}

#[test]
fn missing_manifest_after_virtual_validation_keeps_enoent_and_log_status() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let lock = root.join("package-lock.json");
    let content = r#"{"lockfileVersion":3,"packages":{"":{}}}"#;
    std::fs::write(&lock, content).unwrap();
    std::fs::write(root.join("blocked"), "preserved").unwrap();
    for mode in ["--logs-dir=blocked", "--silent"] {
        let out = cli(
            root,
            &["ci", "--json", "--offline", "--ignore-scripts", mode],
        );
        assert_eq!(
            out.status.code(),
            Some(if cfg!(windows) { -4058 } else { 254 }),
            "{out:?}"
        );
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["error"]["code"], "ENOENT");
        let summary = report["error"]["summary"].as_str().unwrap();
        assert!(summary.starts_with(
            "Could not read package.json: Error: ENOENT: no such file or directory, open '"
        ));
        let suffix = std::path::Path::new(root.file_name().unwrap()).join("package.json");
        assert!(
            summary.ends_with(&format!("{}'", suffix.display())),
            "{summary}"
        );
        assert_eq!(
            report["error"]["detail"],
            "This is related to mod not being able to find a file."
        );
        if mode == "--silent" {
            assert!(out.stderr.is_empty(), "{out:?}");
        } else {
            let stderr = String::from_utf8(out.stderr).unwrap();
            assert!(stderr.contains("mod error code ENOENT"), "{stderr}");
            assert!(
                stderr.contains("error writing to the directory"),
                "{stderr}"
            );
        }
        assert_eq!(std::fs::read_to_string(&lock).unwrap(), content);
        assert_eq!(
            std::fs::read_to_string(root.join("blocked")).unwrap(),
            "preserved"
        );
        assert!(!root.join("node_modules").exists());
    }
}

#[test]
fn silent_nested_failure_keeps_the_outer_report_in_charge() {
    const CHILD: &str = "MOD_NESTED_REPORT_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        handler::report_nested_script_error("ENESTED: failed script", false, true);
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "silent_nested_failure_keeps_the_outer_report_in_charge",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("ENESTED"));
}

// npm/cli 7acc3775 test/lib/cli/exit-handler.js "timing with no error".
// nopt validatePath resolves logs-dir before npm selects a local prefix.
#[test]
fn timing_and_debug_logs_resolve_against_the_invocation_directory() {
    for option in [Some("absent/../logs"), None] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let app = root.join("app");
        std::fs::create_dir(&app).unwrap();
        std::fs::write(app.join("package.json"), "{}").unwrap();
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_cache", "cache")
            .env("npm_config_offline", "true")
            .args(["--prefix", "app", "run", "--timing"])
            .args(["--if-present", "missing"]);
        let logs = if let Some(path) = option {
            cmd.args(["--logs-dir", path]);
            "logs"
        } else {
            "cache/_logs"
        };
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let text = file(&root.join(logs), "-timing.json");
        let data: Value = serde_json::from_str(&text).unwrap();
        let debug = data["metadata"]["logfiles"][0].as_str().unwrap();
        assert!(std::path::Path::new(debug).is_file());
        assert!(!app.join(logs).exists());
        assert!(!root.join("absent").exists());
    }
}
