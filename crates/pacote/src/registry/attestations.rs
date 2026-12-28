//! npm/pacote lib/registry.js verification boundary. Sigstore and TUF are
//! deliberately supplied by the caller. There is no default trust provider.
use base64::{Engine, engine::general_purpose::STANDARD};
use modpkg_config::Config;
use modpkg_npm_package_arg::{resolve, to_purl};
use modpkg_npm_pick_manifest::timestamp;
use modpkg_npm_registry_fetch::{endpoint, get_with_config};
use modpkg_ssri::Integrity;
use serde_json::Value;
use std::path::Path;
use url::Url;

/// Implement this with an established Sigstore verifier and trusted TUF
/// roots. Verify the entire bundle, including the signed DSSE bytes and
/// transparency log binding. Use the selected registry PEM for keyed
/// signatures. Keyless signatures require certificate and identity checks.
/// A failure or unavailable trust data must return Err.
pub trait SigstoreVerifier: Send + Sync {
    fn verify(&self, bundle: &Value, registry_pem: Option<&str>) -> Result<(), String>;

    /// Apply caller constraints across all individually verified records.
    fn check_verified_set(&self, _records: &[Value]) -> Result<(), String> {
        Ok(())
    }
}

/// Untrusted response and provider diagnostics for programmatic inspection.
/// The CLI-facing error string contains only a generic reason and code.
pub struct Failure {
    pub code: String,
    pub message: String,
    /// Public signature fields only, for structured audit reports.
    pub signature_details: Option<Box<Value>>,
}

impl Failure {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            signature_details: None,
        }
    }
    fn malformed() -> Self {
        Self::new("EATTESTATIONVERIFY", "Invalid attestation bundle")
    }
}

pub struct Verification<'a> {
    pub keys: &'a [Value],
    pub provider: &'a dyn SigstoreVerifier,
}

// Never use a registry-provided authority or arbitrary path for a request
// with registry credentials. Reconstruct the URL under the selected prefix.
fn target(registry: &str, declared: &str, name: &str, version: &str) -> Result<Url, Failure> {
    let invalid = || Failure::new("EATTESTATIONVERIFY", "Invalid attestation endpoint");
    let source = Url::parse(declared).map_err(|_| invalid())?;
    let route = format!(
        "-/npm/v1/attestations/{}@{version}",
        name.replace('/', "%2f")
    );
    let expected = endpoint(registry, &route).map_err(|_| invalid())?;
    let path = source.path().replace("%2F", "%2f");
    if !matches!(source.scheme(), "http" | "https")
        || source.password().is_some()
        || !source.username().is_empty()
        || source.query().is_some()
        || source.fragment().is_some()
        || declared.contains('\\')
        || declared.chars().any(char::is_control)
        || (path != expected.path() && path != format!("/{route}"))
    {
        return Err(invalid());
    }
    Ok(expected)
}

