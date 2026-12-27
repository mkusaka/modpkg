//! Registry signature verification from pacote/lib/registry.js.
use base64::{Engine, engine::general_purpose::STANDARD};
use modpkg_npm_pick_manifest::timestamp;
use ring::signature::{ECDSA_P256_SHA256_ASN1, UnparsedPublicKey};
use serde_json::Value;

#[derive(Debug)]
pub struct VerifyError {
    pub code: &'static str,
    pub message: String,
    pub keyid: String,
    pub signature: String,
}
impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for VerifyError {}

fn key_bytes(key: &Value) -> Option<Vec<u8>> {
    // npm stores DER SubjectPublicKeyInfo. Accept only the fixed id-ecPublicKey /
    // prime256v1 header and pass the entire uncompressed point to ring.
    let encoded = if let Some(key) = key["key"].as_str() {
        key.to_string()
    } else {
        key["pemkey"]
            .as_str()?
            .trim()
            .strip_prefix("-----BEGIN PUBLIC KEY-----")?
            .strip_suffix("-----END PUBLIC KEY-----")?
            .split_ascii_whitespace()
            .collect()
    };
    let der = STANDARD.decode(encoded).ok()?;
    let point=der.strip_prefix(b"\x30\x59\x30\x13\x06\x07\x2a\x86\x48\xce\x3d\x02\x01\x06\x08\x2a\x86\x48\xce\x3d\x03\x01\x07\x03\x42\x00")?;
    (point.len() == 65 && point[0] == 4).then(|| point.to_vec())
}

/// Check every supplied signature using keys already selected for this registry.
/// The caller must bind the manifest name/version to its request and decide
/// whether to report packages without signatures.
pub fn verify(
    manifest: &Value,
    keys: &[Value],
    published: Option<&str>,
) -> Result<(), VerifyError> {
    let dist = &manifest["dist"];
    if dist["signatures"].is_null() {
        return Ok(());
    }
    let malformed = || VerifyError {
        code: "EINVALIDSIGNATURE",
        message: "Invalid signed package metadata".into(),
        keyid: String::new(),
        signature: String::new(),
    };
    let signatures = dist["signatures"].as_array().ok_or_else(malformed)?;
    if signatures.is_empty() {
        return Ok(());
    }
    let name = manifest["name"].as_str().ok_or_else(malformed)?;
    let version = manifest["version"].as_str().ok_or_else(malformed)?;
    let id = format!("{name}@{version}");
    let integrity = dist["integrity"]
        .as_str()
        .or_else(|| manifest["_integrity"].as_str())
        .ok_or_else(malformed)?;
    let message = format!("{id}:{integrity}");
    for signature in signatures {
        let keyid = signature["keyid"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(malformed)?;
        let sig = signature["sig"].as_str().ok_or_else(malformed)?;
        let failure = |code, message| VerifyError {
            code,
            message,
            keyid: keyid.to_string(),
            signature: sig.to_string(),
        };
        let Some(key) = keys.iter().find(|k| k["keyid"] == keyid) else {
            return Err(failure(
                "EMISSINGSIGNATUREKEY",
                format!(
                    "{id} has a registry signature with keyid: {keyid} but no corresponding public key can be found"
                ),
            ));
        };
        if !key["expires"].is_null() {
            let expiry = key["expires"].as_str().ok_or_else(malformed)?;
            let at = published
                .or_else(|| manifest["_time"].as_str())
                .unwrap_or("2015-01-01T00:00:00.000Z");
            if timestamp(at).ok_or_else(malformed)? >= timestamp(expiry).ok_or_else(malformed)? {
                return Err(failure(
                    "EEXPIREDSIGNATUREKEY",
                    format!(
                        "{id} has a registry signature with keyid: {keyid} but the corresponding public key has expired {expiry}"
                    ),
                ));
            }
        }
        let public = key_bytes(key).ok_or_else(malformed)?;
        if !STANDARD.decode(sig).is_ok_and(|bytes| {
            UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, public)
                .verify(message.as_bytes(), &bytes)
                .is_ok()
        }) {
            return Err(failure(
                "EINTEGRITYSIGNATURE",
                format!(
                    "{id} has an invalid registry signature with keyid: {keyid} and signature: {sig}"
                ),
            ));
        }
    }
    Ok(())
}
