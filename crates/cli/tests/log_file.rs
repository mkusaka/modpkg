//! npm/cli test/lib/utils/log-file.js (ISC), using isolated log directories.
use modpkg_cli::log_file::{LogFiles, LogStream};
use std::{fs, io, path::Path};

const PREFIX: &str = "mod-1900000000000000000-123";

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    fs::write(path, bytes)
}

#[test]
fn rotation() {
    let dir = tempfile::tempdir().unwrap();
    let log = LogFiles::new(dir.path(), PREFIX);
    let events = (0..250_005)
        .map(|i| format!("error log {i}"))
        .collect::<Vec<_>>();
    let mut files = Vec::new();
    log.emit(&events, &mut files, write).unwrap();
    assert_eq!(files.len(), 5);
    for (i, path) in files.iter().enumerate() {
        assert_eq!(*path, log.path(i));
        let text = fs::read_to_string(path).unwrap();
        assert_eq!(text.lines().count(), 50_000);
        assert!(text.ends_with('\n'));
        let last = i * 50_000 + 49_999;
        assert_eq!(
            text.lines().last().unwrap(),
            format!("{last} error log {last}")
        );
    }
}
#[test]
fn stream_failure() {
    let dir = tempfile::tempdir().unwrap();
    let log = LogFiles::new(dir.path(), PREFIX);
    let records = vec!["verbose record".into(); 100_010];
    for before in [0, 1] {
        let mut files = vec![];
        let mut calls = 0;
        let result = log.emit(&records, &mut files, |path, bytes| {
            calls += 1;
            if calls > before {
                return Err(io::Error::other("bad stream"));
            }
            write(path, bytes)
        });
        assert_eq!(result.unwrap_err().to_string(), "bad stream");
        assert_eq!(files.len(), before);
        assert_eq!(calls, before + 1);
        assert_eq!(dir.path().read_dir().unwrap().count(), before);
    }
}
fn old(path: &Path) {
    for i in 0..10 {
        fs::write(
            path.join(format!("mod-170000000000000000{i}-7-debug-0.log")),
            i.to_string(),
        )
        .unwrap();
    }
}
// npm/cli lib/npm.js returns before opening or cleaning logs for --version.
#[test]
fn version_does_not_rotate_existing_logs() {
    let dir = tempfile::tempdir().unwrap();
    old(dir.path());
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir.path())
        .args(["--logs-dir", ".", "--logs-max=1", "--version"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(dir.path().read_dir().unwrap().count(), 10);
    for i in 0..10 {
        let name = format!("mod-170000000000000000{i}-7-debug-0.log");
        assert_eq!(
            fs::read_to_string(dir.path().join(name)).unwrap(),
            i.to_string()
        );
    }
}

#[test]
fn retention() {
    for limit in [5, 1, 20, -10, 0] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        old(path);
        for file in [
            "mod-junk-debug-0.log",
            "2025-12-01T10_00_00_000Z-debug-0.log",
            "mod-1700000000000000001-1-timing.json",
        ] {
            fs::write(path.join(file), "keep").unwrap();
        }
        let folder = path.join("mod-1700000000000000001-9-debug-0.log");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("untouched"), "ignore").unwrap();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(path)
            .args([
                "root",
                "--logs-dir",
                ".",
                &format!("--logs-max={limit}"),
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let mut historical = vec![];
        let mut current = 0;
        for e in path
            .read_dir()
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_file())
        {
            let content = fs::read_to_string(e.path()).unwrap();
            if content.contains("verbose exit 0") {
                current += 1;
            } else if content != "keep" {
                historical.push(content.parse::<i32>().unwrap());
            }
        }
        historical.sort_unstable();
        assert_eq!(current, usize::from(limit > 0));
        assert_eq!(
            historical,
            (10 - limit.clamp(0, 10)..10).collect::<Vec<_>>()
        );
        assert_eq!(
            fs::read_to_string(folder.join("untouched")).unwrap(),
            "ignore"
        );
        assert_eq!(
            path.read_dir().unwrap().count(),
            current + historical.len() + 4
        );
    }
}

#[test]
fn cleanup_errors() {
    let dir = tempfile::tempdir().unwrap();
    let log = LogFiles::new(dir.path(), PREFIX);
    old(dir.path());
    log.emit(&["error test".into()], &mut Vec::new(), write)
        .unwrap();
    let mut calls = 0;
    let mut warnings = vec![];
    log.clean(
        5,
        |path| {
            calls += 1;
            if calls > 3 {
                return Err(io::Error::other("bad rimraf"));
            }
            fs::remove_file(path)
        },
        |path, err| warnings.push((path.to_owned(), err.to_string())),
    );
    assert_eq!(warnings.len(), 2);
    assert!(
        warnings
            .iter()
            .all(|(path, e)| path.exists() && e == "bad rimraf")
    );
    assert_eq!(dir.path().read_dir().unwrap().count(), 8);
    assert_eq!(
        fs::read_to_string(log.path(0)).unwrap().trim(),
        "0 error test"
    );
}

