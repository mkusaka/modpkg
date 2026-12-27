//! npm/cli force override through the native install and frozen install paths.
#[path = "support/isolated_registry.rs"]
mod isolated_registry;
use isolated_registry::{Registry, write_package};
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn force_keeps_the_explicit_provider_but_reports_the_conflict() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let registry = Registry::start(
        &json!({"registry":[
            {"name":"host","version":"2.0.0"},
            {"name":"host","version":"1.0.0"},
            {"name":"plugin","version":"1.0.0","peerDependencies":{"host":"1"}}
        ]}),
        false,
    );
    write_package(
        root,
        &json!({"name":"project","version":"1.0.0","dependencies":{"host":"2","plugin":"1"}}),
    );
    let run = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        for (name, _) in std::env::vars_os() {
            let n = name.to_string_lossy().to_ascii_lowercase();
            if n.starts_with("npm_") || n.ends_with("_proxy") {
                cmd.env_remove(name);
            }
        }
        cmd.current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("NO_PROXY", "*")
            .args(args)
            .args([
                "--strict-peer-deps",
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
                "--fetch-retries=0",
                "--registry",
                &registry.url,
                "--cache",
            ])
            .arg(root.join("cache"))
            .output()
            .unwrap()
    };
    let rejected = run(&["install"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("ERESOLVE"));
    assert!(!root.join("package-lock.json").exists());
    let mut saved = None;
    for command in ["install", "ci"] {
        let result = run(&[command, "--force"]);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(result.status.success(), "{command} {stderr}");
        assert!(
            stderr.contains("ERESOLVE overriding peer dependency"),
            "{command} {stderr}"
        );
        let bytes = fs::read(root.join("package-lock.json")).unwrap();
        if let Some(old) = &saved {
            assert_eq!(old, &bytes);
        }
        let lock: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(lock["packages"]["node_modules/host"]["version"], "2.0.0");
        assert_eq!(
            lock["packages"]["node_modules/plugin"]["peerDependencies"]["host"],
            "1"
        );
        assert!(!root.join("node_modules/plugin/node_modules/host").exists());
        saved = Some(bytes);
    }
}
