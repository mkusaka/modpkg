//! Cross-command behavior for npm's patchedDependencies and lockfile v4.
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn patch_lock_upgrade_and_frozen_validation() {
    let root = tempfile::tempdir().unwrap();
    let dep = json!({"name":"project","dependencies":{"a":"^1"}});
    let mut manifest = dep.clone();
    manifest["patchedDependencies"] = json!({"a@1.0.0":"fix.patch"});
    let lock = json!({
        "name":"project", "lockfileVersion":3, "requires":true, "packages":{
            "":dep, "node_modules/a":{"version":"1.0.0", "resolved":"https://registry.example/a", "integrity":"sha512-fixture"}
        }
    });
    let file = root.path().join("package-lock.json");
    let patch = root.path().join("fix.patch");
    fs::write(root.path().join("package.json"), manifest.to_string()).unwrap();
    fs::write(&file, lock.to_string()).unwrap();
    fs::write(&patch, "--- a/file\n+++ b/file\n@@ -1 +1 @@\n-old\n+new\n").unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(root.path())
            .args(args)
            .args(["--offline", "--ignore-scripts"])
            .output()
            .unwrap()
    };
    let install = ["install", "--package-lock-only"];
    let ci = ["ci", "--dry-run"];
    let result = run(&install);
    assert!(result.status.success(), "{result:?}");
    let bytes = fs::read(&file).unwrap();
    let upgraded: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(upgraded["lockfileVersion"], 4);
    let metadata = &upgraded["packages"]["node_modules/a"]["patched"];
    assert_eq!(metadata["path"], "fix.patch");
    assert!(
        metadata["integrity"]
            .as_str()
            .unwrap()
            .starts_with("sha512-")
    );
    for args in [install, ci] {
        let result = run(&args);
        assert!(result.status.success(), "{result:?}");
        assert_eq!(bytes, fs::read(&file).unwrap());
    }
    fs::write(&patch, "altered").unwrap();
    let result = run(&ci);
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("EPATCHINTEGRITY"),
        "{result:?}"
    );
    assert_eq!(bytes, fs::read(&file).unwrap());
    assert!(!root.path().join("node_modules").exists());
}
