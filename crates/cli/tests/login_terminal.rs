//! npm/cli test/lib/commands/login.js:45,69,91,156 over a local TLS registry.
#![cfg(target_os = "linux")]

use std::process::Command;

fn check(mode: &str) {
    let out = Command::new("python3")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["../../tools/identity-mtls.py", env!("CARGO_BIN_EXE_mod")])
        .arg(mode)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.is_empty());
}

#[test]
fn basic() {
    check("login-basic");
}

#[test]
fn scoped_default() {
    check("login-scoped");
}

#[test]
fn scoped_custom() {
    check("login-custom");
}

#[test]
fn web_not_supported() {
    check("login-web");
}

#[test]
fn redirected_credentials_are_not_accepted() {
    let root = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mod"))
        .current_dir(root.path())
        .env("HOME", root.path())
        .env("npm_config_userconfig", root.path().join("user.npmrc"))
        .args([
            "login",
            "--auth-type=legacy",
            "--registry=https://example.invalid/",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("interactive terminal"));
    assert!(!root.path().join("user.npmrc").exists());
}

#[test]
fn profile_password_retry_over_trusted_tls() {
    check("profile-password");
}

#[test]
fn token_creation_is_interactive_and_does_not_replace_login() {
    check("token-create");
}

#[test]
fn disable_with_configured_otp() {
    check("profile-disable");
}

#[test]
fn already_active_with_configured_otp() {
    check("profile-active");
}

#[test]
fn profile_change_retries_the_same_request_once_after_otp_challenge() {
    check("profile-otp");
}

#[test]
fn profile_registry_without_bearer_support() {
    check("profile-basic-encoded");
}

#[test]
fn profile_registry_without_bearer_support_separate_fields() {
    check("profile-basic-fields");
}

#[test]
fn profile_migrates_basic_login_and_confirms_new_mode() {
    check("profile-basic-upgrade");
}
