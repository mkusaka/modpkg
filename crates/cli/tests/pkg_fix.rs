//! npm/cli test/lib/commands/pkg.js fix.
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn pkg_fix_and_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("package.json");
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_mod"))
            .current_dir(tmp.path())
            .args(["pkg", "fix"])
            .output()
            .unwrap()
    };
    let before = json!({"name":"@scope/foo","version":"v1.0.0","scripts":{"test":"./node_modules/.bin/tap test","bad":false},"bin":"./bin/cli.js","dependencies":["npm@1.0.0",false],"custom":true});
    fs::write(&file, before.to_string()).unwrap();
    let out = run();
    assert!(out.status.success(), "{out:?}");
    let after: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(
        after,
        json!({"name":"@scope/foo","version":"1.0.0","scripts":{"test":"tap test"},"bin":{"foo":"bin/cli.js"},"dependencies":{"npm":"1.0.0"},"custom":true})
    );
    let invalid = r#"{"name":"foo","version":"latest"}"#;
    fs::write(&file, invalid).unwrap();
    assert!(!run().status.success());
    assert_eq!(fs::read_to_string(&file).unwrap(), invalid);
}

fn fix(root: &std::path::Path, args: &[&str]) -> std::process::Output {
    let home = tempfile::tempdir().unwrap();
    Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root)
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("npm_config_offline", "true")
        .args(["pkg", "fix"])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn ignores_extra_operands_but_validates_options_before_editing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = root.join("package.json");
    let original = r#"{"name":"foo ","version":"v1.1.1"}"#;
    for args in [
        &["unused", "a=b"][..],
        &["--json", "extra"],
        &["--", "--force", "--unknown"],
    ] {
        fs::write(&path, original).unwrap();
        let out = fix(root, args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        assert!(out.stdout.is_empty());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            r#"{"name":"foo","version":"1.1.1"}"#
        );
    }
    fs::write(&path, original).unwrap();
    assert!(!fix(root, &["extra", "--unknown"]).status.success());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
}

#[cfg(unix)]
#[test]
fn no_op_needs_no_staging_file_or_directory_write_access() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = root.join("package.json");
    let original = "{\"name\":\"foo\",\"version\":\"1.1.1\"}\n";
    fs::write(&path, original).unwrap();
    let dir = fs::File::open(root).unwrap();
    let permissions = dir.metadata().unwrap().permissions();
    fs::set_permissions(root, fs::Permissions::from_mode(0o555)).unwrap();
    // Directory mtime catches temporary file creation even as root.
    dir.set_modified(std::time::UNIX_EPOCH).unwrap();
    let before = dir.metadata().unwrap().modified().unwrap();
    let out = fix(root, &[]);
    fs::set_permissions(root, permissions).unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(dir.metadata().unwrap().modified().unwrap(), before);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
}

#[cfg(unix)]
#[test]
fn no_op_still_rejects_a_symlinked_manifest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let original = r#"{"name":"foo","version":"1.1.1"}"#;
    fs::write(root.join("source.json"), original).unwrap();
    std::os::unix::fs::symlink("source.json", root.join("package.json")).unwrap();
    let out = fix(root, &["extra"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(root.join("package.json").is_symlink());
    let source = fs::read_to_string(root.join("source.json")).unwrap();
    assert_eq!(source, original);
}

#[test]
fn fix_coerces_zero_and_describes_invalid_versions_without_object_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("package.json");
    fs::write(&file, r#"{"name":0,"version":0}"#).unwrap();
    let out = fix(tmp.path(), &[]);
    assert!(out.status.success(), "{out:?}");
    let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved, json!({"name":"","version":""}));

    for (version, label) in [
        (json!(42), "42"),
        (json!(true), "true"),
        (json!({"private":"do-not-print"}), "[object Object]"),
        (json!(["invalid", 4]), "invalid,4"),
    ] {
        let original = json!({"name":"demo","version":version}).to_string();
        fs::write(&file, &original).unwrap();
        let out = fix(tmp.path(), &[]);
        assert!(!out.status.success());
        let err = String::from_utf8_lossy(&out.stderr);
        let expected = format!("Invalid version: \"{label}\"");
        assert!(err.contains(&expected), "{err}");
        assert!(!err.contains("do-not-print"));
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
    }
}

#[test]
fn missing_manifest_reports_open_error_without_creating_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let out = fix(dir.path(), &["--json", "--logs-max=0"]);
    #[cfg(unix)]
    assert_eq!(out.status.code(), Some(254), "{out:?}");
    #[cfg(windows)]
    assert_eq!(out.status.code(), Some(-4058), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["error"]["code"], "ENOENT");
    let summary = report["error"]["summary"].as_str().unwrap();
    assert!(summary.starts_with("Could not read package.json: Error: ENOENT:"));
    assert!(summary.ends_with("package.json'"));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("mod error syscall open"));
    assert!(!dir.path().join("package.json").exists());
}

#[test]
fn empty_explicit_prefix_does_not_redirect_edits_to_parent() {
    let root = tempfile::tempdir().unwrap();
    let manifest = root.path().join("package.json");
    let child = root.path().join("empty-child");
    fs::create_dir(&child).unwrap();
    let original = r#"{"name":"parent"}"#;
    fs::write(&manifest, original).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root.path())
        .args(["pkg", "set", "name=changed", "--prefix", "empty-child"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("mod error syscall open"));
    assert_eq!(fs::read_to_string(manifest).unwrap(), original);
    assert!(!child.join("package.json").exists());
}

#[test]
fn package_comment_is_read_only_and_never_executed_by_fix() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.js");
    for (version, error) in [
        ("1.0.0", "No package.json to save to"),
        ("latest", "Invalid version: \"latest\""),
    ] {
        let data = format!(
            "/**package {{\"name\":\"demo\",\"version\":\"{version}\"}} **/\nthrow Error('unexpected execution')\n"
        );
        fs::write(&path, &data).unwrap();
        let out = fix(dir.path(), &[]);
        assert!(!out.status.success());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(error), "{stderr}");
        assert!(!stderr.contains("unexpected execution"));
        assert_eq!(fs::read_to_string(&path).unwrap(), data);
        assert!(!dir.path().join("package.json").exists());
    }
}
