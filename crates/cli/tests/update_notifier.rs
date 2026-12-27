//! npm/cli test/lib/cli/update-notifier.js using the pinned registry response.
use modpkg_cli::update_notifier::{Check, Notification};
use modpkg_config::Config;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const CURRENT: &str = "123.420.69";
const BETA: &str = "124.0.0-beta.0";
const DAY: u64 = 86_400;

fn context(version: &str) -> Check<'_> {
    Check {
        version,
        node: "v24.24.0",
        ci: false,
        command: "help",
        argv: &[],
    }
}

fn marker(root: &Path) -> PathBuf {
    root.join(".npm/_update-notifier-last-checked")
}

fn config(root: &Path, options: &[(&str, &str)]) -> Config {
    let env = BTreeMap::from([
        ("HOME".into(), root.join("home").display().to_string()),
        ("PREFIX".into(), root.join("prefix").display().to_string()),
    ]);
    let cache = root.join(".npm").display().to_string();
    let mut cli = BTreeMap::from([("cache".into(), cache)]);
    for &(key, value) in options {
        cli.insert(key.to_owned(), value.to_owned());
    }
    Config::load_from(root, &env, &cli, None).unwrap()
}

fn packument() -> serde_json::Value {
    serde_json::from_str(include_str!("fixtures/update-npm.json")).unwrap()
}

fn run(
    check: Check<'_>,
    options: &[(&str, &str)],
    age: Option<u64>,
    expected: usize,
) -> Option<String> {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cfg = config(root, options);
    let now = SystemTime::now();
    let mut calls = 0;
    let result = check.check_at(
        &cfg,
        now,
        |path| {
            assert_eq!(path, marker(root));
            let elapsed = age.ok_or_else(|| io::Error::other("blorg"))?;
            Ok(now - Duration::from_secs(elapsed))
        },
        |name| {
            assert_eq!(name, "npm");
            calls += 1;
            Some(packument())
        },
    );
    assert_eq!(calls, expected, "{}", check.version);
    assert!(!marker(root).exists());
    result.map(|notice| notice.message().to_owned())
}

#[test]
fn elapsed_without_update() {
    assert!(run(context(CURRENT), &[], Some(2 * DAY), 1).is_none());
}

#[test]
fn disabled() {
    let options = [("update-notifier", "false")];
    assert!(run(context(CURRENT), &options, None, 0).is_none());
}

#[test]
fn offline() {
    let options = [("offline", "true")];
    assert!(run(context(BETA), &options, None, 0).is_none());
}

#[test]
fn installing_npm() {
    let mut check = context(CURRENT);
    check.command = "install";
    check.argv = &["npm"];
    assert!(run(check, &[("global", "true")], None, 0).is_none());
}

#[test]
fn installing_spec() {
    for command in ["install", "update"] {
        let mut check = context(CURRENT);
        check.command = command;
        check.argv = &["npm@latest"];
        assert!(run(check, &[("global", "true")], None, 0).is_none());
    }
}

#[test]
fn same_as_latest() {
    assert!(run(context(CURRENT), &[], Some(DAY + 1), 1).is_none());
}

#[test]
fn stat_error() {
    assert!(run(context(CURRENT), &[], None, 1).is_none());
}

#[test]
fn ignore_packument_error() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = config(tmp.path(), &[]);
    let mut called = false;
    let result = context(BETA).check(&cfg, |_| {
        called = true;
        None
    });
    assert!(called);
    assert!(result.is_none());
    assert!(!marker(tmp.path()).exists());
}

#[test]
fn already_on_next() {
    assert!(run(context("123.421.70"), &[], None, 2).is_none());
}

#[test]
fn latest_beta() {
    assert!(run(context("124.0.0-beta.99999"), &[], None, 1).is_none());
}

#[test]
fn continuous_integration() {
    let mut check = context(CURRENT);
    check.ci = true;
    assert!(run(check, &[], None, 0).is_none());
}

