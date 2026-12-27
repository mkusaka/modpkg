//! npm/pacote test/registry.js v22.0.1. As upstream, mock the Sigstore
//! provider, not the verification policy, package identity or network path.
//! These cases never verify a signature cryptographically or download TUF data.
//! Fixture from test/fixtures/sigstore, see fixtures/LICENSE.pacote.
use base64::{Engine, engine::general_purpose::STANDARD};
use modpkg_config::Config;
use modpkg_pacote::registry::{RegistryFetcher, attestations::SigstoreVerifier};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::TcpListener,
    sync::Mutex,
};

const DIGEST: &str = "sha512-KCwMX6k20mQyFkNYG2XT3lwK9u1P36wS9YURFd85zCXPrwrSLZCEh7/vMBFNYcJXRiBtGDS+T4/RZZF493zABA==";
const ID: &str = "SHA256:jl3bwswu80PjjokCgh0o2w5c2U4LhQAE57gj9cz1kzA";
const OTHER: &str = "JXkT/aBM9baLZ7dpjJLQhJrj3Ru5s/OSXoZzZsPUyhg";
const PEM: &str = "-----BEGIN PUBLIC KEY-----\nMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE1Olb3zMAFFxXKHiIkQO5cJ3Yhl5i6UPp+IhuteBJbuHcA5UogKo0EWtlWwW6KSaKoTNEYL7JlCQiVnkhBktUgg==\n-----END PUBLIC KEY-----";
const PROVENANCE: &str = "https://slsa.dev/provenance/v0.2";
const PUBLISH: &str = "https://github.com/npm/attestation/tree/main/specs/publish/v0.1";
const ROUTE: &str = "/-/npm/v1/attestations/sigstore@0.4.0";

#[derive(Default)]
struct MockSigstore(Mutex<Vec<bool>>);
impl SigstoreVerifier for MockSigstore {
    fn verify(&self, bundle: &Value, pem: Option<&str>) -> Result<(), String> {
        if let Some(key) = pem {
            assert_eq!(key, PEM);
        }
        self.0.lock().unwrap().push(pem.is_some());
        let dsse = &bundle["dsseEnvelope"];
        if dsse["payloadType"] == "tlog-entry-mismatch" {
            return Err("bundle content and tlog entry do not match".into());
        }
        if dsse["signatures"][0]["sig"] == "invalid-signature" {
            return Err("artifact signature verification failed".into());
        }
        Ok(())
    }
}
fn key() -> Value {
    json!({"keyid":ID,"pemkey":PEM,"expires":null})
}
fn valid() -> Value {
    serde_json::from_str(include_str!("fixtures/valid-attestations.json")).unwrap()
}
fn package() -> Value {
    json!({"name":"sigstore","version":"0.4.0","dist":{"integrity":DIGEST,"attestations":{"url":format!("https://registry.npmjs.org{ROUTE}"),"provenance":{"predicateType":PROVENANCE}}}})
}
struct Fixture {
    config: Config,
    server: std::thread::JoinHandle<()>,
    _tmp: tempfile::TempDir,
}
fn serve(prefix: &str, package: Value, bundles: Option<Value>) -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let registry = format!("http://{}{prefix}/", listener.local_addr().unwrap());
    let config = Config::load_from(
        tmp.path(),
        &BTreeMap::new(),
        &BTreeMap::from([
            ("registry".into(), registry),
            (
                "cache".into(),
                tmp.path().join("cache").display().to_string(),
            ),
            ("fetch-timeout".into(), "3000".into()),
            ("fetch-retries".into(), "0".into()),
        ]),
        None,
    )
    .unwrap();
    let pack =
        json!({"name":"sigstore","dist-tags":{"latest":"0.4.0"},"versions":{"0.4.0":package}});
    let mut replies = vec![(format!("{prefix}/sigstore"), pack)];
    if let Some(records) = bundles {
        replies.push((format!("{prefix}{ROUTE}"), records));
    }
    let server = std::thread::spawn(move || {
        for (path, body) in replies {
            let (mut socket, _) = listener.accept().unwrap();
            let mut buf = [0; 4096];
            let mut pos = 0;
            while !buf[..pos].ends_with(b"\r\n\r\n") {
                let n = socket.read(&mut buf[pos..]).unwrap();
                assert_ne!(n, 0);
                pos += n;
            }
            assert!(buf[..pos].starts_with(format!("GET {path} ").as_bytes()));
            let status = if body.is_null() {
                "404 Not Found"
            } else {
                "200 OK"
            };
            let data = body.to_string();
            write!(socket,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",data.len()).unwrap();
        }
    });
    Fixture {
        config,
        server,
        _tmp: tmp,
    }
}

