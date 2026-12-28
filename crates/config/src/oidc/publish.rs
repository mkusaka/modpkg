//! Publish-only option inference from npm/cli lib/utils/oidc.js.
//! The registry authenticates the identity. Payload fields below are hints
//! for enabling provenance, never proof of identity or access.
use super::{Exchange, Identity, Options, Provider, SharedConfig, Source};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::Value;

/// Application-supplied CI identity. A publisher is bound to one package
/// and one explicitly selected registry for the lifetime of the operation.
pub trait PublishSource {
    /// Inspect local configuration only. Never contact the issuer or registry.
    fn preview(&self, _registry: &str) {}

    fn identity(&self) -> Identity<'_>;
    fn publisher<'a>(
        &'a self,
        registry: &'a str,
        name: &'a str,
        config: &'a crate::Config,
    ) -> Result<Box<dyn Publisher + 'a>, String>;

    fn sigstore_available(&self) -> bool {
        false
    }
}

pub trait Publisher {
    fn request(&self, audience: &str) -> Option<String>;
    fn exchange(&self, identity: &str) -> std::io::Result<Option<String>>;
    fn visibility(&self) -> Result<bool, VisibilityError>;
    fn verbose(&self, message: &str);
}

pub enum VisibilityError {
    Message(String),
    Unknown,
}

fn public_repo(id: &str, provider: Provider, sigstore: bool) -> bool {
    let key = match provider {
        Provider::Github { .. } => "repository_visibility",
        Provider::Gitlab if sigstore => "project_visibility",
        _ => return false,
    };
    let Some((header, rest)) = id.split_once('.') else {
        return false;
    };
    let payload = rest.split('.').next().unwrap_or_default();
    if header.is_empty() || payload.is_empty() {
        return false;
    }
    let Ok(bytes) = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')) else {
        return false;
    };
    serde_json::from_slice::<Value>(&bytes).is_ok_and(|claims| claims[key] == "public")
}

impl Exchange {
    /// Supply a separate options snapshot per package. Inference must never
    /// change another workspace's provenance or file-backed configuration.
    pub fn publish(
        &mut self,
        config: &SharedConfig,
        opts: &Options,
        registry: &str,
        identity: Identity<'_>,
        sigstore_available: bool,
        publisher: &(impl Publisher + ?Sized),
    ) -> bool {
        let provider = identity.provider;
        let explicit = !matches!(
            config.borrow().source("provenance"),
            None | Some(Source::Default)
        );
        let has_file = opts
            .borrow()
            .get("provenanceFile")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
        let mut eligible = false;
        let success = self.run(
            config,
            opts,
            registry,
            identity,
            |audience| publisher.request(audience),
            |id| {
                let response = publisher.exchange(id)?;
                if !explicit && !has_file && response.as_ref().is_some_and(|s| !s.is_empty()) {
                    eligible = public_repo(id, provider, sigstore_available);
                }
                Ok(response)
            },
        );
        if success && eligible {
            match publisher.visibility() {
                Ok(true) => {
                    opts.borrow_mut().insert("provenance".into(), true.into());
                }
                Ok(false) => {}
                Err(error) => {
                    let message = match error {
                        VisibilityError::Message(text) => text,
                        VisibilityError::Unknown => "Unknown error".into(),
                    };
                    publisher.verbose(&format!("Failed to set provenance with message: {message}"));
                }
            }
        }
        success
    }
}

#[cfg(test)]
mod tests;
