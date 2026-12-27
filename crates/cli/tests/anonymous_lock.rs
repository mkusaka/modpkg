//! npm/cli workspaces/arborist/lib/shrinkwrap.js distinguishes the
//! directory-derived outer name from the manifest held in packages[""].
use std::{fs, process::Command};

fn check(manifest: &str, expected: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("anonymous");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("package.json"), manifest).unwrap();
    for lock_only in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mod"));
        command
            .current_dir(&project)
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .env("npm_config_cache", tmp.path().join("cache"))
            .args([
                "install",
                "--offline",
                "--ignore-scripts",
                "--no-fund",
                "--no-audit",
            ]);
        if lock_only {
            command.arg("--package-lock-only");
        }
        let out = command.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            fs::read_to_string(project.join("package-lock.json")).unwrap(),
            expected
        );
        assert_eq!(
            fs::read_to_string(project.join("package.json")).unwrap(),
            manifest
        );
    }
}

#[test]
fn folder_name_is_only_a_header_fallback() {
    check(
        r#"{"license":"ISC","version":"1.0.0"}"#,
        r#"{
  "name": "anonymous",
  "version": "1.0.0",
  "lockfileVersion": 3,
  "requires": true,
  "packages": {
    "": {
      "version": "1.0.0",
      "license": "ISC"
    }
  }
}
"#,
    );
    check(
        "{}",
        r#"{
  "name": "anonymous",
  "lockfileVersion": 3,
  "requires": true,
  "packages": {}
}
"#,
    );
}

#[test]
fn declared_name_equal_to_the_folder_stays_in_the_root_package() {
    check(
        r#"{"version":"1.0.0","name":"anonymous"}"#,
        r#"{
  "name": "anonymous",
  "version": "1.0.0",
  "lockfileVersion": 3,
  "requires": true,
  "packages": {
    "": {
      "name": "anonymous",
      "version": "1.0.0"
    }
  }
}
"#,
    );
}
