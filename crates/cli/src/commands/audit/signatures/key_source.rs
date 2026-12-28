//! npm/cli lib/utils/verify-signatures.js setKeys.
use super::{SigstoreVerifier, Value, json};
use modpkg_npm_registry_fetch::endpoint;
use url::Position;

pub(super) trait TrustProvider {
    /// Registry key lookup alone cannot establish trust in attestations.
    fn attestations(
        &self,
        _manifest: &Value,
        _trusted_keys: bool,
    ) -> Result<std::sync::Arc<dyn SigstoreVerifier>, String> {
        Err("ENOTSUP: Sigstore attestation verification unavailable".into())
    }

    /// Return only authenticated target bytes. Only a missing target is None.
    /// Failures to refresh or authenticate metadata must propagate.
    fn target(&self, name: &str) -> Result<Option<Vec<u8>>, String>;
}

fn target_keys(bytes: &[u8]) -> Result<Vec<Value>, String> {
    const INVALID: &str = "Invalid trusted registry keys";
    let doc: Value = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    doc["keys"]
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .map(|key| {
            let id = key["keyId"].as_str().ok_or(INVALID)?;
            let public = &key["publicKey"];
            let encoded = public["rawBytes"].as_str().ok_or(INVALID)?;
            let validity = public["validFor"].as_object().ok_or(INVALID)?;
            let expires = validity.get("end").unwrap_or(&Value::Null);
            let valid_expiry = expires.is_null() || expires.is_string();
            if id.is_empty() || encoded.is_empty() || !valid_expiry {
                return Err(INVALID.to_owned());
            }
            Ok(json!({
                "keyid":id,
                "pemkey":format!("-----BEGIN PUBLIC KEY-----\n{encoded}\n-----END PUBLIC KEY-----"),
                "expires":expires
            }))
        })
        .collect()
}

