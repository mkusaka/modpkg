//! Local scenarios from npm/cli test/lib/commands/exec.js and libnpmexec/test/local.js.
use std::{fs, path::Path, process::Command};

fn run(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(dir)
        .arg("exec")
        .args(args)
        .output()
        .unwrap()
}

fn fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("package.json"), r#"{"name":"app"}"#).unwrap();
    fs::create_dir_all(dir.join("node_modules/@npmcli/foo")).unwrap();
    fs::write(
        dir.join("node_modules/@npmcli/foo/package.json"),
        r#"{"name":"@npmcli/foo","version":"1.2.3","bin":{"tool":"run.js"}}"#,
    )
    .unwrap();
    let bin = dir.join("node_modules/.bin");
    fs::create_dir_all(&bin).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::write(bin.join("tool"),"#!/bin/sh\necho \"$npm_package_name $npm_lifecycle_event\"\nprintf '%s\\n' \"$@\"\nexit 7\n").unwrap();
        fs::set_permissions(bin.join("tool"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    fs::write(bin.join("tool.cmd"),"@echo off\r\necho %npm_package_name% %npm_lifecycle_event%\r\necho %~1\r\necho %~2\r\nexit /B 7\r\n").unwrap();
    tmp
}

#[test]
fn local_bins_and_packages() {
    let tmp = fixture();
    let sub = tmp.path().join("sub");
    fs::create_dir(&sub).unwrap();
    for args in [
        vec!["--", "tool", "--json", "one two"],
        vec!["@npmcli/foo@^1", "--json", "one two"],
        vec!["--package=@npmcli/foo", "--", "tool", "--json", "one two"],
        vec![
            "--package",
            "@npmcli/foo@1.2.3",
            "-c",
            "tool --json \"one two\"",
        ],
    ] {
        let out = run(&sub, &args);
        assert_eq!(out.status.code(), Some(7), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().replace("\r\n", "\n"),
            "app npx\n--json\none two\n"
        );
    }
}

#[test]
fn missing_and_invalid_inputs_do_not_execute() {
    let tmp = fixture();
    for args in [
        vec!["--call", "tool", "arg"],
        vec!["--", "missingtool"],
        vec!["--package=@npmcli/foo@^2", "tool"],
        vec!["--", "../.bin/tool"],
        vec!["-c"],
    ] {
        let out = run(tmp.path(), &args);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty());
    }
}

#[test]
#[cfg(unix)]
fn forwards_metacharacters_literally() {
    let tmp = fixture();
    let name = "tool '$(touch invoked)";
    let bin = tmp.path().join("node_modules/.bin");
    fs::rename(bin.join("tool"), bin.join(name)).unwrap();
    let arg = "it's $(touch invoked) && echo injected";
    let out = run(tmp.path(), &["--", name, arg]);
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("app npx\n{arg}\n")
    );
    assert!(!tmp.path().join("invoked").exists());
}