fn accepted(prefix: &str, keys: &[Value], response: Value, calls: &[bool]) {
    let mut pkg = package();
    if !prefix.is_empty() {
        pkg["dist"]["attestations"]["url"] =
            format!("https://registry.example.com{prefix}{ROUTE}").into();
    }
    let f = serve(prefix, pkg.clone(), Some(response.clone()));
    let provider = MockSigstore::default();
    let mut fetcher = RegistryFetcher::new(&f.config, "sigstore", "0.4.0", None)
        .unwrap()
        .with_attestation_verification(keys, &provider);
    let m = fetcher.manifest().unwrap().clone();
    assert_eq!(m["_attestations"], pkg["dist"]["attestations"]);
    assert_eq!(m["_integrity"], DIGEST);
    assert_eq!(m["_attestationBundles"], response["attestations"]);
    assert_eq!(m["_attestationBundles"].as_array().unwrap().len(), 2);
    assert_eq!(m["_attestationBundles"][0]["predicateType"], PROVENANCE);
    assert_eq!(m["_attestationBundles"][1]["predicateType"], PUBLISH);
    assert_eq!(fetcher.manifest().unwrap(), &m);
    assert_eq!(*provider.0.lock().unwrap(), calls);
    f.server.join().unwrap();
}
#[test]
fn mocked_valid() {
    accepted("", &[key()], valid(), &[false, true]);
    accepted("/custom", &[key()], valid(), &[false, true]);
}
#[test]
fn mocked_keyless() {
    let mut response = valid();
    response["attestations"][1]["bundle"]["dsseEnvelope"]["signatures"][0]["keyid"] = json!("");
    for keys in [vec![], vec![key()]] {
        accepted("", &keys, response.clone(), &[false, false]);
    }
}
fn rejected(spec: &str, keys: &[Value], response: Value, code: &str, detail: &str) {
    let f = serve("", package(), Some(response));
    let provider = MockSigstore::default();
    let mut fetcher = RegistryFetcher::new(&f.config, "sigstore", spec, None)
        .unwrap()
        .with_attestation_verification(keys, &provider);
    let error = fetcher.manifest().unwrap_err();
    assert!(error.starts_with(code), "{error}");
    assert!(!error.contains("invalid-signature"));
    let failure = fetcher.attestation_failure().unwrap();
    assert_eq!(failure.code, code);
    if code == "E404" {
        assert!(failure.message.ends_with(ROUTE), "{}", failure.message);
    }
    assert!(failure.message.contains(detail), "{}", failure.message);
    f.server.join().unwrap();
}
#[test]
fn mocked_provider_rejections() {
    let mut invalid = valid();
    invalid["attestations"][1]["bundle"]["dsseEnvelope"]["signatures"][0]["sig"] =
        json!("invalid-signature");
    rejected(
        "0.4.0",
        &[key()],
        invalid,
        "EATTESTATIONVERIFY",
        "sigstore@0.4.0 failed to verify attestation: artifact signature verification failed",
    );
    let mut mismatch = valid();
    mismatch["attestations"][1]["bundle"]["dsseEnvelope"]["payloadType"] =
        json!("tlog-entry-mismatch");
    rejected(
        "0.4.0",
        &[key()],
        mismatch,
        "EATTESTATIONVERIFY",
        "sigstore@0.4.0 failed to verify attestation: bundle content and tlog entry do not match",
    );
}
#[test]
fn missing_or_rotated_keys() {
    for keys in [vec![json!({"keyid":OTHER,"pemkey":PEM})], vec![]] {
        rejected(
            "0.4.0",
            &keys,
            valid(),
            "EMISSINGSIGNATUREKEY",
            "sigstore@0.4.0 has attestations but no corresponding public key(s) can be found",
        );
    }
    let mut mixed = valid();
    mixed["attestations"][0]["bundle"]["dsseEnvelope"]["signatures"][0]["keyid"] = json!(OTHER);
    rejected(
        "0.4.0",
        &[key()],
        mixed,
        "EMISSINGSIGNATUREKEY",
        &format!(
            "sigstore@0.4.0 has attestations with keyid: {OTHER} but no corresponding public key can be found"
        ),
    );
    let mut expired = key();
    expired["expires"] = json!("2010-01-01T00:00:00.000Z");
    rejected(
        "0.4.0",
        &[expired],
        valid(),
        "EEXPIREDSIGNATUREKEY",
        &format!(
            "sigstore@0.4.0 has attestations with keyid: {ID} but the corresponding public key has expired 2010-01-01T00:00:00.000Z"
        ),
    );
    let mut rotated = key();
    rotated["expires"] = json!("2023-04-01T00:00:00.000Z");
    accepted("", &[rotated], valid(), &[false, true]);
}
#[test]
fn signed_subject_mismatch() {
    for name in [true, false] {
        let mut doc = valid();
        let payload = &mut doc["attestations"][0]["bundle"]["dsseEnvelope"]["payload"];
        let mut statement: Value =
            serde_json::from_slice(&STANDARD.decode(payload.as_str().unwrap()).unwrap()).unwrap();
        let expected = if name {
            statement["subject"][0]["name"] = json!("pkg:npm/sigstore@1.4.0");
            "sigstore@0.4.0 package name and version (PURL): pkg:npm/sigstore@0.4.0 doesn't match what was signed: pkg:npm/sigstore@1.4.0".to_string()
        } else {
            let digest = statement["subject"][0]["digest"]["sha512"].take();
            statement["subject"][0]["digest"]["sha512"] = json!("different");
            format!(
                "sigstore@0.4.0 package integrity (hex digest): {} doesn't match what was signed: different",
                digest.as_str().unwrap()
            )
        };
        *payload = STANDARD
            .encode(serde_json::to_vec(&statement).unwrap())
            .into();
        rejected("0.4.0", &[key()], doc, "EATTESTATIONSUBJECT", &expected);
    }
    rejected(
        "*",
        &[key()],
        valid(),
        "EATTESTATIONSUBJECT",
        "requires an exact version",
    );
}
#[test]
fn missing_bundles() {
    rejected(
        "0.4.0",
        &[],
        Value::Null,
        "E404",
        "404 Not Found - GET http://127.0.0.1:",
    );
    for body in [
        json!([]),
        json!({"attestations":[]}),
        json!({"attestations":[{}]}),
    ] {
        rejected(
            "0.4.0",
            &[],
            body,
            "EATTESTATIONVERIFY",
            "Invalid attestation bundle",
        );
    }
}
#[test]
fn identity_before_fetch() {
    let provider = MockSigstore::default();
    let mut wrong = package();
    wrong["name"] = json!("other");
    let f = serve("", wrong, None);
    let mut fetcher = RegistryFetcher::new(&f.config, "sigstore", "*", None)
        .unwrap()
        .with_attestation_verification(&[], &provider);
    assert!(
        fetcher
            .manifest()
            .unwrap_err()
            .starts_with("EMANIFESTMISMATCH")
    );
    f.server.join().unwrap();
    let mut pkg = package();
    pkg["dist"].as_object_mut().unwrap().remove("attestations");
    pkg["_attestationBundles"] = json!(["untrusted"]);
    let f = serve("", pkg, None);
    let mut fetcher = RegistryFetcher::new(&f.config, "sigstore", "0.4.0", None)
        .unwrap()
        .with_attestation_verification(&[], &provider);
    let result = fetcher.manifest().unwrap();
    assert_eq!(result["_integrity"], DIGEST);
    assert!(result.get("_attestationBundles").is_none());
    assert!(provider.0.lock().unwrap().is_empty());
    f.server.join().unwrap();
}

