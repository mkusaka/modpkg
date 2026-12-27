//! npm/cli test/bin/windows-shims.js and lifecycle integration.
//! Both shims are embedded from the files shipped in @modpkg/cli.
use serde_json::json;
use std::{fs, process::Command};

#[test]
fn node_gyp_shim_contents() {
    let files = [
        include_str!("../../../npm/cli/bin/node-gyp-bin/node-gyp"),
        include_str!("../../../npm/cli/bin/node-gyp-bin/node-gyp.cmd"),
    ];
    for file in files {
        assert!(file.contains("npm_config_node_gyp"));
        assert!(
            file.replace('\\', "/")
                .contains("/../../node_modules/node-gyp/bin/node-gyp.js")
        );
    }
}

#[test]
fn configured_node_gyp_runs_from_a_disposable_bin_directory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let script = r#"
const path = require('node:path')
const paths = process.env.PATH.split(path.delimiter)
const shim = paths.find(p => path.basename(p) === 'node-gyp-bin')
console.log(JSON.stringify([process.argv.slice(2), paths[0], shim]))
process.exitCode = 19
"#;
    fs::write(root.join("my tool.cjs"), script).unwrap();
    fs::write(
        root.join("package.json"),
        r#"{"name":"fixture","scripts":{"test":"node-gyp rebuild"}}"#,
    )
    .unwrap();
    // Never run a developer's installed node-gyp if shim resolution regresses.
    let fallback = root.join("fallback");
    fs::create_dir(&fallback).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = fallback.join("node-gyp");
        fs::write(&path, "#!/bin/sh\nexit 98\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    #[cfg(windows)]
    fs::write(fallback.join("node-gyp.cmd"), "@exit /b 98\r\n").unwrap();
    let inherited = std::env::var_os("PATH").unwrap();
    let paths = std::iter::once(fallback).chain(std::env::split_paths(&inherited));
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("PATH", std::env::join_paths(paths).unwrap())
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_offline", "true")
        .args(["--node-gyp", "my tool.cjs", "-s", "test", "--", "two words"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(19), "{out:?}");
    let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(data[0], json!(["rebuild", "two words"]));
    let first = std::path::Path::new(data[1].as_str().unwrap());
    assert!(first.ends_with("node_modules/.bin"));
    let shim = std::path::Path::new(data[2].as_str().unwrap());
    assert!(!shim.exists());
    assert!(!root.join("node_modules").exists());
}
