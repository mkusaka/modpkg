#![cfg(unix)]

use std::{fs, process::Command};

#[test]
fn inherited_spellings_share_project_first_search_order() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"app","scripts":{"test":"sh check.sh"}}"#,
    )
    .unwrap();
    fs::write(
        root.path().join("check.sh"),
        r#"set -eu
test "$PATH" = "$Path"
test "$path" = "$PATH"
case "$PATH" in
    "$PWD"/node_modules/.bin:*:/usr/bin:/bin:/a:/a:/b:/b:/c) ;;
    *) exit 5 ;;
esac
test "$npm_config_save_exact" = ""
test "$NPM_CONFIG_SAVE_EXACT" = true
"#,
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root.path())
        .env_clear()
        .env("HOME", root.path())
        .env("PATH", "/usr/bin:/bin:/a:/a")
        .env("Path", "/a:/b:/b")
        .env("path", "/b:/c")
        .env("NPM_CONFIG_SAVE_EXACT", "true")
        .env("npm_config_save_exact", "true")
        .args(["test", "--silent", "--offline", "--no-save-exact"])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
}

#[test]
fn lifecycle_exports_false_switches_and_the_effective_log_limit() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("package.json"),
        r#"{"name":"app","scripts":{"test":"sh check.sh"}}"#,
    )
    .unwrap();
    fs::write(
        root.path().join("check.sh"),
        r#"set -eu
test "$npm_config_update_notifier" = ""
test "$npm_config_rebuild_bundle" = ""
test "$npm_config_workspaces_update" = ""
test "$npm_config_logs_max" = 0
test "$1" = --logs-max=20
"#,
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root.path())
        .env_clear()
        .env("HOME", root.path())
        .env("PATH", "/usr/bin:/bin")
        .args([
            "--no-update-notifier",
            "test",
            "--silent",
            "--offline",
            "--no-rebuild-bundle",
            "--workspaces-update=false",
            "--logs-max",
            "0",
            "--",
            "--logs-max=20",
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
}