#[cfg(unix)]
#[test]
fn skip_links() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let target = path.join("keep");
    fs::write(&target, "untouched").unwrap();
    let link = path.join("mod-1700000000000000000-7-debug-0.log");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let log = LogFiles::new(path, PREFIX);
    log.clean(
        0,
        |_| panic!("unexpected remove"),
        |_, _| panic!("unexpected warning"),
    );
    assert!(link.is_symlink());
    assert_eq!(fs::read_to_string(&target).unwrap(), "untouched");
}

#[test]
fn buffered_rotation() {
    let dir = tempfile::tempdir().unwrap();
    let mut stream = LogStream::new(LogFiles::new(dir.path(), PREFIX), 10, 20);
    stream.log("error", "buffered", "").unwrap();
    stream.load(10).unwrap();
    for i in 0..50 {
        stream.log("error", "", &format!("log {i}")).unwrap();
    }
    for event in ["pause", "resume", "pause"] {
        stream.log(event, "", "").unwrap();
    }
    for i in 0..50 {
        stream.log("verb", "", &format!("log {i}")).unwrap();
    }
    stream.off();
    stream.log("error", "ignored", "").unwrap();
    let mut files = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    files.sort();
    assert_eq!(files, stream.files());
    assert_eq!(files.len(), 11);
    for (i, path) in files.iter().enumerate() {
        let text = fs::read_to_string(path).unwrap();
        assert_eq!(text.lines().count(), if i == 10 { 4 } else { 10 });
        assert!(text.ends_with('\n'));
        assert!(!text.contains("ignored"));
    }
    let first = fs::read_to_string(&files[0]).unwrap();
    assert!(first.starts_with("0 error buffered"));
}

#[test]
fn turns_off() {
    let dir = tempfile::tempdir().unwrap();
    let mut stream = LogStream::new(LogFiles::new(dir.path(), PREFIX), 100, 5);
    stream.load(10).unwrap();
    stream.log("error", "test", "").unwrap();
    stream.off();
    stream.log("error", "test2", "").unwrap();
    stream.load(10).unwrap();
    let text = fs::read_to_string(&stream.files()[0]).unwrap();
    assert_eq!(text.lines().last(), Some("3 error test"));
    assert_eq!(stream.files().len(), 1);
}

#[test]
fn old_style_logs() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..10 {
        let file = format!("mod-170000000000000000{i}-7-debug.log");
        fs::write(dir.path().join(file), i.to_string()).unwrap();
    }
    let mut stream = LogStream::new(LogFiles::new(dir.path(), PREFIX), 100, 5);
    stream.load(5).unwrap();
    stream.off();
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 6);
    for i in 0..10 {
        let file = format!("mod-170000000000000000{i}-7-debug.log");
        assert_eq!(dir.path().join(file).exists(), i >= 5);
    }
}

#[test]
fn deleted_stream() {
    let dir = tempfile::tempdir().unwrap();
    let mut stream = LogStream::new(LogFiles::new(dir.path(), PREFIX), 100, 5);
    stream.load(10).unwrap();
    stream.log("error", "", "log 1").unwrap();
    let file = &stream.files()[0];
    assert!(fs::read_to_string(file).unwrap().contains("3 error log 1"));
    fs::remove_file(file).unwrap();
    stream.log("error", "", "log 2").unwrap();
    stream.off();
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn snapshot() {
    use modpkg_cli::display::inspect;
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let mut stream = LogStream::new(LogFiles::new(dir.path(), PREFIX), 100, 5);
    stream.load(10).unwrap();
    stream.log("error", "", "no prefix").unwrap();
    stream.log("error", "prefix", "with prefix").unwrap();
    stream.log("error", "prefix", "1 2 3").unwrap();
    for item in [
        json!({"obj":{"with":{"many":{"props":1}}}}),
        json!(["test", "with", "an", "array"]),
        json!(["test", ["with", ["an", ["array"]]]]),
    ] {
        let pretty = serde_json::to_string_pretty(&item).unwrap();
        stream.log("verbose", "", &inspect(Some(&item))).unwrap();
        stream.log("verbose", "", &item.to_string()).unwrap();
        stream.log("verbose", "", &pretty).unwrap();
    }
    let stack = (0..10)
        .map(|i| format!("\n    at stack trace line {i}"))
        .collect::<String>();
    let errors = format!("has many errors Error: message{stack} Error: message2{stack}");
    stream.log("error", "pre", &errors).unwrap();
    stream.log("error", "nostack", "[Error: message]").unwrap();
    stream.off();
    let prefix = dir.path().join(PREFIX);
    let actual = fs::read_to_string(&stream.files()[0])
        .unwrap()
        .replace(prefix.to_str().unwrap(), "{CWD}/{DATE}")
        .replace("\r\n", "\n");
    let expected = include_str!("fixtures/log-file.txt").replace("\r\n", "\n");
    assert_eq!(actual, expected);
}
