//! npm/cli workspaces/arborist/test/arborist/reify.js, deprecated-dep.
#[path = "support/isolated_registry.rs"]
mod registry;
use registry::{Registry, write_package};
use serde_json::json;
use std::{fs, process::Command};

#[test]
fn warn_deprecated() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let message = concat!(
        "Legacy versions of mkdirp are no longer supported. ",
        "Please update to mkdirp 1.x. (Note that the API surface has changed ",
        "to use Promises in 1.x.)"
    );
    let packages = json!({"registry":[
        {"name":"mkdirp","version":"0.5.3","dependencies":{"minimist":"^1.2.5"},"deprecated":message},
        {"name":"minimist","version":"1.2.5"}
    ]});
    let registry = Registry::start(&packages, false);
    let url = &registry.url;
    let manifest = json!({"dependencies":{"mkdirp":"^0.5.1 <0.5.4"}});
    write_package(root, &manifest);
    let lock = json!({"requires":true,"lockfileVersion":1,"dependencies":{
        "minimist":{"version":"0.0.8","resolved":format!("{url}/minimist/-/minimist-0.0.8.tgz"),"integrity":"sha1-hX/Kv8M5fSYluCKCYuhqp6ARsF0="},
        "mkdirp":{"version":"0.5.1","resolved":format!("{url}/mkdirp/-/mkdirp-0.5.1.tgz"),"integrity":"sha1-MAV0OOrGz3+MR2fzhkjWaX11yQM=","requires":{"minimist":"0.0.8"}}
    }});
    fs::write(root.join("package-lock.json"), lock.to_string()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_offline", "false")
        .args([
            "update",
            "--lockfile-version=1",
            "--ignore-scripts",
            "--no-fund",
            "--no-audit",
            "--registry",
            url,
            "--cache",
            "cache",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let warnings: Vec<_> = stderr
        .lines()
        .filter(|line| line.contains("warn deprecated"))
        .collect();
    let expected = format!("mod warn deprecated mkdirp@0.5.3: {message}");
    assert_eq!(warnings, [expected.as_str()]);
}