pub(super) fn signing_keys(
    registry: &str,
    provider: Option<&dyn TrustProvider>,
    direct: impl FnOnce() -> Result<Vec<Value>, String>,
    warn: impl FnOnce(&str),
) -> Result<Vec<Value>, String> {
    let url = endpoint(registry, "keys.json")?;
    if let Some(provider) = provider {
        let path = &url[Position::BeforeHost..Position::AfterPath];
        if let Some(bytes) = provider.target(path)? {
            return target_keys(&bytes);
        }
        warn(&format!(
            "Fetching verification keys using TUF failed.  Fetching directly from {registry}."
        ));
    } else {
        warn("Using registry signing keys directly. Sigstore TUF verification is unavailable.");
    }
    direct()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(Result<Option<Vec<u8>>, String>, &'static str);

    impl TrustProvider for Fixture {
        fn target(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
            assert_eq!(name, self.1);
            self.0.clone()
        }
    }

    const TARGET: &str = "registry.example:8443/path/keys.json";
    const URL: &str = "https://registry.example:8443/path/";

    #[test]
    fn target_preserves_expiry_and_uses_registry_path() {
        let keys = json!({"keys":[
            {"keyId":"one","publicKey":{"rawBytes":"YQ==","validFor":{"end":"2030-01-01"}}},
            {"keyId":"two","publicKey":{"rawBytes":"Yg==","validFor":{}}}
        ]});
        let provider = Fixture(Ok(Some(keys.to_string().into_bytes())), TARGET);
        for registry in [URL, URL.trim_end_matches('/')] {
            let result =
                signing_keys(registry, Some(&provider), || panic!(), |_| panic!()).unwrap();
            assert_eq!(result[0]["keyid"], "one");
            assert_eq!(result[0]["expires"], "2030-01-01");
            assert_eq!(
                result[0]["pemkey"],
                "-----BEGIN PUBLIC KEY-----\nYQ==\n-----END PUBLIC KEY-----"
            );
            assert!(result[1]["expires"].is_null());
        }
    }

    #[test]
    fn refresh_errors_and_invalid_targets_never_retry_directly() {
        let error = "error refreshing TUF metadata";
        for (reply, expected) in [
            (Err(error.into()), error),
            (Ok(Some(b"{}".to_vec())), "Invalid trusted registry keys"),
            (Ok(Some(b"{".to_vec())), "Invalid trusted registry keys"),
        ] {
            let provider = Fixture(reply, TARGET);
            let result = signing_keys(URL, Some(&provider), || panic!(), |_| panic!());
            assert_eq!(result.unwrap_err(), expected);
        }
    }

    #[test]
    fn only_missing_target_warns_and_uses_direct_response() {
        let provider = Fixture(Ok(None), TARGET);
        for response in [Ok(vec![json!({"keyid":"one"})]), Err("keys broke".into())] {
            let mut warning = String::new();
            let result = signing_keys(
                URL,
                Some(&provider),
                || response.clone(),
                |message| warning.push_str(message),
            );
            assert_eq!(result, response);
            assert_eq!(
                warning,
                format!(
                    "Fetching verification keys using TUF failed.  Fetching directly from {URL}."
                )
            );
        }
    }

    // npm/cli test/lib/commands/audit.js:981,1049,1271,1287,1302.
    // The fixture represents bytes returned by an authenticated target lookup.
    // No static keys or test providers are included in production.
    const NPM: &str = "https://registry.npmjs.org/";
    const NPM_TARGET: &str = "registry.npmjs.org/keys.json";

    fn signed_fixture() -> Value {
        let data = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/audit.json"
        ));
        serde_json::from_str(data).unwrap()
    }

    fn verify(
        fixture: &Value,
        keys: &[Value],
    ) -> Result<(), modpkg_pacote::signatures::VerifyError> {
        let pack = &fixture["packs"]["981-kms-demo"];
        let manifest = &pack["versions"]["1.0.0"];
        assert_eq!(manifest["dist"]["signatures"].as_array().unwrap().len(), 1);
        let published = pack["time"]["1.0.0"].as_str().unwrap();
        modpkg_pacote::signatures::verify(manifest, keys, Some(published))
    }

    #[test]
    fn trusted_npm_keys_verify_the_pinned_signature_and_enforce_expiry_and_id() {
        let fixture = signed_fixture();
        for (case, expected) in [
            ("981", None),
            ("1287", Some("EEXPIREDSIGNATUREKEY")),
            ("1302", Some("EMISSINGSIGNATUREKEY")),
        ] {
            let key = &fixture["keys"][case][0];
            let mut validity = json!({"start":"1999-01-01T00:00:00.000Z"});
            if !key["expires"].is_null() {
                validity["end"] = key["expires"].clone();
            }
            let target = json!({"keys":[{
                "keyId":key["keyid"],"keyUsage":"npm:signatures",
                "publicKey":{
                    "keyDetails":"PKIX_ECDSA_P256_SHA_256",
                    "rawBytes":key["key"],"validFor":validity
                }
            }]});
            let bytes = serde_json::to_vec(&target).unwrap();
            let provider = Fixture(Ok(Some(bytes)), NPM_TARGET);
            let keys = signing_keys(NPM, Some(&provider), || panic!(), |_| panic!()).unwrap();
            let result = verify(&fixture, &keys);
            match expected {
                None => result.unwrap(),
                Some(code) => assert_eq!(result.unwrap_err().code, code),
            }
        }
    }

    #[test]
    fn missing_npm_target_checks_the_signature_with_the_legacy_response() {
        let fixture = signed_fixture();
        let provider = Fixture(Ok(None), NPM_TARGET);
        for case in ["981", "1271"] {
            let mut warnings = Vec::new();
            let keys = signing_keys(
                NPM,
                Some(&provider),
                || Ok(fixture["keys"][case].as_array().unwrap().clone()),
                |msg| warnings.push(msg.to_owned()),
            )
            .unwrap();
            let message = format!(
                "Fetching verification keys using TUF failed.  Fetching directly from {NPM}."
            );
            assert_eq!(warnings, [message]);
            let result = verify(&fixture, &keys);
            if case == "981" {
                result.unwrap();
            } else {
                assert_eq!(result.unwrap_err().code, "EMISSINGSIGNATUREKEY");
            }
        }
    }
}
