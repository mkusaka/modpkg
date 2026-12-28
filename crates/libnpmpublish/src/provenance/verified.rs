//! Verify the exact bytes that will be attached. Trust material and the
//! expected certificate identity come from the caller, never the manifest.
use super::{Archive, Engine, Path, STANDARD, Value, check_subject, read_bundle};
use sigstore_verify::{VerificationPolicy, trust_root::TrustedRoot, types::Bundle};

const INVALID: &str = "EINTEGRITY: invalid Sigstore provenance";

/// A single supplied bundle and the caller's mandatory keyless policy.
/// Capture it before package hooks and never reopen the path after packing.
pub struct Supplied {
    bundle: Value,
    subject: Value,
    trust: Trust,
    path: std::path::PathBuf,
}

impl Supplied {
    /// The trust root must come from an authenticated Sigstore TUF target.
    pub fn load(path: &Path, root: &[u8], identity: &str, issuer: &str) -> Result<Self, String> {
        let trust = Trust::new(root, identity, issuer)?;
        let (bundle, subject) = read_bundle(path)?;
        let statement: Value = bundle["dsseEnvelope"]["payload"]
            .as_str()
            .and_then(|data| STANDARD.decode(data).ok())
            .and_then(|data| serde_json::from_slice(&data).ok())
            .ok_or(INVALID)?;
        if !matches!(
            statement["predicateType"].as_str(),
            Some("https://slsa.dev/provenance/v0.2" | "https://slsa.dev/provenance/v1")
        ) || !statement["predicate"].is_object()
            || bundle["dsseEnvelope"]["payloadType"] != "application/vnd.in-toto+json"
            || !bundle["verificationMaterial"]["tlogEntries"]
                .as_array()
                .is_some_and(|entries| {
                    entries.len() == 1 && entries[0]["inclusionProof"].is_object()
                })
        {
            return Err(INVALID.into());
        }
        Ok(Self {
            bundle,
            subject,
            trust,
            path: path.into(),
        })
    }

    pub(crate) fn matches(&self, path: &Path) -> bool {
        self.path == path
    }

    pub(crate) fn verify(&self, archive: &Archive) -> Result<&Value, String> {
        self.verify_artifact(&archive.contents, archive.data.as_slice().into())
    }

    fn verify_artifact(
        &self,
        contents: &Value,
        artifact: sigstore_verify::types::Artifact<'_>,
    ) -> Result<&Value, String> {
        check_subject(&self.subject, contents)?;
        self.trust.verify(artifact, &self.bundle)?;
        Ok(&self.bundle)
    }
}

pub(super) struct Trust {
    root: TrustedRoot,
    policy: VerificationPolicy,
}

impl Trust {
    pub(super) fn new(root: &[u8], identity: &str, issuer: &str) -> Result<Self, String> {
        if identity.is_empty()
            || issuer.is_empty()
            || [identity, issuer]
                .iter()
                .any(|v| v.contains(char::is_whitespace) || v.contains(char::is_control))
        {
            return Err("EUSAGE: expected an exact certificate identity and issuer".into());
        }
        let root = std::str::from_utf8(root)
            .ok()
            .and_then(|text| TrustedRoot::from_json(text).ok())
            .ok_or("ETUF: invalid Sigstore trust root")?;
        Ok(Self {
            root,
            policy: VerificationPolicy::new(identity, issuer),
        })
    }

