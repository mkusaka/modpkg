//! Dependency engine checks before lock edits, extraction and ci cleanup.
use serde_json::json;
use std::{fs, process::Command};

#[test]
fn transitive_engine_warning_strict_force_and_omit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"fixture","devDependencies":{"parent":"1.0.0"}});
    let lock = json!({"lockfileVersion":3,"requires":true,"packages":{"":pkg,
    "node_modules/parent":{"version":"1.0.0","dev":true,"dependencies":{"strict-child":"1"}},
    "node_modules/strict-child":{"version":"1.0.0","dev":true,"engines":{"node":"<0.1.0"}}
    }});
    let lock_path = root.join("package-lock.json");
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::create_dir(root.join("node_modules")).unwrap();
    let retained = root.join("node_modules/retained");
    fs::write(&retained, b"keep").unwrap();
    for args in [
        &["install", "--package-lock-only"][..],
        &["install", "--dry-run"],
        &["ci", "--dry-run"],
    ] {
        for extra in [
            &[][..],
            &["--engine-strict"],
            &["--engine-strict", "--force"],
            &["--engine-strict", "--omit=dev"],
        ] {
            fs::write(&lock_path, lock.to_string()).unwrap();
            let out = Command::new(env!("CARGO_BIN_EXE_mod"))
                .current_dir(root)
                .args(args)
                .args(extra)
                .args(["--offline", "--ignore-scripts", "--include=optional"])
                .env_remove("NODE_ENV")
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert_eq!(
                out.status.success(),
                extra.len() != 1,
                "{args:?} {extra:?} {stderr}"
            );
            if extra.len() <= 1 {
                assert!(
                    stderr.contains("EBADENGINE") && stderr.contains("strict-child"),
                    "{stderr}"
                );
                if extra.is_empty() {
                    assert!(stderr.contains("warn"), "{stderr}");
                }
            }
            if !out.status.success() {
                assert_eq!(fs::read_to_string(&lock_path).unwrap(), lock.to_string());
            }
            assert_eq!(fs::read(&retained).unwrap(), b"keep");
        }
    }
}

#[test]
fn real_ci_checks_engine_before_removing_installed_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let pkg = json!({"name":"fixture","dependencies":{"local":"file:./local"}});
    let dep = json!({"name":"local","version":"1.0.0","engines":{"node":"<0.1.0"}});
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::create_dir(root.join("local")).unwrap();
    fs::write(root.join("local/package.json"), dep.to_string()).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root)
            .args(args)
            .args(["--offline", "--ignore-scripts", "--engine-strict"])
            .output()
            .unwrap()
    };
    let denied = run(&["install"]);
    assert!(
        !denied.status.success() && String::from_utf8_lossy(&denied.stderr).contains("EBADENGINE"),
        "{denied:?}"
    );
    assert!(!root.join("package-lock.json").exists());
    let installed = run(&["install", "--force"]);
    assert!(installed.status.success(), "{installed:?}");
    let sentinel = root.join("node_modules/retained");
    fs::write(&sentinel, "keep").unwrap();
    let locked = fs::read(root.join("package-lock.json")).unwrap();
    let denied = run(&["ci"]);
    assert!(
        !denied.status.success() && String::from_utf8_lossy(&denied.stderr).contains("EBADENGINE"),
        "{denied:?}"
    );
    assert_eq!(fs::read_to_string(&sentinel).unwrap(), "keep");
    assert_eq!(fs::read(root.join("package-lock.json")).unwrap(), locked);
    let result = run(&["ci", "--force"]);
    assert!(result.status.success(), "{result:?}");
    assert!(!sentinel.exists());
}
