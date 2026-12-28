//! npm/cli lib/utils/verify-signatures.js setKeys.
use super::{SigstoreVerifier, Value, json};
use modpkg_npm_registry_fetch::endpoint;
use url::Position;

pub(super) trait TrustProvider: SigstoreVerifier {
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

    struct Fixture(Result<Option<Vec<u8>>, String>);

    impl SigstoreVerifier for Fixture {
        fn verify(&self, _: &Value, _: Option<&str>) -> Result<(), String> {
            panic!("selecting a key source must not verify bundles")
        }
    }

    impl TrustProvider for Fixture {
        fn target(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
            assert_eq!(name, "registry.example:8443/path/keys.json");
            self.0.clone()
        }
    }

    const URL: &str = "https://registry.example:8443/path/";

    #[test]
    fn target_preserves_expiry_and_uses_registry_path() {
        let keys = json!({"keys":[
            {"keyId":"one","publicKey":{"rawBytes":"YQ==","validFor":{"end":"2030-01-01"}}},
            {"keyId":"two","publicKey":{"rawBytes":"Yg==","validFor":{}}}
        ]});
        let provider = Fixture(Ok(Some(keys.to_string().into_bytes())));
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
            let provider = Fixture(reply);
            let result = signing_keys(URL, Some(&provider), || panic!(), |_| panic!());
            assert_eq!(result.unwrap_err(), expected);
        }
    }

    #[test]
    fn only_missing_target_warns_and_uses_direct_response() {
        let provider = Fixture(Ok(None));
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
}
