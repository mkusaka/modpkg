//! npm/cli publish.js:449 and stage/index.js:313, using a loopback-only
//! registry with an ephemeral CA and a required client certificate.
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

#[test]
fn publish_with_registry_client_certificate() {
    assert_eq!(
        run("publish"),
        json!(["+ @npm/test-package@1.0.0\n", [
            ["/team/@npm%2ftest-package", true],
            ["PUT", "/team/@npm%2ftest-package", true]
        ]])
    );
}

#[test]
fn stage_with_registry_client_certificate() {
    assert_eq!(
        run("stage"),
        json!(["+ @npmcli/test-package@1.0.0 (staged)\n", [
            ["/team/@npmcli%2ftest-package", true],
            ["POST", "/team/-/stage/package/@npmcli%2ftest-package", true]
        ]])
    );
}
