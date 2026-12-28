//! Read-only commands must respect inherited mode and command-line overrides.
use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn inherited_scope_and_explicit_local_inspection_choose_the_right_project() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let prefix = root.join("prefix");
    for (base, version) in [
        (root.to_path_buf(), "1.0.0"),
        (prefix.clone(), "2.0.0"),
        (prefix.join("lib"), "3.0.0"),
    ] {
        let child = base.join("node_modules/demo");
        fs::create_dir_all(&child).unwrap();
        fs::write(
            child.join("package.json"),
            format!(r#"{{"name":"demo","version":"{version}"}}"#),
        )
        .unwrap();
    }
    fs::write(
        root.join("package.json"),
        r#"{"name":"local","version":"1.0.0","dependencies":{"demo":"1.0.0"}}"#,
    )
    .unwrap();
    for (key, value, local) in [
        ("npm_config_global", "true", "--local"),
        ("npm_config_location", "global", "--location=project"),
    ] {
        for (name, target) in [("ls", "demo"), ("why", "demo"), ("query", "[name=demo]")] {
            for explicit in [false, true] {
                let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                    .current_dir(root)
                    .env("HOME", root)
                    .env("USERPROFILE", root)
                    .env("npm_config_prefix", &prefix)
                    .env(key, value)
                    .args([name, target, "--json"])
                    .args(explicit.then_some(local))
                    .output()
                    .unwrap();
                assert!(out.status.success(), "{key} {name} {explicit} {out:?}");
                let report: Value = serde_json::from_slice(&out.stdout).unwrap();
                // Changing location alone updates npm.prefix, while the
                // flattened global flag still creates a synthetic root.
                if explicit && name == "ls" {
                    if key == "npm_config_location" {
                        let basename = root.file_name().unwrap().to_str().unwrap();
                        assert_eq!(report["name"], basename);
                        assert!(report.get("version").is_none());
                    } else {
                        assert_eq!(report["name"], "local");
                        assert_eq!(report["version"], "1.0.0");
                    }
                }
                let demo = if name == "ls" {
                    &report["dependencies"]["demo"]
                } else {
                    &report[0]
                };
                let expected = if explicit {
                    "1.0.0"
                } else if cfg!(windows) || name == "why" {
                    "2.0.0"
                } else {
                    "3.0.0"
                };
                assert_eq!(
                    demo["version"], expected,
                    "{key} {name} {explicit} {report}"
                );
            }
        }
    }
}

#[test]
fn link_and_fund_reject_global_mode_before_changing_the_project() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pkg = root.join("package.json");
    let before = r#"{"name":"fixture","version":"1.0.0"}"#;
    fs::write(&pkg, before).unwrap();
    for (alias, code) in [("ln", "ELINKGLOBAL"), ("fund", "EFUNDGLOBAL")] {
        for args in [
            ["--global", "true", alias],
            ["-L", "global", alias],
            [alias, "--no-global", "false"],
            [alias, "--local", "--global"],
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .env("HOME", root)
                .env("USERPROFILE", root)
                .env("npm_config_prefix", root.join("prefix"))
                .args(args)
                .output()
                .unwrap();
            assert!(!out.status.success(), "{args:?}");
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(stderr.contains(code), "{out:?}");
            assert_eq!(fs::read_to_string(&pkg).unwrap(), before);
            assert!(!root.join("node_modules").exists());
        }
    }
}
