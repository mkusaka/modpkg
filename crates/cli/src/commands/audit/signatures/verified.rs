//! A caller-selected certificate policy and a single authenticated TUF
//! session. Neither package metadata nor .npmrc can choose signing identities.
use super::{SigstoreVerifier, TrustProvider, Value, tuf};
use modpkg_ssri::Integrity;
use sigstore_verify::{
    PublicKeyVerificationPolicy, VerificationPolicy,
    trust_root::TrustedRoot,
    types::{ArtifactDigest, Bundle, DerPublicKey, DigestBytes, HashAlgorithm},
    verify,
};
use std::sync::{Arc, OnceLock};

const INVALID: &str = "artifact signature verification failed";
const USAGE: &str =
    "EUSAGE: supply one exact --provenance-identity and --provenance-issuer together";

pub(super) struct Policy {
    source: tuf::Provider,
    expected: Option<(String, String)>,
    root: OnceLock<Result<Arc<TrustedRoot>, String>>,
}

impl Policy {
    pub(super) fn new(offline: bool, args: &[String]) -> Result<Self, String> {
        let mut identity = None;
        let mut issuer = None;
        for arg in args {
            let (slot, value) = if let Some(value) = arg.strip_prefix("--provenance-identity=") {
                (&mut identity, value)
            } else if let Some(value) = arg.strip_prefix("--provenance-issuer=") {
                (&mut issuer, value)
            } else {
                continue;
            };
            if value.is_empty()
                || value.contains(char::is_whitespace)
                || value.contains(char::is_control)
                || slot.replace(value.to_owned()).is_some()
            {
                return Err(USAGE.into());
            }
        }
        let expected = match (identity, issuer) {
            (Some(id), Some(issuer)) => Some((id, issuer)),
            (None, None) => None,
            _ => return Err(USAGE.into()),
        };
        Ok(Self {
            source: tuf::Provider::new(offline),
            expected,
            root: OnceLock::new(),
        })
    }

    fn root(&self) -> Result<Arc<TrustedRoot>, String> {
        self.root
            .get_or_init(|| {
                let bytes = self
                    .target("trusted_root.json")?
                    .ok_or("ETUF: missing Sigstore trusted root")?;
                std::str::from_utf8(&bytes)
                    .ok()
                    .and_then(|text| TrustedRoot::from_json(text).ok())
                    .map(Arc::new)
                    .ok_or_else(|| "ETUF: invalid Sigstore trusted root".into())
            })
            .clone()
    }
}

impl TrustProvider for Policy {
    fn target(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        self.source.target(name)
    }

    fn attestations(
        &self,
        manifest: &Value,
        trusted_keys: bool,
    ) -> Result<Arc<dyn SigstoreVerifier>, String> {
        let (identity, issuer) = self.expected.as_ref().ok_or(USAGE)?;
        let integrity = manifest["dist"]["integrity"]
            .as_str()
            .and_then(|value| Integrity::parse(value).ok())
            .filter(|sri| sri.candidates().count() == 1 && sri.preferred().algorithm == "sha512")
            .ok_or("EINTEGRITY: expected a SHA-512 package digest")?;
        let digest = ArtifactDigest::new(
            HashAlgorithm::Sha2512,
            DigestBytes::new(integrity.preferred().digest.clone()),
        )
        .map_err(|_| "EINTEGRITY: invalid SHA-512 package digest")?;
        Ok(Arc::new(Verifier {
            digest,
            policy: VerificationPolicy::new(identity.as_str(), issuer.as_str()),
            root: self.root()?,
            trusted_keys,
        }))
    }
}

struct Verifier {
    digest: ArtifactDigest,
    policy: VerificationPolicy,
    root: Arc<TrustedRoot>,
    trusted_keys: bool,
}

impl SigstoreVerifier for Verifier {
    fn check_verified_set(&self, records: &[Value]) -> Result<(), String> {
        // Pacote invokes this only after every signature and subject passed.
        // A registry signature alone cannot satisfy a certificate policy.
        if !records.iter().any(|record| {
            let signature = &record["bundle"]["dsseEnvelope"]["signatures"][0];
            signature.is_object() && signature.get("keyid").is_none_or(|id| id == "")
        }) {
            return Err("no attestation matched the required certificate identity".into());
        }
        Ok(())
    }

