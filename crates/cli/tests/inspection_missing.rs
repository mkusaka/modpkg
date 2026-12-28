//! Pinned npm Arborist realpath reports the first missing global component.
use serde_json::json;
use std::{fs, path::Path, process::Command};

fn check(mut command: Command, root: &Path, args: &[&str], tool: &str) {
    let home = tempfile::tempdir().unwrap();
    let missing = root.join("missing prefix");
    let blocked = missing.is_file();
    command.current_dir(root).env_clear();
    for key in [
        "PATH",
        "SystemRoot",
        "COMSPEC",
        "PATHEXT",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let output = command
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("npm_config_userconfig", home.path().join("user.npmrc"))
        .env("npm_config_globalconfig", home.path().join("global.npmrc"))
        .env("npm_config_registry", "http://127.0.0.1:1/")
        .env("npm_config_offline", "true")
        .env("npm_config_update_notifier", "false")
        .env("npm_config_cache", home.path().join("cache"))
        .args(args)
        .args(["--global", "--silent", "--json", "--prefix"])
        .arg(missing.join("child/grandchild"))
        .output()
        .unwrap();
    let (status, code, description, detail) = if blocked {
        (236, "ENOTDIR", "not a directory", String::new())
    } else {
        (
            if cfg!(windows) { -4058 } else { 254 },
            "ENOENT",
            "no such file or directory",
            format!("This is related to {tool} not being able to find a file."),
        )
    };
    assert_eq!(output.status.code(), Some(status), "{args:?} {output:?}");
    assert!(output.stderr.is_empty(), "{args:?} {output:?}");
    let mut path = if cfg!(windows) {
        missing.clone()
    } else {
        root.canonicalize().unwrap().join("missing prefix")
    };
    if blocked {
        path.push("child");
    }
    let raw = path.to_string_lossy();
    let path = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let report = json!({"error":{
        "code":code,
        "summary":format!("{code}: {description}, lstat '{path}'"),
        "detail":detail
    }});
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!("{}\n", serde_json::to_string_pretty(&report).unwrap()),
        "{args:?}"
    );
    if blocked {
        assert_eq!(fs::read(&missing).unwrap(), b"original");
    } else {
        assert!(!missing.exists());
    }
}

fn compare(root: &tempfile::TempDir) {
    for args in [
        &["ls"][..],
        &["why", "demo"][..],
        &["query", "*"][..],
        &["outdated"][..],
    ] {
        check(
            Command::new(env!("CARGO_BIN_EXE_mod")),
            root.path(),
            args,
            "mod",
        );
        if let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") {
            let mut npm = Command::new("node");
            npm.arg(std::path::absolute(oracle).unwrap());
            check(npm, root.path(), args, "npm");
        }
    }
}

#[test]
fn missing_global_tree_does_not_create_the_requested_prefix() {
    compare(&tempfile::tempdir().unwrap());
}

#[cfg(unix)]
#[test]
fn global_inspection_reports_the_first_child_below_a_regular_file() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("missing prefix"), b"original").unwrap();
    compare(&root);
}
