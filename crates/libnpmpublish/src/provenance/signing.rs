//! Keyless signing for explicitly requested public npm publications.
//! The caller supplies the expected identity, never a service endpoint.
use super::{Archive, Build, Engine, STANDARD, Value, statement, verified::Trust};
use sigstore_sign::{Signer, SigningContext, SigstoreInstance, oidc::IdentityToken, reqwest};
use std::time::Duration;

const INVALID: &str = "ENEEDAUTH: expected an unexpired CI identity for Sigstore";
const SIGNING: &str = "EPROVENANCE: could not sign the provenance statement";

pub struct Signing {
    build: Build,
    trust: Trust,
}

impl Build {
    fn issuer(self) -> &'static str {
        match self {
            Self::Github => "https://token.actions.githubusercontent.com",
            Self::Gitlab => "https://gitlab.com",
        }
    }

    fn token(self) -> Option<String> {
        match self {
            Self::Github => modpkg_npm_registry_fetch::oidc::github_signing_identity(
                &std::env::var("ACTIONS_ID_TOKEN_REQUEST_URL").ok()?,
                &std::env::var("ACTIONS_ID_TOKEN_REQUEST_TOKEN").ok()?,
            ),
            Self::Gitlab => std::env::var("SIGSTORE_ID_TOKEN").ok(),
        }
    }

    fn notices(self, index: u64) -> (String, [String; 2]) {
        let url = format!("https://search.sigstore.dev/?logIndex={index}");
        let messages = [
            format!(
                "Signed provenance statement with source and build information from {}",
                self.name()
            ),
            format!("Provenance statement published to transparency log: {url}"),
        ];
        (url, messages)
    }

    fn name(self) -> &'static str {
        match self {
            Self::Github => "GitHub Actions",
            Self::Gitlab => "GitLab CI",
        }
    }
}

impl Signing {
    /// The root must come from an authenticated Sigstore TUF target.
    pub fn new(build: Build, root: &[u8], identity: &str, issuer: &str) -> Result<Self, String> {
        if issuer != build.issuer() {
            return Err(
                "EUSAGE: certificate issuer does not match the selected CI provider".into(),
            );
        }
        Ok(Self {
            build,
            trust: Trust::new(root, identity, issuer)?,
        })
    }

