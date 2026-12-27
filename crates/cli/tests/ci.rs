//! Frozen installation failures from npm/cli test/lib/commands/ci.js.
use serde_json::json;
use std::{fs, path::Path, process::Command};

fn fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pkg =
        json!({"name":"@npmcli/test-package","version":"1.0.0","dependencies":{"abbrev":"1.0.0"}});
    fs::create_dir(root.join("node_modules")).unwrap();
    fs::write(root.join("node_modules/test-file"), "should not be removed").unwrap();
    fs::write(root.join("package.json"), pkg.to_string()).unwrap();
    fs::write(
        root.join("package-lock.json"),
        json!({"lockfileVersion":3,"packages":{"":pkg,"node_modules/abbrev":{"version":"1.0.0"}}})
            .to_string(),
    )
    .unwrap();
    temp
}

fn failure(root: &Path, args: &[&str], message: &str) {
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .args(["ci", "--offline", "--ignore-scripts"])
        .args(args)
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(message),
        "{out:?}"
    );
    assert_eq!(
        fs::read_to_string(root.join("node_modules/test-file")).unwrap(),
        "should not be removed"
    );
}

#[test]
fn missing_lock_or_changed_dependency_keeps_modules() {
    let tmp = fixture();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"dependencies":{"notabbrev":"1.0.0"}}"#,
    )
    .unwrap();
    failure(root, &[], "Missing: notabbrev@1.0.0 from lock file");
    fs::write(
        root.join("package.json"),
        r#"{"dependencies":{"abbrev":"2.0.0"}}"#,
    )
    .unwrap();
    failure(
        root,
        &[],
        "Invalid: lock file's abbrev@1.0.0 does not satisfy abbrev@2.0.0",
    );
    fs::remove_file(root.join("package-lock.json")).unwrap();
    failure(
        root,
        &[],
        "EUSAGE: `mod ci` requires an existing package-lock.json",
    );
}

#[test]
fn rejects_global_and_patch_relaxation_flags() {
    let tmp = fixture();
    for flag in [
        "--allow-unused-patches",
        "--ignore-patch-failures",
        "--ignore-patch-failures=false",
    ] {
        failure(tmp.path(), &[flag], "ECIPATCHFLAG");
    }
    failure(tmp.path(), &["--global"], "ECIGLOBAL");
}

#[test]
fn checks_extensions_without_execution() {
    let tmp = fixture();
    let root = tmp.path();
    fs::write(
        root.join("package.json"),
        r#"{"dependencies":{"abbrev":"1.0.0"},"packageExtensions":{}}"#,
    )
    .unwrap();
    failure(root, &[], "Missing: packageExtensions state from lock file");
    fs::write(
        root.join("package.json"),
        r#"{"dependencies":{"abbrev":"1.0.0"}}"#,
    )
    .unwrap();
    fs::write(
        root.join(".npm-extension.cjs"),
        "require('fs').writeFileSync('ran', '')",
    )
    .unwrap();
    failure(root, &[], "Missing: .npm-extension state from lock file");
    fs::write(
        root.join(".npm-extension.mjs"),
        "export function transformManifest(p) { return p }",
    )
    .unwrap();
    failure(root, &[], "keep only one");
    assert!(!root.join("ran").exists());
}