    fn verify(&self, value: &Value, registry_pem: Option<&str>) -> Result<(), String> {
        if value["dsseEnvelope"]["payloadType"] != "application/vnd.in-toto+json"
            || !value["verificationMaterial"]["tlogEntries"]
                .as_array()
                .is_some_and(|entries| {
                    entries.len() == 1 && entries[0]["inclusionProof"].is_object()
                })
        {
            return Err(INVALID.into());
        }
        let bundle = Bundle::from_json(&value.to_string()).map_err(|_| INVALID)?;
        let digest = self.digest.clone();
        if let Some(pem) = registry_pem {
            // Only a registry key from a signed TUF target may authorize a
            // keyed DSSE record. Legacy direct API keys remain ineligible.
            if !self.trusted_keys {
                return Err(INVALID.into());
            }
            let key = DerPublicKey::from_pem(pem).map_err(|_| INVALID)?;
            let policy = PublicKeyVerificationPolicy::new(key);
            let result = verify(digest, &bundle, &policy, &self.root).map_err(|_| INVALID)?;
            if !result.tlog_verified() {
                return Err(INVALID.into());
            }
        } else {
            let result = verify(digest, &bundle, &self.policy, &self.root).map_err(|_| INVALID)?;
            if !result.certificate_verified()
                || !result.sct_verified()
                || !result.tlog_verified()
                || !result.identity_policy_checked()
            {
                return Err(INVALID.into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sigstore_verify::trust_root::SIGSTORE_PRODUCTION_TRUSTED_ROOT;

    const IDENTITY: &str =
        "https://github.com/sigstore/sigstore-js/.github/workflows/release.yml@refs/heads/main";
    const ISSUER: &str = "https://token.actions.githubusercontent.com";
    const DIGEST: &str = "sha512-RtTi90xIdzFmQAAKb9+Ki1nx4IR2Z5c+mFn3dN0xuPHgk3gTt3f7ZqKsZ9UFQP40ZAlm7un8LMyjhwgrTIXNPA==";

    fn policy(identity: &str, issuer: &str) -> Policy {
        let args = [
            format!("--provenance-identity={identity}"),
            format!("--provenance-issuer={issuer}"),
        ];
        let policy = Policy::new(true, &args).unwrap();
        let root = TrustedRoot::from_json(SIGSTORE_PRODUCTION_TRUSTED_ROOT).unwrap();
        assert!(policy.root.set(Ok(Arc::new(root))).is_ok());
        policy
    }

    #[test]
    fn requires_a_single_explicit_policy_before_loading_trust_metadata() {
        let id = format!("--provenance-identity={IDENTITY}");
        let issuer = format!("--provenance-issuer={ISSUER}");
        assert!(Policy::new(true, std::slice::from_ref(&id)).is_err());
        assert!(Policy::new(true, &[id.clone(), issuer, id]).is_err());
        let missing = Policy::new(true, &[]).unwrap();
        assert!(missing.attestations(&Value::Null, false).is_err());
        assert!(missing.root.get().is_none());
    }

    fn signed_bundle() -> Value {
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../libnpmpublish/tests/fixtures/sigstore-js-2.0.0.json"
        )))
        .unwrap()
    }

    #[test]
    fn cli_verifies_published_bundle_only_for_explicit_signer() {
        use super::super::upstream::signed_project;
        let predicate = "https://slsa.dev/provenance/v1";
        let body = json!({"attestations":[{"predicateType":predicate,"bundle":signed_bundle()}]});
        let manifest = json!({
            "name":"sigstore",
            "version":"2.0.0",
            "dist":{
                "integrity":DIGEST,
                "attestations":{
                    "url":"https://registry.npmjs.org/-/npm/v1/attestations/sigstore@2.0.0",
                    "provenance":{"predicateType":predicate}
                }
            }
        });
        let report =
            signed_project(policy(IDENTITY, ISSUER), manifest.clone(), body.clone()).unwrap();
        assert_eq!(report["invalid"], json!([]));
        assert_eq!(report["missing"], json!([]));
        assert_eq!(report["verified"][0]["name"], "sigstore");
        assert_eq!(report["verified"][0]["version"], "2.0.0");
        assert_eq!(
            report["verified"][0]["attestationBundles"],
            body["attestations"]
        );
        let wrong = policy("alice@example.invalid", ISSUER);
        // npm reports unsupported when no keys and no verified attestations remain.
        let error = signed_project(wrong, manifest, body).unwrap_err();
        assert_eq!(error, super::super::UNSUPPORTED);
    }

    #[test]
    fn published_bundle_requires_digest_certificate_identity_issuer_and_log_proof() {
        let bundle = signed_bundle();
        let manifest = json!({"dist":{"integrity":DIGEST}});
        let policy_ok = policy(IDENTITY, ISSUER);
        let verifier = policy_ok.attestations(&manifest, false).unwrap();
        verifier.verify(&bundle, None).unwrap();
        let keyed = json!({"bundle":{"dsseEnvelope":{"signatures":[{"keyid":"registry"}]}}});
        assert!(
            verifier
                .check_verified_set(std::slice::from_ref(&keyed))
                .is_err()
        );
        let certified = json!({"bundle":bundle});
        verifier.check_verified_set(&[keyed, certified]).unwrap();
        assert!(verifier.verify(&bundle, Some("untrusted")).is_err());
        for other in [
            policy("alice@example.invalid", ISSUER),
            policy(IDENTITY, "https://issuer.invalid"),
        ] {
            let verifier = other.attestations(&manifest, false).unwrap();
            assert!(verifier.verify(&bundle, None).is_err());
        }
        let other = json!({"dist":{"integrity":DIGEST.replace("RtTi", "AtTi")}});
        let other = policy_ok.attestations(&other, false).unwrap();
        assert!(other.verify(&bundle, None).is_err());
        let mut incomplete = bundle;
        incomplete["verificationMaterial"]["tlogEntries"][0]["inclusionProof"] = Value::Null;
        assert!(verifier.verify(&incomplete, None).is_err());
    }
}
