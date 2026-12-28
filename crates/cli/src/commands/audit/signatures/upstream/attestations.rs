//! npm/cli test/lib/commands/audit.js:1938-2188 mocks sigstore.verify.
//! Restrict that mock to the exact upstream bundles in their original order.
use super::{Run, Value, json, target_keys};
use modpkg_pacote::registry::attestations::SigstoreVerifier;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

macro_rules! fixture {
    ($file:literal) => {
        serde_json::from_str::<Value>(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/audit-attestations/",
            $file,
            ".json"
        )))
        .unwrap()
    };
}

struct Expected {
    bundles: Mutex<VecDeque<Value>>,
    reject: bool,
}

impl SigstoreVerifier for Expected {
    fn verify(&self, bundle: &Value, pem: Option<&str>) -> Result<(), String> {
        let next = self.bundles.lock().unwrap().pop_front().unwrap();
        assert_eq!(&next, bundle);
        let keyed = bundle["dsseEnvelope"]["signatures"][0]["keyid"] != "";
        assert_eq!(pem.is_some(), keyed);
        if self.reject {
            return Err("artifact signature verification failed".into());
        }
        Ok(())
    }
}

fn exercise(site: u16) -> Value {
    let data = fixture!("cases");
    let multiple = matches!(site, 2094 | 2188);
    let keyless = site == 2053;
    let reject = matches!(site, 2124 | 2156 | 2188);
    let project = &data["projects"][if multiple { "multiple" } else { "single" }];
    let mut replies = vec![];
    let mut requests = vec![];
    let mut bundles = VecDeque::new();
    let target = if keyless {
        replies.push(("404 Not Found", json!({})));
        requests.push("GET /-/npm/v1/keys".to_string());
        None
    } else {
        Some(target_keys())
    };
    for name in project["node_modules"].as_object().unwrap().keys() {
        let mut pack = data["packs"][name].clone();
        let body = if keyless {
            pack["versions"]["1.0.0"]["dist"]
                .as_object_mut()
                .unwrap()
                .shift_remove("signatures");
            fixture!("keyless-sigstore")
        } else if name == "sigstore" {
            fixture!("valid-sigstore")
        } else {
            fixture!("valid-tuf-js")
        };
        for record in body["attestations"].as_array().unwrap() {
            bundles.push_back(record["bundle"].clone());
            if reject {
                break;
            }
        }
        requests.push(format!("GET /{name}"));
        requests.push(format!("GET /-/npm/v1/attestations/{name}@1.0.0"));
        replies.push(("200 OK", pack));
        replies.push(("200 OK", body));
    }
    let verifier = Arc::new(Expected {
        bundles: Mutex::new(bundles),
        reject,
    });
    let provider = verifier.clone();
    let mut run = Run {
        verifier: Some(Box::new(move |_, _| Ok(provider.clone()))),
        json: matches!(site, 1992 | 2025 | 2156),
        include: matches!(site, 1964 | 1992),
        ..Run::default()
    };
    let (code, output) = run.project(project, Ok(target), replies).unwrap();
    assert_eq!(code, i32::from(reject), "{output}");
    assert_eq!(run.requests, requests);
    assert!(verifier.bundles.lock().unwrap().is_empty());
    if keyless {
        run.check_warning();
    } else {
        assert!(run.warnings.is_empty());
    }
    let text = output.replace(&run.registry, "https://registry.npmjs.org/");
    let result = if run.json {
        serde_json::from_str::<Value>(&text).unwrap()
    } else {
        let (header, rest) = text.split_once('\n').unwrap();
        let (prefix, elapsed) = header.rsplit_once(" in ").unwrap();
        assert!(elapsed.strip_suffix('s').unwrap().parse::<u64>().is_ok());
        Value::String(format!("{prefix} in xxx\n{rest}"))
    };
    if matches!(site, 1938 | 2124 | 2156 | 2188) {
        assert_eq!(result, data["reports"][site.to_string()]);
    }
    result
}

#[test]
fn with_valid_attestations() {
    exercise(1938);
}

#[test]
fn with_valid_attestations_and_include_attestations() {
    let output = exercise(1964);
    let text = output.as_str().unwrap();
    assert!(text.contains("1 package has a verified attestation"));
    assert!(!text.contains("use --json --include-attestations to view attestation details"));
}

#[test]
fn with_valid_attestations_json_include_attestations() {
    let output = exercise(1992);
    let packages = output["verified"].as_array().unwrap();
    assert_eq!(packages.len(), 1);
    assert_eq!(packages[0]["name"], "sigstore");
    assert_eq!(packages[0]["version"], "1.0.0");
    assert!(packages[0]["attestations"].is_object());
    assert_eq!(
        packages[0]["attestationBundles"],
        fixture!("valid-sigstore")["attestations"]
    );
}

#[test]
fn with_valid_attestations_json_without_include_attestations() {
    assert!(exercise(2025).get("verified").is_none());
}

#[test]
fn with_keyless_attestations_and_no_registry_keys() {
    let output = exercise(2053);
    assert!(
        output
            .as_str()
            .unwrap()
            .starts_with("audited 0 package in xxx\n")
    );
    assert!(
        output
            .as_str()
            .unwrap()
            .contains("1 package has a verified attestation")
    );
}

#[test]
fn with_multiple_valid_attestations() {
    let output = exercise(2094);
    assert!(
        output
            .as_str()
            .unwrap()
            .contains("2 packages have verified attestations")
    );
}

#[test]
fn with_invalid_attestations() {
    exercise(2124);
}

#[test]
fn json_output_with_invalid_attestations() {
    exercise(2156);
}

#[test]
fn with_multiple_invalid_attestations() {
    exercise(2188);
}
