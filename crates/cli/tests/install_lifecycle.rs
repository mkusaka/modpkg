//! npm/cli test/lib/commands/{install,ci}.js. Replace the registry mock
//! with the same abbrev fixture packed as a local archive.
use serde_json::json;
use std::{fs, path::Path, process::Command};

const EVENTS: [&str; 7] = [
    "preinstall",
    "install",
    "postinstall",
    "prepublish",
    "preprepare",
    "prepare",
    "postprepare",
];

fn invoke(root: &Path, args: &[&str], fail: bool) {
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .args(args)
        .env("npm_config_offline", "true")
        .env("npm_config_ignore_scripts", "false")
        .env("npm_config_cache", root.join(".cache"))
        .current_dir(root)
        .output()
        .unwrap();
    assert_eq!(output.status.success(), !fail, "{args:?} {output:?}");
    if fail {
        assert_eq!(output.status.code(), Some(9), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("error code 9"), "{output:?}");
        assert!(stderr.contains("error command failed"), "{output:?}");
        assert!(stderr.contains("node record.cjs"), "{output:?}");
    }
}

fn fixture(fail: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("abbrev")).unwrap();
    fs::write(
        root.join("abbrev/package.json"),
        r#"{"name":"abbrev","version":"1.0.0"}"#,
    )
    .unwrap();
    let mut pkg = json!({"name":"@npmcli/test-package","version":"1.0.0","scripts":{}});
    for event in EVENTS {
        pkg["scripts"][event] = json!("node record.cjs");
    }
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        root.join("record.cjs"),
        r#"
const fs = require('node:fs')
const event = process.env.npm_lifecycle_event
const assert = require('node:assert/strict')
assert.equal(fs.realpathSync(process.env.npm_config_local_prefix), fs.realpathSync('.'))
assert.equal(process.env.npm_lifecycle_script, 'node record.cjs')
assert.equal(process.env.npm_package_name, '@npmcli/test-package')
const path = require('node:path')
const gyp = process.env.npm_config_node_gyp
assert.ok(path.isAbsolute(gyp))
assert.equal(path.basename(gyp), 'custom-gyp.js')
assert.equal(fs.realpathSync(path.dirname(gyp)), fs.realpathSync('.'))
assert.equal(process.env.npm_command, fs.readFileSync('command', 'utf8'))
const installed = fs.existsSync('node_modules/abbrev/package.json')
fs.appendFileSync('events', event + ' ' + installed + '\n')
if (event === 'preinstall' && fs.existsSync('fail')) process.exit(9)
"#,
    )
    .unwrap();
    if fail {
        fs::write(root.join("fail"), "").unwrap();
    }
    invoke(root, &["pack", "./abbrev"], false);
    invoke(root, &["install", "./abbrev-1.0.0.tgz"], false);
    assert!(
        !root.join("events").exists(),
        "install with args ran scripts"
    );
    fs::remove_dir_all(root.join("node_modules")).unwrap();
    dir
}

fn order(command: &str) {
    let tmp = fixture(false);
    fs::write(tmp.path().join("command"), command).unwrap();
    invoke(tmp.path(), &[command, "--node-gyp", "custom-gyp.js"], false);
    let events = fs::read_to_string(tmp.path().join("events")).unwrap();
    let expected: Vec<_> = EVENTS
        .iter()
        .enumerate()
        .map(|(i, e)| format!("{e} {}", i != 0))
        .collect();
    assert_eq!(events.lines().collect::<Vec<_>>(), expected);
}

#[test]
fn install_lifecycle_order() {
    order("install");
}
#[test]
fn ci_lifecycle_order() {
    order("ci");
}

#[test]
fn ignore_scripts_skips_even_preinstall() {
    for command in ["install", "ci"] {
        let tmp = fixture(true);
        invoke(tmp.path(), &[command, "--ignore-scripts"], false);
        assert!(!tmp.path().join("events").exists());
        assert!(
            tmp.path()
                .join("node_modules/abbrev/package.json")
                .is_file()
        );
    }
}

#[test]
fn failing_preinstall_prevents_reify() {
    for command in ["install", "ci"] {
        let tmp = fixture(true);
        fs::write(tmp.path().join("command"), command).unwrap();
        invoke(tmp.path(), &[command, "--node-gyp=custom-gyp.js"], true);
        assert_eq!(
            fs::read_to_string(tmp.path().join("events")).unwrap(),
            "preinstall false\n"
        );
        assert!(!tmp.path().join("node_modules/abbrev").exists());
    }
}

#[cfg(unix)]
#[test]
fn configured_shell_is_used_for_approved_dependencies_and_root_scripts() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let shell = root.join("test-shell");
    fs::write(
        &shell,
        r#"#!/bin/sh
echo "$npm_command:$npm_package_name:$npm_lifecycle_event" >> "$npm_config_local_prefix/events"
exec /bin/sh "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).unwrap();
    fs::create_dir(root.join("dep")).unwrap();
    fs::write(
        root.join("dep/package.json"),
        r#"{"name":"dep","version":"1.0.0","scripts":{"install":"echo dependency-output"}}"#,
    )
    .unwrap();
    fs::write(root.join("package.json"),r#"{"name":"app","dependencies":{"dep":"file:dep-1.0.0.tgz"},"allowScripts":{"file:dep-1.0.0.tgz":true},"scripts":{"postinstall":"echo root-output"}}"#).unwrap();
    invoke(root, &["pack", "./dep"], false);
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args([
            "install",
            "--offline",
            "--foreground-scripts",
            "--script-shell",
        ])
        .arg(&shell)
        .env("npm_config_ignore_scripts", "false")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("dependency-output") && stdout.contains("root-output"),
        "{stdout}"
    );
    assert_eq!(
        fs::read_to_string(root.join("events")).unwrap(),
        "install:dep:install\ninstall:app:postinstall\n"
    );
}
