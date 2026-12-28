//! npm/cli publish.js:449 and stage/index.js:313, using a loopback-only
//! registry with an ephemeral CA and isolated authentication fixtures.
#![cfg(target_os = "linux")]

use serde_json::{Value, json};
use std::process::Command;

fn run(command: &str) -> Value {
    let out = Command::new("python3")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["../../tools/identity-mtls.py", env!("CARGO_BIN_EXE_mod")])
        .arg(command)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn check_publish(method: &str) {
    assert_eq!(
        run(method),
        json!([
            "+ @npm/test-package@1.0.0\n",
            [
                ["/team/@npm%2ftest-package", true],
                ["PUT", "/team/@npm%2ftest-package", true]
            ]
        ])
    );
}

fn check_stage(method: &str) {
    assert_eq!(
        run(method),
        json!([
            "+ @npmcli/test-package@1.0.0 (staged)\n",
            [
                ["/team/@npmcli%2ftest-package", true],
                ["POST", "/team/-/stage/package/@npmcli%2ftest-package", true]
            ]
        ])
    );
}

#[test]
fn publish_with_registry_client_certificate() {
    check_publish("publish");
}

#[test]
fn stage_with_registry_client_certificate() {
    check_stage("stage");
}

#[test]
fn publish_with_scope_token() {
    check_publish("token");
}

#[test]
fn publish_with_registry_basic() {
    check_publish("basic");
}

#[test]
fn publish_with_scope_basic() {
    check_publish("basic-scoped");
}

#[test]
fn stage_with_username_and_password() {
    check_stage("stage-basic");
}

#[test]
fn publish_config_preserves_hook_order_and_warns_once() {
    check_publish("publish-config");
}

#[test]
fn prepare_adds_publish_config_to_uploaded_metadata() {
    check_publish("prepare-config");
}

#[test]
fn stage_preserves_publish_config_and_warns_once() {
    check_stage("stage-config");
}