#[test]
fn daily_stable() {
    for age in [DAY - 300, DAY] {
        assert!(run(context(CURRENT), &[], Some(age), 0).is_none());
    }
}

#[test]
fn after_one_day() {
    assert!(run(context(CURRENT), &[], Some(DAY + 300), 1).is_none());
}

#[test]
fn daily_prerelease() {
    assert!(run(context(BETA), &[], Some(DAY - 300), 0).is_none());
}

#[test]
fn engine_compatibility() {
    let mut check = context("123.420.70");
    check.node = "v1.0.0";
    let notice = run(check, &[], None, 1).unwrap();
    assert_eq!(
        notice,
        concat!(
            "\nNew minor version of npm available! 123.420.70 -> 123.421.60\n",
            "Changelog: https://github.com/npm/cli/releases/tag/v123.421.60\n",
            "To update run: npm install -g npm@123.421.60\n"
        )
    );
}

#[test]
fn notification_snapshots() {
    let raw = include_str!("fixtures/update-notifications.json");
    let cases: Vec<(String, bool, usize, String)> = serde_json::from_str(raw).unwrap();
    assert_eq!(cases.len(), 12);
    for (version, color, calls, expected) in cases {
        let options = [("color", if color { "always" } else { "false" })];
        let notice = run(context(&version), &options, None, calls).unwrap();
        assert_eq!(notice, expected, "{version}, color={color}");
    }
}

// Exit delivery cases from npm/cli test/lib/cli/exit-handler.js.
fn pending(root: &Path, level: &str) -> Notification {
    let cfg = config(root, &[("loglevel", level)]);
    context(BETA).check(&cfg, |_| Some(packument())).unwrap()
}

#[test]
fn notify_at_error_level() {
    let tmp = tempfile::tempdir().unwrap();
    let notice = pending(tmp.path(), "error");
    let expected = notice.message().to_owned();
    let mut output = Vec::new();
    notice.deliver(&mut output).unwrap();
    assert_eq!(String::from_utf8(output).unwrap(), expected);
    assert_eq!(fs::read_to_string(marker(tmp.path())).unwrap(), "");
}

struct Output {
    marker: PathBuf,
    bytes: Vec<u8>,
    fail: bool,
    flushed: bool,
}

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        assert!(!self.marker.exists());
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        assert!(!self.marker.exists());
        assert!(!self.bytes.is_empty());
        self.flushed = true;
        if self.fail {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(())
    }
}

#[test]
fn flush_before_recording() {
    for fail in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let notice = pending(tmp.path(), "error");
        let expected = notice.message().to_owned();
        let mut out = Output {
            marker: marker(tmp.path()),
            bytes: Vec::new(),
            fail,
            flushed: false,
        };
        let result = notice.deliver(&mut out);
        assert!(out.flushed);
        assert_eq!(String::from_utf8(out.bytes).unwrap(), expected);
        if fail {
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
            assert!(!out.marker.exists());
        } else {
            result.unwrap();
            assert!(out.marker.exists());
        }
    }
}

#[test]
fn silent_consumes_throttle() {
    let tmp = tempfile::tempdir().unwrap();
    let notice = pending(tmp.path(), "silent");
    let mut output = Vec::new();
    notice.deliver(&mut output).unwrap();
    assert!(output.is_empty());
    assert!(marker(tmp.path()).exists());
    let cfg = config(tmp.path(), &[]);
    let skipped = context(BETA).check(&cfg, |_| panic!("already handled"));
    assert!(skipped.is_none());
}

#[test]
fn record_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let notice = pending(tmp.path(), "verbose");
    let expected = notice.message().to_owned();
    fs::create_dir_all(marker(tmp.path())).unwrap();
    let mut output = Vec::new();
    notice.deliver(&mut output).unwrap();
    let text = String::from_utf8(output).unwrap();
    assert!(text.starts_with(&expected));
    assert!(text.contains("verbose update-notifier could not record notification timestamp"));
    assert!(marker(tmp.path()).is_dir());
}
