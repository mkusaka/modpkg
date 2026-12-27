//! Local validation must precede an install for a missing global link.
use std::{fs, path::Path, process::Command};

fn manifest(dir: &Path, text: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), text).unwrap();
}

fn absent(path: &Path) {
    assert_eq!(
        path.symlink_metadata().unwrap_err().kind(),
        std::io::ErrorKind::NotFound,
        "{}",
        path.display()
    );
}

fn blocked(root: &Path, args: &[&str], expected: &str) {
    let app = root.join("app");
    let project = app.join("package.json");
    let original = fs::read(&project).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(&app)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("npm_config_offline", "true")
        .env("npm_config_cache", root.join("empty-cache"))
        .env("npm_config_registry", "http://127.0.0.1:1/")
        .args(["link", "--offline", "--ignore-scripts", "--prefix"])
        .arg(root.join("global"))
        .args(args)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains(expected), "{args:?}: {error}");
    assert_eq!(fs::read(&project).unwrap(), original);
    absent(&app.join("node_modules"));
    absent(&app.join("package-lock.json"));
}

#[test]
fn malformed_directory_after_a_missing_name_fails_before_install() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(&root.join("app"), r#"{"name":"app"}"#);
    let bad = root.join("app/bad-dir");
    manifest(&bad, "{");
    blocked(root, &["missing-name", "./bad-dir"], "Invalid package.json");
    assert_eq!(fs::read_to_string(bad.join("package.json")).unwrap(), "{");
    absent(&root.join("global"));
}

#[test]
fn invalid_workspace_save_target_prevents_install() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let original = r#"{"name":"app","private":true,"workspaces":["packages/*"]}"#;
    manifest(&root.join("app"), original);
    let member = root.join("app/packages/member");
    let invalid = r#"{"name":"member","version":"1.0.0","dependencies":[]}"#;
    manifest(&member, invalid);
    blocked(
        root,
        &["--workspace=member", "--save", "missing-name"],
        "Invalid dependencies",
    );
    assert_eq!(
        fs::read_to_string(member.join("package.json")).unwrap(),
        invalid
    );
    absent(&member.join("node_modules"));
    absent(&member.join("package-lock.json"));
    absent(&root.join("global"));
}

#[test]
fn malformed_existing_global_package_is_not_a_missing_package() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(&root.join("app"), r#"{"name":"app"}"#);
    let modules = root.join(if cfg!(windows) {
        "global/node_modules"
    } else {
        "global/lib/node_modules"
    });
    let bad = modules.join("bad");
    manifest(&bad, "{");
    blocked(root, &["missing-name", "bad"], "Invalid package.json");
    assert_eq!(fs::read_to_string(bad.join("package.json")).unwrap(), "{");
    absent(&modules.join("missing-name"));
}

#[test]
fn a_prefix_alias_must_not_receive_a_missing_global_install() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    manifest(&root.join("app"), r#"{"name":"app"}"#);
    let prefix = root.join("global");
    let real = root.join("real-global");
    fs::create_dir(&real).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&real, &prefix).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&real, &prefix).unwrap();
    blocked(root, &["missing-name"], "symlink");
    assert!(prefix.is_symlink());
    assert_eq!(real.read_dir().unwrap().count(), 0);
}
