//! npm/cli test/bin/npm-cli.js. The published mod launcher forwards argv and
//! stdio to a host-specific executable rather than a JS implementation.
mod launcher_fixture;
use std::{fs, process::Command};

const LAUNCHER: &str = include_str!("../../../npm/cli/bin/mod.cjs");
const INDEX: &str = include_str!("../../../npm/cli/index.js");
const METADATA: &str = include_str!("../../../npm/cli/package.json");

#[test]
fn bin_calls_native_implementation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), METADATA).unwrap();
    fs::create_dir(root.join("bin")).unwrap();
    launcher_fixture::install_helpers(root);
    fs::write(root.join("bin/mod.cjs"), LAUNCHER).unwrap();
    fs::write(
        root.join("fixture.cjs"),
        r#"
const assert = require('node:assert/strict')
const child = require('node:child_process')
const fs = require('node:fs')
const path = require('node:path')
const metadata = require('./package.json')
const { platform, arch } = process
const suffix = platform === 'linux'
  ? (process.report.getReport().header.glibcVersionRuntime ? '-gnu' : '-musl')
  : platform === 'win32' ? '-msvc' : ''
const name = '@modpkg/cli-' + platform + '-' + arch + suffix
const dir = path.resolve('node_modules', name)
const binary = path.join(dir, platform === 'win32' ? 'mod.exe' : 'mod')
fs.mkdirSync(dir, { recursive: true })
fs.writeFileSync(binary, '')
const args = process.argv.slice(2)
const spawn = child.spawnSync
let calls = 0
child.spawnSync = (file, argv, options) => {
  calls++
  assert.equal(fs.realpathSync(file), fs.realpathSync(binary))
  assert.deepEqual(argv, args)
  assert.equal(options.stdio, 'inherit')
  if (args[0] === '--version') {
    return spawn(process.env.NATIVE_TEST_BIN, argv, options)
  }
  return { status: 17 }
}
require(path.resolve(metadata.bin.mod))
assert.equal(calls, 1)
"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new("node")
            .current_dir(root)
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .env("NATIVE_TEST_BIN", env!("CARGO_BIN_EXE_mod"))
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true")
            .arg("fixture.cjs")
            .args(args)
            .output()
            .unwrap()
    };
    let out = run(&["exec", "--", "one argument", "--flag"]);
    assert_eq!(out.status.code(), Some(17), "{out:?}");
    assert!(out.stderr.is_empty() && out.stdout.is_empty(), "{out:?}");

    let out = run(&["--version"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let version = format!("{}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(out.stdout, version.as_bytes());
}

// npm/cli test/index.js checks the package export before invoking the CLI.
#[test]
fn package_index_rejects_programmatic_access() {
    let dir = tempfile::tempdir().unwrap();
    let package = dir.path().join("node_modules/@modpkg/cli");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("package.json"), METADATA).unwrap();
    fs::write(package.join("index.js"), INDEX).unwrap();
    let output = Command::new("node")
        .current_dir(dir.path())
        .env_remove("NODE_OPTIONS")
        .env_remove("NODE_PATH")
        .args(["--no-global-search-paths", "-e"])
        .arg(
            r#"
const assert = require('node:assert/strict')
const index = require.resolve('./node_modules/@modpkg/cli/index.js')
assert.equal(require.resolve('@modpkg/cli'), index)
assert.throws(() => require(index), {
  message: 'The programmatic API was removed in npm v8.0.0',
})
"#,
        )
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
}

// npm/cli test/index.js loads the package's executable entry point.
#[test]
fn index_loads_cli() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("package.json"), METADATA).unwrap();
    fs::create_dir(root.join("bin")).unwrap();
    launcher_fixture::install_helpers(root);
    fs::write(root.join("bin/mod.cjs"), LAUNCHER).unwrap();
    fs::write(root.join("index.js"), INDEX).unwrap();
    let node = || {
        let mut command = Command::new("node");
        command
            .current_dir(root)
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("npm_config_offline", "true");
        command
    };
    let setup = node()
        .env("NATIVE_TEST_BIN", env!("CARGO_BIN_EXE_mod"))
        .arg("-e")
        .arg(
            r#"
const fs = require('node:fs')
const path = require('node:path')
const { platform, arch } = process
const suffix = platform === 'linux'
  ? (process.report.getReport().header.glibcVersionRuntime ? '-gnu' : '-musl')
  : platform === 'win32' ? '-msvc' : ''
const name = '@modpkg/cli-' + platform + '-' + arch + suffix
const dir = path.resolve('node_modules', name)
const binary = path.join(dir, platform === 'win32' ? 'mod.exe' : 'mod')
fs.mkdirSync(dir, { recursive: true })
try {
  fs.linkSync(process.env.NATIVE_TEST_BIN, binary)
} catch {
  fs.copyFileSync(process.env.NATIVE_TEST_BIN, binary)
}
"#,
        )
        .output()
        .unwrap();
    assert!(setup.status.success(), "{setup:?}");
    let package: serde_json::Value = serde_json::from_str(METADATA).unwrap();
    let output = node()
        .arg(package["main"].as_str().unwrap())
        .args(["ls", "-h", "--cache"])
        .arg(root.join("cache"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let bin = node()
        .arg(package["bin"]["mod"].as_str().unwrap())
        .args(["ls", "-h", "--cache"])
        .arg(root.join("cache"))
        .output()
        .unwrap();
    assert_eq!(bin.status, output.status);
    assert_eq!(bin.stdout, output.stdout);
    assert_eq!(bin.stderr, output.stderr);
    let stdout = String::from_utf8(output.stdout)
        .unwrap()
        .replace("\r\n", "\n");
    let usage = "List installed packages\n\nUsage:\nmod ls <package-spec>\n";
    assert!(stdout.starts_with(usage), "{stdout}");
    for flag in ["--omit", "--workspace", "--package-lock-only", "--json"] {
        assert!(stdout.contains(flag), "{stdout}");
    }
}

#[test]
fn cli_version_short_circuits_before_script_execution() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let marker = root.join("marker");
    fs::write(
        root.join("package.json"),
        r#"{"name":"demo","scripts":{"mark":"node mark.cjs"}}"#,
    )
    .unwrap();
    fs::write(
        root.join("mark.cjs"),
        "require('fs').writeFileSync('marker', JSON.stringify(process.argv.slice(2)))",
    )
    .unwrap();
    let run = |args: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{args:?}: {result:?}");
        String::from_utf8(result.stdout).unwrap()
    };
    for args in [
        &["run", "mark", "--version"][..],
        &["--v", "run", "mark"],
        &["rum", "-v", "mark"],
        &["run", "--no-version", "false", "mark"],
        &["exec", "--call", "node mark.cjs", "--version=true"],
        &["--versions", "--version"],
        &["run", "mark", "-sv"],
        &["--no-no-version", "run", "mark"],
        &["--No-version=false", "run", "mark"],
        &["run", "mark", "--message", "--version"],
        &["run", "mark", "-c", "-v"],
        &["run", "mark", "--save-prefix", "--version"],
    ] {
        assert_eq!(run(args).trim(), env!("CARGO_PKG_VERSION"), "{args:?}");
        assert!(!marker.exists(), "{args:?}");
    }
    for options in [
        &["--versions", "true"][..],
        &["--no-versions", "false"],
        &["--no-no-versions"],
    ] {
        let mut args = vec!["run", "mark", "--json"];
        args.extend_from_slice(options);
        let table: serde_json::Value = serde_json::from_str(&run(&args)).unwrap();
        assert!(table["npm"].is_string());
        assert!(!marker.exists(), "{args:?}");
    }
    run(&["run", "mark", "--versions", "false"]);
    assert_eq!(fs::read_to_string(&marker).unwrap(), "[]");
    fs::remove_file(&marker).unwrap();
    run(&["run", "mark", "-v", "--version=false"]);
    assert_eq!(fs::read_to_string(&marker).unwrap(), "[]");
    run(&["run", "mark", "--", "--version"]);
    assert_eq!(fs::read_to_string(&marker).unwrap(), r#"["--version"]"#);
}