    // This is an early rejection check. Fulcio authenticates the token,
    // and the final bundle must independently satisfy our signing policy.
    fn signer(&self, raw: &str) -> Result<Signer, String> {
        let token = IdentityToken::from_jwt(raw).map_err(|_| INVALID)?;
        if token.is_expired()
            || token.issuer() != self.build.issuer()
            || !token.claims().aud.contains("sigstore")
            || token.subject().is_empty()
        {
            return Err(INVALID.into());
        }
        let client = reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| SIGNING)?;
        let context = SigningContext::from_embedded(SigstoreInstance::PublicGood)
            .map_err(|_| SIGNING)?
            .with_http_client(client);
        Ok(context.signer(token))
    }

    pub(crate) fn sign(&self, archive: &Archive) -> Result<(Value, String), String> {
        let payload = statement(archive, self.build, |key| std::env::var(key).ok())?;
        if tokio::runtime::Handle::try_current().is_ok() {
            return Err("EPROVENANCE: nested signing runtime".into());
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| SIGNING)?;
        let signer = self.signer(&self.build.token().ok_or(INVALID)?)?;
        let bundle = runtime
            .block_on(signer.sign_raw_statement(&payload))
            .map_err(|_| SIGNING)?;
        let value: Value =
            serde_json::from_str(&bundle.to_json().map_err(|_| SIGNING)?).map_err(|_| SIGNING)?;
        let index = self.check(archive.data.as_slice().into(), &payload, &value)?;
        let (url, notices) = self.build.notices(index);
        for message in notices {
            eprintln!("mod notice publish {message}");
        }
        Ok((value, url))
    }

    fn check(
        &self,
        artifact: sigstore_verify::types::Artifact<'_>,
        payload: &[u8],
        value: &Value,
    ) -> Result<u64, String> {
        let entries = value["verificationMaterial"]["tlogEntries"]
            .as_array()
            .ok_or(SIGNING)?;
        if entries.len() != 1
            || !entries[0]["inclusionProof"].is_object()
            || value["dsseEnvelope"]["payloadType"] != "application/vnd.in-toto+json"
            || value["dsseEnvelope"]["payload"] != STANDARD.encode(payload)
        {
            return Err(SIGNING.into());
        }
        self.trust.verify(artifact, value)?;
        let index = &entries[0]["logIndex"];
        index
            .as_u64()
            .or_else(|| index.as_str()?.parse().ok())
            .ok_or_else(|| SIGNING.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use serde_json::json;
    use sigstore_verify::{
        trust_root::SIGSTORE_PRODUCTION_TRUSTED_ROOT,
        types::{ArtifactDigest, DigestBytes, HashAlgorithm},
    };

    fn signing(build: Build) -> Signing {
        Signing::new(
            build,
            SIGSTORE_PRODUCTION_TRUSTED_ROOT.as_bytes(),
            "https://github.com/sigstore/sigstore-js/.github/workflows/release.yml@refs/heads/main",
            build.issuer(),
        )
        .unwrap()
    }

    #[test]
    fn signing_requires_an_explicit_public_npm_destination() {
        use crate::{Config, Options, destination};
        const REGISTRY: &str = "https://registry.npmjs.org/";
        let temp = tempfile::tempdir().unwrap();
        let config = |raw: &str, explicit: bool| {
            let mut cli = std::collections::BTreeMap::from([
                (
                    "userconfig".into(),
                    temp.path().join("user.npmrc").display().to_string(),
                ),
                ("registry".into(), raw.to_owned()),
            ]);
            if explicit {
                cli.insert("provenance".into(), "true".into());
            }
            Config::load_from(temp.path(), &Default::default(), &cli, None).unwrap()
        };
        let mut opts = Options {
            provenance: true,
            signing: Some(signing(Build::Github)),
            access: Some("public".into()),
            ..Default::default()
        };
        let manifest = json!({"name":"fixture","version":"1.0.0"});
        let check = |opts: &Options, raw: &str, explicit: bool| {
            destination(raw, &config(raw, explicit), &manifest, opts)
        };
        assert!(check(&opts, REGISTRY, true).is_ok());
        assert!(check(&opts, "https://other.invalid/", true).is_err());
        assert!(check(&opts, REGISTRY, false).is_err());
        opts.force = true;
        assert!(check(&opts, REGISTRY, true).is_err());
        opts.force = false;
        opts.access = None;
        assert!(check(&opts, REGISTRY, true).is_err());
    }

    #[test]
    fn exact_signed_statement_and_rekor_index() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/sigstore-js-2.0.0.json"))
                .unwrap();
        let token = signing(Build::Github);
        let raw = STANDARD
            .decode(fixture["dsseEnvelope"]["payload"].as_str().unwrap())
            .unwrap();
        let digest = ArtifactDigest::new(HashAlgorithm::Sha2512, DigestBytes::new(STANDARD.decode("RtTi90xIdzFmQAAKb9+Ki1nx4IR2Z5c+mFn3dN0xuPHgk3gTt3f7ZqKsZ9UFQP40ZAlm7un8LMyjhwgrTIXNPA==").unwrap())).unwrap();
        assert_eq!(
            token.check(digest.clone().into(), &raw, &fixture).unwrap(),
            31821305
        );
        assert!(token.check(digest.into(), b"changed", &fixture).is_err());
    }

    #[test]
    fn reject_registry_exchange_tokens_before_signing() {
        for build in [Build::Github, Build::Gitlab] {
            let signing = signing(build);
            let raw = |aud: &str, issuer: &str, exp: u64| {
                let claims = json!({"sub":"fixture","iss":issuer,"aud":aud,"exp":exp});
                format!(
                    "fixture.{}.fixture",
                    URL_SAFE_NO_PAD.encode(claims.to_string())
                )
            };
            let future = 4102444800;
            for input in [
                raw("npm:registry.npmjs.org", build.issuer(), future),
                raw("sigstore", "https://issuer.invalid", future),
                raw("sigstore", build.issuer(), 1),
            ] {
                assert!(matches!(signing.signer(&input), Err(e) if e == INVALID));
            }
        }
    }
}

#[cfg(test)]
mod upstream;