#[test]
fn previously_selected_package_cannot_bypass_unavailable_verifier() {
    struct Offline;
    impl SigstoreVerifier for Offline {
        fn verify(&self, _: &Value, _: Option<&str>) -> Result<(), String> {
            Err("trust information unavailable".into())
        }
    }
    let f = serve("", package(), Some(valid()));
    let mut fetcher = RegistryFetcher::new(&f.config, "sigstore", "0.4.0", None)
        .unwrap()
        .with_full_metadata();
    assert!(
        fetcher
            .manifest()
            .unwrap()
            .get("_attestationBundles")
            .is_none()
    );
    let keys = [key()];
    let mut fetcher = fetcher.with_attestation_verification(&keys, &Offline);
    assert_eq!(
        fetcher.manifest().unwrap_err(),
        "EATTESTATIONVERIFY: registry attestation verification failed"
    );
    assert!(
        fetcher
            .attestation_failure()
            .unwrap()
            .message
            .ends_with("trust information unavailable")
    );
    f.server.join().unwrap();
}

#[test]
fn malformed_attestation_endpoint_is_rejected_before_fetch() {
    let mut pkg = package();
    pkg["dist"]["attestations"]["url"] = json!("https://registry.example.com/other/path");
    let f = serve("", pkg, None);
    let provider = MockSigstore::default();
    let mut fetcher = RegistryFetcher::new(&f.config, "sigstore", "0.4.0", None)
        .unwrap()
        .with_attestation_verification(&[], &provider);
    assert!(
        fetcher
            .manifest()
            .unwrap_err()
            .starts_with("EATTESTATIONVERIFY")
    );
    assert_eq!(
        fetcher.attestation_failure().unwrap().message,
        "Invalid attestation endpoint"
    );
    assert!(provider.0.lock().unwrap().is_empty());
    f.server.join().unwrap();
}

#[test]
fn attestation_without_version() {
    // The upstream rejection matches this message. The implementation uses
    // EATTESTATIONSUBJECT for a PURL mismatch, even with a valid key.
    rejected(
        "",
        &[key()],
        valid(),
        "EATTESTATIONSUBJECT",
        "sigstore@0.4.0 package name and version (PURL): sigstore@* doesn't match what was signed: pkg:npm/sigstore@0.4.0",
    );
}
