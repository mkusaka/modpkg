//! Native equivalents of npm/cli test/lib/utils/timers.js.
use modpkg_cli::timers::Timers;
use serde_json::{Value, json};
use std::{fs, io, path::Path};

fn write(path: &Path, data: &[u8]) -> io::Result<()> {
    fs::write(path, data)
}

#[test]
fn logs_timing_events() {
    let mut timers = Timers::default();
    let mut lines = Vec::new();
    let mut log = |level: &str, line: &str| lines.push(format!("{level} {line}"));
    timers.start("foo");
    timers.start("bar");
    timers.end("bar", &mut log);
    timers.off();
    timers.end("foo", &mut log);
    assert_eq!(lines.len(), 1);
    let duration = lines[0].strip_prefix("timing bar Completed in ").unwrap();
    assert!(duration.strip_suffix("ms").unwrap().parse::<u64>().is_ok());
}

#[test]
fn finish_unstarted_timer() {
    let mut lines = Vec::new();
    let log = |level: &str, line: &str| lines.push(format!("{level} {line}"));
    Timers::default().end("foo", log);
    let expected = "silly timing Tried to end timer that doesn't exist: foo";
    assert_eq!(lines, [expected]);
}

#[test]
fn writes_file() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("TIMING_FILE-timing.json");
    let mut timers = Timers::default();
    timers.start("foo");
    timers.end("foo", |_, _| {});
    timers.start("ohno");
    let mut info = Vec::new();
    let log = |level: &str, msg: &str| {
        if level == "info" {
            info.push(msg.to_owned());
        }
    };
    timers.finish(json!({"some":"data"}), Some(&path), write, log);
    assert_eq!(info.len(), 1);
    assert!(info[0].contains("Timing info written to:"));
    let file = fs::read_to_string(path).unwrap();
    assert!(file.ends_with('\n'));
    let data: Value = serde_json::from_str(&file).unwrap();
    assert_eq!(data["metadata"], json!({"some":"data"}));
    assert!(data["timers"]["foo"].is_number());
    let total = data["timers"]["npm"].as_u64().unwrap();
    let span = data["unfinishedTimers"]["ohno"].as_array().unwrap();
    assert_eq!(span.len(), 2);
    assert!(span[0].as_u64().unwrap() <= total);
    assert_eq!(span[1], total);
}

#[test]
fn failed_write() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("does/not/exist-timing.json");
    let mut warnings = Vec::new();
    let log = |level: &str, message: &str| {
        if level == "warn" {
            warnings.push(message.to_owned());
        }
    };
    Timers::default().finish(Value::Null, Some(&path), write, log);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].starts_with("timing could not write timing file:"));
    assert!(!path.exists());
}

#[test]
fn no_directory_or_file() {
    Timers::default().finish(
        Value::Null,
        None,
        |_, _| panic!("unexpected timing file"),
        |level, line| assert!(!matches!(level, "warn" | "silly"), "{line}"),
    );
}
