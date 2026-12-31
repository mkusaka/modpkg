//! Ordinary missing optional packuments: npm 12.2.3, npm/cli 7acc3775.
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn an_uncached_declared_optional_does_not_fail_the_project_or_invent_an_installed_node() {
    for omit in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let work = temp.path().join("work");
        let home = temp.path().join("home");
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(&home).unwrap();
        fs::write(work.join("marker"), "untouched").unwrap();
        let bytes =
            br#"{"name":"fixture","version":"1.0.0","optionalDependencies":{"missing":"1.0.0"}}"#;
        fs::write(work.join("package.json"), bytes).unwrap();
        let empty = temp.path().join("empty.npmrc");
        fs::write(&empty, "").unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
        cmd.env_clear();
        for var in ["PATH", "SystemRoot", "COMSPEC", "PATHEXT"] {
            if let Some(value) = std::env::var_os(var) {
                cmd.env(var, value);
            }
        }
        cmd.current_dir(&work)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("npm_config_cache", temp.path().join("cache"))
            .env("npm_config_userconfig", &empty)
            .env("npm_config_globalconfig", temp.path().join("global.npmrc"))
            .args([
                "install",
                "--offline",
                "--no-audit",
                "--no-fund",
                "--ignore-scripts",
                "--json",
            ]);
        if omit {
            cmd.arg("--omit=optional");
        }
        let result = cmd.output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let output: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(output["added"], 0);
        assert_eq!(output["add"], json!([]));
        assert_eq!(fs::read(work.join("package.json")).unwrap(), bytes);
        assert_eq!(fs::read(work.join("marker")).unwrap(), b"untouched");
        let lock: Value =
            serde_json::from_slice(&fs::read(work.join("package-lock.json")).unwrap()).unwrap();
        assert_eq!(
            lock,
            json!({"name":"fixture","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{"":{"name":"fixture","version":"1.0.0","optionalDependencies":{"missing":"1.0.0"}}}})
        );
        assert!(!work.join("node_modules").exists());
    }
}
