//! npm/cli test/lib/commands/install.js devEngines cases.
use serde_json::{Value, json};
use std::{fs, process::Command};

fn check(rules: Value, force: bool, success: bool, warnings: usize) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pkg = json!({"name":"test-package","version":"1.0.0","devEngines":rules});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    let lock =
        json!({"lockfileVersion":3,"packages":{"":{"name":"test-package","version":"1.0.0"}}})
            .to_string();
    for cmd in ["install", "ci"] {
        fs::write(root.join("package-lock.json"), &lock).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
        command
            .current_dir(root)
            .args([cmd, "--offline", "--ignore-scripts"]);
        if force {
            command.arg("--force");
        }
        let out = command.output().unwrap();
        assert_eq!(out.status.success(), success, "{cmd} {out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            stderr.matches("warn EBADDEVENGINES").count(),
            warnings,
            "{stderr}"
        );
        if !success {
            assert!(stderr.contains("EBADDEVENGINES"), "{stderr}");
            assert_eq!(
                fs::read_to_string(root.join("package-lock.json")).unwrap(),
                lock
            );
            assert!(!root.join("node_modules").exists());
        }
    }
}

#[test]
fn root_runtime_success_error_and_force() {
    check(json!({"runtime":{"name":"node"}}), false, true, 0);
    let wrong = json!({"runtime":{"name":"nondescript"}});
    check(wrong.clone(), false, false, 0);
    check(wrong, true, true, 1);
}

#[test]
fn multiple_warnings_errors_or_mixed() {
    for (runtime, cpu, success, warnings) in [
        ("warn", "warn", true, 2),
        ("error", "error", false, 0),
        ("error", "warn", false, 1),
    ] {
        check(
            json!({"runtime":{"name":"nondescript","onFail":runtime},"cpu":{"name":"risv","onFail":cpu}}),
            false,
            success,
            warnings,
        );
    }
}

#[test]
fn dependency_dev_engines_do_not_apply_to_the_root() {
    for flag in ["--save-prod", "--save-dev"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("package.json"), r#"{"name":"project"}"#).unwrap();
        fs::create_dir(root.join("alpha")).unwrap();
        fs::write(root.join("alpha/package.json"),r#"{"name":"alpha","version":"1.0.0","devEngines":{"runtime":{"name":"node","version":"1.0.0"}}}"#).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(["install", "./alpha", flag, "--offline", "--ignore-scripts"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("EBADDEVENGINES"));
        assert!(root.join("node_modules/alpha/package.json").is_file());
    }
}