impl Verification<'_> {
    pub fn bundles(&self, c: &Config, manifest: &Value, spec: &str) -> Result<Value, Failure> {
        let name = manifest["name"].as_str().ok_or_else(Failure::malformed)?;
        let version = manifest["version"]
            .as_str()
            .ok_or_else(Failure::malformed)?;
        let id = format!("{name}@{version}");
        let declared = manifest["dist"]["attestations"]["url"]
            .as_str()
            .ok_or_else(Failure::malformed)?;
        let url = target(c.registry_for(name), declared, name, version)?;
        let raw = get_with_config(url.as_str(), c).map_err(|err| {
            if let Some(http) = err
                .get_ref()
                .and_then(|e| e.downcast_ref::<modpkg_npm_registry_fetch::errors::HttpError>())
            {
                Failure::new(&http.code, http.message())
            } else {
                Failure::new(
                    "EATTESTATIONFETCH",
                    format!("Could not fetch attestations for {id}"),
                )
            }
        })?;
        let mut response: Value = serde_json::from_slice(&raw).map_err(|_| Failure::malformed())?;
        let records = response
            .as_object_mut()
            .and_then(|document| document.shift_remove("attestations"))
            .ok_or_else(Failure::malformed)?;
        let entries = records
            .as_array()
            .filter(|items| !items.is_empty())
            .ok_or_else(Failure::malformed)?;
        let request =
            resolve(Some(name), spec, Path::new(".")).map_err(|_| Failure::malformed())?;
        // Non-version requests have no PURL. Keep the original spec for the
        // diagnostic, but never accept it as a signed package identity.
        let purl = to_purl(&request, None);
        let sri = Integrity::parse(
            manifest["dist"]["integrity"]
                .as_str()
                .ok_or_else(Failure::malformed)?,
        )
        .map_err(|_| Failure::malformed())?;
        if sri.preferred().algorithm != "sha512" || sri.candidates().count() != 1 {
            return Err(Failure::malformed());
        }
        let digest = sri.preferred().hex_digest();
        let keyed = entries
            .iter()
            .filter_map(|entry| {
                entry["bundle"]["dsseEnvelope"]["signatures"][0]["keyid"]
                    .as_str()
                    .filter(|s| !s.is_empty())
            })
            .collect::<Vec<_>>();
        if !keyed.is_empty()
            && !self
                .keys
                .iter()
                .any(|key| key["keyid"].as_str().is_some_and(|s| keyed.contains(&s)))
        {
            return Err(Failure::new(
                "EMISSINGSIGNATUREKEY",
                format!("{id} has attestations but no corresponding public key(s) can be found"),
            ));
        }
        for record in entries {
            let bundle = &record["bundle"];
            let envelope = &bundle["dsseEnvelope"];
            let signatures = envelope["signatures"]
                .as_array()
                .filter(|s| s.len() == 1)
                .ok_or_else(Failure::malformed)?;
            let signature = &signatures[0];
            if signature["sig"].as_str().is_none_or(str::is_empty) {
                return Err(Failure::malformed());
            }
            let keyid = match signature.get("keyid") {
                None => "",
                Some(Value::String(id)) => id,
                _ => return Err(Failure::malformed()),
            };
            let pem = if keyid.is_empty() {
                None
            } else {
                let key = self.keys.iter().find(|key| key["keyid"] == keyid).ok_or_else(|| {
                    Failure::new(
                        "EMISSINGSIGNATUREKEY",
                        format!("{id} has attestations with keyid: {keyid} but no corresponding public key can be found"),
                    )
                })?;
                let time = &bundle["verificationMaterial"]["tlogEntries"][0]["integratedTime"];
                let time = time
                    .as_i64()
                    .or_else(|| time.as_str()?.parse().ok())
                    .filter(|t| *t > 0)
                    .and_then(|s| s.checked_mul(1000))
                    .ok_or_else(Failure::malformed)?;
                if !key["expires"].is_null() {
                    let expiry = key["expires"].as_str().ok_or_else(Failure::malformed)?;
                    if timestamp(expiry).is_none_or(|until| until <= time) {
                        return Err(Failure::new(
                            "EEXPIREDSIGNATUREKEY",
                            format!(
                                "{id} has attestations with keyid: {keyid} but the corresponding public key has expired {expiry}"
                            ),
                        ));
                    }
                }
                Some(
                    key["pemkey"]
                        .as_str()
                        .filter(|v| !v.is_empty())
                        .ok_or_else(Failure::malformed)?,
                )
            };
            let payload = STANDARD
                .decode(
                    envelope["payload"]
                        .as_str()
                        .ok_or_else(Failure::malformed)?,
                )
                .map_err(|_| Failure::malformed())?;
            let statement: Value =
                serde_json::from_slice(&payload).map_err(|_| Failure::malformed())?;
            if !statement["predicateType"].is_string()
                || statement["predicateType"] != record["predicateType"]
            {
                return Err(Failure::malformed());
            }
            let subjects = statement["subject"]
                .as_array()
                .filter(|s| s.len() == 1)
                .ok_or_else(Failure::malformed)?;
            let purl = purl.as_ref().map_err(|_| {
                let signed = subjects[0]["name"].as_str().unwrap_or_default();
                Failure::new(
                    "EATTESTATIONSUBJECT",
                    format!(
                        "{id} package name and version (PURL): {name}@{spec} doesn't match what was signed: {signed} (requires an exact version)"
                    ),
                )
            })?;
            for (field, expected, actual) in [
                (
                    "package name and version (PURL)",
                    purl,
                    &subjects[0]["name"],
                ),
                (
                    "package integrity (hex digest)",
                    &digest,
                    &subjects[0]["digest"]["sha512"],
                ),
            ] {
                let signed = actual.as_str().ok_or_else(Failure::malformed)?;
                if signed != expected {
                    return Err(Failure::new(
                        "EATTESTATIONSUBJECT",
                        format!("{id} {field}: {expected} doesn't match what was signed: {signed}"),
                    ));
                }
            }
            self.provider.verify(bundle, pem).map_err(|reason| {
                let mut failure = Failure::new(
                    "EATTESTATIONVERIFY",
                    format!("{id} failed to verify attestation: {reason}"),
                );
                failure.signature_details = Some(Box::new(serde_json::json!({
                    "keyid": keyid,
                    "signature": signature["sig"],
                    "predicateType": record["predicateType"]
                })));
                failure
            })?;
        }
        self.provider
            .check_verified_set(entries)
            .map_err(|reason| {
                Failure::new(
                    "EATTESTATIONVERIFY",
                    format!("{id} failed to verify attestation: {reason}"),
                )
            })?;
        Ok(records)
    }
}
