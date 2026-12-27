//! npm/cli workspaces/libnpmpublish/test/publish.js
use base64::{Engine, engine::general_purpose::STANDARD};
use modpkg_libnpmpublish::{Options, publish};
use serde_json::{Value, json};
use std::path::Path;

fn rejected(data: &str, automatic: bool, expected: &str) {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("bundle.json");
    std::fs::write(&path, data).unwrap();
    let archive =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/npmcli-libnpmpublish-test-1.0.0.tgz");
    let opts = Options {
        provenance_file: Some(path),
        provenance: automatic,
        ..Default::default()
    };
    let error = publish(&archive, &opts, &[], None).err().unwrap();
    assert!(error.contains(expected), "{error}");
}

fn statement(value: Value, expected: &str) {
    rejected(
        &json!({"dsseEnvelope":{"payload":STANDARD.encode(value.to_string())}}).to_string(),
        false,
        expected,
    );
}

#[test]
fn incompatible_options() {
    rejected(
        "bad file",
        true,
        "EUSAGE: provenance and provenance-file cannot be used together",
    );
}
#[test]
fn malformed_bundle() {
    rejected("bad file", false, "Invalid provenance provided");
}
#[test]
fn missing_envelope() {
    rejected("{}", false, "No dsseEnvelope with payload found");
}
#[test]
fn malformed_payload() {
    rejected(
        r#"{"dsseEnvelope":{"payload":"YmFk"}} "#,
        false,
        "Failed to parse payload",
    );
}
#[test]
fn missing_subject() {
    statement(json!({}), "No subject found");
    statement(json!({"subject":[]}), "No subject found");
}
#[test]
fn multiple_subjects() {
    statement(json!({"subject":[{},{}]}), "Found more than one subject");
}
#[test]
fn mismatch_name() {
    statement(
        json!({"subject":[{"name":"pkg:npm/other@1.0.0"}]}),
        "Provenance subject does not match",
    );
}
#[test]
fn mismatch_digest() {
    statement(
        json!({"subject":[{"name":"pkg:npm/%40npmcli/libnpmpublish-test@1.0.0","digest":{"sha512":"other"}}]}),
        "Provenance subject digest does not match",
    );
}
#[test]
fn matching_subject_requires_signature_verification() {
    statement(
        json!({"subject":[{"name":"pkg:npm/%40npmcli/libnpmpublish-test@1.0.0","digest":{"sha512":"ba5d2ecfa66724e1fafe473489339464a86ef4b5c69718ad94731f311b2d60578a83134b3393af9828aef83dc5edb19126a8aeda55253c31ec1909cbfd48f66f"}}]}),
        "ENOTSUP: provenance signature verification",
    );
}