    pub(super) fn verify(
        &self,
        artifact: sigstore_verify::types::Artifact<'_>,
        value: &Value,
    ) -> Result<(), String> {
        let bundle = Bundle::from_json(&value.to_string()).map_err(|_| INVALID)?;
        let outcome = sigstore_verify::verify(artifact, &bundle, &self.policy, &self.root)
            .map_err(|_| INVALID)?;
        if !outcome.certificate_verified()
            || !outcome.sct_verified()
            || !outcome.tlog_verified()
            || !outcome.identity_policy_checked()
        {
            return Err(INVALID.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, build_metadata, read_tarball};
    use serde_json::json;
    use sigstore_verify::trust_root::SIGSTORE_PRODUCTION_TRUSTED_ROOT;

    // The pinned verifier's official npm DSSE fixture includes a signed
    // Rekor checkpoint. It is paired with an independently pinned artifact
    // digest, so tests need neither a registry nor a TUF refresh.
    #[test]
    fn signed_npm_provenance_requires_the_exact_identity_issuer_and_artifact() {
        use sigstore_verify::types::{ArtifactDigest, DigestBytes, HashAlgorithm};
        const IDENTITY: &str =
            "https://github.com/sigstore/sigstore-js/.github/workflows/release.yml@refs/heads/main";
        const ISSUER: &str = "https://token.actions.githubusercontent.com";
        const DIGEST: &str = "RtTi90xIdzFmQAAKb9+Ki1nx4IR2Z5c+mFn3dN0xuPHgk3gTt3f7ZqKsZ9UFQP40ZAlm7un8LMyjhwgrTIXNPA==";
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("bundle.json");
        let fixture = include_str!("../../tests/fixtures/sigstore-js-2.0.0.json");
        std::fs::write(&file, fixture).unwrap();
        let load = |identity, issuer| {
            Supplied::load(
                &file,
                SIGSTORE_PRODUCTION_TRUSTED_ROOT.as_bytes(),
                identity,
                issuer,
            )
            .unwrap()
        };
        let contents =
            json!({"name":"sigstore","version":"2.0.0","integrity":format!("sha512-{DIGEST}")});
        let digest = ArtifactDigest::new(
            HashAlgorithm::Sha2512,
            DigestBytes::new(STANDARD.decode(DIGEST).unwrap()),
        )
        .unwrap();
        let supplied = load(IDENTITY, ISSUER);
        let verified = supplied
            .verify_artifact(&contents, digest.clone().into())
            .unwrap();
        let doc = super::super::attach(
            json!({"name":"sigstore","dist-tags":{"latest":"2.0.0"}}),
            verified,
            "latest",
        )
        .unwrap();
        let data = doc["_attachments"]["sigstore-2.0.0.sigstore"]["data"]
            .as_str()
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(data).unwrap(),
            serde_json::from_str::<Value>(fixture).unwrap()
        );
        assert!(
            supplied
                .verify_artifact(&contents, b"different bytes".into())
                .is_err()
        );
        for policy in [
            load("alice@example.invalid", ISSUER),
            load(IDENTITY, "https://issuer.invalid"),
        ] {
            assert!(
                policy
                    .verify_artifact(&contents, digest.clone().into())
                    .is_err()
            );
        }
    }

    #[test]
    fn matching_digest_and_placeholder_certificate_cannot_authorize_an_attachment() {
        let archive = read_tarball(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/npmcli-libnpmpublish-test-1.0.0.tgz"),
        )
        .unwrap();
        let statement = json!({
            "_type":"https://in-toto.io/Statement/v0.1",
            "predicateType":"https://slsa.dev/provenance/v0.2",
            "predicate":{},
            "subject":[{"name":"pkg:npm/%40npmcli/libnpmpublish-test@1.0.0",
                        "digest":{"sha512":"ba5d2ecfa66724e1fafe473489339464a86ef4b5c69718ad94731f311b2d60578a83134b3393af9828aef83dc5edb19126a8aeda55253c31ec1909cbfd48f66f"}}]
        });
        check_subject(&statement["subject"][0], &archive.contents).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("provenance.json");
        let mut bundle = json!({
            "mediaType":"application/vnd.dev.sigstore.bundle+json;version=0.2",
            "verificationMaterial":{"x509CertificateChain":{"certificates":[{"rawBytes":"dGVzdA=="}]},"tlogEntries":[]},
            "dsseEnvelope":{"payloadType":"application/vnd.in-toto+json",
                "payload":STANDARD.encode(statement.to_string()),
                "signatures":[{"sig":"dGVzdA==","keyid":""}]}
        });
        let root = SIGSTORE_PRODUCTION_TRUSTED_ROOT.as_bytes();
        let load = || {
            Supplied::load(
                &file,
                root,
                "alice@example.invalid",
                "https://issuer.invalid",
            )
        };
        std::fs::write(&file, bundle.to_string()).unwrap();
        assert!(load().is_err(), "a missing inclusion proof must fail");
        bundle["verificationMaterial"]["tlogEntries"] = json!([{"inclusionProof":{}}]);
        std::fs::write(&file, bundle.to_string()).unwrap();
        let supplied = load().unwrap();
        std::fs::remove_file(&file).unwrap();
        let options = Options {
            provenance_file: Some(file),
            supplied_provenance: Some(supplied),
            ..Default::default()
        };
        let base = url::Url::parse("https://registry.invalid/").unwrap();
        assert_eq!(
            build_metadata(&base, &archive, &options, "latest", "default").unwrap_err(),
            INVALID
        );
    }
}
