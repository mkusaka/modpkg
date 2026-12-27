//! npm/cli test/lib/utils/log-file.js (ISC), using isolated log directories.
#[path = "../src/utils/exit_handler/log_file.rs"]
mod log_file;
use log_file::LogFiles;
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
                "--logs-dir",
                ".",
                &format!("--logs-max={limit}"),
                "--version",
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
