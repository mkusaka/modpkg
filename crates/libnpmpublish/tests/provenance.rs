//! npm/cli workspaces/libnpmpublish/test/publish.js
use base64::{Engine, engine::general_purpose::STANDARD};
use modpkg_libnpmpublish::{Options, provenance, publish};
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

fn github(key: &str) -> bool {
    matches!(key, "GITHUB_ACTIONS" | "ACTIONS_ID_TOKEN_REQUEST_URL")
}

#[test]
fn private_without_explicit_access() {
    let err = provenance::preflight(github, None, || Ok(json!({"public":false}))).unwrap_err();
    assert!(err.starts_with("EUSAGE:") && err.contains("new or private"));
}

#[test]
fn missing_visibility_without_explicit_access() {
    let err = provenance::preflight(github, None, || Err("E404".into())).unwrap_err();
    assert!(err.starts_with("EUSAGE:") && err.contains("new or private"));
}

#[test]
fn visibility_failure_is_preserved() {
    let err = provenance::preflight(github, None, || Err("E500".into())).unwrap_err();
    assert_eq!(err, "E500");
}

#[test]
fn public_access_skips_visibility_lookup() {
    provenance::preflight(github, Some("public"), || panic!()).unwrap();
    provenance::preflight(github, None, || Ok(json!({"public":true}))).unwrap();
}

#[test]
fn gitlab_without_identity_token() {
    let err = provenance::preflight(|key| key == "GITLAB_CI", None, || panic!()).unwrap_err();
    assert!(err.starts_with("EUSAGE:"));
    assert!(err.contains(r#"requires "SIGSTORE_ID_TOKEN""#));
}

#[test]
fn supplied_provenance_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("bundle.json");
    let archive =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/npmcli-libnpmpublish-test-1.0.0.tgz");
    let subject = json!({
        "name":"pkg:npm/%40npmcli/libnpmpublish-test@1.0.0",
        "digest":{"sha512":"ba5d2ecfa66724e1fafe473489339464a86ef4b5c69718ad94731f311b2d60578a83134b3393af9828aef83dc5edb19126a8aeda55253c31ec1909cbfd48f66f"}
    });
    let statement = json!({"subject":[subject]});
    let media_type = "application/vnd.dev.sigstore.bundle+json;version=0.2";
    let bundle = json!({
        "mediaType":media_type,
        "dsseEnvelope":{"payload":STANDARD.encode(statement.to_string())}
    });
    std::fs::write(&path, serde_json::to_vec_pretty(&bundle).unwrap()).unwrap();
    let opts = Options {
        node_version: Some("24.24.0".into()),
        provenance_file: Some(path),
        ..Default::default()
    };
    let base = url::Url::parse("https://mock.reg/").unwrap();
    let denied = provenance::preview(&base, &archive, &opts, |_| Err("untrusted".into()));
    assert_eq!(denied.unwrap_err(), "untrusted");
    let mut checked = false;
    let doc = provenance::preview(&base, &archive, &opts, |value| {
        assert_eq!(value, &bundle);
        checked = true;
        Ok(())
    })
    .unwrap();
    assert!(checked);
    let name = "@npmcli/libnpmpublish-test";
    assert_eq!(doc["_id"], name);
    assert_eq!(doc["name"], name);
    assert_eq!(doc["dist-tags"], json!({"latest":"1.0.0"}));
    assert_eq!(doc.get("access"), Some(&Value::Null));
    let version = &doc["versions"]["1.0.0"];
    assert_eq!(version["name"], name);
    assert_eq!(version["version"], "1.0.0");
    assert_eq!(version["_id"], format!("{name}@1.0.0"));
    assert_eq!(version["_nodeVersion"], "24.24.0");
    assert_eq!(doc.get("description"), version.get("description"));
    assert_eq!(
        version["dist"],
        json!({
            "shasum":"76b0bde442de8b240e3daec08cc6e6bcb7033875",
            "integrity":"sha512-ul0uz6ZnJOH6/kc0iTOUZKhu9LXGlxitlHMfMRstYFeKgxNLM5OvmCiu+D3F7bGRJqiu2lUlPDHsGQnL/Uj2bw==",
            "tarball":format!("http://mock.reg/{name}/-/{name}-1.0.0.tgz")
        })
    );
    let data = std::fs::read(archive).unwrap();
    let serialized = bundle.to_string();
    assert_eq!(
        doc["_attachments"],
        json!({
            "@npmcli/libnpmpublish-test-1.0.0.tgz":{
                "content_type":"application/octet-stream",
                "data":STANDARD.encode(&data),"length":data.len()
            },
            "@npmcli/libnpmpublish-test-1.0.0.sigstore":{
                "content_type":media_type,"data":serialized,"length":serialized.len()
            }
        })
    );
}
